//! Scroll bars paint over a scroll's content and take no layout space.

use floem::event::Event;
use floem::kurbo::Size;
use floem::style::CustomStylable;
use floem::taffy::Overflow;
use floem_test::TestRoot;
use floem_test::prelude::*;
use serial_test::serial;

const PADDING: f64 = 4.0;
/// The content box of a 100x100 scroll view with `PADDING` on every side.
const CONTENT: f64 = 100.0 - 2.0 * PADDING;

/// Lays out `child()` in a 100x100 scroll view with `PADDING`.
fn layout_size<V: IntoView + 'static>(
    child: impl FnOnce() -> V,
    scroll: impl FnOnce(Scroll) -> Scroll,
) -> Size {
    let root = TestRoot::new();
    let child = child().into_view();
    let child_id = child.id();
    let view = scroll(Scroll::new(child).style(|s| s.size(100.0, 100.0).padding(PADDING)));
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.layout_rect_in_parent(child_id).size()
}

#[test]
#[serial]
fn a_vertical_scroll_lays_out_a_full_width_child_at_its_content_width() {
    let child = || Empty::new().style(|s| s.width_full().height(400.0));
    let size = layout_size(child, |s| s);
    assert_eq!(size.width, CONTENT, "child width in a vertical scroll");
}

#[test]
#[serial]
fn a_horizontal_scroll_lays_out_a_full_height_child_at_its_content_height() {
    let child = || Empty::new().style(|s| s.min_width(400.0).height_full());
    let size = layout_size(child, |s| s);
    assert_eq!(size.height, CONTENT, "child height in a horizontal scroll");
}

#[test]
#[serial]
fn a_two_axis_scroll_lays_out_its_child_at_its_content_size() {
    let child = || Empty::new().style(|s| s.size_full());
    let size = layout_size(child, |s| s);
    assert_eq!(
        size,
        Size::new(CONTENT, CONTENT),
        "child size in a two-axis scroll"
    );
}

#[test]
#[serial]
fn a_container_with_vertical_scroll_overflow_lays_out_its_child_at_its_content_width() {
    let root = TestRoot::new();
    let child = Empty::new().style(|s| s.width_full().height(400.0));
    let child_id = child.id();
    let view = Stack::new().children(child).style(|s| {
        s.size(100.0, 100.0)
            .padding(PADDING)
            .overflow_y(Overflow::Scroll)
    });
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    assert_eq!(
        harness.layout_rect_in_parent(child_id).width(),
        CONTENT,
        "child width in a container with overflow_y(Scroll)"
    );
}

#[test]
#[serial]
fn the_scrollbar_width_does_not_change_the_child_layout() {
    for width in [0.0, 8.0, 20.0] {
        let child = || Empty::new().style(|s| s.size_full());
        let size = layout_size(child, |s| s.style(move |s| s.scrollbar_width(width)));
        assert_eq!(
            size,
            Size::new(CONTENT, CONTENT),
            "child size with scrollbar_width({width})"
        );
    }
}

/// A press at the vertical bar's place, over content that overflows vertically.
fn press_over_the_vertical_bar(
    scroll: impl FnOnce(Scroll) -> Scroll,
) -> (ClickTracker, ScrollTracker) {
    let root = TestRoot::new();
    let clicks = ClickTracker::new();
    let scrolls = ScrollTracker::new();
    let content = clicks.track_named(
        "content",
        Empty::new().style(|s| s.width_full().height(400.0)),
    );
    let view = scrolls.track(scroll(Scroll::new(content).style(|s| s.size(100.0, 100.0))));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.click(96.0, 90.0);
    (clicks, scrolls)
}

#[test]
#[serial]
fn a_press_reaches_the_content_under_a_hidden_bar() {
    let (clicks, scrolls) = press_over_the_vertical_bar(|s| s.custom_style(|s| s.hide_bars(true)));
    assert_eq!(clicks.clicked_names(), vec!["content"]);
    assert!(!scrolls.has_scrolled(), "a hidden bar does not scroll");
}

#[test]
#[serial]
fn a_press_reaches_the_content_under_an_idle_unpainted_bar() {
    let (clicks, scrolls) =
        press_over_the_vertical_bar(|s| s.custom_style(|s| s.show_bars_when_idle(false)));
    assert_eq!(clicks.clicked_names(), vec!["content"]);
    assert!(!scrolls.has_scrolled(), "an unpainted bar does not scroll");
}

#[test]
#[serial]
fn a_press_on_a_painted_track_jumps_the_scroll() {
    let (clicks, scrolls) = press_over_the_vertical_bar(|s| s);
    assert!(
        clicks.clicked_names().is_empty(),
        "the track takes the press"
    );
    let offset = scrolls.last_offset().expect("the track press scrolls");
    assert!(
        offset.y > 0.0,
        "a press near the track's end scrolls down, got {offset:?}"
    );
}

#[test]
#[serial]
fn a_press_on_a_painted_track_centres_the_handle_on_it() {
    let root = TestRoot::new();
    let scrolls = ScrollTracker::new();
    let content = Empty::new().style(|s| s.width_full().height(400.0));
    let view = scrolls.track(Scroll::new(content).style(|s| s.size(100.0, 100.0)));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    harness.click(96.0, 30.0);

    // A 25 px handle centred at 30 starts at 17.5 of its 75 px travel, so 70 of 300.
    let offset = scrolls.last_offset().expect("the track press scrolls");
    assert_eq!(offset.y, 70.0, "offset after a track press at y = 30");
}

#[test]
#[serial]
fn a_press_on_the_horizontal_track_beside_the_vertical_bar_centres_the_handle_on_it() {
    let root = TestRoot::new();
    let scrolls = ScrollTracker::new();
    let content = Empty::new().style(|s| s.min_size(400.0, 400.0));
    let view = scrolls.track(Scroll::new(content).style(|s| s.size(100.0, 100.0)));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    harness.click(34.5, 96.0);

    // The track ends 8 px short of the vertical bar, so it is 92 long: a 23 px handle with
    // 69 px of travel, centred at 34.5, starts at 23, a third of the way, so 100 of 300.
    let offset = scrolls.last_offset().expect("the track press scrolls");
    assert!(
        (offset.x - 100.0).abs() < 1e-9,
        "offset after a horizontal track press at x = 34.5, got {offset:?}"
    );
}

/// A primary-button press with the button held in its state, as winit sends it.
fn primary_down(x: f64, y: f64) -> Event {
    use floem::ui_events::pointer::{
        PointerButton, PointerButtonEvent, PointerEvent, PointerInfo, PointerState, PointerType,
    };
    let mut state = PointerState::default();
    state.position.x = x;
    state.position.y = y;
    state.count = 1;
    state.buttons = PointerButton::Primary.into();
    Event::Pointer(PointerEvent::Down(PointerButtonEvent {
        state,
        button: Some(PointerButton::Primary),
        pointer: PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        },
    }))
}

#[test]
#[serial]
fn a_drag_on_a_painted_handle_scrolls() {
    let root = TestRoot::new();
    let scrolls = ScrollTracker::new();
    let content = Empty::new().style(|s| s.width_full().height(400.0));
    let view = scrolls.track(Scroll::new(content).style(|s| s.size(100.0, 100.0)));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    harness.dispatch_event(primary_down(96.0, 5.0));
    harness.rebuild();
    assert!(
        scrolls.last_offset().is_none_or(|o| o.y == 0.0),
        "a press on the handle at the top does not jump"
    );
    for y in [10.0, 20.0, 30.0] {
        harness.pointer_move(96.0, y);
        harness.rebuild();
    }
    harness.pointer_up(96.0, 30.0);

    let offset = scrolls.last_offset().expect("the handle drag scrolls");
    assert!(
        offset.y > 0.0,
        "dragging the handle down scrolls down, got {offset:?}"
    );
}
