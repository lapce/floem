//! A window's semantics tree as a stream of updates: what each change sends, and that the tree
//! the updates build equals a full build.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use floem::accessibility::{TreeUpdates, tree_update};
use floem::kurbo::Point;
use floem::views::dropdown::Dropdown;
use floem::views::slider::{Slider, SliderChanged, SliderState};
use floem::views::{Checkbox, TextEditor, TextInput};
use floem_test::accesskit::{Node, NodeId, Rect, Role, Toggled, TreeUpdate};
use floem_test::kittest::Queryable;
use floem_test::prelude::*;
use floem_test::{AccessibilityExt, TestRoot};
use serial_test::serial;

use crate::support::composed_bounds;

/// A window's [`TreeUpdates`] and the tree its updates have built.
struct Stream {
    updates: TreeUpdates,
    root: ViewId,
    root_node: NodeId,
    nodes: HashMap<NodeId, Node>,
}

impl Stream {
    fn new(harness: &HeadlessHarness) -> Self {
        let root = harness.root_id();
        let mut updates = TreeUpdates::new(root);
        let first = updates.next_update();
        assert_eq!(
            first,
            tree_update(root),
            "the first update is the full tree"
        );
        Self {
            updates,
            root,
            root_node: first.tree.expect("tree info").root,
            nodes: first.nodes.into_iter().collect(),
        }
    }

    /// Applies the next update and checks the tree against a full build. Returns the ids of the
    /// nodes the update sent, sorted.
    fn next(&mut self) -> Vec<NodeId> {
        let update = self.updates.next_update();
        let mut sent: Vec<NodeId> = update.nodes.iter().map(|(id, _)| *id).collect();
        sent.sort();
        let mut unique = sent.clone();
        unique.dedup();
        assert_eq!(sent, unique, "no node is sent twice in one update");
        self.nodes.extend(update.nodes);
        let mut kept = HashMap::new();
        keep_reachable(&mut self.nodes, self.root_node, &mut kept);
        self.nodes = kept;

        let full = tree_update(self.root);
        assert_eq!(update.focus, full.focus, "focus");
        let full: HashMap<NodeId, Node> = full.nodes.into_iter().collect();
        let mut differing: Vec<_> = full
            .iter()
            .filter(|(id, node)| self.nodes.get(id) != Some(*node))
            .map(|(id, _)| *id)
            .collect();
        differing.extend(self.nodes.keys().filter(|id| !full.contains_key(id)));
        assert!(
            differing.is_empty(),
            "the stream's tree differs from a full build at {differing:?}\nsent {sent:?}"
        );
        sent
    }

    fn node(&self, view: ViewId) -> Option<&Node> {
        self.nodes.get(&view.accesskit_id())
    }
}

fn keep_reachable(from: &mut HashMap<NodeId, Node>, id: NodeId, into: &mut HashMap<NodeId, Node>) {
    let Some(node) = from.remove(&id) else {
        return;
    };
    let children = node.children().to_vec();
    into.insert(id, node);
    for child in children {
        keep_reachable(from, child, into);
    }
}

fn ids(views: &[ViewId]) -> Vec<NodeId> {
    let mut ids: Vec<NodeId> = views.iter().map(ViewId::accesskit_id).collect();
    ids.sort();
    ids
}

fn sized() -> Empty {
    Empty::new().style(|s| s.size(10.0, 10.0))
}

/// A fixed-size column, so a change inside one child moves nothing else.
fn column<V: IntoView + 'static>(children: impl IntoIterator<Item = V>) -> Stack {
    Stack::vertical()
        .children(children.into_iter().collect::<Vec<_>>())
        .style(|s| s.size(200.0, 200.0).items_start())
}

fn middle(rect: Rect) -> Point {
    Point::new((rect.x0 + rect.x1) / 2.0, (rect.y0 + rect.y1) / 2.0)
}

fn centre_of_role(harness: &HeadlessHarness, role: Role) -> Point {
    let update = tree_update(harness.root_id());
    let (id, _) = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == role)
        .unwrap_or_else(|| panic!("a {role:?} node"));
    middle(composed_bounds(&update, *id).expect("bounds"))
}

// No change

#[test]
#[serial]
fn a_frame_with_no_change_sends_no_nodes() {
    let root = TestRoot::new();
    let view = column([sized(), sized()]);
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    let mut stream = Stream::new(&harness);

    harness.rebuild();
    assert_eq!(stream.next(), vec![]);
    assert_eq!(stream.next(), vec![], "nor does a call with no frame");
}

#[test]
#[serial]
fn a_style_or_layout_value_set_to_its_current_value_rebuilds_nothing() {
    let root = TestRoot::new();
    let width = RwSignal::new(40.0);
    let runs = Rc::new(Cell::new(0));
    let counted = runs.clone();
    let view = Empty::new()
        .style(move |s| s.size(width.get(), 10.0).set_disabled(false))
        .semantics(move |_| counted.set(counted.get() + 1));
    let mut harness = HeadlessHarness::new_with_size(root, column([view]), 300.0, 300.0);
    let mut stream = Stream::new(&harness);
    let before = runs.get();

    width.set(40.0);
    harness.rebuild();
    let update = stream.updates.next_update();
    assert!(update.nodes.is_empty(), "{:?}", update.nodes);
    assert_eq!(runs.get(), before, "the modifier did not run");
}

// One test per rebuild input

#[test]
#[serial]
fn a_signal_read_in_a_modifier_rebuilds_that_node_only() {
    let root = TestRoot::new();
    let name = RwSignal::new("one".to_string());
    let view = sized().semantics(move |node| node.set_label(name.get()));
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, column([view, sized()]), 300.0, 300.0);
    let mut stream = Stream::new(&harness);

    name.set("two".to_string());
    assert_eq!(stream.next(), ids(&[id]), "without a frame");
    assert_eq!(stream.node(id).unwrap().label(), Some("two"));
    harness.rebuild();
    assert_eq!(stream.next(), vec![]);
}

#[test]
#[serial]
fn an_update_message_rebuilds_that_views_node_only() {
    let root = TestRoot::new();
    let text = RwSignal::new("one");
    let view = Label::new(move || text.get()).style(|s| s.width(100.0));
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(
        root,
        column([sized().into_any(), view.into_any()]),
        300.0,
        300.0,
    );
    let mut stream = Stream::new(&harness);

    text.set("two");
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[id]));
    assert_eq!(stream.node(id).unwrap().value(), Some("two"));
}

#[test]
#[serial]
fn disabled_toggled_through_style_rebuilds_that_node_only() {
    let root = TestRoot::new();
    let disabled = RwSignal::new(false);
    let view = sized().style(move |s| s.set_disabled(disabled.get()));
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, column([view, sized()]), 300.0, 300.0);
    let mut stream = Stream::new(&harness);

    disabled.set(true);
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[id]));
    assert!(stream.node(id).unwrap().is_disabled());
}

#[test]
#[serial]
fn a_size_change_rebuilds_that_node_only() {
    let root = TestRoot::new();
    let width = RwSignal::new(10.0);
    let view = Empty::new().style(move |s| s.size(width.get(), 10.0));
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, column([sized(), view]), 300.0, 300.0);
    let mut stream = Stream::new(&harness);

    width.set(30.0);
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[id]));
    assert_eq!(
        stream.node(id).unwrap().bounds(),
        Some(Rect::new(0.0, 0.0, 30.0, 10.0)),
        "a node's bounds are its own rect in its own space"
    );
}

#[test]
#[serial]
fn a_position_change_rebuilds_that_node_only_and_not_its_children() {
    let root = TestRoot::new();
    let left = RwSignal::new(0.0);
    let child = sized();
    let child_id = child.id();
    let view = Stack::new()
        .children(child)
        .style(move |s| s.size(40.0, 40.0).margin_left(left.get()));
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, column([view]), 300.0, 300.0);
    let mut stream = Stream::new(&harness);

    left.set(25.0);
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[id]));
    let update = tree_update(harness.root_id());
    assert_eq!(
        composed_bounds(&update, child_id.accesskit_id()).map(|b| b.x0),
        Some(25.0),
        "the child moved with it"
    );
}

#[test]
#[serial]
fn request_semantics_rebuilds_that_node_only() {
    let root = TestRoot::new();
    let name = Rc::new(RefCell::new("one".to_string()));
    let read = name.clone();
    let view = sized().semantics(move |node| node.set_label(read.borrow().clone()));
    let id = view.id();
    let harness = HeadlessHarness::new_with_size(root, column([view, sized()]), 300.0, 300.0);
    let mut stream = Stream::new(&harness);

    *name.borrow_mut() = "two".to_string();
    let update = stream.updates.next_update();
    assert!(update.nodes.is_empty(), "no input of its changed");
    id.request_semantics();
    assert_eq!(stream.next(), ids(&[id]));
    assert_eq!(stream.node(id).unwrap().label(), Some("two"));
    drop(harness);
}

#[test]
#[serial]
fn a_wheel_scroll_rebuilds_the_scroll_and_its_content_only() {
    let root = TestRoot::new();
    let rows = (0..50).map(|i| Label::new(format!("row {i}")).style(|s| s.height(20.0)));
    let content = Stack::vertical().children(rows);
    let content_id = content.id();
    let scroll = Scroll::new(content).style(|s| s.size(200.0, 100.0));
    let scroll_id = scroll.id();
    let mut harness = HeadlessHarness::new_with_size(root, scroll, 300.0, 300.0);
    let mut stream = Stream::new(&harness);

    harness.scroll_down(50.0, 50.0, 20.0);
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[scroll_id, content_id]));
    assert!(stream.node(scroll_id).unwrap().scroll_y().unwrap() > 0.0);
}

#[test]
#[serial]
fn removing_a_child_rebuilds_its_parent_only_and_drops_the_childs_node() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec![1, 2, 3]);
    let list = Stack::new()
        .keyed_children(move || items.get(), |item| *item, |_| sized())
        .style(|s| s.flex_col().size(100.0, 100.0));
    let list_id = list.id();
    let mut harness = HeadlessHarness::new_with_size(root, list, 300.0, 300.0);
    let mut stream = Stream::new(&harness);
    let last = list_id.children()[2];

    items.set(vec![1, 2]);
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[list_id]));
    assert!(
        stream.node(last).is_none(),
        "the removed view's node is gone"
    );
}

#[test]
#[serial]
fn hiding_a_view_rebuilds_its_parent_only() {
    let root = TestRoot::new();
    let hidden = RwSignal::new(false);
    let view = Stack::new()
        .children(sized())
        .style(move |s| s.apply_if(hidden.get(), |s| s.hide()));
    let id = view.id();
    let parent = column([sized().into_any(), view.into_any()]);
    let parent_id = parent.id();
    let mut harness = HeadlessHarness::new_with_size(root, parent, 300.0, 300.0);
    let mut stream = Stream::new(&harness);

    hidden.set(true);
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[parent_id]));
    assert!(stream.node(id).is_none());
}

#[test]
#[serial]
fn reordering_children_rebuilds_their_parent_only() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec![1, 2, 3]);
    let list = Stack::new()
        .keyed_children(
            move || items.get(),
            |item| *item,
            |_| Empty::new().style(|s| s.absolute().inset(0.0)),
        )
        .style(|s| s.size(100.0, 100.0));
    let list_id = list.id();
    let mut harness = HeadlessHarness::new_with_size(root, list, 300.0, 300.0);
    let mut stream = Stream::new(&harness);
    let before = list_id.children();

    items.set(vec![3, 2, 1]);
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[list_id]));
    let after: Vec<NodeId> = stream.node(list_id).unwrap().children().to_vec();
    let reversed: Vec<NodeId> = before.iter().rev().map(ViewId::accesskit_id).collect();
    assert_eq!(after, reversed);
}

#[test]
#[serial]
fn adding_a_child_sends_its_parent_and_the_childs_visible_subtree() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec![1]);
    let list = Stack::new()
        .keyed_children(
            move || items.get(),
            |item| *item,
            |_| {
                Stack::new()
                    .children((
                        sized(),
                        sized().style(|s| s.hide()),
                        Stack::new().children(sized()),
                    ))
                    .style(|s| s.flex_col())
            },
        )
        .style(|s| s.flex_col().size(100.0, 100.0));
    let list_id = list.id();
    let mut harness = HeadlessHarness::new_with_size(root, list, 300.0, 300.0);
    let mut stream = Stream::new(&harness);

    items.set(vec![1, 2]);
    harness.rebuild();
    let added = list_id.children()[1];
    let [first, _hidden, container] = added.children()[..] else {
        panic!("three children");
    };
    let inner = container.children()[0];
    assert_eq!(
        stream.next(),
        ids(&[list_id, added, first, container, inner])
    );
}

#[test]
#[serial]
fn showing_a_view_sends_its_parent_and_its_visible_subtree() {
    let root = TestRoot::new();
    let hidden = RwSignal::new(true);
    let inner = sized();
    let inner_id = inner.id();
    let view = Stack::new()
        .children(inner)
        .style(move |s| s.apply_if(hidden.get(), |s| s.hide()));
    let id = view.id();
    let parent = column([sized().into_any(), view.into_any()]);
    let parent_id = parent.id();
    let mut harness = HeadlessHarness::new_with_size(root, parent, 300.0, 300.0);
    let mut stream = Stream::new(&harness);
    assert!(stream.node(id).is_none());

    hidden.set(false);
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[parent_id, id, inner_id]));
}

#[test]
#[serial]
fn a_title_change_rebuilds_the_root_only() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(root, column([sized()]), 300.0, 300.0);
    let mut stream = Stream::new(&harness);

    Window::current().set_title("Settings");
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[harness.root_id()]));
    assert_eq!(
        stream.node(harness.root_id()).unwrap().label(),
        Some("Settings")
    );
}

#[test]
#[serial]
fn a_scale_change_rebuilds_the_root_only() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(root, column([sized()]), 300.0, 300.0);
    let mut stream = Stream::new(&harness);

    harness.set_scale(2.0);
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[harness.root_id()]));
    let transform = stream.node(harness.root_id()).unwrap().transform().copied();
    assert_eq!(transform.map(|t| t.as_coeffs()[0]), Some(2.0));
}

#[test]
#[serial]
fn moving_a_child_to_another_parent_sends_both_parents_and_the_child_alone() {
    let root = TestRoot::new();
    let inner = sized();
    let inner_id = inner.id();
    let child = Stack::new().children(inner);
    let child_id = child.id();
    let first = Stack::new()
        .children((child,))
        .style(|s| s.size(100.0, 40.0));
    let first_id = first.id();
    let second = Stack::new()
        .children((sized(),))
        .style(|s| s.size(100.0, 40.0));
    let second_id = second.id();
    let view = Stack::new()
        .children((first, second))
        .style(|s| s.flex_col());
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    let mut stream = Stream::new(&harness);

    let mut kept = second_id.children();
    kept.push(child_id);
    second_id.set_children_ids(kept);
    first_id.set_children_ids(Vec::new());
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[first_id, second_id, child_id]));
    assert!(stream.node(inner_id).is_some(), "the child's subtree stays");
}

#[test]
#[serial]
fn a_box_placed_away_from_its_parent_view_keeps_its_window_rect_as_that_parent_moves() {
    let root = TestRoot::new();
    let left = RwSignal::new(100.0);
    let corner = Empty::new().style(|s| {
        s.position(floem::taffy::Position::Fixed)
            .inset_left(10.0)
            .inset_top(20.0)
            .size(30.0, 30.0)
    });
    let corner_id = corner.id();
    let holder = Stack::new().children((corner,)).style(move |s| {
        s.absolute()
            .inset_left(left.get())
            .inset_top(100.0)
            .size(150.0, 150.0)
    });
    let holder_id = holder.id();
    let view = Stack::new()
        .children((holder,))
        .style(|s| s.size(300.0, 300.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();
    let mut stream = Stream::new(&harness);
    let corner_rect = |harness: &HeadlessHarness| {
        composed_bounds(&tree_update(harness.root_id()), corner_id.accesskit_id())
    };
    assert_eq!(
        corner_rect(&harness),
        Some(Rect::new(10.0, 20.0, 40.0, 50.0))
    );

    left.set(60.0);
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[holder_id, corner_id]));
    assert_eq!(
        corner_rect(&harness),
        Some(Rect::new(10.0, 20.0, 40.0, 50.0))
    );
}

#[test]
#[serial]
fn dropping_one_windows_stream_leaves_another_windows_stream_tracking() {
    let first = HeadlessHarness::new_with_size(TestRoot::new(), sized(), 300.0, 300.0);
    // A view takes the root made last as its window's, so the second root comes first.
    let second_root = TestRoot::new();
    let name = RwSignal::new("one".to_string());
    let view = sized().semantics(move |node| node.set_label(name.get()));
    let id = view.id();
    let second = HeadlessHarness::new_with_size(second_root, column([view]), 300.0, 300.0);
    let first_stream = TreeUpdates::new(first.root_id());
    let mut second_stream = Stream::new(&second);

    name.set("two".to_string());
    drop(first_stream);
    assert_eq!(
        second_stream.next(),
        ids(&[id]),
        "a change made before the drop"
    );
    name.set("three".to_string());
    assert_eq!(second_stream.next(), ids(&[id]), "a change made after it");
}

#[test]
#[serial]
fn one_windows_update_keeps_another_windows_changes_for_it() {
    let first = HeadlessHarness::new_with_size(TestRoot::new(), sized(), 300.0, 300.0);
    // A view takes the root made last as its window's, so the second root comes first.
    let second_root = TestRoot::new();
    let name = RwSignal::new("one".to_string());
    let view = sized().semantics(move |node| node.set_label(name.get()));
    let id = view.id();
    let second = HeadlessHarness::new_with_size(second_root, column([view]), 300.0, 300.0);
    let mut first_stream = TreeUpdates::new(first.root_id());
    first_stream.next_update();
    let mut second_stream = Stream::new(&second);

    name.set("two".to_string());
    assert!(first_stream.next_update().nodes.is_empty());
    assert_eq!(second_stream.next(), ids(&[id]));
    assert_eq!(second_stream.node(id).unwrap().label(), Some("two"));
}

// Hidden views

#[test]
#[serial]
fn a_hidden_views_signal_change_is_left_out_until_it_is_shown() {
    let root = TestRoot::new();
    let hidden = RwSignal::new(true);
    let name = RwSignal::new("one".to_string());
    let view = sized()
        .semantics(move |node| node.set_label(name.get()))
        .style(move |s| s.apply_if(hidden.get(), |s| s.hide()));
    let id = view.id();
    let parent = column([sized().into_any(), view.into_any()]);
    let parent_id = parent.id();
    let mut harness = HeadlessHarness::new_with_size(root, parent, 300.0, 300.0);
    let mut stream = Stream::new(&harness);

    name.set("two".to_string());
    harness.rebuild();
    assert_eq!(stream.next(), vec![]);

    hidden.set(false);
    harness.rebuild();
    assert_eq!(stream.next(), ids(&[parent_id, id]));
    assert_eq!(stream.node(id).unwrap().label(), Some("two"));
}

#[test]
#[serial]
fn without_a_stream_a_changed_signal_does_not_run_a_modifier_that_read_it() {
    let root = TestRoot::new();
    let name = RwSignal::new("one".to_string());
    let runs = Rc::new(Cell::new(0));
    let counted = runs.clone();
    let view = sized().semantics(move |node| {
        counted.set(counted.get() + 1);
        node.set_label(name.get());
    });
    let mut harness = HeadlessHarness::new_with_size(root, column([view]), 300.0, 300.0);

    let stream = TreeUpdates::new(harness.root_id());
    drop(stream);
    let before = runs.get();
    name.set("two".to_string());
    harness.rebuild();
    assert_eq!(runs.get(), before);
}

// Streams

/// One way to change [`Changeable`]'s view, and the nodes it sends.
struct Change {
    what: &'static str,
    apply: Box<dyn Fn()>,
    sent: Vec<NodeId>,
}

/// A view whose node a signal, a size and a hide each change, and three ways to change it.
struct Changeable {
    id: ViewId,
    parent: ViewId,
    name: RwSignal<String>,
    width: RwSignal<f64>,
    hidden: RwSignal<bool>,
}

impl Changeable {
    fn harness() -> (HeadlessHarness, Self) {
        let root = TestRoot::new();
        let name = RwSignal::new("one".to_string());
        let width = RwSignal::new(10.0);
        let hidden = RwSignal::new(false);
        let view = Empty::new()
            .semantics(move |node| node.set_label(name.get()))
            .style(move |s| {
                s.size(width.get(), 10.0)
                    .apply_if(hidden.get(), |s| s.hide())
            });
        let id = view.id();
        let parent = column([sized().into_any(), view.into_any()]);
        let parent_id = parent.id();
        let harness = HeadlessHarness::new_with_size(root, parent, 300.0, 300.0);
        let changeable = Self {
            id,
            parent: parent_id,
            name,
            width,
            hidden,
        };
        (harness, changeable)
    }

    /// Each change in turn, and the nodes each sends.
    fn changes(&self) -> Vec<Change> {
        let (name, width, hidden) = (self.name, self.width, self.hidden);
        vec![
            Change {
                what: "a signal read by a modifier",
                apply: Box::new(move || name.set("two".to_string())),
                sent: ids(&[self.id]),
            },
            Change {
                what: "a size change",
                apply: Box::new(move || width.set(30.0)),
                sent: ids(&[self.id]),
            },
            Change {
                what: "a hide",
                apply: Box::new(move || hidden.set(true)),
                sent: ids(&[self.parent]),
            },
        ]
    }
}

#[test]
#[serial]
fn two_streams_for_a_window_each_get_a_change_made_after_both_in_either_order() {
    for first_reads_first in [true, false] {
        let (mut harness, changeable) = Changeable::harness();
        let mut first = Stream::new(&harness);
        let mut second = Stream::new(&harness);
        for Change { what, apply, sent } in changeable.changes() {
            apply();
            harness.rebuild();
            let (a, b) = if first_reads_first {
                (&mut first, &mut second)
            } else {
                (&mut second, &mut first)
            };
            assert_eq!(a.next(), sent, "{what}: the stream read first");
            assert_eq!(b.next(), sent, "{what}: the stream read second");
            assert_eq!(a.next(), vec![], "{what}: once, to the stream read first");
            assert_eq!(b.next(), vec![], "{what}: once, to the stream read second");
        }
    }
}

#[test]
#[serial]
fn a_stream_made_after_a_change_starts_with_a_full_tree_while_the_other_gets_only_the_change() {
    let (mut harness, changeable) = Changeable::harness();
    let mut first = Stream::new(&harness);
    for Change { what, apply, sent } in changeable.changes() {
        apply();
        harness.rebuild();
        // Stream::new checks that the new stream's first update is the full tree.
        let mut second = Stream::new(&harness);
        assert_eq!(first.next(), sent, "{what}");
        assert_eq!(
            second.next(),
            vec![],
            "{what}: the full tree already held it"
        );
    }
}

#[test]
#[serial]
fn dropping_one_of_two_streams_leaves_the_other_getting_changes() {
    for drop_first in [true, false] {
        let (mut harness, changeable) = Changeable::harness();
        let first = Stream::new(&harness);
        let second = Stream::new(&harness);
        let mut kept = if drop_first {
            drop(first);
            second
        } else {
            drop(second);
            first
        };
        for Change { what, apply, sent } in changeable.changes() {
            apply();
            harness.rebuild();
            assert_eq!(kept.next(), sent, "{what}");
        }
    }
}

#[test]
#[serial]
fn after_a_stream_is_dropped_a_new_one_starts_with_a_full_tree() {
    let root = TestRoot::new();
    let harness = HeadlessHarness::new_with_size(root, column([sized(), sized()]), 300.0, 300.0);
    let mut first = TreeUpdates::new(harness.root_id());
    first.next_update();
    drop(first);

    let mut second = TreeUpdates::new(harness.root_id());
    assert_eq!(second.next_update(), tree_update(harness.root_id()));
}

// Built-in views' own input, checked by floem_test's tree

fn value_of(harness: &HeadlessHarness, role: Role) -> Option<String> {
    let tree = harness.accessibility_tree();
    tree.get_by_role(role).value()
}

#[test]
#[serial]
fn typing_into_a_text_input_reaches_the_tree() {
    let root = TestRoot::new();
    let text = RwSignal::new(String::new());
    let input = TextInput::new_rw(text).style(|s| s.width(200.0));
    let mut harness = HeadlessHarness::new_with_size(root, input, 300.0, 300.0);
    assert_eq!(value_of(&harness, Role::TextInput).as_deref(), Some(""));

    let at = centre_of_role(&harness, Role::TextInput);
    harness.click(at.x, at.y);
    harness.type_text("Ada");
    harness.rebuild();
    assert_eq!(value_of(&harness, Role::TextInput).as_deref(), Some("Ada"));

    text.set("Grace".into());
    harness.rebuild();
    assert_eq!(
        value_of(&harness, Role::TextInput).as_deref(),
        Some("Grace")
    );
}

#[test]
#[serial]
fn typing_into_a_text_editor_reaches_the_tree() {
    let root = TestRoot::new();
    let editor = TextEditor::new("abc").style(|s| s.size(200.0, 100.0));
    let mut harness = HeadlessHarness::new_with_size(root, editor, 300.0, 300.0);
    assert_eq!(
        value_of(&harness, Role::MultilineTextInput).as_deref(),
        Some("abc")
    );

    let at = centre_of_role(&harness, Role::MultilineTextInput);
    harness.click(at.x, at.y);
    harness.type_text("x");
    harness.rebuild();
    let value = value_of(&harness, Role::MultilineTextInput).unwrap();
    assert_eq!(value.len(), 4, "one character typed: {value:?}");
}

#[test]
#[serial]
fn a_wheel_scroll_reaches_the_tree() {
    let root = TestRoot::new();
    let view = Scroll::new(Empty::new().style(|s| s.min_size(300.0, 400.0)))
        .style(|s| s.size(100.0, 100.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    let scroll_y = |harness: &HeadlessHarness| {
        let tree = harness.accessibility_tree();
        tree.get_by_role(Role::ScrollView).data().scroll_y()
    };
    assert_eq!(scroll_y(&harness), Some(0.0));

    harness.scroll_down(50.0, 50.0, 30.0);
    harness.rebuild();
    assert!(scroll_y(&harness).unwrap() > 0.0);
}

#[test]
#[serial]
fn a_slider_drag_reaches_the_tree() {
    let root = TestRoot::new();
    let value = RwSignal::new(0.0);
    let slider = Slider::new_ranged(move || value.get(), 0.0..=100.0)
        .on_event_stop(SliderChanged::listener(), move |_, state: &SliderState| {
            value.set(state.value)
        })
        .style(|s| s.width(200.0).height(20.0));
    let mut harness = HeadlessHarness::new_with_size(root, slider, 300.0, 300.0);
    let numeric = |harness: &HeadlessHarness| {
        let tree = harness.accessibility_tree();
        tree.get_by_role(Role::Slider).data().numeric_value()
    };
    assert_eq!(numeric(&harness), Some(0.0));

    let at = centre_of_role(&harness, Role::Slider);
    harness.pointer_down(at.x - 50.0, at.y);
    harness.rebuild();
    harness.pointer_move(at.x, at.y);
    harness.rebuild();
    harness.pointer_up(at.x, at.y);
    harness.rebuild();
    let moved = numeric(&harness).unwrap();
    assert!(moved > 0.0, "{moved}");
    assert_eq!(Some(moved), Some(value.get_untracked()));
}

#[test]
#[serial]
fn a_dropdown_pick_reaches_the_tree() {
    let root = TestRoot::new();
    let value = RwSignal::new("apple");
    let dropdown =
        Dropdown::new_rw(value, vec!["apple", "banana", "cherry"]).style(|s| s.width(150.0));
    let mut harness = HeadlessHarness::new_with_size(root, dropdown, 300.0, 300.0);
    assert_eq!(value_of(&harness, Role::ComboBox).as_deref(), Some("apple"));

    let at = centre_of_role(&harness, Role::ComboBox);
    harness.click(at.x, at.y);
    harness.rebuild();
    let update = tree_update(harness.root_id());
    let banana = update
        .nodes
        .iter()
        .filter(|(_, node)| node.role() == Role::ListBoxOption)
        .nth(1)
        .map(|(id, _)| *id)
        .expect("an open list with a second row");
    let at = middle(composed_bounds(&update, banana).expect("bounds"));
    harness.click(at.x, at.y);
    harness.rebuild();
    assert_eq!(value.get_untracked(), "banana");
    assert_eq!(
        value_of(&harness, Role::ComboBox).as_deref(),
        Some("banana")
    );
}

#[test]
#[serial]
fn a_checkbox_click_reaches_the_tree() {
    let root = TestRoot::new();
    let checked = RwSignal::new(false);
    let checkbox = Checkbox::new_rw(checked).label(|| "Wrap");
    let mut harness = HeadlessHarness::new_with_size(root, checkbox, 300.0, 300.0);
    let toggled = |harness: &HeadlessHarness| {
        let tree = harness.accessibility_tree();
        tree.get_by_role(Role::CheckBox).toggled()
    };
    assert_eq!(toggled(&harness), Some(Toggled::False));

    let at = centre_of_role(&harness, Role::CheckBox);
    harness.click(at.x, at.y);
    harness.rebuild();
    assert!(checked.get_untracked());
    assert_eq!(toggled(&harness), Some(Toggled::True));
}

// Coordinates

#[test]
#[serial]
fn in_a_scrolled_scroll_a_nodes_transform_is_its_place_in_its_parents_space() {
    let root = TestRoot::new();
    let item = Empty::new().style(|s| s.size(40.0, 20.0));
    let item_id = item.id();
    let content = Stack::new()
        .children((Empty::new().style(|s| s.size(40.0, 150.0)), item))
        .style(|s| s.flex_col().items_start().min_height(300.0));
    let content_id = content.id();
    let view = Scroll::new(content)
        .scroll_to(|| Some(Point::new(0.0, 100.0)))
        .style(|s| s.size(100.0, 100.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();
    let update = tree_update(harness.root_id());
    let node = |view: ViewId| -> &Node {
        &update
            .nodes
            .iter()
            .find(|(id, _)| *id == view.accesskit_id())
            .expect("the node")
            .1
    };

    let offset = |view| {
        node(view)
            .transform()
            .map(|t| (t.as_coeffs()[4], t.as_coeffs()[5]))
    };
    assert_eq!(offset(content_id), Some((0.0, -100.0)), "scrolled by 100");
    assert_eq!(offset(item_id), Some((0.0, 150.0)), "laid out at y 150");
    assert_eq!(
        node(item_id).bounds(),
        Some(Rect::new(0.0, 0.0, 40.0, 20.0))
    );
    assert_eq!(
        composed_bounds(&update, item_id.accesskit_id()),
        Some(Rect::new(0.0, 50.0, 40.0, 70.0))
    );
}

fn window_rect(view: ViewId) -> Rect {
    let rect = view.visual_rect_no_clip();
    Rect::new(rect.x0, rect.y0, rect.x1, rect.y1)
}

/// Every node's composed bounds equal its view's unclipped rect in window logical coordinates.
fn assert_composed_bounds_are_window_rects(update: &TreeUpdate) {
    for (id, _) in &update.nodes {
        let view = ViewId::from_accesskit_id(*id).expect("a live view");
        assert_eq!(
            composed_bounds(update, *id),
            Some(window_rect(view)),
            "{view:?}"
        );
    }
}

#[test]
#[serial]
fn every_built_in_views_composed_bounds_are_its_window_rect_scrolled_and_at_scale_two() {
    let root = TestRoot::new();
    let rows = (0..20).map(|i| Label::new(format!("row {i}")).style(|s| s.height(20.0)));
    let gallery = Stack::vertical()
        .children([
            Label::new("label").into_any(),
            Button::new().children("button").into_any(),
            Checkbox::new_rw(RwSignal::new(true))
                .label(|| "check")
                .into_any(),
            Slider::new_ranged(|| 30.0, 0.0..=100.0)
                .style(|s| s.width(100.0))
                .into_any(),
            TextInput::new_rw(RwSignal::new("text".to_string())).into_any(),
            TextEditor::new("one\ntwo")
                .style(|s| s.size(100.0, 40.0))
                .into_any(),
            Dropdown::new_rw(RwSignal::new("a"), vec!["a", "b"]).into_any(),
            Scroll::new(Stack::vertical().children(rows))
                .scroll_to(|| Some(Point::new(0.0, 60.0)))
                .style(|s| s.size(100.0, 60.0))
                .into_any(),
        ])
        .style(|s| s.padding(7.0).translate_x(3.0));
    let mut harness = HeadlessHarness::new_with_size(root, gallery, 400.0, 600.0);
    harness.set_scale(2.0);
    harness.rebuild();

    assert_composed_bounds_are_window_rects(&tree_update(harness.root_id()));
}

#[test]
#[serial]
fn the_trees_check_panics_with_a_node_the_stream_left_stale() {
    let root = TestRoot::new();
    let value = Rc::new(Cell::new(0));
    let read = value.clone();
    let view = sized().semantics(move |node| node.set_value(format!("value {}", read.get())));
    let view_id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.accessibility_tree();

    value.set(1);
    harness.rebuild();
    let panic = catch_unwind(AssertUnwindSafe(|| harness.accessibility_tree()))
        .expect_err("the stream never heard of the change, so the check must fail");
    let message = panic
        .downcast_ref::<String>()
        .expect("a formatted panic message");
    assert!(
        message.contains("the update stream's tree differs from a full build"),
        "{message}"
    );
    assert!(
        message.contains(&format!("{:?}", view_id.accesskit_id())),
        "names the stale node: {message}"
    );
    assert!(
        message.contains("\"value 0\"") && message.contains("\"value 1\""),
        "shows both versions: {message}"
    );
}

#[test]
#[serial]
fn a_stream_left_unread_through_many_changes_gets_every_live_changed_node_on_its_next_read() {
    let root = TestRoot::new();
    let name = RwSignal::new(0);
    let requested = sized().semantics(move |node| node.set_label(format!("{}", name.get())));
    let requested_id = requested.id();
    let items = RwSignal::new(vec![0]);
    let list = Stack::new()
        .keyed_children(move || items.get(), |item| *item, |_| sized())
        .style(|s| s.flex_col().size(100.0, 100.0));
    let list_id = list.id();
    let mut harness = HeadlessHarness::new_with_size(
        root,
        column([requested.into_any(), list.into_any()]),
        300.0,
        300.0,
    );
    let mut stream = Stream::new(&harness);

    for round in 1..=200 {
        name.set(round);
        requested_id.request_semantics();
        items.set(vec![round]);
        harness.rebuild();
    }
    let sent = stream.next();
    for id in [requested_id, list_id, list_id.children()[0]] {
        assert!(
            sent.contains(&id.accesskit_id()),
            "{id:?} changed and is live, so the read holds it: {sent:?}"
        );
    }
    assert_eq!(stream.node(requested_id).unwrap().label(), Some("200"));
}
