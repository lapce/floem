//! A frame's draws, stored in paint order instead of drawn.
//!
//! [`HeadlessHarness::paint_record`](crate::headless::HeadlessHarness::paint_record) paints one
//! frame into a [`PaintRecord`] and returns it.

use floem_renderer::text::{Glyph, GlyphRunProps};
use peniko::kurbo::{Affine, BezPath, Point, Rect, Shape, Size, Stroke};
use peniko::{BlendMode, Brush, BrushRef};

use crate::ViewId;

/// One entry of a [`PaintRecord`].
///
/// Geometry is in window coordinates, the space of layout rects and pointer events. `transform`
/// is the device transform the renderer held for the draw, window scale included.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PaintEntry {
    /// A view's paint step starts. Every painted view has one, whether or not it draws.
    Step { view: ViewId },
    /// A filled shape. The window background fill has no view.
    Fill {
        view: Option<ViewId>,
        path: BezPath,
        transform: Affine,
        brush: Brush,
        blur_radius: f64,
    },
    /// A stroked shape, with `path` the stroke's centre line.
    Stroke {
        view: Option<ViewId>,
        path: BezPath,
        transform: Affine,
        brush: Brush,
        width: f64,
    },
    /// A glyph run.
    Glyphs {
        view: Option<ViewId>,
        transform: Affine,
        brush: Brush,
        font_size: f32,
        glyphs: Vec<RecordedGlyph>,
    },
    /// An svg drawn into `rect`, filled with `brush` when it has one.
    Svg {
        view: Option<ViewId>,
        rect: Rect,
        transform: Affine,
        brush: Option<Brush>,
    },
    /// A raster image drawn into `rect`.
    Image {
        view: Option<ViewId>,
        rect: Rect,
        transform: Affine,
    },
    /// A clip pushed until the matching [`ClearClip`](Self::ClearClip).
    Clip {
        view: Option<ViewId>,
        path: BezPath,
        transform: Affine,
    },
    /// The last clip popped.
    ClearClip { view: Option<ViewId> },
    /// A compositing layer pushed until the matching [`PopLayer`](Self::PopLayer), with `path`
    /// its clip.
    PushLayer {
        view: Option<ViewId>,
        path: BezPath,
        transform: Affine,
        blend: BlendMode,
        alpha: f32,
    },
    /// The last layer popped.
    PopLayer { view: Option<ViewId> },
}

impl PaintEntry {
    /// The view the entry belongs to, or `None` for the window's own draws.
    pub fn view(&self) -> Option<ViewId> {
        match self {
            PaintEntry::Step { view } => Some(*view),
            PaintEntry::Fill { view, .. }
            | PaintEntry::Stroke { view, .. }
            | PaintEntry::Glyphs { view, .. }
            | PaintEntry::Svg { view, .. }
            | PaintEntry::Image { view, .. }
            | PaintEntry::Clip { view, .. }
            | PaintEntry::ClearClip { view }
            | PaintEntry::PushLayer { view, .. }
            | PaintEntry::PopLayer { view } => *view,
        }
    }
}

/// One glyph of a recorded glyph run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RecordedGlyph {
    /// The glyph's id in its font.
    pub id: u32,
    /// The glyph's origin on the baseline, in window coordinates.
    pub baseline: Point,
}

/// The draws of one frame, in paint order.
#[derive(Clone, Debug)]
pub struct PaintRecord {
    entries: Vec<PaintEntry>,
    size: Size,
    scale: f64,
    transform: Affine,
    view: Option<ViewId>,
}

impl PaintRecord {
    /// An empty record for a render target of `size` device pixels at window `scale`.
    pub(crate) fn new(size: Size, scale: f64) -> Self {
        Self {
            entries: Vec::new(),
            size,
            scale,
            transform: Affine::IDENTITY,
            view: None,
        }
    }

    /// Every entry, in paint order.
    pub fn entries(&self) -> &[PaintEntry] {
        &self.entries
    }

    /// The draws tagged with `view`, in paint order, without its paint steps.
    pub fn draws_of(&self, view: ViewId) -> impl Iterator<Item = &PaintEntry> {
        self.entries.iter().filter(move |entry| {
            !matches!(entry, PaintEntry::Step { .. }) && entry.view() == Some(view)
        })
    }

    /// The view of each paint step, in paint order. A view painted in several steps appears once
    /// per step.
    pub fn paint_order(&self) -> Vec<ViewId> {
        self.entries
            .iter()
            .filter_map(|entry| match entry {
                PaintEntry::Step { view } => Some(*view),
                _ => None,
            })
            .collect()
    }

    /// Panics if a view popped a clip or layer another view pushed, or left one pushed at the end
    /// of the frame. A pop with nothing pushed is harmless.
    pub(crate) fn assert_balanced(&self) {
        let named = |view: Option<ViewId>| {
            view.map_or_else(
                || "the window".to_string(),
                |view| format!("{view:?} ({})", view.view().borrow().debug_name()),
            )
        };
        let mut pushed = Vec::new();
        for entry in &self.entries {
            let popped = match entry {
                PaintEntry::Clip { view, .. } => {
                    pushed.push(("clip", *view));
                    continue;
                }
                PaintEntry::PushLayer { view, .. } => {
                    pushed.push(("layer", *view));
                    continue;
                }
                PaintEntry::ClearClip { view } => ("clip", *view),
                PaintEntry::PopLayer { view } => ("layer", *view),
                _ => continue,
            };
            let Some(&(what, owner)) = pushed.last() else {
                continue;
            };
            assert!(
                popped.1 == owner,
                "{} popped a {what} pushed by {}",
                named(popped.1),
                named(owner)
            );
            if popped.0 == what {
                pushed.pop();
            }
        }
        if let Some((what, view)) = pushed.pop() {
            panic!(
                "{} left a {what} pushed at the end of the frame",
                named(view)
            );
        }
    }

    pub(crate) fn size(&self) -> Size {
        self.size
    }

    pub(crate) fn set_view(&mut self, view: ViewId, starts_step: bool) {
        self.view = Some(view);
        if starts_step {
            self.entries.push(PaintEntry::Step { view });
        }
    }

    fn to_window(&self) -> Affine {
        Affine::scale(1.0 / self.scale) * self.transform
    }

    fn window_path(&self, shape: &impl Shape, transform: Affine) -> BezPath {
        let mut path = shape.to_path(0.1);
        path.apply_affine(self.to_window() * transform);
        path
    }

    pub(crate) fn set_transform(&mut self, transform: Affine) {
        self.transform = transform;
    }

    pub(crate) fn fill(&mut self, shape: &impl Shape, brush: BrushRef<'_>, blur_radius: f64) {
        self.entries.push(PaintEntry::Fill {
            view: self.view,
            path: self.window_path(shape, Affine::IDENTITY),
            transform: self.transform,
            brush: brush.to_owned(),
            blur_radius,
        });
    }

    pub(crate) fn stroke(&mut self, shape: &impl Shape, brush: BrushRef<'_>, stroke: &Stroke) {
        self.entries.push(PaintEntry::Stroke {
            view: self.view,
            path: self.window_path(shape, Affine::IDENTITY),
            transform: self.transform,
            brush: brush.to_owned(),
            width: stroke.width,
        });
    }

    pub(crate) fn draw_glyphs(
        &mut self,
        origin: Point,
        props: &GlyphRunProps<'_>,
        glyphs: impl Iterator<Item = Glyph>,
    ) {
        let to_window = self.to_window() * props.transform;
        let glyphs = glyphs
            .map(|glyph| RecordedGlyph {
                id: glyph.id,
                baseline: to_window
                    * Point::new(origin.x + glyph.x as f64, origin.y + glyph.y as f64),
            })
            .collect();
        self.entries.push(PaintEntry::Glyphs {
            view: self.view,
            transform: self.transform,
            brush: props.brush.to_owned(),
            font_size: props.font_size,
            glyphs,
        });
    }

    pub(crate) fn draw_svg(&mut self, rect: Rect, brush: Option<BrushRef<'_>>) {
        self.entries.push(PaintEntry::Svg {
            view: self.view,
            rect: self.to_window().transform_rect_bbox(rect),
            transform: self.transform,
            brush: brush.map(|brush| brush.to_owned()),
        });
    }

    pub(crate) fn draw_img(&mut self, rect: Rect) {
        self.entries.push(PaintEntry::Image {
            view: self.view,
            rect: self.to_window().transform_rect_bbox(rect),
            transform: self.transform,
        });
    }

    pub(crate) fn clip(&mut self, shape: &impl Shape) {
        self.entries.push(PaintEntry::Clip {
            view: self.view,
            path: self.window_path(shape, Affine::IDENTITY),
            transform: self.transform,
        });
    }

    pub(crate) fn clear_clip(&mut self) {
        self.entries.push(PaintEntry::ClearClip { view: self.view });
    }

    pub(crate) fn push_layer(
        &mut self,
        blend: BlendMode,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
    ) {
        self.entries.push(PaintEntry::PushLayer {
            view: self.view,
            path: self.window_path(clip, transform),
            transform: self.transform,
            blend,
            alpha,
        });
    }

    pub(crate) fn pop_layer(&mut self) {
        self.entries.push(PaintEntry::PopLayer { view: self.view });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use peniko::Brush;
    use peniko::color::palette::css;
    use peniko::kurbo::{Point, Rect, Shape};

    use super::{PaintEntry, PaintRecord};
    use crate::ViewId;
    use crate::headless::HeadlessHarness;
    use crate::text::TextLayout;

    pub(crate) const HIGHLIGHT: peniko::Color = css::YELLOW;
    const TEXT: peniko::Color = css::BLUE;

    /// Text whose strokes are wide enough to have pixels of `TEXT` alone.
    pub(crate) fn big_text(s: crate::style::Style) -> crate::style::Style {
        const FIRA_SANS: &[u8] = include_bytes!("../../examples/webgpu/fonts/FiraSans-Medium.ttf");
        crate::text::FONT_CONTEXT
            .lock()
            .collection
            .register_fonts(FIRA_SANS.to_vec().into(), None);
        s.font_family("Fira Sans".to_string())
            .font_size(40.0)
            .color(TEXT)
    }

    fn is_highlight(entry: &PaintEntry) -> bool {
        matches!(entry, PaintEntry::Fill { brush, .. } if *brush == Brush::Solid(HIGHLIGHT))
    }

    /// What `view` draws in a frame painted now, in order. A fill in [`HIGHLIGHT`] is a
    /// "highlight".
    pub(crate) fn draw_kinds(harness: &mut HeadlessHarness, view: ViewId) -> Vec<&'static str> {
        harness
            .paint_record()
            .draws_of(view)
            .map(|entry| match entry {
                entry if is_highlight(entry) => "highlight",
                PaintEntry::Fill { .. } => "fill",
                PaintEntry::Stroke { .. } => "stroke",
                PaintEntry::Glyphs { .. } => "glyphs",
                PaintEntry::Clip { .. } => "clip",
                PaintEntry::ClearClip { .. } => "clear clip",
                other => panic!("{other:?}"),
            })
            .collect()
    }

    /// The boxes of `view`'s highlight in a frame painted now, each with the radius of its
    /// corners, which is worked out from the area they leave out.
    pub(crate) fn highlights(harness: &mut HeadlessHarness, view: ViewId) -> Vec<(Rect, f64)> {
        harness
            .paint_record()
            .draws_of(view)
            .filter(|entry| is_highlight(entry))
            .map(|entry| {
                let PaintEntry::Fill {
                    path, transform, ..
                } = entry
                else {
                    unreachable!("a highlight is a fill");
                };
                let bounds = path.bounding_box();
                let left_out = bounds.area() - path.area().abs();
                let radius = (left_out.max(0.0) / (4.0 - std::f64::consts::PI)).sqrt();
                let radius = (radius * 100.0).round() / 100.0;
                (transform.transform_rect_bbox(bounds), radius)
            })
            .collect()
    }

    /// The radii of [`highlights`].
    pub(crate) fn highlight_radii(harness: &mut HeadlessHarness, view: ViewId) -> Vec<f64> {
        let highlights = highlights(harness, view);
        highlights.into_iter().map(|(_, radius)| radius).collect()
    }

    /// The colour of the first whole pixel in the top left corner of `view`'s highlight.
    pub(crate) fn highlight_corner(harness: &mut HeadlessHarness, view: ViewId) -> [u8; 3] {
        let (rect, _) = highlights(harness, view)[0];
        let origin = rect.origin().round();
        assert!((rect.origin() - origin).hypot() < 1e-6, "on a whole pixel");
        let shot = harness
            .with_window(|window| window.screenshot())
            .expect("a screenshot");
        let at = (origin.y as usize * shot.width as usize + origin.x as usize) * 4;
        shot.data[at..at + 3].try_into().unwrap()
    }

    /// Whether a screenshot has a pixel of the text's own colour inside `view`'s highlight.
    pub(crate) fn text_shows_in_highlight(harness: &mut HeadlessHarness, view: ViewId) -> bool {
        let highlight = harness
            .paint_record()
            .draws_of(view)
            .find_map(|entry| match entry {
                PaintEntry::Fill {
                    path, transform, ..
                } if is_highlight(entry) => {
                    Some(transform.transform_rect_bbox(path.bounding_box()))
                }
                _ => None,
            })
            .expect("a highlight");
        let shot = harness
            .with_window(|window| window.screenshot())
            .expect("a screenshot");
        let text = TEXT.to_rgba8();
        (highlight.y0.ceil() as usize..highlight.y1 as usize).any(|y| {
            (highlight.x0.ceil() as usize..highlight.x1 as usize).any(|x| {
                let at = (y * shot.width as usize + x) * 4;
                shot.data[at..at + 3] == [text.r, text.g, text.b]
            })
        })
    }

    /// Where `record` drew `layout` from, relative to `view`'s visual origin: `view`'s first
    /// recorded glyph less that glyph's place in `layout`.
    pub(crate) fn drawn_text_origin(
        record: &PaintRecord,
        view: ViewId,
        layout: &TextLayout,
    ) -> Point {
        let drawn = record
            .draws_of(view)
            .find_map(|entry| match entry {
                PaintEntry::Glyphs { glyphs, .. } => glyphs.first().copied(),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{view:?} drew no glyphs"));
        let laid = layout
            .parley_layout()
            .lines()
            .flat_map(|line| line.items().collect::<Vec<_>>())
            .find_map(|item| match item {
                parley::layout::PositionedLayoutItem::GlyphRun(run) => {
                    run.positioned_glyphs().next()
                }
                _ => None,
            })
            .expect("the layout has a glyph");
        assert_eq!(
            drawn.id, laid.id,
            "the first recorded glyph is the layout's first"
        );
        let origin = view.get_visual_rect().origin();
        Point::new(
            drawn.baseline.x - laid.x as f64 - origin.x,
            drawn.baseline.y - laid.y as f64 - origin.y,
        )
    }
}
