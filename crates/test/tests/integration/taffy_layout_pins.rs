//! Layouts of the flexbox, grid, absolute-position and aspect-ratio patterns that taffy
//! releases after 0.9 lay out differently, pinned as floem computes them.
//!
//! Each assert message names the pattern and the taffy change that moves it.

use floem::HasViewId;
use floem::kurbo::Rect;
use floem::style::{AlignItems, FlexWrap};
use floem::taffy::prelude::fr;
use floem::unit::LengthAuto;
use floem::views::dropdown::Dropdown;
use floem::views::{Img, Label, Svg, ToggleButton};
use floem_test::prelude::*;
use serial_test::serial;

/// Layout differences below this many pixels are rounding, not a moved layout.
const TOLERANCE: f64 = 0.5;

/// Asserts `id`'s layout rect, relative to its parent, is `(x, y, width, height)`.
fn assert_rect(harness: &HeadlessHarness, id: ViewId, expected: (f64, f64, f64, f64), what: &str) {
    let r = harness.layout_rect_in_parent(id);
    let actual = (r.x0, r.y0, r.width(), r.height());
    let close = |a: f64, b: f64| (a - b).abs() <= TOLERANCE;
    assert!(
        close(actual.0, expected.0)
            && close(actual.1, expected.1)
            && close(actual.2, expected.2)
            && close(actual.3, expected.3),
        "{what}: (x, y, width, height) is {actual:?}, pinned {expected:?}"
    );
}

/// The case at the top left of a 600x400 window, at its own size.
fn host(view: impl IntoView + 'static) -> impl IntoView {
    Stack::vertical()
        .children((view,))
        .style(|s| s.size_full().items_start())
}

fn rect(harness: &HeadlessHarness, id: ViewId) -> Rect {
    harness.layout_rect_in_parent(id)
}

/// A 4x2 red PNG.
const PNG_4X2: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 2, 8, 2, 0,
    0, 0, 240, 202, 234, 52, 0, 0, 0, 16, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 0, 71, 12,
    200, 28, 0, 111, 170, 7, 249, 128, 220, 0, 40, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

const SVG_40X20: &str =
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20" viewBox="0 0 40 20"></svg>"#;

#[test]
#[serial]
fn gap_with_an_auto_margin() {
    let root = TestRoot::new();
    let a = Empty::new().style(|s| s.size(50.0, 10.0));
    let b = Empty::new().style(|s| s.size(50.0, 10.0).margin_left(LengthAuto::Auto));
    let c = Empty::new().style(|s| s.size(50.0, 10.0));
    let (b_id, c_id) = (b.view_id(), c.view_id());
    let row = Stack::horizontal()
        .children((a, b, c))
        .style(|s| s.width(400.0).gap(20.0));
    let harness = HeadlessHarness::new_with_size(root, host(row), 600.0, 400.0);

    let why = "row with gap 20, middle child with an auto left margin; taffy 0.10 (#938) adds the gap beside auto margins";
    assert_rect(
        &harness,
        b_id,
        (280.0, 0.0, 50.0, 10.0),
        &format!("{why}: middle child"),
    );
    assert_rect(
        &harness,
        c_id,
        (350.0, 0.0, 50.0, 10.0),
        &format!("{why}: last child"),
    );
}

/// The inspector's tab bar: a gapped row whose two tabs take auto margins.
#[test]
#[serial]
fn tab_bar_with_auto_margins() {
    let root = TestRoot::new();
    let buttons = (
        Empty::new().style(|s| s.size(40.0, 20.0)),
        Empty::new().style(|s| s.size(40.0, 20.0)),
        Empty::new().style(|s| s.size(40.0, 20.0)),
    );
    let selected = Empty::new().style(|s| s.size(50.0, 20.0).margin_left(LengthAuto::Auto));
    let stats = Empty::new().style(|s| s.size(50.0, 20.0).margin_right(LengthAuto::Auto));
    let (selected_id, stats_id) = (selected.view_id(), stats.view_id());
    let bar = Stack::horizontal()
        .children((buttons.0, buttons.1, buttons.2, selected, stats))
        .style(|s| s.width(400.0).items_end().gap(10).padding_top(5));
    let harness = HeadlessHarness::new_with_size(root, host(bar), 600.0, 400.0);

    let why = "inspector tab bar shape, gap 10 with auto margins on two tabs; taffy 0.10 (#938) adds the gap beside auto margins";
    assert_rect(
        &harness,
        selected_id,
        (220.0, 5.0, 50.0, 20.0),
        &format!("{why}: first tab"),
    );
    assert_rect(
        &harness,
        stats_id,
        (280.0, 5.0, 50.0, 20.0),
        &format!("{why}: second tab"),
    );
}

#[test]
#[serial]
fn absolute_box_with_only_a_left_inset_shrinks_to_fit() {
    let root = TestRoot::new();
    let boxes = Stack::new()
        .children((0..10).map(|_| Empty::new().style(|s| s.size(50.0, 20.0))))
        .style(|s| s.absolute().inset_left(100.0).flex_wrap(FlexWrap::Wrap));
    let boxes_id = boxes.view_id();
    let parent = Stack::new()
        .children((boxes,))
        .style(|s| s.size(400.0, 300.0).padding(20.0));
    let harness = HeadlessHarness::new_with_size(root, host(parent), 600.0, 400.0);

    assert_rect(
        &harness,
        boxes_id,
        (100.0, 20.0, 300.0, 40.0),
        "absolute wrapping row with only a left inset of 100, in a 400-wide parent: \
         shrink-to-fit width; taffy 0.15 (#1234) leaves the inset out of the space it fits",
    );
}

#[test]
#[serial]
fn absolute_text_with_only_a_left_inset_stays_on_one_line() {
    let root = TestRoot::new();
    let text = "word ".repeat(60);
    let placed = Label::new(text.clone()).style(|s| s.absolute().inset_left(100.0).text_wrap());
    let alone = Label::new(text).style(|s| s.text_wrap());
    let (placed_id, alone_id) = (placed.view_id(), alone.view_id());
    let parent = Stack::new()
        .children((placed,))
        .style(|s| s.size(400.0, 300.0).padding(20.0));
    let page = Stack::vertical()
        .children((
            parent,
            Stack::horizontal()
                .children((alone,))
                .style(|s| s.width(10000.0)),
        ))
        .style(|s| s.items_start());
    let harness = HeadlessHarness::new_with_size(root, page, 600.0, 400.0);

    let (placed, alone) = (rect(&harness, placed_id), rect(&harness, alone_id));
    let why = "absolute wrapping text with only a left inset, in a 400-wide parent; a Label is an \
               auto-width flex node holding its text, so it takes the text's one-line width, while \
               taffy 0.15 (#1234) narrows the space only for content that wraps itself";
    assert!(
        (placed.width() - alone.width()).abs() <= TOLERANCE && placed.width() > 400.0,
        "{why}: width {} is the text's one-line width {}",
        placed.width(),
        alone.width()
    );
    assert!(
        (placed.height() - alone.height()).abs() <= TOLERANCE,
        "{why}: height {} is one line, {}",
        placed.height(),
        alone.height()
    );
}

#[test]
#[serial]
fn absolute_box_with_inset_zero_and_align_self_center() {
    let root = TestRoot::new();
    let abs = Empty::new().style(|s| {
        s.absolute()
            .inset(0.0)
            .size(100.0, 50.0)
            .align_self(AlignItems::CENTER)
    });
    let abs_id = abs.view_id();
    let parent = Stack::new()
        .children((abs,))
        .style(|s| s.size(400.0, 300.0));
    let harness = HeadlessHarness::new_with_size(root, host(parent), 600.0, 400.0);

    assert_rect(
        &harness,
        abs_id,
        (0.0, 125.0, 100.0, 50.0),
        "absolute 100x50 box with inset 0 and align_self center in a 400x300 parent; \
         taffy 0.15 (#1206) honours align_self for absolute boxes",
    );
}

#[test]
#[serial]
fn aspect_ratio_under_cross_axis_stretch() {
    let root = TestRoot::new();
    let in_row = Empty::new().style(|s| s.aspect_ratio(2.0_f32));
    let in_column = Empty::new().style(|s| s.aspect_ratio(2.0_f32));
    let (row_id, column_id) = (in_row.view_id(), in_column.view_id());
    let row = Stack::horizontal()
        .children((in_row,))
        .style(|s| s.height(100.0));
    let column = Stack::vertical()
        .children((in_column,))
        .style(|s| s.width(300.0));
    let page = Stack::vertical()
        .children((row, column))
        .style(|s| s.items_start());
    let harness = HeadlessHarness::new_with_size(root, page, 600.0, 400.0);

    let why = "aspect ratio 2 with no size, stretched on the cross axis; \
               taffy 0.13 (#989) and 0.14 (#1155) carry the stretched size through the ratio";
    assert_rect(
        &harness,
        row_id,
        (0.0, 0.0, 200.0, 100.0),
        &format!("{why}: in a 100-high row"),
    );
    assert_rect(
        &harness,
        column_id,
        (0.0, 0.0, 300.0, 150.0),
        &format!("{why}: in a 300-wide column"),
    );
}

#[test]
#[serial]
fn grid_item_with_a_full_width_child() {
    let root = TestRoot::new();
    let child = Empty::new().style(|s| s.width_full().height(20.0));
    let child_id = child.view_id();
    let first = Stack::new().children((child,));
    let first_id = first.view_id();
    let second = Empty::new().style(|s| s.width_full().height(20.0));
    let second_id = second.view_id();
    let grid = Stack::new().children((first, second)).style(|s| {
        s.grid()
            .grid_template_columns([fr(1.0_f32), fr(1.0_f32)])
            .width(400.0)
            .gap(10.0)
    });
    let harness = HeadlessHarness::new_with_size(root, host(grid), 600.0, 400.0);

    let why = "grid of two 1fr columns, 400 wide with gap 10; \
               taffy 0.11 (#960) resolves percentages against the grid area";
    assert_rect(
        &harness,
        first_id,
        (0.0, 0.0, 195.0, 20.0),
        &format!("{why}: first item, holding a full-width child"),
    );
    assert_rect(
        &harness,
        child_id,
        (0.0, 0.0, 195.0, 20.0),
        &format!("{why}: the full-width child"),
    );
    assert_rect(
        &harness,
        second_id,
        (205.0, 0.0, 195.0, 20.0),
        &format!("{why}: full-width second item"),
    );
}

#[test]
#[serial]
fn full_width_child_in_an_auto_width_item_leaves_its_text_on_one_line() {
    let root = TestRoot::new();
    let text = "one two three four five six";
    let full = Empty::new().style(|s| s.width_full().height(10.0));
    let label = Label::new(text).style(|s| s.text_wrap());
    let alone = Label::new(text).style(|s| s.text_wrap());
    let (label_id, alone_id) = (label.view_id(), alone.view_id());
    let item = Stack::vertical().children((full, label));
    let item_id = item.view_id();
    let page = Stack::vertical()
        .children((Stack::horizontal().children((item,)), alone))
        .style(|s| s.items_start());
    let harness = HeadlessHarness::new_with_size(root, page, 600.0, 400.0);

    let (item, label, alone) = (
        rect(&harness, item_id),
        rect(&harness, label_id),
        rect(&harness, alone_id),
    );
    let why = "auto-width flex item holding a full-width child and wrapping text; \
               taffy 0.14 (#1003, #1123) and 0.16.1 (#1437) change percentage widths in flex items";
    assert!(
        (item.width() - alone.width()).abs() <= TOLERANCE,
        "{why}: item width {} is the text's one-line width {}",
        item.width(),
        alone.width()
    );
    assert!(
        (label.height() - alone.height()).abs() <= TOLERANCE,
        "{why}: text height {} is one line, {}",
        label.height(),
        alone.height()
    );
}

#[test]
#[serial]
fn full_height_child_in_a_content_sized_absolute_box() {
    let root = TestRoot::new();
    let full = Empty::new().style(|s| s.height_full().width(10.0));
    let full_id = full.view_id();
    let tall = Empty::new().style(|s| s.size(10.0, 40.0));
    let abs = Stack::vertical()
        .children((full, tall))
        .style(|s| s.absolute().inset_left(10.0).inset_top(10.0));
    let abs_id = abs.view_id();
    let parent = Stack::new()
        .children((abs,))
        .style(|s| s.size(400.0, 300.0));
    let harness = HeadlessHarness::new_with_size(root, host(parent), 600.0, 400.0);

    let why = "content-sized absolute column holding a full-height child and a 40-high child; \
               taffy 0.16.1 (#1439) stops resolving percentage heights against a content-measured height";
    assert_rect(
        &harness,
        abs_id,
        (10.0, 10.0, 10.0, 40.0),
        &format!("{why}: the absolute box"),
    );
    assert_rect(
        &harness,
        full_id,
        (0.0, 0.0, 10.0, 0.0),
        &format!("{why}: the full-height child"),
    );
}

fn auto_height_row(items_center: bool, full_child_height: f64) {
    let root = TestRoot::new();
    let full = Empty::new().style(|s| s.height_full().width(10.0));
    let full_id = full.view_id();
    let tall = Stack::vertical()
        .children((full,))
        .style(|s| s.width(10.0).min_height(40.0));
    let tall_id = tall.view_id();
    let short = Empty::new().style(|s| s.size(10.0, 20.0));
    let row = Stack::horizontal()
        .children((tall, short))
        .style(move |s| s.apply_if(items_center, |s| s.items_center()));
    let row_id = row.view_id();
    let harness = HeadlessHarness::new_with_size(root, host(row), 600.0, 400.0);

    let why = format!(
        "auto-height row (items_center: {items_center}) holding a 40-high item whose child is full height, \
         beside a 20-high item; taffy 0.14 (#1003, #1123) treats a non-stretched item's content-based height as indefinite, so a percentage height inside it falls back to auto"
    );
    assert_rect(
        &harness,
        row_id,
        (0.0, 0.0, 20.0, 40.0),
        &format!("{why}: the row"),
    );
    assert_rect(
        &harness,
        tall_id,
        (0.0, 0.0, 10.0, 40.0),
        &format!("{why}: the tall item"),
    );
    assert_rect(
        &harness,
        full_id,
        (0.0, 0.0, 10.0, full_child_height),
        &format!("{why}: the full-height child"),
    );
}

#[test]
#[serial]
fn full_height_child_in_a_centred_auto_height_row() {
    auto_height_row(true, 0.0);
}

#[test]
#[serial]
fn full_height_child_in_a_stretched_auto_height_row() {
    auto_height_row(false, 40.0);
}

#[test]
#[serial]
fn toggle_button_in_the_default_theme() {
    let root = TestRoot::new();
    let toggle = ToggleButton::new(|| false);
    let toggle_id = toggle.view_id();
    let harness = HeadlessHarness::new_with_size(
        root,
        host(Stack::horizontal().children((toggle,))),
        600.0,
        400.0,
    );

    assert_rect(
        &harness,
        toggle_id,
        (0.0, 0.0, 49.0, 24.5),
        "default-theme toggle button, 1.75em high with aspect ratio 2; \
         taffy 0.13 (#989) and 0.14 (#1155) change aspect ratio sizing",
    );
}

#[test]
#[serial]
fn svg_and_img_keep_their_aspect_ratio() {
    let root = TestRoot::new();
    let svg_in_row = Svg::new(SVG_40X20);
    let img_in_row = Img::new(|| PNG_4X2.to_vec());
    let svg_in_column = Svg::new(SVG_40X20);
    let img_in_column = Img::new(|| PNG_4X2.to_vec());
    let ids = [
        svg_in_row.view_id(),
        img_in_row.view_id(),
        svg_in_column.view_id(),
        img_in_column.view_id(),
    ];
    let row = Stack::horizontal()
        .children((svg_in_row, img_in_row))
        .style(|s| s.height(100.0));
    let column = Stack::vertical()
        .children((svg_in_column, img_in_column))
        .style(|s| s.width(300.0));
    let page = Stack::vertical()
        .children((row, column))
        .style(|s| s.items_start());
    let harness = HeadlessHarness::new_with_size(root, page, 600.0, 400.0);

    let why = "2:1 image stretched on the cross axis; \
               taffy 0.13 (#989) and 0.14 (#1155) change aspect ratio sizing";
    assert_rect(
        &harness,
        ids[0],
        (0.0, 0.0, 200.0, 100.0),
        &format!("{why}: Svg in a 100-high row"),
    );
    assert_rect(
        &harness,
        ids[1],
        (200.0, 0.0, 200.0, 100.0),
        &format!("{why}: Img in a 100-high row"),
    );
    assert_rect(
        &harness,
        ids[2],
        (0.0, 0.0, 300.0, 150.0),
        &format!("{why}: Svg in a 300-wide column"),
    );
    assert_rect(
        &harness,
        ids[3],
        (0.0, 150.0, 300.0, 150.0),
        &format!("{why}: Img in a 300-wide column"),
    );
}

#[test]
#[serial]
fn dropdown_list_takes_the_trigger_width() {
    let root = TestRoot::new();
    let dropdown = Dropdown::new(|| "a".to_string(), vec!["a".to_string(), "b".to_string()])
        .show_list(|| true)
        .style(|s| s.width(200.0));
    let mut harness = HeadlessHarness::new_with_size(root, host(dropdown), 600.0, 400.0);
    harness.rebuild();
    harness.process_update_no_paint();

    let overlays = harness.root_id().children();
    let list = *overlays.last().expect("the open list's overlay");
    let list = rect(&harness, list);
    let why = "open dropdown list: absolute with left and top insets and the trigger's width as its \
               min width; taffy 0.15 (#1234) changes the space an absolute box shrinks to fit";
    assert_eq!(
        overlays.len(),
        2,
        "{why}: the window content and the list overlay"
    );
    // The trigger is at the window's left edge, so the list is kept 5 from it.
    assert!(
        (list.x0 - 5.0).abs() <= TOLERANCE && (list.width() - 200.0).abs() <= TOLERANCE,
        "{why}: (x, width) is ({}, {}), pinned (5, 200)",
        list.x0,
        list.width()
    );
}
