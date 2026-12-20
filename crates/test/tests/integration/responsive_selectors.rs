use floem::peniko::Brush;
use floem::prelude::*;
use floem::responsive::ScreenSize;
use floem::style::Background;
use floem_test::prelude::*;

#[test]
fn test_responsive_api_compatibility() {
    let root = TestRoot::new();
    let view = Empty::new().style(|s| {
        s.size(100.0, 100.0)
            .background(palette::css::GRAY)
            .responsive(ScreenSize::SM | ScreenSize::MD, |s| {
                s.background(palette::css::GREEN)
            })
    });
    let id = view.view_id();

    let harness_sm = HeadlessHarness::new_with_size(root, view, 600.0, 100.0);
    let style_sm = harness_sm.get_computed_style(id);
    assert!(matches!(style_sm.get(Background), Some(Brush::Solid(c)) if c == palette::css::GREEN));
}

#[test]
fn test_min_window_width_selector() {
    let root = TestRoot::new();
    let view = Empty::new().style(|s| {
        s.size(100.0, 100.0)
            .background(palette::css::GRAY)
            .min_window_width(768.0, |s| s.background(palette::css::BLUE))
    });
    let id = view.view_id();

    let harness_md = HeadlessHarness::new_with_size(root, view, 1000.0, 100.0);
    let style_md = harness_md.get_computed_style(id);
    assert!(matches!(style_md.get(Background), Some(Brush::Solid(c)) if c == palette::css::BLUE));
}

#[test]
fn test_window_width_range_selector() {
    let root = TestRoot::new();
    let view = Empty::new().style(|s| {
        s.size(100.0, 100.0)
            .background(palette::css::GRAY)
            .window_width_range(576.0, 1199.0, |s| s.background(palette::css::ORANGE))
    });
    let id = view.view_id();

    let harness_sm = HeadlessHarness::new_with_size(root, view, 700.0, 100.0);
    let style_sm = harness_sm.get_computed_style(id);
    assert!(matches!(style_sm.get(Background), Some(Brush::Solid(c)) if c == palette::css::ORANGE));
}

#[test]
fn test_max_window_width_symmetric_grow_shrink() {
    let root = TestRoot::new();
    let view = Empty::new().style(|s| {
        s.size(100.0, 100.0)
            .background(palette::css::GRAY)
            .max_window_width(700.0, |s| s.background(palette::css::RED))
    });
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 650.0, 100.0);

    let style_small = harness.get_computed_style(id);
    assert!(matches!(style_small.get(Background), Some(Brush::Solid(c)) if c == palette::css::RED));

    harness.set_size(750.0, 100.0);
    let style_large = harness.get_computed_style(id);
    assert!(
        matches!(style_large.get(Background), Some(Brush::Solid(c)) if c == palette::css::GRAY)
    );

    harness.set_size(650.0, 100.0);
    let style_small_again = harness.get_computed_style(id);
    assert!(
        matches!(style_small_again.get(Background), Some(Brush::Solid(c)) if c == palette::css::RED)
    );
}

/// 800 wide is the MD breakpoint at window scale 1, and 800 / 1.2 = 667 is SM.
const WIDE: f64 = 800.0;

/// A view whose background names the breakpoint or width selector that applies: green for SM,
/// blue for MD, and red for a 700-wide minimum width, which only a width of 700 or more meets.
fn breakpoint_scene() -> (HeadlessHarness, ViewId) {
    let root = TestRoot::new();
    let view = Empty::new().style(|s| {
        s.size(100.0, 100.0)
            .background(palette::css::GRAY)
            .responsive(ScreenSize::SM, |s| s.background(palette::css::GREEN))
            .responsive(ScreenSize::MD, |s| s.background(palette::css::BLUE))
    });
    let id = view.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, view, WIDE, 100.0);
    harness.rebuild();
    (harness, id)
}

fn background(harness: &HeadlessHarness, id: ViewId) -> Option<Brush> {
    harness.get_computed_style(id).get(Background)
}

fn solid(color: floem::peniko::Color) -> Option<Brush> {
    Some(Brush::Solid(color))
}

#[test]
fn at_window_scale_1_2_the_breakpoint_follows_the_layout_width() {
    let (mut harness, id) = breakpoint_scene();
    floem::action::set_window_scale(1.2);
    harness.set_size(WIDE, 100.0);
    harness.rebuild();
    assert_eq!(
        background(&harness, id),
        solid(palette::css::GREEN),
        "800 wide at window scale 1.2 lays out 667 wide: SM"
    );
}

#[test]
fn at_window_scale_0_8_the_breakpoint_follows_the_layout_width() {
    let (mut harness, id) = breakpoint_scene();
    floem::action::set_window_scale(0.8);
    harness.set_size(700.0, 100.0);
    harness.rebuild();
    assert_eq!(
        background(&harness, id),
        solid(palette::css::BLUE),
        "700 wide (SM at scale 1) at window scale 0.8 lays out 875 wide: MD"
    );
}

#[test]
fn a_window_scale_change_with_no_resize_picks_the_breakpoint_again() {
    let (mut harness, id) = breakpoint_scene();
    assert_eq!(
        background(&harness, id),
        solid(palette::css::BLUE),
        "800 wide at window scale 1: MD"
    );
    floem::action::set_window_scale(1.2);
    harness.rebuild();
    assert_eq!(
        background(&harness, id),
        solid(palette::css::GREEN),
        "after the window scale becomes 1.2: SM"
    );
}

#[test]
fn at_window_scale_1_2_a_minimum_window_width_follows_the_layout_width() {
    let root = TestRoot::new();
    let view = Empty::new().style(|s| {
        s.size(100.0, 100.0)
            .background(palette::css::GRAY)
            .min_window_width(700.0, |s| s.background(palette::css::RED))
    });
    let id = view.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, view, WIDE, 100.0);
    harness.rebuild();
    assert_eq!(
        background(&harness, id),
        solid(palette::css::RED),
        "800 wide at scale 1"
    );
    floem::action::set_window_scale(1.2);
    harness.rebuild();
    assert_eq!(
        background(&harness, id),
        solid(palette::css::GRAY),
        "667 layout-wide at window scale 1.2 is under the 700 minimum"
    );
}

#[test]
fn a_window_resized_at_window_scale_1_2_applies_a_minimum_window_width_by_the_layout_width() {
    let root = TestRoot::new();
    let view = Empty::new().style(|s| {
        s.size(100.0, 100.0)
            .background(palette::css::GRAY)
            .min_window_width(700.0, |s| s.background(palette::css::RED))
    });
    let id = view.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 600.0, 100.0);
    harness.rebuild();
    floem::action::set_window_scale(1.2);
    harness.set_size(WIDE, 100.0);
    harness.rebuild();
    assert_eq!(
        background(&harness, id),
        solid(palette::css::GRAY),
        "800 wide at window scale 1.2 lays out 667 wide, under the 700 minimum"
    );
}

#[test]
fn a_window_scale_change_within_a_breakpoint_applies_a_minimum_window_width_again() {
    let root = TestRoot::new();
    let view = Empty::new().style(|s| {
        s.size(100.0, 100.0)
            .background(palette::css::GRAY)
            .min_window_width(700.0, |s| s.background(palette::css::RED))
    });
    let id = view.view_id();
    // 760 and 760 / 1.1 = 691 are both SM, so only the width crosses the 700 minimum.
    let mut harness = HeadlessHarness::new_with_size(root, view, 760.0, 100.0);
    // A headless window starts at XS; the resize picks SM before the scale changes.
    harness.set_size(760.0, 100.0);
    harness.rebuild();
    assert_eq!(
        background(&harness, id),
        solid(palette::css::RED),
        "760 wide at scale 1"
    );
    floem::action::set_window_scale(1.1);
    harness.rebuild();
    assert_eq!(
        background(&harness, id),
        solid(palette::css::GRAY),
        "691 layout-wide at window scale 1.1 is under the 700 minimum"
    );
}

#[test]
fn a_harness_built_above_the_smallest_breakpoint_restyles_nothing_on_a_height_resize() {
    let (mut harness, id) = breakpoint_scene();
    assert_eq!(
        background(&harness, id),
        solid(palette::css::BLUE),
        "800 wide is MD"
    );
    harness.counts();
    harness.set_size(WIDE, 200.0);
    harness.rebuild();
    let counts = harness.counts();
    assert_eq!(counts.restyles, 0, "{counts:?}");
}

#[test]
fn an_os_scale_picks_the_breakpoint_scale_1_does() {
    let (mut harness, id) = breakpoint_scene();
    harness.set_scale(2.0);
    harness.set_size(WIDE, 100.0);
    harness.rebuild();
    assert_eq!(
        background(&harness, id),
        solid(palette::css::BLUE),
        "800 wide at OS scale 2: MD, as at scale 1"
    );
}
