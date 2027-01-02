use std::cell::RefCell;
use std::mem;
use std::sync::Arc;
use std::sync::mpsc::sync_channel;

use anyhow::Result;
use floem_renderer::gpu_resources::GpuResources;
use floem_renderer::text::{
    EmboldenRule, FontEmbolden, Glyph, GlyphRunProps, synthetic_bold_strength,
};
use floem_renderer::{FinishedFrame, Img, Renderer, tiny_skia};
use floem_vger_rs::defs::{LocalPoint, LocalRect, LocalVector};
use floem_vger_rs::{FontInstance, GlyphImage, GlyphKey, Image, PaintIndex, PixelFormat, Vger};
use peniko::kurbo::{Join, PathEl, Size, Stroke, Vec2};
use peniko::{Blob, ImageData, LinearGradientPosition};
use peniko::{
    BrushRef, Color, GradientKind,
    kurbo::{Affine, Point, Rect, Shape},
};
use swash::FontRef;
use swash::scale::{Render, ScaleContext, Scaler, Source, StrikeWith};
use swash::zeno::{Angle, Format, Transform, Vector};
use wgpu::{
    Adapter, CompositeAlphaMode, Device, DeviceType, Queue, StoreOp, Surface, SurfaceConfiguration,
    TextureFormat,
};

thread_local! {
    /// Swash [`ScaleContext`] used for CPU glyph rasterization on vger cache misses.
    /// Thread-local so the `FnOnce` closure passed to `Vger::render_glyph` can
    /// borrow it without conflicting with the `&mut self` borrow on [`VgerRenderer`].
    static SCALE_CONTEXT: RefCell<ScaleContext> = RefCell::new(ScaleContext::new());
}

pub struct VgerRenderer {
    device: Arc<Device>,
    #[allow(unused)]
    queue: Arc<Queue>,
    surface: Surface<'static>,
    vger: Vger,
    alt_vger: Option<Vger>,
    config: SurfaceConfiguration,
    scale: f64,
    transform: Affine,
    clips: ClipStack,
    capture: bool,
    embolden: EmboldenRule,
    adapter: Adapter,
}

impl VgerRenderer {
    pub fn new(
        gpu_resources: GpuResources,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
        scale: f64,
        font_embolden: FontEmbolden,
        transparent: bool,
    ) -> Result<Self> {
        let GpuResources {
            adapter,
            device,
            queue,
            ..
        } = gpu_resources;

        if adapter.get_info().device_type == DeviceType::Cpu {
            return Err(anyhow::anyhow!("only cpu adapter found"));
        }

        let mut required_downlevel_flags = wgpu::DownlevelFlags::empty();
        required_downlevel_flags.set(wgpu::DownlevelFlags::VERTEX_STORAGE, true);

        if !adapter
            .get_downlevel_capabilities()
            .flags
            .contains(required_downlevel_flags)
        {
            return Err(anyhow::anyhow!(
                "adapter doesn't support required downlevel flags"
            ));
        }

        let device = Arc::new(device);
        let queue = Arc::new(queue);

        let surface_caps = surface.get_capabilities(&adapter);
        let texture_format = surface_caps
            .formats
            .into_iter()
            .find(|it| matches!(it, TextureFormat::Rgba8Unorm | TextureFormat::Bgra8Unorm))
            .ok_or_else(|| anyhow::anyhow!("surface should support Rgba8Unorm or Bgra8Unorm"))?;

        let backend = adapter.get_info().backend;
        let alpha_mode = alpha_mode(transparent, &surface_caps.alpha_modes, backend);
        let latency = match backend {
            wgpu::Backend::Vulkan => 2,
            _ => 1,
        };

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: texture_format,
            width,
            height,
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: latency,
        };
        surface.configure(&device, &config);

        let vger = floem_vger_rs::Vger::new(device.clone(), queue.clone(), texture_format);

        Ok(Self {
            device,
            queue,
            surface,
            vger,
            alt_vger: None,
            scale,
            config,
            transform: Affine::IDENTITY,
            clips: ClipStack::default(),
            capture: false,
            embolden: font_embolden.into(),
            adapter,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f64) {
        if width != self.config.width || height != self.config.height {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
        }
        self.scale = scale;
    }

    pub fn set_scale(&mut self, scale: f64) {
        self.scale = scale;
    }

    pub fn size(&self) -> Size {
        Size::new(self.config.width as f64, self.config.height as f64)
    }

    /// Whether the active atlas overflowed during the last frame and another pass can clear or
    /// grow it.
    pub fn atlas_overflowed(&self) -> bool {
        self.vger.atlas_overflowed()
    }
}

/// How the system puts a window's surface over what is behind it. What is drawn is premultiplied.
fn alpha_mode(
    transparent: bool,
    offered: &[CompositeAlphaMode],
    backend: wgpu::Backend,
) -> CompositeAlphaMode {
    use CompositeAlphaMode::{Auto, PostMultiplied, PreMultiplied};
    if !transparent {
        return Auto;
    }
    if offered.contains(&PreMultiplied) {
        return PreMultiplied;
    }
    // Metal's layers take premultiplied colors, and wgpu has this name for one that is not opaque.
    if backend == wgpu::Backend::Metal && offered.contains(&PostMultiplied) {
        return PostMultiplied;
    }
    Auto
}

impl VgerRenderer {
    fn device_transform(&self) -> Affine {
        self.transform
    }

    fn scale_components(&self) -> (f64, f64, f64) {
        scale_components(self.transform)
    }

    fn render_image(&mut self) -> Option<peniko::ImageBrush> {
        render_to_image(
            &self.device,
            &self.queue,
            &mut self.vger,
            self.config.width,
            self.config.height,
        )
    }
}

impl Renderer for VgerRenderer {
    fn begin(&mut self, capture: bool) {
        // Switch to the capture Vger if needed
        if self.capture != capture {
            self.capture = capture;
            if self.alt_vger.is_none() {
                self.alt_vger = Some(floem_vger_rs::Vger::new(
                    self.device.clone(),
                    self.queue.clone(),
                    TextureFormat::Rgba8Unorm,
                ));
            }
            mem::swap(&mut self.vger, self.alt_vger.as_mut().unwrap())
        }

        self.transform = Affine::IDENTITY;
        self.clips.clear();
        self.vger
            .begin(self.config.width as f32, self.config.height as f32, 1.0);
    }

    fn stroke<'b, 's>(
        &mut self,
        shape: &impl Shape,
        brush: impl Into<BrushRef<'b>>,
        stroke: &'s Stroke,
    ) {
        stroke_shape(&mut self.vger, self.transform, shape, brush.into(), stroke);
    }

    fn fill<'b>(&mut self, path: &impl Shape, brush: impl Into<BrushRef<'b>>, blur_radius: f64) {
        fill_shape(
            &mut self.vger,
            self.transform,
            path,
            brush.into(),
            blur_radius,
        );
    }

    fn draw_glyphs<'a>(
        &mut self,
        origin: Point,
        props: &GlyphRunProps<'a>,
        glyphs: impl Iterator<Item = Glyph> + 'a,
    ) {
        let font = &props.font;
        let coeffs = props.transform.as_coeffs();
        let pos = self.device_transform() * (origin + Point::new(coeffs[4], coeffs[5]).to_vec2());
        // This assumes that text is axis-aligned.
        let (_, _, scale) = self.scale_components();

        let clip = self.clips.bounds();
        let color = match &props.brush {
            peniko::Brush::Solid(color) => Color::from(*color),
            _ => return,
        };
        let Some(paint) = brush_to_paint(&mut self.vger, props.brush, self.transform) else {
            return;
        };
        let instance = self.vger.font_instance(props.normalized_coords);
        let run = RunGlyphs::new(props, scale, self.embolden, color, instance);
        let Some(font_ref) = FontRef::from_index(font.data.data(), run.font_index as usize) else {
            return;
        };

        for glyph in glyphs {
            let glyph_x = pos.x as f32 + glyph.x * scale as f32;
            let glyph_y = pos.y as f32 + glyph.y * scale as f32;

            if let Some(rect) = clip
                && (glyph_x as f64) > rect.x1
            {
                break;
            }

            draw_glyph(
                &mut self.vger,
                &run,
                font_ref,
                props.normalized_coords,
                glyph.id as u16,
                glyph_x,
                glyph_y,
                paint,
            );
        }
    }

    fn draw_img(&mut self, img: Img<'_>, rect: Rect) {
        let transform = self.device_transform().as_coeffs();
        let (scale_x, scale_y, _) = self.scale_components();

        let origin = rect.origin();
        let transformed_x = transform[0] * origin.x + transform[2] * origin.y + transform[4];
        let transformed_y = transform[1] * origin.x + transform[3] * origin.y + transform[5];

        let x = transformed_x.round() as f32;
        let y = transformed_y.round() as f32;

        let width = (rect.width() * scale_x.abs()).round().max(1.0) as u32;
        let height = (rect.height() * scale_y.abs()).round().max(1.0) as u32;

        self.vger.render_image(x, y, img.hash, width, height, || {
            let data = img.img.image.data;
            let (width, height) = (img.img.image.width, img.img.image.height);

            Image {
                width,
                height,
                data,
                pixel_format: PixelFormat::Rgba,
            }
        });
    }

    fn draw_svg<'b>(
        &mut self,
        svg: floem_renderer::Svg<'b>,
        rect: Rect,
        brush: Option<impl Into<BrushRef<'b>>>,
    ) {
        let transform = self.device_transform().as_coeffs();
        let (scale_x, scale_y, _) = self.scale_components();

        let origin = rect.origin();
        let transformed_x = transform[0] * origin.x + transform[2] * origin.y + transform[4];
        let transformed_y = transform[1] * origin.x + transform[3] * origin.y + transform[5];

        let x = transformed_x.round() as f32;
        let y = transformed_y.round() as f32;

        let width = (rect.width() * scale_x.abs()).round().max(1.0) as u32;
        let height = (rect.height() * scale_y.abs()).round().max(1.0) as u32;

        let paint = brush.and_then(|b| brush_to_paint(&mut self.vger, b.into(), self.transform));

        self.vger.render_svg(
            x,
            y,
            svg.hash,
            width,
            height,
            || {
                let mut img = tiny_skia::Pixmap::new(width, height).unwrap();

                let svg_scale = (width as f32 / svg.tree.size().width())
                    .min(height as f32 / svg.tree.size().height());

                let final_scale_x = svg_scale;
                let final_scale_y = svg_scale;

                let transform = tiny_skia::Transform::from_scale(final_scale_x, final_scale_y);

                resvg::render(svg.tree, transform, &mut img.as_mut());

                img.take()
            },
            paint,
        );
    }

    fn set_transform(&mut self, transform: Affine) {
        self.transform = transform;
    }

    fn set_z_index(&mut self, z_index: i32) {
        self.vger.set_z_index(z_index);
    }

    fn clip(&mut self, shape: &impl Shape) {
        let (rect, radius) = if let Some(rect) = shape.as_rect() {
            (rect, 0.0)
        } else if let Some(rect) = shape.as_rounded_rect() {
            (rect.rect(), rect.radii().top_left)
        } else {
            (shape.bounding_box(), 0.0)
        };

        let (_, _, scale) = self.scale_components();
        let bounds = self.device_transform().transform_rect_bbox(rect);
        let active = self.clips.push(ActiveClip {
            bounds,
            radius: (radius * scale) as f32,
            scissor: local_rect(bounds),
        });
        apply_scissor(&mut self.vger, Some(active));
    }

    fn clear_clip(&mut self) {
        let active = self.clips.pop();
        apply_scissor(&mut self.vger, active);
    }

    fn finish(&mut self, pre_present: impl FnOnce()) -> FinishedFrame {
        if self.vger.atlas_overflowed() {
            return FinishedFrame::Dropped;
        }
        if self.capture {
            let image = self.render_image();
            image.map_or(FinishedFrame::Dropped, FinishedFrame::Captured)
        } else {
            let frame = match self.surface.get_current_texture() {
                Ok(frame) => frame,
                Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                    self.surface.configure(&self.device, &self.config);
                    return FinishedFrame::Dropped;
                }
                _ => return FinishedFrame::Dropped,
            };
            let texture_view = frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            let desc = wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &texture_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            };

            self.vger.encode(&desc);
            pre_present();
            frame.present();
            FinishedFrame::Presented
        }
    }

    fn push_layer(
        &mut self,
        _blend: impl Into<peniko::BlendMode>,
        _alpha: f32,
        _transform: Affine,
        _clip: &impl Shape,
    ) {
    }

    fn pop_layer(&mut self) {}

    fn debug_info(&self) -> String {
        use std::fmt::Write;

        let mut out = String::new();
        writeln!(out, "name: Vger").ok();
        writeln!(out, "info: {:#?}", self.adapter.get_info()).ok();

        out
    }
}

fn local_rect(rect: Rect) -> LocalRect {
    let corner = |x: f64, y: f64| LocalPoint::new(x as f32, y as f32);
    let (min, max) = (corner(rect.x0, rect.y0), corner(rect.x1, rect.y1));
    LocalRect::new(min, (max - min).to_size())
}

fn scale_components(transform: Affine) -> (f64, f64, f64) {
    let coeffs = transform.as_coeffs();
    let scale_x = coeffs[0].hypot(coeffs[1]);
    let scale_y = coeffs[2].hypot(coeffs[3]);
    let uniform = (scale_x + scale_y) * 0.5;
    (scale_x, scale_y, uniform)
}

fn vger_point(transform: Affine, point: Point) -> LocalPoint {
    let point = transform * point;
    LocalPoint::new(point.x as f32, point.y as f32)
}

/// The paint of `brush`, for a shape that vger is given in other coordinates: those that `to` takes
/// the brush's own to. `None` for a brush that vger has no paint for.
fn brush_to_paint(vger: &mut Vger, brush: BrushRef<'_>, to: Affine) -> Option<PaintIndex> {
    let gradient = match brush {
        BrushRef::Solid(color) => return Some(vger.color_paint(vger_color(color))),
        BrushRef::Gradient(gradient) => gradient,
        BrushRef::Image(_) => return None,
    };
    let GradientKind::Linear(LinearGradientPosition { start, end }) = gradient.kind else {
        return None;
    };
    let [first, second, ..] = &gradient.stops[..] else {
        return None;
    };
    let at = |offset: f32| start.lerp(end, offset.into());
    let (start, end) = gradient_line(at(first.offset), at(second.offset), to);
    Some(vger.linear_gradient(
        vger_point(Affine::IDENTITY, start),
        vger_point(Affine::IDENTITY, end),
        vger_color(first.color.to_alpha_color()),
        vger_color(second.color.to_alpha_color()),
        0.0,
    ))
}

/// The line of a gradient from `start` to `end` once `to` has moved its colors. One color lies along
/// lines at a right angle to it. A scale that is not the same both ways turns those another way
/// than the line, so its end is not where `to` takes `end`.
fn gradient_line(start: Point, end: Point, to: Affine) -> (Point, Point) {
    let line = end - start;
    let [a, b, c, d, ..] = to.inverse().as_coeffs();
    let steepest = Vec2::new(a * line.x + b * line.y, c * line.x + d * line.y);
    let start = to * start;
    let line = steepest * (line.hypot2() / steepest.hypot2());
    (
        start,
        if line.is_finite() {
            start + line
        } else {
            start
        },
    )
}

fn stroke_shape(
    vger: &mut Vger,
    transform: Affine,
    shape: &impl Shape,
    brush: BrushRef<'_>,
    stroke: &Stroke,
) {
    let (_, _, scale) = scale_components(transform);
    let width = (stroke.width * scale).round() as f32;
    let radius = if let Some(rect) = shape.as_rect() {
        // The outer edge goes half the width further out than the box, with a radius that is
        // as much larger.
        let radius = match stroke.join {
            Join::Miter => -width / 2.0,
            Join::Bevel | Join::Round => 0.0,
        };
        Some((rect, radius))
    } else {
        uniform_radius(shape).map(|(rect, radius)| (rect, (radius * scale) as f32))
    };
    let is_drawn = radius.is_some_and(|(rect, radius)| {
        draw_box(vger, transform, rect, |vger, rect, to| {
            if let Some(paint) = brush_to_paint(vger, brush, to) {
                vger.stroke_rect(rect.min(), rect.max(), radius, width, paint);
            }
        })
    });
    if is_drawn {
        return;
    }
    let Some(paint) = brush_to_paint(vger, brush, transform) else {
        return;
    };
    if let Some(line) = shape.as_line() {
        vger.stroke_segment(
            vger_point(transform, line.p0),
            vger_point(transform, line.p1),
            width,
            paint,
        );
        return;
    } else if let Some(circle) = shape.as_circle() {
        vger.stroke_arc(
            vger_point(transform, circle.center),
            (circle.radius * scale) as f32,
            width,
            0.0,
            std::f32::consts::PI,
            paint,
        );
        return;
    }

    for segment in shape.path_segments(0.001) {
        match segment {
            peniko::kurbo::PathSeg::Line(ln) => vger.stroke_segment(
                vger_point(transform, ln.p0),
                vger_point(transform, ln.p1),
                width,
                paint,
            ),
            peniko::kurbo::PathSeg::Quad(bez) => {
                vger.stroke_bezier(
                    vger_point(transform, bez.p0),
                    vger_point(transform, bez.p1),
                    vger_point(transform, bez.p2),
                    width,
                    paint,
                );
            }

            peniko::kurbo::PathSeg::Cubic(cubic) => {
                // Approximates the cubic curve (p0, p1, p2, p3) with a quadratic curve (p0, q1, p3)
                let q1 = ((cubic.p1.to_vec2() + cubic.p2.to_vec2()) * 3.0
                    - cubic.p0.to_vec2()
                    - cubic.p3.to_vec2())
                    / 4.0;

                vger.stroke_bezier(
                    vger_point(transform, cubic.p0),
                    vger_point(transform, q1.to_point()),
                    vger_point(transform, cubic.p3),
                    width,
                    paint,
                );
            }
        }
    }
}

fn fill_shape(
    vger: &mut Vger,
    transform: Affine,
    path: &impl Shape,
    brush: BrushRef<'_>,
    blur_radius: f64,
) {
    let (_, _, scale) = scale_components(transform);
    let rect = path.as_rect().map(|rect| (rect, 0.0));
    let rect = rect.or_else(|| uniform_radius(path));
    let is_drawn = rect.is_some_and(|(rect, radius)| {
        draw_box(vger, transform, rect, |vger, rect, to| {
            if let Some(paint) = brush_to_paint(vger, brush, to) {
                vger.fill_rect(
                    rect,
                    (radius * scale) as f32,
                    paint,
                    (blur_radius * scale) as f32,
                );
            }
        })
    });
    if is_drawn {
        return;
    }
    let Some(paint) = brush_to_paint(vger, brush, transform) else {
        return;
    };
    if let Some(circle) = path.as_circle() {
        vger.fill_circle(
            vger_point(transform, circle.center),
            (circle.radius * scale) as f32,
            paint,
        );
        return;
    }

    fill_path(vger, transform, path, paint);
}

/// Fills all parts of `path`, which `transform` takes to device pixels.
fn fill_path(vger: &mut Vger, transform: Affine, path: &impl Shape, paint: PaintIndex) {
    let local = |point: Point| {
        let point = transform * point;
        LocalPoint::new(point.x as f32, point.y as f32)
    };
    // vger takes a part that begins where an open one ends for more of it.
    let close = |vger: &mut Vger, pen: Point, start: Point| {
        if pen != start {
            vger.quad_to(local(start), local(start));
        }
    };
    let (mut start, mut pen) = (Point::ORIGIN, Point::ORIGIN);
    for element in path.path_elements(0.001) {
        let (control, to) = match element {
            PathEl::MoveTo(to) => {
                close(vger, pen, start);
                vger.move_to(local(to));
                (start, pen) = (to, to);
                continue;
            }
            PathEl::ClosePath => {
                close(vger, pen, start);
                pen = start;
                continue;
            }
            PathEl::LineTo(to) => (to, to),
            PathEl::QuadTo(control, to) => (control, to),
            PathEl::CurveTo(p1, p2, to) => {
                // Approximates the cubic curve (p0, p1, p2, p3) with a quadratic curve
                // (p0, q1, p3).
                let control =
                    ((p1.to_vec2() + p2.to_vec2()) * 3.0 - pen.to_vec2() - to.to_vec2()) / 4.0;
                (control.to_point(), to)
            }
        };
        vger.quad_to(local(control), local(to));
        pen = to;
    }
    close(vger, pen, start);
    vger.fill(paint);
}

/// The box and the radius of a rounded box with one radius for all its corners.
fn uniform_radius(shape: &impl Shape) -> Option<(Rect, f64)> {
    let rounded = shape.as_rounded_rect()?;
    let radii = rounded.radii();
    let radius = radii.top_left;
    [radii.top_right, radii.bottom_right, radii.bottom_left]
        .iter()
        .all(|other| *other == radius)
        .then(|| (rounded.rect(), radius))
}

/// A turn about the origin, then a move, and the box that they take to where `transform` takes
/// `rect`. None if that is not a box, as with a skew.
fn turned_box(transform: Affine, rect: Rect) -> Option<(Vec2, f64, Rect)> {
    let [a, b, c, d, e, f] = transform.as_coeffs();
    let (scale_x, scale_y) = (a.hypot(b), c.hypot(d));
    if (a * c + b * d).abs() > 1e-6 * scale_x * scale_y {
        return None;
    }
    let scale_y = scale_y.copysign(a * d - b * c);
    let (from, to) = (rect.origin(), Point::new(rect.x1, rect.y1));
    let rect = Rect::from_points(
        (from.x * scale_x, from.y * scale_y),
        (to.x * scale_x, to.y * scale_y),
    );
    Some((Vec2::new(e, f), b.atan2(a), rect))
}

/// Has `draw` draw `rect` as `transform` puts it, and gives it what takes a point of `rect` to the
/// coordinates it draws in. False if vger cannot draw that as a box.
fn draw_box(
    vger: &mut Vger,
    transform: Affine,
    rect: Rect,
    draw: impl FnOnce(&mut Vger, LocalRect, Affine),
) -> bool {
    let Some((offset, angle, rect)) = turned_box(transform, rect) else {
        return false;
    };
    let turned = angle != 0.0;
    let mut to = transform;
    let offset = if turned {
        to = Affine::rotate(-angle) * Affine::translate(-offset) * transform;
        vger.save();
        vger.translate(LocalVector::new(offset.x as f32, offset.y as f32));
        vger.rotate(angle as f32);
        Vec2::ZERO
    } else {
        offset
    };
    draw(vger, local_rect(rect + offset), to);
    if turned {
        vger.restore();
    }
    true
}

fn vger_color(color: Color) -> floem_vger_rs::Color {
    floem_vger_rs::Color {
        r: color.components[0],
        g: color.components[1],
        b: color.components[2],
        a: color.components[3],
    }
}

/// What to do to a glyph's outline once it is emboldened, then to slant it. swash's embolden
/// leaves the left and lower edges where they are, so the outline goes back to the left by the
/// whole strength, and down by `bold`, the part that is synthetic bold.
fn outline_transform(embolden: f32, bold: f32, skew: Option<f32>) -> Option<Transform> {
    if embolden == 0.0 && bold == 0.0 && skew.is_none() {
        return None;
    }
    let mut transform = Transform::skew(Angle::from_degrees(skew.unwrap_or(0.0)), Angle::ZERO);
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

/// Draws glyph `glyph_id` of `run` with its origin at device position (`x`, `y`).
#[allow(clippy::too_many_arguments)]
fn draw_glyph(
    vger: &mut Vger,
    run: &RunGlyphs,
    font_ref: FontRef<'_>,
    normalized_coords: &[i16],
    glyph_id: u16,
    x: f32,
    y: f32,
    paint: PaintIndex,
) {
    let (key, (pixel_x, pixel_y), offset) = run.key(glyph_id, x, y);
    vger.render_glyph(
        pixel_x,
        pixel_y,
        key,
        || {
            let image = SCALE_CONTEXT.with_borrow_mut(|ctx| {
                let mut scaler = ctx
                    .builder(font_ref)
                    .size(run.scaled_size)
                    .hint(run.hint)
                    .normalized_coords(normalized_coords)
                    .build();
                let bold = if run.synthetic_bold {
                    synthetic_bold_strength(run.scaled_size)
                } else {
                    0.0
                };
                // swash's offset is y-up, so moving a glyph down the screen takes a negative y.
                let offset = Vector::new(offset.0, -offset.1);
                render_glyph(&mut scaler, glyph_id, offset, run.embolden, bold, run.skew)
            });
            match image {
                Some(img) => GlyphImage {
                    colored: img.content != swash::scale::image::Content::Mask,
                    data: img.data.into(),
                    width: img.placement.width,
                    height: img.placement.height,
                    left: img.placement.left,
                    top: img.placement.top,
                },
                None => GlyphImage {
                    data: Blob::new(Arc::new([])),
                    width: 0,
                    height: 0,
                    left: 0,
                    top: 0,
                    colored: false,
                },
            }
        },
        paint,
    );
}

/// The quarter of a pixel nearest to `pos`: the whole pixel it is in, and which quarter of it.
fn nearest_quarter(pos: f32) -> (f32, u8) {
    let quarters = (pos * 4.0).round();
    let pixel = (quarters / 4.0).floor();
    (pixel, (quarters - pixel * 4.0) as u8)
}

/// The parts of a glyph's cache key that every glyph of one run shares.
struct RunGlyphs {
    font_blob_id: u64,
    font_index: u32,
    /// The font size in device pixels.
    scaled_size: f32,
    hint: bool,
    instance: FontInstance,
    /// The window's embolden strength in device pixels.
    embolden: f32,
    synthetic_bold: bool,
    skew: Option<f32>,
}

impl RunGlyphs {
    fn new(
        props: &GlyphRunProps<'_>,
        scale: f64,
        embolden: EmboldenRule,
        color: Color,
        instance: FontInstance,
    ) -> Self {
        let scaled_size = props.font_size * scale as f32;
        Self {
            font_blob_id: props.font.data.id(),
            font_index: props.font.index,
            scaled_size,
            hint: props.hint,
            instance,
            embolden: embolden.strength(scaled_size, scale, color),
            synthetic_bold: props.synthetic_bold,
            skew: props.slant_degrees(),
        }
    }

    /// The cache key for glyph `glyph_id` drawn at device position (`x`, `y`), the pixel to draw
    /// it at, and the subpixel offset to rasterise it at.
    fn key(&self, glyph_id: u16, x: f32, y: f32) -> (GlyphKey, (f32, f32), (f32, f32)) {
        let (pixel_x, x_bin) = nearest_quarter(x);
        let (pixel_y, y_bin) = nearest_quarter(y);
        let key = GlyphKey {
            font_blob_id: self.font_blob_id,
            font_index: self.font_index,
            glyph_id,
            size_bits: self.scaled_size.to_bits(),
            subpx: (x_bin, y_bin),
            hint: self.hint,
            embolden_bits: self.embolden.to_bits(),
            synthetic_bold: self.synthetic_bold,
            skew_bits: self.skew.unwrap_or(0.0).to_bits(),
            instance: self.instance,
        };
        (
            key,
            (pixel_x, pixel_y),
            (f32::from(x_bin) / 4.0, f32::from(y_bin) / 4.0),
        )
    }
}

/// Renders what `vger` has recorded since `begin` into an image `surface_width` by `height`.
fn render_to_image(
    device: &Device,
    queue: &Queue,
    vger: &mut Vger,
    surface_width: u32,
    height: u32,
) -> Option<peniko::ImageBrush> {
    let width_align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT - 1;
    let width = (surface_width + width_align) & !width_align;
    let texture_desc = wgpu::TextureDescriptor {
        size: wgpu::Extent3d {
            width: surface_width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        label: Some("render_texture"),
        view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
    };
    let texture = device.create_texture(&texture_desc);
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let desc = wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: StoreOp::Store,
            },
            depth_slice: None,
        })],
        ..Default::default()
    };

    vger.encode(&desc);

    let bytes_per_pixel = 4;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (width as u64 * height as u64 * bytes_per_pixel),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bytes_per_row = width * bytes_per_pixel as u32;
    assert!(bytes_per_row.is_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT));

    let mut encoder =
        device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: None,
            },
        },
        texture_desc.size,
    );
    let command_buffer = encoder.finish();
    queue.submit(Some(command_buffer));
    device.poll(wgpu::PollType::wait_indefinitely()).ok()?;

    let slice = buffer.slice(..);
    let (tx, rx) = sync_channel(1);
    slice.map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());

    loop {
        if let Ok(r) = rx.try_recv() {
            break r.ok()?;
        }
        if let wgpu::PollStatus::WaitSucceeded =
            device.poll(wgpu::PollType::wait_indefinitely()).ok()?
        {
            rx.recv().ok()?.ok()?;
            break;
        }
    }

    let mut cropped_buffer = Vec::new();
    let buffer: Vec<u8> = slice.get_mapped_range().to_owned();

    let mut cursor = 0;
    let row_size = surface_width as usize * bytes_per_pixel as usize;
    for _ in 0..height {
        cropped_buffer.extend_from_slice(&buffer[cursor..(cursor + row_size)]);
        cursor += bytes_per_row as usize;
    }

    Some(peniko::ImageBrush::new(ImageData {
        data: Blob::new(Arc::new(cropped_buffer)),
        format: peniko::ImageFormat::Rgba8,
        alpha_type: peniko::ImageAlphaType::AlphaPremultiplied,
        width: surface_width,
        height,
    }))
    // RgbaImage::from_raw(surface_width, height, cropped_buffer).map(DynamicImage::ImageRgba8)
}

/// A clip as vger applies it: device-space bounds, the corner radius in device pixels, and the
/// scissor rect.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ActiveClip {
    bounds: Rect,
    radius: f32,
    scissor: floem_vger_rs::defs::LocalRect,
}

/// The clips pushed by `Renderer::clip` and not yet popped by `Renderer::clear_clip`.
#[derive(Debug, Default)]
struct ClipStack {
    active: Vec<ActiveClip>,
}

impl ClipStack {
    /// Pushes `clip` intersected with the active clip, and returns the result.
    ///
    /// vger's scissor is one rounded rect, so a clip inside another becomes the intersection of
    /// their device-space bounds, keeping a corner radius only where the intersection is that
    /// clip's own bounds.
    fn push(&mut self, clip: ActiveClip) -> ActiveClip {
        let active = match self.active.last() {
            None => clip,
            Some(outer) => {
                let bounds = outer.bounds.intersect(clip.bounds);
                let radius = if bounds == clip.bounds {
                    clip.radius
                } else if bounds == outer.bounds {
                    outer.radius
                } else {
                    0.
                };
                ActiveClip {
                    bounds,
                    radius,
                    scissor: floem_vger_rs::defs::LocalRect::new(
                        floem_vger_rs::defs::LocalPoint::new(bounds.x0 as f32, bounds.y0 as f32),
                        floem_vger_rs::defs::LocalSize::new(
                            bounds.width() as f32,
                            bounds.height() as f32,
                        ),
                    ),
                }
            }
        };
        self.active.push(active);
        active
    }

    /// Pops the last clip and returns the clip active again, if any. A pop with nothing pushed
    /// leaves drawing unclipped.
    fn pop(&mut self) -> Option<ActiveClip> {
        self.active.pop();
        self.active()
    }

    fn clear(&mut self) {
        self.active.clear();
    }

    fn active(&self) -> Option<ActiveClip> {
        self.active.last().copied()
    }

    /// The device-space bounds glyph culling keeps to.
    fn bounds(&self) -> Option<Rect> {
        self.active().map(|clip| clip.bounds)
    }
}

fn apply_scissor(vger: &mut Vger, clip: Option<ActiveClip>) {
    match clip {
        Some(clip) => vger.scissor(clip.scissor, clip.radius),
        None => vger.reset_scissor(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use floem_vger_rs::defs::LocalSize;
    use peniko::color::palette::css;
    use peniko::kurbo::{BezPath, Circle};

    #[test]
    fn a_surface_is_see_through_only_for_a_window_that_is_and_a_system_that_can() {
        use CompositeAlphaMode::{Auto, Inherit, Opaque, PostMultiplied, PreMultiplied};
        use wgpu::Backend::{Metal, Vulkan};
        for (transparent, offered, backend, want) in [
            (false, &[Opaque, PreMultiplied][..], Vulkan, Auto),
            (false, &[Opaque, PostMultiplied], Metal, Auto),
            (true, &[Opaque, PreMultiplied], Vulkan, PreMultiplied),
            (
                true,
                &[PostMultiplied, PreMultiplied],
                Vulkan,
                PreMultiplied,
            ),
            (true, &[Opaque, PostMultiplied], Metal, PostMultiplied),
            (true, &[Opaque, PostMultiplied], Vulkan, Auto),
            (true, &[Opaque, Inherit], Vulkan, Auto),
        ] {
            let got = alpha_mode(transparent, offered, backend);
            assert_eq!(got, want, "{transparent}, {offered:?}, {backend:?}");
        }
    }

    fn run() -> RunGlyphs {
        RunGlyphs {
            font_blob_id: 1,
            font_index: 0,
            scaled_size: 12.0,
            hint: false,
            instance: FontInstance::DEFAULT,
            embolden: 0.0,
            synthetic_bold: false,
            skew: None,
        }
    }

    #[test]
    fn every_run_input_that_changes_the_raster_changes_the_key() {
        let base = run().key(5, 10.0, 20.0).0;
        let variants = [
            (
                "face index",
                RunGlyphs {
                    font_index: 1,
                    ..run()
                },
            ),
            (
                "hinting",
                RunGlyphs {
                    hint: true,
                    ..run()
                },
            ),
            (
                "embolden strength",
                RunGlyphs {
                    embolden: 0.5,
                    ..run()
                },
            ),
            (
                "synthetic bold",
                RunGlyphs {
                    synthetic_bold: true,
                    ..run()
                },
            ),
            (
                "exact size",
                RunGlyphs {
                    scaled_size: 12.4,
                    ..run()
                },
            ),
            (
                "skew",
                RunGlyphs {
                    skew: Some(14.0),
                    ..run()
                },
            ),
            (
                "skew's lowest bit",
                RunGlyphs {
                    skew: Some(f32::from_bits(1)),
                    ..run()
                },
            ),
        ];
        let sharing: Vec<&str> = variants
            .iter()
            .filter(|(_, variant)| variant.key(5, 10.0, 20.0).0 == base)
            .map(|(name, _)| *name)
            .collect();
        assert!(
            sharing.is_empty(),
            "these inputs leave the key unchanged: {sharing:?}"
        );
    }

    #[test]
    fn draws_in_one_bin_share_a_key_and_rasterise_at_the_bin_offset() {
        let (first, _, first_offset) = run().key(5, 10.13, 20.38);
        let (second, _, second_offset) = run().key(5, 10.37, 20.62);
        assert_eq!(first, second, "one bin, one key");
        assert_eq!(
            (first_offset, second_offset),
            ((0.25, 0.5), (0.25, 0.5)),
            "both rasterise at the bin's offset"
        );
    }

    #[test]
    fn identical_draws_share_a_key() {
        assert_eq!(run().key(5, 10.3, 20.7).0, run().key(5, 10.3, 20.7).0);
    }

    fn clip(x0: f64, y0: f64, x1: f64, y1: f64, radius: f32) -> ActiveClip {
        ActiveClip {
            bounds: Rect::new(x0, y0, x1, y1),
            radius,
            scissor: LocalRect::new(
                LocalPoint::new(x0 as f32, y0 as f32),
                LocalSize::new((x1 - x0) as f32, (y1 - y0) as f32),
            ),
        }
    }

    #[test]
    fn a_clip_inside_a_clip_is_their_intersection_until_it_is_popped() {
        let mut clips = ClipStack::default();
        let outer = clip(10., 10., 60., 60., 0.);
        clips.push(outer);
        clips.push(clip(40., 40., 90., 90., 0.));
        assert_eq!(
            clips.active().map(|c| c.bounds),
            Some(Rect::new(40., 40., 60., 60.)),
            "both pushed"
        );
        assert_eq!(clips.pop(), Some(outer), "one popped");
        assert_eq!(clips.pop(), None, "both popped");
        assert_eq!(clips.pop(), None, "a pop with nothing pushed");
        assert_eq!(clips.active(), None);
    }

    #[test]
    fn an_intersection_keeps_the_radius_of_the_clip_it_equals() {
        let mut clips = ClipStack::default();
        clips.push(clip(0., 0., 100., 100., 4.));
        let inner = clips.push(clip(20., 20., 50., 50., 6.));
        assert_eq!(
            (inner.bounds, inner.radius),
            (Rect::new(20., 20., 50., 50.), 6.)
        );
        assert_eq!(
            inner.scissor,
            clip(20., 20., 50., 50., 6.).scissor,
            "the scissor is the intersection"
        );

        let mut clips = ClipStack::default();
        clips.push(clip(20., 20., 50., 50., 6.));
        let larger = clips.push(clip(0., 0., 100., 100., 4.));
        assert_eq!(
            (larger.bounds, larger.radius),
            (Rect::new(20., 20., 50., 50.), 6.),
            "a larger inner clip keeps the outer clip"
        );

        let mut clips = ClipStack::default();
        clips.push(clip(0., 0., 50., 50., 4.));
        let partial = clips.push(clip(30., 30., 80., 80., 6.));
        assert_eq!(
            (partial.bounds, partial.radius),
            (Rect::new(30., 30., 50., 50.), 0.),
            "an intersection that is neither clip has square corners"
        );
    }

    #[test]
    fn a_new_frame_starts_with_no_clip() {
        let mut clips = ClipStack::default();
        clips.push(clip(10., 10., 60., 60., 0.));
        clips.push(clip(40., 40., 90., 90., 0.));
        clips.clear();
        assert_eq!(clips.active(), None);
        assert_eq!(
            clips.push(clip(70., 70., 90., 90., 0.)).bounds,
            Rect::new(70., 70., 90., 90.),
            "the first clip of the frame is not cut by the last frame's"
        );
    }

    #[test]
    fn glyph_culling_keeps_to_the_active_clip() {
        let mut clips = ClipStack::default();
        assert_eq!(clips.bounds(), None);
        clips.push(clip(10., 10., 60., 60., 0.));
        clips.push(clip(40., 0., 90., 90., 0.));
        assert_eq!(clips.bounds(), Some(Rect::new(40., 10., 60., 60.)));
        clips.pop();
        assert_eq!(clips.bounds(), Some(Rect::new(10., 10., 60., 60.)));
        clips.pop();
        assert_eq!(clips.bounds(), None);
    }

    const SIZE: u32 = 100;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> LocalRect {
        clip(x0, y0, x1, y1, 0.).scissor
    }

    /// The colour at the centre of each cell of a 10 px grid: `r`, `g`, `b`, or `.` for nothing.
    fn colour_grid(pixels: &[u8]) -> Vec<String> {
        (0..SIZE / 10)
            .map(|row| {
                (0..SIZE / 10)
                    .map(|col| {
                        let at = (((row * 10 + 5) * SIZE + col * 10 + 5) * 4) as usize;
                        match pixels[at..at + 4] {
                            [_, _, _, 0] => '.',
                            [r, g, b, _] if r > g && r > b => 'r',
                            [r, g, b, _] if g > r && g > b => 'g',
                            _ => 'b',
                        }
                    })
                    .collect()
            })
            .collect()
    }

    fn gpu_vger() -> (Arc<Device>, Arc<Queue>, Vger) {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let adapter = futures::executor::block_on(
            wgpu::util::initialize_adapter_from_env_or_default(&instance, None),
        )
        .expect("a GPU adapter");
        let (device, queue) =
            futures::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .expect("a device");
        let (device, queue) = (Arc::new(device), Arc::new(queue));
        let vger = Vger::new(device.clone(), queue.clone(), TextureFormat::Rgba8Unorm);
        (device, queue, vger)
    }

    #[test]
    #[ignore = "needs a GPU adapter"]
    fn runs_with_different_variation_coordinates_get_different_keys() {
        let (_, _, mut vger) = gpu_vger();
        let regular = RunGlyphs {
            instance: vger.font_instance(&[0]),
            ..run()
        };
        let bold = RunGlyphs {
            instance: vger.font_instance(&[9830]),
            ..run()
        };
        assert_ne!(regular.key(5, 10.0, 20.0).0, bold.key(5, 10.0, 20.0).0);
    }

    #[test]
    #[ignore = "needs a GPU adapter"]
    fn vger_draws_inside_nested_clips_then_the_outer_clip_then_unclipped() {
        let (device, queue, mut vger) = gpu_vger();
        vger.begin(SIZE as f32, SIZE as f32, 1.0);
        let red = vger.color_paint(floem_vger_rs::Color::new(1., 0., 0., 1.));
        let green = vger.color_paint(floem_vger_rs::Color::new(0., 1., 0., 1.));
        let blue = vger.color_paint(floem_vger_rs::Color::new(0., 0., 1., 1.));

        // A is 10..60 and B is 40..90 on both axes. Each draw fills a region the others leave
        // alone, so the image shows the clip each one got.
        let mut clips = ClipStack::default();
        clips.push(clip(10., 10., 60., 60., 0.));
        let both = clips.push(clip(40., 40., 90., 90., 0.));
        apply_scissor(&mut vger, Some(both));
        vger.fill_rect(rect(40., 40., 100., 100.), 0., red, 0.);
        let outer = clips.pop();
        apply_scissor(&mut vger, outer);
        vger.fill_rect(rect(0., 0., 40., 100.), 0., green, 0.);
        let none = clips.pop();
        apply_scissor(&mut vger, none);
        vger.fill_rect(rect(60., 0., 100., 40.), 0., blue, 0.);

        let image = render_to_image(&device, &queue, &mut vger, SIZE, SIZE).expect("an image");
        assert_eq!(
            colour_grid(image.image.data.data()),
            [
                "......bbbb",
                ".ggg..bbbb",
                ".ggg..bbbb",
                ".ggg..bbbb",
                ".gggrr....",
                ".gggrr....",
                "..........",
                "..........",
                "..........",
                "..........",
            ],
            "red only inside A and B, green only inside A, blue unclipped"
        );
    }

    fn pixel(image: &peniko::ImageBrush, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * SIZE + x) * 4) as usize;
        image.image.data.data()[at..at + 4].try_into().unwrap()
    }

    #[test]
    #[ignore = "needs a GPU adapter"]
    fn a_picture_keeps_the_alpha_of_what_is_drawn() {
        let (device, queue, mut vger) = gpu_vger();
        vger.begin(SIZE as f32, SIZE as f32, 1.0);
        let half_red = vger.color_paint(floem_vger_rs::Color::new(1., 0., 0., 0.5));
        let white = vger.color_paint(floem_vger_rs::Color::new(1., 1., 1., 1.));
        vger.fill_rect(rect(50., 0., 100., 100.), 0., white, 0.);
        vger.fill_rect(rect(0., 0., 100., 100.), 0., half_red, 0.);
        let image = render_to_image(&device, &queue, &mut vger, SIZE, SIZE).expect("an image");
        assert_eq!(pixel(&image, 25, 50), [128, 0, 0, 128], "on nothing");
        assert_eq!(pixel(&image, 75, 50), [255, 128, 128, 255], "on white");
    }

    /// Whether the pixel of a picture is drawn, or `None` if the edge of a shape goes through it.
    fn drawn(image: &peniko::ImageBrush, x: u32, y: u32) -> Option<bool> {
        match pixel(image, x, y)[3] {
            0 => Some(false),
            255 => Some(true),
            _ => None,
        }
    }

    #[test]
    #[ignore = "needs a GPU adapter"]
    fn a_box_is_drawn_as_its_transform_puts_it() {
        let (device, queue, mut vger) = gpu_vger();
        let centered = Rect::new(-30., -10., 30., 10.);
        let middle = Affine::translate((50., 50.));
        let wide = middle * Affine::rotate(0.5) * Affine::scale_non_uniform(1.2, 0.8);
        let transforms = [
            ("not turned", middle),
            ("turned", middle * Affine::rotate(0.5)),
            (
                "a quarter turn",
                middle * Affine::rotate(std::f64::consts::FRAC_PI_2),
            ),
            ("half a turn", middle * Affine::rotate(std::f64::consts::PI)),
            ("turned back", middle * Affine::rotate(-2.5)),
            ("a mirror", middle * Affine::FLIP_X * Affine::rotate(0.5)),
            ("scaled and turned", wide),
        ];
        let skewed = middle * Affine::scale_non_uniform(1.2, 0.8) * Affine::rotate(0.5);
        assert!(!draw_box(&mut vger, skewed, centered, |_, _, _| panic!(
            "not a box"
        )));
        // Beside the point that it turns about, where a mirror puts it on the other side.
        let beside = Rect::new(-30., -10., 12., 7.);
        let shapes = [centered, beside];
        for ((what, transform), shape) in transforms
            .into_iter()
            .flat_map(|transform| shapes.map(|shape| (transform, shape)))
        {
            for width in [None, Some(4.0)] {
                vger.begin(SIZE as f32, SIZE as f32, 1.0);
                let red = vger.color_paint(floem_vger_rs::Color::new(1., 0., 0., 1.));
                let drew = match width {
                    None => draw_box(&mut vger, transform, shape, |vger, rect, _| {
                        vger.fill_rect(rect, 0., red, 0.);
                    }),
                    Some(width) => draw_box(&mut vger, transform, shape, |vger, rect, _| {
                        vger.stroke_rect(rect.min(), rect.max(), 0., width, red);
                    }),
                };
                assert!(drew, "{what}");
                let image =
                    render_to_image(&device, &queue, &mut vger, SIZE, SIZE).expect("an image");
                for y in 0..SIZE {
                    for x in 0..SIZE {
                        let at = transform.inverse() * Point::new(x as f64 + 0.5, y as f64 + 0.5);
                        // How far `at` is out of the box, by the edge it is furthest out of.
                        let out = (shape.x0 - at.x)
                            .max(at.x - shape.x1)
                            .max(shape.y0 - at.y)
                            .max(at.y - shape.y1);
                        let out =
                            width.map_or(out, |width: f32| out.abs() - f64::from(width) / 2.0);
                        if out.abs() > 1.5 {
                            assert_eq!(
                                drawn(&image, x, y),
                                Some(out < 0.0),
                                "{what}, width {width:?}: pixel ({x}, {y})"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "needs a GPU adapter"]
    fn a_gradient_goes_with_the_shape_it_fills() {
        use peniko::Gradient;
        use tiny_skia::{FillRule, GradientStop, LinearGradient, PathBuilder, SpreadMode};
        let (device, queue, mut vger) = gpu_vger();
        let away = Affine::translate((55., 30.));
        let transforms = [
            ("at the corner", Affine::IDENTITY),
            ("further right", away),
            ("at scale 2", Affine::scale(2.)),
            ("further right at scale 2", away * Affine::scale(2.)),
            (
                "wider than high",
                away * Affine::scale_non_uniform(1.5, 0.5),
            ),
            ("turned", away * Affine::rotate(0.5)),
            ("a mirror", away * Affine::FLIP_X),
            (
                "skewed",
                away * Affine::scale_non_uniform(1.5, 0.7) * Affine::rotate(0.5),
            ),
        ];
        let (red, blue) = (css::RED, css::BLUE);
        let gradients = [
            ((0., 0.), (40., 0.), [0.0, 1.0]),
            ((10., 5.), (30., 25.), [0.0, 1.0]),
            ((10., 0.), (40., 10.), [0.25, 0.75]),
        ];
        let boxed = Rect::new(0., 0., 40., 30.);
        let mut round = BezPath::new();
        round.extend(Circle::new((20., 15.), 15.).path_elements(0.01));
        for (what, transform) in transforms {
            for (start, end, offsets) in gradients {
                let brush = Gradient::new_linear(start, end)
                    .with_stops([(offsets[0], red), (offsets[1], blue)]);
                let point = |(x, y): (f64, f64)| tiny_skia::Point::from_xy(x as f32, y as f32);
                let paint = tiny_skia::Paint {
                    shader: LinearGradient::new(
                        point(start),
                        point(end),
                        vec![
                            GradientStop::new(
                                offsets[0],
                                tiny_skia::Color::from_rgba8(255, 0, 0, 255),
                            ),
                            GradientStop::new(
                                offsets[1],
                                tiny_skia::Color::from_rgba8(0, 0, 255, 255),
                            ),
                        ],
                        SpreadMode::Pad,
                        tiny_skia::Transform::identity(),
                    )
                    .unwrap(),
                    ..Default::default()
                };
                let [a, b, c, d, e, f] = transform.as_coeffs().map(|c| c as f32);
                let to = tiny_skia::Transform::from_row(a, b, c, d, e, f);
                for shape in ["a box", "a path", "a stroked box", "a stroked line"] {
                    let mut wanted = tiny_skia::Pixmap::new(SIZE, SIZE).unwrap();
                    let all = PathBuilder::from_rect(
                        tiny_skia::Rect::from_xywh(-90., -90., 300., 300.).unwrap(),
                    );
                    wanted.fill_path(&all, &paint, FillRule::Winding, to, None);
                    vger.begin(SIZE as f32, SIZE as f32, 1.0);
                    let brush = BrushRef::from(&brush);
                    let stroke = Stroke::new(8.0);
                    match shape {
                        "a box" => fill_shape(&mut vger, transform, &boxed, brush, 0.),
                        "a path" => fill_shape(&mut vger, transform, &round, brush, 0.),
                        "a stroked box" => {
                            stroke_shape(&mut vger, transform, &boxed, brush, &stroke)
                        }
                        _ => {
                            let line = peniko::kurbo::Line::new((5., 5.), (35., 25.));
                            stroke_shape(&mut vger, transform, &line, brush, &stroke)
                        }
                    }
                    let image =
                        render_to_image(&device, &queue, &mut vger, SIZE, SIZE).expect("an image");
                    let mut compared = 0;
                    for (x, y) in (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (x, y))) {
                        let got = pixel(&image, x, y);
                        if got[3] != 255 {
                            continue;
                        }
                        compared += 1;
                        let want = wanted.pixel(x, y).unwrap();
                        let want = [want.red(), want.green(), want.blue(), want.alpha()];
                        assert!(
                            got.iter()
                                .zip(want)
                                .all(|(got, want)| got.abs_diff(want) <= 4),
                            "{shape} {what}, {start:?} to {end:?}: ({x}, {y}) is {got:?}, not {want:?}"
                        );
                    }
                    assert!(compared > 50, "{shape} {what}: {compared} pixels");
                }
            }
        }
    }

    #[test]
    #[ignore = "needs a GPU adapter"]
    fn a_stroked_box_has_the_corners_of_its_join() {
        let (device, queue, mut vger) = gpu_vger();
        let boxed = Rect::new(30., 30., 70., 70.);
        for (join, is_square) in [
            (Join::Miter, true),
            (Join::Round, false),
            (Join::Bevel, false),
        ] {
            vger.begin(SIZE as f32, SIZE as f32, 1.0);
            let stroke = Stroke::new(20.0).with_join(join);
            let red = BrushRef::from(css::RED);
            stroke_shape(&mut vger, Affine::IDENTITY, &boxed, red, &stroke);
            let image = render_to_image(&device, &queue, &mut vger, SIZE, SIZE).expect("an image");
            assert_eq!(drawn(&image, 21, 50), Some(true), "{join:?}: an edge");
            assert_eq!(drawn(&image, 21, 21), Some(is_square), "{join:?}: a corner");
        }
    }

    #[test]
    #[ignore = "needs a GPU adapter"]
    fn a_path_is_filled_wherever_its_winding_is_not_zero() {
        let (device, queue, mut vger) = gpu_vger();
        let square = |x0, y0, x1, y1| Rect::new(x0, y0, x1, y1).to_path(0.1);
        let circle = |x, y, radius| Circle::new((x, y), radius).to_path(0.01);
        let paths = [
            ("one part", vec![circle(40., 40., 30.)]),
            (
                "a hole and a part beside it",
                vec![
                    square(0., 0., 40., 40.),
                    square(10., 10., 30., 30.).reverse_subpaths(),
                    square(60., 60., 80., 80.),
                ],
            ),
            (
                "an open part, and one that begins where it ends",
                vec![
                    BezPath::from_svg("M0,0 L40,0 L40,40").unwrap(),
                    BezPath::from_svg("M40,40 L80,40 L40,70").unwrap(),
                ],
            ),
            (
                "one inside the other, both the same way round",
                vec![square(0., 0., 40., 40.), square(10., 10., 30., 30.)],
            ),
            (
                "two that overlap",
                vec![circle(30., 40., 25.), circle(50., 40., 25.)],
            ),
            (
                "two that overlap, each the other way round",
                vec![
                    circle(30., 40., 25.),
                    circle(50., 40., 25.).reverse_subpaths(),
                ],
            ),
            (
                "round holes",
                vec![
                    square(0., 0., 80., 80.),
                    circle(25., 30., 15.).reverse_subpaths(),
                    circle(55., 50., 20.).reverse_subpaths(),
                ],
            ),
        ];
        for (what, parts) in paths {
            // kurbo gives the winding of closed parts only.
            let mut closed = BezPath::new();
            for part in &parts {
                closed.extend(part);
                closed.close_path();
            }
            let path: BezPath = parts.into_iter().flatten().collect();
            vger.begin(SIZE as f32, SIZE as f32, 1.0);
            let red = vger.color_paint(floem_vger_rs::Color::new(1., 0., 0., 1.));
            fill_path(&mut vger, Affine::translate((10., 10.)), &path, red);
            let image = render_to_image(&device, &queue, &mut vger, SIZE, SIZE).expect("an image");
            for y in 0..SIZE {
                for x in 0..SIZE {
                    let filled = |n: i32| {
                        let at = Vec2::new((n % 3 - 1) as f64, (n / 3 - 1) as f64) * 1.5;
                        closed.winding(Point::new(x as f64 - 9.5, y as f64 - 9.5) + at) != 0
                    };
                    if (0..9).all(|n| filled(n) == filled(4)) {
                        let want = Some(filled(4));
                        assert_eq!(drawn(&image, x, y), want, "{what}: pixel ({x}, {y})");
                    }
                }
            }
        }
    }

    const FIRA_SANS: &[u8] = include_bytes!("../../../examples/webgpu/fonts/FiraSans-Medium.ttf");

    /// The left and bottom edges of the left stem of Fira Sans' "H", drawn at 28 px with its
    /// origin at (`x`, `y`), as the coverage of the stem's edge pixels puts them.
    fn h_stem_edges(
        device: &Device,
        queue: &Queue,
        vger: &mut Vger,
        (x, y): (f32, f32),
    ) -> (f32, f32) {
        let font_ref = FontRef::from_index(FIRA_SANS, 0).expect("Fira Sans");
        let glyph_id = font_ref.charmap().map('H');
        let run = RunGlyphs {
            scaled_size: 28.0,
            instance: vger.font_instance(&[]),
            ..run()
        };
        vger.begin(SIZE as f32, SIZE as f32, 1.0);
        let white = vger.color_paint(floem_vger_rs::Color::new(1., 1., 1., 1.));
        let ground = SIZE as f64 + 10.;
        vger.fill_rect(rect(-10., -10., ground, ground), 0., white, 0.);
        let black = vger.color_paint(floem_vger_rs::Color::new(0., 0., 0., 1.));
        draw_glyph(vger, &run, font_ref, &[], glyph_id, x, y, black);
        let image = render_to_image(device, queue, vger, SIZE, SIZE).expect("an image");
        let pixels = image.image.data.data();
        let ink =
            |px: u32, py: u32| 1.0 - f32::from(pixels[((py * SIZE + px) * 4) as usize]) / 255.0;
        // The stem's middle column is right of the leftmost one that is fully covered somewhere.
        let stem = (0..SIZE)
            .find(|&px| (0..SIZE).any(|py| ink(px, py) == 1.0))
            .expect("a stem")
            + 1;
        let row = (0..SIZE)
            .find(|&py| ink(stem, py) == 1.0)
            .expect("a stem row");
        let first = (0..SIZE).find(|&px| ink(px, row) > 0.0).expect("ink");
        let last = (0..SIZE)
            .rev()
            .find(|&py| ink(stem, py) > 0.0)
            .expect("ink");
        (
            first as f32 + 1.0 - ink(first, row),
            last as f32 + ink(stem, last),
        )
    }

    #[test]
    #[ignore = "needs a GPU adapter"]
    fn a_glyph_is_drawn_on_average_where_it_is_asked_for() {
        let (device, queue, mut vger) = gpu_vger();
        let mut edges = |at| h_stem_edges(&device, &queue, &mut vger, (20.0 + at, 60.0 + at));
        let (whole_left, whole_bottom) = edges(0.0);
        // A place in each of 16 parts of a pixel, and so none half way between two quarters.
        let misses: Vec<[f32; 2]> = (0..16)
            .map(|part| (part as f32 + 0.5) / 16.0)
            .map(|at| {
                let (left, bottom) = edges(at);
                [left - whole_left - at, bottom - whole_bottom - at]
            })
            .collect();
        for (axis, name) in ["x", "y"].into_iter().enumerate() {
            let misses: Vec<f32> = misses.iter().map(|miss| miss[axis]).collect();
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
        for off in [-0.01, 0.01] {
            assert_eq!(
                edges(off),
                (whole_left, whole_bottom),
                "{off} from a whole pixel"
            );
        }
    }

    #[test]
    #[ignore = "needs a GPU adapter"]
    fn a_glyph_sits_on_its_baseline_at_every_fractional_y() {
        let (device, queue, mut vger) = gpu_vger();
        for fract in [0.0, 0.25, 0.5, 0.75] {
            let baseline = 60.0 + fract;
            let (_, bottom) = h_stem_edges(&device, &queue, &mut vger, (20.0, baseline));
            assert!(
                (bottom - baseline).abs() <= 0.25,
                "an H on a baseline at {baseline} has its bottom edge at {bottom}"
            );
        }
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

    #[test]
    fn a_runs_skew_is_the_angle_its_glyph_transform_slants_by() {
        let font = peniko::FontData::new(Blob::new(Arc::new(FIRA_SANS.to_vec())), 0);
        for degrees in [14.0, 20.0, -14.0] {
            let props = GlyphRunProps::new(&font).glyph_transform(slanted(degrees));
            let skew = RunGlyphs::new(&props, 1.0, PLAIN, css::BLACK, FontInstance::DEFAULT)
                .skew
                .expect("a skew");
            assert!(
                (f64::from(skew) - degrees).abs() < 0.01,
                "a run slanted by {degrees} degrees has a skew of {skew}"
            );
        }
    }

    #[test]
    #[ignore = "needs a GPU adapter"]
    fn slanted_text_leans_right_by_its_angle() {
        let (device, queue, mut vger) = gpu_vger();
        let font = peniko::FontData::new(Blob::new(Arc::new(FIRA_SANS.to_vec())), 0);
        let font_ref = FontRef::from_index(FIRA_SANS, 0).expect("Fira Sans");
        let glyph_id = font_ref.charmap().map('I');
        for degrees in [0.0, 14.0] {
            let props = GlyphRunProps::new(&font)
                .font_size(40.0)
                .glyph_transform(slanted(degrees));
            let run = RunGlyphs::new(&props, 1.0, PLAIN, css::BLACK, vger.font_instance(&[]));
            vger.begin(SIZE as f32, SIZE as f32, 1.0);
            let black = vger.color_paint(floem_vger_rs::Color::new(0., 0., 0., 1.));
            draw_glyph(&mut vger, &run, font_ref, &[], glyph_id, 20.0, 60.0, black);
            let image = render_to_image(&device, &queue, &mut vger, SIZE, SIZE).expect("an image");
            let lean = lean(image.image.data.data());
            assert!(
                (lean - degrees).abs() < 1.0,
                "an I slanted by {degrees} degrees leans {lean} degrees to the right"
            );
        }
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

    /// Fira Sans' "I" with its origin at (20, 80), as RGBA rows of a [`SIZE`] square, with the
    /// coverage as its alpha.
    fn drawn_i(
        (device, queue, vger): &mut (Arc<Device>, Arc<Queue>, Vger),
        size: f32,
        scale: f64,
        embolden: EmboldenRule,
        color: Color,
        synthetic_bold: bool,
        glyph_transform: Option<Affine>,
    ) -> Vec<u8> {
        let font = peniko::FontData::new(Blob::new(Arc::new(FIRA_SANS.to_vec())), 0);
        let font_ref = FontRef::from_index(FIRA_SANS, 0).expect("Fira Sans");
        let props = GlyphRunProps::new(&font)
            .font_size(size)
            .brush(color)
            .glyph_transform(glyph_transform)
            .synthetic_bold(synthetic_bold);
        let run = RunGlyphs::new(&props, scale, embolden, color, FontInstance::DEFAULT);
        vger.begin(SIZE as f32, SIZE as f32, 1.0);
        // On a ground, as vger squares the alpha it leaves on nothing.
        let ground = if color == css::WHITE { 0.0 } else { 1.0 };
        let ground_paint = vger.color_paint(floem_vger_rs::Color::new(ground, ground, ground, 1.));
        vger.fill_rect(rect(-10., -10., 110., 110.), 0., ground_paint, 0.);
        let ink = vger.color_paint(vger_color(color));
        let glyph_id = font_ref.charmap().map('I');
        draw_glyph(vger, &run, font_ref, &[], glyph_id, 20.0, 80.0, ink);
        let image = render_to_image(device, queue, vger, SIZE, SIZE).expect("an image");
        let ink = color.components[0];
        let mut pixels = image.image.data.data().to_vec();
        for pixel in pixels.chunks_mut(4) {
            let coverage = (f32::from(pixel[0]) / 255.0 - ground) / (ink - ground);
            pixel[3] = (coverage * 255.0).round() as u8;
        }
        pixels
    }

    fn drawn_stem(
        gpu: &mut (Arc<Device>, Arc<Queue>, Vger),
        size: f32,
        scale: f64,
        embolden: EmboldenRule,
        color: Color,
        synthetic_bold: bool,
    ) -> Stem {
        let frame = drawn_i(gpu, size, scale, embolden, color, synthetic_bold, None);
        Stem::new(
            |x, y| frame[((y * SIZE + x) * 4 + 3) as usize],
            size * scale as f32,
        )
    }

    #[test]
    #[ignore = "needs a GPU adapter"]
    fn synthetic_bold_thickens_a_stroke_by_skias_width() {
        let mut gpu = gpu_vger();
        // The width Skia adds at each size, as in floem_renderer's own test.
        for (size, scale, added) in [
            (9.0, 1.0, 0.375),
            (16.0, 1.0, 0.623_457),
            (36.0, 1.0, 1.125),
            (72.0, 1.0, 2.25),
            (18.0, 2.0, 1.125),
        ] {
            let regular = drawn_stem(&mut gpu, size, scale, PLAIN, css::BLACK, false);
            let bold = drawn_stem(&mut gpu, size, scale, PLAIN, css::BLACK, true);
            let grown = bold.width - regular.width;
            assert!(
                (grown - added).abs() < 0.03,
                "at {size} px and scale {scale} the stem grows by {grown}, not {added}"
            );
        }
    }

    #[test]
    #[ignore = "needs a GPU adapter"]
    fn synthetic_bold_grows_a_glyph_alike_on_each_side() {
        let mut gpu = gpu_vger();
        for (size, scale, each) in [(36.0, 1.0, 0.5625), (72.0, 1.0, 1.125), (18.0, 2.0, 0.5625)] {
            let regular = drawn_stem(&mut gpu, size, scale, PLAIN, css::BLACK, false);
            let bold = drawn_stem(&mut gpu, size, scale, PLAIN, css::BLACK, true);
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
    #[ignore = "needs a GPU adapter"]
    fn synthetic_bold_adds_to_the_windows_embolden() {
        let mut gpu = gpu_vger();
        let window = drawn_stem(
            &mut gpu,
            36.0,
            1.0,
            EmboldenRule::Fixed(0.25),
            css::BLACK,
            false,
        );
        let both = drawn_stem(
            &mut gpu,
            36.0,
            1.0,
            EmboldenRule::Fixed(0.25),
            css::BLACK,
            true,
        );
        let (left, width) = (window.left - both.left, both.width - window.width);
        assert!(
            (left - 0.5625).abs() < 0.05 && (width - 1.125).abs() < 0.05,
            "in a window with an embolden of its own the stem grows by {width}, {left} of it left"
        );
    }

    #[test]
    #[ignore = "needs a GPU adapter"]
    fn synthetic_bold_keeps_the_slant() {
        let mut gpu = gpu_vger();
        let mut lean = |bold| {
            let frame = drawn_i(&mut gpu, 72.0, 1.0, PLAIN, css::BLACK, bold, slanted(14.0));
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

    /// The variable test font's "G", drawn as a red color outline.
    const COLOR_FONT: &[u8] =
        include_bytes!("../../tiny_skia_renderer/tests/fonts/NotoSansSubset-COLR.ttf");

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
    #[ignore = "needs a GPU adapter"]
    fn by_the_macos_rule_a_stroke_grows_by_its_size_on_screen_and_its_color() {
        let mut gpu = gpu_vger();
        let grey = Color::from_rgb8(0xab, 0xb2, 0xbf);
        for (size, scale, color, grown) in [
            (26.0, 1.0, css::BLACK, 0.304),
            (13.0, 2.0, css::BLACK, 0.304),
            (26.0, 1.0, grey, 0.564),
            (13.0, 2.0, grey, 0.564),
            (26.0, 1.0, css::WHITE, 0.6),
            (72.0, 1.0, css::BLACK, 0.6),
        ] {
            let thin = drawn_stem(&mut gpu, size, scale, PLAIN, color, false);
            let thick = drawn_stem(&mut gpu, size, scale, EmboldenRule::MacOs, color, false);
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
    #[ignore = "needs a GPU adapter"]
    fn an_amount_of_the_apps_own_grows_a_stroke_alike_to_the_left_and_right() {
        let mut gpu = gpu_vger();
        for (size, scale, each) in [(36.0, 1.0, 0.25), (18.0, 2.0, 0.5)] {
            let own = EmboldenRule::Fixed(0.25);
            let thin = drawn_stem(&mut gpu, size, scale, PLAIN, css::WHITE, false);
            let thick = drawn_stem(&mut gpu, size, scale, own, css::WHITE, false);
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
    #[ignore = "needs a GPU adapter"]
    fn synthetic_bold_comes_on_top_of_the_macos_rule() {
        let mut gpu = gpu_vger();
        let thin = drawn_stem(&mut gpu, 36.0, 1.0, PLAIN, css::BLACK, false);
        let thick = drawn_stem(&mut gpu, 36.0, 1.0, EmboldenRule::MacOs, css::BLACK, true);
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

    #[test]
    fn a_glyph_in_black_and_in_white_has_two_keys_by_the_macos_rule() {
        let font = peniko::FontData::new(Blob::new(Arc::new(FIRA_SANS.to_vec())), 0);
        let props = GlyphRunProps::new(&font);
        let key = |color| {
            let rule = EmboldenRule::MacOs;
            RunGlyphs::new(&props, 1.0, rule, color, FontInstance::DEFAULT).key(5, 10.0, 20.0)
        };
        assert_ne!(key(css::BLACK), key(css::WHITE));
        assert_eq!(
            key(css::BLACK),
            key(Color::from_rgb8(99, 99, 99)),
            "one step"
        );
    }
}
