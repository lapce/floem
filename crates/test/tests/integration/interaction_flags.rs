//! A node's hidden and disabled state follows its combined style, whether or not the
//! style cache served it.

use floem::peniko::Brush;
use floem::prelude::*;
use floem::responsive::ScreenSize;
use floem::style::{Background, Style};
use floem::taffy::Display;
use floem_test::prelude::*;
use serial_test::serial;

/// Two 50x50 siblings side by side, both styled with `style`. The first also has a
/// structural selector, which keeps the cache from ever serving it; the second is served by
/// the cache on every pass after its first.
fn siblings(
    style: fn(Style) -> Style,
    clicks: &ClickTracker,
) -> (TestRoot, impl IntoView, [ViewId; 2]) {
    let root = TestRoot::new();
    let uncached = Empty::new().style(move |s| style(s).first_child(|s| s.padding(0.0)));
    let cached = Empty::new().style(style);
    let ids = [uncached.view_id(), cached.view_id()];
    let container = Stack::horizontal()
        .children((
            clicks.track_named("uncached", uncached),
            clicks.track_named("cached", cached),
        ))
        .style(|s| s.size(400.0, 100.0));
    (root, container, ids)
}

#[test]
#[serial]
fn a_responsive_display_overrides_a_base_display_none() {
    let clicks = ClickTracker::new();
    let (root, view, ids) = siblings(
        |s| {
            s.size(50.0, 50.0)
                .display(Display::None)
                .responsive(ScreenSize::LG, |s| s.display(Display::Flex))
        },
        &clicks,
    );
    let mut harness = HeadlessHarness::new_with_size(root, view, 1000.0, 100.0);

    for (which, id) in ["uncached", "cached"].iter().zip(ids) {
        assert!(!id.is_hidden(), "{which} view is hidden");
        assert_eq!(
            id.get_size().map(|s| (s.width, s.height)),
            Some((50.0, 50.0)),
            "{which} view is not laid out"
        );
    }
    harness.click(25.0, 25.0);
    harness.click(75.0, 25.0);
    assert_eq!(
        clicks.clicked_names(),
        ["uncached", "cached"],
        "views picked by clicks at their centres"
    );
}

#[test]
#[serial]
fn a_responsive_enable_overrides_a_base_disabled() {
    let clicks = ClickTracker::new();
    let (root, view, ids) = siblings(
        |s| {
            s.size(50.0, 50.0)
                .set_disabled(true)
                .responsive(ScreenSize::LG, |s| s.set_disabled(false))
        },
        &clicks,
    );
    let _harness = HeadlessHarness::new_with_size(root, view, 1000.0, 100.0);

    for (which, id) in ["uncached", "cached"].iter().zip(ids) {
        assert!(!id.is_disabled(), "{which} view is disabled");
    }
}

#[test]
#[serial]
fn a_disabled_rule_applies_to_a_view_that_disables_itself() {
    let clicks = ClickTracker::new();
    let (root, view, ids) = siblings(
        |s| {
            s.size(50.0, 50.0)
                .background(palette::css::RED)
                .set_disabled(true)
                .disabled(|s| s.background(palette::css::GRAY))
        },
        &clicks,
    );
    let harness = HeadlessHarness::new_with_size(root, view, 1000.0, 100.0);

    for (which, id) in ["uncached", "cached"].iter().zip(ids) {
        let bg = harness.get_computed_style(id).get(Background);
        assert!(
            matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GRAY),
            "{which} view did not apply its disabled rule: {bg:?}"
        );
    }
}

#[test]
#[serial]
fn a_disabled_rule_does_not_apply_once_a_nested_style_enables_the_view() {
    let clicks = ClickTracker::new();
    let (root, view, ids) = siblings(
        |s| {
            s.size(50.0, 50.0)
                .background(palette::css::RED)
                .set_disabled(true)
                .responsive(ScreenSize::LG, |s| s.set_disabled(false))
                .disabled(|s| s.background(palette::css::GRAY))
                .hover(|s| s.background(palette::css::BLUE))
        },
        &clicks,
    );
    let mut harness = HeadlessHarness::new_with_size(root, view, 1000.0, 100.0);

    for (which, (id, x)) in ["uncached", "cached"]
        .iter()
        .zip(ids.into_iter().zip([25.0, 75.0]))
    {
        harness.pointer_move(x, 25.0);
        let bg = harness.get_computed_style(id).get(Background);
        assert!(
            matches!(bg, Some(Brush::Solid(c)) if c == palette::css::BLUE),
            "hovered {which} view is not styled by its hover rule alone: {bg:?}"
        );
        assert!(!id.is_disabled(), "{which} view is disabled");
    }
}

floem::style_class!(FlagsClass);

#[test]
#[serial]
fn a_class_disabled_rule_does_not_apply_once_a_nested_style_enables_the_view() {
    let root = TestRoot::new();
    let style = |s: Style| {
        s.size(50.0, 50.0)
            .set_disabled(true)
            .responsive(ScreenSize::LG, |s| s.set_disabled(false))
    };
    let uncached = Empty::new()
        .class(FlagsClass)
        .style(move |s| style(s).first_child(|s| s.padding(0.0)));
    let cached = Empty::new().class(FlagsClass).style(style);
    let ids = [uncached.view_id(), cached.view_id()];
    let view = Stack::horizontal().children((uncached, cached)).style(|s| {
        s.size(400.0, 100.0).class(FlagsClass, |s| {
            s.background(palette::css::BLUE)
                .disabled(|s| s.background(palette::css::GRAY))
        })
    });
    let harness = HeadlessHarness::new_with_size(root, view, 1000.0, 100.0);

    for (which, id) in ["uncached", "cached"].iter().zip(ids) {
        let bg = harness.get_computed_style(id).get(Background);
        assert!(
            matches!(bg, Some(Brush::Solid(c)) if c == palette::css::BLUE),
            "{which} view is not styled by its class's base rule alone: {bg:?}"
        );
        assert!(!id.is_disabled(), "{which} view is disabled");
    }
}

#[test]
#[serial]
fn a_class_selected_rule_applies_when_a_nested_style_selects_the_view() {
    let root = TestRoot::new();
    let view = Empty::new()
        .class(FlagsClass)
        .style(|s| s.size(50.0, 50.0).hover(|s| s.set_selected(true)));
    let id = view.view_id();
    let container = Stack::horizontal().children((view,)).style(|s| {
        s.size(400.0, 100.0).class(FlagsClass, |s| {
            s.background(palette::css::BLUE)
                .selected(|s| s.background(palette::css::GOLD))
        })
    });
    let mut harness = HeadlessHarness::new_with_size(root, container, 1000.0, 100.0);

    let bg = harness.get_computed_style(id).get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::BLUE),
        "view not hovered is styled by its class's selected rule: {bg:?}"
    );
    harness.pointer_move(25.0, 25.0);
    let bg = harness.get_computed_style(id).get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GOLD),
        "hovered view that selects itself is not styled by its class's selected rule: {bg:?}"
    );
}
