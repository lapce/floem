//! Tests for the StyleCache system.
//!
//! These tests verify that:
//! - Identical styles produce cache hits
//! - Different parent inherited values produce cache misses
//! - Cache is invalidated when views are dirty
//! - Interaction state changes (hover, focus) work correctly with cache
//! - Responsive breakpoint changes work correctly
//! - Cache statistics are tracked correctly

use floem::peniko::kurbo::Point;
use floem::peniko::{Brush, Color, Gradient};
use floem::prelude::*;
use floem::prop;
use floem::style::{
    Background, Disabled, DisplayProp, FontSize, PaddingLeft, Selected, Style, StyleProp,
    StyleThemeExt, Width,
};
use floem::theme::DesignSystem;
use floem_test::prelude::*;
use serial_test::serial;

// ============================================================================
// Test Helpers
// ============================================================================

// An inherited color prop for testing cache behavior with inheritance.
prop!(
    pub CacheTestColor: Color { inherited } = palette::css::BLACK
);

// Helper to use inherited color in styles.
trait CacheColorExt {
    fn with_cache_color(self) -> Self
    where
        Self: Sized;
}

impl CacheColorExt for Style {
    fn with_cache_color(self) -> Self {
        self.with::<CacheTestColor>(|s, color| s.background(color.map(|color| color)))
    }
}

// A test style class.
floem::style_class!(pub CacheTestClass);

// ============================================================================
// Basic Cache Hit Tests
// ============================================================================

/// Test that views with identical styles share cached results.
#[test]
#[serial]
fn test_cache_hit_for_identical_styles() {
    let root = TestRoot::new();
    // Create multiple views with exactly the same style
    let views: Vec<_> = (0..5)
        .map(|_| {
            Empty::new().style(|s| {
                s.size(50.0, 50.0)
                    .background(palette::css::CORAL)
                    .padding(10.0)
            })
        })
        .collect();

    let ids: Vec<_> = views.iter().map(|v| v.view_id()).collect();
    let container = Stack::new().children(views).style(|s| s.size(300.0, 300.0));

    let harness = HeadlessHarness::new_with_size(root, container, 300.0, 300.0);

    // All views should have identical computed styles
    let first_style = harness.get_computed_style(ids[0]);
    let first_bg = first_style.get(Background);

    for id in &ids[1..] {
        let style = harness.get_computed_style(*id);
        let bg = style.get(Background);
        assert_eq!(
            bg, first_bg,
            "Views with identical styles should have identical computed backgrounds"
        );
    }
}

/// Test that views with different styles have different computed results.
#[test]
#[serial]
fn test_cache_miss_for_different_styles() {
    let root = TestRoot::new();
    let view1 = Empty::new().style(|s| s.size(50.0, 50.0).background(palette::css::RED));
    let id1 = view1.view_id();

    let view2 = Empty::new().style(|s| s.size(50.0, 50.0).background(palette::css::BLUE));
    let id2 = view2.view_id();

    let container = Stack::new()
        .children((view1, view2))
        .style(|s| s.size(200.0, 100.0));
    let harness = HeadlessHarness::new_with_size(root, container, 200.0, 100.0);

    let style1 = harness.get_computed_style(id1);
    let style2 = harness.get_computed_style(id2);

    let bg1 = style1.get(Background);
    let bg2 = style2.get(Background);

    assert!(
        matches!(bg1, Some(Brush::Solid(c)) if c == palette::css::RED),
        "First view should be RED"
    );
    assert!(
        matches!(bg2, Some(Brush::Solid(c)) if c == palette::css::BLUE),
        "Second view should be BLUE"
    );
}

// ============================================================================
// Parent Inherited Value Tests (Chromium-style validation)
// ============================================================================

/// Test that cache correctly handles different parent inherited values.
/// This is the key Chromium-inspired validation - two views with identical
/// base styles but different parent inherited values should NOT share cache.
#[test]
#[serial]
fn test_cache_miss_for_different_parent_inherited() {
    let root = TestRoot::new();
    // Two parent containers with different inherited colors
    let child1 = Empty::new().style(|s| s.size(30.0, 30.0).with_cache_color());
    let child1_id = child1.view_id();

    let child2 = Empty::new().style(|s| s.size(30.0, 30.0).with_cache_color());
    let child2_id = child2.view_id();

    let parent1 = Stack::new()
        .children(child1)
        .style(|s| s.size(50.0, 50.0).set(CacheTestColor, palette::css::RED));

    let parent2 = Stack::new()
        .children(child2)
        .style(|s| s.size(50.0, 50.0).set(CacheTestColor, palette::css::GREEN));

    let view = Stack::new()
        .children((parent1, parent2))
        .style(|s| s.size(200.0, 100.0));
    let harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);

    // Children should have different backgrounds due to different parent inherited values
    let style1 = harness.get_computed_style(child1_id);
    let style2 = harness.get_computed_style(child2_id);

    let bg1 = style1.get(Background);
    let bg2 = style2.get(Background);

    assert!(
        matches!(bg1, Some(Brush::Solid(c)) if c == palette::css::RED),
        "Child1 should inherit RED, got {:?}",
        bg1
    );
    assert!(
        matches!(bg2, Some(Brush::Solid(c)) if c == palette::css::GREEN),
        "Child2 should inherit GREEN, got {:?}",
        bg2
    );
}

/// Test that inherited value changes correctly invalidate cache.
#[test]
#[serial]
fn test_cache_invalidation_on_inherited_change() {
    let root = TestRoot::new();
    let color_signal = RwSignal::new(palette::css::RED);

    let child = Empty::new().style(|s| s.size(50.0, 50.0).with_cache_color());
    let child_id = child.view_id();

    let parent = Stack::new()
        .children(child)
        .style(move |s| s.size(100.0, 100.0).set(CacheTestColor, color_signal.get()));

    let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);

    // Initial: child should be RED
    let style = harness.get_computed_style(child_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::RED),
        "Initial should be RED"
    );

    // Change inherited color
    color_signal.set(palette::css::BLUE);
    harness.rebuild();

    // Child should now be BLUE (cache should not return stale RED)
    let style = harness.get_computed_style(child_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::BLUE),
        "After change should be BLUE, got {:?}",
        bg
    );
}

// ============================================================================
// Interaction State Tests
// ============================================================================

/// Test that hover state changes correctly bypass cache.
#[test]
#[serial]
fn test_cache_with_hover_state() {
    let root = TestRoot::new();
    let view = Empty::new().style(|s| {
        s.size(100.0, 100.0)
            .background(palette::css::GRAY)
            .hover(|s| s.background(palette::css::YELLOW))
    });
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Initial: should be GRAY
    let style = harness.get_computed_style(id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GRAY),
        "Initial should be GRAY"
    );

    // Hover
    harness.pointer_move(50.0, 50.0);
    let style = harness.get_computed_style(id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::YELLOW),
        "Hovered should be YELLOW"
    );

    // Un-hover
    harness.pointer_move(150.0, 150.0);
    let style = harness.get_computed_style(id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GRAY),
        "After un-hover should be GRAY"
    );
}

/// Test that disabled state changes correctly bypass cache.
#[test]
#[serial]
fn test_cache_with_disabled_state() {
    let root = TestRoot::new();
    let disabled_signal = RwSignal::new(false);

    let view = Empty::new().style(|s| {
        s.size(100.0, 100.0)
            .background(palette::css::GREEN)
            .disabled(|s| s.background(palette::css::GRAY))
    });
    let view_id = view.view_id();

    let container = Stack::new()
        .children(view)
        .style(move |s| s.size(150.0, 150.0).set_disabled(disabled_signal.get()));

    let mut harness = HeadlessHarness::new_with_size(root, container, 150.0, 150.0);

    // Initial: should be GREEN
    let style = harness.get_computed_style(view_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GREEN),
        "Initial should be GREEN"
    );

    // Disable
    disabled_signal.set(true);
    harness.rebuild();

    let style = harness.get_computed_style(view_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GRAY),
        "Disabled should be GRAY, got {:?}",
        bg
    );

    // Re-enable
    disabled_signal.set(false);
    harness.rebuild();

    let style = harness.get_computed_style(view_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GREEN),
        "Re-enabled should be GREEN"
    );
}

// ============================================================================
// Dynamic Style Change Tests
// ============================================================================

/// Test that dynamic style changes correctly invalidate cache.
#[test]
#[serial]
fn test_cache_with_dynamic_style_changes() {
    let root = TestRoot::new();
    let color_signal = RwSignal::new(palette::css::RED);

    let view = Empty::new().style(move |s| s.size(100.0, 100.0).background(color_signal.get()));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Initial
    let style = harness.get_computed_style(id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::RED),
        "Initial should be RED"
    );

    // Change color multiple times
    for color in [
        palette::css::BLUE,
        palette::css::GREEN,
        palette::css::YELLOW,
    ] {
        color_signal.set(color);
        harness.rebuild();

        let style = harness.get_computed_style(id);
        let bg = style.get(Background);
        assert!(
            matches!(bg, Some(Brush::Solid(c)) if c == color),
            "Should be {:?}",
            color
        );
    }
}

/// Test cache behavior with class application.
///
/// CSS-like semantics: inline styles have higher specificity than class styles.
/// This test verifies that:
/// 1. Class styling from parent applies to child with that class
/// 2. Child's inline styles override class styles (specificity)
#[test]
#[serial]
fn test_cache_with_class_application() {
    let root = TestRoot::new();
    // First test: child with NO inline background receives class styling
    let child1 = Empty::new()
        .class(CacheTestClass)
        .style(|s| s.size(50.0, 50.0));
    let child1_id = child1.view_id();

    let parent1 = Stack::new().children(child1).style(|s| {
        s.size(100.0, 100.0)
            .class(CacheTestClass, |s| s.background(palette::css::PURPLE))
    });

    let harness1 = HeadlessHarness::new_with_size(root, parent1, 100.0, 100.0);

    let style = harness1.get_computed_style(child1_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::PURPLE),
        "Child without inline bg should get PURPLE from class styling, got {:?}",
        bg
    );

    // Second test: child WITH inline background - inline wins over class
    let root2 = TestRoot::new();
    let child2 = Empty::new()
        .class(CacheTestClass)
        .style(|s| s.size(50.0, 50.0).background(palette::css::GRAY));
    let child2_id = child2.view_id();

    let parent2 = Stack::new().children(child2).style(|s| {
        s.size(100.0, 100.0)
            .class(CacheTestClass, |s| s.background(palette::css::PURPLE))
    });

    let harness2 = HeadlessHarness::new_with_size(root2, parent2, 100.0, 100.0);

    let style = harness2.get_computed_style(child2_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GRAY),
        "Child with inline bg should keep GRAY (inline wins), got {:?}",
        bg
    );
}

// ============================================================================
// Cache Efficiency Tests
// ============================================================================

/// Test that cache works correctly with many identical views.
#[test]
#[serial]
fn test_cache_with_many_identical_views() {
    let root = TestRoot::new();
    let views: Vec<_> = (0..100)
        .map(|_| {
            Empty::new().style(|s| {
                s.size(10.0, 10.0)
                    .background(palette::css::CORAL)
                    .padding(1.0)
            })
        })
        .collect();

    let ids: Vec<_> = views.iter().map(|v| v.view_id()).collect();
    let container = Stack::new()
        .children(views)
        .style(|s| s.size(1000.0, 1000.0));

    let harness = HeadlessHarness::new_with_size(root, container, 1000.0, 1000.0);

    // All views should have the same computed style
    let expected_bg = harness.get_computed_style(ids[0]).get(Background);

    for id in &ids {
        let style = harness.get_computed_style(*id);
        let bg = style.get(Background);
        assert_eq!(
            bg, expected_bg,
            "All views should have identical backgrounds"
        );
    }
}

/// Test deep nesting with cache.
#[test]
#[serial]
fn test_cache_with_deep_nesting() {
    let root = TestRoot::new();
    fn create_nested(depth: usize) -> Stack {
        if depth == 0 {
            Stack::new()
                .children(Empty::new().style(|s| s.size(10.0, 10.0).background(palette::css::GOLD)))
                .style(|s| s.size(20.0, 20.0))
        } else {
            Stack::new()
                .children(create_nested(depth - 1))
                .style(|s| s.size_full().padding(1.0))
        }
    }

    let view = create_nested(15);
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Should not panic, style should be computed correctly
    let root_id = harness.root_id();
    let _style = harness.get_computed_style(root_id);
}

// ============================================================================
// Combined Scenarios
// ============================================================================

/// Test cache with combined inherited props and local style changes.
#[test]
#[serial]
fn test_cache_combined_inherited_and_local() {
    let root = TestRoot::new();
    let inherited_color = RwSignal::new(palette::css::RED);
    let local_padding = RwSignal::new(5.0);

    let child = Empty::new().style(move |s| {
        s.size(50.0, 50.0)
            .padding(local_padding.get())
            .with_cache_color()
    });
    let child_id = child.view_id();

    let parent = Stack::new().children(child).style(move |s| {
        s.size(100.0, 100.0)
            .set(CacheTestColor, inherited_color.get())
    });

    let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);

    // Initial
    let style = harness.get_computed_style(child_id);
    assert!(matches!(style.get(Background), Some(Brush::Solid(c)) if c == palette::css::RED));

    // Change inherited color
    inherited_color.set(palette::css::BLUE);
    harness.rebuild();

    let style = harness.get_computed_style(child_id);
    assert!(
        matches!(style.get(Background), Some(Brush::Solid(c)) if c == palette::css::BLUE),
        "Should be BLUE after inherited change"
    );

    // Change local padding (shouldn't affect background)
    local_padding.set(10.0);
    harness.rebuild();

    let style = harness.get_computed_style(child_id);
    assert!(
        matches!(style.get(Background), Some(Brush::Solid(c)) if c == palette::css::BLUE),
        "Should still be BLUE after local padding change"
    );
}

/// Test rapid style updates don't cause cache issues.
#[test]
#[serial]
fn test_cache_rapid_updates() {
    let root = TestRoot::new();
    let color_signal = RwSignal::new(palette::css::RED);

    let view = Empty::new().style(move |s| s.size(100.0, 100.0).background(color_signal.get()));
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Rapid updates
    for _ in 0..10 {
        for color in [palette::css::RED, palette::css::BLUE, palette::css::GREEN] {
            color_signal.set(color);
            harness.rebuild();

            let style = harness.get_computed_style(id);
            let bg = style.get(Background);
            assert!(
                matches!(bg, Some(Brush::Solid(c)) if c == color),
                "Should match current color"
            );
        }
    }
}

// ============================================================================
// Structural Selector Tests (cache exclusion)
// ============================================================================

/// Test that structural selectors (:first-child, :last-child) produce correct
/// per-position styles. These styles are excluded from the cache because they
/// depend on child_index/sibling_count which aren't in the cache key.
#[test]
#[serial]
fn test_cache_with_structural_selectors() {
    let root = TestRoot::new();

    let views: Vec<_> = (0..5)
        .map(|_| {
            Empty::new().style(|s| {
                s.size(50.0, 50.0)
                    .background(palette::css::GRAY)
                    .first_child(|s| s.background(palette::css::RED))
                    .last_child(|s| s.background(palette::css::BLUE))
            })
        })
        .collect();

    let ids: Vec<_> = views.iter().map(|v| v.view_id()).collect();
    let container = Stack::new().children(views).style(|s| s.size(300.0, 300.0));
    let harness = HeadlessHarness::new_with_size(root, container, 300.0, 300.0);

    // First child should be RED
    let bg_first = harness.get_computed_style(ids[0]).get(Background);
    assert!(
        matches!(bg_first, Some(Brush::Solid(c)) if c == palette::css::RED),
        "First child should be RED, got {:?}",
        bg_first
    );

    // Last child should be BLUE
    let bg_last = harness.get_computed_style(ids[4]).get(Background);
    assert!(
        matches!(bg_last, Some(Brush::Solid(c)) if c == palette::css::BLUE),
        "Last child should be BLUE, got {:?}",
        bg_last
    );

    // Middle children should be GRAY
    for &id in &ids[1..4] {
        let bg = harness.get_computed_style(id).get(Background);
        assert!(
            matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GRAY),
            "Middle child should be GRAY, got {:?}",
            bg
        );
    }
}

// ============================================================================
// Selected State Tests
// ============================================================================

/// Test that selected state changes correctly affect styles.
#[test]
#[serial]
fn test_cache_with_selected_state() {
    let root = TestRoot::new();
    let selected_signal = RwSignal::new(false);

    let view = Empty::new().style(|s| {
        s.size(100.0, 100.0)
            .background(palette::css::WHITE)
            .selected(|s| s.background(palette::css::GOLD))
    });
    let view_id = view.view_id();

    let container = Stack::new()
        .children(view)
        .style(move |s| s.size(150.0, 150.0).set_selected(selected_signal.get()));

    let mut harness = HeadlessHarness::new_with_size(root, container, 150.0, 150.0);

    // Initial: should be WHITE
    let style = harness.get_computed_style(view_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::WHITE),
        "Initial should be WHITE, got {:?}",
        bg
    );

    // Select
    selected_signal.set(true);
    harness.rebuild();

    let style = harness.get_computed_style(view_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GOLD),
        "Selected should be GOLD, got {:?}",
        bg
    );

    // Deselect
    selected_signal.set(false);
    harness.rebuild();

    let style = harness.get_computed_style(view_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::WHITE),
        "Deselected should be WHITE, got {:?}",
        bg
    );
}

// ============================================================================
// Active State Tests
// ============================================================================

/// Test that active state (pointer down) correctly affects styles.
#[test]
#[serial]
fn test_cache_with_active_state() {
    let root = TestRoot::new();
    let view = Empty::new().style(|s| {
        s.size(100.0, 100.0)
            .background(palette::css::GRAY)
            .active(|s| s.background(palette::css::ORANGE))
    });
    let id = view.view_id();

    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

    // Initial: should be GRAY
    let style = harness.get_computed_style(id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GRAY),
        "Initial should be GRAY"
    );

    // Pointer down (active)
    harness.pointer_move(50.0, 50.0);
    harness.pointer_down(50.0, 50.0);
    let style = harness.get_computed_style(id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::ORANGE),
        "Active should be ORANGE, got {:?}",
        bg
    );

    // Pointer up (no longer active)
    harness.pointer_up(50.0, 50.0);
    let style = harness.get_computed_style(id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GRAY),
        "After pointer up should be GRAY, got {:?}",
        bg
    );
}

/// The style a stack combines from `layers`, and whether the stack reports it cacheable.
fn stack_cacheable(layers: Vec<Style>) -> bool {
    let mut stack = floem::view::StyleStack::default();
    for layer in layers {
        stack.push(layer);
    }
    stack.ensure_clean();
    stack.is_cacheable()
}

#[test]
fn style_stack_is_cacheable_only_for_a_plain_non_empty_style() {
    let plain = || Style::new().background(palette::css::RED);
    assert!(!stack_cacheable(vec![]), "an empty stack");
    assert!(!stack_cacheable(vec![Style::new()]), "an empty style");
    assert!(stack_cacheable(vec![plain()]), "a plain style");
    assert!(
        stack_cacheable(vec![Style::new(), plain()]),
        "a plain style over an empty one"
    );
    assert!(
        !stack_cacheable(vec![plain(), Style::new().first_child(|s| s.padding(1.0))]),
        "a style with a structural selector"
    );
    assert!(
        !stack_cacheable(vec![
            plain(),
            Style::new().with_theme(|s, t| s.color(t.text_muted()))
        ]),
        "a style with a context value"
    );
}

// ============================================================================
// Styles That Differ In One Part
// ============================================================================

/// The backgrounds two views side by side get from `one` and `two`.
fn backgrounds(one: fn(Style) -> Style, two: fn(Style) -> Style) -> (Option<Brush>, Option<Brush>) {
    let root = TestRoot::new();
    let one = Empty::new().style(move |s| one(s.size(50.0, 50.0)));
    let two = Empty::new().style(move |s| two(s.size(50.0, 50.0)));
    let ids = (one.view_id(), two.view_id());
    let view = Stack::new().children((one, two));
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 50.0);
    let background = |id| harness.get_computed_style(id).get(Background);
    (background(ids.0), background(ids.1))
}

#[test]
#[serial]
fn gradients_that_differ_in_direction_are_each_views_own() {
    fn gradient(end: Point) -> Brush {
        let stops = [palette::css::RED, palette::css::BLUE];
        Gradient::new_linear(Point::ZERO, end)
            .with_stops(stops)
            .into()
    }
    let across = Point::new(50.0, 0.0);
    let down = Point::new(0.0, 50.0);
    let found = backgrounds(
        |s| s.background(gradient(Point::new(50.0, 0.0))),
        |s| s.background(gradient(Point::new(0.0, 50.0))),
    );
    assert_eq!(found, (Some(gradient(across)), Some(gradient(down))));
}

#[test]
#[serial]
fn theme_colours_under_a_selector_are_each_views_own() {
    let found = backgrounds(
        |s| {
            s.set_selected(true)
                .selected(|s| s.with_theme(|s, t| s.background(t.primary())))
        },
        |s| {
            s.set_selected(true)
                .selected(|s| s.with_theme(|s, t| s.background(t.danger())))
        },
    );
    let theme = DesignSystem::light();
    let expected = (Some(theme.primary().into()), Some(theme.danger().into()));
    assert_eq!(found, expected);
}

// ============================================================================
// Deferred Effects
// ============================================================================

#[test]
#[serial]
fn a_deferred_effect_sees_a_value_that_comes_back() {
    for from_class in [false, true] {
        let root = TestRoot::new();
        let size = RwSignal::new(10.0);
        let seen = RwSignal::new(0.0);
        let record = move |s: Style| s.defer::<FontSize>(move |size| seen.set(size));
        let child = Empty::new().class(CacheTestClass).style(move |s| {
            let s = s.size(50.0, 50.0);
            if from_class { s } else { record(s) }
        });
        let parent = Stack::new().children((child,)).style(move |s| {
            s.font_size(size.get())
                .apply_if(from_class, |s| s.class(CacheTestClass, record))
        });
        let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);
        for value in [30.0, 10.0, 30.0, 10.0] {
            size.set(value);
            harness.settle().unwrap();
            let seen = seen.get_untracked();
            assert_eq!(seen, value, "effect in a class rule: {from_class}");
        }
    }
}

// ============================================================================
// Class Contexts That Change
// ============================================================================

/// Many views and many changes, so that class contexts are freed and their addresses used again.
#[test]
#[serial]
fn views_follow_a_class_rule_that_keeps_changing() {
    let root = TestRoot::new();
    let padding = RwSignal::new(0.0);
    let children: Vec<Empty> = (0..20)
        .map(|i| {
            Empty::new()
                .class(CacheTestClass)
                .style(move |s| s.size(50.0, 5.0 + f64::from(i)))
        })
        .collect();
    let ids: Vec<ViewId> = children.iter().map(|child| child.view_id()).collect();
    let parent = Stack::vertical()
        .children(children)
        .style(move |s| s.class(CacheTestClass, |s| s.padding(padding.get())));
    let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);
    let stale: Vec<i32> = (1..=300)
        .filter(|n| {
            let new = f64::from(*n);
            padding.set(new);
            harness.settle().unwrap();
            let found = |id: &ViewId| harness.get_computed_style(*id).get(PaddingLeft);
            ids.iter().any(|id| found(id) != new.into())
        })
        .collect();
    assert!(stale.is_empty(), "wrong after {stale:?}");
}

// ============================================================================
// Styles That Read Signals
// ============================================================================

/// Turns `on` for three views that each apply a clone of `shared`, and checks that all of them
/// are `on_width` wide with it on and 40 with it off.
fn check_shared_style_follows(what: &str, on: RwSignal<bool>, shared: Style, on_width: f64) {
    let root = TestRoot::new();
    let first = on.get_untracked();
    let views: Vec<Empty> = (0..3)
        .map(|_| {
            let shared = shared.clone();
            Empty::new().style(move |s| s.height(50.0).apply(shared.clone()))
        })
        .collect();
    let ids: Vec<ViewId> = views.iter().map(|view| view.view_id()).collect();
    let view = Stack::new().children(views);
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 100.0);
    for value in [!first, first, !first] {
        on.set(value);
        harness.settle().unwrap();
        let widths: Vec<f64> = ids
            .iter()
            .map(|id| harness.get_layout_rect(*id).width())
            .collect();
        let expected = if value { on_width } else { 40.0 };
        assert_eq!(widths, [expected; 3], "{what}, the signal is {value}");
        for (i, id) in ids.iter().enumerate() {
            harness.pointer_move(expected * (i as f64 + 0.5), 25.0);
            let shown = expected > 0.0;
            let at = format!("{what}, the signal is {value}, view {i}");
            assert_eq!(harness.is_hovered(*id), shown, "under the pointer: {at}");
        }
    }
}

/// A style that sets `prop` from a signal, under a rule that always applies: the cache leaves out
/// a style with a context value outside its rules.
fn set_under_a_rule<P: StyleProp>(prop: P, value: impl Fn() -> P::Type + 'static) -> Style {
    Style::new().width(40.0).min_window_width(0.0, move |s| {
        s.with::<FontSize>(move |s, size| s.set_context(prop, size.map(move |_| value())))
    })
}

#[test]
#[serial]
fn every_view_that_shares_a_style_follows_the_signal_it_reads() {
    let on = RwSignal::new(false);
    let width = move || if on.get() { 80.0 } else { 40.0 };
    let shared = set_under_a_rule(Width, move || width().into());
    check_shared_style_follows("width", on, shared, 80.0);
}

#[test]
#[serial]
fn every_view_that_shares_a_style_follows_a_state_it_sets_from_a_signal() {
    let on = RwSignal::new(false);
    let disabled = set_under_a_rule(Disabled, move || on.get()).disabled(|s| s.width(80.0));
    check_shared_style_follows("disabled", on, disabled, 80.0);

    let on = RwSignal::new(false);
    let selected = set_under_a_rule(Selected, move || on.get()).selected(|s| s.width(80.0));
    check_shared_style_follows("selected", on, selected, 80.0);

    let on = RwSignal::new(true);
    let hidden = set_under_a_rule(DisplayProp, move || match on.get() {
        true => floem::taffy::Display::None,
        false => floem::taffy::Display::Flex,
    });
    check_shared_style_follows("hidden", on, hidden, 0.0);
}
