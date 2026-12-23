//! The semantics tree floem builds for a window, and floem_test's queries over it.

use std::panic::{AssertUnwindSafe, catch_unwind};

use floem::accessibility::tree_update;
use floem::kurbo::Point;
use floem::taffy::Overflow;
use floem_test::accesskit::{Action, Affine, Node, NodeId, Rect, Role, TreeUpdate};
use floem_test::kittest::{NodeT, Queryable};
use floem_test::prelude::*;
use floem_test::{AccessibilityExt, TestRoot};
use serial_test::serial;

use crate::support::composed_bounds;

fn update(harness: &HeadlessHarness) -> TreeUpdate {
    tree_update(harness.root_id())
}

fn find(update: &TreeUpdate, id: ViewId) -> Option<&Node> {
    let wanted = id.accesskit_id();
    update
        .nodes
        .iter()
        .find(|(node_id, _)| *node_id == wanted)
        .map(|(_, node)| node)
}

fn node(update: &TreeUpdate, id: ViewId) -> &Node {
    find(update, id).unwrap_or_else(|| {
        let ids: Vec<NodeId> = update.nodes.iter().map(|(id, _)| *id).collect();
        panic!("no node for {id:?} ({:?}) among {ids:?}", id.accesskit_id())
    })
}

fn ids(views: &[ViewId]) -> Vec<NodeId> {
    views.iter().map(ViewId::accesskit_id).collect()
}

fn root_node(update: &TreeUpdate) -> &Node {
    let root = update
        .tree
        .as_ref()
        .expect("a full update carries tree info")
        .root;
    &update
        .nodes
        .iter()
        .find(|(id, _)| *id == root)
        .expect("the tree's root is one of its nodes")
        .1
}

fn sized() -> Empty {
    Empty::new().style(|s| s.size(10.0, 10.0))
}

// Structure

#[test]
#[serial]
fn nested_views_give_one_node_per_view_in_child_order() {
    let root = TestRoot::new();
    let (a, b, c) = (sized(), sized(), sized());
    let (a_id, b_id, c_id) = (a.id(), b.id(), c.id());
    let inner = Stack::new().children((b, c));
    let inner_id = inner.id();
    let outer = Stack::new().children((a, inner));
    let outer_id = outer.id();
    let harness = HeadlessHarness::new_with_size(root, outer, 100.0, 100.0);

    let update = update(&harness);
    assert_eq!(node(&update, outer_id).children(), ids(&[a_id, inner_id]));
    assert_eq!(node(&update, inner_id).children(), ids(&[b_id, c_id]));
    for leaf in [a_id, b_id, c_id] {
        assert!(
            node(&update, leaf).children().is_empty(),
            "{leaf:?} is a leaf"
        );
    }

    let mut ancestors = Vec::new();
    let mut at = outer_id.parent();
    while let Some(id) = at {
        ancestors.push(id);
        at = id.parent();
    }
    assert_eq!(
        update.nodes.len(),
        5 + ancestors.len(),
        "one node per view: the five built here and their ancestors {ancestors:?}"
    );
    let mut unique: Vec<NodeId> = update.nodes.iter().map(|(id, _)| *id).collect();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), update.nodes.len(), "node ids are unique");
}

#[test]
#[serial]
fn a_view_hidden_by_a_signal_leaves_the_tree_with_its_subtree_and_comes_back() {
    let root = TestRoot::new();
    let hidden = RwSignal::new(false);
    let leaf = sized();
    let leaf_id = leaf.id();
    let middle = Stack::new()
        .children(leaf)
        .style(move |s| s.apply_if(hidden.get(), |s| s.hide()));
    let middle_id = middle.id();
    let view = Stack::new().children((middle, sized()));
    let view_id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let shown = update(&harness);
    assert!(
        node(&shown, view_id)
            .children()
            .contains(&middle_id.accesskit_id())
    );
    assert_eq!(node(&shown, middle_id).children(), ids(&[leaf_id]));

    hidden.set(true);
    harness.rebuild();
    let gone = update(&harness);
    assert!(
        find(&gone, middle_id).is_none(),
        "the hidden view is not a node"
    );
    assert!(find(&gone, leaf_id).is_none(), "nor is its child");
    assert!(
        !node(&gone, view_id)
            .children()
            .contains(&middle_id.accesskit_id())
    );

    hidden.set(false);
    harness.rebuild();
    let back = update(&harness);
    assert_eq!(node(&back, view_id).children()[0], middle_id.accesskit_id());
    assert_eq!(node(&back, middle_id).children(), ids(&[leaf_id]));
}

#[test]
#[serial]
fn the_root_is_a_window_with_no_label_in_the_headless_harness() {
    let root = TestRoot::new();
    let harness = HeadlessHarness::new_with_size(root, sized(), 100.0, 100.0);

    let update = update(&harness);
    let tree = update.tree.as_ref().expect("tree info");
    assert_eq!(tree.root, harness.root_id().accesskit_id());
    assert_eq!(tree.toolkit_name.as_deref(), Some("floem"));
    assert_eq!(
        tree.toolkit_version.as_deref(),
        Some(env!("CARGO_PKG_VERSION")),
        "floem_test shares floem's workspace version"
    );
    let root = root_node(&update);
    assert_eq!(root.role(), Role::Window);
    assert_eq!(root.label(), None);
}

#[test]
#[serial]
fn the_root_transform_is_the_effective_scale() {
    let at = |os_scale: f64, window_scale: Option<f64>| {
        let root = TestRoot::new();
        let view = sized();
        let view = match window_scale {
            Some(scale) => view.window_scale(move || scale),
            None => view,
        };
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.set_scale(os_scale);
        harness.rebuild();
        root_node(&update(&harness)).transform().copied()
    };
    assert_eq!(at(1.0, None), Some(Affine::scale(1.0)), "OS scale 1");
    assert_eq!(at(2.0, None), Some(Affine::scale(2.0)), "OS scale 2");
    assert_eq!(
        at(2.0, Some(1.5)),
        Some(Affine::scale(3.0)),
        "OS scale 2 times window scale 1.5"
    );
}

// Bounds

#[test]
#[serial]
fn a_view_in_a_scrolled_scroll_reports_its_scrolled_unclipped_rect() {
    let root = TestRoot::new();
    let item = Empty::new().style(|s| s.size(40.0, 20.0));
    let item_id = item.id();
    let content = Stack::new()
        .children((
            Empty::new().style(|s| s.size(40.0, 150.0)),
            item,
            Empty::new().style(|s| s.size(40.0, 100.0)),
        ))
        .style(|s| s.flex_col().items_start());
    let view = Scroll::new(content)
        .scroll_to(|| Some(Point::new(0.0, 100.0)))
        .style(|s| s.size(100.0, 100.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    let update = update(&harness);
    assert_eq!(
        composed_bounds(&update, item_id.accesskit_id()),
        Some(Rect::new(0.0, 50.0, 40.0, 70.0)),
        "laid out at y 150, scrolled up by 100"
    );
}

#[test]
#[serial]
fn a_view_with_a_style_transform_reports_its_transformed_rect() {
    let root = TestRoot::new();
    let moved = Empty::new().style(|s| s.size(20.0, 20.0).translate_x(30.0).translate_y(5.0));
    let moved_id = moved.id();
    let view = Stack::new()
        .children(moved)
        .style(|s| s.size(100.0, 100.0).items_start().justify_start());
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let update = update(&harness);
    assert_eq!(
        composed_bounds(&update, moved_id.accesskit_id()),
        Some(Rect::new(30.0, 5.0, 50.0, 25.0))
    );
}

// Ids

#[test]
#[serial]
fn a_view_id_round_trips_through_its_node_id() {
    let root = TestRoot::new();
    let view = sized();
    let id = view.id();
    let _harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    assert_eq!(ViewId::from_accesskit_id(id.accesskit_id()), Some(id));
}

#[test]
#[serial]
fn a_removed_views_node_id_converts_to_nothing() {
    let root = TestRoot::new();
    let view = sized();
    let id = view.id();
    let _harness =
        HeadlessHarness::new_with_size(root, Stack::new().children((view,)), 100.0, 100.0);
    let node_id = id.accesskit_id();

    id.remove();
    assert_eq!(ViewId::from_accesskit_id(node_id), None);
}

// Generic fill

#[test]
#[serial]
fn a_plain_view_is_a_generic_container_with_its_bounds_and_nothing_else() {
    let root = TestRoot::new();
    let view = Empty::new().style(|s| s.size(30.0, 20.0));
    let id = view.id();
    let harness = HeadlessHarness::new_with_size(
        root,
        Stack::new()
            .children(view)
            .style(|s| s.items_start().justify_start()),
        100.0,
        100.0,
    );

    let update = update(&harness);
    let node = node(&update, id);
    assert_eq!(node.role(), Role::GenericContainer);
    assert_eq!(node.bounds(), Some(Rect::new(0.0, 0.0, 30.0, 20.0)));
    assert!(!node.is_disabled());
    assert_eq!(node.is_selected(), None);
    assert!(!node.supports_action(Action::Focus));
    assert!(!node.supports_action(Action::Click));
    assert!(!node.clips_children());
}

#[test]
#[serial]
fn a_disabled_view_is_disabled() {
    let root = TestRoot::new();
    let view = sized().style(|s| s.set_disabled(true));
    let id = view.id();
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    assert!(node(&update(&harness), id).is_disabled());
}

#[test]
#[serial]
fn a_view_selected_by_its_style_is_selected() {
    let root = TestRoot::new();
    let view = sized().style(|s| s.set_selected(true));
    let id = view.id();
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    assert_eq!(node(&update(&harness), id).is_selected(), Some(true));
}

#[test]
#[serial]
fn a_focusable_view_supports_focus() {
    let root = TestRoot::new();
    let view = sized().style(|s| s.focusable());
    let id = view.id();
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    assert!(node(&update(&harness), id).supports_action(Action::Focus));
}

#[test]
#[serial]
fn a_view_with_an_action_supports_click() {
    let root = TestRoot::new();
    let view = sized().on_click(|_| {});
    let id = view.id();
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    assert!(node(&update(&harness), id).supports_action(Action::Click));
}

#[test]
#[serial]
fn a_clipping_view_clips_its_children() {
    let root = TestRoot::new();
    let view = Stack::new()
        .children(sized())
        .style(|s| s.size(50.0, 50.0).overflow_x(Overflow::Hidden));
    let id = view.id();
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    assert!(node(&update(&harness), id).clips_children());
}

// Focus

#[test]
#[serial]
fn the_tree_focus_follows_request_focus() {
    let root = TestRoot::new();
    let first = sized().style(|s| s.focusable());
    let second = sized().style(|s| s.focusable());
    let (first_id, second_id) = (first.id(), second.id());
    let mut harness =
        HeadlessHarness::new_with_size(root, Stack::new().children((first, second)), 100.0, 100.0);

    assert_eq!(
        update(&harness).focus,
        harness.root_id().accesskit_id(),
        "nothing focused"
    );

    second_id.request_focus();
    harness.rebuild();
    assert_eq!(update(&harness).focus, second_id.accesskit_id());

    first_id.request_focus();
    harness.rebuild();
    assert_eq!(update(&harness).focus, first_id.accesskit_id());
}

#[test]
#[serial]
fn a_focused_view_then_hidden_gives_focus_to_the_root_and_the_tree_still_loads() {
    let root = TestRoot::new();
    let hidden = RwSignal::new(false);
    let view = sized().style(move |s| s.focusable().apply_if(hidden.get(), |s| s.hide()));
    let id = view.id();
    let mut harness =
        HeadlessHarness::new_with_size(root, Stack::new().children((view, sized())), 100.0, 100.0);

    id.request_focus();
    harness.rebuild();
    assert_eq!(update(&harness).focus, id.accesskit_id());

    hidden.set(true);
    harness.rebuild();
    let update = update(&harness);
    assert!(find(&update, id).is_none());
    assert_eq!(update.focus, harness.root_id().accesskit_id());

    let tree = harness.accessibility_tree();
    assert!(tree.query_by_label("anything").is_none());
}

// Authoring

struct Gauge {
    id: ViewId,
}

impl Gauge {
    fn new() -> Self {
        Self { id: ViewId::new() }
    }
}

impl View for Gauge {
    fn id(&self) -> ViewId {
        self.id
    }

    fn semantics(&self, node: &mut Node) {
        node.set_role(Role::Meter);
        node.set_numeric_value(3.0);
    }
}

#[test]
#[serial]
fn a_custom_view_fills_its_node() {
    let root = TestRoot::new();
    let view = Gauge::new();
    let id = view.id();
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let update = update(&harness);
    let node = node(&update, id);
    assert_eq!(node.role(), Role::Meter);
    assert_eq!(node.numeric_value(), Some(3.0));
    assert!(node.bounds().is_some(), "the generic fill ran first");
}

#[test]
#[serial]
fn a_modifier_overrides_the_view_and_runs_in_the_order_applied() {
    let root = TestRoot::new();
    let view = Gauge::new()
        .semantics(|node| node.set_role(Role::ProgressIndicator))
        .semantics(|node| {
            assert_eq!(
                node.role(),
                Role::ProgressIndicator,
                "the earlier modifier ran first"
            );
            node.set_label("load");
        });
    let id = view.id();
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let update = update(&harness);
    let node = node(&update, id);
    assert_eq!(node.role(), Role::ProgressIndicator);
    assert_eq!(
        node.numeric_value(),
        Some(3.0),
        "the view's own value stays"
    );
    assert_eq!(node.label(), Some("load"));
}

#[test]
#[serial]
fn a_modifier_reading_a_signal_shows_its_value_at_each_build() {
    let root = TestRoot::new();
    let name = RwSignal::new("first".to_string());
    let view = sized().semantics(move |node| node.set_label(name.get()));
    let id = view.id();
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    assert_eq!(node(&update(&harness), id).label(), Some("first"));
    name.set("second".to_string());
    assert_eq!(node(&update(&harness), id).label(), Some("second"));
}

#[test]
#[serial]
fn the_role_and_label_shorthands_set_role_and_label() {
    let root = TestRoot::new();
    let view = sized()
        .accessible_role(Role::Button)
        .accessible_label("Save");
    let id = view.id();
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let update = update(&harness);
    let node = node(&update, id);
    assert_eq!(node.role(), Role::Button);
    assert_eq!(node.label(), Some("Save"));
}

// Queries

fn text(value: &'static str) -> impl IntoView {
    sized().semantics(move |node| {
        node.set_role(Role::Label);
        node.set_value(value);
    })
}

#[test]
#[serial]
fn a_query_finds_a_node_by_role_and_label() {
    let root = TestRoot::new();
    let save = sized()
        .accessible_role(Role::Button)
        .accessible_label("Save");
    let save_id = save.id();
    let view = Stack::new().children((
        sized()
            .accessible_role(Role::Button)
            .accessible_label("Open"),
        Stack::new().children((save,)),
    ));
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let tree = harness.accessibility_tree();
    let found = tree.get_by_role_and_label(Role::Button, "Save");
    assert_eq!(found.locate().0, save_id.accesskit_id());
    assert_eq!(found.role(), Role::Button);
}

#[test]
#[serial]
fn a_button_is_named_by_a_descendant_label_node() {
    let root = TestRoot::new();
    let button = Stack::new()
        .children(Stack::new().children((text("OK"),)))
        .accessible_role(Role::Button);
    let button_id = button.id();
    let harness = HeadlessHarness::new_with_size(root, button, 100.0, 100.0);

    let tree = harness.accessibility_tree();
    let found = tree.get_by_role_and_label(Role::Button, "OK");
    assert_eq!(found.locate().0, button_id.accesskit_id());
    assert_eq!(found.label().as_deref(), Some("OK"));
    let label = tree.get_by_role(Role::Label);
    assert_eq!(label.value().as_deref(), Some("OK"));
}

#[test]
#[serial]
fn a_nodes_parent_skips_layout_views() {
    let root = TestRoot::new();
    let button = Stack::new()
        .children(Stack::new().children((text("OK"),)))
        .accessible_role(Role::Button);
    let button_id = button.id();
    let harness = HeadlessHarness::new_with_size(root, button, 100.0, 100.0);

    let tree = harness.accessibility_tree();
    let label = tree.get_by_role(Role::Label);
    let parent = label.parent().expect("the label has a parent");
    assert_eq!(parent.locate().0, button_id.accesskit_id());
    let grandparent = parent.parent().expect("the button has a parent");
    assert_eq!(grandparent.role(), Role::Window);
    assert!(grandparent.parent().is_none(), "the window is the root");
}

#[test]
#[serial]
fn a_scrolled_out_child_stays_findable() {
    let root = TestRoot::new();
    let far = sized()
        .accessible_role(Role::Button)
        .accessible_label("far");
    let content = Stack::new()
        .children((Empty::new().style(|s| s.size(10.0, 300.0)), far))
        .style(|s| s.flex_col());
    let view = Scroll::new(content).style(|s| s.size(100.0, 100.0));
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let tree = harness.accessibility_tree();
    let found = tree.get_by_label("far");
    let bounds = found.bounding_box().expect("bounds");
    assert!(
        bounds.y0 >= 300.0,
        "laid out below the viewport: {bounds:?}"
    );
}

#[test]
#[serial]
fn plain_layout_views_are_not_in_query_results() {
    let root = TestRoot::new();
    let view = Stack::new().children((
        Stack::new().children(Stack::new().children((text("one"), sized()))),
        Stack::new().children(text("two")),
    ));
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let tree = harness.accessibility_tree();
    let all: Vec<_> = tree.query_all(floem_test::kittest::By::new()).collect();
    let roles: Vec<Role> = all.iter().map(|n| n.role()).collect();
    assert_eq!(
        roles,
        vec![Role::Label, Role::Label],
        "only the two text nodes"
    );
    let values: Vec<_> = all.iter().map(|n| n.value()).collect();
    assert_eq!(values, vec![Some("one".into()), Some("two".into())]);

    let root_children: Vec<_> = tree
        .queryable_node()
        .children()
        .map(|n| n.value())
        .collect();
    assert_eq!(
        root_children,
        vec![Some("one".into()), Some("two".into())],
        "the root's children are promoted through the layout views"
    );
}

fn panic_message(f: impl FnOnce()) -> String {
    let payload = catch_unwind(AssertUnwindSafe(f)).expect_err("the query panics");
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .expect("a string panic message")
}

#[test]
#[serial]
fn a_get_with_no_match_fails_with_the_filtered_tree() {
    let root = TestRoot::new();
    let view = Stack::new().children((Stack::new().children(text("present")),));
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let tree = harness.accessibility_tree();
    let message = panic_message(|| {
        tree.get_by_label("absent");
    });
    assert!(message.contains("No nodes found"), "{message}");
    assert!(
        message.contains("\"present\""),
        "the tree is in the message: {message}"
    );
    assert!(
        !message.contains("GenericContainer"),
        "layout views are filtered out of the message: {message}"
    );

    let shown = format!("{tree:?}");
    assert!(
        shown.contains("\"present\""),
        "the tree's Debug shows its nodes: {shown}"
    );
    assert!(!shown.contains("GenericContainer"), "{shown}");
}

#[test]
#[serial]
fn a_get_with_two_matches_fails_naming_both() {
    let root = TestRoot::new();
    let a = sized()
        .accessible_role(Role::Button)
        .accessible_label("twin");
    let b = sized()
        .accessible_role(Role::Button)
        .accessible_label("twin");
    let (a_id, b_id) = (a.id(), b.id());
    let harness = HeadlessHarness::new_with_size(root, Stack::new().children((a, b)), 100.0, 100.0);

    let tree = harness.accessibility_tree();
    let message = panic_message(|| {
        tree.get_by_label("twin");
    });
    assert!(message.contains("two or more"), "{message}");
    for id in [a_id, b_id] {
        let shown = format!("{:?}", id.accesskit_id());
        assert!(message.contains(&shown), "{shown} named in: {message}");
    }
}
