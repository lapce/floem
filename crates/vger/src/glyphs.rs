use crate::atlas::{Atlas, AtlasContent};
use linebender_resource_handle::Blob;
use rect_packer::Rect;
use std::collections::HashMap;

#[derive(Copy, Clone, Debug)]
pub struct AtlasInfo {
    pub rect: Option<Rect>,
    pub left: i32,
    pub top: i32,
    pub colored: bool,
}

pub enum PixelFormat {
    //TODO: add Rgb(currently we assume Rgba everywhere)
    Rgba,
}

pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: Blob<u8>,
    pub pixel_format: PixelFormat,
}

/// Rasterized glyph image data (replaces cosmic_text::SwashImage).
pub struct GlyphImage {
    pub data: Blob<u8>,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    /// true = color glyph (goes in color atlas), false = mask glyph (goes in mask atlas)
    pub colored: bool,
}

/// A font instance: one point in a variable font's design space, given by its normalized
/// variation coordinates. Get one from [`Vger::font_instance`](crate::Vger::font_instance) once per
/// run of glyphs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FontInstance(u64);

impl FontInstance {
    /// The default instance, for a run with no variation coordinates.
    pub const DEFAULT: Self = Self(0);
}

/// Everything that decides a rasterised glyph's pixels. Two glyphs with equal keys share one
/// cache entry, so a key must hold every input that changes the raster.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    /// The font file's blob id.
    pub font_blob_id: u64,
    /// The face's index in the font file.
    pub font_index: u32,
    pub glyph_id: u16,
    /// The scaled font size in device pixels, as [`f32::to_bits`].
    pub size_bits: u32,
    /// The quarter-pixel subpixel bin on each axis.
    pub subpx: (u8, u8),
    pub hint: bool,
    /// The embolden strength in device pixels, as [`f32::to_bits`].
    pub embolden_bits: u32,
    /// Whether the glyph is thickened for a bold its font does not have, on top of
    /// `embolden_bits`.
    pub synthetic_bold: bool,
    /// The synthetic skew angle in degrees, as [`f32::to_bits`].
    pub skew_bits: u32,
    pub instance: FontInstance,
}

/// Interns variation coordinates as [`FontInstance`]s.
#[derive(Default)]
struct FontInstances {
    ids: HashMap<Box<[i16]>, FontInstance>,
    last: u64,
}

impl FontInstances {
    fn get(&mut self, coords: &[i16]) -> FontInstance {
        if coords.is_empty() {
            return FontInstance::DEFAULT;
        }
        if let Some(instance) = self.ids.get(coords) {
            return *instance;
        }
        // Ids are never reused, so a key built before a clear can miss but never alias.
        self.last += 1;
        let instance = FontInstance(self.last);
        self.ids.insert(coords.into(), instance);
        instance
    }

    fn clear(&mut self) {
        self.ids.clear();
    }
}

const INITIAL_ATLAS_SIZE: u32 = 1024;
const MAX_ATLAS_SIZE: u32 = 4096;

pub struct GlyphCache {
    pub size: u32,
    max_size: u32,
    pub mask_atlas: Atlas,
    pub color_atlas: Atlas,
    glyph_infos: HashMap<GlyphKey, AtlasInfo>,
    instances: FontInstances,
    svg_infos: HashMap<Vec<u8>, HashMap<(u32, u32), AtlasInfo>>,
    img_infos: HashMap<Vec<u8>, AtlasInfo>,
    overflowed: bool,
    started_empty: bool,
}

impl GlyphCache {
    pub fn new(device: &wgpu::Device) -> Self {
        let size = INITIAL_ATLAS_SIZE;
        let max_size = device
            .limits()
            .max_texture_dimension_2d
            .min(MAX_ATLAS_SIZE)
            .max(size);
        Self {
            size,
            max_size,
            mask_atlas: Atlas::new(device, AtlasContent::Mask, size, size),
            color_atlas: Atlas::new(device, AtlasContent::Color, size, size),
            glyph_infos: HashMap::new(),
            instances: FontInstances::default(),
            img_infos: HashMap::new(),
            svg_infos: HashMap::new(),
            overflowed: false,
            started_empty: true,
        }
    }

    /// Whether a non-empty entry failed to fit in an atlas during the current frame and clearing
    /// or growing the atlas on the next [`check_usage`](Self::check_usage) can recover.
    pub fn atlas_overflowed(&self) -> bool {
        self.overflowed && (!self.started_empty || self.size < self.max_size)
    }

    fn is_empty(&self) -> bool {
        self.glyph_infos.is_empty() && self.img_infos.is_empty() && self.svg_infos.is_empty()
    }

    pub fn get_image_mask(&mut self, hash: &[u8], image_fn: impl FnOnce() -> Image) -> AtlasInfo {
        if let Some(info) = self.img_infos.get(hash) {
            return *info;
        }

        let image = image_fn();
        if image.width == 0 || image.height == 0 {
            let info = AtlasInfo {
                rect: None,
                left: 0,
                top: 0,
                colored: true,
            };
            self.img_infos.insert(hash.to_vec(), info);
            return info;
        }

        let rect = self
            .color_atlas
            .add_region(image.data.data(), image.width, image.height);
        let info = AtlasInfo {
            rect,
            left: 0,
            top: 0,
            colored: true,
        };
        if rect.is_some() {
            self.img_infos.insert(hash.to_vec(), info);
        } else {
            self.overflowed = true;
        }

        info
    }

    pub fn get_svg_mask(
        &mut self,
        hash: &[u8],
        width: u32,
        height: u32,
        image: impl FnOnce() -> Vec<u8>,
    ) -> AtlasInfo {
        if let Some(info) = self
            .svg_infos
            .get(hash)
            .and_then(|svg_infos| svg_infos.get(&(width, height)))
        {
            return *info;
        }

        if width == 0 || height == 0 {
            let info = AtlasInfo {
                rect: None,
                left: 0,
                top: 0,
                colored: true,
            };
            self.svg_infos
                .entry(hash.to_vec())
                .or_default()
                .insert((width, height), info);
            return info;
        }

        let data = image();
        let rect = self.color_atlas.add_region(&data, width, height);
        let info = AtlasInfo {
            rect,
            left: 0,
            top: 0,
            colored: true,
        };

        if rect.is_some() {
            self.svg_infos
                .entry(hash.to_vec())
                .or_default()
                .insert((width, height), info);
        } else {
            self.overflowed = true;
        }

        info
    }

    /// The instance for these normalized variation coordinates, stored the first time they are
    /// seen and kept until [`GlyphCache::clear`]. No coordinates give [`FontInstance::DEFAULT`].
    pub fn font_instance(&mut self, coords: &[i16]) -> FontInstance {
        self.instances.get(coords)
    }

    /// Look up or rasterize the glyph `key` names.
    pub fn get_glyph_mask(
        &mut self,
        key: GlyphKey,
        image: impl FnOnce() -> GlyphImage,
    ) -> AtlasInfo {
        if let Some(rect) = self.glyph_infos.get(&key) {
            return *rect;
        }

        let image = image();
        if image.width == 0 || image.height == 0 {
            let info = AtlasInfo {
                rect: None,
                left: image.left,
                top: image.top,
                colored: image.colored,
            };
            self.glyph_infos.insert(key, info);
            return info;
        }

        let rect = if image.colored {
            self.color_atlas
                .add_region(image.data.data(), image.width, image.height)
        } else {
            self.mask_atlas
                .add_region(image.data.data(), image.width, image.height)
        };
        let info = AtlasInfo {
            rect,
            left: image.left,
            top: image.top,
            colored: image.colored,
        };
        if rect.is_some() {
            self.glyph_infos.insert(key, info);
        } else {
            self.overflowed = true;
        }
        info
    }

    pub fn update(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder) {
        self.mask_atlas.update(device, encoder);
        self.color_atlas.update(device, encoder);
    }

    pub fn check_usage(&mut self, device: &wgpu::Device) -> bool {
        let max_seen = ((self.mask_atlas.max_seen as f32 * 2.0)
            .max(self.color_atlas.max_seen as f32 * 2.0) as u32)
            .min(self.max_size);
        let overflowed = std::mem::take(&mut self.overflowed);

        let resized = if max_seen > self.size
            || (overflowed && self.started_empty && self.size < self.max_size)
        {
            let grown = if overflowed && self.started_empty {
                self.size.saturating_mul(2)
            } else {
                self.size
            };
            self.size = max_seen.max(grown).min(self.max_size);
            self.mask_atlas.resize(device, self.size, self.size);
            self.color_atlas.resize(device, self.size, self.size);
            self.clear();
            true
        } else if overflowed || self.mask_atlas.usage() > 0.7 || self.color_atlas.usage() > 0.7 {
            self.clear();
            false
        } else {
            false
        };

        self.started_empty = self.is_empty();
        resized
    }

    pub fn clear(&mut self) {
        self.mask_atlas.clear();
        self.color_atlas.clear();
        self.glyph_infos.clear();
        self.instances.clear();
        self.svg_infos.clear();
        self.img_infos.clear();
        self.overflowed = false;
        self.started_empty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_coordinates_share_one_stored_instance() {
        let mut instances = FontInstances::default();
        let first = instances.get(&[9830, 0]);
        let second = instances.get(&[9830, 0]);
        assert_eq!(first, second);
        assert_eq!(instances.ids.len(), 1, "the second lookup stored again");
    }

    #[test]
    fn different_coordinates_get_different_instances() {
        let mut instances = FontInstances::default();
        let regular = instances.get(&[0]);
        let bold = instances.get(&[9830]);
        assert_ne!(regular, bold);
        assert_ne!(regular, FontInstance::DEFAULT);
        assert_ne!(bold, FontInstance::DEFAULT);
    }

    #[test]
    fn no_coordinates_give_the_default_instance_and_store_nothing() {
        let mut instances = FontInstances::default();
        assert_eq!(instances.get(&[]), FontInstance::DEFAULT);
        assert!(instances.ids.is_empty());
    }

    #[test]
    fn clear_drops_every_instance_and_never_reuses_an_id() {
        let mut instances = FontInstances::default();
        let before = instances.get(&[9830]);
        instances.clear();
        assert!(instances.ids.is_empty());
        let after = instances.get(&[0]);
        assert_ne!(
            after, before,
            "an id from before the clear names a new instance"
        );
    }
}
