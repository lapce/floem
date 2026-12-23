use floem::peniko::Brush;
use floem::prelude::*;
use floem::style::{Background, NthChild};
use floem::views::dropdown::Dropdown;
use floem_test::prelude::*;
use std::{cell::RefCell, rc::Rc};

#[test]
fn test_first_child_selector_applies() {
    let root = TestRoot::new();
    let child1 = Empty::new().style(|s| {
        s.size(20.0, 20.0)
            .background(palette::css::GRAY)
            .first_child(|s| s.background(palette::css::RED))
    });
    let child2 = Empty::new().style(|s| {
        s.size(20.0, 20.0)
            .background(palette::css::GRAY)
            .first_child(|s| s.background(palette::css::RED))
    });
    let child3 = Empty::new().style(|s| {
        s.size(20.0, 20.0)
            .background(palette::css::GRAY)
            .first_child(|s| s.background(palette::css::RED))
    });
    let id1 = child1.view_id();
    let id2 = child2.view_id();
    let id3 = child3.view_id();

    let view = Stack::new().children((child1, child2, child3));
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 30.0);

    let s1 = harness.get_computed_style(id1);
    let s2 = harness.get_computed_style(id2);
    let s3 = harness.get_computed_style(id3);
    assert!(matches!(s1.get(Background), Some(Brush::Solid(c)) if c == palette::css::RED));
    assert!(matches!(s2.get(Background), Some(Brush::Solid(c)) if c == palette::css::GRAY));
    assert!(matches!(s3.get(Background), Some(Brush::Solid(c)) if c == palette::css::GRAY));
}

#[test]
fn test_last_child_selector_applies() {
    let root = TestRoot::new();
    let child1 = Empty::new().style(|s| {
        s.size(20.0, 20.0)
            .background(palette::css::GRAY)
            .last_child(|s| s.background(palette::css::BLUE))
    });
    let child2 = Empty::new().style(|s| {
        s.size(20.0, 20.0)
            .background(palette::css::GRAY)
            .last_child(|s| s.background(palette::css::BLUE))
    });
    let child3 = Empty::new().style(|s| {
        s.size(20.0, 20.0)
            .background(palette::css::GRAY)
            .last_child(|s| s.background(palette::css::BLUE))
    });
    let id1 = child1.view_id();
    let id2 = child2.view_id();
    let id3 = child3.view_id();

    let view = Stack::new().children((child1, child2, child3));
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 30.0);

    let s1 = harness.get_computed_style(id1);
    let s2 = harness.get_computed_style(id2);
    let s3 = harness.get_computed_style(id3);
    assert!(matches!(s1.get(Background), Some(Brush::Solid(c)) if c == palette::css::GRAY));
    assert!(matches!(s2.get(Background), Some(Brush::Solid(c)) if c == palette::css::GRAY));
    assert!(matches!(s3.get(Background), Some(Brush::Solid(c)) if c == palette::css::BLUE));
}

#[test]
fn test_nth_child_selector_applies() {
    let root = TestRoot::new();
    let child1 = Empty::new().style(|s| {
        s.size(20.0, 20.0)
            .background(palette::css::GRAY)
            .nth_child(NthChild::odd(), |s| s.background(palette::css::GREEN))
    });
    let child2 = Empty::new().style(|s| {
        s.size(20.0, 20.0)
            .background(palette::css::GRAY)
            .nth_child(NthChild::odd(), |s| s.background(palette::css::GREEN))
    });
    let child3 = Empty::new().style(|s| {
        s.size(20.0, 20.0)
            .background(palette::css::GRAY)
            .nth_child(NthChild::odd(), |s| s.background(palette::css::GREEN))
    });
    let id1 = child1.view_id();
    let id2 = child2.view_id();
    let id3 = child3.view_id();

    let view = Stack::new().children((child1, child2, child3));
    let harness = HeadlessHarness::new_with_size(root, view, 100.0, 30.0);

    let s1 = harness.get_computed_style(id1);
    let s2 = harness.get_computed_style(id2);
    let s3 = harness.get_computed_style(id3);
    assert!(matches!(s1.get(Background), Some(Brush::Solid(c)) if c == palette::css::GREEN));
    assert!(matches!(s2.get(Background), Some(Brush::Solid(c)) if c == palette::css::GRAY));
    assert!(matches!(s3.get(Background), Some(Brush::Solid(c)) if c == palette::css::GREEN));
}

#[test]
fn test_even_selector_applies_in_dropdown_items() {
    let root = TestRoot::new();
    let rows = Rc::new(RefCell::new(Vec::new()));
    let made = rows.clone();
    let view = Dropdown::custom(
        0,
        |item: i32| Label::new(item).into_any(),
        0..4,
        move |_| {
            let row = Empty::new().style(|s| {
                s.size(20.0, 20.0)
                    .background(palette::css::GRAY)
                    .even(|s| s.background(palette::css::GREEN))
            });
            made.borrow_mut().push(row.view_id());
            row.into_any()
        },
    )
    .show_list(|| true);
    let mut harness = HeadlessHarness::new_with_size(root, view, 120.0, 120.0);
    harness.rebuild();
    let row_ids = rows.take();
    assert_eq!(row_ids.len(), 4);

    let s1 = harness.get_computed_style(row_ids[0]);
    let s2 = harness.get_computed_style(row_ids[1]);
    let s3 = harness.get_computed_style(row_ids[2]);
    let s4 = harness.get_computed_style(row_ids[3]);

    assert!(!matches!(s1.get(Background), Some(Brush::Solid(c)) if c == palette::css::GREEN));
    assert!(matches!(s2.get(Background), Some(Brush::Solid(c)) if c == palette::css::GREEN));
    assert!(!matches!(s3.get(Background), Some(Brush::Solid(c)) if c == palette::css::GREEN));
    assert!(matches!(s4.get(Background), Some(Brush::Solid(c)) if c == palette::css::GREEN));
}
