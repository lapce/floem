//! Text layout, shaping, and font management for Floem.
//!
//! This module provides the renderer-facing text vocabulary built on
//! [Parley](https://docs.rs/parley).
//!
//! # Re-exports
//!
//! [`FontStyle`] and [`FontWidth`] come from [`fontique`](https://docs.rs/fontique).

mod attrs;
mod embolden;

use peniko::{
    BrushRef, Fill, FontData, StyleRef,
    kurbo::{Affine, Point},
};

pub use attrs::{Attrs, AttrsList, AttrsOwned, DEFAULT_FAMILIES, FamilyOwned, LineHeightValue};
#[doc(hidden)]
pub use embolden::EmboldenRule;
pub use embolden::FontEmbolden;
pub use fontique::{FontStyle, FontWeight, FontWidth};
pub use parley::layout::Glyph;

// --- Brush type for Parley ---

/// A brush wrapper that satisfies Parley's `Brush` trait bound.
///
/// Parley requires its brush type to implement `Default + Clone`. This newtype
/// wraps [`peniko::Color`] and provides a `Default` of opaque black.
/// It is used internally to parameterise [`parley::layout::Layout<TextBrush>`]
/// and is not typically constructed by application code.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextBrush(pub peniko::Color);

impl Default for TextBrush {
    fn default() -> Self {
        TextBrush(peniko::Color::from_rgba8(0, 0, 0, 255))
    }
}

impl From<peniko::Color> for TextBrush {
    fn from(c: peniko::Color) -> Self {
        TextBrush(c)
    }
}

impl From<TextBrush> for peniko::Color {
    fn from(b: TextBrush) -> Self {
        b.0
    }
}

/// Variable font design-space coordinate.
pub type NormalizedCoord = i16;

/// Rendering properties shared by a glyph run.
#[derive(Clone, Debug)]
pub struct GlyphRunProps<'a> {
    pub font: FontData,
    pub font_size: f32,
    pub hint: bool,
    pub normalized_coords: &'a [NormalizedCoord],
    pub style: StyleRef<'a>,
    pub brush: BrushRef<'a>,
    pub brush_alpha: f32,
    pub transform: Affine,
    /// Applied to each glyph's outline, in the font's own space: y points up from the baseline.
    /// `Affine::skew(tan, 0.0)` with a positive `tan` so leans a glyph to the right.
    pub glyph_transform: Option<Affine>,
    /// Whether to thicken the glyphs, for bold text in a font that has no bold: each edge of a
    /// stroke moves outward by [`synthetic_bold_strength`]. vger and tiny-skia do; skia and
    /// vello draw the glyphs as they are.
    pub synthetic_bold: bool,
}

/// How far synthetic bold moves each edge of a glyph's strokes outward, for a font of
/// `font_size`, in the unit of `font_size`. A renderer gives it the size in device pixels.
///
/// Half of the width Skia, and so Chrome, adds: 1/24 of the size up to 9 px and 1/32 from 36 px,
/// and in between on the line from one to the other.
pub fn synthetic_bold_strength(font_size: f32) -> f32 {
    const SMALL: (f32, f32) = (9.0, 1.0 / 24.0);
    const LARGE: (f32, f32) = (36.0, 1.0 / 32.0);
    let along = ((font_size - SMALL.0) / (LARGE.0 - SMALL.0)).clamp(0.0, 1.0);
    font_size * (SMALL.1 + along * (LARGE.1 - SMALL.1)) / 2.0
}

impl<'a> GlyphRunProps<'a> {
    pub fn new(font: &FontData) -> Self {
        Self {
            font: font.clone(),
            font_size: 16.0,
            hint: false,
            normalized_coords: &[],
            style: Fill::NonZero.into(),
            brush: peniko::color::palette::css::BLACK.into(),
            brush_alpha: 1.0,
            transform: Affine::IDENTITY,
            glyph_transform: None,
            synthetic_bold: false,
        }
    }

    pub fn font(mut self, font: &FontData) -> Self {
        self.font = font.clone();
        self
    }

    pub fn font_size(mut self, font_size: f32) -> Self {
        self.font_size = font_size;
        self
    }

    pub fn hint(mut self, hint: bool) -> Self {
        self.hint = hint;
        self
    }

    pub fn normalized_coords(mut self, normalized_coords: &'a [NormalizedCoord]) -> Self {
        self.normalized_coords = normalized_coords;
        self
    }

    pub fn style(mut self, style: impl Into<StyleRef<'a>>) -> Self {
        self.style = style.into();
        self
    }

    pub fn brush(mut self, brush: impl Into<BrushRef<'a>>) -> Self {
        self.brush = brush.into();
        self
    }

    pub fn brush_alpha(mut self, brush_alpha: f32) -> Self {
        self.brush_alpha = brush_alpha;
        self
    }

    pub fn transform(mut self, transform: Affine) -> Self {
        self.transform = transform;
        self
    }

    pub fn glyph_transform(mut self, glyph_transform: Option<Affine>) -> Self {
        self.glyph_transform = glyph_transform;
        self
    }

    pub fn synthetic_bold(mut self, synthetic_bold: bool) -> Self {
        self.synthetic_bold = synthetic_bold;
        self
    }

    /// The angle in degrees by which [`glyph_transform`](Self::glyph_transform) leans the glyphs
    /// to the right, for a renderer that can slant a glyph but not transform it.
    pub fn slant_degrees(&self) -> Option<f32> {
        self.glyph_transform
            .map(|transform| transform.as_coeffs()[2].atan().to_degrees() as f32)
    }
}

pub trait GlyphDrawer {
    fn draw_glyphs<'a>(
        &mut self,
        origin: Point,
        props: &GlyphRunProps<'a>,
        glyphs: impl Iterator<Item = Glyph> + 'a,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    // -- TextBrush --

    #[test]
    fn text_brush_default_is_opaque_black() {
        let b = TextBrush::default();
        let c: peniko::Color = b.into();
        assert_eq!(c, peniko::Color::from_rgba8(0, 0, 0, 255));
    }

    #[test]
    fn text_glyphs_props_default_is_usable() {
        let font = FontData::new(peniko::Blob::new(std::sync::Arc::new([])), 0);
        let props = GlyphRunProps::new(&font);
        assert_eq!(props.font, font);
        assert_eq!(props.font_size, 16.0);
        assert_eq!(props.brush_alpha, 1.0);
        assert_eq!(props.transform, Affine::IDENTITY);
        assert!(props.normalized_coords.is_empty());
    }

    #[test]
    fn synthetic_bold_adds_the_width_skia_adds() {
        // (size, the whole width added), from kStdFakeBoldInterpKeys and
        // kStdFakeBoldInterpValues in Skia's SkTextFormatParams.h: 9 / 24, 36 / 32, 72 / 32, and
        // at 16 px 16 * (1/24 - 7/27 * (1/24 - 1/32)).
        for (size, width) in [
            (4.5, 0.1875),
            (9.0, 0.375),
            (16.0, 0.623_457),
            (36.0, 1.125),
            (72.0, 2.25),
        ] {
            let strength = synthetic_bold_strength(size);
            assert!(
                (2.0 * strength - width).abs() < 1e-5,
                "at {size} px: {strength} on each side, which should be half of {width}"
            );
        }
    }
}
