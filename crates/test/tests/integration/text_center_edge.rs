//! Views centring text on a band of each line, in a font from the repo edited to leave its
//! capitals off centre.
//!
//! Fira Sans Medium declaring a cap height of 300 units: at 16 px the capitals' band reaches
//! 4.8 above the baseline, and on a 20 px line (baseline 15 below the line's top) it centres
//! 2.6 below the line box's centre.

use std::sync::Once;

use floem::kurbo::Rect;
use floem::paint::{PaintEntry, PaintRecord};
use floem::prelude::*;
use floem::style::Style;
use floem::text::{Attrs, AttrsList, FONT_CONTEXT, FamilyOwned, LineHeightValue, TextBoxEdge};
use floem::views::rich_text;
use floem_test::prelude::*;

const FIRA_SANS: &[u8] = include_bytes!("../../../../examples/webgpu/fonts/FiraSans-Medium.ttf");
const FAMILY: &str = "Fira Sans cap height 300";
const CAP_HEIGHT: f64 = 4.8;

fn register_font() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let mut font = FIRA_SANS.to_vec();
        let tables = u16::from_be_bytes([font[4], font[5]]) as usize;
        let record = (0..tables)
            .map(|i| 12 + 16 * i)
            .find(|&record| &font[record..record + 4] == b"OS/2")
            .expect("an OS/2 table");
        let os2 = u32::from_be_bytes(font[record + 8..record + 12].try_into().unwrap()) as usize;
        font[os2 + 88..os2 + 90].copy_from_slice(&300i16.to_be_bytes());
        FONT_CONTEXT.lock().collection.register_fonts(
            font.into(),
            Some(parley::fontique::FontInfoOverride {
                family_name: Some(FAMILY),
                ..Default::default()
            }),
        );
    });
}

fn low_cap(s: Style) -> Style {
    s.font_family(FAMILY.to_string())
        .font_size(16.0)
        .line_height(LineHeightValue::Pt(20.0))
        .padding(0.0)
}

/// The first baseline `view` draws.
fn first_baseline(record: &PaintRecord, view: ViewId) -> f64 {
    record
        .draws_of(view)
        .find_map(|entry| match entry {
            PaintEntry::Glyphs { glyphs, .. } => glyphs.first().map(|g| g.baseline.y),
            _ => None,
        })
        .expect("glyphs")
}

/// How far the capitals' centre sits below the centre of `content`, drawn on `baseline`.
fn capitals_off_centre(content: Rect, baseline: f64) -> f64 {
    (baseline - CAP_HEIGHT / 2.0) - (content.y0 + content.y1) / 2.0
}

/// A label in a 40 px row that centres its items, with `edge` set on the row: the label's
/// content box in the window and its first baseline.
fn label_in_a_row(edge: TextBoxEdge) -> (Rect, f64) {
    register_font();
    let root = TestRoot::new();
    let label = Label::new("Hello").style(low_cap);
    let id = label.view_id();
    let row = Stack::horizontal((label,))
        .style(move |s| s.height(40.0).items_center().text_center_edge(edge));
    let row_id = row.view_id();
    let view = Stack::vertical((row,)).style(|s| s.items_start().padding(10.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    let row_origin = harness.get_layout_rect(row_id).origin().to_vec2();
    (
        harness.get_content_rect(id) + row_origin,
        first_baseline(&harness.paint_record(), id),
    )
}

#[test]
fn a_rows_cap_centre_edge_centres_its_labels_capitals_and_keeps_their_size() {
    let (line_box, line_box_baseline) = label_in_a_row(TextBoxEdge::LineBox);
    let (cap, cap_baseline) = label_in_a_row(TextBoxEdge::Cap);
    assert_eq!(cap, line_box, "the label's content box");
    let off = capitals_off_centre(line_box, line_box_baseline);
    assert!(
        off >= 2.0,
        "under LineBox the capitals sit {off} below centre"
    );
    let off = capitals_off_centre(cap, cap_baseline);
    assert!(
        off.abs() <= 0.5,
        "under Cap the capitals sit {off} below the centre of {cap:?}"
    );
}

/// Two labels on a row spaced by a 32 px line height and no height of its own, with `edge` set
/// on the row: the row's box and the labels' baselines.
fn row_spaced_by_its_line_height(edge: TextBoxEdge) -> (Rect, Vec<f64>) {
    register_font();
    let root = TestRoot::new();
    let labels = [Label::new("One"), Label::new("Two")];
    let ids = labels.each_ref().map(|l| l.view_id());
    let row = Stack::horizontal(labels).style(move |s| {
        low_cap(s)
            .line_height(LineHeightValue::Pt(32.0))
            .text_center_edge(edge)
    });
    let row_id = row.view_id();
    let view = Stack::vertical((row,)).style(|s| s.items_start().padding(10.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    let record = harness.paint_record();
    (
        harness.get_layout_rect(row_id),
        ids.iter().map(|&id| first_baseline(&record, id)).collect(),
    )
}

#[test]
fn a_row_spaced_by_its_line_height_keeps_its_height_under_a_cap_centre_edge() {
    let (line_box, line_box_baselines) = row_spaced_by_its_line_height(TextBoxEdge::LineBox);
    let (cap, cap_baselines) = row_spaced_by_its_line_height(TextBoxEdge::Cap);
    assert_eq!(line_box.height(), 32.0, "the row's height under LineBox");
    assert_eq!(cap, line_box, "the row's box");
    for (cap, line_box) in cap_baselines.iter().zip(&line_box_baselines) {
        assert!(
            (cap - line_box).abs() >= 2.0,
            "the baselines {cap_baselines:?} under Cap, {line_box_baselines:?} under LineBox"
        );
    }
}

/// A text input holding "Hello" at its natural height, with `edge` set on its parent: its
/// content box and its first baseline.
fn text_input(edge: TextBoxEdge) -> (Rect, f64) {
    register_font();
    let root = TestRoot::new();
    let input = TextInput::new(RwSignal::new("Hello".to_string()))
        .style(|s| low_cap(s).border(0.0).width(100.0));
    let id = input.view_id();
    let view = Stack::vertical((input,))
        .style(move |s| s.items_start().padding(10.0).text_center_edge(edge));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    (
        harness.get_content_rect(id),
        first_baseline(&harness.paint_record(), id),
    )
}

#[test]
fn a_text_input_under_a_cap_centre_edge_keeps_its_height_and_centres_its_capitals() {
    let (line_box, _) = text_input(TextBoxEdge::LineBox);
    let (cap, baseline) = text_input(TextBoxEdge::Cap);
    assert_eq!(cap, line_box, "the input's content box");
    let off = capitals_off_centre(cap, baseline);
    assert!(
        off.abs() <= 0.5,
        "the capitals sit {off} below the centre of {cap:?}"
    );
}

#[test]
fn a_parents_cap_centre_edge_centres_its_rich_texts_capitals_and_keeps_its_size() {
    let rich_text_in = |edge: TextBoxEdge| {
        register_font();
        let root = TestRoot::new();
        let family = [FamilyOwned::Name(FAMILY.into())];
        let attrs = AttrsList::new(
            Attrs::new()
                .family(&family)
                .font_size(16.0)
                .line_height(LineHeightValue::Pt(20.0)),
        );
        let text = rich_text("Hello".to_string(), attrs.clone(), move || {
            ("Hello".to_string(), attrs.clone())
        });
        let id = text.view_id();
        let view = Stack::vertical((text,)).style(move |s| s.items_start().text_center_edge(edge));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
        harness.rebuild();
        (
            harness.get_content_rect(id),
            first_baseline(&harness.paint_record(), id),
        )
    };
    let (line_box, _) = rich_text_in(TextBoxEdge::LineBox);
    let (cap, baseline) = rich_text_in(TextBoxEdge::Cap);
    assert_eq!(cap, line_box, "the rich text's content box");
    let off = capitals_off_centre(cap, baseline);
    assert!(
        off.abs() <= 0.5,
        "the capitals sit {off} below the centre of {cap:?}"
    );
}
