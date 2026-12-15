//! Absolute and fixed boxes placed against their containing block (CSS Positioned Layout 3,
//! section 2.1), not their parent.
//!
//! Expected rects are Chromium's for the same scenes in `containing_block.html`, which says how
//! to regenerate them.

use floem::event::Event;
use floem::kurbo::Rect;
use floem::prelude::*;
use floem::style::Position;
use floem::views::DynamicContainer;
use floem_test::prelude::*;
use serial_test::serial;
use std::cell::Cell;
use std::rc::Rc;
use ui_events::keyboard::{Code, Key, KeyState, KeyboardEvent, Location, Modifiers, NamedKey};

fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect::from_origin_size((x, y), (width, height))
}

fn hits(harness: &HeadlessHarness, x: f64, y: f64, id: ViewId) -> bool {
    harness.element_id_at(x, y) == Some(id.get_element_id())
}

fn press_tab(harness: &mut HeadlessHarness) {
    harness.dispatch_event(Event::Key(
        KeyboardEvent {
            key: Key::Named(NamedKey::Tab),
            code: Code::Tab,
            modifiers: Modifiers::default(),
            location: Location::Standard,
            is_composing: false,
            repeat: false,
            state: KeyState::Down,
        }
        .into(),
    ));
}

/// The `static_parent` scene: `cb` at (100, 100), 150 by 150, holds a `Static` 50 by 50 parent
/// with margins 20 and 30, which holds a 30 by 30 absolute child with right 10 and bottom 20.
fn static_parent_scene(position: impl Fn() -> Position + 'static) -> (impl IntoView, ViewId) {
    let child = Empty::new().style(|s| {
        s.absolute()
            .inset_right(10.0)
            .inset_bottom(20.0)
            .size(30.0, 30.0)
    });
    let child_id = child.view_id();
    let parent = Stack::new().children((child,)).style(move |s| {
        s.position(position())
            .margin_left(20.0)
            .margin_top(30.0)
            .size(50.0, 50.0)
    });
    let cb = Stack::new().children((parent,)).style(|s| {
        s.absolute()
            .inset_left(100.0)
            .inset_top(100.0)
            .size(150.0, 150.0)
    });
    (
        Stack::new().children((cb,)).style(|s| s.size(300.0, 300.0)),
        child_id,
    )
}

#[test]
#[serial]
fn an_absolute_child_of_a_static_view_is_placed_against_the_views_positioned_ancestor() {
    let root = TestRoot::new();
    let (view, child) = static_parent_scene(|| Position::Static);
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();

    assert_eq!(child.get_visual_rect(), rect(210.0, 200.0, 30.0, 30.0));
    assert_eq!(
        child.get_layout_rect(),
        rect(90.0, 70.0, 30.0, 30.0),
        "get_layout stays relative to the parent"
    );
    assert!(hits(&harness, 225.0, 215.0, child));
}

#[test]
#[serial]
fn making_the_parent_relative_again_places_the_child_against_it() {
    let root = TestRoot::new();
    let is_static = RwSignal::new(true);
    let (view, child) = static_parent_scene(move || {
        if is_static.get() {
            Position::Static
        } else {
            Position::Relative
        }
    });
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();
    assert_eq!(child.get_visual_rect(), rect(210.0, 200.0, 30.0, 30.0));

    is_static.set(false);
    harness.rebuild();
    // The `relative_again` scene.
    assert_eq!(child.get_visual_rect(), rect(130.0, 130.0, 30.0, 30.0));
    assert!(hits(&harness, 145.0, 145.0, child));
}

#[test]
#[serial]
fn fixed_boxes_are_placed_against_the_window() {
    let root = TestRoot::new();
    let corner = Empty::new().style(|s| {
        s.position(Position::Fixed)
            .inset_left(10.0)
            .inset_top(20.0)
            .size(30.0, 30.0)
    });
    let corner_id = corner.view_id();
    let half = Empty::new().style(|s| {
        s.position(Position::Fixed)
            .inset_right(0.0)
            .inset_bottom(0.0)
            .width_pct(50.0)
            .height(10.0)
    });
    let half_id = half.view_id();
    let holder = Stack::new().children((corner, half)).style(|s| {
        s.absolute()
            .inset_left(100.0)
            .inset_top(100.0)
            .size(150.0, 150.0)
    });
    let view = Stack::new()
        .children((holder,))
        .style(|s| s.size(300.0, 300.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();

    assert_eq!(corner_id.get_visual_rect(), rect(10.0, 20.0, 30.0, 30.0));
    assert_eq!(half_id.get_visual_rect(), rect(150.0, 290.0, 150.0, 10.0));
    assert_eq!(
        corner_id.get_layout_rect(),
        rect(-90.0, -80.0, 30.0, 30.0),
        "get_layout stays relative to the parent"
    );
}

#[test]
#[serial]
fn a_fixed_box_in_a_scroll_stays_put_when_it_scrolls() {
    let root = TestRoot::new();
    let clicks = Rc::new(Cell::new(0));
    let counted = clicks.clone();
    let fixed = Empty::new()
        .style(|s| {
            s.position(Position::Fixed)
                .inset_left(10.0)
                .inset_top(20.0)
                .size(30.0, 30.0)
        })
        .action(move || counted.set(counted.get() + 1));
    let fixed_id = fixed.view_id();
    let content = Stack::new()
        .children((fixed,))
        .style(|s| s.size(100.0, 400.0));
    let view = Scroll::new(content).style(|s| s.size(100.0, 100.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    harness.scroll_down(80.0, 80.0, 50.0);
    harness.rebuild();
    assert_eq!(fixed_id.get_visual_rect(), rect(10.0, 20.0, 30.0, 30.0));
    harness.click(25.0, 35.0);
    assert_eq!(clicks.get(), 1, "a click on the fixed box after scrolling");
}

#[test]
#[serial]
fn a_static_scroll_between_a_box_and_its_containing_block_neither_clips_nor_moves_it() {
    let root = TestRoot::new();
    let boxed = Empty::new().style(|s| {
        s.absolute()
            .inset_left(0.0)
            .inset_top(60.0)
            .size(100.0, 40.0)
    });
    let box_id = boxed.view_id();
    let content = Stack::new()
        .children((boxed,))
        .style(|s| s.position(Position::Static).size(100.0, 100.0));
    let scroll = Scroll::new(content).style(|s| s.position(Position::Static).size(100.0, 50.0));
    let view = Stack::new()
        .children((scroll,))
        .style(|s| s.flex_col().size(100.0, 120.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 120.0);
    harness.rebuild();

    assert_eq!(box_id.get_visual_rect(), rect(0.0, 60.0, 100.0, 40.0));
    assert!(hits(&harness, 50.0, 80.0, box_id));

    harness.scroll_down(50.0, 25.0, 30.0);
    harness.rebuild();
    assert_eq!(box_id.get_visual_rect(), rect(0.0, 60.0, 100.0, 40.0));
    assert!(hits(&harness, 50.0, 80.0, box_id));
}

#[test]
#[serial]
fn a_box_placed_against_a_scroll_moves_when_it_scrolls() {
    let root = TestRoot::new();
    let boxed = Empty::new().style(|s| {
        s.absolute()
            .inset_left(0.0)
            .inset_top(60.0)
            .size(100.0, 40.0)
    });
    let box_id = boxed.view_id();
    let content = Stack::new()
        .children((boxed,))
        .style(|s| s.position(Position::Static).size(100.0, 100.0));
    let scroll = Scroll::new(content).style(|s| s.size(100.0, 50.0));
    let view = Stack::new()
        .children((scroll,))
        .style(|s| s.flex_col().size(100.0, 120.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 120.0);
    harness.rebuild();
    assert_eq!(
        box_id.get_visual_rect_no_clip(),
        rect(0.0, 60.0, 100.0, 40.0)
    );

    harness.scroll_down(50.0, 25.0, 30.0);
    harness.rebuild();
    assert_eq!(
        box_id.get_visual_rect_no_clip(),
        rect(0.0, 30.0, 100.0, 40.0)
    );
    assert!(hits(&harness, 5.0, 45.0, box_id));
}

#[test]
#[serial]
fn a_later_absolute_sibling_paints_over_a_moved_box_and_takes_its_clicks() {
    let root = TestRoot::new();
    let moved = Empty::new().style(|s| {
        s.absolute()
            .inset_left(0.0)
            .inset_top(0.0)
            .size(100.0, 100.0)
    });
    let moved_id = moved.view_id();
    let later = Empty::new().style(|s| {
        s.absolute()
            .inset_left(50.0)
            .inset_top(50.0)
            .size(50.0, 50.0)
    });
    let later_id = later.view_id();
    let parent = Stack::new()
        .children((moved,))
        .style(|s| s.position(Position::Static).size(50.0, 50.0));
    let view = Stack::new()
        .children((parent, later))
        .style(|s| s.size(100.0, 100.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    assert!(hits(&harness, 25.0, 25.0, moved_id));
    assert!(hits(&harness, 75.0, 75.0, later_id));
    let order = harness.paint_record().paint_order();
    let at = |id| order.iter().position(|&painted| painted == id);
    assert!(
        at(moved_id) < at(later_id),
        "paint order {:?} then {:?}",
        at(moved_id),
        at(later_id)
    );
}

/// The `tab_order` scene: a `Static` parent 40 tall holds a box moved to y 60, and an in-flow
/// sibling after the parent sits at y 40.
fn tab_order_scene(parent_clicks: Rc<Cell<u32>>) -> (impl IntoView, ViewId, ViewId) {
    let moved = Empty::new().style(|s| {
        s.absolute()
            .inset_left(0.0)
            .inset_top(60.0)
            .size(100.0, 20.0)
            .keyboard_navigable()
    });
    let moved_id = moved.view_id();
    let after = Empty::new().style(|s| s.size(100.0, 20.0).keyboard_navigable());
    let after_id = after.view_id();
    let parent = Stack::new()
        .children((moved,))
        .style(|s| s.position(Position::Static).size(100.0, 40.0))
        .action(move || parent_clicks.set(parent_clicks.get() + 1));
    let view = Stack::new()
        .children((parent, after))
        .style(|s| s.flex_col().size(100.0, 100.0));
    (view, moved_id, after_id)
}

#[test]
#[serial]
fn a_click_on_a_moved_box_reaches_its_static_parent() {
    let root = TestRoot::new();
    let clicks = Rc::new(Cell::new(0));
    let (view, moved, _) = tab_order_scene(clicks.clone());
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    assert_eq!(moved.get_visual_rect(), rect(0.0, 60.0, 100.0, 20.0));
    harness.click(50.0, 70.0);
    assert_eq!(
        clicks.get(),
        1,
        "clicks that reached the moved box's parent"
    );
}

#[test]
#[serial]
fn a_moved_box_tabs_where_its_position_on_screen_puts_it() {
    let root = TestRoot::new();
    let (view, moved, after) = tab_order_scene(Rc::default());
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    let mut order = Vec::new();
    for _ in 0..2 {
        press_tab(&mut harness);
        order.push([after, moved].iter().position(|&id| harness.is_focused(id)));
    }
    assert_eq!(
        order,
        [Some(0), Some(1)],
        "Tab order by index into [after, moved]"
    );
}

#[test]
#[serial]
fn a_static_view_with_a_transform_is_the_containing_block_of_its_absolute_children() {
    let root = TestRoot::new();
    let child = Empty::new().style(|s| {
        s.absolute()
            .inset_left(10.0)
            .inset_top(20.0)
            .size(30.0, 30.0)
    });
    let child_id = child.view_id();
    let parent = Stack::new().children((child,)).style(|s| {
        s.position(Position::Static)
            .margin_left(20.0)
            .margin_top(30.0)
            .size(50.0, 50.0)
            .translate_x(40.0)
    });
    let parent_id = parent.view_id();
    let view = Stack::new()
        .children((parent,))
        .style(|s| s.size(300.0, 300.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();

    assert_eq!(parent_id.get_visual_rect(), rect(60.0, 30.0, 50.0, 50.0));
    assert_eq!(child_id.get_visual_rect(), rect(70.0, 50.0, 30.0, 30.0));
}

/// CSS Transforms 1, section 2: a transformed element is the containing block of its fixed
/// descendants, which Chromium places at (50, 20) in the `fixed_transformed` scene. taffy
/// cannot make a transform claim fixed boxes, so floem places the box against the window.
#[test]
#[serial]
fn a_fixed_box_under_a_transform_is_placed_against_the_window_unlike_css() {
    let root = TestRoot::new();
    let fixed = Empty::new().style(|s| {
        s.position(Position::Fixed)
            .inset_left(10.0)
            .inset_top(20.0)
            .size(30.0, 30.0)
    });
    let fixed_id = fixed.view_id();
    let parent = Stack::new()
        .children((fixed,))
        .style(|s| s.size(50.0, 50.0).translate_x(40.0));
    let view = Stack::new()
        .children((parent,))
        .style(|s| s.size(300.0, 300.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();

    assert_eq!(fixed_id.get_visual_rect(), rect(10.0, 20.0, 30.0, 30.0));
}

#[test]
#[serial]
fn removing_a_moved_box_and_running_a_frame_is_safe() {
    let root = TestRoot::new();
    let shown = RwSignal::new(true);
    let parent = Stack::new()
        .children((DynamicContainer::new(
            move || shown.get(),
            |shown| {
                if shown {
                    Empty::new()
                        .style(|s| s.absolute().inset(0.0).size(30.0, 30.0))
                        .into_any()
                } else {
                    Empty::new().into_any()
                }
            },
        ),))
        .style(|s| s.position(Position::Static).size(50.0, 50.0));
    let view = Stack::new()
        .children((parent,))
        .style(|s| s.size(100.0, 100.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    shown.set(false);
    harness.rebuild();
    harness.paint();
    harness.click(15.0, 15.0);
}
