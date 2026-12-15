//! Which font text with no family set draws in.
//!
//! These remap fontique's generic families in the process-wide `FONT_CONTEXT` (`system-ui` to
//! Fira Sans, `sans-serif` to DejaVu Serif), so they run in their own test binary.

use std::sync::Once;

use floem::paint::{PaintEntry, PaintRecord, RecordedGlyph};
use floem::prelude::*;
use floem::text::FONT_CONTEXT;
use floem::views::TextEditor;
use floem_test::prelude::*;
use parley::fontique::GenericFamily;

const FIRA_SANS: &[u8] = include_bytes!("../../../examples/webgpu/fonts/FiraSans-Medium.ttf");
const DEJAVU_SERIF: &[u8] = include_bytes!("../../../examples/webgpu/fonts/DejaVuSerif.ttf");

fn remap_generics() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let mut font_cx = FONT_CONTEXT.lock();
        let fira = font_cx
            .collection
            .register_fonts(FIRA_SANS.to_vec().into(), None)[0]
            .0;
        let dejavu = font_cx
            .collection
            .register_fonts(DEJAVU_SERIF.to_vec().into(), None)[0]
            .0;
        font_cx
            .collection
            .set_generic_families(GenericFamily::SystemUi, [fira].into_iter());
        font_cx
            .collection
            .set_generic_families(GenericFamily::SansSerif, [dejavu].into_iter());
    });
}

/// Each glyph's id and its offset from the first glyph's baseline point.
type Shape = Vec<(u32, f64, f64)>;

fn shape_of(glyphs: &[RecordedGlyph]) -> Shape {
    let first = glyphs.first().expect("glyphs").baseline;
    glyphs
        .iter()
        .map(|g| (g.id, g.baseline.x - first.x, g.baseline.y - first.y))
        .collect()
}

fn glyphs_in(record: &PaintRecord, view: Option<ViewId>) -> Vec<RecordedGlyph> {
    record
        .entries()
        .iter()
        .filter(|entry| view.is_none() || entry.view() == view)
        .flat_map(|entry| match entry {
            PaintEntry::Glyphs { glyphs, .. } => glyphs.clone(),
            _ => Vec::new(),
        })
        .collect()
}

/// The glyphs a "Hio" label draws with `family` set, or with none.
fn label_shape(family: Option<&'static str>) -> Shape {
    remap_generics();
    let root = TestRoot::new();
    let label = Label::new("Hio").style(move |s| {
        let s = s.font_size(20.0);
        match family {
            Some(family) => s.font_family(family.to_string()),
            None => s,
        }
    });
    let id = label.view_id();
    let mut harness =
        HeadlessHarness::new_with_size(root, Stack::new().children((label,)), 200.0, 100.0);
    harness.rebuild();
    shape_of(&glyphs_in(&harness.paint_record(), Some(id)))
}

#[test]
fn a_label_with_no_family_draws_in_the_system_ui_font() {
    let unset = label_shape(None);
    assert_eq!(unset, label_shape(Some("Fira Sans")), "the system-ui font");
    assert_ne!(
        unset,
        label_shape(Some("DejaVu Serif")),
        "not the sans-serif font"
    );
}

#[test]
fn a_label_with_an_empty_family_list_draws_in_the_system_ui_font() {
    assert_eq!(label_shape(Some("")), label_shape(Some("Fira Sans")));
}

#[test]
fn a_label_set_to_the_quoted_keyword_does_not_draw_in_the_system_ui_font() {
    assert_ne!(
        label_shape(Some("'system-ui'")),
        label_shape(Some("Fira Sans"))
    );
}

#[test]
fn a_label_with_a_family_set_draws_in_it() {
    let dejavu = label_shape(Some("DejaVu Serif"));
    assert_ne!(dejavu, label_shape(Some("Fira Sans")));
    assert_eq!(dejavu, label_shape(Some("DejaVu Serif, Fira Sans")));
}

#[test]
fn the_editor_with_no_family_draws_in_the_sans_serif_font() {
    remap_generics();
    let root = TestRoot::new();
    let editor = TextEditor::new("Hio").style(|s| s.size(200.0, 100.0));
    let mut harness =
        HeadlessHarness::new_with_size(root, Stack::new().children((editor,)), 200.0, 100.0);
    harness.rebuild();
    let drawn = glyphs_in(&harness.paint_record(), None);
    let ids: Vec<u32> = drawn.iter().map(|g| g.id).collect();
    let expect = |family| -> Vec<u32> {
        label_shape(Some(family))
            .iter()
            .map(|(id, _, _)| *id)
            .collect()
    };
    // The gutter's line number "1" draws first.
    assert!(
        ids.ends_with(&expect("DejaVu Serif")),
        "the text draws in sans-serif's glyphs: {ids:?}"
    );
    assert!(
        !ids.ends_with(&expect("Fira Sans")),
        "not system-ui's: {ids:?}"
    );
}
