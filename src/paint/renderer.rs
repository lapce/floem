//! # Renderer
//!
//! This section is to help understand how Floem is implemented for developers of Floem.
//!
//! ## Render loop and update lifecycle
//!
//! event -> update -> layout -> paint.
//!
//! #### Event
//! After an event comes in (e.g. the user clicked the mouse, pressed a key etc), the event will be propagated from the root view to the children.
//! If the parent does not handle the event, it will automatically be sent to the child view. If the parent does handle the event the parent can decide whether the event should continue propagating so that the child can also process the event or if the propagation should stop.
//! The event propagation is stopped whenever an event listener returns `true` on the event handling.
//!
//!
//! #### Event handling -> reactive system updates
//! Event handling is a common place for reactive state changes to occur. E.g., on the counter example, when you click increment,
//! it updates the counter and because the label has an effect that is subscribed to those changes (see [`floem_reactive::create_effect`]), the label will update the text it presents.
//!
//! #### Update
//! The update of states on the Views could cause some of them to need a new layout recalculation, because the size might have changed etc.
//! The reactive system can't directly manipulate the view state of the label because the `WindowState` owns all the views. And instead, it will send the update to a message queue via [`ViewId::update_state`](crate::ViewId::update_state)
//! After the event propagation is done, Floem will process all the update messages in the queue, and it can manipulate the state of a particular view through the update method.
//!
//!
//! #### Layout
//! The layout method is called from the root view to re-layout the views that have requested a layout call.
//! The layout call is to change the layout properties at Taffy, and after the layout call is done, `compute_layout` is called to calculate the sizes and positions of each view.
//!
//! #### Paint
//! And in the end, `paint` is called to render all the views to the screen.
//!
//!
//! ## Terminology
//!
//! Useful definitions for developers of Floem
//!
//! #### Active view
//!
//! Affects pointer events. Pointer events will only be sent to the active view. The view will continue to receive pointer events even if the mouse is outside its bounds.
//! It is useful when you drag things, e.g. the scroll bar, you set the scroll bar active after pointer down, then when you drag, the `PointerMove` will always be sent to the view, even if your mouse is outside of the view.
//!
//! #### Focused view
//! Affects keyboard events. Keyboard events will only be sent to the focused view. The view will continue to receive keyboard events even if it's not the active view.
//!
//! ## Notable invariants and tolerances
//! - There can be only one root `View`
//! - Only one view can be active at a time.
//! - Only one view can be focused at a time.
//!
use std::sync::Arc;

use floem_renderer::gpu_resources::GpuResources;
use floem_renderer::{FinishedFrame, Img};
#[cfg(feature = "skia")]
use floem_skia_renderer::SkiaRenderer as ActiveRenderer;
use floem_tiny_skia_renderer::TinySkiaRenderer;
#[cfg(all(feature = "vello", not(feature = "skia")))]
use floem_vello_renderer::VelloRenderer as ActiveRenderer;
#[cfg(all(not(feature = "vello"), not(feature = "skia")))]
use floem_vger_renderer::VgerRenderer as ActiveRenderer;
use peniko::BrushRef;
use peniko::kurbo::{Affine, Point, Rect, Shape, Size, Stroke};
use winit::window::Window;

use super::record::PaintRecord;
use crate::ViewId;

#[allow(clippy::large_enum_variant)]
#[doc(hidden)]
pub enum Renderer {
    Active(ActiveRenderer),
    TinySkia(TinySkiaRenderer<Arc<dyn Window>>),
    /// Uninitialized renderer, used to allow the renderer to be created lazily
    /// All operations on this renderer are no-ops
    Uninitialized {
        size: Size,
    },
    /// Stores each draw in a [`PaintRecord`] instead of drawing it. Answers like tiny-skia where
    /// paint code branches on the backend.
    Recording(PaintRecord),
}

impl Renderer {
    #[cfg(feature = "skia")]
    const ACTIVE_RENDERER_NAME: &str = "SkiaRenderer";
    #[cfg(all(feature = "vello", not(feature = "skia")))]
    const ACTIVE_RENDERER_NAME: &str = "VelloRenderer";
    #[cfg(all(not(feature = "vello"), not(feature = "skia")))]
    const ACTIVE_RENDERER_NAME: &str = "VgerRenderer";

    #[cfg(all(not(feature = "vello"), not(feature = "skia")))]
    const ACTIVE_IS_VGER: bool = true;
    #[cfg(any(feature = "vello", feature = "skia"))]
    const ACTIVE_IS_VGER: bool = false;

    #[cfg(all(feature = "vello", not(feature = "skia")))]
    const ACTIVE_USES_LAYER_CLIP: bool = true;
    #[cfg(any(not(feature = "vello"), feature = "skia"))]
    const ACTIVE_USES_LAYER_CLIP: bool = false;

    #[cfg(feature = "skia")]
    pub fn new_skia(
        window: Arc<dyn Window>,
        scale: f64,
        size: Size,
        font_embolden: crate::text::FontEmbolden,
    ) -> Self {
        let size = Size::new(size.width.max(1.0), size.height.max(1.0));

        let force_tiny_skia = std::env::var("FLOEM_FORCE_TINY_SKIA")
            .ok()
            .map(|val| val.as_str() == "1")
            .unwrap_or(false);

        if !force_tiny_skia {
            match ActiveRenderer::new(
                window.clone(),
                size.width as u32,
                size.height as u32,
                scale,
                font_embolden,
            ) {
                Ok(renderer) => return Self::Active(renderer),
                Err(err) => panic!("Failed to create {}: {err}", Self::ACTIVE_RENDERER_NAME),
            }
        }

        match TinySkiaRenderer::new(
            window,
            size.width as u32,
            size.height as u32,
            scale,
            font_embolden,
        ) {
            Ok(tiny_skia) => Self::TinySkia(tiny_skia),
            Err(err) => panic!("Failed to create TinySkiaRenderer: {err}"),
        }
    }

    pub(crate) fn is_vger(&self) -> bool {
        Self::ACTIVE_IS_VGER && matches!(self, Renderer::Active(_))
    }

    pub(crate) fn uses_layer_clip(&self) -> bool {
        match self {
            Renderer::Active(_) => Self::ACTIVE_USES_LAYER_CLIP,
            Renderer::TinySkia(_) => false,
            Renderer::Uninitialized { .. } | Renderer::Recording(_) => false,
        }
    }

    /// Tells the renderer which view the draws that follow belong to; `starts_step` when they
    /// start that view's paint step.
    pub(crate) fn set_painting_view(&mut self, view: ViewId, starts_step: bool) {
        if let Renderer::Recording(record) = self {
            record.set_view(view, starts_step);
        }
    }

    #[cfg(all(feature = "vello", not(feature = "skia")))]
    fn try_new_active(
        gpu_resources: GpuResources,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
        scale: f64,
        font_embolden: crate::text::FontEmbolden,
        transparent: bool,
    ) -> Result<ActiveRenderer, String> {
        ActiveRenderer::new(
            gpu_resources,
            surface,
            width,
            height,
            scale,
            font_embolden,
            transparent,
        )
        .map_err(|err| err.to_string())
    }

    #[cfg(all(not(feature = "vello"), not(feature = "skia")))]
    fn try_new_active(
        gpu_resources: GpuResources,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
        scale: f64,
        font_embolden: crate::text::FontEmbolden,
        transparent: bool,
    ) -> Result<ActiveRenderer, String> {
        ActiveRenderer::new(
            gpu_resources,
            surface,
            width,
            height,
            scale,
            font_embolden,
            transparent,
        )
        .map_err(|err| err.to_string())
    }

    pub fn new(
        window: Arc<dyn Window>,
        gpu_resources: GpuResources,
        surface: wgpu::Surface<'static>,
        scale: f64,
        size: Size,
        font_embolden: crate::text::FontEmbolden,
        transparent: bool,
    ) -> Self {
        Self::start(
            window,
            Some((gpu_resources, surface)),
            scale,
            size,
            font_embolden,
            transparent,
        )
    }

    /// The CPU renderer, for a window that has no GPU resources.
    #[cfg(not(feature = "skia"))]
    pub(crate) fn new_cpu(
        window: Arc<dyn Window>,
        scale: f64,
        size: Size,
        font_embolden: crate::text::FontEmbolden,
    ) -> Self {
        Self::start(window, None, scale, size, font_embolden, false)
    }

    #[allow(unused_variables)]
    fn start(
        window: Arc<dyn Window>,
        gpu: Option<(GpuResources, wgpu::Surface<'static>)>,
        scale: f64,
        size: Size,
        font_embolden: crate::text::FontEmbolden,
        transparent: bool,
    ) -> Self {
        let size = Size::new(size.width.max(1.0), size.height.max(1.0));

        let force_tiny_skia = std::env::var("FLOEM_FORCE_TINY_SKIA")
            .ok()
            .map(|val| val.as_str() == "1")
            .unwrap_or(false);

        #[cfg(not(feature = "skia"))]
        let active_err = match gpu {
            _ if force_tiny_skia => None,
            None => Some("no GPU resources".to_string()),
            Some((gpu_resources, surface)) => match Self::try_new_active(
                gpu_resources,
                surface,
                size.width as u32,
                size.height as u32,
                scale,
                font_embolden,
                transparent,
            ) {
                Ok(renderer) => return Self::Active(renderer),
                Err(err) => Some(err),
            },
        };

        let tiny_skia_err = match TinySkiaRenderer::new(
            window,
            size.width as u32,
            size.height as u32,
            scale,
            font_embolden,
        ) {
            Ok(tiny_skia) => return Self::TinySkia(tiny_skia),
            Err(err) => err,
        };

        if !force_tiny_skia {
            #[cfg(feature = "skia")]
            panic!("Failed to create TinySkiaRenderer: {tiny_skia_err}");

            #[cfg(not(feature = "skia"))]
            panic!(
                "Failed to create {}: {}\nFailed to create TinySkiaRenderer: {tiny_skia_err}",
                Self::ACTIVE_RENDERER_NAME,
                active_err.unwrap()
            );
        } else {
            panic!("Failed to create TinySkiaRenderer: {tiny_skia_err}");
        }
    }

    pub fn resize(&mut self, scale: f64, size: Size) {
        let size = Size::new(size.width.max(1.0), size.height.max(1.0));
        match self {
            Renderer::Active(r) => r.resize(size.width as u32, size.height as u32, scale),
            Renderer::TinySkia(r) => r.resize(size.width as u32, size.height as u32, scale),
            Renderer::Uninitialized { .. } | Renderer::Recording(_) => {}
        }
    }

    pub fn set_scale(&mut self, scale: f64) {
        match self {
            Renderer::Active(r) => r.set_scale(scale),
            Renderer::TinySkia(r) => r.set_scale(scale),
            Renderer::Uninitialized { .. } | Renderer::Recording(_) => {}
        }
    }

    pub fn size(&self) -> Size {
        match self {
            Renderer::Active(r) => r.size(),
            Renderer::TinySkia(r) => r.size(),
            Renderer::Uninitialized { size } => *size,
            Renderer::Recording(r) => r.size(),
        }
    }

    pub(crate) fn needs_retry(&self) -> bool {
        #[cfg(all(not(feature = "vello"), not(feature = "skia")))]
        if let Renderer::Active(r) = self {
            return r.atlas_overflowed();
        }
        false
    }

    pub(crate) fn debug_info(&self) -> String {
        use crate::Renderer;

        match self {
            Self::Active(r) => r.debug_info(),
            Self::TinySkia(r) => r.debug_info(),
            Self::Uninitialized { .. } => "Uninitialized".to_string(),
            Self::Recording(_) => "Recording".to_string(),
        }
    }
}

impl floem_renderer::Renderer for Renderer {
    fn begin(&mut self, capture: bool) {
        match self {
            Renderer::Active(r) => {
                r.begin(capture);
            }
            Renderer::TinySkia(r) => {
                r.begin(capture);
            }
            Renderer::Uninitialized { .. } => {}
            Renderer::Recording(_) => {}
        }
    }

    fn clip(&mut self, shape: &impl Shape) {
        match self {
            Renderer::Active(v) => {
                v.clip(shape);
            }
            Renderer::TinySkia(v) => {
                v.clip(shape);
            }
            Renderer::Uninitialized { .. } => {}
            Renderer::Recording(r) => r.clip(shape),
        }
    }

    fn clear_clip(&mut self) {
        match self {
            Renderer::Active(v) => {
                v.clear_clip();
            }
            Renderer::TinySkia(v) => {
                v.clear_clip();
            }
            Renderer::Uninitialized { .. } => {}
            Renderer::Recording(r) => r.clear_clip(),
        }
    }

    fn stroke<'b, 's>(
        &mut self,
        shape: &impl Shape,
        brush: impl Into<BrushRef<'b>>,
        stroke: &'s Stroke,
    ) {
        match self {
            Renderer::Active(v) => {
                v.stroke(shape, brush, stroke);
            }
            Renderer::TinySkia(v) => {
                v.stroke(shape, brush, stroke);
            }
            Renderer::Uninitialized { .. } => {}
            Renderer::Recording(r) => r.stroke(shape, brush.into(), stroke),
        }
    }

    fn fill<'b>(
        &mut self,
        path: &impl peniko::kurbo::Shape,
        brush: impl Into<peniko::BrushRef<'b>>,
        blur_radius: f64,
    ) {
        match self {
            Renderer::Active(v) => {
                v.fill(path, brush, blur_radius);
            }
            Renderer::TinySkia(v) => {
                v.fill(path, brush, blur_radius);
            }
            Renderer::Uninitialized { .. } => {}
            Renderer::Recording(r) => r.fill(path, brush.into(), blur_radius),
        }
    }

    fn push_layer(
        &mut self,
        blend: impl Into<peniko::BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
    ) {
        match self {
            Renderer::Active(v) => {
                v.push_layer(blend, alpha, transform, clip);
            }
            Renderer::TinySkia(v) => v.push_layer(blend, alpha, transform, clip),
            Renderer::Uninitialized { .. } => {}
            Renderer::Recording(r) => r.push_layer(blend.into(), alpha, transform, clip),
        }
    }

    fn pop_layer(&mut self) {
        match self {
            Renderer::Active(v) => {
                v.pop_layer();
            }
            Renderer::TinySkia(v) => v.pop_layer(),
            Renderer::Uninitialized { .. } => {}
            Renderer::Recording(r) => r.pop_layer(),
        }
    }

    fn draw_img(&mut self, img: Img<'_>, rect: Rect) {
        match self {
            Renderer::Active(v) => {
                v.draw_img(img, rect);
            }
            Renderer::TinySkia(v) => {
                v.draw_img(img, rect);
            }
            Renderer::Uninitialized { .. } => {}
            Renderer::Recording(r) => r.draw_img(rect),
        }
    }

    fn draw_glyphs<'a>(
        &mut self,
        origin: Point,
        props: &floem_renderer::text::GlyphRunProps<'a>,
        glyphs: impl Iterator<Item = floem_renderer::text::Glyph> + 'a,
    ) {
        match self {
            Renderer::Active(v) => v.draw_glyphs(origin, props, glyphs),
            Renderer::TinySkia(v) => v.draw_glyphs(origin, props, glyphs),
            Renderer::Uninitialized { .. } => {}
            Renderer::Recording(r) => r.draw_glyphs(origin, props, glyphs),
        }
    }

    fn draw_svg<'b>(
        &mut self,
        svg: floem_renderer::Svg<'b>,
        rect: Rect,
        brush: Option<impl Into<BrushRef<'b>>>,
    ) {
        match self {
            Renderer::Active(v) => {
                v.draw_svg(svg, rect, brush);
            }
            Renderer::TinySkia(v) => {
                v.draw_svg(svg, rect, brush);
            }
            Renderer::Uninitialized { .. } => {}
            Renderer::Recording(r) => r.draw_svg(rect, brush.map(Into::into)),
        }
    }

    fn set_transform(&mut self, transform: Affine) {
        match self {
            Renderer::Active(v) => {
                v.set_transform(transform);
            }
            Renderer::TinySkia(v) => {
                v.set_transform(transform);
            }
            Renderer::Uninitialized { .. } => {}
            Renderer::Recording(r) => r.set_transform(transform),
        }
    }

    fn set_z_index(&mut self, z_index: i32) {
        match self {
            Renderer::Active(v) => {
                v.set_z_index(z_index);
            }
            Renderer::TinySkia(v) => {
                v.set_z_index(z_index);
            }
            Renderer::Uninitialized { .. } => {}
            Renderer::Recording(_) => {}
        }
    }

    fn finish(&mut self, pre_present: impl FnOnce()) -> FinishedFrame {
        match self {
            Renderer::Active(r) => r.finish(pre_present),
            Renderer::TinySkia(r) => r.finish(pre_present),
            Renderer::Uninitialized { .. } | Renderer::Recording(_) => FinishedFrame::Dropped,
        }
    }
}
