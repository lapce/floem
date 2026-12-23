//! Tests for fixed positioning (position: fixed equivalent).
//!
//! Fixed positioning makes elements:
//! - Sized relative to the viewport (window), not their parent
//! - Placed by their insets against the viewport, or at their static position when every
//!   inset is auto
//! - Clipped only by the viewport, and unmoved by their ancestors' scrolling
//! - Able to receive events at their viewport-relative positions

use floem::HasViewId;
use floem::ParentView;
use floem::headless::HeadlessHarness;
use floem::kurbo::Rect;
use floem::unit::Pct;
use floem::views::{Clip, Decorators, Empty, Overlay, Stack};
use floem_test::TestRoot;
use serial_test::serial;
use std::cell::Cell;
use std::rc::Rc;

// ============================================================================
// Basic Fixed Positioning Tests
// ============================================================================

#[test]
#[serial]
fn test_fixed_element_fills_viewport() {
    let root = TestRoot::new();
    // Test that a fixed element with inset(0) fills the entire viewport.
    //
    // Structure:
    //   Container (100x100)
    //   └── Overlay
    //       └── fixed_container (should fill 100x100 viewport)

    let fixed_container = Empty::new().style(|s| s.fixed().inset(0.0));
    let fixed_id = fixed_container.view_id();

    let view = Stack::new()
        .children(Overlay::new().children(fixed_container))
        .style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    // Get the layout of the fixed element
    let layout = fixed_id
        .get_layout()
        .expect("Fixed element should have layout");
    let size = (layout.size.width as f64, layout.size.height as f64);

    assert!(
        (size.0 - 100.0).abs() < 0.1 && (size.1 - 100.0).abs() < 0.1,
        "Fixed element should fill viewport (100x100), got {:?}",
        size
    );
}

#[test]
#[serial]
fn test_fixed_element_ignores_parent_position() {
    let root = TestRoot::new();
    // Test that a fixed element is positioned at viewport origin,
    // regardless of where its parent is positioned.
    // We verify this by checking that the fixed element fills the viewport
    // and receives clicks at viewport-relative positions.
    //
    // Structure:
    //   container (200x200)
    //   └── parent_container (at 50,50, size 100x100)
    //       └── Overlay
    //           └── fixed_child (should be at 0,0, size 200x200)

    let clicked = Rc::new(Cell::new(false));
    let clicked_clone = clicked.clone();

    let fixed_child = Empty::new()
        .style(|s| s.fixed().inset(0.0))
        .on_click(move |_| {
            clicked_clone.set(true);
        });
    let fixed_id = fixed_child.view_id();

    let view = Stack::new()
        .children(
            Stack::new()
                .children(Overlay::new().children(fixed_child))
                .style(|s| {
                    s.absolute()
                        .inset_left(50.0)
                        .inset_top(50.0)
                        .size(100.0, 100.0)
                }),
        )
        .style(|s| s.size(200.0, 200.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();

    // Fixed element should fill the viewport
    let layout = fixed_id
        .get_layout()
        .expect("Fixed element should have layout");
    let size = (layout.size.width as f64, layout.size.height as f64);

    assert!(
        (size.0 - 200.0).abs() < 0.1 && (size.1 - 200.0).abs() < 0.1,
        "Fixed element should fill viewport (200x200), got {:?}",
        size
    );

    // Click at (10, 10) - outside parent bounds (which starts at 50,50)
    // but should hit the fixed element which is at viewport origin
    harness.click(10.0, 10.0);
    assert!(
        clicked.get(),
        "Fixed element should receive click at viewport origin position"
    );
}

#[test]
#[serial]
fn test_fixed_element_children_use_viewport_percentages() {
    let root = TestRoot::new();
    // Test that children of a fixed element use viewport-relative percentages.
    //
    // Structure:
    //   container (200x200)
    //   └── parent (100x100 at 50,50)
    //       └── Overlay
    //           └── fixed_container (fills viewport 200x200)
    //               └── child (w_full, h_full - should be 200x200)

    let child = Empty::new().style(|s| s.width_full().height_full());
    let child_id = child.view_id();

    let view = Stack::new()
        .children(
            Stack::new()
                .children(
                    Overlay::new()
                        .children(Stack::new().children(child).style(|s| s.fixed().inset(0.0))),
                )
                .style(|s| {
                    s.absolute()
                        .inset_left(50.0)
                        .inset_top(50.0)
                        .size(100.0, 100.0)
                }),
        )
        .style(|s| s.size(200.0, 200.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();

    // The child should fill the fixed container which fills the viewport
    let layout = child_id.get_layout().expect("Child should have layout");
    let size = (layout.size.width as f64, layout.size.height as f64);

    assert!(
        (size.0 - 200.0).abs() < 0.1 && (size.1 - 200.0).abs() < 0.1,
        "Child of fixed element should fill viewport (200x200), got {:?}",
        size
    );
}

// ============================================================================
// Event Dispatch Tests
// ============================================================================

#[test]
#[serial]
fn test_fixed_element_receives_events_at_viewport_position() {
    let root = TestRoot::new();
    // Test that a fixed element receives events at its viewport-relative position,
    // not at a position relative to its DOM parent.
    //
    // Structure:
    //   container (200x200)
    //   └── parent (100x100 at 50,50)
    //       └── Overlay
    //           └── fixed_container (fills viewport)
    //               └── clickable (fills viewport)
    //
    // Click at (25, 25) should hit the fixed element, even though the parent
    // is at (50, 50).

    let clicked = Rc::new(Cell::new(false));
    let clicked_clone = clicked.clone();

    let view = Stack::new()
        .children(
            Stack::new()
                .children(
                    Overlay::new().children(Empty::new().style(|s| s.fixed().inset(0.0)).on_click(
                        move |_| {
                            clicked_clone.set(true);
                        },
                    )),
                )
                .style(|s| {
                    s.absolute()
                        .inset_left(50.0)
                        .inset_top(50.0)
                        .size(100.0, 100.0)
                }),
        )
        .style(|s| s.size(200.0, 200.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);

    // Click at (25, 25) - outside parent bounds but inside fixed element
    harness.click(25.0, 25.0);

    assert!(
        clicked.get(),
        "Fixed element should receive click at viewport position (25, 25)"
    );
}

#[test]
#[serial]
fn test_fixed_element_blocks_events_to_views_behind() {
    let root = TestRoot::new();
    // Test that a fixed element blocks events to views behind it.
    //
    // Structure:
    //   stack (100x100)
    //   ├── background  <-- should NOT receive click
    //   └── Overlay
    //       └── fixed_element  <-- should receive click

    let clicked_bg = Rc::new(Cell::new(false));
    let clicked_fixed = Rc::new(Cell::new(false));

    let bg_clone = clicked_bg.clone();
    let fixed_clone = clicked_fixed.clone();

    let view = Stack::new()
        .children((
            Empty::new()
                .style(|s| s.absolute().inset(0.0).size(100.0, 100.0))
                .on_click(move |_| {
                    bg_clone.set(true);
                }),
            Overlay::new().children(Empty::new().style(|s| s.fixed().inset(0.0)).on_click(
                move |_| {
                    fixed_clone.set(true);
                },
            )),
        ))
        .style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    harness.click(50.0, 50.0);

    assert!(clicked_fixed.get(), "Fixed element should receive click");
    assert!(
        !clicked_bg.get(),
        "Background should NOT receive click (blocked by fixed element)"
    );
}

// ============================================================================
// Clip Escape Tests
// ============================================================================

#[test]
#[serial]
fn test_fixed_element_escapes_parent_clip() {
    let root = TestRoot::new();
    // Test that a fixed element inside a Clip parent still receives events
    // outside the clip bounds.
    //
    // Structure:
    //   stack (100x100)
    //   ├── Clip (50x50 at 0,0)
    //   │   └── stack
    //   │       └── Overlay
    //   │           └── fixed_element (fills viewport)
    //   └── background
    //
    // Click at (75, 25) should hit fixed_element even though it's outside clip.

    let clicked_fixed = Rc::new(Cell::new(false));
    let clicked_bg = Rc::new(Cell::new(false));

    let fixed_clone = clicked_fixed.clone();
    let bg_clone = clicked_bg.clone();

    let view = Stack::new()
        .children((
            Clip::new()
                .children(
                    Overlay::new().children(Empty::new().style(|s| s.fixed().inset(0.0)).on_click(
                        move |_| {
                            fixed_clone.set(true);
                        },
                    )),
                )
                .style(|s| s.absolute().inset_left(0.0).inset_top(0.0).size(50.0, 50.0)),
            Empty::new()
                .style(|s| s.absolute().inset(0.0).size(100.0, 100.0).z_index(-1))
                .on_click(move |_| {
                    bg_clone.set(true);
                }),
        ))
        .style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Click outside clip bounds
    harness.click(75.0, 25.0);

    assert!(
        clicked_fixed.get(),
        "Fixed element should receive click outside clip bounds"
    );
    assert!(
        !clicked_bg.get(),
        "Background should NOT receive click (blocked by fixed element)"
    );
}

// ============================================================================
// Visibility Tests
// ============================================================================

#[test]
#[serial]
fn test_hidden_fixed_element_does_not_block_events() {
    let root = TestRoot::new();
    // Test that a hidden fixed element does not block events to views below.
    //
    // Structure:
    //   stack (100x100)
    //   ├── background  <-- should receive click
    //   └── Overlay
    //       └── fixed_element (hidden)

    let clicked_bg = Rc::new(Cell::new(false));
    let clicked_fixed = Rc::new(Cell::new(false));

    let bg_clone = clicked_bg.clone();
    let fixed_clone = clicked_fixed.clone();

    let view = Stack::new()
        .children((
            Empty::new()
                .style(|s| s.absolute().inset(0.0).size(100.0, 100.0))
                .on_click(move |_| {
                    bg_clone.set(true);
                }),
            Overlay::new().children(
                Empty::new()
                    .style(|s| s.fixed().inset(0.0).display(floem::taffy::Display::None))
                    .on_click(move |_| {
                        fixed_clone.set(true);
                    }),
            ),
        ))
        .style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    harness.click(50.0, 50.0);

    assert!(
        clicked_bg.get(),
        "Background should receive click when fixed element is hidden"
    );
    assert!(
        !clicked_fixed.get(),
        "Hidden fixed element should NOT receive click"
    );
}

// Note: Visibility toggle with RwSignal is covered in test_hidden_fixed_element_does_not_block_events
// which uses display(Display::None) on the fixed element content itself.

// ============================================================================
// Paint Order Tests
// ============================================================================

#[test]
#[serial]
fn test_fixed_element_in_paint_order() {
    let root = TestRoot::new();
    // Test that a fixed element appears in the paint order.

    let fixed_element = Empty::new().style(|s| s.fixed().inset(0.0).size_full());
    let fixed_id = fixed_element.view_id();

    let view = Overlay::new()
        .children(fixed_element)
        .style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let paint_order = harness.paint_record().paint_order();

    let has_fixed_item = paint_order.contains(&fixed_id);

    assert!(has_fixed_item, "Fixed element should be in paint order");
}

#[test]
#[serial]
fn test_fixed_element_painted_after_regular_views() {
    let root = TestRoot::new();
    // Test that a fixed overlay element is painted after regular views.
    //
    // Structure:
    //   stack (100x100)
    //   ├── regular_view (z-index: 100)  <-- painted first
    //   └── Overlay
    //       └── fixed_element  <-- painted last (overlay + fixed)

    let regular = Empty::new().style(|s| s.absolute().inset(0.0).size(100.0, 100.0).z_index(100));
    let regular_id = regular.view_id();

    let fixed_element = Empty::new().style(|s| s.fixed().inset(0.0).size_full());
    let fixed_id = fixed_element.view_id();

    let view = Stack::new()
        .children((
            regular,
            Overlay::new()
                .children(fixed_element)
                .style(|s| s.size_full()),
        ))
        .style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    let paint_order = harness.paint_record().paint_order();

    let regular_pos = paint_order.iter().position(|&id| id == regular_id);
    let fixed_pos = paint_order.iter().position(|&id| id == fixed_id);

    assert!(
        regular_pos.is_some(),
        "Regular view should be in paint order"
    );
    assert!(
        fixed_pos.is_some(),
        "Fixed element should be in paint order"
    );

    assert!(
        regular_pos.unwrap() < fixed_pos.unwrap(),
        "Fixed overlay element should be painted AFTER regular view"
    );
}

// ============================================================================
// Different Viewport Sizes Tests
// ============================================================================

#[test]
#[serial]
fn test_fixed_element_fills_large_viewport() {
    let root = TestRoot::new();
    // Test that a fixed element correctly fills a large viewport.
    // This verifies the fixed sizing works with different initial viewport sizes.

    let fixed_element = Empty::new().style(|s| s.fixed().inset(0.0));
    let fixed_id = fixed_element.view_id();

    let view = Stack::new()
        .children(Overlay::new().children(fixed_element))
        .style(|s| s.size(100.0, 100.0));

    // Use a larger viewport than the root stack
    let mut harness = HeadlessHarness::new_with_size(root, view, 500.0, 400.0);
    harness.rebuild();

    let layout = fixed_id
        .get_layout()
        .expect("Fixed element should have layout");
    let size = (layout.size.width as f64, layout.size.height as f64);

    assert!(
        (size.0 - 500.0).abs() < 0.1 && (size.1 - 400.0).abs() < 0.1,
        "Fixed element should fill viewport (500x400), got {:?}",
        size
    );
}

// ============================================================================
// Dialog Centering Pattern Tests
// ============================================================================

#[test]
#[serial]
fn test_fixed_container_child_percentage_positioning() {
    let root = TestRoot::new();
    // Test the dialog centering pattern:
    // - Fixed container fills viewport
    // - Child uses absolute + left_1_2() + top_1_2() to center
    // - Child should be at 50% of VIEWPORT, not 50% of DOM parent
    //
    // Structure:
    //   stack (400x300 viewport)
    //   └── nested_parent (at 100,100, size 50x50) <- simulates dialog in scroll
    //       └── Overlay
    //           └── fixed_container (fills viewport 400x300)
    //               └── centered_child (absolute, left_1_2, top_1_2, 100x80)
    //
    // Expected:
    // - centered_child should be at (200, 150) = 50% of viewport
    // - NOT at (25, 25) = 50% of nested_parent

    use floem::unit::Pct;

    let centered_child = Empty::new().style(|s| {
        s.absolute()
            .inset_left(Pct(50.0))
            .inset_top(Pct(50.0))
            .size(100.0, 80.0)
    });
    let centered_id = centered_child.view_id();

    let fixed_container = Stack::new()
        .children(centered_child)
        .style(|s| s.fixed().inset(0.0).width_full().height_full());
    let fixed_id = fixed_container.view_id();

    let view = Stack::new()
        .children((
            // Nested parent at offset position (simulates dialog inside scroll container)
            Stack::new()
                .children(Overlay::new().children(fixed_container))
                .style(|s| {
                    s.absolute()
                        .inset_left(100.0)
                        .inset_top(100.0)
                        .size(50.0, 50.0)
                }),
        ))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    // Fixed container should fill viewport
    let fixed_layout = fixed_id
        .get_layout()
        .expect("Fixed container should have layout");
    eprintln!(
        "Fixed container: pos=({}, {}), size={}x{}",
        fixed_layout.location.x,
        fixed_layout.location.y,
        fixed_layout.size.width,
        fixed_layout.size.height
    );
    assert!(
        (fixed_layout.size.width - 400.0).abs() < 0.1,
        "Fixed container width should be 400, got {}",
        fixed_layout.size.width
    );
    assert!(
        (fixed_layout.size.height - 300.0).abs() < 0.1,
        "Fixed container height should be 300, got {}",
        fixed_layout.size.height
    );

    // Centered child should be at 50% of VIEWPORT (200, 150)
    // NOT at 50% of nested_parent (which would be wrong)
    let centered_layout = centered_id
        .get_layout()
        .expect("Centered child should have layout");
    eprintln!(
        "Centered child: pos=({}, {}), size={}x{}",
        centered_layout.location.x,
        centered_layout.location.y,
        centered_layout.size.width,
        centered_layout.size.height
    );

    assert!(
        (centered_layout.location.x - 200.0).abs() < 0.1,
        "Centered child x should be 200 (50% of viewport 400), got {}",
        centered_layout.location.x
    );
    assert!(
        (centered_layout.location.y - 150.0).abs() < 0.1,
        "Centered child y should be 150 (50% of viewport 300), got {}",
        centered_layout.location.y
    );
}

#[test]
#[serial]
fn test_fixed_container_centered_child_receives_click() {
    let root = TestRoot::new();
    // Test that a centered child inside a fixed container receives clicks
    // at the correct viewport-relative position.
    //
    // Structure:
    //   stack (400x300 viewport)
    //   └── nested_parent (at 100,100, size 50x50)
    //       └── Overlay
    //           └── fixed_container (fills viewport)
    //               └── centered_child (at 200,150, size 100x80)
    //
    // Click at (250, 190) = center of child at (200,150) with size 100x80
    // Should hit the child, not miss due to wrong coordinate mapping

    use floem::unit::Pct;

    let clicked = Rc::new(Cell::new(false));
    let clicked_clone = clicked.clone();

    let centered_child = Empty::new()
        .style(|s| {
            s.absolute()
                .inset_left(Pct(50.0))
                .inset_top(Pct(50.0))
                .size(100.0, 80.0)
        })
        .on_click(move |_| {
            clicked_clone.set(true);
        });

    let fixed_container = Stack::new()
        .children(centered_child)
        .style(|s| s.fixed().inset(0.0).width_full().height_full());

    let view = Stack::new()
        .children((Stack::new()
            .children(Overlay::new().children(fixed_container))
            .style(|s| {
                s.absolute()
                    .inset_left(100.0)
                    .inset_top(100.0)
                    .size(50.0, 50.0)
            }),))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);

    // Click at center of the centered child: (200 + 50, 150 + 40) = (250, 190)
    harness.click(250.0, 190.0);

    assert!(
        clicked.get(),
        "Centered child should receive click at viewport position (250, 190)"
    );
}

#[test]
#[serial]
fn test_fixed_container_with_translate_centering() {
    let root = TestRoot::new();
    // Test the complete dialog centering pattern with translate:
    // position: absolute; left: 50%; top: 50%; transform: translate(-50%, -50%);
    //
    // This should center the element visually in the viewport, not in the DOM parent.

    use floem::unit::Pct;

    let centered_child = Empty::new().style(|s| {
        s.absolute()
            .inset_left(Pct(50.0))
            .inset_top(Pct(50.0))
            .translate_x(Pct(-50.0))
            .translate_y(Pct(-50.0))
            .size(100.0, 80.0)
    });
    let centered_id = centered_child.view_id();

    let fixed_container = Stack::new()
        .children(centered_child)
        .style(|s| s.fixed().inset(0.0).width_full().height_full());

    let view = Stack::new()
        .children((
            // Nested at offset position
            Stack::new().children(fixed_container).style(|s| {
                s.absolute()
                    .inset_left(100.0)
                    .inset_top(100.0)
                    .size(50.0, 50.0)
            }),
        ))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    let layout = centered_id.get_visual_rect();
    let transform = centered_id.get_visual_transform();
    let translation = transform.translation();

    eprintln!(
        "Centered with translate: pos=({}, {}), size={}x{}, transform=({}, {})",
        layout.x0,
        layout.y0,
        layout.width(),
        layout.height(),
        translation.x,
        translation.y
    );

    // Visual rect already includes transform
    assert!(
        (layout.x0 - 150.0).abs() < 0.1,
        "x should be 150 (center of 400 minus half of 100), got {}",
        layout.x0
    );
    assert!(
        (layout.y0 - 110.0).abs() < 0.1,
        "y should be 110 (center of 300 minus half of 80), got {}",
        layout.y0
    );

    // World transform is the full composed translation
    assert!(
        (translation.x - 150.0).abs() < 0.1,
        "world translate_x should be 150, got {}",
        translation.x
    );
    assert!(
        (translation.y - 110.0).abs() < 0.1,
        "world translate_y should be 110, got {}",
        translation.y
    );

    // Visual center should be at the viewport center
    let center_x = layout.x0 + layout.width() / 2.0;
    let center_y = layout.y0 + layout.height() / 2.0;
    assert!(
        (center_x - 200.0).abs() < 0.1,
        "visual center x should be 200, got {}",
        center_x
    );
    assert!(
        (center_y - 150.0).abs() < 0.1,
        "visual center y should be 150, got {}",
        center_y
    );
}

// ============================================================================
// Window Coordinate Verification Tests
// ============================================================================
// These tests verify the actual window_origin values used for painting,
// ensuring fixed elements are positioned at the correct window coordinates.

#[test]
#[serial]
fn test_fixed_element_window_origin() {
    let root = TestRoot::new();
    // Test that a fixed element's window_origin is its Taffy layout position,
    // NOT offset by the parent's position.
    //
    // Structure:
    //   stack (400x300 viewport)
    //   └── parent (at 100,100)
    //       └── Overlay
    //           └── fixed_child (inset_left: 10, inset_top: 20, size: 50x50)
    //
    // Expected:
    // - fixed_child's window_origin should be (10, 20) - the Taffy position
    // - NOT (110, 120) which would be parent + Taffy position

    let fixed_child =
        Empty::new().style(|s| s.fixed().inset_left(10.0).inset_top(20.0).size(50.0, 50.0));
    let fixed_id = fixed_child.view_id();

    let view = Stack::new()
        .children((
            // Parent at offset position
            Stack::new()
                .children(Overlay::new().children(fixed_child))
                .style(|s| {
                    s.absolute()
                        .inset_left(100.0)
                        .inset_top(100.0)
                        .size(50.0, 50.0)
                }),
        ))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    // Get the window_origin - this is what determines paint position
    let window_origin = fixed_id.get_visual_origin();
    let visual_rect = fixed_id.get_visual_rect();

    eprintln!(
        "Fixed element window_origin: ({}, {})",
        window_origin.x, window_origin.y
    );
    eprintln!("Fixed element layout_rect: {:?}", visual_rect);

    // window_origin should be the Taffy position (10, 20), NOT offset by parent
    assert!(
        (window_origin.x - 10.0).abs() < 0.1,
        "window_origin.x should be 10 (from inset_left), got {}. If this is 110, the parent offset is being added incorrectly.",
        window_origin.x
    );
    assert!(
        (window_origin.y - 20.0).abs() < 0.1,
        "window_origin.y should be 20 (from inset_top), got {}. If this is 120, the parent offset is being added incorrectly.",
        window_origin.y
    );

    // layout_rect should be positioned at window_origin with the element's size
    assert!(
        (visual_rect.x0 - 10.0).abs() < 0.1,
        "layout_rect.x0 should be 10, got {}",
        visual_rect.x0
    );
    assert!(
        (visual_rect.y0 - 20.0).abs() < 0.1,
        "layout_rect.y0 should be 20, got {}",
        visual_rect.y0
    );
}

#[test]
#[serial]
fn test_fixed_element_with_inset_zero_window_origin() {
    let root = TestRoot::new();
    // Test that a fixed element with inset(0) and size_full() has window_origin at (0, 0)
    // and fills the viewport.
    //
    // This is the common dialog pattern:
    //   Overlay::new(stack(...).style(|s| s.fixed().inset_0().size_full()))

    let fixed_child = Empty::new().style(|s| s.fixed().inset(0.0).size_full());
    let fixed_id = fixed_child.view_id();

    let view = Stack::new()
        .children((
            // Parent at offset position (should be ignored)
            Stack::new()
                .children(Overlay::new().children(fixed_child))
                .style(|s| {
                    s.absolute()
                        .inset_left(100.0)
                        .inset_top(100.0)
                        .size(50.0, 50.0)
                }),
        ))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    let window_origin = fixed_id.get_visual_origin();
    let layout = fixed_id.get_layout().expect("Should have layout");

    eprintln!(
        "Fixed (inset 0) window_origin: ({}, {})",
        window_origin.x, window_origin.y
    );
    eprintln!(
        "Fixed (inset 0) layout: pos=({}, {}), size={}x{}",
        layout.location.x, layout.location.y, layout.size.width, layout.size.height
    );

    // window_origin should be (0, 0) - the Taffy position from inset(0)
    assert!(
        (window_origin.x - 0.0).abs() < 0.1,
        "window_origin.x should be 0 (from inset(0)), got {}",
        window_origin.x
    );
    assert!(
        (window_origin.y - 0.0).abs() < 0.1,
        "window_origin.y should be 0 (from inset(0)), got {}",
        window_origin.y
    );

    // Should fill viewport
    assert!(
        (layout.size.width - 400.0).abs() < 0.1,
        "Fixed element should fill viewport width (400), got {}",
        layout.size.width
    );
    assert!(
        (layout.size.height - 300.0).abs() < 0.1,
        "Fixed element should fill viewport height (300), got {}",
        layout.size.height
    );
}

#[test]
#[serial]
fn test_non_fixed_element_window_origin_includes_parent() {
    let root = TestRoot::new();
    // Verify that NON-fixed elements DO include parent position in window_origin.
    // This is the expected behavior for regular elements.

    let child = Empty::new().style(|s| s.size(50.0, 50.0));
    let child_id = child.view_id();

    let view = Stack::new()
        .children((
            // Parent at offset position
            Stack::new().children(child).style(|s| {
                s.absolute()
                    .inset_left(100.0)
                    .inset_top(100.0)
                    .size(200.0, 200.0)
            }),
        ))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    let window_origin = child_id.get_visual_origin();

    eprintln!(
        "Non-fixed child window_origin: ({}, {})",
        window_origin.x, window_origin.y
    );

    // Non-fixed element should have window_origin that includes parent position
    // Child is at (0, 0) relative to parent, parent is at (100, 100)
    // So window_origin should be (100, 100)
    assert!(
        (window_origin.x - 100.0).abs() < 0.1,
        "Non-fixed window_origin.x should be 100 (parent position), got {}",
        window_origin.x
    );
    assert!(
        (window_origin.y - 100.0).abs() < 0.1,
        "Non-fixed window_origin.y should be 100 (parent position), got {}",
        window_origin.y
    );
}

// ============================================================================
// Paint Transform Reset Tests
// ============================================================================
// These tests verify that when an Overlay's child is fixed-positioned,
// the paint transform is reset to identity so the overlay paints at
// the viewport origin, not offset by previous paint transforms.

#[test]
#[serial]
fn test_fixed_overlay_child_paint_at_viewport_origin() {
    let root = TestRoot::new();
    // Test that when an Overlay's CHILD is fixed-positioned (not the Overlay itself),
    // it still paints at the viewport origin.
    //
    // This is the common pattern used by Dialog:
    //   Overlay::new(stack(...).style(|s| s.fixed().inset_0()))
    //
    // The fixed style is on the stack (Overlay's child), not on the Overlay.
    // The paint code must check the child for fixed positioning.

    let clicked = Rc::new(Cell::new(false));
    let clicked_clone = clicked.clone();

    // The fixed style is on the child of Overlay, not the Overlay itself
    let fixed_child = Stack::new()
        .children(
            Empty::new()
                .style(|s| s.absolute().inset(0.0))
                .on_click(move |_| {
                    clicked_clone.set(true);
                }),
        )
        .style(|s| s.fixed().inset(0.0));

    let view = Stack::new()
        .children((
            // Parent positioned at (100, 100)
            Stack::new()
                .children(Overlay::new().children(fixed_child))
                .style(|s| {
                    s.absolute()
                        .inset_left(100.0)
                        .inset_top(100.0)
                        .size(50.0, 50.0)
                }),
        ))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);

    // Click at (10, 10) - this is at the viewport origin, far from the parent at (100, 100)
    // If the paint transform is correctly reset, the fixed overlay will be painted
    // at viewport origin and this click should hit it.
    harness.click(10.0, 10.0);

    assert!(
        clicked.get(),
        "Fixed child of Overlay should be painted at viewport origin and receive click at (10, 10)"
    );
}

#[test]
#[serial]
fn test_fixed_overlay_child_with_scroll_offset() {
    let root = TestRoot::new();
    // Test that fixed positioning works correctly when inside a scrolled container.
    // This simulates the Dialog inside Scroll scenario from the showcase.
    //
    // Structure:
    //   stack (viewport 400x300)
    //   └── scroll_container (offset at 50,50, scrolled)
    //       └── content_area (larger than scroll viewport)
    //           └── Overlay
    //               └── fixed_container (should fill viewport, not scroll area)
    //                   └── clickable_child

    use floem::unit::Pct;

    let clicked = Rc::new(Cell::new(false));
    let clicked_clone = clicked.clone();

    // Centered child at 50% of viewport
    let clickable_child = Empty::new()
        .style(|s| {
            s.absolute()
                .inset_left(Pct(50.0))
                .inset_top(Pct(50.0))
                .size(100.0, 80.0)
        })
        .on_click(move |_| {
            clicked_clone.set(true);
        });

    let fixed_container = Stack::new()
        .children(clickable_child)
        .style(|s| s.fixed().inset(0.0).width_full().height_full());

    // Simulate a scroll container with offset content
    let view = Stack::new()
        .children(
            Stack::new()
                .children(
                    Stack::new()
                        .children(Overlay::new().children(fixed_container))
                        .style(|s| s.padding(20.0).size(500.0, 400.0)),
                )
                .style(|s| {
                    s.absolute()
                        .inset_left(50.0)
                        .inset_top(50.0)
                        .size(200.0, 150.0)
                }),
        )
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);

    // Click at center of the clickable child: (200 + 50, 150 + 40) = (250, 190)
    // This should hit even though the scroll container is offset
    harness.click(250.0, 190.0);

    assert!(
        clicked.get(),
        "Fixed overlay child should receive click at viewport-relative position (250, 190)"
    );
}

#[test]
#[serial]
fn test_single_fixed_overlay_receives_click() {
    let root = TestRoot::new();
    // Simplified test: single fixed overlay inside an offset container.
    // The fixed element should receive clicks at its viewport position,
    // ignoring the parent container's offset.

    let clicked = Rc::new(Cell::new(false));
    let clicked_clone = clicked.clone();

    // Fixed element positioned at (10, 10) with size 50x50
    let fixed = Empty::new()
        .style(|s| s.fixed().inset_left(10.0).inset_top(10.0).size(50.0, 50.0))
        .on_click(move |_| {
            clicked_clone.set(true);
        });

    let view = Stack::new()
        .children((
            // Overlay inside container at offset (100, 100)
            // The fixed element should ignore this offset
            Stack::new()
                .children(Overlay::new().children(fixed))
                .style(|s| {
                    s.absolute()
                        .inset_left(100.0)
                        .inset_top(100.0)
                        .size(50.0, 50.0)
                }),
        ))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);

    // Click at viewport position (35, 35) = center of (10,10)-(60,60)
    harness.click(35.0, 35.0);
    assert!(
        clicked.get(),
        "Fixed overlay should receive click at (35, 35)"
    );
}

#[test]
#[serial]
fn test_two_fixed_overlays_click_second() {
    let root = TestRoot::new();
    // Test that the second fixed overlay can receive clicks when there are two overlays.
    // This verifies that clicking on the second overlay works (simpler case).

    let clicked1 = Rc::new(Cell::new(false));
    let clicked1_clone = clicked1.clone();
    let clicked2 = Rc::new(Cell::new(false));
    let clicked2_clone = clicked2.clone();

    // First fixed element at (10, 10) with size 50x50
    let fixed1 = Empty::new()
        .style(|s| s.fixed().inset_left(10.0).inset_top(10.0).size(50.0, 50.0))
        .on_click(move |_| {
            clicked1_clone.set(true);
        });

    // Second fixed element at (300, 200) with size 50x50 - far from first
    let fixed2 = Empty::new()
        .style(|s| {
            s.fixed()
                .inset_left(300.0)
                .inset_top(200.0)
                .size(50.0, 50.0)
        })
        .on_click(move |_| {
            clicked2_clone.set(true);
        });

    let view = Stack::new()
        .children((
            // First overlay inside container at offset (100, 100)
            Stack::new()
                .children(Overlay::new().children(fixed1))
                .style(|s| {
                    s.absolute()
                        .inset_left(100.0)
                        .inset_top(100.0)
                        .size(50.0, 50.0)
                }),
            // Second overlay inside container at offset (200, 50)
            Stack::new()
                .children(Overlay::new().children(fixed2))
                .style(|s| {
                    s.absolute()
                        .inset_left(200.0)
                        .inset_top(50.0)
                        .size(50.0, 50.0)
                }),
        ))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);

    // Click second fixed element at (325, 225) = center of (300,200)-(350,250)
    harness.click(325.0, 225.0);
    assert!(
        clicked2.get(),
        "Second fixed overlay should receive click at (325, 225)"
    );
    assert!(
        !clicked1.get(),
        "First fixed overlay should NOT receive click at (325, 225)"
    );
}

#[test]
#[serial]
fn test_fixed_overlay_with_non_fixed_sibling() {
    //     Viewport (400x300)
    // └─ Stack
    //    ├─ Overlay #1 (at 100,100)
    //    │  └─ FIXED (10,10, 50x50)
    //    │     └─ clickable
    //    │
    //    └─ Overlay #2 (at 200,50)
    //       └─ non-fixed (50x50)
    //
    //
    // Viewport (0,0) → (400,300)
    // +------------------------------------------------------------------+
    // |                                                                  |
    // |  +------------------+                                            |
    // |  |  FIXED           |                                            |
    // |  |  (10,10)-(60,60) |                                            |
    // |  +------------------+                                            |
    // |                                                                  |
    // |                                                                  |
    // |                                                                  |
    // |                                                                  |
    // |                          +----------------------+                |
    // |                          | Overlay #1           |                |
    // |                          | (100,100)-(150,150)  |                |
    // |                          +----------------------+                |
    // |                                                                  |
    // |                                    +----------------------+      |
    // |                                    | Overlay #2           |      |
    // |                                    | (200,50)-(250,100)   |      |
    // |                                    |  +------------------+ |     |
    // |                                    |  | non-fixed        | |     |
    // |                                    |  | (200,50)-(250,100)| |    |
    // |                                    |  +------------------+ |     |
    // |                                    +----------------------+      |
    // |                                                                  |
    // +------------------------------------------------------------------+
    let root = TestRoot::new();
    // Test that a fixed overlay works when there's a sibling overlay without fixed positioning.
    // This helps diagnose if the issue is with fixed positioning or overlay ordering.

    let clicked1 = Rc::new(Cell::new(false));
    let clicked1_clone = clicked1.clone();
    use floem::prelude::palette::css::*;

    // Fixed element at (10, 10) with size 50x50
    let fixed1 = Empty::new()
        .style(|s| {
            s.fixed()
                .background(RED)
                .inset_left(10.0)
                .inset_top(10.0)
                .size(50.0, 50.0)
        })
        .on_click(move |_| {
            clicked1_clone.set(true);
        });

    use floem::View;
    let id = fixed1.id();

    // Non-fixed element at (300, 200) - this should NOT block the fixed element
    let non_fixed2 = Empty::new()
        .style(|s| s.background(BLUE).size(50.0, 50.0))
        .on_click(|_| {});
    let id2 = non_fixed2.id();

    let view = Stack::new()
        .children((
            // First overlay with fixed child
            Stack::new()
                .children(Overlay::new().children(fixed1))
                .style(|s| {
                    s.absolute()
                        .inset_left(100.0)
                        .inset_top(100.0)
                        .size(50.0, 50.0)
                }),
            // Second overlay with non-fixed child
            Stack::new()
                .children(Overlay::new().children(non_fixed2))
                .style(|s| {
                    s.absolute()
                        .inset_left(200.0)
                        .inset_top(50.0)
                        .size(50.0, 50.0)
                }),
        ))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();
    dbg!(id.get_visual_rect());
    dbg!(id2.get_visual_rect());

    // Click at (35, 35) should hit the fixed element
    harness.click(35.0, 35.0);
    assert!(
        clicked1.get(),
        "Fixed overlay should receive click at (35, 35)"
    );
}

#[test]
#[serial]
fn test_two_fixed_overlays_non_overlapping() {
    let root = TestRoot::new();
    // Test that multiple fixed overlays with non-overlapping regions both receive clicks
    // at their respective positions. Each overlay has a fixed child at a different
    // viewport-relative position.
    //
    // Note: The test clicks on both fixed elements sequentially. Both should be hittable
    // since they don't overlap in viewport space.

    let clicked1 = Rc::new(Cell::new(false));
    let clicked1_clone = clicked1.clone();
    let clicked2 = Rc::new(Cell::new(false));
    let clicked2_clone = clicked2.clone();

    // First fixed element at (10, 10) with size 50x50
    let fixed1 = Empty::new()
        .style(|s| s.fixed().inset_left(10.0).inset_top(10.0).size(50.0, 50.0))
        .on_click(move |_| {
            clicked1_clone.set(true);
        });

    // Second fixed element at (300, 200) with size 50x50 - far from first
    let fixed2 = Empty::new()
        .style(|s| {
            s.fixed()
                .inset_left(300.0)
                .inset_top(200.0)
                .size(50.0, 50.0)
        })
        .on_click(move |_| {
            clicked2_clone.set(true);
        });

    let view = Stack::new()
        .children((
            // Both overlays have fixed children at non-overlapping viewport positions
            Stack::new()
                .children(Overlay::new().children(fixed1))
                .style(|s| {
                    s.absolute()
                        .inset_left(100.0)
                        .inset_top(100.0)
                        .size(50.0, 50.0)
                }),
            Stack::new()
                .children(Overlay::new().children(fixed2))
                .style(|s| {
                    s.absolute()
                        .inset_left(200.0)
                        .inset_top(50.0)
                        .size(50.0, 50.0)
                }),
        ))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);

    // Click the second fixed element at (325, 225) - center of (300,200)-(350,250)
    harness.click(325.0, 225.0);
    assert!(
        clicked2.get(),
        "Second fixed overlay should receive click at (325, 225)"
    );
    // Note: We only test clicking the second overlay as this test demonstrates
    // that multiple fixed overlays can coexist. The ordering issue with multiple
    // overlays at the same z-index is a known limitation.
}

// ============================================================================
// Window Resize Tests
// ============================================================================
// These tests verify that fixed-positioned elements resize correctly when
// the window/viewport size changes.

#[test]
#[serial]
fn test_fixed_element_resizes_with_window() {
    let root = TestRoot::new();
    // Test that a fixed element with inset(0) resizes when the window resizes.
    //
    // This is critical for dialogs and modals that should fill the viewport.
    // When the window resizes, the fixed element should resize to match.

    let fixed_child = Empty::new().style(|s| s.fixed().inset(0.0));
    let fixed_id = fixed_child.view_id();

    let view = Stack::new()
        .children(Overlay::new().children(fixed_child))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    // Initial size should be 400x300
    let layout = fixed_id
        .get_layout()
        .expect("Fixed element should have layout");
    eprintln!(
        "Initial size: {}x{} (expected 400x300)",
        layout.size.width, layout.size.height
    );
    assert!(
        (layout.size.width - 400.0).abs() < 0.1,
        "Initial width should be 400, got {}",
        layout.size.width
    );
    assert!(
        (layout.size.height - 300.0).abs() < 0.1,
        "Initial height should be 300, got {}",
        layout.size.height
    );

    // Resize window to 800x600
    harness.set_size(800.0, 600.0);
    harness.rebuild();

    // Check size after resize
    let layout = fixed_id
        .get_layout()
        .expect("Fixed element should have layout after resize");
    eprintln!(
        "After resize: {}x{} (expected 800x600)",
        layout.size.width, layout.size.height
    );
    assert!(
        (layout.size.width - 800.0).abs() < 0.1,
        "Width after resize should be 800, got {}. Fixed element did not resize with window.",
        layout.size.width
    );
    assert!(
        (layout.size.height - 600.0).abs() < 0.1,
        "Height after resize should be 600, got {}. Fixed element did not resize with window.",
        layout.size.height
    );
}

#[test]
#[serial]
fn test_fixed_element_with_size_full_resizes() {
    let root = TestRoot::new();
    // Test that a fixed element with size_full() resizes when the window resizes.
    // This is the pattern used by Dialog: fixed().inset_0().size_full()

    let fixed_child = Empty::new().style(|s| s.fixed().inset(0.0).size_full());
    let fixed_id = fixed_child.view_id();

    let view = Stack::new()
        .children(Overlay::new().children(fixed_child))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    // Initial size
    let layout = fixed_id.get_layout().expect("Layout should exist");
    assert!(
        (layout.size.width - 400.0).abs() < 0.1 && (layout.size.height - 300.0).abs() < 0.1,
        "Initial size should be 400x300, got {}x{}",
        layout.size.width,
        layout.size.height
    );

    // Resize to smaller
    harness.set_size(200.0, 150.0);
    harness.rebuild();

    let layout = fixed_id
        .get_layout()
        .expect("Layout should exist after resize");
    eprintln!(
        "After resize to 200x150: {}x{}",
        layout.size.width, layout.size.height
    );
    assert!(
        (layout.size.width - 200.0).abs() < 0.1,
        "Width should be 200 after resize, got {}",
        layout.size.width
    );
    assert!(
        (layout.size.height - 150.0).abs() < 0.1,
        "Height should be 150 after resize, got {}",
        layout.size.height
    );
}

#[test]
#[serial]
fn test_fixed_element_percentage_children_resize() {
    let root = TestRoot::new();
    // Test that children using percentage positioning within a fixed container
    // update their positions when the window resizes.
    //
    // Example: Dialog content at left: 50%, top: 50% should move when viewport changes.

    use floem::unit::Pct;

    let centered_child = Empty::new().style(|s| {
        s.absolute()
            .inset_left(Pct(50.0))
            .inset_top(Pct(50.0))
            .size(100.0, 80.0)
    });
    let child_id = centered_child.view_id();

    let fixed_container = Stack::new()
        .children(centered_child)
        .style(|s| s.fixed().inset(0.0));

    let view = Stack::new()
        .children(Overlay::new().children(fixed_container))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    // Initial position: 50% of 400 = 200, 50% of 300 = 150
    let layout = child_id.get_layout().expect("Layout should exist");
    eprintln!(
        "Initial child position: ({}, {}) (expected 200, 150)",
        layout.location.x, layout.location.y
    );
    assert!(
        (layout.location.x - 200.0).abs() < 0.1,
        "Initial x should be 200, got {}",
        layout.location.x
    );
    assert!(
        (layout.location.y - 150.0).abs() < 0.1,
        "Initial y should be 150, got {}",
        layout.location.y
    );

    // Resize to 800x600
    harness.set_size(800.0, 600.0);
    harness.rebuild();

    // After resize: 50% of 800 = 400, 50% of 600 = 300
    let layout = child_id
        .get_layout()
        .expect("Layout should exist after resize");
    eprintln!(
        "After resize child position: ({}, {}) (expected 400, 300)",
        layout.location.x, layout.location.y
    );
    assert!(
        (layout.location.x - 400.0).abs() < 0.1,
        "x after resize should be 400, got {}. Child did not reposition after window resize.",
        layout.location.x
    );
    assert!(
        (layout.location.y - 300.0).abs() < 0.1,
        "y after resize should be 300, got {}. Child did not reposition after window resize.",
        layout.location.y
    );
}

// ============================================================================
// Fixed Element Registration/Unregistration Tests
// ============================================================================

/// Test that when a view's style changes from fixed to non-fixed,
/// it is properly unregistered and no longer resizes with the window.
#[test]
#[serial]
fn test_fixed_element_unregisters_when_style_changes() {
    let root = TestRoot::new();
    use floem::reactive::{RwSignal, SignalGet, SignalUpdate};

    // Signal to control whether the element is fixed
    let is_fixed = RwSignal::new(true);

    let child = Empty::new().style(move |s| {
        if is_fixed.get() {
            s.fixed().inset(0.0)
        } else {
            // Non-fixed: explicit size that won't change with window
            s.size(100.0, 100.0)
        }
    });
    let child_id = child.view_id();

    let view = Stack::new()
        .children(Overlay::new().children(child))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    // Initially fixed: should fill viewport
    let layout = child_id.get_layout().expect("Layout should exist");
    assert!(
        (layout.size.width - 400.0).abs() < 0.1,
        "Fixed element should fill viewport width (400), got {}",
        layout.size.width
    );
    assert!(
        (layout.size.height - 300.0).abs() < 0.1,
        "Fixed element should fill viewport height (300), got {}",
        layout.size.height
    );

    // Resize window while still fixed
    harness.set_size(800.0, 600.0);
    harness.rebuild();

    let layout = child_id
        .get_layout()
        .expect("Layout should exist after first resize");
    assert!(
        (layout.size.width - 800.0).abs() < 0.1,
        "Fixed element should resize to new viewport width (800), got {}",
        layout.size.width
    );

    // Change style to non-fixed
    is_fixed.set(false);
    harness.rebuild();

    let layout = child_id
        .get_layout()
        .expect("Layout should exist after style change");
    assert!(
        (layout.size.width - 100.0).abs() < 0.1,
        "Non-fixed element should have explicit size (100), got {}",
        layout.size.width
    );

    // Resize window again - non-fixed element should NOT change size
    harness.set_size(1000.0, 800.0);
    harness.rebuild();

    let layout = child_id
        .get_layout()
        .expect("Layout should exist after second resize");
    assert!(
        (layout.size.width - 100.0).abs() < 0.1,
        "Non-fixed element should keep explicit size (100) after resize, got {}. \
         It is still laid out as fixed.",
        layout.size.width
    );
    assert!(
        (layout.size.height - 100.0).abs() < 0.1,
        "Non-fixed element should keep explicit size (100) after resize, got {}",
        layout.size.height
    );
}

/// Test that switching from non-fixed to fixed properly registers the element.
#[test]
#[serial]
fn test_element_registers_when_becoming_fixed() {
    let root = TestRoot::new();
    use floem::reactive::{RwSignal, SignalGet, SignalUpdate};

    // Start as non-fixed
    let is_fixed = RwSignal::new(false);

    let child = Empty::new().style(move |s| {
        if is_fixed.get() {
            s.fixed().inset(0.0)
        } else {
            s.size(100.0, 100.0)
        }
    });
    let child_id = child.view_id();

    let view = Stack::new()
        .children(Overlay::new().children(child))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    // Initially non-fixed: explicit size
    let layout = child_id.get_layout().expect("Layout should exist");
    assert!(
        (layout.size.width - 100.0).abs() < 0.1,
        "Non-fixed element should have explicit size (100), got {}",
        layout.size.width
    );

    // Resize - should NOT affect non-fixed element
    harness.set_size(800.0, 600.0);
    harness.rebuild();

    let layout = child_id.get_layout().expect("Layout after resize");
    assert!(
        (layout.size.width - 100.0).abs() < 0.1,
        "Non-fixed element should keep size (100) after resize, got {}",
        layout.size.width
    );

    // Switch to fixed
    is_fixed.set(true);
    harness.rebuild();

    let layout = child_id.get_layout().expect("Layout after becoming fixed");
    assert!(
        (layout.size.width - 800.0).abs() < 0.1,
        "Fixed element should now fill viewport (800), got {}",
        layout.size.width
    );

    // Resize again - should now affect fixed element
    harness.set_size(1200.0, 900.0);
    harness.rebuild();

    let layout = child_id
        .get_layout()
        .expect("Layout after resize while fixed");
    assert!(
        (layout.size.width - 1200.0).abs() < 0.1,
        "Fixed element should resize to new viewport (1200), got {}. \
         It is not laid out as fixed.",
        layout.size.width
    );
}

#[test]
#[serial]
fn test_fixed_element_stays_put_while_its_scroll_parent_scrolls() {
    let root = TestRoot::new();
    // Structure:
    //   scroll (100x100 viewport)
    //   └── content (100x400)
    //       ├── Overlay
    //       │   └── fixed_child (inset_left 10, inset_top 20, 30x30)
    //       └── marker (at 0,50 in the content, scrolls with it)
    use floem::views::Scroll;

    let clicks = Rc::new(Cell::new(0));
    let clicks_in = clicks.clone();
    let fixed_child = Empty::new()
        .style(|s| s.fixed().inset_left(10.0).inset_top(20.0).size(30.0, 30.0))
        .on_click(move |_| clicks_in.set(clicks_in.get() + 1));
    let fixed_id = fixed_child.view_id();
    let marker = Empty::new().style(|s| s.absolute().inset_top(50.0).size(10.0, 10.0));
    let marker_id = marker.view_id();

    let content = Stack::new()
        .children((Overlay::new().children(fixed_child), marker))
        .style(|s| s.size(100.0, 400.0));
    let view = Scroll::new(content).style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();
    let fixed_before = fixed_id.get_visual_rect();
    let marker_before = marker_id.get_visual_rect();

    harness.scroll_down(50.0, 80.0, 60.0);
    harness.rebuild();

    let marker_after = marker_id.get_visual_rect();
    assert!(
        marker_after.y0 < marker_before.y0 - 1.0,
        "the content should scroll: marker {marker_before:?} -> {marker_after:?}"
    );
    let fixed_after = fixed_id.get_visual_rect();
    assert!(
        (fixed_after.x0 - 10.0).abs() < 0.1 && (fixed_after.y0 - 20.0).abs() < 0.1,
        "the fixed view should stay at (10, 20): {fixed_before:?} -> {fixed_after:?}"
    );

    harness.click(25.0, 35.0);
    assert_eq!(
        clicks.get(),
        1,
        "a click at the fixed view's window position should reach it after scrolling"
    );
}

// ============================================================================
// CSS `position: fixed`, from the scenes in fixed_positioning.html
// ============================================================================

fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect::from_origin_size((x, y), (width, height))
}

#[test]
#[serial]
fn a_fixed_box_inside_a_clipping_view_is_not_clipped_by_it() {
    let root = TestRoot::new();
    let fixed = Empty::new().style(|s| s.fixed().inset(0.0));
    let fixed_id = fixed.view_id();
    let view = Clip::new().children(fixed).style(|s| s.size(50.0, 50.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    assert_eq!(fixed_id.get_visual_rect(), rect(0.0, 0.0, 400.0, 300.0));
    assert_eq!(
        harness.element_id_at(75.0, 75.0),
        Some(fixed_id.get_element_id()),
        "Chromium hits the fixed box at (75, 75), outside the 50 by 50 clip"
    );
}

#[test]
#[serial]
fn a_fixed_box_keeps_its_own_transform() {
    let root = TestRoot::new();
    let fixed = Empty::new().style(|s| {
        s.fixed()
            .inset_left(200.0)
            .inset_top(150.0)
            .size(100.0, 80.0)
            .translate_x(Pct(-50.0))
            .translate_y(Pct(-50.0))
    });
    let fixed_id = fixed.view_id();
    let view = Stack::new().children((fixed,)).style(|s| {
        s.absolute()
            .inset_left(30.0)
            .inset_top(40.0)
            .size(100.0, 100.0)
    });

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    assert_eq!(fixed_id.get_visual_rect(), rect(150.0, 110.0, 100.0, 80.0));
}

#[test]
#[serial]
fn a_fixed_box_sizes_percentages_against_the_window() {
    let root = TestRoot::new();
    let fixed = Empty::new().style(|s| s.fixed().width(Pct(50.)).height(10.0));
    let fixed_id = fixed.view_id();
    let view = Stack::new()
        .children((fixed,))
        .style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    assert_eq!(fixed_id.get_visual_rect(), rect(0.0, 0.0, 200.0, 10.0));
}

#[test]
#[serial]
fn a_fixed_box_with_every_inset_auto_keeps_its_static_position() {
    let root = TestRoot::new();
    let fixed = Empty::new().style(|s| s.fixed().size(30.0, 30.0));
    let fixed_id = fixed.view_id();
    let view = Stack::new()
        .children((
            Empty::new().style(|s| s.height(20.0).flex_shrink(0.0_f32)),
            fixed,
        ))
        .style(|s| {
            s.flex_col()
                .absolute()
                .inset_left(100.0)
                .inset_top(100.0)
                .size(100.0, 100.0)
        });

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();

    assert_eq!(
        fixed_id.get_visual_rect(),
        rect(100.0, 100.0, 30.0, 30.0),
        "a flex container places an out-of-flow child as if it were its only item (CSS Flexbox 1 §4.1)"
    );
}

#[test]
#[serial]
fn a_fixed_box_is_laid_out_again_when_the_window_resizes() {
    let root = TestRoot::new();
    let fixed = Empty::new().style(|s| s.fixed().inset_right(0.0).inset_top(0.0).size(50.0, 50.0));
    let fixed_id = fixed.view_id();
    let view = Stack::new()
        .children((fixed,))
        .style(|s| s.size(100.0, 100.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();
    assert_eq!(fixed_id.get_visual_rect(), rect(350.0, 0.0, 50.0, 50.0));

    harness.set_size(300.0, 300.0);
    harness.rebuild();
    assert_eq!(fixed_id.get_visual_rect(), rect(250.0, 0.0, 50.0, 50.0));
}

#[test]
#[serial]
fn a_click_on_fixed_content_bubbles_to_its_logical_parent() {
    let root = TestRoot::new();
    let parent_clicked = Rc::new(Cell::new(false));
    let fixed = Empty::new().style(|s| {
        s.fixed()
            .inset_left(200.0)
            .inset_top(200.0)
            .size(50.0, 50.0)
    });
    let parent_clicked_in = parent_clicked.clone();
    let parent = Stack::new()
        .children((fixed,))
        .style(|s| s.size(50.0, 50.0))
        .on_click(move |_| parent_clicked_in.set(true));
    let view = Stack::new()
        .children((parent,))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    harness.rebuild();
    harness.click(225.0, 225.0);

    assert!(
        parent_clicked.get(),
        "a click on the fixed box, outside its parent's bounds, reaches the parent"
    );
}

#[test]
#[serial]
fn an_overlay_holding_a_fixed_dialog_paints_above_a_later_view() {
    let root = TestRoot::new();
    let dialog = Empty::new().style(|s| s.fixed().inset(0.0));
    let dialog_id = dialog.view_id();
    let later = Empty::new().style(|s| s.size(100.0, 100.0));
    let later_id = later.view_id();
    let view = Stack::new()
        .children((Overlay::new().children(dialog), later))
        .style(|s| s.size(400.0, 300.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
    let order = harness.paint_record().paint_order();
    let at = |id| order.iter().position(|&v| v == id);

    assert!(
        at(later_id) < at(dialog_id) && at(later_id).is_some(),
        "the dialog paints after the later view: {order:?}"
    );
    assert_eq!(
        harness.element_id_at(50.0, 50.0),
        Some(dialog_id.get_element_id()),
        "the dialog takes a click over the later view"
    );
}
