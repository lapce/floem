//! Tests for the dragged view's position while a drag is under way.

use floem::HasViewId;
use floem::ParentView;
use floem::headless::HeadlessHarness;
use floem::views::{Decorators, Empty, Stack};
use floem_test::TestRoot;
use serial_test::serial;

#[test]
#[serial]
fn test_dragged_view_follows_the_pointer_inside_an_offset_parent() {
    let root = TestRoot::new();
    // Structure:
    //   stack (200x200)
    //   └── parent (at 50,40, 100x100)
    //       └── dragged (at 10,10 in the parent, 20x20), grabbed 5,5 inside
    let dragged = Empty::new()
        .style(|s| {
            s.absolute()
                .inset_left(10.0)
                .inset_top(10.0)
                .size(20.0, 20.0)
        })
        .draggable();
    let id = dragged.view_id();
    let parent = Stack::new().children(dragged).style(|s| {
        s.absolute()
            .inset_left(50.0)
            .inset_top(40.0)
            .size(100.0, 100.0)
    });
    let view = Stack::new()
        .children((parent,))
        .style(|s| s.size(200.0, 200.0));

    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    let start = id.get_visual_rect();
    assert_eq!(
        (start.x0, start.y0),
        (60.0, 50.0),
        "the view starts in its parent"
    );

    harness.pointer_down(65.0, 55.0);
    for (x, y) in [(75.0, 60.0), (120.0, 90.0), (30.0, 170.0)] {
        harness.pointer_move(x, y);
        harness.rebuild();
        let rect = id.get_visual_rect();
        assert!(
            (rect.x0 - (x - 5.0)).abs() < 0.01 && (rect.y0 - (y - 5.0)).abs() < 0.01,
            "with the pointer at ({x}, {y}) the view should be at ({}, {}), got {rect:?}",
            x - 5.0,
            y - 5.0
        );
    }
}
