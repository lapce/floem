//! Where text draws, in a font from the repo so positions hold on every OS.
//!
//! Fira Sans Medium: 1000 units per em, ascent 935, descent 265, line gap 0.

use std::sync::Once;

use floem::kurbo::{Point, Rect, Shape};
use floem::paint::{PaintEntry, PaintRecord, RecordedGlyph};
use floem::peniko::{Brush, Color};
use floem::prelude::*;
use floem::style::Style;
use floem::text::{
    Affinity, Alignment, Attrs, AttrsList, FONT_CONTEXT, FamilyOwned, LineHeightValue, TextLayout,
};
use floem_test::prelude::*;

const FIRA_SANS: &[u8] = include_bytes!("../../../../examples/webgpu/fonts/FiraSans-Medium.ttf");
const FAMILY: &str = "Fira Sans";
const FONT_SIZE: f32 = 16.0;
const LINE_HEIGHT: f32 = 20.0;
/// round(935 * 16 / 1000) = 15; round(265 * 16 / 1000) = 4; the 1 px leading of a 20 px line
/// splits 0 above and 1 below, so each baseline is 15 below its line's top.
const BASELINE: f64 = 15.0;

fn register_font() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        FONT_CONTEXT
            .lock()
            .collection
            .register_fonts(FIRA_SANS.to_vec().into(), None);
    });
}

fn fira(s: Style) -> Style {
    s.font_family(FAMILY.to_string())
        .font_size(FONT_SIZE)
        .line_height(LineHeightValue::Pt(LINE_HEIGHT))
        .padding(0.0)
}

/// `view`'s recorded glyphs, grouped by baseline in drawing order.
fn lines_of(record: &PaintRecord, view: ViewId) -> Vec<Vec<RecordedGlyph>> {
    let mut lines: Vec<Vec<RecordedGlyph>> = Vec::new();
    for entry in record.draws_of(view) {
        if let PaintEntry::Glyphs { glyphs, .. } = entry {
            for glyph in glyphs {
                match lines.last_mut() {
                    Some(line) if line[0].baseline.y == glyph.baseline.y => line.push(*glyph),
                    _ => lines.push(vec![*glyph]),
                }
            }
        }
    }
    lines
}

fn wrapped_label_lines(scale: f64) -> (Rect, Vec<Vec<RecordedGlyph>>) {
    register_font();
    let root = TestRoot::new();
    let label =
        Label::new("one two three four five six").style(|s| fira(s).text_wrap().width(70.0));
    let id = label.view_id();
    let view = Stack::vertical()
        .children((label,))
        .style(|s| s.items_start().padding(11.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.set_scale(scale);
    harness.rebuild();
    let lines = lines_of(&harness.paint_record(), id);
    (harness.content_rect_in_parent(id), lines)
}

#[test]
fn a_wrapped_labels_lines_draw_one_line_height_apart_from_its_content_top_left() {
    for scale in [1.0, 2.0] {
        let (content, lines) = wrapped_label_lines(scale);
        assert!(lines.len() >= 3, "at scale {scale}, {} lines", lines.len());
        for (n, line) in lines.iter().enumerate() {
            let expected_y = content.y0 + n as f64 * f64::from(LINE_HEIGHT) + BASELINE;
            assert_eq!(
                (line[0].baseline.x, line[0].baseline.y),
                (content.x0, expected_y),
                "at scale {scale}, line {n}'s first glyph"
            );
        }
    }
}

/// The advance of `text` laid out alone in the test font.
fn text_width(text: &str) -> f64 {
    register_font();
    let families = [FamilyOwned::Name(FAMILY.to_string())];
    let attrs = Attrs::new()
        .family(&families)
        .font_size(FONT_SIZE)
        .line_height(LineHeightValue::Pt(LINE_HEIGHT));
    TextLayout::new_with_text(text, AttrsList::new(attrs), None)
        .size()
        .width
}

fn first_glyph_x(align: Alignment) -> (f64, f64) {
    register_font();
    let root = TestRoot::new();
    let label = Label::new("one two").style(move |s| fira(s).width(200.0).text_align(align));
    let id = label.view_id();
    let view = Stack::vertical()
        .children((label,))
        .style(|s| s.items_start().padding(5.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 100.0);
    harness.rebuild();
    let lines = lines_of(&harness.paint_record(), id);
    assert_eq!(lines.len(), 1, "{align:?}: one line");
    (
        lines[0][0].baseline.x,
        harness.content_rect_in_parent(id).x0,
    )
}

#[test]
fn an_unwrapped_label_wider_than_its_text_aligns_it_in_its_width() {
    let width = text_width("one two");
    assert!(width > 20.0 && width < 150.0, "the text is {width} wide");
    let (centre, left) = first_glyph_x(Alignment::Center);
    assert!(
        (centre - (left + (200.0 - width) / 2.0)).abs() < 0.01,
        "centred text starts at {centre}, not {}",
        left + (200.0 - width) / 2.0
    );
    let (right, left) = first_glyph_x(Alignment::Right);
    assert!(
        (right - (left + 200.0 - width)).abs() < 0.01,
        "right-aligned text starts at {right}, not {}",
        left + 200.0 - width
    );
}

#[test]
fn an_empty_text_inputs_caret_is_its_font_size_high_centred_in_its_content_box() {
    register_font();
    const CARET: Color = Color::from_rgb8(0x12, 0x34, 0x56);
    let root = TestRoot::new();
    let input = TextInput::new_rw(RwSignal::new(String::new())).style(|s| {
        fira(s)
            .border(0.0)
            .width(100.0)
            .height(LINE_HEIGHT)
            .cursor_color(Brush::Solid(CARET))
    });
    let id = input.view_id();
    let view = Stack::vertical()
        .children((input,))
        .style(|s| s.items_start().padding(8.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);
    harness.rebuild();
    id.request_focus();
    harness.rebuild();
    let carets: Vec<Rect> = harness
        .paint_record()
        .draws_of(id)
        .filter_map(|entry| match entry {
            PaintEntry::Fill { path, brush, .. } if *brush == Brush::Solid(CARET) => {
                Some(path.bounding_box())
            }
            _ => None,
        })
        .collect();
    let content = harness.content_rect_in_parent(id);
    assert_eq!(carets.len(), 1, "one caret: {carets:?}");
    assert_eq!(
        (carets[0].y0 - content.y0, carets[0].height()),
        (2.0, f64::from(FONT_SIZE)),
        "the caret's top below the content top, and its height: an empty layout is the font \
         size high, centred in the 20 px content box"
    );
}

#[test]
fn a_hit_test_on_a_letter_with_a_combining_accent_lands_before_or_after_the_pair() {
    register_font();
    let families = [FamilyOwned::Name(FAMILY.to_string())];
    let attrs = Attrs::new().family(&families).font_size(FONT_SIZE);
    // "e" at byte 1, its combining acute accent at bytes 2 and 3.
    let text = "xe\u{301}y";
    let layout = TextLayout::new_with_text(text, AttrsList::new(attrs), None);
    let start = layout.cursor_point(1, Affinity::Downstream).x;
    let end = layout.cursor_point(4, Affinity::Downstream).x;
    assert!(end > start + 4.0, "the pair is drawn from {start} to {end}");
    let y = f64::from(FONT_SIZE) / 2.0;
    let mut x = start;
    while x <= end {
        let cursor = layout.hit_test(Point::new(x, y)).expect("a cursor");
        let index = layout.cursor_to_byte_index(&cursor);
        assert!(
            index == 1 || index == 4,
            "a hit at x {x} on the accented e lands at byte {index}"
        );
        x += 0.25;
    }
}

#[test]
fn empty_text_measures_zero_wide_and_one_line_tall() {
    register_font();
    let families = [FamilyOwned::Name(FAMILY.to_string())];
    let attrs = Attrs::new()
        .family(&families)
        .font_size(FONT_SIZE)
        .line_height(LineHeightValue::Pt(LINE_HEIGHT));
    let size = TextLayout::new_with_text("", AttrsList::new(attrs), None).size();
    assert_eq!(
        (size.width, size.height),
        (0.0, f64::from(LINE_HEIGHT)),
        "an empty layout's size"
    );

    let root = TestRoot::new();
    let label = Label::new("").style(fira);
    let id = label.view_id();
    let view = Stack::vertical()
        .children((label,))
        .style(|s| s.items_start());
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    let content = harness.content_rect_in_parent(id);
    // A label measures one pixel wider than its text.
    assert_eq!(
        (content.width(), content.height()),
        (1.0, f64::from(LINE_HEIGHT)),
        "an empty label's content size"
    );
}
