//! AccessKit action requests sent to a window, and the harness's keyboard and text input.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use floem::event::{KeyEvent, listener};
use floem::views::TextInput;
use floem::{accessibility::tree_update, event::AccessibilityAction};
use floem_test::accesskit::{Action, ActionRequest, Role, TreeId, Uuid};
use floem_test::kittest::Queryable;
use floem_test::prelude::*;
use floem_test::{AccessibilityExt, TestRoot};
use serial_test::serial;
use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

fn request(view: ViewId, action: Action) -> ActionRequest {
    ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: view.accesskit_id(),
        data: None,
    }
}

fn sized() -> Empty {
    Empty::new().style(|s| s.size(10.0, 10.0))
}

/// A focusable view counting the runs of its `.action` handler.
fn counted(runs: &Rc<Cell<u32>>) -> impl IntoView + use<> {
    let runs = runs.clone();
    sized()
        .style(|s| s.focusable())
        .on_click(move |_| runs.set(runs.get() + 1))
}

fn focus(harness: &HeadlessHarness) -> ViewId {
    ViewId::from_accesskit_id(tree_update(harness.root_id()).focus).expect("a live focus")
}

// Delivery

#[test]
#[serial]
fn a_live_enabled_target_is_delivered() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let view = counted(&runs).into_view();
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    assert!(harness.perform_action(request(id, Action::Click)));
    assert_eq!(runs.get(), 1);
}

#[test]
#[serial]
fn a_removed_views_id_is_not_delivered() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let view = counted(&runs).into_view();
    let id = view.id();
    let mut harness =
        HeadlessHarness::new_with_size(root, Stack::new().children((view,)), 100.0, 100.0);
    let stale = request(id, Action::Click);
    id.remove();

    assert!(!harness.perform_action(stale));
    assert_eq!(runs.get(), 0);
}

#[test]
#[serial]
fn a_request_for_another_tree_is_not_delivered() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let view = counted(&runs).into_view();
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let mut other_tree = request(id, Action::Click);
    other_tree.target_tree = TreeId(Uuid::from_u128(1));
    assert!(!harness.perform_action(other_tree));
    assert_eq!(runs.get(), 0);
}

#[test]
#[serial]
fn a_view_of_another_window_is_not_delivered() {
    let runs = Rc::new(Cell::new(0));
    let first_root = TestRoot::new();
    let mut first = HeadlessHarness::new_with_size(first_root, sized(), 100.0, 100.0);
    let second_root = TestRoot::new();
    let other = counted(&runs).into_view();
    let other_id = other.id();
    let mut second = HeadlessHarness::new_with_size(second_root, other, 100.0, 100.0);

    assert!(!first.perform_action(request(other_id, Action::Click)));
    second.rebuild();
    assert_eq!(runs.get(), 0);
}

#[test]
#[serial]
fn a_disabled_target_is_not_delivered_and_its_handler_does_not_run() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let view = counted(&runs).style(|s| s.set_disabled(true)).into_view();
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    assert!(!harness.perform_action(request(id, Action::Click)));
    assert_eq!(runs.get(), 0);
}

// Click

#[test]
#[serial]
fn click_runs_an_action_handler_once() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let view = counted(&runs).into_view();
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    harness.perform_action(request(id, Action::Click));
    harness.rebuild();
    assert_eq!(runs.get(), 1);
}

#[test]
#[serial]
fn a_listener_that_stops_the_action_event_keeps_the_default_from_running() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let handled = Rc::new(Cell::new(0));
    let seen = handled.clone();
    let view = counted(&runs)
        .on_event_stop(AccessibilityAction::listener(), move |_, _| {
            seen.set(seen.get() + 1)
        })
        .into_view();
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    assert!(harness.perform_action(request(id, Action::Click)));
    assert_eq!(handled.get(), 1, "the listener saw the request");
    assert_eq!(runs.get(), 0, "no synthetic click");
}

#[test]
#[serial]
fn a_listener_that_prevents_the_default_keeps_it_from_running() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let view = counted(&runs)
        .on_event_cont(AccessibilityAction::listener(), |cx, _| {
            cx.prevent_default()
        })
        .into_view();
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    assert!(harness.perform_action(request(id, Action::Click)));
    assert_eq!(runs.get(), 0, "no synthetic click");
}

#[test]
#[serial]
fn a_listener_on_an_ancestor_sees_a_request_targeted_at_a_child() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let child = counted(&runs).into_view();
    let child_id = child.id();
    let seen = Rc::new(RefCell::new(None));
    let record = seen.clone();
    let parent = Stack::new().children(child).on_event_cont(
        AccessibilityAction::listener(),
        move |_, event: &AccessibilityAction| *record.borrow_mut() = Some(event.request.clone()),
    );
    let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);

    harness.perform_action(request(child_id, Action::Click));
    assert_eq!(*seen.borrow(), Some(request(child_id, Action::Click)));
    assert_eq!(
        runs.get(),
        1,
        "a listener that continues leaves the default"
    );
}

// Focus and Blur

#[test]
#[serial]
fn focus_and_blur_move_the_tree_focus() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let view = counted(&runs).into_view();
    let id = view.id();
    let mut harness =
        HeadlessHarness::new_with_size(root, Stack::new().children((view,)), 100.0, 100.0);

    assert!(harness.perform_action(request(id, Action::Focus)));
    assert_eq!(focus(&harness), id);

    assert!(harness.perform_action(request(id, Action::Blur)));
    assert_eq!(focus(&harness), harness.root_id());
}

#[test]
#[serial]
fn blur_on_a_view_without_focus_changes_nothing() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let (a, b) = (counted(&runs).into_view(), counted(&runs).into_view());
    let (a_id, b_id) = (a.id(), b.id());
    let mut harness =
        HeadlessHarness::new_with_size(root, Stack::new().children((a, b)), 100.0, 100.0);

    harness.perform_action(request(a_id, Action::Focus));
    assert!(harness.perform_action(request(b_id, Action::Blur)));
    assert_eq!(focus(&harness), a_id);
}

// ScrollIntoView

#[test]
#[serial]
fn scroll_into_view_brings_a_scrolled_out_child_into_its_viewport() {
    let root = TestRoot::new();
    let far = Empty::new().style(|s| s.size(40.0, 20.0));
    let far_id = far.id();
    let content = Stack::new()
        .children((Empty::new().style(|s| s.size(40.0, 300.0)), far))
        .style(|s| s.flex_col());
    let view = Scroll::new(content).style(|s| s.size(100.0, 100.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let before = far_id.visual_rect_no_clip();
    assert!(before.y0 >= 100.0, "starts below the viewport: {before:?}");
    assert!(harness.perform_action(request(far_id, Action::ScrollIntoView)));

    let update = tree_update(harness.root_id());
    let bounds = crate::support::composed_bounds(&update, far_id.accesskit_id())
        .expect("the child's bounds");
    assert!(
        bounds.y0 >= 0.0 && bounds.y1 <= 100.0,
        "inside the viewport: {bounds:?}"
    );
    assert_eq!(bounds.height(), 20.0);
}

#[test]
#[serial]
fn every_node_but_the_root_lists_scroll_into_view() {
    let root = TestRoot::new();
    let view = Stack::new().children((sized(), Stack::new().children(sized())));
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let update = tree_update(harness.root_id());
    let root_id = harness.root_id().accesskit_id();
    for (id, node) in &update.nodes {
        assert_eq!(
            node.supports_action(Action::ScrollIntoView),
            *id != root_id,
            "node {id:?} ({:?})",
            node.role()
        );
    }
}

// Other actions

#[test]
#[serial]
fn an_action_with_no_default_and_no_handler_is_delivered_and_changes_nothing() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let view = counted(&runs).into_view();
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    let before = tree_update(harness.root_id());

    assert!(harness.perform_action(request(id, Action::Expand)));
    assert_eq!(runs.get(), 0);
    assert_eq!(tree_update(harness.root_id()), before);
}

#[test]
#[serial]
fn after_perform_action_the_tree_shows_a_signal_the_click_changed() {
    let root = TestRoot::new();
    let count = RwSignal::new(0);
    let view = sized()
        .on_click(move |_| count.update(|c| *c += 1))
        .accessible_role(Role::Button)
        .semantics(move |node| node.set_label(format!("pressed {}", count.get())));
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    harness.perform_action(request(id, Action::Click));
    let tree = harness.accessibility_tree();
    tree.get_by_role_and_label(Role::Button, "pressed 1");
}

// Input

#[test]
#[serial]
fn space_and_enter_on_a_focused_action_view_run_it_once_each() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let view = counted(&runs).into_view();
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    id.request_focus();
    harness.rebuild();

    harness.key_press(Key::Character(" ".into()), Code::Space, Modifiers::empty());
    assert_eq!(runs.get(), 1, "Space");
    harness.key_press(Key::Named(NamedKey::Enter), Code::Enter, Modifiers::empty());
    assert_eq!(runs.get(), 2, "Enter");
}

#[test]
#[serial]
fn a_key_press_with_ctrl_reaches_a_key_listener_with_ctrl_set() {
    let root = TestRoot::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = seen.clone();
    let view = sized().style(|s| s.focusable()).on_event_stop(
        listener::KeyDown,
        move |_, event: &KeyEvent| {
            record
                .borrow_mut()
                .push((event.key.clone(), event.modifiers))
        },
    );
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    id.request_focus();
    harness.rebuild();

    harness.key_press(Key::Character("s".into()), Code::KeyS, Modifiers::CONTROL);
    assert_eq!(
        *seen.borrow(),
        vec![(Key::Character("s".into()), Modifiers::CONTROL)]
    );
}

#[test]
#[serial]
fn key_down_and_key_up_each_send_one_event() {
    let root = TestRoot::new();
    let downs = Rc::new(Cell::new(0));
    let ups = Rc::new(Cell::new(0));
    let (d, u) = (downs.clone(), ups.clone());
    let view = sized()
        .style(|s| s.focusable())
        .on_event_cont(listener::KeyDown, move |_, _| d.set(d.get() + 1))
        .on_event_cont(listener::KeyUp, move |_, _| u.set(u.get() + 1));
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    id.request_focus();
    harness.rebuild();

    harness.key_down(Key::Character("a".into()), Code::KeyA, Modifiers::empty());
    assert_eq!((downs.get(), ups.get()), (1, 0));
    harness.key_up(Key::Character("a".into()), Code::KeyA, Modifiers::empty());
    assert_eq!((downs.get(), ups.get()), (1, 1));
}

#[test]
#[serial]
fn typed_text_reaches_a_focused_text_input() {
    let root = TestRoot::new();
    let text = RwSignal::new(String::new());
    let input = TextInput::new_rw(text).style(|s| s.size(80.0, 20.0));
    let id = input.id();
    let mut harness = HeadlessHarness::new_with_size(root, input, 100.0, 100.0);
    id.request_focus();
    harness.rebuild();

    harness.type_text("héllo");
    assert_eq!(text.get_untracked(), "héllo");
}

#[test]
#[serial]
fn typed_text_with_nothing_focused_changes_nothing() {
    let root = TestRoot::new();
    let text = RwSignal::new(String::new());
    let input = TextInput::new_rw(text).style(|s| s.size(80.0, 20.0));
    let mut harness = HeadlessHarness::new_with_size(root, input, 100.0, 100.0);

    harness.type_text("ignored");
    assert_eq!(text.get_untracked(), "");
}
