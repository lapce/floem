//! A frame's record: each view's paint steps and draws, in paint order, in window coordinates.

use floem::Renderer as _;
use floem::context::PaintCx;
use floem::kurbo::{Affine, PathEl, Point, Rect, Shape};
use floem::paint::{PaintEntry, PaintRecord};
use floem::peniko::{Brush, Color, Mix};
use floem::prelude::*;
use floem::taffy::Overflow;
use floem::text::{Affinity, Attrs, AttrsList, LineHeightValue, TextLayout};
use floem_test::prelude::*;
use image::codecs::png::PngEncoder;
use image::{ColorType, ImageEncoder, RgbaImage};
use std::io::Cursor;

const RED: Color = Color::from_rgb8(0xcc, 0x00, 0x00);
const GREEN: Color = Color::from_rgb8(0x00, 0xaa, 0x00);
const BLUE: Color = Color::from_rgb8(0x00, 0x00, 0xcc);
const GREY: Color = Color::from_rgb8(0x88, 0x88, 0x88);

fn solid(brush: &Brush) -> Option<Color> {
    match brush {
        Brush::Solid(color) => Some(*color),
        _ => None,
    }
}

/// The kind of each of `view`'s draws, with the colour of those that have one.
fn kinds(record: &PaintRecord, view: ViewId) -> Vec<(&'static str, Option<Color>)> {
    record
        .draws_of(view)
        .map(|entry| match entry {
            PaintEntry::Fill { brush, .. } => ("fill", solid(brush)),
            PaintEntry::Stroke { brush, .. } => ("stroke", solid(brush)),
            PaintEntry::Glyphs { brush, .. } => ("glyphs", solid(brush)),
            PaintEntry::Svg { .. } => ("svg", None),
            PaintEntry::Image { .. } => ("image", None),
            PaintEntry::Clip { .. } => ("clip", None),
            PaintEntry::ClearClip { .. } => ("clear clip", None),
            PaintEntry::PushLayer { .. } => ("push layer", None),
            PaintEntry::PopLayer { .. } => ("pop layer", None),
            _ => ("other", None),
        })
        .collect()
}

/// The index in `record` of the first draw of `view`.
fn first_draw(record: &PaintRecord, view: ViewId) -> usize {
    record
        .entries()
        .iter()
        .position(|entry| !matches!(entry, PaintEntry::Step { .. }) && entry.view() == Some(view))
        .unwrap_or_else(|| panic!("{view:?} drew nothing"))
}

/// Collapses runs of one kind and colour, so a border drawn side by side reads as one.
fn runs(kinds: Vec<(&'static str, Option<Color>)>) -> Vec<(&'static str, Option<Color>)> {
    let mut out = kinds;
    out.dedup();
    out
}

#[test]
fn a_views_background_border_own_paint_and_outline_are_recorded_in_that_order() {
    let root = TestRoot::new();
    let label = Label::new("abc").style(|s| {
        s.background(RED)
            .border(2.0)
            .border_color(GREEN)
            .color(GREY)
            .outline(1.0)
            .outline_color(BLUE)
    });
    let id = label.view_id();
    let mut harness =
        HeadlessHarness::new_with_size(root, Stack::new().children((label,)), 200.0, 100.0);

    let record = harness.paint_record();
    assert_eq!(
        runs(kinds(&record, id)),
        vec![
            ("fill", Some(RED)),
            ("fill", Some(GREEN)),
            ("glyphs", Some(GREY)),
            ("stroke", Some(BLUE)),
        ],
        "the label's draws"
    );
}

#[test]
fn a_childs_draws_follow_its_parents() {
    let root = TestRoot::new();
    let child = Empty::new().style(|s| s.size(20.0, 20.0).background(BLUE));
    let child_id = child.view_id();
    let parent = Stack::new()
        .children(child)
        .style(|s| s.size(50.0, 50.0).background(RED));
    let parent_id = parent.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);

    let record = harness.paint_record();
    assert!(first_draw(&record, parent_id) < first_draw(&record, child_id));
    let order = record.paint_order();
    let at = |id| order.iter().position(|v| *v == id).expect("in paint order");
    assert!(at(parent_id) < at(child_id), "paint order {order:?}");
}

#[test]
fn a_view_that_draws_nothing_is_still_in_paint_order() {
    let root = TestRoot::new();
    let quiet = Empty::new().style(|s| s.size(20.0, 20.0));
    let quiet_id = quiet.view_id();
    let mut harness =
        HeadlessHarness::new_with_size(root, Stack::new().children((quiet,)), 100.0, 100.0);

    let record = harness.paint_record();
    assert_eq!(record.draws_of(quiet_id).count(), 0, "it draws nothing");
    assert!(record.paint_order().contains(&quiet_id));
}

/// The bounds of `view`'s first fill, in window coordinates.
fn fill_rect(record: &PaintRecord, view: ViewId) -> Rect {
    record
        .draws_of(view)
        .find_map(|entry| match entry {
            PaintEntry::Fill { path, .. } => Some(path.bounding_box()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{view:?} has no fill"))
}

fn assert_rect_near(actual: Rect, expected: Rect, what: &str) {
    let near = [
        (actual.x0, expected.x0),
        (actual.y0, expected.y0),
        (actual.x1, expected.x1),
        (actual.y1, expected.y1),
    ]
    .iter()
    .all(|(a, e)| (a - e).abs() < 0.01);
    assert!(near, "{what}: {actual:?}, not {expected:?}");
}

#[test]
fn a_moved_views_background_is_recorded_at_its_window_rect_at_any_scale() {
    let root = TestRoot::new();
    let target = Empty::new().style(|s| s.size(20.0, 20.0).background(RED).translate_x(5.0));
    let id = target.view_id();
    let content = Stack::vertical()
        .children((Empty::new().style(|s| s.size(20.0, 100.0)), target))
        .style(|s| s.padding(10.0).items_start());
    let view = Scroll::new(content)
        .scroll_to(|| Some(Point::new(0.0, 30.0)))
        .style(|s| s.size(100.0, 100.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    // Padding 10, a 100-high spacer, scrolled 30, translated 5 to the right.
    let expected = Rect::new(15.0, 80.0, 35.0, 100.0);
    let hit = |x, y| harness.element_id_at(x, y).map(|e| e.owning_id());
    assert_eq!(
        hit(16.0, 81.0),
        Some(id),
        "a pointer inside the rect hits the view"
    );
    assert_ne!(
        hit(14.0, 81.0),
        Some(id),
        "a pointer left of the rect misses it"
    );
    assert_ne!(
        hit(16.0, 79.0),
        Some(id),
        "a pointer above the rect misses it"
    );
    let record = harness.paint_record();
    assert_rect_near(fill_rect(&record, id), expected, "at scale 1");

    harness.set_scale(2.0);
    harness.rebuild();
    let record = harness.paint_record();
    assert_rect_near(fill_rect(&record, id), expected, "at scale 2");
    let transform = record
        .draws_of(id)
        .find_map(|entry| match entry {
            PaintEntry::Fill { transform, .. } => Some(*transform),
            _ => None,
        })
        .expect("a fill");
    assert_eq!(
        transform.as_coeffs()[0],
        2.0,
        "drawn under the device transform"
    );
}

#[test]
fn a_labels_glyphs_are_recorded_one_per_character_on_its_first_baseline() {
    let root = TestRoot::new();
    let label = Label::new("abc").style(|s| {
        s.font_size(14.0)
            .line_height(LineHeightValue::Pt(20.0))
            .padding(5.0)
    });
    let id = label.view_id();
    let view = Stack::vertical()
        .children((label,))
        .style(|s| s.items_start().padding(7.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);

    let record = harness.paint_record();
    let glyphs: Vec<_> = record
        .draws_of(id)
        .filter_map(|entry| match entry {
            PaintEntry::Glyphs { glyphs, .. } => Some(glyphs.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(glyphs.len(), 3, "one glyph per character: {glyphs:?}");

    let layout = TextLayout::new_with_text(
        "abc",
        AttrsList::new(
            Attrs::new()
                .font_size(14.0)
                .line_height(LineHeightValue::Pt(20.0)),
        ),
        None,
    );
    let baseline = layout
        .line_metrics_at(0, Affinity::Downstream)
        .expect("a first line")
        .baseline as f64;
    let content_top = harness.content_rect_in_parent(id).y0;
    for glyph in &glyphs {
        assert!(
            (glyph.baseline.y - (content_top + baseline)).abs() < 0.01,
            "glyph {} sits on y {}, the content top {content_top} plus the baseline {baseline}",
            glyph.id,
            glyph.baseline.y
        );
    }
    assert!(
        glyphs[0].baseline.x < glyphs[1].baseline.x && glyphs[1].baseline.x < glyphs[2].baseline.x
    );
}

/// The bounds of the record's first entry, which must be the window's own fill.
fn window_fill(record: &PaintRecord) -> Rect {
    match &record.entries()[0] {
        PaintEntry::Fill { view, path, .. } => {
            assert_eq!(*view, None, "the window's own fill");
            path.bounding_box()
        }
        other => panic!("the first entry is {other:?}"),
    }
}

#[test]
fn the_window_background_fill_comes_first_with_no_view() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(
        root,
        Empty::new().style(|s| s.size(20.0, 20.0).background(RED)),
        100.0,
        50.0,
    );

    let window = Rect::new(0.0, 0.0, 100.0, 50.0);
    assert_rect_near(window_fill(&harness.paint_record()), window, "at scale 1");

    harness.set_scale(2.0);
    harness.rebuild();
    assert_rect_near(window_fill(&harness.paint_record()), window, "at scale 2");

    harness.set_scale(1.0);
    harness.set_size(200.0, 100.0);
    harness.rebuild();
    assert_rect_near(
        window_fill(&harness.paint_record()),
        Rect::new(0.0, 0.0, 200.0, 100.0),
        "resized to 200 by 100",
    );
}

#[test]
fn an_image_is_recorded_at_its_window_rect() {
    let root = TestRoot::new();
    let png = {
        let image = RgbaImage::from_fn(4, 2, |_, _| [0, 0, 0, 255].into());
        let mut bytes = Vec::new();
        PngEncoder::new(Cursor::new(&mut bytes))
            .write_image(image.as_raw(), 4, 2, ColorType::Rgba8.into())
            .expect("a png");
        bytes
    };
    let picture = Img::new(move || png.clone()).style(|s| s.size(40.0, 20.0));
    let id = picture.view_id();
    let view = Stack::vertical()
        .children((picture,))
        .style(|s| s.items_start().padding(10.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.rebuild();

    let record = harness.paint_record();
    let images: Vec<Rect> = record
        .draws_of(id)
        .filter_map(|entry| match entry {
            PaintEntry::Image { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(images.len(), 1, "one image draw: {images:?}");
    assert_rect_near(images[0], Rect::new(10.0, 10.0, 50.0, 30.0), "the image");
}

#[test]
fn a_border_is_recorded_as_the_tiny_skia_path_draws_it_on_any_backend() {
    let root = TestRoot::new();
    let bordered = Empty::new().style(|s| {
        s.size(40.0, 20.0)
            .border(2.0)
            .border_color(GREEN)
            .border_radius(4.0)
    });
    let id = bordered.view_id();
    let mut harness =
        HeadlessHarness::new_with_size(root, Stack::new().children((bordered,)), 100.0, 100.0);

    let record = harness.paint_record();
    let strokes: Vec<_> = record
        .draws_of(id)
        .filter_map(|entry| match entry {
            PaintEntry::Stroke { path, width, .. } => Some((path.clone(), *width)),
            _ => None,
        })
        .collect();
    assert!(!strokes.is_empty(), "the border is stroked");
    // The tiny-skia path strokes the border's segments as open paths; the vger path strokes one
    // closed rect.
    for (path, width) in &strokes {
        assert_eq!(*width, 2.0);
        assert!(
            !path
                .elements()
                .iter()
                .any(|el| matches!(el, PathEl::ClosePath)),
            "an open border segment: {path:?}"
        );
    }
    let mut union = strokes[0].0.bounding_box();
    for (path, _) in &strokes[1..] {
        union = union.union(path.bounding_box());
    }
    assert_rect_near(
        union,
        Rect::new(1.0, 1.0, 39.0, 19.0),
        "the border's centre line",
    );
}

/// A view that pushes a layer around a fill of its own.
struct Layered {
    id: ViewId,
}

impl View for Layered {
    fn id(&self) -> ViewId {
        self.id
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let rect = Rect::new(0.0, 0.0, 10.0, 10.0);
        cx.push_layer(Mix::Normal, 0.5, Affine::IDENTITY, &rect);
        cx.fill(&rect, RED, 0.0);
        cx.pop_layer();
    }
}

#[test]
fn a_clip_and_a_layer_are_recorded_around_the_draws_inside_them() {
    let root = TestRoot::new();
    let child = Empty::new().style(|s| s.size(80.0, 80.0).background(BLUE));
    let child_id = child.view_id();
    let clipping = Stack::new().children(child).style(|s| {
        s.size(40.0, 40.0)
            .overflow_x(Overflow::Hidden)
            .overflow_y(Overflow::Hidden)
    });
    let clipping_id = clipping.view_id();
    let layered = Layered { id: ViewId::new() }.style(|s| s.size(10.0, 10.0));
    let layered_id = layered.view_id();
    let mut harness = HeadlessHarness::new_with_size(
        root,
        Stack::new().children((clipping, layered)),
        200.0,
        100.0,
    );

    let record = harness.paint_record();
    let entries = record.entries();
    let clip = entries
        .iter()
        .position(|e| matches!(e, PaintEntry::Clip { view, .. } if *view == Some(clipping_id)))
        .expect("the container's clip");
    let clear = entries
        .iter()
        .position(|e| matches!(e, PaintEntry::ClearClip { view } if *view == Some(clipping_id)))
        .expect("the container's clip cleared");
    let child_fill = first_draw(&record, child_id);
    assert!(
        clip < child_fill && child_fill < clear,
        "clip {clip}, child {child_fill}, clear {clear}"
    );

    assert_eq!(
        kinds(&record, layered_id),
        vec![
            ("push layer", None),
            ("fill", Some(RED)),
            ("pop layer", None)
        ]
    );
}

#[test]
fn a_second_recording_holds_only_its_own_frame() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(
        root,
        Empty::new().style(|s| s.size(20.0, 20.0).background(RED)),
        100.0,
        100.0,
    );

    let first = harness.paint_record();
    harness.paint();
    let second = harness.paint_record();
    assert_eq!(second.entries(), first.entries());
}
