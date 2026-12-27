mod recording;

use anyhow::{Result, anyhow};
use floem_renderer::Renderer;
use floem_renderer::text::{
    EmboldenRule, FontEmbolden, Glyph as ParleyGlyph, GlyphRunProps, synthetic_bold_strength,
};
use floem_renderer::tiny_skia::{
    self, FillRule, FilterQuality, GradientStop, IntRect, LinearGradient, Mask, MaskType, Paint,
    Path, PathBuilder, Pixmap, PixmapPaint, PremultipliedColorU8, RadialGradient, Shader,
    SpreadMode, Stroke, Transform,
};
use floem_renderer::{FinishedFrame, Img};
use peniko::color::{self, ColorSpaceTag, DynamicColor, HueDirection, Srgb};
use peniko::kurbo::{PathEl, Size};
use peniko::{
    BlendMode, Blob, Compose, ImageAlphaType, ImageData, ImageQuality, Mix, RadialGradientPosition,
};
use peniko::{
    BrushRef, Color, Extend, Gradient, GradientKind,
    kurbo::{Affine, Point, Rect, Shape},
};
use recording::{RecordedCommand, RecordedLayer, Recording};
use resvg::tiny_skia::StrokeDash;
use rustc_hash::{FxHashMap, FxHashSet};
use softbuffer::{Context, Surface};
use std::cell::RefCell;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};
use swash::FontRef;
use swash::scale::image::Content;
use swash::scale::{Render, ScaleContext, Scaler, Source, StrikeWith};
use swash::zeno::{self, Angle, Format, Vector};
use tiny_skia::{LineCap, LineJoin};

/// The quarter of a pixel nearest to `pos`: the whole pixel it is in, and which quarter of it.
fn nearest_quarter(pos: f32) -> (f32, u8) {
    let quarters = (pos * 4.0).round();
    let pixel = (quarters / 4.0).floor();
    (pixel, (quarters - pixel * 4.0) as u8)
}

/// Cache key for rasterized glyphs, replacing cosmic-text's CacheKey.
/// Uses Parley's font blob identity + swash-compatible glyph parameters.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphCacheKey {
    font_blob_id: u64,
    font_index: u32,
    glyph_id: u16,
    font_size_bits: u32,
    x_bin: u8,
    y_bin: u8,
    hint: bool,
    /// From [`FontInstances::get`].
    instance: u64,
    embolden_bits: u32,
    synthetic_bold: bool,
    skew_bits: u32,
}

impl GlyphCacheKey {
    #[allow(clippy::too_many_arguments)]
    fn new(
        font_blob_id: u64,
        font_index: u32,
        glyph_id: u16,
        font_size: f32,
        x: f32,
        y: f32,
        hint: bool,
        instance: u64,
        embolden_strength: f32,
        synthetic_bold: bool,
        skew: Option<f32>,
    ) -> (Self, f32, f32) {
        let font_size_bits = font_size.to_bits();
        let (x_floor, x_bin) = nearest_quarter(x);
        let (y_floor, y_bin) = nearest_quarter(y);
        let skew_bits = skew.unwrap_or(0.0).to_bits();

        (
            Self {
                font_blob_id,
                font_index,
                glyph_id,
                font_size_bits,
                x_bin,
                y_bin,
                hint,
                instance,
                embolden_bits: embolden_strength.to_bits(),
                synthetic_bold,
                skew_bits,
            },
            x_floor + (x_bin as f32) / 4.0,
            y_floor + (y_bin as f32) / 4.0,
        )
    }
}

/// Interns variation coordinates as font instance ids, 0 being the default instance.
#[derive(Default)]
struct FontInstances {
    ids: FxHashMap<Box<[i16]>, u64>,
    last: u64,
}

impl FontInstances {
    fn get(&mut self, coords: &[i16]) -> u64 {
        if coords.is_empty() {
            return 0;
        }
        if let Some(id) = self.ids.get(coords) {
            return *id;
        }
        // Ids are never reused, so a key built before a release can miss but never alias.
        self.last += 1;
        self.ids.insert(coords.into(), self.last);
        self.last
    }

    /// Drops every instance no key in `live` uses.
    fn release_unused<'a>(&mut self, live: impl Iterator<Item = &'a GlyphCacheKey>) {
        if self.ids.is_empty() {
            return;
        }
        let live: FxHashSet<u64> = live.map(|key| key.instance).collect();
        self.ids.retain(|_, id| live.contains(id));
    }
}

/// Drops the glyph cache entries not drawn this frame, past their minimum TTL, and the font
/// instances no remaining entry uses.
fn sweep_glyph_cache(cache_color: CacheColor, now: Instant) {
    GLYPH_CACHE.with_borrow_mut(|gc| {
        gc.retain(|_, entry| should_retain_glyph_entry(entry, cache_color, now));
        FONT_INSTANCES.with_borrow_mut(|instances| {
            instances.release_unused(gc.keys().map(|(key, _)| key));
        });
    });
}

thread_local! {
    static FONT_INSTANCES: RefCell<FontInstances> = RefCell::new(FontInstances::default());
    #[allow(clippy::type_complexity)]
    static IMAGE_CACHE: RefCell<FxHashMap<Vec<u8>, (CacheColor, Arc<Pixmap>)>> = RefCell::new(FxHashMap::default());
    #[allow(clippy::type_complexity)]
    static SVG_CACHE: RefCell<FxHashMap<(Vec<u8>, u32, u32), (CacheColor, Arc<Pixmap>)>> = RefCell::new(FxHashMap::default());
    #[allow(clippy::type_complexity)]
    static SCALED_IMAGE_CACHE: RefCell<FxHashMap<ScaledImageCacheKey, (CacheColor, Arc<Pixmap>)>> = RefCell::new(FxHashMap::default());
    #[allow(clippy::type_complexity)]
    // The `u32` is a color encoded as a u32 so that it is hashable and eq.
    static GLYPH_CACHE: RefCell<FxHashMap<(GlyphCacheKey, u32), GlyphCacheEntry>> = RefCell::new(FxHashMap::default());
    static SCALE_CONTEXT: RefCell<ScaleContext> = RefCell::new(ScaleContext::new());
}

/// What to do to a glyph's outline once it is emboldened, then to slant it. swash's embolden
/// leaves the left and lower edges where they are, so the outline goes back to the left by the
/// whole strength, and down by `bold`, the part that is synthetic bold.
fn outline_transform(embolden: f32, bold: f32, skew: Option<f32>) -> Option<zeno::Transform> {
    if embolden == 0.0 && bold == 0.0 && skew.is_none() {
        return None;
    }
    let mut transform =
        zeno::Transform::skew(Angle::from_degrees(skew.unwrap_or(0.0)), Angle::ZERO);
    transform.x = -(embolden + bold) - bold * transform.yx;
    transform.y = -bold;
    Some(transform)
}

/// Renders a glyph with its edges `embolden` device pixels thicker, and `bold` more for synthetic
/// bold. A color glyph is not thickened, and so not moved.
fn render_glyph(
    scaler: &mut Scaler<'_>,
    glyph_id: u16,
    offset: Vector,
    embolden: f32,
    bold: f32,
    skew: Option<f32>,
) -> Option<swash::scale::image::Image> {
    let mut render = |sources: &[Source], embolden: f32, bold: f32| {
        Render::new(sources)
            .format(Format::Alpha)
            .offset(offset)
            .embolden(embolden + bold)
            .transform(outline_transform(embolden, bold, skew))
            .render(scaler, glyph_id)
    };
    render(
        &[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
        ],
        0.0,
        0.0,
    )
    .or_else(|| render(&[Source::Outline], embolden, bold))
}

#[allow(clippy::too_many_arguments)]
fn cache_glyph(
    cache_color: CacheColor,
    cache_key: GlyphCacheKey,
    color: Color,
    font_ref: &FontRef<'_>,
    font_size: f32,
    hint: bool,
    normalized_coords: &[i16],
    embolden_strength: f32,
    synthetic_bold: bool,
    skew: Option<f32>,
    offset_x: f32,
    offset_y: f32,
) -> Option<Arc<Glyph>> {
    let c = color.to_rgba8();
    let now = Instant::now();

    let glyph_id = cache_key.glyph_id;
    let map_key = (cache_key, c.to_u32());
    if let Some(opt_glyph) = GLYPH_CACHE.with_borrow_mut(|gc| {
        if let Some(entry) = gc.get_mut(&map_key) {
            entry.cache_color = cache_color;
            entry.last_touched = now;
            Some(entry.glyph.clone())
        } else {
            None
        }
    }) {
        return opt_glyph;
    };

    let image = SCALE_CONTEXT.with_borrow_mut(|context| {
        let mut scaler = context
            .builder(*font_ref)
            .size(font_size)
            .hint(hint)
            .normalized_coords(normalized_coords)
            .build();

        let bold = if synthetic_bold {
            synthetic_bold_strength(font_size)
        } else {
            0.0
        };
        // swash's offset is y-up, so moving a glyph down the screen takes a negative y.
        let offset = Vector::new(offset_x.fract(), -offset_y.fract());
        render_glyph(&mut scaler, glyph_id, offset, embolden_strength, bold, skew)
    })?;

    let result = if image.placement.width == 0 || image.placement.height == 0 {
        // We can't create an empty `Pixmap`
        None
    } else {
        let mut pixmap = Pixmap::new(image.placement.width, image.placement.height)?;

        match image.content {
            Content::Mask => {
                for (a, &alpha) in pixmap.pixels_mut().iter_mut().zip(image.data.iter()) {
                    *a = tiny_skia::Color::from_rgba8(c.r, c.g, c.b, mul_div_255(alpha, c.a))
                        .premultiply()
                        .to_color_u8();
                }
            }
            Content::Color => {
                for (a, b) in pixmap.pixels_mut().iter_mut().zip(image.data.chunks(4)) {
                    *a = tiny_skia::Color::from_rgba8(b[0], b[1], b[2], mul_div_255(b[3], c.a))
                        .premultiply()
                        .to_color_u8();
                }
            }
            _ => return None,
        }

        Some(Arc::new(Glyph {
            pixmap: Arc::new(pixmap),
            left: image.placement.left as f32,
            top: image.placement.top as f32,
        }))
    };

    GLYPH_CACHE.with_borrow_mut(|gc| {
        gc.insert(
            map_key,
            GlyphCacheEntry {
                cache_color,
                glyph: result.clone(),
                last_touched: now,
            },
        )
    });

    result
}

/// Where the top left of `glyph`'s pixmap goes for a glyph rasterised at `(x, y)`, its binned
/// position on the baseline.
fn glyph_pixmap_origin(x: f32, y: f32, glyph: &Glyph) -> (f32, f32) {
    (x.floor() + glyph.left, y.floor() - glyph.top)
}

macro_rules! try_ret {
    ($e:expr) => {
        if let Some(e) = $e {
            e
        } else {
            return;
        }
    };
}

struct Glyph {
    pixmap: Arc<Pixmap>,
    left: f32,
    top: f32,
}

#[derive(Clone)]
pub(crate) struct ClipPath {
    path: Path,
    rect: Rect,
    simple_rect: Option<Rect>,
}

#[derive(PartialEq, Clone, Copy)]
struct CacheColor(bool);

const GLYPH_CACHE_MIN_TTL: Duration = Duration::from_millis(100);

struct GlyphCacheEntry {
    cache_color: CacheColor,
    glyph: Option<Arc<Glyph>>,
    last_touched: Instant,
}

fn should_retain_glyph_entry(
    entry: &GlyphCacheEntry,
    cache_color: CacheColor,
    now: Instant,
) -> bool {
    entry.cache_color == cache_color || now.duration_since(entry.last_touched) < GLYPH_CACHE_MIN_TTL
}

#[derive(Hash, PartialEq, Eq)]
struct ScaledImageCacheKey {
    image_id: u64,
    width: u32,
    height: u32,
    quality: u8,
}

struct Layer {
    pixmap: Pixmap,
    base_clip: Option<ClipPath>,
    /// clip is stored with the transform at the time clip is called
    clip: Option<Rect>,
    simple_clip: Option<Rect>,
    draw_bounds: Option<Rect>,
    mask: Mask,
    /// this transform should generally only be used when making a draw call to skia
    transform: Affine,
    blend_mode: BlendMode,
    alpha: f32,
}
impl Layer {
    fn new_root(width: u32, height: u32) -> Result<Self, anyhow::Error> {
        Ok(Self {
            pixmap: Pixmap::new(width, height).ok_or_else(|| anyhow!("unable to create pixmap"))?,
            base_clip: None,
            clip: None,
            simple_clip: None,
            draw_bounds: None,
            mask: Mask::new(width, height).ok_or_else(|| anyhow!("unable to create mask"))?,
            transform: Affine::IDENTITY,
            blend_mode: Mix::Normal.into(),
            alpha: 1.0,
        })
    }

    fn new_with_base_clip(
        blend_mode: BlendMode,
        alpha: f32,
        clip: ClipPath,
        width: u32,
        height: u32,
    ) -> Result<Self, anyhow::Error> {
        let mut layer = Self {
            pixmap: Pixmap::new(width, height).ok_or_else(|| anyhow!("unable to create pixmap"))?,
            base_clip: Some(clip),
            clip: None,
            simple_clip: None,
            draw_bounds: None,
            mask: Mask::new(width, height).ok_or_else(|| anyhow!("unable to create mask"))?,
            transform: Affine::IDENTITY,
            blend_mode,
            alpha,
        };
        layer.rebuild_clip_mask(&[]);
        Ok(layer)
    }

    fn clip_rect_to_mask_bounds(&self, rect: Rect) -> Option<(usize, usize, usize, usize)> {
        let rect = rect_to_int_rect(rect)?;
        let x0 = rect.x().max(0) as usize;
        let y0 = rect.y().max(0) as usize;
        let x1 = (rect.x() + rect.width() as i32).min(self.mask.width() as i32) as usize;
        let y1 = (rect.y() + rect.height() as i32).min(self.mask.height() as i32) as usize;
        (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
    }

    fn fill_mask_rect(&mut self, rect: Rect) {
        self.mask.clear();
        let Some((x0, y0, x1, y1)) = self.clip_rect_to_mask_bounds(rect) else {
            return;
        };

        let width = self.mask.width() as usize;
        let data = self.mask.data_mut();
        for y in y0..y1 {
            let row = y * width;
            data[row + x0..row + x1].fill(255);
        }
    }

    fn intersect_mask_rect(&mut self, rect: Rect) {
        let Some((x0, y0, x1, y1)) = self.clip_rect_to_mask_bounds(rect) else {
            self.mask.clear();
            return;
        };

        let width = self.mask.width() as usize;
        let height = self.mask.height() as usize;
        let data = self.mask.data_mut();
        for y in 0..height {
            let row = y * width;
            if y < y0 || y >= y1 {
                data[row..row + width].fill(0);
                continue;
            }

            data[row..row + x0].fill(0);
            data[row + x1..row + width].fill(0);
        }
    }

    fn intersect_clip_path(&mut self, clip: &ClipPath) {
        let prior_simple_clip = self
            .simple_clip
            .or(self.base_clip.as_ref().and_then(|clip| clip.simple_rect));
        let clip_rect = self
            .clip
            .map(|rect| rect.intersect(clip.rect))
            .unwrap_or(clip.rect);
        if clip_rect.is_zero_area() {
            self.clip = None;
            self.simple_clip = None;
            self.mask.clear();
            return;
        }

        if self.clip.is_some() {
            if clip.simple_rect.is_some() {
                self.intersect_mask_rect(clip.rect);
            } else {
                self.mask.intersect_path(
                    &clip.path,
                    FillRule::Winding,
                    false,
                    Transform::identity(),
                );
            }
        } else {
            if clip.simple_rect.is_some() {
                self.fill_mask_rect(clip.rect);
            } else {
                self.mask.clear();
                self.mask
                    .fill_path(&clip.path, FillRule::Winding, false, Transform::identity());
            }
        }

        self.clip = Some(clip_rect);
        self.simple_clip = match (prior_simple_clip, clip.simple_rect) {
            (Some(current), Some(next)) => {
                let clipped = current.intersect(next);
                (!clipped.is_zero_area()).then_some(clipped)
            }
            (None, Some(next)) if self.base_clip.is_none() && self.clip == Some(clip_rect) => {
                Some(next)
            }
            _ => None,
        };
    }

    fn rebuild_clip_mask(&mut self, clip_stack: &[ClipPath]) {
        self.mask.clear();

        let clips: Vec<ClipPath> = self
            .base_clip
            .iter()
            .cloned()
            .chain(clip_stack.iter().cloned())
            .collect();
        let Some(first) = clips.first() else {
            self.clip = None;
            self.simple_clip = None;
            return;
        };

        let mut clip_rect = first.rect;
        let mut simple_clip = first.simple_rect;
        if first.simple_rect.is_some() {
            self.fill_mask_rect(first.rect);
        } else {
            self.mask
                .fill_path(&first.path, FillRule::Winding, false, Transform::identity());
        }

        for clip in clips.iter().skip(1) {
            clip_rect = clip_rect.intersect(clip.rect);
            simple_clip = match (simple_clip, clip.simple_rect) {
                (Some(current), Some(next)) => {
                    let clipped = current.intersect(next);
                    (!clipped.is_zero_area()).then_some(clipped)
                }
                _ => None,
            };
            if clip.simple_rect.is_some() {
                self.intersect_mask_rect(clip.rect);
            } else {
                self.mask.intersect_path(
                    &clip.path,
                    FillRule::Winding,
                    false,
                    Transform::identity(),
                );
            }
        }

        self.clip = (!clip_rect.is_zero_area()).then_some(clip_rect);
        self.simple_clip = self.clip.and(simple_clip);
        if self.clip.is_none() {
            self.mask.clear();
        }
    }

    #[cfg(test)]
    fn set_base_clip(&mut self, clip: Option<ClipPath>) {
        self.base_clip = clip;
        self.rebuild_clip_mask(&[]);
    }

    fn mark_drawn_device_rect(&mut self, rect: Rect) {
        let mut device_rect = rect;
        if let Some(clip) = self.clip {
            device_rect = device_rect.intersect(clip);
        }

        if device_rect.is_zero_area() {
            return;
        }

        self.draw_bounds = Some(
            self.draw_bounds
                .map(|bounds| bounds.union(device_rect))
                .unwrap_or(device_rect),
        );
    }

    fn try_fill_solid_rect_fast(&mut self, rect: Rect, color: Color) -> bool {
        if self.clip.is_some() && self.simple_clip.is_none() {
            return false;
        }

        let coeffs = self.device_transform().as_coeffs();
        if coeffs[0] != 1.0 || coeffs[1] != 0.0 || coeffs[2] != 0.0 || coeffs[3] != 1.0 {
            return false;
        }

        let c = color.to_rgba8();
        if c.a != 255 {
            return false;
        }

        let Some(device_rect) = rect_to_int_rect(self.device_transform().transform_rect_bbox(rect))
        else {
            return false;
        };

        let mut device_rect = Rect::new(
            device_rect.x() as f64,
            device_rect.y() as f64,
            (device_rect.x() + device_rect.width() as i32) as f64,
            (device_rect.y() + device_rect.height() as i32) as f64,
        );
        if let Some(simple_clip) = self.simple_clip {
            device_rect = device_rect.intersect(simple_clip);
            if device_rect.is_zero_area() {
                return true;
            }
        }

        let x0 = device_rect.x0.max(0.0) as u32;
        let y0 = device_rect.y0.max(0.0) as u32;
        let x1 = device_rect.x1.min(self.pixmap.width() as f64) as u32;
        let y1 = device_rect.y1.min(self.pixmap.height() as f64) as u32;

        if x0 >= x1 || y0 >= y1 {
            return true;
        }

        self.mark_drawn_device_rect(Rect::new(x0 as f64, y0 as f64, x1 as f64, y1 as f64));

        let fill = tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a)
            .premultiply()
            .to_color_u8();
        let width = self.pixmap.width() as usize;
        let pixels = self.pixmap.pixels_mut();
        for y in y0 as usize..y1 as usize {
            let start = y * width + x0 as usize;
            let end = y * width + x1 as usize;
            pixels[start..end].fill(fill);
        }

        true
    }

    fn device_transform(&self) -> Affine {
        self.transform
    }

    fn intersects_clip(&self, img_rect: Rect, transform: Affine) -> bool {
        let device_rect = transform.transform_rect_bbox(img_rect);
        self.clip
            .map(|clip| to_skia_rect(clip.intersect(device_rect)).is_some())
            .unwrap_or(true)
    }

    fn mark_drawn_rect_inflated(&mut self, rect: Rect, transform: Affine, pad: f64) {
        self.mark_drawn_device_rect(transform.transform_rect_bbox(rect).inset(-pad));
    }

    fn mark_stroke_bounds(&mut self, shape: &impl Shape, stroke: &peniko::kurbo::Stroke) {
        if let Some(clip) = self.clip {
            self.mark_drawn_device_rect(clip);
            return;
        }

        let stroke_pad = stroke.width + stroke.miter_limit.max(1.0) + 4.0;
        self.mark_drawn_rect_inflated(
            shape.bounding_box().inset(-stroke_pad),
            self.device_transform(),
            4.0,
        );
    }

    fn try_draw_pixmap_translate_only(
        &mut self,
        pixmap: &Pixmap,
        x: f64,
        y: f64,
        transform: Affine,
        quality: FilterQuality,
    ) -> bool {
        let Some((draw_x, draw_y)) = integer_translation(transform, x, y) else {
            return false;
        };

        let rect = Rect::from_origin_size(
            (draw_x as f64, draw_y as f64),
            (pixmap.width() as f64, pixmap.height() as f64),
        );
        if !self.intersects_clip(rect, Affine::IDENTITY) {
            return true;
        }

        self.mark_drawn_rect_inflated(rect, Affine::IDENTITY, 2.0);
        if quality == FilterQuality::Nearest && self.blit_pixmap_source_over(pixmap, draw_x, draw_y)
        {
            return true;
        }

        let paint = PixmapPaint {
            opacity: 1.0,
            blend_mode: tiny_skia::BlendMode::SourceOver,
            quality,
        };
        self.pixmap.draw_pixmap(
            draw_x,
            draw_y,
            pixmap.as_ref(),
            &paint,
            Transform::identity(),
            self.clip.is_some().then_some(&self.mask),
        );
        true
    }

    fn blit_pixmap_source_over(&mut self, pixmap: &Pixmap, draw_x: i32, draw_y: i32) -> bool {
        let Some((x0, y0, x1, y1)) = self.blit_bounds(pixmap, draw_x, draw_y) else {
            return true;
        };

        let src_width = pixmap.width() as usize;
        let dst_width = self.pixmap.width() as usize;
        let mask_width = self.mask.width() as usize;
        let src_pixels = pixmap.pixels();
        let mask = self.clip.is_some().then_some(self.mask.data());
        let dst_pixels = self.pixmap.pixels_mut();

        for dst_y in y0 as usize..y1 as usize {
            let src_y = (dst_y as i32 - draw_y) as usize;
            let dst_row = dst_y * dst_width;
            let src_row = src_y * src_width;
            let mask_row = dst_y * mask_width;

            for dst_x in x0 as usize..x1 as usize {
                let src_x = (dst_x as i32 - draw_x) as usize;
                let src = src_pixels[src_row + src_x];
                let coverage = mask.map_or(255, |mask| mask[mask_row + dst_x]);
                if coverage == 0 || src.alpha() == 0 {
                    continue;
                }

                let src = scale_premultiplied_color(src, coverage);
                let dst = dst_pixels[dst_row + dst_x];
                dst_pixels[dst_row + dst_x] = blend_source_over(src, dst);
            }
        }

        true
    }

    fn blit_bounds(
        &self,
        pixmap: &Pixmap,
        draw_x: i32,
        draw_y: i32,
    ) -> Option<(i32, i32, i32, i32)> {
        let mut x0 = draw_x.max(0);
        let mut y0 = draw_y.max(0);
        let mut x1 = (draw_x + pixmap.width() as i32).min(self.pixmap.width() as i32);
        let mut y1 = (draw_y + pixmap.height() as i32).min(self.pixmap.height() as i32);

        if let Some(simple_clip) = self.simple_clip {
            let clip_rect = rect_to_int_rect(simple_clip)?;
            x0 = x0.max(clip_rect.x());
            y0 = y0.max(clip_rect.y());
            x1 = x1.min(clip_rect.x() + clip_rect.width() as i32);
            y1 = y1.min(clip_rect.y() + clip_rect.height() as i32);
        }

        (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
    }

    fn try_fill_rect_with_paint_fast(&mut self, rect: Rect, paint: &Paint<'static>) -> bool {
        if !is_axis_aligned(self.device_transform()) {
            return false;
        }

        let Some(device_rect) = to_skia_rect(self.device_transform().transform_rect_bbox(rect))
        else {
            return false;
        };
        if is_thin_device_rect(device_rect) {
            return false;
        }

        let mut paint = paint.clone();
        paint.shader.transform(self.skia_transform());
        self.pixmap.fill_rect(
            device_rect,
            &paint,
            Transform::identity(),
            self.clip.is_some().then_some(&self.mask),
        );
        #[cfg(test)]
        tests::PAINT_FAST_PATH_FILLS.with(|fills| fills.set(fills.get() + 1));
        true
    }

    /// Renders the pixmap at the position and transforms it with the given transform.
    /// x and y should have already been scaled by the window scale
    fn render_pixmap_direct(
        &mut self,
        img_pixmap: &Pixmap,
        x: f32,
        y: f32,
        transform: Affine,
        quality: FilterQuality,
    ) {
        if self.try_draw_pixmap_translate_only(img_pixmap, x as f64, y as f64, transform, quality) {
            return;
        }

        let img_rect = Rect::from_origin_size(
            (x, y),
            (img_pixmap.width() as f64, img_pixmap.height() as f64),
        );
        if !self.intersects_clip(img_rect, transform) {
            return;
        }
        self.mark_drawn_rect_inflated(img_rect, transform, 2.0);
        let paint = PixmapPaint {
            opacity: 1.0,
            blend_mode: tiny_skia::BlendMode::SourceOver,
            quality,
        };
        let transform = affine_to_skia(transform * Affine::translate((x as f64, y as f64)));
        self.pixmap.draw_pixmap(
            0,
            0,
            img_pixmap.as_ref(),
            &paint,
            transform,
            self.clip.is_some().then_some(&self.mask),
        );
    }

    fn render_pixmap_rect(
        &mut self,
        pixmap: &Pixmap,
        rect: Rect,
        transform: Affine,
        quality: ImageQuality,
    ) {
        let filter_quality = image_quality_to_filter_quality(quality);
        let local_transform = Affine::translate((rect.x0, rect.y0)).then_scale_non_uniform(
            rect.width() / pixmap.width() as f64,
            rect.height() / pixmap.height() as f64,
        );
        let composite_transform = transform * local_transform;

        if self.try_draw_pixmap_translate_only(
            pixmap,
            0.0,
            0.0,
            composite_transform,
            filter_quality,
        ) {
            return;
        }

        if !self.intersects_clip(rect, transform) {
            return;
        }
        self.mark_drawn_rect_inflated(rect, transform, 2.0);
        let paint = PixmapPaint {
            opacity: 1.0,
            blend_mode: tiny_skia::BlendMode::SourceOver,
            quality: filter_quality,
        };

        self.pixmap.draw_pixmap(
            0,
            0,
            pixmap.as_ref(),
            &paint,
            affine_to_skia(composite_transform),
            self.clip.is_some().then_some(&self.mask),
        );
    }

    fn skia_transform(&self) -> Transform {
        skia_transform(self.device_transform())
    }
}
impl Layer {
    #[cfg(test)]
    fn clip(&mut self, shape: &impl Shape) {
        let path =
            try_ret!(shape_to_path(shape).and_then(|path| path.transform(self.skia_transform())));
        self.set_base_clip(Some(ClipPath {
            path,
            rect: self
                .device_transform()
                .transform_rect_bbox(shape.bounding_box()),
            simple_rect: transformed_axis_aligned_rect(shape, self.device_transform()),
        }));
    }
    fn stroke_recorded_path<'b, 's>(
        &mut self,
        path: &Path,
        bounds: Rect,
        brush: impl Into<BrushRef<'b>>,
        stroke: &'s peniko::kurbo::Stroke,
    ) {
        let paint = try_ret!(brush_to_paint(brush));
        self.mark_stroke_bounds(&bounds, stroke);
        let line_cap = match stroke.end_cap {
            peniko::kurbo::Cap::Butt => LineCap::Butt,
            peniko::kurbo::Cap::Square => LineCap::Square,
            peniko::kurbo::Cap::Round => LineCap::Round,
        };
        let line_join = match stroke.join {
            peniko::kurbo::Join::Bevel => LineJoin::Bevel,
            peniko::kurbo::Join::Miter => LineJoin::Miter,
            peniko::kurbo::Join::Round => LineJoin::Round,
        };
        let stroke = Stroke {
            width: stroke.width as f32,
            miter_limit: stroke.miter_limit as f32,
            line_cap,
            line_join,
            dash: (!stroke.dash_pattern.is_empty())
                .then_some(StrokeDash::new(
                    stroke.dash_pattern.iter().map(|v| *v as f32).collect(),
                    stroke.dash_offset as f32,
                ))
                .flatten(),
        };
        self.pixmap.stroke_path(
            path,
            &paint,
            &stroke,
            self.skia_transform(),
            self.clip.is_some().then_some(&self.mask),
        );
    }

    fn fill<'b>(&mut self, shape: &impl Shape, brush: impl Into<BrushRef<'b>>, _blur_radius: f64) {
        // FIXME: Handle _blur_radius

        let brush = brush.into();
        if let Some(rect) = shape.as_rect()
            && let BrushRef::Solid(color) = brush
            && self.try_fill_solid_rect_fast(rect, color)
        {
            return;
        }

        let paint = try_ret!(brush_to_paint(brush));
        self.mark_drawn_rect_inflated(shape.bounding_box(), self.device_transform(), 2.0);
        if let Some(rect) = shape.as_rect() {
            if !self.try_fill_rect_with_paint_fast(rect, &paint) {
                let device_rect = self.device_transform().transform_rect_bbox(rect);
                let rect = try_ret!(to_skia_rect(rect));
                let thin = to_skia_rect(device_rect).is_some_and(is_thin_device_rect);
                if thin {
                    self.pixmap.fill_path(
                        &PathBuilder::from_rect(rect),
                        &paint,
                        FillRule::Winding,
                        self.skia_transform(),
                        self.clip.is_some().then_some(&self.mask),
                    );
                } else {
                    self.pixmap.fill_rect(
                        rect,
                        &paint,
                        self.skia_transform(),
                        self.clip.is_some().then_some(&self.mask),
                    );
                }
            }
        } else {
            let path = try_ret!(shape_to_path(shape));
            self.pixmap.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                self.skia_transform(),
                self.clip.is_some().then_some(&self.mask),
            );
        }
    }

    fn fill_recorded_path<'b>(
        &mut self,
        path: &Path,
        bounds: Rect,
        brush: impl Into<BrushRef<'b>>,
        _blur_radius: f64,
    ) {
        let paint = try_ret!(brush_to_paint(brush));
        self.mark_drawn_rect_inflated(bounds, self.device_transform(), 2.0);
        self.pixmap.fill_path(
            path,
            &paint,
            FillRule::Winding,
            self.skia_transform(),
            self.clip.is_some().then_some(&self.mask),
        );
    }
}

fn colorize_pixmap<'b>(
    pixmap: &Pixmap,
    brush: Option<impl Into<BrushRef<'b>>>,
) -> Option<Arc<Pixmap>> {
    let paint = brush.and_then(|brush| brush_to_paint(brush))?;
    let mut colored_bg = Pixmap::new(pixmap.width(), pixmap.height())?;
    colored_bg.fill_rect(
        tiny_skia::Rect::from_xywh(0.0, 0.0, pixmap.width() as f32, pixmap.height() as f32)?,
        &paint,
        Transform::identity(),
        None,
    );

    let mask = Mask::from_pixmap(pixmap.as_ref(), MaskType::Alpha);
    colored_bg.apply_mask(&mask);
    Some(Arc::new(colored_bg))
}

/// The uncoloured raster to draw `svg` from at `width` by `height` pixels, from the cache or made
/// and cached. The cache keeps one raster per svg and pixel size.
fn svg_raster(
    cache_color: CacheColor,
    svg: &floem_renderer::Svg<'_>,
    width: u32,
    height: u32,
) -> Option<Arc<Pixmap>> {
    let key = (svg.hash.to_owned(), width, height);
    if let Some(pixmap) = SVG_CACHE.with_borrow_mut(|cache| {
        cache.get_mut(&key).map(|(color, pixmap)| {
            *color = cache_color;
            pixmap.clone()
        })
    }) {
        return Some(pixmap);
    }

    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    let svg_transform = tiny_skia::Transform::from_scale(
        width as f32 / svg.tree.size().width(),
        height as f32 / svg.tree.size().height(),
    );
    resvg::render(svg.tree, svg_transform, &mut pixmap.as_mut());
    let pixmap = Arc::new(pixmap);
    SVG_CACHE.with_borrow_mut(|cache| {
        cache.insert(key, (cache_color, pixmap.clone()));
    });
    Some(pixmap)
}

/// Drops the cached rasters no draw marked with `cache_color`, the frame that just ended.
fn sweep_image_caches(cache_color: CacheColor) {
    IMAGE_CACHE.with_borrow_mut(|ic| ic.retain(|_, (c, _)| *c == cache_color));
    SCALED_IMAGE_CACHE.with_borrow_mut(|ic| ic.retain(|_, (c, _)| *c == cache_color));
    SVG_CACHE.with_borrow_mut(|cache| cache.retain(|_, (c, _)| *c == cache_color));
}

pub struct TinySkiaRenderer<W> {
    /// The window's surface and its context, or `None` when rendering to memory.
    surface: Option<(Context<W>, Surface<W, W>)>,
    cache_color: CacheColor,
    recording: Recording,
    transform: Affine,
    window_scale: f64,
    capture: bool,
    layers: Vec<Layer>,
    last_presented_bounds: Option<Rect>,
    embolden: EmboldenRule,
}

impl<W: raw_window_handle::HasWindowHandle + raw_window_handle::HasDisplayHandle>
    TinySkiaRenderer<W>
{
    fn current_clip_path(&self, shape: &impl Shape) -> Option<ClipPath> {
        let path = shape_to_path(shape)?.transform(affine_to_skia(self.transform))?;
        Some(ClipPath {
            path,
            rect: self.transform.transform_rect_bbox(shape.bounding_box()),
            simple_rect: transformed_axis_aligned_rect(shape, self.transform),
        })
    }

    fn clear_root_layer(&mut self) {
        let first_layer = &mut self.layers[0];
        first_layer.pixmap.fill(tiny_skia::Color::TRANSPARENT);
        first_layer.base_clip = None;
        first_layer.clip = None;
        first_layer.simple_clip = None;
        first_layer.draw_bounds = None;
        first_layer.transform = Affine::IDENTITY;
        first_layer.mask.clear();
    }

    fn brush_to_owned<'b>(&self, brush: impl Into<BrushRef<'b>>) -> Option<peniko::Brush> {
        match brush.into() {
            BrushRef::Solid(color) => Some(peniko::Brush::Solid(color)),
            BrushRef::Gradient(gradient) => Some(peniko::Brush::Gradient(gradient.clone())),
            BrushRef::Image(_) => None,
        }
    }

    fn replay_layer(
        recorded: &RecordedLayer,
        raster: &mut Layer,
        inherited_clips: &[ClipPath],
        width: u32,
        height: u32,
    ) {
        let mut active_clips = inherited_clips.to_vec();

        for command in &recorded.commands {
            match command {
                RecordedCommand::PushClip(clip) => {
                    active_clips.push(clip.clone());
                    raster.intersect_clip_path(clip);
                }
                RecordedCommand::PopClip => {
                    active_clips.pop();
                    raster.rebuild_clip_mask(&active_clips);
                }
                RecordedCommand::FillRect {
                    rect,
                    brush,
                    transform,
                    blur_radius,
                } => {
                    raster.transform = *transform;
                    raster.fill(rect, brush, *blur_radius);
                }
                RecordedCommand::FillPath {
                    path,
                    bounds,
                    brush,
                    transform,
                    blur_radius,
                } => {
                    raster.transform = *transform;
                    raster.fill_recorded_path(path, *bounds, brush, *blur_radius);
                }
                RecordedCommand::StrokePath {
                    path,
                    bounds,
                    brush,
                    stroke,
                    transform,
                } => {
                    raster.transform = *transform;
                    raster.stroke_recorded_path(path, *bounds, brush, stroke);
                }
                RecordedCommand::DrawPixmapDirect {
                    pixmap,
                    x,
                    y,
                    transform,
                    quality,
                } => {
                    raster.render_pixmap_direct(pixmap, *x, *y, *transform, *quality);
                }
                RecordedCommand::DrawPixmapRect {
                    pixmap,
                    rect,
                    transform,
                    quality,
                } => {
                    raster.render_pixmap_rect(pixmap, *rect, *transform, *quality);
                }
                RecordedCommand::Layer(layer) => {
                    let Some(clip) = layer.clip.clone() else {
                        continue;
                    };
                    let Ok(mut child) = Layer::new_with_base_clip(
                        layer.blend_mode,
                        layer.alpha,
                        clip,
                        width,
                        height,
                    ) else {
                        continue;
                    };
                    child.rebuild_clip_mask(&active_clips);
                    Self::replay_layer(layer, &mut child, &active_clips, width, height);
                    apply_layer(&child, raster);
                }
            }
        }
    }

    fn replay_recording(&mut self) {
        self.clear_root_layer();
        let width = self.layers[0].pixmap.width();
        let height = self.layers[0].pixmap.height();
        let raster = &mut self.layers[0];
        Self::replay_layer(self.recording.root(), raster, &[], width, height);
    }

    pub fn new(
        window: W,
        width: u32,
        height: u32,
        scale: f64,
        font_embolden: FontEmbolden,
    ) -> Result<Self>
    where
        W: Clone,
    {
        let context = Context::new(window.clone())
            .map_err(|err| anyhow!("unable to create context: {}", err))?;
        let mut surface = Surface::new(&context, window)
            .map_err(|err| anyhow!("unable to create surface: {}", err))?;
        surface
            .resize(
                NonZeroU32::new(width).unwrap_or(NonZeroU32::new(1).unwrap()),
                NonZeroU32::new(height).unwrap_or(NonZeroU32::new(1).unwrap()),
            )
            .map_err(|_| anyhow!("failed to resize surface"))?;
        let mut renderer = Self::new_offscreen(width, height, scale, font_embolden)?;
        renderer.surface = Some((context, surface));
        Ok(renderer)
    }

    /// A renderer with no window: each frame renders into memory, and `finish` returns it as an
    /// image.
    pub fn new_offscreen(
        width: u32,
        height: u32,
        scale: f64,
        font_embolden: FontEmbolden,
    ) -> Result<Self> {
        let main_layer = Layer::new_root(width, height)?;
        Ok(Self {
            surface: None,
            recording: Recording::new(),
            transform: Affine::IDENTITY,
            window_scale: scale,
            capture: false,
            cache_color: CacheColor(false),
            layers: vec![main_layer],
            last_presented_bounds: None,
            embolden: font_embolden.into(),
        })
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f64) {
        if width != self.layers[0].pixmap.width() || height != self.layers[0].pixmap.height() {
            if let Some((_, surface)) = &mut self.surface {
                surface
                    .resize(
                        NonZeroU32::new(width).unwrap_or(NonZeroU32::new(1).unwrap()),
                        NonZeroU32::new(height).unwrap_or(NonZeroU32::new(1).unwrap()),
                    )
                    .expect("failed to resize surface");
            }
            self.layers[0] = Layer::new_root(width, height).expect("unable to create layer");
            self.last_presented_bounds = None;
        }
        self.window_scale = scale;
    }

    pub fn set_scale(&mut self, scale: f64) {
        self.window_scale = scale;
    }

    pub fn size(&self) -> Size {
        Size::new(
            self.layers[0].pixmap.width() as f64,
            self.layers[0].pixmap.height() as f64,
        )
    }
}

fn to_color(color: Color) -> tiny_skia::Color {
    let c = color.to_rgba8();
    tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a)
}

fn to_point(point: Point) -> tiny_skia::Point {
    tiny_skia::Point::from_xy(point.x as f32, point.y as f32)
}

fn is_axis_aligned(transform: Affine) -> bool {
    let coeffs = transform.as_coeffs();
    coeffs[1] == 0.0 && coeffs[2] == 0.0
}

fn affine_scale_components(transform: Affine) -> (f64, f64, f64) {
    let coeffs = transform.as_coeffs();
    let scale_x = coeffs[0].hypot(coeffs[1]);
    let scale_y = coeffs[2].hypot(coeffs[3]);
    let uniform = (scale_x + scale_y) * 0.5;
    (scale_x, scale_y, uniform)
}

fn normalize_affine(transform: Affine, include_translation: bool) -> Affine {
    let coeffs = transform.as_coeffs();
    let (scale_x, scale_y, _) = affine_scale_components(transform);
    let tx = if include_translation { coeffs[4] } else { 0.0 };
    let ty = if include_translation { coeffs[5] } else { 0.0 };
    Affine::new([
        if scale_x != 0.0 {
            coeffs[0] / scale_x
        } else {
            0.0
        },
        if scale_x != 0.0 {
            coeffs[1] / scale_x
        } else {
            0.0
        },
        if scale_y != 0.0 {
            coeffs[2] / scale_y
        } else {
            0.0
        },
        if scale_y != 0.0 {
            coeffs[3] / scale_y
        } else {
            0.0
        },
        tx,
        ty,
    ])
}

fn transformed_axis_aligned_rect(shape: &impl Shape, transform: Affine) -> Option<Rect> {
    let rect = shape.as_rect()?;
    is_axis_aligned(transform).then(|| transform.transform_rect_bbox(rect))
}

fn nearly_integral(value: f64) -> Option<i32> {
    let rounded = value.round();
    ((value - rounded).abs() <= 1e-6).then_some(rounded as i32)
}

fn integer_translation(transform: Affine, x: f64, y: f64) -> Option<(i32, i32)> {
    let coeffs = transform.as_coeffs();
    (coeffs[0] == 1.0 && coeffs[1] == 0.0 && coeffs[2] == 0.0 && coeffs[3] == 1.0).then_some((
        nearly_integral(x + coeffs[4])?,
        nearly_integral(y + coeffs[5])?,
    ))
}

fn image_quality_to_filter_quality(quality: ImageQuality) -> FilterQuality {
    match quality {
        ImageQuality::Low => FilterQuality::Nearest,
        ImageQuality::Medium | ImageQuality::High => FilterQuality::Bilinear,
    }
}

fn axis_aligned_device_placement(rect: Rect, transform: Affine) -> Option<(f32, f32, u32, u32)> {
    if !is_axis_aligned(transform) {
        return None;
    }

    let device_rect = transform.transform_rect_bbox(rect);
    let width = nearly_integral(device_rect.width())?;
    let height = nearly_integral(device_rect.height())?;
    (width > 0 && height > 0).then_some((
        device_rect.x0 as f32,
        device_rect.y0 as f32,
        width as u32,
        height as u32,
    ))
}

fn cache_scaled_pixmap(
    cache_color: CacheColor,
    cache_key: ScaledImageCacheKey,
    pixmap: &Pixmap,
    quality: ImageQuality,
) -> Option<Arc<Pixmap>> {
    if let Some(cached) = SCALED_IMAGE_CACHE.with_borrow_mut(|cache| {
        cache.get_mut(&cache_key).map(|(color, pixmap)| {
            *color = cache_color;
            pixmap.clone()
        })
    }) {
        return Some(cached);
    }

    let mut scaled = Pixmap::new(cache_key.width, cache_key.height)?;
    let paint = PixmapPaint {
        opacity: 1.0,
        blend_mode: tiny_skia::BlendMode::SourceOver,
        quality: image_quality_to_filter_quality(quality),
    };
    let transform = Transform::from_scale(
        cache_key.width as f32 / pixmap.width() as f32,
        cache_key.height as f32 / pixmap.height() as f32,
    );
    scaled.draw_pixmap(0, 0, pixmap.as_ref(), &paint, transform, None);

    let scaled = Arc::new(scaled);
    SCALED_IMAGE_CACHE.with_borrow_mut(|cache| {
        cache.insert(cache_key, (cache_color, scaled.clone()));
    });
    Some(scaled)
}

fn mul_div_255(value: u8, factor: u8) -> u8 {
    (((value as u16 * factor as u16) + 127) / 255) as u8
}

fn scale_premultiplied_color(color: PremultipliedColorU8, alpha: u8) -> PremultipliedColorU8 {
    if alpha == 255 {
        return color;
    }

    PremultipliedColorU8::from_rgba(
        mul_div_255(color.red(), alpha),
        mul_div_255(color.green(), alpha),
        mul_div_255(color.blue(), alpha),
        mul_div_255(color.alpha(), alpha),
    )
    .expect("scaled premultiplied color must remain premultiplied")
}

fn blend_source_over(src: PremultipliedColorU8, dst: PremultipliedColorU8) -> PremultipliedColorU8 {
    if src.alpha() == 255 {
        return src;
    }
    if src.alpha() == 0 {
        return dst;
    }

    let inv_alpha = 255 - src.alpha();
    PremultipliedColorU8::from_rgba(
        src.red().saturating_add(mul_div_255(dst.red(), inv_alpha)),
        src.green()
            .saturating_add(mul_div_255(dst.green(), inv_alpha)),
        src.blue()
            .saturating_add(mul_div_255(dst.blue(), inv_alpha)),
        src.alpha()
            .saturating_add(mul_div_255(dst.alpha(), inv_alpha)),
    )
    .expect("source-over premultiplied blend must remain premultiplied")
}

impl<W: raw_window_handle::HasWindowHandle + raw_window_handle::HasDisplayHandle> Renderer
    for TinySkiaRenderer<W>
{
    fn begin(&mut self, capture: bool) {
        self.capture = capture;
        assert!(self.layers.len() == 1);
        self.transform = Affine::IDENTITY;
        self.recording.clear();
        self.clear_root_layer();
    }

    fn stroke<'b, 's>(
        &mut self,
        shape: &impl Shape,
        brush: impl Into<BrushRef<'b>>,
        stroke: &'s peniko::kurbo::Stroke,
    ) {
        let Some(brush) = self.brush_to_owned(brush) else {
            return;
        };
        let Some(path) = shape_to_path(shape) else {
            return;
        };
        self.recording.stroke_path(
            path,
            shape.bounding_box(),
            brush,
            stroke.clone(),
            self.transform,
        );
    }

    fn fill<'b>(&mut self, shape: &impl Shape, brush: impl Into<BrushRef<'b>>, blur_radius: f64) {
        let Some(brush) = self.brush_to_owned(brush) else {
            return;
        };
        if let Some(rect) = shape.as_rect() {
            self.recording
                .fill_rect(rect, brush, self.transform, blur_radius);
        } else if let Some(path) = shape_to_path(shape) {
            self.recording.fill_path(
                path,
                shape.bounding_box(),
                brush,
                self.transform,
                blur_radius,
            );
        }
    }

    fn draw_glyphs<'a>(
        &mut self,
        origin: Point,
        props: &GlyphRunProps<'a>,
        glyphs: impl Iterator<Item = ParleyGlyph> + 'a,
    ) {
        let font = &props.font;
        let text_transform = self.transform * props.transform;
        let (_, _, raster_scale) = affine_scale_components(text_transform);
        let transform = normalize_affine(text_transform, false);
        let raster_origin = transform.inverse() * (text_transform * origin);
        let brush_color = match &props.brush {
            peniko::Brush::Solid(color) => Color::from(*color),
            _ => return,
        };
        let font_ref = match FontRef::from_index(font.data.data(), font.index as usize) {
            Some(f) => f,
            None => return,
        };
        let font_blob_id = font.data.id();
        let skew = props.slant_degrees();
        let instance = FONT_INSTANCES.with_borrow_mut(|fi| fi.get(props.normalized_coords));
        let scaled_font_size = props.font_size * raster_scale as f32;
        let scaled_embolden = self
            .embolden
            .strength(scaled_font_size, raster_scale, brush_color);

        for glyph in glyphs {
            let glyph_x = (raster_origin.x + glyph.x as f64 * raster_scale) as f32;
            let glyph_y = (raster_origin.y + glyph.y as f64 * raster_scale) as f32;
            let (cache_key, new_x, new_y) = GlyphCacheKey::new(
                font_blob_id,
                font.index,
                glyph.id as u16,
                scaled_font_size,
                glyph_x,
                glyph_y,
                props.hint,
                instance,
                scaled_embolden,
                props.synthetic_bold,
                skew,
            );

            let cached = cache_glyph(
                self.cache_color,
                cache_key,
                brush_color,
                &font_ref,
                scaled_font_size,
                props.hint,
                props.normalized_coords,
                scaled_embolden,
                props.synthetic_bold,
                skew,
                new_x,
                new_y,
            );

            if let Some(cached) = cached {
                let (x, y) = glyph_pixmap_origin(new_x, new_y, &cached);
                self.recording.draw_pixmap_direct(
                    cached.pixmap.clone(),
                    x,
                    y,
                    transform,
                    FilterQuality::Nearest,
                );
            }
        }
    }

    fn draw_img(&mut self, img: Img<'_>, rect: Rect) {
        let transform = self.transform;
        let pixmap = if let Some(pixmap) = IMAGE_CACHE.with_borrow_mut(|ic| {
            ic.get_mut(img.hash).map(|(color, pixmap)| {
                *color = self.cache_color;
                pixmap.clone()
            })
        }) {
            pixmap
        } else {
            let image_data = img.img.image.data.data();
            let mut pixmap = try_ret!(Pixmap::new(img.img.image.width, img.img.image.height));
            for (px, &[r, g, b, a]) in pixmap
                .pixels_mut()
                .iter_mut()
                .zip(image_data.as_chunks::<4>().0)
            {
                *px = tiny_skia::Color::from_rgba8(r, g, b, a)
                    .premultiply()
                    .to_color_u8();
            }

            let pixmap = Arc::new(pixmap);
            IMAGE_CACHE.with_borrow_mut(|ic| {
                ic.insert(img.hash.to_owned(), (self.cache_color, pixmap.clone()));
            });
            pixmap
        };

        let quality = img.img.sampler.quality;
        if let Some((draw_x, draw_y, width, height)) =
            axis_aligned_device_placement(rect, transform)
        {
            let filter_quality = image_quality_to_filter_quality(quality);
            let device_pixmap = if width == pixmap.width() && height == pixmap.height() {
                pixmap.clone()
            } else {
                let cache_key = ScaledImageCacheKey {
                    image_id: img.img.image.data.id(),
                    width,
                    height,
                    quality: quality as u8,
                };
                try_ret!(cache_scaled_pixmap(
                    self.cache_color,
                    cache_key,
                    &pixmap,
                    quality
                ))
            };
            self.recording.draw_pixmap_direct(
                device_pixmap,
                draw_x,
                draw_y,
                Affine::IDENTITY,
                filter_quality,
            );
            return;
        }

        self.recording
            .draw_pixmap_rect(pixmap, rect, transform, quality);
    }

    fn draw_svg<'b>(
        &mut self,
        svg: floem_renderer::Svg<'b>,
        rect: Rect,
        brush: Option<impl Into<BrushRef<'b>>>,
    ) {
        let coeffs = self.transform.as_coeffs();
        let scale_x = coeffs[0].hypot(coeffs[1]);
        let scale_y = coeffs[2].hypot(coeffs[3]);
        let width = (rect.width() * scale_x.abs()).round().max(1.0) as u32;
        let height = (rect.height() * scale_y.abs()).round().max(1.0) as u32;
        let transform = self.transform;

        let pixmap = try_ret!(svg_raster(self.cache_color, &svg, width, height));
        let final_pixmap = colorize_pixmap(&pixmap, brush).unwrap_or(pixmap);
        self.recording
            .draw_pixmap_rect(final_pixmap, rect, transform, ImageQuality::High);
    }

    fn set_transform(&mut self, cumulative_transform: Affine) {
        self.transform = cumulative_transform;
    }

    fn set_z_index(&mut self, _z_index: i32) {
        // FIXME: Remove this method?
    }

    fn clip(&mut self, shape: &impl Shape) {
        if let Some(clip) = self.current_clip_path(shape) {
            self.recording.push_clip(clip);
        }
    }

    fn clear_clip(&mut self) {
        self.recording.pop_clip();
    }

    fn finish(&mut self, pre_present: impl FnOnce()) -> FinishedFrame {
        // Remove cache entries which were not accessed.
        sweep_image_caches(self.cache_color);
        sweep_glyph_cache(self.cache_color, Instant::now());

        // Swap the cache color.
        self.cache_color = CacheColor(!self.cache_color.0);

        self.replay_recording();

        let Some((_, surface)) = self.surface.as_mut().filter(|_| !self.capture) else {
            let pixmap = &self.layers[0].pixmap;
            let data = pixmap.data().to_vec();
            return FinishedFrame::Captured(peniko::ImageBrush::new(ImageData {
                data: Blob::new(Arc::new(data)),
                format: peniko::ImageFormat::Rgba8,
                alpha_type: ImageAlphaType::AlphaPremultiplied,
                width: pixmap.width(),
                height: pixmap.height(),
            }));
        };

        let mut buffer = surface
            .buffer_mut()
            .expect("failed to get the surface buffer");

        let current_bounds = self.layers[0].draw_bounds;
        let full_bounds = Rect::new(
            0.0,
            0.0,
            self.layers[0].pixmap.width() as f64,
            self.layers[0].pixmap.height() as f64,
        );
        let copy_bounds = if buffer.age() == 0 {
            Some(full_bounds)
        } else {
            match (current_bounds, self.last_presented_bounds) {
                (Some(current), Some(previous)) => Some(current.union(previous)),
                (Some(current), None) => Some(current),
                (None, Some(previous)) => Some(previous),
                (None, None) => None,
            }
        };

        pre_present();
        if let Some(copy_bounds) = copy_bounds.and_then(rect_to_int_rect) {
            let x0 = copy_bounds.x().max(0) as u32;
            let y0 = copy_bounds.y().max(0) as u32;
            let x1 = (copy_bounds.x() + copy_bounds.width() as i32)
                .min(self.layers[0].pixmap.width() as i32) as u32;
            let y1 = (copy_bounds.y() + copy_bounds.height() as i32)
                .min(self.layers[0].pixmap.height() as i32) as u32;

            if x0 < x1 && y0 < y1 {
                let pixmap = &self.layers[0].pixmap;
                let width = pixmap.width() as usize;
                for y in y0 as usize..y1 as usize {
                    let row_start = y * width;
                    let src = &pixmap.pixels()[row_start + x0 as usize..row_start + x1 as usize];
                    let dst = &mut buffer[row_start + x0 as usize..row_start + x1 as usize];
                    for (out_pixel, pixel) in dst.iter_mut().zip(src.iter()) {
                        *out_pixel = ((pixel.red() as u32) << 16)
                            | ((pixel.green() as u32) << 8)
                            | (pixel.blue() as u32);
                    }
                }

                let damage = [softbuffer::Rect {
                    x: x0,
                    y: y0,
                    width: NonZeroU32::new(x1 - x0).unwrap(),
                    height: NonZeroU32::new(y1 - y0).unwrap(),
                }];
                buffer
                    .present_with_damage(&damage)
                    .expect("failed to present the surface buffer");
            } else {
                buffer
                    .present()
                    .expect("failed to present the surface buffer");
            }
        } else {
            buffer
                .present()
                .expect("failed to present the surface buffer");
        }

        self.last_presented_bounds = current_bounds;

        FinishedFrame::Presented
    }

    fn push_layer(
        &mut self,
        blend: impl Into<peniko::BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
    ) {
        let layer_transform = self.transform * transform;
        let Some(path) =
            shape_to_path(clip).and_then(|path| path.transform(affine_to_skia(layer_transform)))
        else {
            return;
        };
        self.recording.push_layer(
            blend.into(),
            alpha,
            ClipPath {
                path,
                rect: layer_transform.transform_rect_bbox(clip.bounding_box()),
                simple_rect: transformed_axis_aligned_rect(clip, layer_transform),
            },
        );
    }

    fn pop_layer(&mut self) {
        self.recording.pop_layer();
    }

    fn debug_info(&self) -> String {
        "name: tiny_skia".into()
    }
}

fn shape_to_path(shape: &impl Shape) -> Option<Path> {
    let mut builder = PathBuilder::new();
    for element in shape.path_elements(0.1) {
        match element {
            PathEl::ClosePath => builder.close(),
            PathEl::MoveTo(p) => builder.move_to(p.x as f32, p.y as f32),
            PathEl::LineTo(p) => builder.line_to(p.x as f32, p.y as f32),
            PathEl::QuadTo(p1, p2) => {
                builder.quad_to(p1.x as f32, p1.y as f32, p2.x as f32, p2.y as f32)
            }
            PathEl::CurveTo(p1, p2, p3) => builder.cubic_to(
                p1.x as f32,
                p1.y as f32,
                p2.x as f32,
                p2.y as f32,
                p3.x as f32,
                p3.y as f32,
            ),
        }
    }
    builder.finish()
}

/// tiny-skia 0.11's antialiased rect fill hits a `debug_assert!(false)` in `fill_dot8` for a rect
/// under 2 px wide that crosses a pixel boundary with no fully covered column, so such rects go
/// through the path fill instead.
fn is_thin_device_rect(rect: tiny_skia::Rect) -> bool {
    rect.width() < 2.0
}

fn brush_to_paint<'b>(brush: impl Into<BrushRef<'b>>) -> Option<Paint<'static>> {
    let shader = match brush.into() {
        BrushRef::Solid(c) => Shader::SolidColor(to_color(c)),
        BrushRef::Gradient(g) => {
            let stops = expand_gradient_stops(g);
            let spread_mode = to_spread_mode(g.extend);
            match g.kind {
                GradientKind::Linear(linear) => LinearGradient::new(
                    to_point(linear.start),
                    to_point(linear.end),
                    stops,
                    spread_mode,
                    Transform::identity(),
                )?,
                GradientKind::Radial(RadialGradientPosition {
                    start_center,
                    start_radius: _,
                    end_center,
                    end_radius,
                }) => {
                    // FIXME: Doesn't use `start_radius`
                    RadialGradient::new(
                        to_point(start_center),
                        to_point(end_center),
                        end_radius,
                        stops,
                        spread_mode,
                        Transform::identity(),
                    )?
                }
                GradientKind::Sweep { .. } => return None,
            }
        }
        BrushRef::Image(_) => return None,
    };
    Some(Paint {
        shader,
        ..Default::default()
    })
}

const GRADIENT_TOLERANCE: f32 = 0.01;

fn expand_gradient_stops(gradient: &Gradient) -> Vec<GradientStop> {
    if gradient.stops.is_empty() {
        return Vec::new();
    }

    if gradient.stops.len() == 1 {
        let stop = &gradient.stops[0];
        let color = stop
            .color
            .to_alpha_color::<Srgb>()
            .convert::<peniko::color::Srgb>();
        return vec![GradientStop::new(
            stop.offset,
            alpha_color_to_tiny_skia(color),
        )];
    }

    let mut expanded = Vec::new();
    for segment in gradient.stops.windows(2) {
        let start = segment[0];
        let end = segment[1];
        if start.offset == end.offset {
            push_gradient_stop(
                &mut expanded,
                start.offset,
                start.color.to_alpha_color::<Srgb>(),
            );
            push_gradient_stop(
                &mut expanded,
                end.offset,
                end.color.to_alpha_color::<Srgb>(),
            );
            continue;
        }

        expand_gradient_segment(
            &mut expanded,
            start.offset,
            start.color,
            end.offset,
            end.color,
            gradient.interpolation_cs,
            gradient.hue_direction,
        );
    }

    expanded
}

fn expand_gradient_segment(
    expanded: &mut Vec<GradientStop>,
    start_offset: f32,
    start_color: DynamicColor,
    end_offset: f32,
    end_color: DynamicColor,
    interpolation_cs: ColorSpaceTag,
    hue_direction: HueDirection,
) {
    let push_sample =
        |expanded: &mut Vec<GradientStop>, t: f32, color: peniko::color::AlphaColor<Srgb>| {
            let offset = start_offset + (end_offset - start_offset) * t;
            push_gradient_stop(expanded, offset, color);
        };

    for (i, (t, color)) in color::gradient::<Srgb>(
        start_color,
        end_color,
        interpolation_cs,
        hue_direction,
        GRADIENT_TOLERANCE,
    )
    .enumerate()
    {
        if !expanded.is_empty() && i == 0 {
            continue;
        }
        push_sample(expanded, t, color.un_premultiply());
    }
}

fn push_gradient_stop(
    expanded: &mut Vec<GradientStop>,
    offset: f32,
    color: peniko::color::AlphaColor<Srgb>,
) {
    let tiny_color = alpha_color_to_tiny_skia(color);
    if let Some(previous) = expanded.last()
        && previous == &GradientStop::new(offset, tiny_color)
    {
        return;
    }
    expanded.push(GradientStop::new(offset, tiny_color));
}

fn alpha_color_to_tiny_skia(color: peniko::color::AlphaColor<Srgb>) -> tiny_skia::Color {
    let color = color.to_rgba8();
    tiny_skia::Color::from_rgba8(color.r, color.g, color.b, color.a)
}

fn to_spread_mode(extend: Extend) -> SpreadMode {
    match extend {
        Extend::Pad => SpreadMode::Pad,
        Extend::Repeat => SpreadMode::Repeat,
        Extend::Reflect => SpreadMode::Reflect,
    }
}

fn to_skia_rect(rect: Rect) -> Option<tiny_skia::Rect> {
    tiny_skia::Rect::from_ltrb(
        rect.x0 as f32,
        rect.y0 as f32,
        rect.x1 as f32,
        rect.y1 as f32,
    )
}

fn rect_to_int_rect(rect: Rect) -> Option<IntRect> {
    IntRect::from_ltrb(
        rect.x0.floor() as i32,
        rect.y0.floor() as i32,
        rect.x1.ceil() as i32,
        rect.y1.ceil() as i32,
    )
}

type TinyBlendMode = tiny_skia::BlendMode;

enum BlendStrategy {
    /// Can be directly mapped to a tiny-skia blend mode
    SinglePass(TinyBlendMode),
    /// Requires multiple operations
    MultiPass {
        first_pass: TinyBlendMode,
        second_pass: TinyBlendMode,
    },
}

fn determine_blend_strategy(peniko_mode: &BlendMode) -> BlendStrategy {
    match (peniko_mode.mix, peniko_mode.compose) {
        (Mix::Normal, compose) => BlendStrategy::SinglePass(compose_to_tiny_blend_mode(compose)),

        (mix, Compose::SrcOver) => BlendStrategy::SinglePass(mix_to_tiny_blend_mode(mix)),

        (mix, compose) => BlendStrategy::MultiPass {
            first_pass: compose_to_tiny_blend_mode(compose),
            second_pass: mix_to_tiny_blend_mode(mix),
        },
    }
}

fn compose_to_tiny_blend_mode(compose: Compose) -> TinyBlendMode {
    match compose {
        Compose::Clear => TinyBlendMode::Clear,
        Compose::Copy => TinyBlendMode::Source,
        Compose::Dest => TinyBlendMode::Destination,
        Compose::SrcOver => TinyBlendMode::SourceOver,
        Compose::DestOver => TinyBlendMode::DestinationOver,
        Compose::SrcIn => TinyBlendMode::SourceIn,
        Compose::DestIn => TinyBlendMode::DestinationIn,
        Compose::SrcOut => TinyBlendMode::SourceOut,
        Compose::DestOut => TinyBlendMode::DestinationOut,
        Compose::SrcAtop => TinyBlendMode::SourceAtop,
        Compose::DestAtop => TinyBlendMode::DestinationAtop,
        Compose::Xor => TinyBlendMode::Xor,
        Compose::Plus => TinyBlendMode::Plus,
        Compose::PlusLighter => TinyBlendMode::Plus, // ??
    }
}

fn mix_to_tiny_blend_mode(mix: Mix) -> TinyBlendMode {
    match mix {
        Mix::Normal => TinyBlendMode::SourceOver,
        Mix::Multiply => TinyBlendMode::Multiply,
        Mix::Screen => TinyBlendMode::Screen,
        Mix::Overlay => TinyBlendMode::Overlay,
        Mix::Darken => TinyBlendMode::Darken,
        Mix::Lighten => TinyBlendMode::Lighten,
        Mix::ColorDodge => TinyBlendMode::ColorDodge,
        Mix::ColorBurn => TinyBlendMode::ColorBurn,
        Mix::HardLight => TinyBlendMode::HardLight,
        Mix::SoftLight => TinyBlendMode::SoftLight,
        Mix::Difference => TinyBlendMode::Difference,
        Mix::Exclusion => TinyBlendMode::Exclusion,
        Mix::Hue => TinyBlendMode::Hue,
        Mix::Saturation => TinyBlendMode::Saturation,
        Mix::Color => TinyBlendMode::Color,
        Mix::Luminosity => TinyBlendMode::Luminosity,
    }
}

fn layer_composite_rect(layer: &Layer, parent: &Layer) -> Option<IntRect> {
    let mut rect = Rect::from_origin_size(
        Point::ZERO,
        Size::new(layer.pixmap.width() as f64, layer.pixmap.height() as f64),
    );

    rect = rect.intersect(layer.draw_bounds?);

    if let Some(layer_clip) = layer.clip {
        rect = rect.intersect(layer_clip);
    }

    if let Some(parent_clip) = parent.clip {
        rect = rect.intersect(parent_clip);
    }

    if rect.is_zero_area() {
        return None;
    }

    rect_to_int_rect(rect)
}

fn draw_layer_pixmap(
    pixmap: &Pixmap,
    x: i32,
    y: i32,
    parent: &mut Layer,
    blend_mode: TinyBlendMode,
    alpha: f32,
) {
    parent.mark_drawn_device_rect(Rect::new(
        x as f64,
        y as f64,
        (x + pixmap.width() as i32) as f64,
        (y + pixmap.height() as i32) as f64,
    ));

    let paint = PixmapPaint {
        opacity: alpha,
        blend_mode,
        quality: FilterQuality::Nearest,
    };

    parent.pixmap.draw_pixmap(
        x,
        y,
        pixmap.as_ref(),
        &paint,
        Transform::identity(),
        parent.clip.is_some().then_some(&parent.mask),
    );
}

fn draw_layer_region(
    parent: &mut Layer,
    pixmap: &Pixmap,
    composite_rect: IntRect,
    blend_mode: TinyBlendMode,
    alpha: f32,
) {
    let Some(cropped) = pixmap.clone_rect(composite_rect) else {
        return;
    };

    draw_layer_pixmap(
        &cropped,
        composite_rect.x(),
        composite_rect.y(),
        parent,
        blend_mode,
        alpha,
    );
}

fn apply_layer(layer: &Layer, parent: &mut Layer) {
    let Some(composite_rect) = layer_composite_rect(layer, parent) else {
        return;
    };

    match determine_blend_strategy(&layer.blend_mode) {
        BlendStrategy::SinglePass(blend_mode) => {
            draw_layer_region(
                parent,
                &layer.pixmap,
                composite_rect,
                blend_mode,
                layer.alpha,
            );
        }
        BlendStrategy::MultiPass {
            first_pass,
            second_pass,
        } => {
            let Some(original_parent) = parent.pixmap.clone_rect(composite_rect) else {
                return;
            };

            draw_layer_region(parent, &layer.pixmap, composite_rect, first_pass, 1.0);

            let Some(intermediate) = parent.pixmap.clone_rect(composite_rect) else {
                return;
            };

            draw_layer_pixmap(
                &original_parent,
                composite_rect.x(),
                composite_rect.y(),
                parent,
                TinyBlendMode::Source,
                1.0,
            );

            draw_layer_pixmap(
                &intermediate,
                composite_rect.x(),
                composite_rect.y(),
                parent,
                second_pass,
                1.0,
            );
        }
    }
}

fn affine_to_skia(affine: Affine) -> Transform {
    let transform = affine.as_coeffs();
    Transform::from_row(
        transform[0] as f32,
        transform[1] as f32,
        transform[2] as f32,
        transform[3] as f32,
        transform[4] as f32,
        transform[5] as f32,
    )
}

fn skia_transform(affine: Affine) -> Transform {
    affine_to_skia(affine)
}

#[cfg(test)]
mod tests {
    use super::*;
    use peniko::color::{ColorSpaceTag, HueDirection, palette::css};

    thread_local! {
        /// How many rects the paint fast path has drawn on this thread.
        pub(super) static PAINT_FAST_PATH_FILLS: std::cell::Cell<usize> =
            const { std::cell::Cell::new(0) };
    }

    fn paint_fast_path_fills() -> usize {
        PAINT_FAST_PATH_FILLS.with(|fills| fills.get())
    }

    const TRANSLUCENT_RED: Color = Color::from_rgba8(255, 0, 0, 128);

    /// Fills `rect` on a fresh 10 by 6 layer with `transform`, and with tiny-skia's path fill
    /// of the same rect in device space, and checks every pixel matches.
    fn assert_thin_rect_fills_like_the_path_fill(rect: Rect, transform: Affine) {
        let mut layer = make_layer(10, 6);
        layer.transform = transform;
        layer.fill(&rect, TRANSLUCENT_RED, 0.0);

        let mut expected = Pixmap::new(10, 6).expect("failed to create pixmap");
        let device_rect = to_skia_rect(transform.transform_rect_bbox(rect)).expect("a rect");
        expected.fill_path(
            &PathBuilder::from_rect(device_rect),
            &brush_to_paint(TRANSLUCENT_RED).expect("a paint"),
            FillRule::Winding,
            Transform::identity(),
            None,
        );

        for y in 0..6 {
            for x in 0..10 {
                let got = pixel_rgba(&layer, x, y);
                let idx = (y * 10 + x) as usize;
                let want = expected.pixels()[idx];
                let want = (want.red(), want.green(), want.blue(), want.alpha());
                assert!(
                    rgba_distance(got, want) <= 2,
                    "pixel ({x}, {y}) is {got:?}, the path fill gives {want:?}"
                );
            }
        }
    }

    #[test]
    fn a_thin_translucent_rect_at_identity_fills_like_the_path_fill() {
        assert_thin_rect_fills_like_the_path_fill(Rect::new(3.5, 1.0, 4.7, 4.0), Affine::IDENTITY);
    }

    #[test]
    fn a_thin_translucent_rect_under_an_offset_fills_like_the_path_fill() {
        assert_thin_rect_fills_like_the_path_fill(
            Rect::new(3.0, 1.0, 4.2, 4.0),
            Affine::translate((0.5, 0.0)),
        );
    }

    #[test]
    fn rects_two_device_pixels_wide_and_rects_thin_only_in_height_keep_the_paint_fast_path() {
        let gradient = Gradient::new_linear(Point::new(0.0, 0.0), Point::new(10.0, 0.0))
            .with_stops([(0.0, css::RED), (1.0, css::BLUE)]);
        let cases: [(&str, Rect, Affine, BrushRef<'_>); 4] = [
            (
                "a translucent solid 3 px wide",
                Rect::new(1.5, 1.0, 4.5, 4.0),
                Affine::IDENTITY,
                TRANSLUCENT_RED.into(),
            ),
            (
                "an opaque solid scaled to 4 px wide",
                Rect::new(0.5, 0.5, 2.5, 2.5),
                Affine::scale(2.0),
                Color::from_rgb8(255, 0, 0).into(),
            ),
            (
                "a gradient 3 px wide",
                Rect::new(1.5, 1.0, 4.5, 4.0),
                Affine::IDENTITY,
                (&gradient).into(),
            ),
            (
                "a translucent solid thin only in height",
                Rect::new(1.0, 1.5, 6.0, 2.7),
                Affine::IDENTITY,
                TRANSLUCENT_RED.into(),
            ),
        ];
        for (name, rect, transform, brush) in cases {
            let mut layer = make_layer(10, 6);
            layer.transform = transform;
            let before = paint_fast_path_fills();
            layer.fill(&rect, brush, 0.0);
            assert_eq!(
                paint_fast_path_fills(),
                before + 1,
                "{name} takes the paint fast path"
            );
        }
    }

    /// Creates a `Layer` directly without a window, for offscreen rendering.
    fn make_layer(width: u32, height: u32) -> Layer {
        Layer {
            pixmap: Pixmap::new(width, height).expect("failed to create pixmap"),
            base_clip: None,
            clip: None,
            simple_clip: None,
            draw_bounds: None,
            mask: Mask::new(width, height).expect("failed to create mask"),
            transform: Affine::IDENTITY,
            blend_mode: Mix::Normal.into(),
            alpha: 1.0,
        }
    }

    fn pixel_rgba(layer: &Layer, x: u32, y: u32) -> (u8, u8, u8, u8) {
        let idx = (y * layer.pixmap.width() + x) as usize;
        let pixel = layer.pixmap.pixels()[idx];
        (pixel.red(), pixel.green(), pixel.blue(), pixel.alpha())
    }

    fn rgba_distance(a: (u8, u8, u8, u8), b: (u8, u8, u8, u8)) -> u32 {
        a.0.abs_diff(b.0) as u32
            + a.1.abs_diff(b.1) as u32
            + a.2.abs_diff(b.2) as u32
            + a.3.abs_diff(b.3) as u32
    }

    fn interpolated_midpoint(
        start: peniko::color::DynamicColor,
        end: peniko::color::DynamicColor,
        color_space: ColorSpaceTag,
        hue_direction: HueDirection,
    ) -> (u8, u8, u8, u8) {
        let color = start
            .interpolate(end, color_space, hue_direction)
            .eval(0.5)
            .to_alpha_color::<Srgb>()
            .to_rgba8();
        (color.r, color.g, color.b, color.a)
    }

    #[test]
    fn render_pixmap_rect_uses_transform_and_mask() {
        let mut layer = make_layer(12, 12);
        layer.transform = Affine::translate((4.0, 0.0));
        layer.clip(&Rect::new(1.0, 0.0, 3.0, 4.0));

        let mut src = Pixmap::new(2, 2).expect("failed to create src pixmap");
        src.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));

        layer.render_pixmap_rect(
            &src,
            Rect::new(0.0, 0.0, 4.0, 4.0),
            layer.device_transform(),
            ImageQuality::Medium,
        );

        assert_eq!(pixel_rgba(&layer, 3, 1), (0, 0, 0, 0));
        assert_eq!(pixel_rgba(&layer, 4, 1), (0, 0, 0, 0));
        assert_eq!(pixel_rgba(&layer, 5, 1), (255, 0, 0, 255));
        assert_eq!(pixel_rgba(&layer, 6, 1), (255, 0, 0, 255));
        assert_eq!(pixel_rgba(&layer, 7, 1), (0, 0, 0, 0));
        assert_eq!(pixel_rgba(&layer, 8, 1), (0, 0, 0, 0));
    }

    #[test]
    fn render_pixmap_rect_detects_exact_device_blit_when_scale_cancels() {
        let rect = Rect::new(1.0, 2.0, 2.0, 3.0);
        let pixmap = Pixmap::new(2, 2).expect("failed to create src pixmap");
        let local_transform = Affine::translate((rect.x0, rect.y0)).then_scale_non_uniform(
            rect.width() / pixmap.width() as f64,
            rect.height() / pixmap.height() as f64,
        );
        let composite_transform = Affine::scale(2.0) * local_transform;

        assert_eq!(
            integer_translation(composite_transform, 0.0, 0.0),
            Some((1, 2))
        );
    }

    #[test]
    fn image_quality_low_maps_to_nearest_filtering() {
        assert_eq!(
            image_quality_to_filter_quality(ImageQuality::Low),
            FilterQuality::Nearest
        );
        assert_eq!(
            image_quality_to_filter_quality(ImageQuality::Medium),
            FilterQuality::Bilinear
        );
        assert_eq!(
            image_quality_to_filter_quality(ImageQuality::High),
            FilterQuality::Bilinear
        );
    }

    #[test]
    fn nested_layer_marks_parent_draw_bounds() {
        let mut root = make_layer(8, 8);
        let mut parent = make_layer(8, 8);
        let mut child = make_layer(8, 8);

        child.fill(
            &Rect::new(2.0, 2.0, 4.0, 4.0),
            Color::from_rgb8(255, 0, 0),
            0.0,
        );

        apply_layer(&child, &mut parent);
        assert!(parent.draw_bounds.is_some());

        apply_layer(&parent, &mut root);
        assert_eq!(pixel_rgba(&root, 3, 3), (255, 0, 0, 255));
    }

    #[test]
    fn render_pixmap_direct_blends_premultiplied_pixels() {
        let mut layer = make_layer(4, 4);
        layer
            .pixmap
            .fill(tiny_skia::Color::from_rgba8(0, 0, 255, 255));

        let mut src = Pixmap::new(1, 1).expect("failed to create src pixmap");
        src.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 128));

        layer.render_pixmap_direct(&src, 1.0, 1.0, Affine::IDENTITY, FilterQuality::Nearest);

        assert_eq!(pixel_rgba(&layer, 1, 1), (128, 0, 127, 255));
    }

    #[test]
    fn normalized_text_transform_keeps_translation_and_rotation_separate() {
        let transform = Affine::translate((30.0, 20.0))
            * Affine::rotate(std::f64::consts::FRAC_PI_2)
            * Affine::scale(2.0);

        let normalized = normalize_affine(transform, true);
        let (_, _, raster_scale) = affine_scale_components(transform);
        let device_origin = normalized * Point::new(5.0 * raster_scale, 0.0);

        assert!((device_origin.x - 30.0).abs() < 1e-6);
        assert!((device_origin.y - 30.0).abs() < 1e-6);
    }

    const VARIABLE_FONT: &[u8] = include_bytes!("../tests/fonts/NotoSansSubset-VF.ttf");
    /// The test font's weight 700, normalized.
    const BOLD: i16 = 9830;

    /// The pixels the glyph cache gives "G" from the variable test font.
    fn glyph_pixels(coords: &[i16], size: f32, embolden: f32) -> Vec<u8> {
        drawn_glyph_pixels(coords, size, embolden, CacheColor(false))
    }

    /// Draws "G" at 24 px, marking its cache entry with `cache_color`.
    fn glyph_pixels_touching(coords: &[i16], cache_color: CacheColor) -> Vec<u8> {
        drawn_glyph_pixels(coords, 24.0, 0.0, cache_color)
    }

    fn drawn_glyph_pixels(
        coords: &[i16],
        size: f32,
        embolden: f32,
        cache_color: CacheColor,
    ) -> Vec<u8> {
        let font_ref = FontRef::from_index(VARIABLE_FONT, 0).expect("the test font");
        let glyph_id = font_ref.charmap().map('G');
        let instance = FONT_INSTANCES.with_borrow_mut(|fi| fi.get(coords));
        let (key, x, y) = GlyphCacheKey::new(
            1, 0, glyph_id, size, 10.0, 20.0, false, instance, embolden, false, None,
        );
        let glyph = cache_glyph(
            cache_color,
            key,
            css::BLACK,
            &font_ref,
            size,
            false,
            coords,
            embolden,
            false,
            None,
            x,
            y,
        )
        .expect("a glyph");
        glyph.pixmap.data().to_vec()
    }

    /// Draws `a` then `b` and `b` then `a` on an empty cache, and checks each gets the same
    /// pixels both times and the two differ.
    fn assert_draw_order_invariant(a: impl Fn() -> Vec<u8>, b: impl Fn() -> Vec<u8>, what: &str) {
        GLYPH_CACHE.with_borrow_mut(|cache| cache.clear());
        let (a_first, b_second) = (a(), b());
        GLYPH_CACHE.with_borrow_mut(|cache| cache.clear());
        let (b_first, a_second) = (b(), a());
        assert_ne!(a_first, b_first, "{what}: the two rasters differ");
        assert!(
            a_first == a_second,
            "{what}: the first draw's pixels change with draw order"
        );
        assert!(
            b_first == b_second,
            "{what}: the second draw's pixels change with draw order"
        );
    }

    #[test]
    fn each_variable_font_instance_gets_its_own_pixels_whichever_draws_first() {
        assert_draw_order_invariant(
            || glyph_pixels(&[0], 24.0, 0.0),
            || glyph_pixels(&[BOLD], 24.0, 0.0),
            "regular and bold",
        );
    }

    #[test]
    fn each_embolden_strength_gets_its_own_pixels_whichever_draws_first() {
        // 12 px at scale 2 and 24 px at scale 1 rasterise at one size with different strengths.
        assert_draw_order_invariant(
            || glyph_pixels(&[0], 24.0, 0.8),
            || glyph_pixels(&[0], 24.0, 0.4),
            "two embolden strengths",
        );
    }

    #[test]
    fn identical_glyph_draws_share_a_key() {
        let instance = FontInstances::default().get(&[BOLD]);
        let key =
            || GlyphCacheKey::new(1, 0, 5, 24.0, 10.3, 20.7, false, instance, 0.4, false, None).0;
        assert!(key() == key());
    }

    const FIRA_SANS: &[u8] = include_bytes!("../../../examples/webgpu/fonts/FiraSans-Medium.ttf");

    /// Draws Fira Sans' "H" at 28 px with its origin at `(x, y)` on a cleared layer, as
    /// `draw_glyphs` places a cached glyph, and gives the left and bottom edges of its left
    /// stem as the coverage of the stem's edge pixels puts them.
    fn h_stem_edges(x: f32, y: f32) -> (f32, f32) {
        let font_ref = FontRef::from_index(FIRA_SANS, 0).expect("Fira Sans");
        let glyph_id = font_ref.charmap().map('H');
        let (key, bin_x, bin_y) =
            GlyphCacheKey::new(2, 0, glyph_id, 28.0, x, y, false, 0, 0.0, false, None);
        let glyph = cache_glyph(
            CacheColor(false),
            key,
            css::BLACK,
            &font_ref,
            28.0,
            false,
            &[],
            0.0,
            false,
            None,
            bin_x,
            bin_y,
        )
        .expect("a glyph");
        let mut layer = make_layer(80, 80);
        let (origin_x, origin_y) = glyph_pixmap_origin(bin_x, bin_y, &glyph);
        layer.render_pixmap_direct(
            &glyph.pixmap,
            origin_x,
            origin_y,
            Affine::IDENTITY,
            FilterQuality::Nearest,
        );
        let alpha = |px: u32, py: u32| f32::from(pixel_rgba(&layer, px, py).3) / 255.0;
        // The stem's middle column is the leftmost one that is fully covered somewhere.
        let stem = (0..80)
            .find(|&px| (0..80).any(|py| alpha(px, py) == 1.0))
            .expect("a stem")
            + 1;
        let row = (0..80)
            .find(|&py| alpha(stem, py) == 1.0)
            .expect("a stem row");
        let first = (0..80).find(|&px| alpha(px, row) > 0.0).expect("ink");
        let left = first as f32 + 1.0 - alpha(first, row);
        let last = (0..80)
            .rev()
            .find(|&py| alpha(stem, py) > 0.0)
            .expect("ink");
        let bottom = last as f32 + alpha(stem, last);
        (left, bottom)
    }

    #[test]
    fn a_glyph_sits_on_its_baseline_at_every_fractional_y() {
        for fract in [0.0, 0.25, 0.5, 0.75] {
            let baseline = 60.0 + fract;
            let (_, bottom) = h_stem_edges(20.0, baseline);
            assert!(
                (bottom - baseline).abs() <= 0.25,
                "an H on a baseline at {baseline} has its bottom edge at {bottom}"
            );
        }
    }

    #[test]
    fn a_glyph_moves_right_by_a_fractional_x() {
        let (whole, _) = h_stem_edges(20.0, 60.0);
        for fract in [0.25, 0.5, 0.75] {
            let (left, _) = h_stem_edges(20.0 + fract, 60.0);
            assert!(
                (left - whole - fract).abs() <= 0.25,
                "an H drawn {fract} right of x 20 has its left edge {} right of the whole \
                 pixel's",
                left - whole
            );
        }
    }

    /// A place in each of 16 parts of a pixel, and so none half way between two quarters.
    fn places_in_a_pixel() -> impl Iterator<Item = f32> {
        (0..16).map(|part| (part as f32 + 0.5) / 16.0)
    }

    #[test]
    fn a_glyph_is_drawn_on_average_where_it_is_asked_for() {
        let (whole_left, whole_bottom) = h_stem_edges(20.0, 60.0);
        let miss = |at: f32| {
            let (left, bottom) = h_stem_edges(20.0 + at, 60.0 + at);
            [left - whole_left - at, bottom - whole_bottom - at]
        };
        for (axis, name) in ["x", "y"].into_iter().enumerate() {
            let misses: Vec<f32> = places_in_a_pixel().map(|at| miss(at)[axis]).collect();
            let mean = misses.iter().sum::<f32>() / misses.len() as f32;
            assert!(
                mean.abs() < 0.02,
                "{name}: {mean} px off on average, {misses:?}"
            );
            assert!(
                misses.iter().all(|miss| miss.abs() < 0.13),
                "{name}: more than an eighth of a pixel off, {misses:?}"
            );
        }
    }

    #[test]
    fn a_glyph_a_hair_from_a_whole_pixel_is_drawn_on_it() {
        for off in [-0.01, 0.01] {
            assert_eq!(
                h_stem_edges(20.0 + off, 60.0 + off),
                h_stem_edges(20.0, 60.0)
            );
        }
    }

    #[test]
    fn draws_in_one_bin_share_a_key_and_rasterise_at_the_bin_position() {
        let (first, first_x, first_y) =
            GlyphCacheKey::new(1, 0, 5, 24.0, 10.13, 20.38, false, 0, 0.0, false, None);
        let (second, second_x, second_y) =
            GlyphCacheKey::new(1, 0, 5, 24.0, 10.37, 20.62, false, 0, 0.0, false, None);
        assert!(first == second, "one bin, one key");
        assert_eq!(
            ((first_x, first_y), (second_x, second_y)),
            ((10.25, 20.5), (10.25, 20.5)),
            "both rasterise at the bin's position"
        );
    }

    #[test]
    fn equal_coordinates_share_one_stored_instance() {
        let mut instances = FontInstances::default();
        let first = instances.get(&[BOLD, 0]);
        let second = instances.get(&[BOLD, 0]);
        assert_eq!(first, second);
        assert_eq!(instances.ids.len(), 1, "the second lookup stored again");
    }

    #[test]
    fn different_coordinates_get_different_instances() {
        let mut instances = FontInstances::default();
        let regular = instances.get(&[0]);
        let bold = instances.get(&[BOLD]);
        assert_ne!(regular, bold);
        assert_ne!(regular, 0, "0 is the default instance");
        assert_ne!(bold, 0, "0 is the default instance");
    }

    #[test]
    fn no_coordinates_give_the_default_instance_and_store_nothing() {
        let mut instances = FontInstances::default();
        assert_eq!(instances.get(&[]), 0);
        assert!(instances.ids.is_empty());
    }

    #[test]
    fn sweeping_an_instance_s_last_glyph_releases_the_instance() {
        GLYPH_CACHE.with_borrow_mut(|cache| cache.clear());
        FONT_INSTANCES.with_borrow_mut(|fi| *fi = FontInstances::default());
        let regular = glyph_pixels(&[0], 24.0, 0.0);
        let bold = glyph_pixels(&[BOLD], 24.0, 0.0);
        assert_ne!(regular, bold);
        let stored = || FONT_INSTANCES.with_borrow(|fi| fi.ids.len());
        assert_eq!(stored(), 2);

        // Both glyphs were drawn with CacheColor(false), so a sweep for that colour keeps them.
        let later = Instant::now() + GLYPH_CACHE_MIN_TTL * 2;
        sweep_glyph_cache(CacheColor(false), later);
        assert_eq!(stored(), 2, "a sweep released instances still in use");

        // Touch only the regular glyph with the other colour, then sweep for it.
        glyph_pixels_touching(&[0], CacheColor(true));
        sweep_glyph_cache(CacheColor(true), later);
        let ids: Vec<Box<[i16]>> =
            FONT_INSTANCES.with_borrow(|fi| fi.ids.keys().cloned().collect());
        assert_eq!(
            ids,
            vec![Box::from([0i16])],
            "bold's last glyph went, so its instance goes"
        );
    }

    #[test]
    fn a_released_instance_id_is_never_reused() {
        let mut instances = FontInstances::default();
        let bold = instances.get(&[BOLD]);
        instances.release_unused(std::iter::empty());
        assert!(instances.ids.is_empty());
        assert_ne!(instances.get(&[0]), bold);
    }

    #[test]
    fn glyph_cache_entries_get_a_minimum_ttl() {
        let now = Instant::now();
        let stale_but_recent = GlyphCacheEntry {
            cache_color: CacheColor(true),
            glyph: None,
            last_touched: now - Duration::from_millis(50),
        };
        let stale_and_old = GlyphCacheEntry {
            cache_color: CacheColor(true),
            glyph: None,
            last_touched: now - Duration::from_millis(150),
        };

        assert!(should_retain_glyph_entry(
            &stale_but_recent,
            CacheColor(false),
            now
        ));
        assert!(!should_retain_glyph_entry(
            &stale_and_old,
            CacheColor(false),
            now
        ));
        assert!(should_retain_glyph_entry(
            &stale_and_old,
            CacheColor(true),
            now
        ));
    }

    #[test]
    fn linear_gradient_honors_interpolation_color_space() {
        let mut layer = make_layer(101, 1);
        let gradient = Gradient::new_linear(Point::new(0.0, 0.0), Point::new(101.0, 0.0))
            .with_interpolation_cs(ColorSpaceTag::Oklab)
            .with_stops([(0.0, css::RED), (1.0, css::BLUE)]);

        layer.fill(&Rect::new(0.0, 0.0, 101.0, 1.0), &gradient, 0.0);

        let rendered = pixel_rgba(&layer, 50, 0);
        let expected_oklab = interpolated_midpoint(
            css::RED.into(),
            css::BLUE.into(),
            ColorSpaceTag::Oklab,
            HueDirection::Shorter,
        );
        let expected_srgb = interpolated_midpoint(
            css::RED.into(),
            css::BLUE.into(),
            ColorSpaceTag::Srgb,
            HueDirection::Shorter,
        );

        assert!(rgba_distance(rendered, expected_oklab) <= 10);
        assert!(rgba_distance(rendered, expected_srgb) >= 30);
    }

    #[test]
    fn linear_gradient_honors_hue_direction() {
        let mut layer = make_layer(101, 1);
        let gradient = Gradient::new_linear(Point::new(0.0, 0.0), Point::new(101.0, 0.0))
            .with_interpolation_cs(ColorSpaceTag::Oklch)
            .with_hue_direction(HueDirection::Longer)
            .with_stops([(0.0, css::RED), (1.0, css::BLUE)]);

        layer.fill(&Rect::new(0.0, 0.0, 101.0, 1.0), &gradient, 0.0);

        let rendered = pixel_rgba(&layer, 50, 0);
        let expected_longer = interpolated_midpoint(
            css::RED.into(),
            css::BLUE.into(),
            ColorSpaceTag::Oklch,
            HueDirection::Longer,
        );
        let expected_shorter = interpolated_midpoint(
            css::RED.into(),
            css::BLUE.into(),
            ColorSpaceTag::Oklch,
            HueDirection::Shorter,
        );

        assert!(rgba_distance(rendered, expected_longer) <= 10);
        assert!(rgba_distance(rendered, expected_shorter) >= 40);
    }

    /// A circle in a 24 by 24 viewport, so its raster differs at every size.
    const CIRCLE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><circle cx="12" cy="12" r="9"/></svg>"#;

    fn circle_tree() -> floem_renderer::usvg::Tree {
        floem_renderer::usvg::Tree::from_str(CIRCLE_SVG, &Default::default()).expect("an svg")
    }

    /// The raster a fresh cache gives `svg` at `size` pixels square.
    fn fresh_svg_raster(svg: &floem_renderer::Svg<'_>, size: u32) -> Arc<Pixmap> {
        SVG_CACHE.with_borrow_mut(|cache| cache.clear());
        let raster = svg_raster(CacheColor(false), svg, size, size).expect("a raster");
        SVG_CACHE.with_borrow_mut(|cache| cache.clear());
        raster
    }

    /// Ends a frame drawn with `cache_color`, as `finish` does, and gives the next frame's.
    fn end_frame(cache_color: CacheColor) -> CacheColor {
        sweep_image_caches(cache_color);
        CacheColor(!cache_color.0)
    }

    #[test]
    fn an_svg_drawn_small_then_large_gets_the_pixels_of_a_large_raster() {
        let tree = circle_tree();
        let svg = floem_renderer::Svg {
            tree: &tree,
            hash: b"circle",
        };
        let expected = fresh_svg_raster(&svg, 24);

        svg_raster(CacheColor(false), &svg, 2, 2).expect("a small raster");
        let next = end_frame(CacheColor(false));
        let large = svg_raster(next, &svg, 24, 24).expect("a large raster");
        assert_eq!(
            (large.width(), large.height()),
            (24, 24),
            "drawn at 24 px, from a 24 px raster"
        );
        assert!(
            large.data() == expected.data(),
            "the large draw has the pixels of a fresh 24 px raster"
        );
    }

    #[test]
    fn an_svg_drawn_at_one_size_in_each_frame_reuses_its_raster() {
        let tree = circle_tree();
        let svg = floem_renderer::Svg {
            tree: &tree,
            hash: b"circle",
        };
        SVG_CACHE.with_borrow_mut(|cache| cache.clear());

        let first = svg_raster(CacheColor(false), &svg, 16, 16).expect("a raster");
        let next = end_frame(CacheColor(false));
        let second = svg_raster(next, &svg, 16, 16).expect("a raster");
        assert!(
            Arc::ptr_eq(&first, &second),
            "the second frame reuses the raster"
        );
        let next = end_frame(next);
        let third = svg_raster(next, &svg, 16, 16).expect("a raster");
        assert!(
            Arc::ptr_eq(&first, &third),
            "the third frame reuses the raster"
        );
        assert!(
            second.data() == fresh_svg_raster(&svg, 16).data(),
            "with the pixels of a fresh raster"
        );
    }

    #[test]
    fn a_coloured_svg_drawn_small_then_large_gets_the_pixels_of_a_large_raster() {
        let tree = circle_tree();
        let svg = floem_renderer::Svg {
            tree: &tree,
            hash: b"circle",
        };
        let expected = colorize_pixmap(&fresh_svg_raster(&svg, 24), Some(css::RED))
            .expect("a coloured raster");

        let small = svg_raster(CacheColor(false), &svg, 2, 2).expect("a small raster");
        colorize_pixmap(&small, Some(css::RED)).expect("a coloured raster");
        let next = end_frame(CacheColor(false));
        let large = svg_raster(next, &svg, 24, 24).expect("a large raster");
        let coloured = colorize_pixmap(&large, Some(css::RED)).expect("a coloured raster");
        assert!(
            coloured.data() == expected.data(),
            "the coloured large draw has the pixels of a fresh coloured 24 px raster"
        );
    }

    #[test]
    fn an_svg_drawn_at_two_sizes_in_each_frame_keeps_a_raster_for_each() {
        let tree = circle_tree();
        let svg = floem_renderer::Svg {
            tree: &tree,
            hash: b"circle",
        };
        let (expected_small, expected_large) =
            (fresh_svg_raster(&svg, 8), fresh_svg_raster(&svg, 24));

        let first_small = svg_raster(CacheColor(false), &svg, 8, 8).expect("a raster");
        let first_large = svg_raster(CacheColor(false), &svg, 24, 24).expect("a raster");
        let next = end_frame(CacheColor(false));
        let second_small = svg_raster(next, &svg, 8, 8).expect("a raster");
        let second_large = svg_raster(next, &svg, 24, 24).expect("a raster");

        for (what, raster, expected) in [
            ("first frame, 8 px", &first_small, &expected_small),
            ("first frame, 24 px", &first_large, &expected_large),
            ("second frame, 8 px", &second_small, &expected_small),
            ("second frame, 24 px", &second_large, &expected_large),
        ] {
            assert!(
                raster.data() == expected.data(),
                "{what}: the pixels of a fresh raster at that size"
            );
        }
        assert!(
            Arc::ptr_eq(&first_small, &second_small) && Arc::ptr_eq(&first_large, &second_large),
            "the second frame reuses both rasters"
        );
    }

    #[test]
    fn a_frame_that_does_not_draw_an_svg_drops_its_raster() {
        let tree = circle_tree();
        let svg = floem_renderer::Svg {
            tree: &tree,
            hash: b"circle",
        };
        SVG_CACHE.with_borrow_mut(|cache| cache.clear());

        let first = svg_raster(CacheColor(false), &svg, 16, 16).expect("a raster");
        let undrawn = end_frame(CacheColor(false));
        let next = end_frame(undrawn);
        let again = svg_raster(next, &svg, 16, 16).expect("a raster");
        assert!(
            !Arc::ptr_eq(&first, &again),
            "after a frame that did not draw it, the svg is rasterised again"
        );
    }

    /// How far the drawn "I" leans to the right, in degrees: between the middle of its ink a
    /// quarter of the way down and three quarters of the way down.
    fn lean(pixels: &[u8]) -> f64 {
        let middle = |y: u32| {
            let (mut ink, mut moment) = (0.0, 0.0);
            for x in 0..SIZE {
                let alpha = f64::from(pixels[((y * SIZE + x) * 4 + 3) as usize]);
                ink += alpha;
                moment += alpha * f64::from(x);
            }
            (ink > 0.0).then_some(moment / ink)
        };
        let rows: Vec<u32> = (0..SIZE).filter(|&y| middle(y).is_some()).collect();
        assert!(rows.len() > 20, "the I is drawn over rows {rows:?}");
        let (upper, lower) = (rows[rows.len() / 4], rows[rows.len() * 3 / 4]);
        let run = middle(upper).unwrap() - middle(lower).unwrap();
        run.atan2(f64::from(lower - upper)).to_degrees()
    }

    fn slanted(degrees: f64) -> Option<Affine> {
        Some(Affine::skew(degrees.to_radians().tan(), 0.0))
    }

    const PLAIN: EmboldenRule = EmboldenRule::Fixed(0.0);

    /// The edges of an "I" drawn with its origin at (20, 80), from the coverage of the pixels
    /// across its middle and down its middle. `px` is its size in device pixels.
    #[derive(Clone, Copy, Debug)]
    struct Stem {
        left: f32,
        width: f32,
        top: f32,
        bottom: f32,
    }

    impl Stem {
        fn new(alpha: impl Fn(u32, u32) -> u8, px: f32) -> Self {
            let alpha = |x, y| f32::from(alpha(x, y)) / 255.0;
            // Half of Fira Sans' cap height up.
            let y = 80 - (px * 0.345) as u32;
            let first = (0..SIZE).find(|&x| alpha(x, y) > 0.0).expect("ink");
            let width = (0..SIZE).map(|x| alpha(x, y)).sum();
            let left = first as f32 + 1.0 - alpha(first, y);
            let x = (left + width / 2.0) as u32;
            let first = (0..SIZE).find(|&y| alpha(x, y) > 0.0).expect("ink");
            let last = (0..SIZE).rev().find(|&y| alpha(x, y) > 0.0).expect("ink");
            Self {
                left,
                width,
                top: first as f32 + 1.0 - alpha(x, first) / alpha(x, y),
                bottom: last as f32 + alpha(x, last) / alpha(x, y),
            }
        }
    }

    const SIZE: u32 = 100;

    struct NoWindow;

    impl raw_window_handle::HasWindowHandle for NoWindow {
        fn window_handle(
            &self,
        ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::Unavailable)
        }
    }

    impl raw_window_handle::HasDisplayHandle for NoWindow {
        fn display_handle(
            &self,
        ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::Unavailable)
        }
    }

    /// Fira Sans, the same font at each call, so that draws meet in the glyph cache.
    fn fira_sans() -> peniko::FontData {
        static FONT: std::sync::LazyLock<peniko::FontData> = std::sync::LazyLock::new(|| {
            peniko::FontData::new(peniko::Blob::new(Arc::new(FIRA_SANS.to_vec())), 0)
        });
        FONT.clone()
    }

    /// Fira Sans' "I" with its origin at (20, 80), as RGBA rows of a [`SIZE`] square.
    fn drawn_i(
        size: f32,
        scale: f64,
        embolden: EmboldenRule,
        color: Color,
        synthetic_bold: bool,
        glyph_transform: Option<Affine>,
    ) -> Vec<u8> {
        let font = fira_sans();
        let font_ref = FontRef::from_index(FIRA_SANS, 0).expect("Fira Sans");
        let props = GlyphRunProps::new(&font)
            .font_size(size)
            .brush(color)
            .glyph_transform(glyph_transform)
            .synthetic_bold(synthetic_bold);
        let glyph = ParleyGlyph {
            id: font_ref.charmap().map('I').into(),
            x: 0.0,
            y: 0.0,
            advance: 0.0,
        };
        let mut renderer =
            TinySkiaRenderer::<NoWindow>::new_offscreen(SIZE, SIZE, 1.0, FontEmbolden::Platform)
                .expect("a renderer");
        renderer.embolden = embolden;
        renderer.begin(true);
        renderer.set_transform(Affine::scale(scale));
        let origin = Point::new(20.0 / scale, 80.0 / scale);
        renderer.draw_glyphs(origin, &props, std::iter::once(glyph));
        let frame = renderer.finish(|| {}).captured().expect("a frame");
        frame.image.data.data().to_vec()
    }

    fn drawn_stem(
        size: f32,
        scale: f64,
        embolden: EmboldenRule,
        color: Color,
        synthetic_bold: bool,
    ) -> Stem {
        let frame = drawn_i(size, scale, embolden, color, synthetic_bold, None);
        Stem::new(
            |x, y| frame[((y * SIZE + x) * 4 + 3) as usize],
            size * scale as f32,
        )
    }

    #[test]
    fn synthetic_bold_thickens_a_stroke_by_skias_width() {
        // The width Skia adds at each size, as in floem_renderer's own test.
        for (size, scale, added) in [
            (9.0, 1.0, 0.375),
            (16.0, 1.0, 0.623_457),
            (36.0, 1.0, 1.125),
            (72.0, 1.0, 2.25),
            (18.0, 2.0, 1.125),
        ] {
            let regular = drawn_stem(size, scale, PLAIN, css::BLACK, false);
            let bold = drawn_stem(size, scale, PLAIN, css::BLACK, true);
            let grown = bold.width - regular.width;
            assert!(
                (grown - added).abs() < 0.03,
                "at {size} px and scale {scale} the stem grows by {grown}, not {added}"
            );
        }
    }

    #[test]
    fn synthetic_bold_grows_a_glyph_alike_on_each_side() {
        for (size, scale, each) in [(36.0, 1.0, 0.5625), (72.0, 1.0, 1.125), (18.0, 2.0, 0.5625)] {
            let regular = drawn_stem(size, scale, PLAIN, css::BLACK, false);
            let bold = drawn_stem(size, scale, PLAIN, css::BLACK, true);
            let right = |stem: Stem| stem.left + stem.width;
            let grown = [
                regular.left - bold.left,
                right(bold) - right(regular),
                regular.top - bold.top,
                bold.bottom - regular.bottom,
            ];
            assert!(
                grown.iter().all(|grown| (grown - each).abs() < 0.05),
                "at {size} px and scale {scale} the left, right, top and bottom edges move out \
                 by {grown:?}, not {each}"
            );
        }
    }

    #[test]
    fn synthetic_bold_adds_to_the_windows_embolden() {
        let window = drawn_stem(36.0, 1.0, EmboldenRule::Fixed(0.25), css::BLACK, false);
        let both = drawn_stem(36.0, 1.0, EmboldenRule::Fixed(0.25), css::BLACK, true);
        let (left, width) = (window.left - both.left, both.width - window.width);
        assert!(
            (left - 0.5625).abs() < 0.05 && (width - 1.125).abs() < 0.05,
            "in a window with an embolden of its own the stem grows by {width}, {left} of it left"
        );
    }

    #[test]
    fn synthetic_bold_keeps_the_slant() {
        let lean = |bold| {
            let frame = drawn_i(72.0, 1.0, PLAIN, css::BLACK, bold, slanted(14.0));
            // The middle and the amount of the ink in a row at half its height.
            let row = frame.chunks((SIZE * 4) as usize).nth(55).unwrap();
            let ink = row.chunks(4).map(|pixel| f64::from(pixel[3]) / 255.0);
            let amount: f64 = ink.clone().sum();
            let moment: f64 = ink.zip(0..).map(|(ink, x)| ink * f64::from(x)).sum();
            (lean(&frame), moment / amount, amount)
        };
        let ((regular, middle, thin), (bold, bold_middle, thick)) = (lean(false), lean(true));
        assert!(
            (regular - 14.0).abs() < 1.0 && (bold - regular).abs() < 0.5,
            "an I slanted by 14 degrees leans {regular}, and {bold} in bold"
        );
        let (moved, grown) = (bold_middle - middle, thick - thin);
        assert!(
            moved.abs() < 0.05 && (grown - 2.25).abs() < 0.05,
            "half way up the bold I is {grown} wider, not 2.25, and {moved} to the right"
        );
    }

    #[test]
    fn a_glyph_and_its_synthetic_bold_each_keep_their_pixels_whichever_draws_first() {
        assert_draw_order_invariant(
            || drawn_i(24.0, 1.0, PLAIN, css::BLACK, false, None),
            || drawn_i(24.0, 1.0, PLAIN, css::BLACK, true, None),
            "regular and synthetic bold",
        );
        // The same thickness in all, from two windows.
        assert_draw_order_invariant(
            || {
                drawn_i(
                    36.0,
                    1.0,
                    EmboldenRule::Fixed(0.5625),
                    css::BLACK,
                    false,
                    None,
                )
            },
            || drawn_i(36.0, 1.0, PLAIN, css::BLACK, true, None),
            "a window's embolden and synthetic bold",
        );
    }

    /// The variable test font's "G", drawn as a red color outline.
    const COLOR_FONT: &[u8] = include_bytes!("../tests/fonts/NotoSansSubset-COLR.ttf");

    #[test]
    fn a_color_glyph_is_neither_thickened_nor_moved() {
        let font_ref = FontRef::from_index(COLOR_FONT, 0).expect("the color test font");
        let glyph_id = font_ref.charmap().map('G');
        let drawn = |bold: f32| {
            let mut context = ScaleContext::new();
            let mut scaler = context.builder(font_ref).size(40.0).build();
            let offset = Vector::new(0.25, 0.0);
            let image = render_glyph(&mut scaler, glyph_id, offset, 0.0, bold, None);
            let image = image.expect("an image");
            let content = matches!(image.content, swash::scale::image::Content::Color);
            assert!(content, "a color glyph");
            let place = image.placement;
            (
                (place.left, place.top, place.width, place.height),
                image.data,
            )
        };
        assert!(
            drawn(synthetic_bold_strength(40.0)) == drawn(0.0),
            "a color glyph changes with synthetic bold"
        );
    }

    #[test]
    fn a_glyph_is_as_see_through_as_its_color() {
        let most_covered = |font: &[u8], char, alpha| {
            let font_ref = FontRef::from_index(font, 0).expect("a test font");
            let glyph_id = font_ref.charmap().map(char);
            let (key, x, y) =
                GlyphCacheKey::new(3, 0, glyph_id, 40.0, 0.0, 0.0, false, 0, 0.0, false, None);
            let color = css::BLACK.with_alpha(alpha);
            let glyph = cache_glyph(
                CacheColor(false),
                key,
                color,
                &font_ref,
                40.0,
                false,
                &[],
                0.0,
                false,
                None,
                x,
                y,
            )
            .expect("a glyph");
            glyph
                .pixmap
                .pixels()
                .iter()
                .map(|p| p.alpha())
                .max()
                .unwrap()
        };
        for (what, font, char) in [
            ("an outline", FIRA_SANS, 'H'),
            ("a color glyph", COLOR_FONT, 'G'),
        ] {
            GLYPH_CACHE.with_borrow_mut(|cache| cache.clear());
            let opaque = most_covered(font, char, 1.0);
            assert!(opaque > 250, "{what} is opaque: {opaque}");
            let see_through = most_covered(font, char, 0.4);
            assert!(
                see_through.abs_diff(102) < 2,
                "{what}: {see_through}, not 102"
            );
        }
    }

    /// How far the left, right, top and bottom edges of `thick` are outside those of `thin`.
    fn growth(thin: Stem, thick: Stem) -> [f32; 4] {
        [
            thin.left - thick.left,
            (thick.left + thick.width) - (thin.left + thin.width),
            thin.top - thick.top,
            thick.bottom - thin.bottom,
        ]
    }

    #[test]
    fn by_the_macos_rule_a_stroke_grows_by_its_size_on_screen_and_its_color() {
        let grey = Color::from_rgb8(0xab, 0xb2, 0xbf);
        for (size, scale, color, grown) in [
            (26.0, 1.0, css::BLACK, 0.304),
            (13.0, 2.0, css::BLACK, 0.304),
            (26.0, 1.0, grey, 0.564),
            (13.0, 2.0, grey, 0.564),
            (26.0, 1.0, css::WHITE, 0.6),
            (72.0, 1.0, css::BLACK, 0.6),
        ] {
            let thin = drawn_stem(size, scale, PLAIN, color, false);
            let thick = drawn_stem(size, scale, EmboldenRule::MacOs, color, false);
            let edges = growth(thin, thick);
            let expected = [grown / 2.0, grown / 2.0, grown, 0.0];
            assert!(
                edges
                    .iter()
                    .zip(expected)
                    .all(|(edge, expected)| (edge - expected).abs() < 0.04),
                "at {size} px and scale {scale} in {color:?} the left, right, top and bottom \
                 edges move out by {edges:?}, not {expected:?}"
            );
        }
    }

    #[test]
    fn an_amount_of_the_apps_own_grows_a_stroke_alike_to_the_left_and_right() {
        for (size, scale, each) in [(36.0, 1.0, 0.25), (18.0, 2.0, 0.5)] {
            let own = EmboldenRule::Fixed(0.25);
            let thin = drawn_stem(size, scale, PLAIN, css::WHITE, false);
            let thick = drawn_stem(size, scale, own, css::WHITE, false);
            let edges = growth(thin, thick);
            let expected = [each, each, 2.0 * each, 0.0];
            assert!(
                edges
                    .iter()
                    .zip(expected)
                    .all(|(edge, expected)| (edge - expected).abs() < 0.04),
                "at scale {scale} the left, right, top and bottom edges move out by {edges:?}, \
                 not {expected:?}"
            );
        }
    }

    #[test]
    fn synthetic_bold_comes_on_top_of_the_macos_rule() {
        let thin = drawn_stem(36.0, 1.0, PLAIN, css::BLACK, false);
        let thick = drawn_stem(36.0, 1.0, EmboldenRule::MacOs, css::BLACK, true);
        let edges = growth(thin, thick);
        // 36 px in black grow by 0.421, and a synthetic bold by 0.5625 on every side.
        let expected = [0.773, 0.773, 0.984, 0.5625];
        assert!(
            edges
                .iter()
                .zip(expected)
                .all(|(edge, expected)| (edge - expected).abs() < 0.04),
            "the left, right, top and bottom edges move out by {edges:?}, not {expected:?}"
        );
    }
}
