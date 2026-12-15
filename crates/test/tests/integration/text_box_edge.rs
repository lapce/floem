//! Views laying out text trimmed to its cap height, in a font from the repo.
//!
//! Fira Sans Medium at 16 px on a 20 px line: baseline 15 below the line's top, cap height
//! 11.056, ascent 15 and descent 4 rounded.

use std::sync::Once;

use floem::kurbo::{Rect, Shape};
use floem::paint::{PaintEntry, PaintRecord};
use floem::peniko::{Brush, Color};
use floem::prelude::*;
use floem::style::Style;
use floem::text::{Attrs, AttrsList, FONT_CONTEXT, FamilyOwned, LineHeightValue, TextBoxEdge};
use floem::views::{RichText, TextEditor};
use floem_test::prelude::*;

const FIRA_SANS: &[u8] = include_bytes!("../../../../examples/webgpu/fonts/FiraSans-Medium.ttf");
/// The cap height of Fira Sans declaring 400 units, at 16 px. Fira's own capitals already
/// centre in its line box; with this cap height, a line box centred in a taller box leaves the
/// cap top 3.6 further from the box's top than the baseline from its bottom.
const LOW_CAP_HEIGHT: f64 = 6.4;
const LOW_CAP_FAMILY: &str = "Fira Sans cap height 400";

fn register_font() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let mut font_cx = FONT_CONTEXT.lock();
        font_cx
            .collection
            .register_fonts(FIRA_SANS.to_vec().into(), None);
        let mut low_cap = FIRA_SANS.to_vec();
        let tables = u16::from_be_bytes([low_cap[4], low_cap[5]]) as usize;
        let record = (0..tables)
            .map(|i| 12 + 16 * i)
            .find(|&record| &low_cap[record..record + 4] == b"OS/2")
            .expect("an OS/2 table");
        let os2 = u32::from_be_bytes(low_cap[record + 8..record + 12].try_into().unwrap()) as usize;
        low_cap[os2 + 88..os2 + 90].copy_from_slice(&400i16.to_be_bytes());
        font_cx.collection.register_fonts(
            low_cap.into(),
            Some(parley::fontique::FontInfoOverride {
                family_name: Some(LOW_CAP_FAMILY),
                ..Default::default()
            }),
        );
    });
}

fn low_cap(s: Style) -> Style {
    fira(s).font_family(LOW_CAP_FAMILY.to_string())
}

/// How much further the cap top sits from `content`'s top than the baseline from its bottom.
fn off_centre(content: Rect, baseline: f64) -> f64 {
    (baseline - LOW_CAP_HEIGHT - content.y0) - (content.y1 - baseline)
}

fn fira(s: Style) -> Style {
    s.font_family("Fira Sans".to_string())
        .font_size(16.0)
        .line_height(LineHeightValue::Pt(20.0))
        .padding(0.0)
}

/// The baseline of each line `view` draws, top to bottom.
fn baselines(record: &PaintRecord, view: Option<ViewId>) -> Vec<f64> {
    let mut ys: Vec<f64> = Vec::new();
    for entry in record.entries() {
        if view.is_some() && entry.view() != view {
            continue;
        }
        if let PaintEntry::Glyphs { glyphs, .. } = entry {
            for glyph in glyphs {
                if !ys.contains(&glyph.baseline.y) {
                    ys.push(glyph.baseline.y);
                }
            }
        }
    }
    ys
}

/// A label centred in a 100 by 60 box, trimmed to `edge`: its content box and baseline.
fn centred_label(edge: TextBoxEdge) -> (Rect, f64) {
    register_font();
    let root = TestRoot::new();
    let label = Label::new("Hello").style(move |s| {
        low_cap(s)
            .text_box_edge(edge)
            .size(100.0, 60.0)
            .items_center()
    });
    let id = label.view_id();
    let view = Stack::vertical()
        .children((label,))
        .style(|s| s.items_start().padding(10.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    (
        harness.get_content_rect(id),
        baselines(&harness.paint_record(), Some(id))[0],
    )
}

#[test]
fn a_cap_trimmed_label_centred_in_a_taller_box_centres_its_capitals() {
    let (content, baseline) = centred_label(TextBoxEdge::LineBox);
    let off = off_centre(content, baseline);
    assert!(
        off >= 3.0,
        "untrimmed, the capitals sit off centre by {off}"
    );
    let (content, baseline) = centred_label(TextBoxEdge::Cap);
    let off = off_centre(content, baseline);
    assert!(
        off.abs() <= 1.0,
        "trimmed, the capitals sit off centre by {off}"
    );
}

/// A focused text input holding "Hello", sized by `style`: its view, its natural or set size,
/// the baseline it draws and its caret.
fn text_input(edge: TextBoxEdge, height: Option<f64>) -> (Rect, f64, Rect) {
    register_font();
    const CARET: Color = Color::from_rgb8(0x12, 0x34, 0x56);
    let root = TestRoot::new();
    let input = TextInput::new(RwSignal::new("Hello".to_string())).style(move |s| {
        let s = low_cap(s)
            .border(0.0)
            .width(100.0)
            .text_box_edge(edge)
            .cursor_color(Brush::Solid(CARET));
        match height {
            Some(h) => s.height(h),
            None => s,
        }
    });
    let id = input.view_id();
    let view = Stack::vertical()
        .children((input,))
        .style(|s| s.items_start().padding(10.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    id.request_focus();
    harness.rebuild();
    let record = harness.paint_record();
    let caret = record
        .draws_of(id)
        .find_map(|entry| match entry {
            PaintEntry::Fill { path, brush, .. } if *brush == Brush::Solid(CARET) => {
                Some(path.bounding_box())
            }
            _ => None,
        })
        .expect("a caret");
    (
        harness.get_content_rect(id),
        baselines(&record, Some(id))[0],
        caret,
    )
}

#[test]
fn a_cap_trimmed_text_input_centres_its_capitals_and_keeps_its_height_and_caret() {
    let (content, baseline, _) = text_input(TextBoxEdge::LineBox, Some(60.0));
    let off = off_centre(content, baseline);
    assert!(
        off >= 3.0,
        "untrimmed, the capitals sit off centre by {off}"
    );
    let (content, baseline, caret) = text_input(TextBoxEdge::Cap, Some(60.0));
    let off = off_centre(content, baseline);
    assert!(
        off.abs() <= 1.0,
        "trimmed, the capitals sit off centre by {off}"
    );

    let (natural, _, _) = text_input(TextBoxEdge::Cap, None);
    let (natural_line_box, _, _) = text_input(TextBoxEdge::LineBox, None);
    assert_eq!(
        natural.height(),
        natural_line_box.height(),
        "natural height"
    );

    let (_, line_box_baseline, line_box_caret) = text_input(TextBoxEdge::LineBox, Some(60.0));
    assert_eq!(
        (caret.y0 - baseline, caret.y1 - baseline),
        (
            line_box_caret.y0 - line_box_baseline,
            line_box_caret.y1 - line_box_baseline
        ),
        "the caret about the baseline"
    );
}

fn label_height(parent: TextBoxEdge, child: Option<TextBoxEdge>) -> f64 {
    register_font();
    let root = TestRoot::new();
    let label = Label::new("Hello").style(move |s| match child {
        Some(edge) => s.text_box_edge(edge),
        None => s,
    });
    let id = label.view_id();
    let view = Stack::vertical()
        .children((label,))
        .style(move |s| fira(s).items_start().text_box_edge(parent));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    harness.get_content_rect(id).height()
}

#[test]
fn a_parents_text_box_edge_trims_its_labels_unless_they_opt_out() {
    assert_eq!(label_height(TextBoxEdge::LineBox, None), 20.0, "untrimmed");
    // 15 - round(15 - 11.056) = 11.
    assert_eq!(label_height(TextBoxEdge::Cap, None), 11.0, "inherited");
    assert_eq!(
        label_height(TextBoxEdge::Cap, Some(TextBoxEdge::LineBox)),
        20.0,
        "opted out"
    );
}

#[test]
fn a_parents_text_box_edge_trims_its_rich_text() {
    let rich_text_height = |edge: TextBoxEdge| {
        register_font();
        let root = TestRoot::new();
        let family = [FamilyOwned::Name("Fira Sans".into())];
        let attrs = AttrsList::new(
            Attrs::new()
                .family(&family)
                .font_size(16.0)
                .line_height(LineHeightValue::Pt(20.0)),
        );
        let text = RichText::new("Hello".to_string(), attrs.clone(), move || {
            ("Hello".to_string(), attrs.clone())
        });
        let id = text.view_id();
        let view = Stack::vertical()
            .children((text,))
            .style(move |s| s.items_start().text_box_edge(edge));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
        harness.rebuild();
        harness.get_content_rect(id).height()
    };
    assert_eq!(rich_text_height(TextBoxEdge::LineBox), 20.0, "untrimmed");
    assert_eq!(rich_text_height(TextBoxEdge::Cap), 11.0, "inherited");
}

#[test]
fn the_editor_keeps_its_line_grid_under_a_cap_trimmed_root() {
    register_font();
    let editor_baselines = |edge: TextBoxEdge| {
        let root = TestRoot::new();
        let editor = TextEditor::new("one\ntwo\nthree").style(|s| s.size(200.0, 100.0));
        let view = Stack::new()
            .children((editor,))
            .style(move |s| fira(s).text_box_edge(edge));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);
        harness.rebuild();
        baselines(&harness.paint_record(), None)
    };
    let line_box = editor_baselines(TextBoxEdge::LineBox);
    assert!(line_box.len() >= 3, "lines {line_box:?}");
    assert_eq!(editor_baselines(TextBoxEdge::Cap), line_box);
}

#[test]
fn a_text_box_edge_changed_after_layout_resizes_labels_and_rich_text() {
    register_font();
    let edge = RwSignal::new(TextBoxEdge::LineBox);
    let root = TestRoot::new();
    let label = Label::new("Hello");
    let label_id = label.view_id();
    let family = [FamilyOwned::Name("Fira Sans".into())];
    let attrs = AttrsList::new(
        Attrs::new()
            .family(&family)
            .font_size(16.0)
            .line_height(LineHeightValue::Pt(20.0)),
    );
    let text = RichText::new("Hello".to_string(), attrs.clone(), move || {
        ("Hello".to_string(), attrs.clone())
    });
    let text_id = text.view_id();
    let view = Stack::vertical()
        .children((label, text))
        .style(move |s| fira(s).items_start().text_box_edge(edge.get()));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    let mut heights = Vec::new();
    for next in [TextBoxEdge::Cap, TextBoxEdge::LineBox] {
        heights.push((
            harness.get_content_rect(label_id).height(),
            harness.get_content_rect(text_id).height(),
        ));
        edge.set(next);
        harness.rebuild();
    }
    heights.push((
        harness.get_content_rect(label_id).height(),
        harness.get_content_rect(text_id).height(),
    ));
    assert_eq!(
        heights,
        [(20.0, 20.0), (11.0, 11.0), (20.0, 20.0)],
        "label and rich text heights at LineBox, then Cap, then LineBox"
    );
}
