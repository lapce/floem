//! A view built under one window root and attached under another panics, naming both views,
//! and leaves the box tree as it was so teardown ends.

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use floem::ViewId;
use floem::views::{Decorators, Empty, Scroll, Stack};
use floem_test::prelude::*;
use serial_test::serial;

/// An `Empty` built under a first root, then a second root made current.
fn built_under_another_root() -> (Empty, ViewId, TestRoot) {
    let _first = TestRoot::new();
    let early = Empty::new().style(|s| s.size(10.0, 10.0));
    let early_id = early.view_id();
    (early, early_id, TestRoot::new())
}

/// Runs `attach`, which must panic, and returns the panic's message.
fn panic_message(attach: impl FnOnce()) -> String {
    let payload = catch_unwind(AssertUnwindSafe(attach))
        .expect_err("attaching a view built under another root panics");
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .expect("the panic carries a message")
}

fn assert_names_both(message: &str, child: ViewId, parent: ViewId) {
    for (what, id) in [("child", child), ("parent", parent)] {
        assert!(
            message.contains(&format!("{id:?}")),
            "the message names the {what} {id:?}: {message}"
        );
    }
    assert!(
        message.contains("must be built under the window it is shown in"),
        "the message says why: {message}"
    );
}

#[test]
#[serial]
fn children_with_a_view_built_under_another_root_panics_in_the_call() {
    let (early, early_id, root) = built_under_another_root();
    let parent = Stack::new();
    let parent_id = parent.view_id();

    let message = panic_message(|| {
        let _ = parent.children(early);
    });
    assert_names_both(&message, early_id, parent_id);

    let _harness = HeadlessHarness::new_with_size(root, Empty::new(), 100.0, 100.0);
}

#[test]
#[serial]
fn children_with_a_closure_returning_a_view_built_under_another_root_panics() {
    let (early, early_id, root) = built_under_another_root();
    let slot = Rc::new(RefCell::new(Some(early)));
    let parent =
        Stack::new().children(move || slot.borrow_mut().take().into_iter().collect::<Vec<_>>());
    let parent_id = parent.view_id();

    let message = panic_message(|| {
        let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);
        harness.rebuild();
    });
    assert_names_both(&message, early_id, parent_id);
}

#[test]
#[serial]
fn stateful_children_returning_a_view_built_under_another_root_panics() {
    let (early, early_id, root) = built_under_another_root();
    let slot = Rc::new(RefCell::new(Some(early)));
    let parent = Stack::new().stateful_children(
        || 0,
        move |_| slot.borrow_mut().take().into_iter().collect::<Vec<_>>(),
    );
    let parent_id = parent.view_id();

    let message = panic_message(|| {
        let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);
        harness.rebuild();
    });
    assert_names_both(&message, early_id, parent_id);
}

#[test]
#[serial]
fn keyed_children_returning_a_view_built_under_another_root_panics() {
    let (early, early_id, root) = built_under_another_root();
    let slot = Rc::new(RefCell::new(Some(early)));
    let parent = Stack::new().keyed_children(
        || vec![0],
        |item| *item,
        move |_| slot.borrow_mut().take().expect("one item, built once"),
    );
    let parent_id = parent.view_id();

    let message = panic_message(|| {
        let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);
        harness.rebuild();
    });
    assert_names_both(&message, early_id, parent_id);
}

#[test]
#[serial]
fn a_constructor_given_a_child_built_under_another_root_panics() {
    let (early, early_id, root) = built_under_another_root();

    let message = panic_message(|| {
        let _ = Scroll::new(early);
    });
    assert!(
        message.contains(&format!("{early_id:?}")),
        "the message names the child {early_id:?}: {message}"
    );
    assert!(
        message.contains("must be built under the window it is shown in"),
        "the message says why: {message}"
    );

    let _harness = HeadlessHarness::new_with_size(root, Empty::new(), 100.0, 100.0);
}

#[test]
#[serial]
fn set_children_on_a_mounted_view_with_a_view_built_under_another_root_panics() {
    let (early, early_id, root) = built_under_another_root();
    let parent = Stack::new().style(|s| s.size(100.0, 100.0));
    let parent_id = parent.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);
    harness.rebuild();

    let message = panic_message(|| parent_id.set_children([early]));
    assert_names_both(&message, early_id, parent_id);
    assert!(
        parent_id.children().is_empty(),
        "nothing is attached when the check fails"
    );
}

#[test]
#[serial]
fn content_built_before_its_root_panics_when_given_to_the_harness() {
    let (early, early_id, root) = built_under_another_root();

    let root_id = root.id();

    let message = panic_message(|| {
        let _harness = HeadlessHarness::new_with_size(root, early, 100.0, 100.0);
    });
    assert_names_both(&message, early_id, root_id);
}

#[test]
#[serial]
fn set_children_iter_on_a_mounted_view_with_a_view_built_under_another_root_panics() {
    let (early, early_id, root) = built_under_another_root();
    let parent = Stack::new().style(|s| s.size(100.0, 100.0));
    let parent_id = parent.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);
    harness.rebuild();

    let message = panic_message(|| parent_id.set_children_iter(std::iter::once(early.into_any())));
    assert_names_both(&message, early_id, parent_id);
    assert!(
        parent_id.children().is_empty(),
        "nothing is attached when the check fails"
    );
}

#[test]
#[serial]
fn set_children_ids_with_a_view_built_under_another_root_panics() {
    let (_early, early_id, root) = built_under_another_root();
    let parent = Stack::new().style(|s| s.size(100.0, 100.0));
    let parent_id = parent.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);
    harness.rebuild();

    let message = panic_message(|| parent_id.set_children_ids(vec![early_id]));
    assert_names_both(&message, early_id, parent_id);
    assert!(
        parent_id.children().is_empty(),
        "nothing is attached when the check fails"
    );
    assert_eq!(early_id.parent(), None, "the child keeps no parent");
}

#[test]
#[serial]
fn set_parent_to_a_view_under_another_root_panics() {
    let (_early, early_id, root) = built_under_another_root();
    let parent = Stack::new().style(|s| s.size(100.0, 100.0));
    let parent_id = parent.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);
    harness.rebuild();

    let message = panic_message(|| early_id.set_parent(parent_id));
    assert_names_both(&message, early_id, parent_id);
    assert_eq!(early_id.parent(), None, "the child keeps no parent");
}

#[test]
#[serial]
fn an_overlay_built_under_another_root_panics_when_added() {
    let (early, early_id, root) = built_under_another_root();
    let root_id = root.id();
    let mut harness = HeadlessHarness::new_with_size(root, Empty::new(), 100.0, 100.0);
    harness.rebuild();

    let message = panic_message(|| {
        floem::Window::current().add_overlay(|| early);
        harness.rebuild();
    });
    assert_names_both(&message, early_id, root_id);
    assert!(
        !root_id.children().contains(&early_id),
        "nothing is attached when the check fails"
    );
}
