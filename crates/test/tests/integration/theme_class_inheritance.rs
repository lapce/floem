//! Tests for theme class styling inheritance.
//!
//! These tests verify that:
//! - Theme styles defined with `.class(ParentClass, |s| s.class(ChildClass, ...))` flow correctly
//! - The default theme's DropdownClass -> DropdownItemClass selected styling is applied
//! - Class styling from ancestors reaches descendant views

use floem::peniko::Brush;
use floem::prelude::*;
use floem::style::Background;
use floem::views::dropdown::{Dropdown, DropdownItemClass};
use floem_test::prelude::*;
use serial_test::serial;

/// Test that nested class styling from a parent flows to children.
///
/// When a parent has `.class(ChildClass, ...)` in its style, children with
/// that class should receive the styling.
#[test]
#[serial]
fn test_parent_class_styling_flows_to_child() {
    let root = TestRoot::new();
    // Define a custom class for testing
    floem::style_class!(TestChildClass);

    // Create a parent that defines styling for TestChildClass
    let child = Empty::new()
        .class(TestChildClass)
        .style(|s| s.size(50.0, 50.0));
    let child_id = child.view_id();

    let parent = Stack::new().children(child).style(|s| {
        s.size(100.0, 100.0)
            .class(TestChildClass, |s| s.background(palette::css::RED))
    });

    let _harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);

    // The child should have RED background from parent's class styling
    let style = _harness.get_computed_style(child_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::RED),
        "Child with TestChildClass should have RED background from parent's class styling, got {:?}",
        bg
    );
}

/// The theme styles the current item of an open dropdown, and an app's rule for the class of the
/// items goes over it.
#[test]
#[serial]
fn test_theme_and_app_style_dropdown_items() {
    for ruled in [false, true] {
        let root = TestRoot::new();
        let rows = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let made = rows.clone();
        let view = Dropdown::custom(
            1,
            |item: i32| Label::new(item).into_any(),
            0..3,
            move |item| {
                let row = Label::new(item);
                made.borrow_mut().push(row.view_id());
                row.into_any()
            },
        )
        .show_list(|| true)
        .style(move |s| {
            s.apply_if(ruled, |s| {
                s.class(DropdownItemClass, |s| {
                    s.selected(|s| s.background(palette::css::RED))
                })
            })
        });
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
        harness.settle().unwrap();
        let backgrounds: Vec<_> = rows
            .borrow()
            .iter()
            .map(|row| harness.get_computed_style(*row).get(Background))
            .collect();
        assert!(backgrounds[0].is_none() && backgrounds[2].is_none());
        let red = Some(Brush::Solid(palette::css::RED));
        assert!(backgrounds[1].is_some());
        assert_eq!(backgrounds[1] == red, ruled, "{backgrounds:?}");
    }
}

/// Test that deeply nested class styling works.
///
/// Parent -> Child -> Grandchild where Parent defines styling for GrandchildClass
#[test]
#[serial]
fn test_deeply_nested_class_styling() {
    let root = TestRoot::new();
    floem::style_class!(DeepClass);

    let grandchild = Empty::new().class(DeepClass).style(|s| s.size(20.0, 20.0));
    let grandchild_id = grandchild.view_id();

    let child = Stack::new()
        .children(grandchild)
        .style(|s| s.size(50.0, 50.0));

    let parent = Stack::new().children(child).style(|s| {
        s.size(100.0, 100.0)
            .class(DeepClass, |s| s.background(palette::css::PURPLE))
    });

    let _harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);

    // The grandchild should receive the class styling from parent
    let style = _harness.get_computed_style(grandchild_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::PURPLE),
        "Grandchild with DeepClass should have PURPLE background from ancestor's class styling, got {:?}",
        bg
    );
}

/// Test that class styling includes selectors (hover, selected, etc.)
#[test]
#[serial]
fn test_class_styling_with_selectors() {
    let root = TestRoot::new();
    floem::style_class!(SelectorClass);

    let child = Empty::new()
        .class(SelectorClass)
        .style(|s| s.size(50.0, 50.0).set_selected(true)); // Mark as selected
    let child_id = child.view_id();

    let parent = Stack::new().children(child).style(|s| {
        s.size(100.0, 100.0).class(SelectorClass, |s| {
            s.background(palette::css::WHITE)
                .selected(|s| s.background(palette::css::GOLD))
        })
    });

    let _harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);

    // The child is selected, so it should have GOLD background
    let style = _harness.get_computed_style(child_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GOLD),
        "Selected child with SelectorClass should have GOLD background, got {:?}",
        bg
    );
}

/// A parent's class `.disabled()` rule styles a child that disables itself.
#[test]
#[serial]
fn test_class_disabled_rule_with_self_disabled_child() {
    let root = TestRoot::new();
    floem::style_class!(DisabledSelectorClass);

    let child = Empty::new()
        .class(DisabledSelectorClass)
        .style(|s| s.size(50.0, 50.0).set_disabled(true));
    let child_id = child.view_id();

    let parent = Stack::new().children(child).style(|s| {
        s.size(100.0, 100.0).class(DisabledSelectorClass, |s| {
            s.background(palette::css::BLUE)
                .disabled(|s| s.background(palette::css::GRAY))
        })
    });

    let harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);

    let bg = harness.get_computed_style(child_id).get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::GRAY),
        "Disabled child with DisabledSelectorClass should have GRAY background, got {:?}",
        bg
    );
}

/// A parent's class `.hover()` rule styles a child with no hover rule of its own while the
/// pointer is over it, and stops once the pointer leaves.
#[test]
#[serial]
fn test_class_hover_rule_follows_the_pointer() {
    let root = TestRoot::new();
    floem::style_class!(HoverSelectorClass);

    let child = Empty::new()
        .class(HoverSelectorClass)
        .style(|s| s.size(50.0, 50.0));
    let child_id = child.view_id();

    let parent = Stack::new().children(child).style(|s| {
        s.size(100.0, 100.0).class(HoverSelectorClass, |s| {
            s.background(palette::css::BLUE)
                .hover(|s| s.background(palette::css::GRAY))
        })
    });

    let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);
    let background =
        |harness: &HeadlessHarness| harness.get_computed_style(child_id).get(Background);
    assert!(
        matches!(background(&harness), Some(Brush::Solid(c)) if c == palette::css::BLUE),
        "before hover: {:?}",
        background(&harness)
    );

    harness.pointer_move(25.0, 25.0);
    assert!(
        matches!(background(&harness), Some(Brush::Solid(c)) if c == palette::css::GRAY),
        "while hovered: {:?}",
        background(&harness)
    );

    harness.pointer_move(75.0, 75.0);
    assert!(
        matches!(background(&harness), Some(Brush::Solid(c)) if c == palette::css::BLUE),
        "after the pointer leaves: {:?}",
        background(&harness)
    );
}

/// Test that child's own selector styling overrides parent's class selector styling.
///
/// When a child has its own `.selected()` styling, it should take precedence
/// over the parent's `.class(ChildClass, |s| s.selected(...))` styling.
#[test]
#[serial]
fn test_child_style_overrides_parent_class_style() {
    let root = TestRoot::new();
    floem::style_class!(OverrideClass);

    // Child has its own .selected() styling that should override parent's class styling
    let child = Empty::new().class(OverrideClass).style(|s| {
        s.size(50.0, 50.0)
            .set_selected(true)
            .selected(|s| s.background(palette::css::BLUE)) // Child's own selected styling
    });
    let child_id = child.view_id();

    // Parent defines class styling for OverrideClass with different selected color
    let parent = Stack::new().children(child).style(|s| {
        s.size(100.0, 100.0).class(OverrideClass, |s| {
            s.background(palette::css::WHITE)
                .selected(|s| s.background(palette::css::RED)) // Parent's class selected styling
        })
    });

    let _harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);

    // The child's own .selected() styling (BLUE) should override parent's class styling (RED)
    let style = _harness.get_computed_style(child_id);
    let bg = style.get(Background);
    assert!(
        matches!(bg, Some(Brush::Solid(c)) if c == palette::css::BLUE),
        "Child's own .selected() styling (BLUE) should override parent's class styling (RED), got {:?}",
        bg
    );
}
