//! The example driven end to end through its views: add, edit, toggle, filter and delete, and
//! which rows a change reruns.

use floem::reactive::{SignalGet, SignalWith};
use floem_store::Store;
use floem_test::accesskit::{Action, ActionRequest, Role, Toggled, TreeId};
use floem_test::kittest::Queryable;
use floem_test::prelude::*;
use floem_test::{AccessibilityExt, TestRoot};
use serial_test::serial;
use store_todos::{App, Filter, app_view};

fn harness() -> (HeadlessHarness, Store<App>) {
    let root = TestRoot::new();
    let app = Store::new(App::sample());
    let harness = HeadlessHarness::new_with_size(root, app_view(app), 600.0, 600.0);
    (harness, app)
}

fn click(harness: &mut HeadlessHarness, role: Role, label: &str) {
    let target = harness
        .accessibility_tree()
        .get_by_role_and_label(role, label)
        .locate()
        .0;
    click_node(harness, target, &format!("{role:?} {label:?}"));
}

fn click_node(harness: &mut HeadlessHarness, target: floem_test::accesskit::NodeId, what: &str) {
    let delivered = harness.perform_action(ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: target,
        data: None,
    });
    assert!(delivered, "a click on {what} delivered");
}

fn row_id(harness: &HeadlessHarness, id: u32) -> ViewId {
    let node = harness
        .accessibility_tree()
        .get_by_role_and_label(Role::ListItem, &format!("todo {id}"))
        .locate()
        .0;
    ViewId::from_accesskit_id(node).expect("a live row")
}

fn rows(harness: &HeadlessHarness) -> Vec<String> {
    harness
        .accessibility_tree()
        .get_all_by_role(Role::ListItem)
        .map(|n| n.label().unwrap_or_default())
        .collect()
}

fn titles(app: Store<App>) -> Vec<String> {
    app.todos()
        .with_untracked(|t| t.iter().map(|t| t.title.clone()).collect())
}

#[test]
#[serial]
fn deleting_the_selected_item_and_clearing_the_selection_empties_the_pane() {
    let (mut harness, app) = harness();
    click(&mut harness, Role::ListItem, "todo 2");
    assert_eq!(app.selected().get_untracked(), Some(2));
    let tree = harness.accessibility_tree();
    assert_eq!(
        tree.query_all_by_label("Write the report").count(),
        2,
        "row and pane"
    );
    assert!(tree.query_by_label("Nothing selected").is_none());
    assert!(
        tree.query_by_label("3 open, selected: Write the report")
            .is_some()
    );
    drop(tree);
    click(&mut harness, Role::Button, "Delete");
    assert_eq!(app.selected().get_untracked(), None);
    assert_eq!(rows(&harness), ["todo 1", "todo 3"]);
    let tree = harness.accessibility_tree();
    assert!(
        tree.query_by_label("Nothing selected").is_some(),
        "the pane is empty"
    );
    assert!(tree.query_by_label("Write the report").is_none());
    assert!(tree.query_by_label("2 open").is_some(), "the status line");
}

#[test]
#[serial]
fn adding_an_item_reruns_no_other_row() {
    let (mut harness, app) = harness();
    let before: Vec<ViewId> = (1..=3).map(|id| row_id(&harness, id)).collect();
    app.todos().by_key(1).done().set(true);
    harness.process_update_messages();
    assert!(
        harness.has_pending_style_change(before[0]),
        "a write to a row's item reruns that row"
    );
    harness.rebuild();

    store_todos::add(app, "Water the plants".into());
    harness.process_update_messages();
    for (id, row) in (1..).zip(&before) {
        assert!(!harness.has_pending_style_change(*row), "row {id}");
    }
    harness.rebuild();
    assert_eq!(rows(&harness), ["todo 1", "todo 2", "todo 3", "todo 4"]);
    let after: Vec<ViewId> = (1..=3).map(|id| row_id(&harness, id)).collect();
    assert_eq!(after, before, "the rows were kept");
}

#[test]
#[serial]
fn add_edit_toggle_and_filter_go_through_the_views() {
    let (mut harness, app) = harness();
    let first = harness
        .accessibility_tree()
        .get_all_by_role(Role::CheckBox)
        .next()
        .expect("a row's checkbox")
        .locate()
        .0;
    click_node(&mut harness, first, "the first row's checkbox");
    let toggled: Vec<Option<Toggled>> = harness
        .accessibility_tree()
        .get_all_by_role(Role::CheckBox)
        .map(|n| n.toggled())
        .collect();
    assert_eq!(toggled[0], Some(Toggled::True));
    assert!(app.todos().by_key(1).done().get_untracked());

    click(&mut harness, Role::Button, "Done");
    assert_eq!(app.settings().filter().get_untracked(), Filter::Done);
    assert_eq!(rows(&harness), ["todo 1"]);
    click(&mut harness, Role::Button, "Open");
    assert_eq!(rows(&harness), ["todo 2", "todo 3"]);
    click(&mut harness, Role::Button, "All");

    assert_eq!(rows(&harness), ["todo 1", "todo 2", "todo 3"]);

    click(&mut harness, Role::ListItem, "todo 3");
    let title = harness
        .accessibility_tree()
        .get_by_label("Title")
        .locate()
        .0;
    harness.perform_action(ActionRequest {
        action: Action::SetValue,
        target_tree: TreeId::ROOT,
        target_node: title,
        data: Some(floem_test::accesskit::ActionData::Value(
            "Call the electrician".into(),
        )),
    });
    click(&mut harness, Role::Button, "Rename");
    assert_eq!(
        titles(app),
        ["Buy milk", "Write the report", "Call the electrician"]
    );

    let input = harness
        .accessibility_tree()
        .get_by_label("New todo")
        .locate()
        .0;
    harness.perform_action(ActionRequest {
        action: Action::SetValue,
        target_tree: TreeId::ROOT,
        target_node: input,
        data: Some(floem_test::accesskit::ActionData::Value(
            "Water the plants".into(),
        )),
    });
    click(&mut harness, Role::Button, "Add");
    assert_eq!(app.todos().keys(), [1, 2, 3, 4]);
    assert_eq!(rows(&harness), ["todo 1", "todo 2", "todo 3", "todo 4"]);
}
