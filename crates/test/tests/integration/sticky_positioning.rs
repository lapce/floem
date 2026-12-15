//! Sticky boxes (CSS Positioned Layout 3, section 3.4): offset within their nearest scroll
//! container so they stay inside its scrollport by their insets, without leaving their
//! containing block.
//!
//! Expected positions are Chromium's for the same scenes in `sticky_positioning.html`, which
//! says how to regenerate them. Every scroller sits at the window's origin, so a box's window
//! position is its position in the scroller.

use floem::kurbo::Point;
use floem::prelude::*;
use floem::style::Position;
use floem::taffy::Overflow;
use floem::unit::Pct;
use floem_test::prelude::*;
use serial_test::serial;
use std::cell::Cell;
use std::rc::Rc;

fn y(id: ViewId) -> f64 {
    id.get_visual_rect_no_clip().y0
}

fn x(id: ViewId) -> f64 {
    id.get_visual_rect_no_clip().x0
}

/// A `height` tall, fixed-size spacer in a column.
fn gap(height: f64) -> Empty {
    Empty::new().style(move |s| s.height(height).flex_shrink(0.0_f32))
}

/// A 20 px tall box sticky at top 0.
fn header() -> Empty {
    Empty::new().style(|s| {
        s.position(Position::Sticky)
            .inset_top(0.0)
            .height(20.0)
            .flex_shrink(0.0_f32)
    })
}

/// A 100 by 100 vertical scroller over `content`, scrolled to `offset`.
fn scroller(content: impl IntoView + 'static, offset: RwSignal<f64>) -> impl IntoView {
    Scroll::new(content)
        .scroll_to(move || Some(Point::new(0.0, offset.get())))
        .style(|s| s.size(100.0, 100.0))
}

#[test]
#[serial]
fn section_headers_stick_to_the_top_until_their_section_ends() {
    let root = TestRoot::new();
    let offset = RwSignal::new(0.0);
    let first = header();
    let first_id = first.view_id();
    let second = header();
    let second_id = second.view_id();
    let filler = RwSignal::new(30.0);
    let content = Stack::new()
        .children((
            Empty::new().style(move |s| s.height(filler.get()).flex_shrink(0.0_f32)),
            Stack::new()
                .children((first,))
                .style(|s| s.flex_col().height(150.0).flex_shrink(0.0_f32)),
            Stack::new()
                .children((second,))
                .style(|s| s.flex_col().height(200.0).flex_shrink(0.0_f32)),
        ))
        .style(|s| s.flex_col().width(100.0));
    let mut harness = HeadlessHarness::new_with_size(root, scroller(content, offset), 300.0, 300.0);

    for (scroll, first_y, second_y) in [
        (0.0, 30.0, 180.0),
        (50.0, 0.0, 130.0),
        (170.0, -10.0, 10.0),
        (200.0, -40.0, 0.0),
    ] {
        offset.set(scroll);
        harness.rebuild();
        assert_eq!(
            (y(first_id), y(second_id)),
            (first_y, second_y),
            "headers at scroll {scroll}"
        );
    }

    offset.set(50.0);
    harness.rebuild();
    assert_eq!(
        harness.element_id_at(50.0, 10.0),
        Some(first_id.get_element_id()),
        "a click at (50, 10) hits the stuck first header"
    );

    filler.set(60.0);
    harness.rebuild();
    assert_eq!(
        y(first_id),
        10.0,
        "with the filler grown to 60 at scroll 50, the header is back in its place"
    );
}

#[test]
#[serial]
fn a_sticky_box_keeps_its_margin_inside_its_containing_block() {
    let root = TestRoot::new();
    let offset = RwSignal::new(170.0);
    let boxed = Empty::new().style(|s| {
        s.position(Position::Sticky)
            .inset_top(0.0)
            .height(20.0)
            .margin_bottom(10.0)
            .flex_shrink(0.0_f32)
    });
    let box_id = boxed.view_id();
    let content = Stack::new()
        .children((
            gap(30.0),
            Stack::new()
                .children((boxed,))
                .style(|s| s.flex_col().height(150.0).flex_shrink(0.0_f32)),
            gap(200.0),
        ))
        .style(|s| s.flex_col().width(100.0));
    let mut harness = HeadlessHarness::new_with_size(root, scroller(content, offset), 300.0, 300.0);
    harness.rebuild();

    assert_eq!(
        y(box_id),
        -20.0,
        "the section ends at 180, so the box's margin edge stops there"
    );
}

#[test]
#[serial]
fn a_footer_sticks_to_the_bottom() {
    let root = TestRoot::new();
    let offset = RwSignal::new(0.0);
    let footer = Empty::new().style(|s| {
        s.position(Position::Sticky)
            .inset_bottom(0.0)
            .height(20.0)
            .flex_shrink(0.0_f32)
    });
    let footer_id = footer.view_id();
    let content = Stack::new()
        .children((gap(300.0), footer))
        .style(|s| s.flex_col().width(100.0).height(400.0));
    let mut harness = HeadlessHarness::new_with_size(root, scroller(content, offset), 300.0, 300.0);

    for (scroll, expected) in [(0.0, 80.0), (250.0, 50.0), (300.0, 0.0)] {
        offset.set(scroll);
        harness.rebuild();
        assert_eq!(y(footer_id), expected, "footer at scroll {scroll}");
    }
}

#[test]
#[serial]
fn a_box_sticks_to_the_left() {
    let root = TestRoot::new();
    let offset = RwSignal::new(0.0);
    let boxed = Empty::new().style(|s| {
        s.position(Position::Sticky)
            .inset_left(7.0)
            .size(20.0, 20.0)
            .flex_shrink(0.0_f32)
    });
    let box_id = boxed.view_id();
    let content = Stack::new()
        .children((
            Empty::new().style(|s| s.width(40.0).flex_shrink(0.0_f32)),
            boxed,
        ))
        .style(|s| s.width(300.0).height(100.0).flex_shrink(0.0_f32));
    let view = Scroll::new(content)
        .scroll_to(move || Some(Point::new(offset.get(), 0.0)))
        .style(|s| s.size(100.0, 100.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);

    for (scroll, expected) in [(0.0, 40.0), (30.0, 10.0), (100.0, 7.0), (200.0, 7.0)] {
        offset.set(scroll);
        harness.rebuild();
        assert_eq!(x(box_id), expected, "box at scroll {scroll}");
    }
}

#[test]
#[serial]
fn a_percentage_inset_resolves_against_the_scrollport() {
    let root = TestRoot::new();
    let offset = RwSignal::new(0.0);
    let boxed = Empty::new().style(|s| {
        s.position(Position::Sticky)
            .inset_top(Pct(10.0))
            .height(20.0)
            .flex_shrink(0.0_f32)
    });
    let box_id = boxed.view_id();
    let content = Stack::new()
        .children((gap(50.0), boxed))
        .style(|s| s.flex_col().width(100.0).height(400.0));
    let mut harness = HeadlessHarness::new_with_size(root, scroller(content, offset), 300.0, 300.0);

    for (scroll, expected) in [(0.0, 50.0), (100.0, 10.0)] {
        offset.set(scroll);
        harness.rebuild();
        assert_eq!(y(box_id), expected, "box at scroll {scroll}");
    }
}

#[test]
#[serial]
fn a_sticky_box_binds_to_its_nearest_scroller() {
    let root = TestRoot::new();
    let outer_offset = RwSignal::new(0.0);
    let inner_offset = RwSignal::new(30.0);
    let boxed = header();
    let box_id = boxed.view_id();
    let inner_content = Stack::new()
        .children((gap(10.0), boxed))
        .style(|s| s.flex_col().width(100.0).height(200.0));
    let inner = Scroll::new(inner_content)
        .scroll_to(move || Some(Point::new(0.0, inner_offset.get())))
        .style(|s| s.size(100.0, 50.0).flex_shrink(0.0_f32));
    let outer_content = Stack::new()
        .children((gap(20.0), inner))
        .style(|s| s.flex_col().width(100.0).height(300.0));
    let mut harness =
        HeadlessHarness::new_with_size(root, scroller(outer_content, outer_offset), 300.0, 300.0);

    harness.rebuild();
    assert_eq!(y(box_id), 20.0, "stuck to the inner scroller's top");

    outer_offset.set(10.0);
    harness.rebuild();
    assert_eq!(
        y(box_id),
        10.0,
        "still stuck to the inner scroller's top as the outer scrolls"
    );
}

#[test]
#[serial]
fn a_sticky_list_item_goes_when_its_item_leaves_the_materialised_range() {
    let root = TestRoot::new();
    let first_item: Rc<Cell<Option<ViewId>>> = Rc::new(Cell::new(None));
    let first_item_in = first_item.clone();
    let items: floem::imbl::Vector<i32> = (0..200).collect();
    let list = VirtualStack::with_view(
        move || items.clone(),
        move |i| {
            let item = Empty::new().style(move |s| {
                let s = s.width(100.0).height(20.0);
                if i == 0 {
                    s.position(Position::Sticky).inset_top(0.0)
                } else {
                    s
                }
            });
            if i == 0 {
                first_item_in.set(Some(item.view_id()));
            }
            item
        },
    )
    .style(|s| s.flex_col());
    let view = Scroll::new(list).style(|s| s.size(100.0, 100.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();
    let first = first_item.get().expect("the first item is built");

    harness.scroll_down(50.0, 50.0, 2000.0);
    harness.rebuild();
    assert_ne!(
        harness.element_id_at(5.0, 5.0),
        Some(first.get_element_id()),
        "a sticky item is not kept outside the materialised range"
    );
}

#[test]
#[serial]
fn a_box_that_stops_being_sticky_goes_back_to_its_place() {
    let root = TestRoot::new();
    let offset = RwSignal::new(100.0);
    let sticky = RwSignal::new(true);
    let first = Empty::new().style(move |s| {
        s.position(if sticky.get() {
            Position::Sticky
        } else {
            Position::Relative
        })
        .inset_top(0.0)
        .height(20.0)
        .flex_shrink(0.0_f32)
    });
    let first_id = first.view_id();
    let content = Stack::new()
        .children((
            gap(60.0),
            Stack::new()
                .children((first,))
                .style(|s| s.flex_col().height(150.0).flex_shrink(0.0_f32)),
            gap(200.0),
        ))
        .style(|s| s.flex_col().width(100.0));
    let mut harness = HeadlessHarness::new_with_size(root, scroller(content, offset), 300.0, 300.0);
    harness.rebuild();
    assert_eq!(y(first_id), 0.0, "stuck at scroll 100");

    sticky.set(false);
    harness.rebuild();
    assert_eq!(y(first_id), -40.0, "relative again at scroll 100");

    offset.set(110.0);
    harness.rebuild();
    assert_eq!(y(first_id), -50.0, "relative at scroll 110");
}

#[test]
#[serial]
fn a_sticky_box_inside_a_sticky_box_moves_with_its_ancestors_new_offset() {
    let root = TestRoot::new();
    let offset = RwSignal::new(0.0);
    let mut pairs = Vec::new();
    let scrollers: Vec<_> = (0..12)
        .map(|_| {
            let inner = Empty::new().style(|s| {
                s.position(Position::Sticky)
                    .inset_top(30.0)
                    .height(20.0)
                    .flex_shrink(0.0_f32)
            });
            let inner_id = inner.view_id();
            let outer = Stack::new().children((inner,)).style(|s| {
                s.flex_col()
                    .position(Position::Sticky)
                    .inset_top(0.0)
                    .height(200.0)
                    .flex_shrink(0.0_f32)
            });
            pairs.push((outer.view_id(), inner_id));
            let content = Stack::new()
                .children((gap(50.0), outer))
                .style(|s| s.flex_col().width(20.0).height(400.0));
            Scroll::new(content)
                .scroll_to(move || Some(Point::new(0.0, offset.get())))
                .style(|s| s.size(20.0, 100.0))
        })
        .collect();
    let view = Stack::new().children(scrollers);
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();

    offset.set(100.0);
    harness.rebuild();
    for (i, (outer, inner)) in pairs.into_iter().enumerate() {
        assert_eq!(
            (y(outer), y(inner)),
            (0.0, 30.0),
            "outer and inner in scroller {i} at scroll 100"
        );
    }
}

#[test]
#[serial]
fn a_sticky_box_in_a_fixed_panel_ignores_a_scroller_the_panel_escapes() {
    let root = TestRoot::new();
    let offset = RwSignal::new(0.0);
    let boxed = header();
    let box_id = boxed.view_id();
    let panel = Stack::new().children((gap(50.0), boxed)).style(|s| {
        s.flex_col()
            .fixed()
            .inset_left(150.0)
            .inset_top(0.0)
            .size(100.0, 100.0)
    });
    let content = Stack::new()
        .children((gap(10.0), panel))
        .style(|s| s.flex_col().width(100.0).height(400.0));
    let mut harness = HeadlessHarness::new_with_size(root, scroller(content, offset), 300.0, 300.0);
    harness.rebuild();

    offset.set(60.0);
    harness.rebuild();
    assert_eq!(
        y(box_id),
        50.0,
        "the panel's own place, whatever the scroll"
    );
}

#[test]
#[serial]
fn a_sticky_box_stays_inside_its_scrollers_border() {
    let root = TestRoot::new();
    let offset = RwSignal::new(0.0);
    let boxed = header();
    let box_id = boxed.view_id();
    let content = Stack::new()
        .children((
            gap(30.0),
            Stack::new()
                .children((boxed,))
                .style(|s| s.flex_col().height(150.0).flex_shrink(0.0_f32)),
            gap(200.0),
        ))
        .style(|s| s.flex_col().width(90.0));
    let view = Scroll::new(content)
        .scroll_to(move || Some(Point::new(0.0, offset.get())))
        .style(|s| s.size(100.0, 100.0).border(5.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);

    for (scroll, expected) in [(0.0, 35.0), (50.0, 5.0)] {
        offset.set(scroll);
        harness.rebuild();
        assert_eq!(y(box_id), expected, "box at scroll {scroll}");
    }
}

#[test]
#[serial]
fn a_percentage_top_inset_resolves_against_the_scrollports_height() {
    let root = TestRoot::new();
    let offset = RwSignal::new(100.0);
    let boxed = Empty::new().style(|s| {
        s.position(Position::Sticky)
            .inset_top(Pct(10.0))
            .height(20.0)
            .flex_shrink(0.0_f32)
    });
    let box_id = boxed.view_id();
    let content = Stack::new()
        .children((gap(50.0), boxed))
        .style(|s| s.flex_col().width(100.0).height(400.0));
    let view = Scroll::new(content)
        .scroll_to(move || Some(Point::new(0.0, offset.get())))
        .style(|s| s.size(100.0, 60.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.rebuild();

    assert_eq!(y(box_id), 6.0, "10% of a 60 tall scrollport");
}

#[test]
#[serial]
fn a_bottom_sticky_box_does_not_leave_the_start_of_its_section() {
    let root = TestRoot::new();
    let boxed = Empty::new().style(|s| {
        s.position(Position::Sticky)
            .inset_bottom(0.0)
            .height(20.0)
            .flex_shrink(0.0_f32)
    });
    let box_id = boxed.view_id();
    let content = Stack::new()
        .children((
            gap(150.0),
            Stack::new()
                .children((boxed,))
                .style(|s| s.flex_col().height(100.0).flex_shrink(0.0_f32)),
            gap(200.0),
        ))
        .style(|s| s.flex_col().width(100.0));
    let mut harness =
        HeadlessHarness::new_with_size(root, scroller(content, RwSignal::new(0.0)), 300.0, 300.0);
    harness.rebuild();

    assert_eq!(
        y(box_id),
        150.0,
        "its section starts at 150, below the scrollport"
    );
}

#[test]
#[serial]
fn a_sticky_box_binds_to_an_overflow_hidden_ancestor() {
    let root = TestRoot::new();
    let offset = RwSignal::new(0.0);
    let boxed = header();
    let box_id = boxed.view_id();
    let hidden = Stack::new().children((gap(10.0), boxed)).style(|s| {
        s.flex_col()
            .size(100.0, 200.0)
            .flex_shrink(0.0_f32)
            .overflow_x(Overflow::Hidden)
            .overflow_y(Overflow::Hidden)
    });
    let content = Stack::new()
        .children((gap(20.0), hidden))
        .style(|s| s.flex_col().width(100.0).height(400.0));
    let mut harness = HeadlessHarness::new_with_size(root, scroller(content, offset), 300.0, 300.0);
    harness.rebuild();

    offset.set(50.0);
    harness.rebuild();
    assert_eq!(
        y(box_id),
        -20.0,
        "the hidden box never scrolls, so the box stays in its place"
    );
}
