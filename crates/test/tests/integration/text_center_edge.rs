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
use floem::view::AnyView;
use floem::views::editor::text::SimpleStyling;
use floem::views::{RichText, TextEditor};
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

#[derive(Clone, Copy, Debug)]
enum Kind {
    Label,
    RichText,
    TextInput,
    Placeholder,
}

/// "Hello" in the low-cap font as a view of `kind`; as a placeholder, in an empty text input.
fn hello(kind: Kind) -> (AnyView, ViewId) {
    let view = match kind {
        Kind::Label => Label::new("Hello").style(low_cap).into_any(),
        Kind::RichText => {
            let family = [FamilyOwned::Name(FAMILY.into())];
            let attrs = AttrsList::new(
                Attrs::new()
                    .family(&family)
                    .font_size(16.0)
                    .line_height(LineHeightValue::Pt(20.0)),
            );
            RichText::new("Hello".to_string(), attrs.clone(), move || {
                ("Hello".to_string(), attrs.clone())
            })
            .into_any()
        }
        Kind::TextInput => TextInput::new(RwSignal::new("Hello".to_string()))
            .style(|s| low_cap(s).border(0.0).width(100.0))
            .into_any(),
        Kind::Placeholder => TextInput::new(RwSignal::new(String::new()))
            .placeholder("Hello")
            .style(|s| low_cap(s).border(0.0).width(100.0))
            .into_any(),
    };
    let id = view.view_id();
    (view, id)
}

/// A view of `kind` in a 40 px row that centres its items, with `edge` set on the row: the
/// view's content box in the window and its first baseline.
fn in_a_row(kind: Kind, edge: TextBoxEdge) -> (Rect, f64) {
    register_font();
    let root = TestRoot::new();
    let (view, id) = hello(kind);
    let row = Stack::horizontal()
        .children((view,))
        .style(move |s| s.height(40.0).items_center().text_center_edge(edge));
    let row_id = row.view_id();
    let view = Stack::vertical()
        .children((row,))
        .style(|s| s.items_start().padding(10.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    let row_origin = harness.get_layout_rect(row_id).origin().to_vec2();
    (
        harness.get_content_rect(id) + row_origin,
        first_baseline(&harness.paint_record(), id),
    )
}

#[test]
fn a_rows_cap_centre_edge_centres_its_texts_capitals_and_keeps_their_size() {
    for kind in [
        Kind::Label,
        Kind::RichText,
        Kind::TextInput,
        Kind::Placeholder,
    ] {
        let (line_box, line_box_baseline) = in_a_row(kind, TextBoxEdge::LineBox);
        let (cap, cap_baseline) = in_a_row(kind, TextBoxEdge::Cap);
        assert_eq!(cap, line_box, "{kind:?}: the content box");
        let off = capitals_off_centre(line_box, line_box_baseline);
        assert!(
            off >= 2.0,
            "{kind:?}: under LineBox the capitals sit {off} below centre"
        );
        let off = capitals_off_centre(cap, cap_baseline);
        assert!(
            off.abs() <= 0.5,
            "{kind:?}: under Cap the capitals sit {off} below the centre of {cap:?}"
        );
    }
}

/// Two labels on a row spaced by a 32 px line height and no height of its own, with `edge` set
/// on the row: the row's box and the labels' baselines.
fn row_spaced_by_its_line_height(edge: TextBoxEdge) -> (Rect, Vec<f64>) {
    register_font();
    let root = TestRoot::new();
    let labels = [Label::new("One"), Label::new("Two")];
    let ids = labels.each_ref().map(|l| l.view_id());
    let row = Stack::horizontal().children(labels).style(move |s| {
        low_cap(s)
            .line_height(LineHeightValue::Pt(32.0))
            .text_center_edge(edge)
    });
    let row_id = row.view_id();
    let view = Stack::vertical()
        .children((row,))
        .style(|s| s.items_start().padding(10.0));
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

#[test]
fn a_centre_edge_changed_on_mounted_views_moves_their_glyphs_on_the_next_paint() {
    register_font();
    let edge = RwSignal::new(TextBoxEdge::LineBox);
    let root = TestRoot::new();
    let (label, label_id) = hello(Kind::Label);
    let (text, text_id) = hello(Kind::RichText);
    let view = Stack::vertical()
        .children((label, text))
        .style(move |s| s.items_start().text_center_edge(edge.get()));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    let mut drawn = Vec::new();
    for next in [TextBoxEdge::Cap, TextBoxEdge::LineBox] {
        let record = harness.paint_record();
        drawn.push([label_id, text_id].map(|id| first_baseline(&record, id)));
        edge.set(next);
        harness.rebuild();
    }
    let record = harness.paint_record();
    drawn.push([label_id, text_id].map(|id| first_baseline(&record, id)));
    for (view, n) in [("label", 0), ("rich text", 1)] {
        let [line_box, cap, back] = [drawn[0][n], drawn[1][n], drawn[2][n]];
        assert!(
            (cap - line_box).abs() >= 2.0 && back == line_box,
            "{view}: baselines {line_box} at LineBox, then {cap} at Cap, then {back}"
        );
    }
}

#[test]
fn the_editor_draws_its_lines_where_it_did_under_a_cap_centre_edge_root() {
    register_font();
    let editor_baselines = |edge: TextBoxEdge| {
        let root = TestRoot::new();
        let styling = SimpleStyling::builder()
            .font_family(vec![FamilyOwned::Name(FAMILY.to_string())])
            .font_size(16)
            .line_height(20.0)
            .build();
        let editor = TextEditor::new("One\nTwo\nThree")
            .styling(styling)
            .style(|s| s.size(200.0, 100.0));
        let editor_id = editor.view_id();
        let view = Stack::new()
            .children((editor,))
            .style(move |s| low_cap(s).text_center_edge(edge));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);
        harness.rebuild();
        let top = harness.get_layout_rect(editor_id).y0;
        let mut ys: Vec<f64> = Vec::new();
        for entry in harness.paint_record().entries() {
            if let PaintEntry::Glyphs { glyphs, .. } = entry {
                for glyph in glyphs {
                    if !ys.contains(&(glyph.baseline.y - top)) {
                        ys.push(glyph.baseline.y - top);
                    }
                }
            }
        }
        ys
    };
    // 20 px lines with their baselines 15 below each line's top.
    let line_box = [15.0, 35.0, 55.0];
    assert_eq!(editor_baselines(TextBoxEdge::LineBox), line_box);
    assert_eq!(editor_baselines(TextBoxEdge::Cap), line_box);
}
