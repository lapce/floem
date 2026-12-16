//! Tests for ParentView trait and reactive children (children with a closure).
//!
//! These tests verify that:
//! - ParentView::child() and children() work correctly
//! - children() with a closure updates when signals change
//! - Old children are properly cleaned up when new children are set

use floem::headless::TestRoot;
use floem::kurbo::Rect;
use floem::prelude::*;
use floem::views::{Decorators, Empty, Label, Stack};
use floem_test::prelude::*;
use serial_test::serial;

/// Test that Stack::new() creates an empty view with no children.
#[test]
#[serial]
fn test_stem_new_has_no_children() {
    let root = TestRoot::new();
    let view = Stack::new().style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let _harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let children = id.children();
    assert!(children.is_empty(), "New Stack should have no children");
}

/// Test that ParentView::child() adds a single child.
#[test]
#[serial]
#[allow(deprecated)]
fn test_parent_view_child() {
    let root = TestRoot::new();
    let view = Stack::new()
        .child(Empty::new().style(|s| s.size(50.0, 50.0)))
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    let children = id.children();
    assert_eq!(
        children.len(),
        1,
        "Stack should have 1 child after .child()"
    );
}

/// Test that ParentView::children() adds multiple children.
#[test]
#[serial]
fn test_parent_view_children() {
    let root = TestRoot::new();
    let view = Stack::new()
        .children((
            Empty::new().style(|s| s.size(30.0, 30.0)),
            Empty::new().style(|s| s.size(30.0, 30.0)),
            Empty::new().style(|s| s.size(30.0, 30.0)),
        ))
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    let children = id.children();
    assert_eq!(
        children.len(),
        3,
        "Stack should have 3 children after .children() with tuple"
    );
}

/// Test that multiple .children() calls append children.
#[test]
#[serial]
#[allow(deprecated)]
fn test_parent_view_multiple_child_calls() {
    let root = TestRoot::new();
    let view = Stack::new()
        .child(Empty::new())
        .child(Empty::new())
        .child(Empty::new())
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    let children = id.children();
    assert_eq!(
        children.len(),
        3,
        "Multiple .child() calls should append children"
    );
}

/// Test that .child() and .children() can be mixed.
#[test]
#[serial]
#[allow(deprecated)]
fn test_parent_view_mixed_child_children() {
    let root = TestRoot::new();
    let view = Stack::new()
        .child(Empty::new())
        .children((Empty::new(), Empty::new()))
        .child(Empty::new())
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    let children = id.children();
    assert_eq!(
        children.len(),
        4,
        "Mixed .child() and .children() calls should append all children"
    );
}

/// Test that children with a closure creates initial children.
#[test]
#[serial]
fn test_reactive_children_initial() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec!["a", "b", "c"]);

    let view = Stack::new()
        .children(move || {
            items
                .get()
                .into_iter()
                .map(|_| Empty::new())
                .collect::<Vec<_>>()
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    let children = id.children();
    assert_eq!(
        children.len(),
        3,
        "children with a closure should create initial children from signal"
    );
}

/// Test that children with a closure updates when signal changes.
#[test]
#[serial]
fn test_reactive_children_updates_on_signal_change() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec!["a", "b", "c"]);

    let view = Stack::new()
        .children(move || {
            items
                .get()
                .into_iter()
                .map(|_| Empty::new())
                .collect::<Vec<_>>()
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    // Initial: 3 children
    assert_eq!(id.children().len(), 3, "Initial should have 3 children");

    // Update signal to have 5 items
    items.set(vec!["a", "b", "c", "d", "e"]);
    harness.rebuild();

    // After update: 5 children
    assert_eq!(
        id.children().len(),
        5,
        "After signal update should have 5 children"
    );

    // Update signal to have 1 item
    items.set(vec!["x"]);
    harness.rebuild();

    // After update: 1 child
    assert_eq!(
        id.children().len(),
        1,
        "After signal update should have 1 child"
    );
}

/// Test that children with a closure cleans up old children when updating.
#[test]
#[serial]
fn test_reactive_children_cleans_up_old_children() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec!["a", "b", "c"]);

    let view = Stack::new()
        .children(move || {
            items
                .get()
                .into_iter()
                .map(|_| Empty::new())
                .collect::<Vec<_>>()
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Get initial children IDs
    let initial_children: Vec<ViewId> = id.children();
    assert_eq!(initial_children.len(), 3);

    // Update signal
    items.set(vec!["x", "y"]);
    harness.rebuild();

    // Get new children IDs
    let new_children: Vec<ViewId> = id.children();
    assert_eq!(new_children.len(), 2);

    // Verify old children are different from new children
    // (They should be completely new views, not reused)
    for old_id in &initial_children {
        assert!(
            !new_children.contains(old_id),
            "Old child should not be in new children list"
        );
    }
}

/// `derived_children(f)` builds what `children(f)` builds, before and after its source changes.
#[test]
#[serial]
#[allow(deprecated)]
fn derived_children_builds_what_children_with_a_closure_builds() {
    fn laid_out(deprecated: bool) -> (Vec<Rect>, Vec<Rect>) {
        let root = TestRoot::new();
        let n = RwSignal::new(2);
        let sized = move || {
            (0..n.get()).map(|i| Empty::new().style(move |s| s.size(10.0 + i as f64, 10.0)))
        };
        let stack = Stack::new().style(|s| s.items_start().size(200.0, 200.0));
        let view = if deprecated {
            stack.derived_children(sized)
        } else {
            stack.children(sized)
        };
        let id = view.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
        harness.rebuild();
        let rects = |harness: &HeadlessHarness| {
            id.children()
                .into_iter()
                .map(|child| harness.get_layout_rect(child))
                .collect::<Vec<_>>()
        };
        let before = rects(&harness);
        n.set(3);
        harness.rebuild();
        (before, rects(&harness))
    }

    let (before, after) = laid_out(false);
    assert_eq!((before.len(), after.len()), (2, 3));
    assert_eq!(laid_out(true), (before, after));
}

/// Test that children with a closure works with empty signal.
#[test]
#[serial]
fn test_reactive_children_empty_signal() {
    let root = TestRoot::new();
    let items: RwSignal<Vec<&str>> = RwSignal::new(vec![]);

    let view = Stack::new()
        .children(move || {
            items
                .get()
                .into_iter()
                .map(|_| Empty::new())
                .collect::<Vec<_>>()
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Initial: 0 children
    assert_eq!(id.children().len(), 0, "Initial should have 0 children");

    // Add items
    items.set(vec!["a", "b"]);
    harness.rebuild();

    assert_eq!(
        id.children().len(),
        2,
        "After adding items should have 2 children"
    );

    // Clear items
    items.set(vec![]);
    harness.rebuild();

    assert_eq!(
        id.children().len(),
        0,
        "After clearing items should have 0 children"
    );
}

/// Test that children with a closure works with complex view builders.
#[test]
#[serial]
fn test_reactive_children_with_styled_children() {
    let root = TestRoot::new();
    let count = RwSignal::new(3);

    let view = Stack::new()
        .children(move || {
            (0..count.get())
                .map(|i| {
                    Empty::new().style(move |s| {
                        s.size(20.0, 20.0).background(if i % 2 == 0 {
                            palette::css::RED
                        } else {
                            palette::css::BLUE
                        })
                    })
                })
                .collect::<Vec<_>>()
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Initial: 3 children
    let children = id.children();
    assert_eq!(children.len(), 3);

    // Verify first child has RED background
    let style = harness.get_computed_style(children[0]);
    let bg = style.get(floem::style::Background);
    assert!(
        matches!(bg, Some(floem::peniko::Brush::Solid(c)) if c == palette::css::RED),
        "First child should be RED"
    );

    // Verify second child has BLUE background
    let style = harness.get_computed_style(children[1]);
    let bg = style.get(floem::style::Background);
    assert!(
        matches!(bg, Some(floem::peniko::Brush::Solid(c)) if c == palette::css::BLUE),
        "Second child should be BLUE"
    );
}

/// Test that children with a closure triggers repaint when children change.
#[test]
#[serial]
fn test_reactive_children_triggers_repaint() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec!["a"]);

    let view = Stack::new()
        .children(move || {
            items
                .get()
                .into_iter()
                .map(|_| Empty::new())
                .collect::<Vec<_>>()
        })
        .style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Change the signal
    items.set(vec!["a", "b", "c"]);

    // Process update and check if repaint is needed
    harness.process_update_no_paint();
    let needs_repaint = harness.paint_requested();

    assert!(
        needs_repaint,
        "Changing the signal a children closure reads should trigger repaint"
    );
}

/// Test that Stack view is properly created with children scope.
/// (Testing actual scope cleanup is difficult without access to internals,
/// but we verify the view works correctly with reactive children)
#[test]
#[serial]
fn test_stem_with_reactive_children_works() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec!["a", "b"]);

    let view = Stack::new()
        .children(move || {
            items
                .get()
                .into_iter()
                .map(|_| Empty::new())
                .collect::<Vec<_>>()
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    // Verify initial children
    let children_before = id.children();
    assert_eq!(children_before.len(), 2, "Should have 2 initial children");

    // Update the signal multiple times to exercise scope management
    items.set(vec!["x"]);
    harness.rebuild();
    assert_eq!(id.children().len(), 1, "Should have 1 child after update");

    items.set(vec!["a", "b", "c", "d"]);
    harness.rebuild();
    assert_eq!(
        id.children().len(),
        4,
        "Should have 4 children after update"
    );

    // The view should still be functional after multiple updates
    items.set(vec![]);
    harness.rebuild();
    assert_eq!(
        id.children().len(),
        0,
        "Should have 0 children after clearing"
    );
}

/// Test children with a closure with click interaction.
#[test]
#[serial]
fn test_reactive_children_with_click_interaction() {
    let root = TestRoot::new();
    let count = RwSignal::new(1);
    let tracker = ClickTracker::new();

    let view = Stack::new()
        .children({
            let tracker = tracker.clone();
            move || {
                let tracker = tracker.clone();
                (0..count.get())
                    .map({
                        let tracker = tracker.clone();
                        move |i| {
                            tracker.track_named(
                                &format!("child_{}", i),
                                Empty::new().style(|s| s.size(50.0, 50.0)),
                            )
                        }
                    })
                    .collect::<Vec<_>>()
            }
        })
        .style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    // Click on the child
    harness.click(25.0, 25.0);

    assert!(tracker.was_clicked(), "Child should receive click");
    assert_eq!(
        tracker.clicked_names(),
        vec!["child_0"],
        "First child should be clicked"
    );

    // Reset tracker and add more children
    tracker.reset();
    count.set(3);
    harness.rebuild();

    // Click should still work on new children
    harness.click(25.0, 25.0);

    assert!(tracker.was_clicked(), "New child should receive click");
}

// =============================================================================
// keyed_children tests
// =============================================================================

/// Test that keyed_children creates initial children.
#[test]
#[serial]
fn test_keyed_children_initial() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec!["a", "b", "c"]);

    let view = Stack::new()
        .keyed_children(
            move || items.get(),
            |item| *item,
            |_item| Empty::new().style(move |s| s.size(30.0, 30.0)),
        )
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    let children = id.children();
    assert_eq!(
        children.len(),
        3,
        "keyed_children should create initial children from signal"
    );
}

/// Test that keyed_children updates when signal changes.
#[test]
#[serial]
fn test_keyed_children_updates_on_signal_change() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec!["a", "b", "c"]);

    let view = Stack::new()
        .keyed_children(move || items.get(), |item| *item, |_item| Empty::new())
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    // Initial: 3 children
    assert_eq!(id.children().len(), 3, "Initial should have 3 children");

    // Update signal to have 5 items
    items.set(vec!["a", "b", "c", "d", "e"]);
    harness.rebuild();

    // After update: 5 children
    assert_eq!(
        id.children().len(),
        5,
        "After signal update should have 5 children"
    );

    // Update signal to have 1 item
    items.set(vec!["x"]);
    harness.rebuild();

    // After update: 1 child
    assert_eq!(
        id.children().len(),
        1,
        "After signal update should have 1 child"
    );
}

/// Test that keyed_children reuses views for unchanged keys.
#[test]
#[serial]
fn test_keyed_children_reuses_unchanged_views() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec!["a", "b", "c"]);

    let view = Stack::new()
        .keyed_children(move || items.get(), |item| *item, |_item| Empty::new())
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    // Get initial children IDs
    let initial_children: Vec<ViewId> = id.children();
    assert_eq!(initial_children.len(), 3);

    // Update signal - keep "a" and "c", add "d"
    items.set(vec!["a", "c", "d"]);
    harness.rebuild();

    // Get new children IDs
    let new_children: Vec<ViewId> = id.children();
    assert_eq!(new_children.len(), 3);

    // "a" should be reused (same ViewId)
    assert_eq!(
        initial_children[0], new_children[0],
        "View for 'a' should be reused"
    );

    // "c" should be reused (same ViewId, but at different position)
    assert_eq!(
        initial_children[2], new_children[1],
        "View for 'c' should be reused"
    );

    // "d" is new, so it should have a different ViewId
    assert!(
        !initial_children.contains(&new_children[2]),
        "View for 'd' should be new"
    );
}

/// Test that keyed_children works with empty signal.
#[test]
#[serial]
fn test_keyed_children_empty_signal() {
    let root = TestRoot::new();
    let items: RwSignal<Vec<&str>> = RwSignal::new(vec![]);

    let view = Stack::new()
        .keyed_children(move || items.get(), |item| *item, |_item| Empty::new())
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Initial: 0 children
    assert_eq!(id.children().len(), 0, "Initial should have 0 children");

    // Add items
    items.set(vec!["a", "b"]);
    harness.rebuild();

    assert_eq!(
        id.children().len(),
        2,
        "After adding items should have 2 children"
    );

    // Clear items
    items.set(vec![]);
    harness.rebuild();

    assert_eq!(
        id.children().len(),
        0,
        "After clearing items should have 0 children"
    );
}

/// Test that keyed_children handles reordering correctly.
#[test]
#[serial]
fn test_keyed_children_reordering() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec!["a", "b", "c"]);

    let view = Stack::new()
        .keyed_children(move || items.get(), |item| *item, |_item| Empty::new())
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    // Get initial children IDs
    let initial_children: Vec<ViewId> = id.children();
    let (id_a, id_b, id_c) = (
        initial_children[0],
        initial_children[1],
        initial_children[2],
    );

    // Reverse the order
    items.set(vec!["c", "b", "a"]);
    harness.rebuild();

    // Get new children IDs
    let new_children: Vec<ViewId> = id.children();
    assert_eq!(new_children.len(), 3);

    // Views should be reused but in different order
    assert_eq!(new_children[0], id_c, "First should now be 'c'");
    assert_eq!(new_children[1], id_b, "Second should remain 'b'");
    assert_eq!(new_children[2], id_a, "Third should now be 'a'");
}

/// Test that keyed_children works with multiple updates.
#[test]
#[serial]
fn test_keyed_children_multiple_updates() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec!["a", "b"]);

    let view = Stack::new()
        .keyed_children(move || items.get(), |item| *item, |_item| Empty::new())
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    // Verify initial children
    assert_eq!(id.children().len(), 2, "Should have 2 initial children");

    // Update multiple times
    items.set(vec!["x"]);
    harness.rebuild();
    assert_eq!(id.children().len(), 1, "Should have 1 child after update");

    items.set(vec!["a", "b", "c", "d"]);
    harness.rebuild();
    assert_eq!(
        id.children().len(),
        4,
        "Should have 4 children after update"
    );

    items.set(vec![]);
    harness.rebuild();
    assert_eq!(
        id.children().len(),
        0,
        "Should have 0 children after clearing"
    );

    items.set(vec!["new"]);
    harness.rebuild();
    assert_eq!(
        id.children().len(),
        1,
        "Should have 1 child after re-adding"
    );
}

// =============================================================================
// derived_child tests (single reactive child with combined function)
// =============================================================================

/// Test that derived_child creates initial child.
#[test]
#[serial]
#[allow(deprecated)]
fn test_derived_child_initial() {
    let root = TestRoot::new();
    let state = RwSignal::new(1);

    let view = Stack::new()
        .derived_child(move || {
            let _val = state.get(); // Track the signal
            Empty::new()
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let _harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let children = id.children();
    assert_eq!(
        children.len(),
        1,
        "derived_child should create exactly one child"
    );
}

/// Test that derived_child updates when signal changes.
#[test]
#[serial]
#[allow(deprecated)]
fn test_derived_child_updates_on_signal_change() {
    let root = TestRoot::new();
    let state = RwSignal::new(1);

    let view = Stack::new()
        .derived_child(move || {
            let _val = state.get(); // Track the signal
            Empty::new().style(move |s| s.size(30.0, 30.0))
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Get initial child ID
    let initial_children: Vec<ViewId> = id.children();
    assert_eq!(initial_children.len(), 1, "Should have 1 child initially");
    let initial_child_id = initial_children[0];

    // Update signal
    state.set(2);
    harness.rebuild();

    // Get new child ID
    let new_children: Vec<ViewId> = id.children();
    assert_eq!(new_children.len(), 1, "Should still have 1 child");
    let new_child_id = new_children[0];

    // Child should be replaced (new ViewId)
    assert_ne!(
        initial_child_id, new_child_id,
        "Child should be recreated when signal changes"
    );
}

/// Test that derived_child works with enum-based view switching.
#[test]
#[serial]
#[allow(deprecated)]
fn test_derived_child_with_enum() {
    let root = TestRoot::new();
    #[derive(Clone, Copy)]
    enum ViewType {
        Small,
        Large,
    }

    let view_type = RwSignal::new(ViewType::Small);
    let tracker = ClickTracker::new();

    let tracker_clone = tracker.clone();
    let view = Stack::new()
        .derived_child(move || match view_type.get() {
            ViewType::Small => {
                tracker_clone.track_named("small", Empty::new().style(|s| s.size(30.0, 30.0)))
            }
            ViewType::Large => {
                tracker_clone.track_named("large", Empty::new().style(|s| s.size(80.0, 80.0)))
            }
        })
        .style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    // Click and verify the child is "small"
    harness.click(15.0, 15.0);
    assert_eq!(tracker.clicked_names(), vec!["small"]);

    // Switch to large
    tracker.reset();
    view_type.set(ViewType::Large);
    harness.rebuild();

    // Click again and verify new child is "large"
    harness.click(50.0, 50.0);
    assert_eq!(tracker.clicked_names(), vec!["large"]);
}

/// Test that derived_child cleans up old children.
#[test]
#[serial]
#[allow(deprecated)]
fn test_derived_child_cleans_up_old_children() {
    let root = TestRoot::new();
    let state = RwSignal::new(1);

    let view = Stack::new()
        .derived_child(move || {
            let _val = state.get(); // Track the signal
            Empty::new()
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Collect initial child IDs
    let mut all_child_ids: Vec<ViewId> = id.children();
    assert_eq!(all_child_ids.len(), 1);

    // Update multiple times
    for i in 2..=5 {
        state.set(i);
        harness.rebuild();
        let new_children = id.children();
        assert_eq!(new_children.len(), 1, "Should always have exactly 1 child");
        all_child_ids.extend(new_children);
    }

    // All child IDs should be unique (old ones were cleaned up and replaced)
    let unique_ids: std::collections::HashSet<ViewId> = all_child_ids.iter().copied().collect();
    assert_eq!(
        unique_ids.len(),
        all_child_ids.len(),
        "All children should be unique (no reuse)"
    );
}

/// Test that derived_child can use .into_any() for different return types.
#[test]
#[serial]
#[allow(deprecated)]
fn test_derived_child_with_into_any() {
    let root = TestRoot::new();
    let show_label = RwSignal::new(true);

    let view = Stack::new()
        .derived_child(move || {
            if show_label.get() {
                Label::new("Hello").into_any()
            } else {
                Empty::new().into_any()
            }
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    // Verify we have a child
    let initial_children = id.children();
    assert_eq!(initial_children.len(), 1, "Should have 1 child");
    let initial_id = initial_children[0];

    // Switch to Empty
    show_label.set(false);
    harness.rebuild();

    // Verify child was replaced
    let new_children = id.children();
    assert_eq!(new_children.len(), 1, "Should still have 1 child");
    assert_ne!(
        initial_id, new_children[0],
        "Child should be different after signal change"
    );
}

// =============================================================================
// stateful_child tests
// =============================================================================

/// Test that stateful_child creates initial child.
#[test]
#[serial]
#[allow(deprecated)]
fn test_stateful_child_initial() {
    let root = TestRoot::new();
    let state = RwSignal::new(1);

    let view = Stack::new()
        .stateful_child(move || state.get(), |_value| Empty::new())
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let _harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let children = id.children();
    assert_eq!(
        children.len(),
        1,
        "stateful_child should create exactly one child"
    );
}

/// Test that stateful_child updates when signal changes.
#[test]
#[serial]
#[allow(deprecated)]
fn test_stateful_child_updates_on_signal_change() {
    let root = TestRoot::new();
    let state = RwSignal::new(1);

    let view = Stack::new()
        .stateful_child(
            move || state.get(),
            |_value| Empty::new().style(move |s| s.size(30.0, 30.0)),
        )
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Get initial child ID
    let initial_children: Vec<ViewId> = id.children();
    assert_eq!(initial_children.len(), 1, "Should have 1 child initially");
    let initial_child_id = initial_children[0];

    // Update signal
    state.set(2);
    harness.rebuild();

    // Get new child ID
    let new_children: Vec<ViewId> = id.children();
    assert_eq!(new_children.len(), 1, "Should still have 1 child");
    let new_child_id = new_children[0];

    // Child should be replaced (new ViewId)
    assert_ne!(
        initial_child_id, new_child_id,
        "Child should be recreated when signal changes"
    );
}

/// Test that stateful_child passes state to child function.
#[test]
#[serial]
#[allow(deprecated)]
fn test_stateful_child_passes_state() {
    let root = TestRoot::new();
    let tracker = ClickTracker::new();
    let state = RwSignal::new("child_a");

    let tracker_clone = tracker.clone();
    let view = Stack::new()
        .stateful_child(
            move || state.get(),
            move |value| {
                tracker_clone.track_named(value, Empty::new().style(|s| s.size(100.0, 100.0)))
            },
        )
        .style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    // Click and verify the child name
    harness.click(50.0, 50.0);
    assert_eq!(tracker.clicked_names(), vec!["child_a"]);

    // Update state
    tracker.reset();
    state.set("child_b");
    harness.rebuild();

    // Click again and verify new child name
    harness.click(50.0, 50.0);
    assert_eq!(tracker.clicked_names(), vec!["child_b"]);
}

/// Test that stateful_child cleans up old children.
#[test]
#[serial]
#[allow(deprecated)]
fn test_stateful_child_cleans_up_old_children() {
    let root = TestRoot::new();
    let state = RwSignal::new(1);

    let view = Stack::new()
        .stateful_child(move || state.get(), |_value| Empty::new())
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Collect initial child IDs
    let mut all_child_ids: Vec<ViewId> = id.children();
    assert_eq!(all_child_ids.len(), 1);

    // Update multiple times
    for i in 2..=5 {
        state.set(i);
        harness.rebuild();
        let new_children = id.children();
        assert_eq!(new_children.len(), 1, "Should always have exactly 1 child");
        all_child_ids.extend(new_children);
    }

    // All child IDs should be unique (old ones were cleaned up and replaced)
    let unique_ids: std::collections::HashSet<ViewId> = all_child_ids.iter().copied().collect();
    assert_eq!(
        unique_ids.len(),
        all_child_ids.len(),
        "All child IDs should be unique (children were replaced)"
    );
}

/// Test that stateful_child works with enum states.
#[test]
#[serial]
#[allow(deprecated)]
fn test_stateful_child_with_enum() {
    let root = TestRoot::new();
    #[derive(Clone, Copy)]
    enum ViewType {
        Empty,
        Label,
    }

    let view_type = RwSignal::new(ViewType::Empty);

    let view = Stack::new()
        .stateful_child(
            move || view_type.get(),
            |vt| match vt {
                ViewType::Empty => Empty::new().into_any(),
                ViewType::Label => Label::new("Hello").into_any(),
            },
        )
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Initial: Empty view
    let initial_children = id.children();
    assert_eq!(initial_children.len(), 1);
    let initial_child_id = initial_children[0];

    // Switch to Label
    view_type.set(ViewType::Label);
    harness.rebuild();

    let new_children = id.children();
    assert_eq!(new_children.len(), 1);
    let new_child_id = new_children[0];

    // Child should have changed
    assert_ne!(initial_child_id, new_child_id);
}

/// Test behavior when mixing static children with stateful_child.
///
/// With the append/track pattern, both `.children()` and `.stateful_child()`
/// work together. The `stateful_child` appends its managed child to any
/// existing children and only replaces its own managed child on updates.
///
/// This pattern is now fully supported for mixing static and reactive children.
#[test]
#[serial]
#[allow(deprecated)]
fn test_stateful_child_with_static_children() {
    let root = TestRoot::new();
    let dynamic_state = RwSignal::new(1);

    let view = Stack::new()
        .children([Empty::new(), Empty::new()])
        .stateful_child(move || dynamic_state.get(), |_| Empty::new())
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Both calls are set up at the next update, in call order: 2 static children, then
    // stateful_child's one.
    assert_eq!(
        id.children().len(),
        3,
        "stateful_child appends to existing children"
    );

    // Update dynamic state - stateful_child replaces only its managed child
    dynamic_state.set(2);
    harness.rebuild();

    // Still 3 children: 2 static + 1 dynamic (the dynamic one was replaced in-place)
    assert_eq!(
        id.children().len(),
        3,
        "After update, still 3 children (static preserved, dynamic replaced in-place)"
    );
}

// =============================================================================
// ParentView::scope() tests - Context propagation from parent to children
// =============================================================================

use floem::reactive::Scope;
use floem::view::ParentView;
use std::cell::RefCell;
use std::rc::Rc;

/// A container view that provides context to its children via scope.
///
/// This demonstrates the pattern for using ParentView::scope():
/// 1. Create a child scope in the constructor
/// 2. Provide context in that scope
/// 3. Override scope() to return that scope
struct ContextProvider<T: Clone + 'static> {
    id: ViewId,
    scope: Scope,
    _marker: std::marker::PhantomData<T>,
}

impl<T: Clone + 'static> ContextProvider<T> {
    fn new(value: T) -> Self {
        let id = ViewId::new();
        // Create a child scope and provide context in it
        let scope = Scope::current().create_child();
        scope.provide_context(value);
        Self {
            id,
            scope,
            _marker: std::marker::PhantomData,
        }
    }
}

impl<T: Clone + 'static> floem::View for ContextProvider<T> {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "ContextProvider".into()
    }
}

impl<T: Clone + 'static> ParentView for ContextProvider<T> {
    fn scope(&self) -> Option<Scope> {
        Some(self.scope)
    }
}

/// A view passed to child() is built before the call, outside the parent's scope, so it
/// cannot read the parent's context. Only its conversion runs inside the scope.
///
/// For construction inside the scope, use `children` with a closure or `keyed_children`.
#[test]
#[serial]
#[allow(deprecated)]
fn test_scope_context_with_child_limitation() {
    let root = TestRoot::new();
    // Track whether context was accessed
    let context_value = Rc::new(RefCell::new(None::<i32>));
    let context_value_clone = context_value.clone();

    let view = ContextProvider::new(42i32)
        .child({
            // This view is constructed HERE, outside the scope
            // The .child() call only defers the into_any() conversion
            ContextCapturingView::new(context_value_clone)
        })
        .style(|s| s.size(100.0, 100.0));

    let _harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Context is NOT accessible because the view was constructed
    // before child() was called
    assert_eq!(
        *context_value.borrow(),
        None,
        "View construction happens before child(), so context is not accessible"
    );
}

/// A child whose conversion into a view records the context it can read.
struct ReadsContextWhenConverted(Rc<RefCell<Vec<Option<i32>>>>);

impl IntoView for ReadsContextWhenConverted {
    type V = Empty;
    type Intermediate = Empty;

    fn into_intermediate(self) -> Empty {
        self.0
            .borrow_mut()
            .push(Scope::current().get_context::<i32>());
        Empty::new()
    }
}

#[test]
#[serial]
fn a_static_child_is_converted_in_the_parent_s_scope() {
    let root = TestRoot::new();
    let seen = Rc::new(RefCell::new(Vec::new()));

    let view = ContextProvider::new(42i32).children(ReadsContextWhenConverted(seen.clone()));
    let _harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    assert_eq!(
        *seen.borrow(),
        vec![Some(42)],
        "the child's conversion reads the context the parent's scope provides"
    );
}

/// A view that captures context when constructed.
struct ContextCapturingView {
    id: ViewId,
}

impl ContextCapturingView {
    fn new(context_holder: Rc<RefCell<Option<i32>>>) -> Self {
        let id = ViewId::new();
        // This will be executed during deferred construction, inside parent's scope
        *context_holder.borrow_mut() = Scope::current().get_context::<i32>();
        Self { id }
    }
}

impl floem::View for ContextCapturingView {
    fn id(&self) -> ViewId {
        self.id
    }
}

/// Test that children() has the same limitation as child().
///
/// Views passed to children() are already constructed before the call.
/// For true lazy construction, use reactive methods.
#[test]
#[serial]
fn test_scope_context_with_children_limitation() {
    let root = TestRoot::new();
    let context_values = Rc::new(RefCell::new(Vec::<Option<String>>::new()));
    let cv1 = context_values.clone();
    let cv2 = context_values.clone();

    let view = ContextProvider::new("hello".to_string())
        .children([
            // These views are constructed HERE, outside the scope
            ContextCapturingStringView::new(cv1),
            ContextCapturingStringView::new(cv2),
        ])
        .style(|s| s.size(100.0, 100.0));

    let _harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let values = context_values.borrow();
    assert_eq!(values.len(), 2, "Should have 2 context captures");
    // Context is NOT accessible for directly passed views
    assert_eq!(
        values[0], None,
        "View construction happens before children(), no context"
    );
    assert_eq!(
        values[1], None,
        "View construction happens before children(), no context"
    );
}

/// A view that captures String context when constructed.
struct ContextCapturingStringView {
    id: ViewId,
}

impl ContextCapturingStringView {
    fn new(context_holder: Rc<RefCell<Vec<Option<String>>>>) -> Self {
        let id = ViewId::new();
        let value = Scope::current().get_context::<String>();
        context_holder.borrow_mut().push(value);
        Self { id }
    }
}

impl floem::View for ContextCapturingStringView {
    fn id(&self) -> ViewId {
        self.id
    }
}

/// Test that children with a closure can access parent's context.
#[test]
#[serial]
fn test_scope_context_with_stateful_children() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec![1, 2, 3]);
    let context_values = Rc::new(RefCell::new(Vec::<Option<i32>>::new()));
    let context_values_clone = context_values.clone();

    let view = ContextProvider::new(100i32)
        .children(move || {
            // Access context during each rebuild of the children closure
            let value = Scope::current().get_context::<i32>();
            context_values_clone.borrow_mut().push(value);
            items
                .get()
                .into_iter()
                .map(|_| Empty::new().style(|s| s.size(30.0, 30.0)))
                .collect::<Vec<_>>()
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    // Initial: 3 children
    assert_eq!(id.children().len(), 3);

    // Update to trigger rebuild
    items.set(vec![1, 2]);
    harness.rebuild();

    assert_eq!(id.children().len(), 2);

    // Check context was accessible in all rebuilds
    let values = context_values.borrow();
    assert!(values.len() >= 2, "Should have at least 2 context accesses");
    for (i, value) in values.iter().enumerate() {
        assert_eq!(
            *value,
            Some(100),
            "Context should be accessible in stateful_children rebuild {}",
            i
        );
    }
}

/// Test that children with a closure can access parent's context.
#[test]
#[serial]
fn test_scope_context_with_keyed_children() {
    let root = TestRoot::new();
    let items = RwSignal::new(vec!["a", "b"]);
    let context_values = Rc::new(RefCell::new(Vec::<Option<String>>::new()));
    let context_values_clone = context_values.clone();

    let view = ContextProvider::new("keyed_context".to_string())
        .keyed_children(move || items.get(), |item| *item, {
            let context_values = context_values_clone.clone();
            move |_item| {
                // Access context during view creation
                let value = Scope::current().get_context::<String>();
                context_values.borrow_mut().push(value);
                Empty::new().style(|s| s.size(30.0, 30.0))
            }
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    // Initial: 2 children
    assert_eq!(id.children().len(), 2);

    // Add a new item to trigger creation of new child
    items.set(vec!["a", "b", "c"]);
    harness.rebuild();

    assert_eq!(id.children().len(), 3);

    // Check context was accessible for all created children
    let values = context_values.borrow();
    assert!(values.len() >= 3, "Should have created at least 3 children");
    for (i, value) in values.iter().enumerate() {
        assert_eq!(
            *value,
            Some("keyed_context".to_string()),
            "Context should be accessible for keyed child {}",
            i
        );
    }
}

/// Test that stateful_child can access parent's context.
#[test]
#[serial]
#[allow(deprecated)]
fn test_scope_context_with_stateful_child() {
    let root = TestRoot::new();
    let state = RwSignal::new(1);
    let context_values = Rc::new(RefCell::new(Vec::<Option<f64>>::new()));
    let context_values_clone = context_values.clone();

    let view = ContextProvider::new(std::f64::consts::PI)
        .stateful_child(move || state.get(), {
            let context_values = context_values_clone.clone();
            move |_value| {
                // Access context during child creation
                let ctx = Scope::current().get_context::<f64>();
                context_values.borrow_mut().push(ctx);
                Empty::new().style(|s| s.size(50.0, 50.0))
            }
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    assert_eq!(id.children().len(), 1);

    // Update to trigger rebuild
    state.set(2);
    harness.rebuild();

    assert_eq!(id.children().len(), 1);

    // Check context was accessible in all creations
    let values = context_values.borrow();
    assert!(values.len() >= 2, "Should have at least 2 child creations");
    for (i, value) in values.iter().enumerate() {
        assert_eq!(
            *value,
            Some(std::f64::consts::PI),
            "Context should be accessible in stateful_child creation {}",
            i
        );
    }
}

/// Test context shadowing with stateful_child (which does support context access).
///
/// Unlike child()/children(), stateful_child's closure IS called inside the scope,
/// so context is accessible there.
#[test]
#[serial]
#[allow(deprecated)]
fn test_scope_context_shadowing_with_stateful_child() {
    let root = TestRoot::new();
    let outer_value = Rc::new(RefCell::new(None::<i32>));
    let inner_value = Rc::new(RefCell::new(None::<i32>));
    let outer_clone = outer_value.clone();
    let inner_clone = inner_value.clone();

    let view = ContextProvider::new(1i32)
        .stateful_child(
            || (),
            move |_| {
                // This closure runs inside the outer scope
                *outer_clone.borrow_mut() = Scope::current().get_context::<i32>();

                // Inner provider with its own scope
                ContextProvider::new(2i32).stateful_child(|| (), {
                    let inner_clone = inner_clone.clone();
                    move |_| {
                        // This closure runs inside the inner scope
                        *inner_clone.borrow_mut() = Scope::current().get_context::<i32>();
                        Empty::new()
                    }
                })
            },
        )
        .style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild(); // Process deferred children

    assert_eq!(
        *outer_value.borrow(),
        Some(1),
        "Outer stateful_child closure should see outer context"
    );
    assert_eq!(
        *inner_value.borrow(),
        Some(2),
        "Inner stateful_child closure should see inner (shadowed) context"
    );
}

/// Test that children without a scope-providing parent don't have context.
#[test]
#[serial]
fn test_no_scope_no_context() {
    let root = TestRoot::new();
    let context_value = Rc::new(RefCell::new(None::<i32>));
    let context_value_clone = context_value.clone();

    // Use regular Stack which doesn't provide a scope
    let view = Stack::new()
        .children(ContextCapturingView::new(context_value_clone))
        .style(|s| s.size(100.0, 100.0));

    let _harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    assert_eq!(
        *context_value.borrow(),
        None,
        "Without scope provider, context should be None"
    );
}

// =============================================================================
// derived_child tests - preserves siblings (append/track mode)
// =============================================================================

/// Test that derived_child preserves static children.
#[test]
#[serial]
#[allow(deprecated)]
fn test_derived_child_preserves_siblings() {
    let root = TestRoot::new();
    let state = RwSignal::new(1);

    let view = Stack::new()
        .children(Empty::new()) // Static child 1
        .derived_child(move || {
            let _val = state.get();
            Empty::new()
        })
        .children(Empty::new()) // Static child 2
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    // Should have 3 children: static + reactive + static
    assert_eq!(
        id.children().len(),
        3,
        "derived_child should preserve sibling children"
    );

    // Update signal
    state.set(2);
    harness.rebuild();

    // Still 3 children
    assert_eq!(
        id.children().len(),
        3,
        "After update, should still have 3 children"
    );
}

/// Test that derived_child replaces only its managed child.
#[test]
#[serial]
#[allow(deprecated)]
fn test_derived_child_replaces_only_managed() {
    let root = TestRoot::new();
    let state = RwSignal::new(1);

    let view = Stack::new()
        .children(Empty::new()) // Static child
        .derived_child(move || {
            let _val = state.get();
            Empty::new()
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    let initial_children: Vec<ViewId> = id.children();
    assert_eq!(initial_children.len(), 2);
    let static_child_id = initial_children[0];
    let reactive_child_id = initial_children[1];

    // Update signal
    state.set(2);
    harness.rebuild();

    let new_children: Vec<ViewId> = id.children();
    assert_eq!(new_children.len(), 2);

    // Static child should be the same
    assert_eq!(
        new_children[0], static_child_id,
        "Static child should be preserved"
    );

    // Reactive child should be different
    assert_ne!(
        new_children[1], reactive_child_id,
        "Reactive child should be replaced"
    );
}

/// Test that derived_child maintains position when updating.
#[test]
#[serial]
#[allow(deprecated)]
fn test_derived_child_maintains_position() {
    let root = TestRoot::new();
    let state = RwSignal::new(1);

    let view = Stack::new()
        .children(Empty::new()) // Position 0
        .derived_child(move || {
            // Position 1
            let _val = state.get();
            Empty::new()
        })
        .children(Empty::new()) // Position 2
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    let initial_children: Vec<ViewId> = id.children();
    let (child0, _child1, child2) = (
        initial_children[0],
        initial_children[1],
        initial_children[2],
    );

    // Update signal
    state.set(2);
    harness.rebuild();

    let new_children: Vec<ViewId> = id.children();

    // Position should be maintained
    assert_eq!(new_children[0], child0, "Child at position 0 unchanged");
    assert_eq!(new_children[2], child2, "Child at position 2 unchanged");
    // Position 1 is the reactive child which changed
}

/// Test multiple derived_child calls.
#[test]
#[serial]
#[allow(deprecated)]
fn test_multiple_derived_child_calls() {
    let root = TestRoot::new();
    let state1 = RwSignal::new(1);
    let state2 = RwSignal::new(10);

    let view = Stack::new()
        .derived_child(move || {
            let _val = state1.get();
            Empty::new()
        })
        .derived_child(move || {
            let _val = state2.get();
            Empty::new()
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    assert_eq!(id.children().len(), 2, "Should have 2 reactive children");

    let initial_children: Vec<ViewId> = id.children();

    // Update only first signal
    state1.set(2);
    harness.rebuild();

    let after_first_update: Vec<ViewId> = id.children();
    assert_ne!(
        after_first_update[0], initial_children[0],
        "First child should change"
    );
    assert_eq!(
        after_first_update[1], initial_children[1],
        "Second child should stay same"
    );

    // Update only second signal
    state2.set(20);
    harness.rebuild();

    let after_second_update: Vec<ViewId> = id.children();
    assert_eq!(
        after_second_update[0], after_first_update[0],
        "First child should stay same"
    );
    assert_ne!(
        after_second_update[1], after_first_update[1],
        "Second child should change"
    );
}

// =============================================================================
// stateful_child sibling preservation tests
// =============================================================================

/// Test that stateful_child preserves static children.
#[test]
#[serial]
#[allow(deprecated)]
fn test_stateful_child_preserves_siblings() {
    let root = TestRoot::new();
    let state = RwSignal::new(1);

    let view = Stack::new()
        .children(Empty::new()) // Static child 1
        .stateful_child(move || state.get(), |_val| Empty::new())
        .children(Empty::new()) // Static child 2
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    // Should have 3 children
    assert_eq!(
        id.children().len(),
        3,
        "stateful_child should preserve sibling children"
    );

    // Update signal
    state.set(2);
    harness.rebuild();

    // Still 3 children
    assert_eq!(
        id.children().len(),
        3,
        "After update, should still have 3 children"
    );
}

/// Test that stateful_child passes state correctly.
#[test]
#[serial]
#[allow(deprecated)]
fn test_stateful_child_passes_state_with_siblings() {
    let root = TestRoot::new();
    let tracker = ClickTracker::new();
    let state = RwSignal::new("child_a");

    let tracker_clone = tracker.clone();
    let view = Stack::new()
        .children(Empty::new().style(|s| s.size(30.0, 30.0))) // Static at y=0-30
        .stateful_child(
            move || state.get(),
            move |value| {
                tracker_clone.track_named(value, Empty::new().style(|s| s.size(30.0, 30.0)))
            },
        ) // Reactive at y=30-60
        .style(|s| s.size(100.0, 100.0).flex_col());
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    assert_eq!(id.children().len(), 2);

    // Click on the reactive child area
    harness.click(15.0, 45.0);
    assert_eq!(tracker.clicked_names(), vec!["child_a"]);

    // Update state
    tracker.reset();
    state.set("child_b");
    harness.rebuild();

    // Click again
    harness.click(15.0, 45.0);
    assert_eq!(tracker.clicked_names(), vec!["child_b"]);
}

/// `children` given one view, a tuple, a `Vec`, an array and `()` adds 1, 3, 3, 3 and 0
/// children.
#[test]
#[serial]
fn children_takes_one_view_or_a_list() {
    let counts = [
        ("one view", children_of(|s| s.children(Empty::new()))),
        (
            "a tuple",
            children_of(|s| s.children((Empty::new(), Empty::new(), Empty::new()))),
        ),
        (
            "a Vec",
            children_of(|s| s.children(vec![Empty::new(), Empty::new(), Empty::new()])),
        ),
        (
            "an array",
            children_of(|s| s.children([Empty::new(), Empty::new(), Empty::new()])),
        ),
        ("()", children_of(|s| s.children(()))),
    ];
    assert_eq!(
        counts,
        [
            ("one view", 1),
            ("a tuple", 3),
            ("a Vec", 3),
            ("an array", 3),
            ("()", 0)
        ]
    );
}

/// How many children a `Stack` built by `build` has after its first update.
fn children_of(build: impl FnOnce(Stack) -> Stack) -> usize {
    let root = TestRoot::new();
    let view = build(Stack::new()).style(|s| s.size(100.0, 100.0));
    let id = view.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();
    id.children().len()
}

#[test]
#[serial]
fn a_children_closure_that_builds_a_styled_view_then_reads_a_signal_follows_it() {
    let root = TestRoot::new();
    let count = RwSignal::new(1usize);
    let width = RwSignal::new(10.0);
    let view = Stack::new()
        .children(move || {
            let styled = Empty::new().style(move |s| s.width(width.get()));
            let rest = (1..count.get()).map(|_| Empty::new().into_any());
            std::iter::once(styled.into_any())
                .chain(rest)
                .collect::<Vec<_>>()
        })
        .style(|s| s.size(100.0, 100.0));
    let id = view.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();
    assert_eq!(id.children().len(), 1);

    count.set(3);
    harness.rebuild();
    assert_eq!(
        id.children().len(),
        3,
        "the read after building a view with a reactive style subscribed the closure"
    );
}
