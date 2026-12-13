use crate::atlas::{Atlas, AtlasContent};
use linebender_resource_handle::Blob;
use rect_packer::Rect;
use std::collections::HashMap;
use std::sync::Arc;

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

/// Everything that decides a rasterised glyph's pixels. Two glyphs with equal keys share one
/// cache entry, so a key must hold every input that changes the raster.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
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
    /// The synthetic embolden strength in device pixels, as [`f32::to_bits`].
    pub embolden_bits: u32,
    /// The synthetic skew angle in degrees, as [`f32::to_bits`].
    pub skew_bits: u32,
    /// The normalized variation coordinates of the font instance.
    pub coords: Arc<[i16]>,
}

pub struct GlyphCache {
    pub size: u32,
    pub mask_atlas: Atlas,
    pub color_atlas: Atlas,
    #[allow(clippy::type_complexity)]
    glyph_infos: HashMap<(u64, u16, u32, (u8, u8), u32), AtlasInfo>,
    svg_infos: HashMap<Vec<u8>, HashMap<(u32, u32), AtlasInfo>>,
    img_infos: HashMap<Vec<u8>, AtlasInfo>,
}

impl GlyphCache {
    pub fn new(device: &wgpu::Device) -> Self {
        let size = 1024;
        Self {
            size,
            mask_atlas: Atlas::new(device, AtlasContent::Mask, size, size),
            color_atlas: Atlas::new(device, AtlasContent::Color, size, size),
            glyph_infos: HashMap::new(),
            img_infos: HashMap::new(),
            svg_infos: HashMap::new(),
        }
    }

    pub fn get_image_mask(&mut self, hash: &[u8], image_fn: impl FnOnce() -> Image) -> AtlasInfo {
        if let Some(info) = self.img_infos.get(hash) {
            return *info;
        }

        let image = image_fn();
        let rect = self
            .color_atlas
            .add_region(image.data.data(), image.width, image.height);
        let info = AtlasInfo {
            rect,
            left: 0,
            top: 0,
            colored: true,
        };
        self.img_infos.insert(hash.to_vec(), info);

        info
    }

    pub fn get_svg_mask(
        &mut self,
        hash: &[u8],
        width: u32,
        height: u32,
        image: impl FnOnce() -> Vec<u8>,
    ) -> AtlasInfo {
        if !self.svg_infos.contains_key(hash) {
            self.svg_infos.insert(hash.to_vec(), HashMap::new());
        }

        {
            let svg_infos = self.svg_infos.get(hash).unwrap();
            if let Some(info) = svg_infos.get(&(width, height)) {
                return *info;
            }
        }

        let data = image();
        let rect = self.color_atlas.add_region(&data, width, height);
        let info = AtlasInfo {
            rect,
            left: 0,
            top: 0,
            colored: true,
        };

        let svg_infos = self.svg_infos.get_mut(hash).unwrap();
        svg_infos.insert((width, height), info);

        info
    }

    /// Look up or rasterize the glyph `key` names.
    pub fn get_glyph_mask(
        &mut self,
        key: &GlyphKey,
        image: impl FnOnce() -> GlyphImage,
    ) -> AtlasInfo {
        let cache_key = (
            key.font_blob_id,
            key.glyph_id,
            key.size_bits,
            key.subpx,
            key.skew_bits | u32::from(key.embolden_bits != 0),
        );
        if let Some(rect) = self.glyph_infos.get(&cache_key) {
            return *rect;
        }

        let image = image();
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
        self.glyph_infos.insert(cache_key, info);
        info
    }

    pub fn update(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder) {
        self.mask_atlas.update(device, encoder);
        self.color_atlas.update(device, encoder);
    }

    pub fn check_usage(&mut self, device: &wgpu::Device) -> bool {
        let max_seen = (self.mask_atlas.max_seen as f32 * 2.0)
            .max(self.color_atlas.max_seen as f32 * 2.0) as u32;
        if max_seen > self.size {
            self.size = max_seen;
            self.mask_atlas.resize(device, self.size, self.size);
            self.color_atlas.resize(device, self.size, self.size);
            self.clear();
            true
        } else if self.mask_atlas.usage() > 0.7 || self.color_atlas.usage() > 0.7 {
            self.clear();
            false
        } else {
            false
        }
    }

    pub fn clear(&mut self) {
        self.mask_atlas.clear();
        self.color_atlas.clear();
        self.glyph_infos.clear();
        self.svg_infos.clear();
        self.img_infos.clear();
    }
}
