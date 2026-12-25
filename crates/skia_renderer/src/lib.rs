use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use anyrender::{
    AntiAliasing, BoxShadowKind, GlyphPixelSnap, ImageRenderer as _, NonUniformRoundedRect,
    WindowRenderer as _,
};
use anyrender_skia::{
    SkiaBackendPreference, SkiaImageRenderer, SkiaRendererOptions, SkiaWindowRenderer,
};
use floem_renderer::text::{FontEmbolden, Glyph, GlyphRunProps};
use floem_renderer::{FinishedFrame, Img, Renderer, Svg};
use peniko::kurbo::{Affine, BezPath, Point, Rect, RoundedRect, Shape, Size, Stroke, Vec2};
use peniko::{
    Blob, Brush, BrushRef, Compose, Fill, ImageAlphaType, ImageData, ImageFormat, Mix, Style,
};
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};
use resvg::tiny_skia::{Pixmap, Transform};
use winit::window::Window;

const PATH_TOLERANCE: f64 = 0.1;

#[cfg(any(target_os = "macos", target_os = "ios"))]
const GPU_BACKEND: SkiaBackendPreference = SkiaBackendPreference::Metal;
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
const GPU_BACKEND: SkiaBackendPreference = SkiaBackendPreference::OpenGL;

enum Command {
    Stroke {
        shape: BezPath,
        brush: Brush,
        stroke: Stroke,
        transform: Affine,
    },
    Fill {
        shape: BezPath,
        brush: Brush,
        transform: Affine,
    },
    BoxShadow {
        rect: Rect,
        brush: peniko::Color,
        radius: f64,
        std_dev: f64,
        transform: Affine,
    },
    PushLayer {
        blend: peniko::BlendMode,
        alpha: f32,
        transform: Affine,
        clip: BezPath,
    },
    PushClip {
        transform: Affine,
        clip: BezPath,
    },
    PopLayer,
    Glyphs {
        font: peniko::FontData,
        font_size: f32,
        hint: bool,
        normalized_coords: Vec<i16>,
        style: Style,
        brush: Brush,
        brush_alpha: f32,
        transform: Affine,
        glyph_transform: Option<Affine>,
        embolden: Vec2,
        glyphs: Vec<anyrender::Glyph>,
    },
    Image {
        image: peniko::ImageBrush,
        rect: Rect,
        transform: Affine,
    },
    Svg {
        image: peniko::ImageBrush,
        rect: Rect,
        transform: Affine,
        brush: Option<Brush>,
    },
}

pub struct SkiaRenderer {
    window_renderer: SkiaWindowRenderer,
    capture_renderer: SkiaImageRenderer,
    commands: Vec<Command>,
    svg_cache: HashMap<(Vec<u8>, u32, u32), peniko::ImageBrush>,
    size: Size,
    transform: Affine,
    capture: bool,
    system_smoothing: bool,
}

/// Whether text is to be as thick as macOS draws its own. Skia takes no amount.
fn asks_for_smoothing(font_embolden: FontEmbolden) -> bool {
    match font_embolden {
        FontEmbolden::Platform => true,
        FontEmbolden::Fixed(amount) => amount > 0.0,
    }
}

#[derive(Clone)]
struct AnyrenderWindow(Arc<dyn Window>);

impl HasWindowHandle for AnyrenderWindow {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}

impl HasDisplayHandle for AnyrenderWindow {
    fn display_handle(&self) -> std::result::Result<DisplayHandle<'_>, HandleError> {
        self.0.display_handle()
    }
}

impl SkiaRenderer {
    pub fn new(
        window: Arc<dyn Window>,
        width: u32,
        height: u32,
        scale: f64,
        font_embolden: FontEmbolden,
    ) -> Result<Self> {
        let width = width.max(1);
        let height = height.max(1);

        let mut window_renderer =
            SkiaWindowRenderer::with_options(SkiaRendererOptions::new().backend(GPU_BACKEND));
        let handle: Arc<dyn anyrender::WindowHandle> = Arc::new(AnyrenderWindow(window));
        window_renderer.resume(handle, width, height, || {});
        window_renderer.complete_resume();

        let mut capture_renderer = SkiaImageRenderer::new(width, height);
        capture_renderer.reset();

        Ok(Self {
            window_renderer,
            capture_renderer,
            commands: Vec::new(),
            svg_cache: HashMap::new(),
            size: Size::new(width as f64, height as f64),
            transform: Affine::scale(scale),
            capture: false,
            system_smoothing: asks_for_smoothing(font_embolden),
        })
    }

    /// A renderer with no window, for tests that read back frames through capture.
    #[cfg(test)]
    fn without_window(width: u32, height: u32, scale: f64, font_embolden: FontEmbolden) -> Self {
        let mut capture_renderer = SkiaImageRenderer::new(width, height);
        capture_renderer.reset();
        Self {
            window_renderer: SkiaWindowRenderer::new(),
            capture_renderer,
            commands: Vec::new(),
            svg_cache: HashMap::new(),
            size: Size::new(width as f64, height as f64),
            transform: Affine::scale(scale),
            capture: false,
            system_smoothing: asks_for_smoothing(font_embolden),
        }
    }

    pub fn resize(&mut self, width: u32, height: u32, _scale: f64) {
        let width = width.max(1);
        let height = height.max(1);
        self.size = Size::new(width as f64, height as f64);
        self.window_renderer.set_size(width, height);
        self.capture_renderer.resize(width, height);
    }

    pub const fn set_scale(&mut self, _scale: f64) {}

    pub const fn size(&self) -> Size {
        self.size
    }

    fn current_scale(&self) -> (f64, f64) {
        let coeffs = self.transform.as_coeffs();
        let scale_x = coeffs[0].hypot(coeffs[1]);
        let scale_y = coeffs[2].hypot(coeffs[3]);
        (scale_x, scale_y)
    }

    fn replay<S: anyrender::PaintScene>(commands: &[Command], scene: &mut S) {
        for command in commands {
            match command {
                Command::Stroke {
                    shape,
                    brush,
                    stroke,
                    transform,
                } => {
                    scene.stroke(
                        stroke,
                        *transform,
                        anyrender::PaintRef::from(BrushRef::from(brush)),
                        None,
                        shape,
                        AntiAliasing::Enabled,
                    );
                }
                Command::Fill {
                    shape,
                    brush,
                    transform,
                } => {
                    scene.fill(
                        Fill::NonZero,
                        *transform,
                        anyrender::PaintRef::from(BrushRef::from(brush)),
                        None,
                        shape,
                        AntiAliasing::Enabled,
                    );
                }
                Command::BoxShadow {
                    rect,
                    brush,
                    radius,
                    std_dev,
                    transform,
                } => {
                    scene.draw_box_shadow(
                        *transform,
                        &NonUniformRoundedRect::from(RoundedRect::from_rect(*rect, *radius)),
                        Vec2::ZERO,
                        0.0,
                        *std_dev,
                        *brush,
                        BoxShadowKind::OutsetUnclipped,
                    );
                }
                Command::PushLayer {
                    blend,
                    alpha,
                    transform,
                    clip,
                } => {
                    scene.push_layer(Fill::NonZero, *blend, *alpha, *transform, clip, None, None);
                }
                Command::PushClip { transform, clip } => {
                    scene.push_clip_layer(Fill::NonZero, *transform, clip);
                }
                Command::PopLayer => {
                    scene.pop_layer();
                }
                Command::Glyphs {
                    font,
                    font_size,
                    hint,
                    normalized_coords,
                    style,
                    brush,
                    brush_alpha,
                    transform,
                    glyph_transform,
                    embolden,
                    glyphs,
                } => {
                    let pixel_snap = if *hint {
                        GlyphPixelSnap::Hinted
                    } else {
                        GlyphPixelSnap::Baseline
                    };
                    scene.draw_glyphs(
                        font,
                        *font_size,
                        pixel_snap,
                        normalized_coords,
                        *embolden,
                        style,
                        anyrender::PaintRef::from(BrushRef::from(brush)),
                        *brush_alpha,
                        *transform,
                        *glyph_transform,
                        glyphs.iter().copied(),
                        AntiAliasing::Enabled,
                    );
                }
                Command::Image {
                    image,
                    rect,
                    transform,
                } => {
                    let image_transform = image_transform(*transform, *rect, image);
                    scene.fill(
                        Fill::NonZero,
                        image_transform,
                        image.as_ref(),
                        None,
                        &Rect::new(
                            0.0,
                            0.0,
                            image.image.width as f64,
                            image.image.height as f64,
                        ),
                        AntiAliasing::Enabled,
                    );
                }
                Command::Svg {
                    image,
                    rect,
                    transform,
                    brush,
                } => {
                    let image_transform = image_transform(*transform, *rect, image);
                    let src_rect = Rect::new(
                        0.0,
                        0.0,
                        image.image.width as f64,
                        image.image.height as f64,
                    );

                    if let Some(brush) = brush {
                        scene.push_layer(
                            Fill::NonZero,
                            peniko::BlendMode::default(),
                            1.0,
                            image_transform,
                            &src_rect,
                            None,
                            None,
                        );
                        scene.fill(
                            Fill::NonZero,
                            image_transform,
                            image.as_ref(),
                            None,
                            &src_rect,
                            AntiAliasing::Enabled,
                        );
                        scene.push_layer(
                            Fill::NonZero,
                            peniko::BlendMode {
                                mix: Mix::Normal,
                                compose: Compose::SrcIn,
                            },
                            1.0,
                            image_transform,
                            &src_rect,
                            None,
                            None,
                        );
                        scene.fill(
                            Fill::NonZero,
                            image_transform,
                            anyrender::PaintRef::from(BrushRef::from(brush)),
                            None,
                            &src_rect,
                            AntiAliasing::Enabled,
                        );
                        scene.pop_layer();
                        scene.pop_layer();
                    } else {
                        scene.fill(
                            Fill::NonZero,
                            image_transform,
                            image.as_ref(),
                            None,
                            &src_rect,
                            AntiAliasing::Enabled,
                        );
                    }
                }
            }
        }
    }

    fn cached_svg_image(
        &mut self,
        svg: Svg<'_>,
        width: u32,
        height: u32,
    ) -> Result<peniko::ImageBrush> {
        let key = (svg.hash.to_vec(), width, height);
        if let Some(image) = self.svg_cache.get(&key) {
            return Ok(image.clone());
        }

        let mut pixmap =
            Pixmap::new(width, height).ok_or_else(|| anyhow!("failed to allocate svg pixmap"))?;
        let transform = Transform::from_scale(
            width as f32 / svg.tree.size().width(),
            height as f32 / svg.tree.size().height(),
        );
        resvg::render(svg.tree, transform, &mut pixmap.as_mut());
        let image = image_brush_from_rgba(width, height, pixmap.take());
        self.svg_cache.insert(key, image.clone());
        Ok(image)
    }
}

impl Renderer for SkiaRenderer {
    fn begin(&mut self, capture: bool) {
        self.commands.clear();
        self.transform = Affine::IDENTITY;
        self.capture = capture;
    }

    fn set_transform(&mut self, transform: Affine) {
        self.transform = transform;
    }

    fn set_z_index(&mut self, _z_index: i32) {}

    fn clip(&mut self, shape: &impl Shape) {
        self.commands.push(Command::PushClip {
            transform: self.transform,
            clip: shape.to_path(PATH_TOLERANCE),
        });
    }

    fn clear_clip(&mut self) {
        self.commands.push(Command::PopLayer);
    }

    fn stroke<'b, 's>(
        &mut self,
        shape: &impl Shape,
        brush: impl Into<BrushRef<'b>>,
        stroke: &'s Stroke,
    ) {
        self.commands.push(Command::Stroke {
            shape: shape.to_path(PATH_TOLERANCE),
            brush: brush.into().to_owned(),
            stroke: stroke.clone(),
            transform: self.transform,
        });
    }

    fn fill<'b>(&mut self, path: &impl Shape, brush: impl Into<BrushRef<'b>>, blur_radius: f64) {
        let brush = brush.into();

        if blur_radius > 0.0
            && let BrushRef::Solid(color) = brush
        {
            if let Some(rounded) = path.as_rounded_rect() {
                let radii = rounded.radii();
                if radii.top_left == radii.top_right
                    && radii.top_left == radii.bottom_left
                    && radii.top_left == radii.bottom_right
                {
                    self.commands.push(Command::BoxShadow {
                        rect: rounded.rect(),
                        brush: color,
                        radius: radii.top_left,
                        std_dev: blur_radius,
                        transform: self.transform,
                    });
                    return;
                }
            } else if let Some(rect) = path.as_rect() {
                self.commands.push(Command::BoxShadow {
                    rect,
                    brush: color,
                    radius: 0.0,
                    std_dev: blur_radius,
                    transform: self.transform,
                });
                return;
            }
        }

        self.commands.push(Command::Fill {
            shape: path.to_path(PATH_TOLERANCE),
            brush: brush.to_owned(),
            transform: self.transform,
        });
    }

    fn push_layer(
        &mut self,
        blend: impl Into<peniko::BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
    ) {
        self.commands.push(Command::PushLayer {
            blend: blend.into(),
            alpha,
            transform: self.transform * transform,
            clip: clip.to_path(PATH_TOLERANCE),
        });
    }

    fn pop_layer(&mut self) {
        self.commands.push(Command::PopLayer);
    }

    fn draw_glyphs<'a>(
        &mut self,
        origin: Point,
        props: &GlyphRunProps<'a>,
        glyphs: impl Iterator<Item = Glyph> + 'a,
    ) {
        let transform = self.transform * Affine::translate((origin.x, origin.y)) * props.transform;
        self.commands.push(Command::Glyphs {
            font: props.font.clone(),
            font_size: props.font_size,
            hint: props.hint,
            normalized_coords: props.normalized_coords.to_vec(),
            style: props.style.to_owned(),
            brush: props.brush.to_owned(),
            brush_alpha: props.brush_alpha,
            transform,
            // anyrender applies it with y pointing down.
            glyph_transform: props
                .glyph_transform
                .map(|transform| Affine::FLIP_Y * transform * Affine::FLIP_Y),
            // On macOS any amount but zero makes anyrender ask Core Text for font smoothing;
            // elsewhere it does nothing with it.
            embolden: if self.system_smoothing {
                Vec2::new(1.0, 1.0)
            } else {
                Vec2::ZERO
            },
            glyphs: glyphs
                .map(|glyph| anyrender::Glyph {
                    id: glyph.id,
                    x: glyph.x,
                    y: glyph.y,
                })
                .collect(),
        });
    }

    fn draw_svg<'b>(&mut self, svg: Svg<'b>, rect: Rect, brush: Option<impl Into<BrushRef<'b>>>) {
        let (scale_x, scale_y) = self.current_scale();
        let width = (rect.width() * scale_x.abs()).round().max(1.0) as u32;
        let height = (rect.height() * scale_y.abs()).round().max(1.0) as u32;
        let image = match self.cached_svg_image(svg, width, height) {
            Ok(image) => image,
            Err(_) => return,
        };

        self.commands.push(Command::Svg {
            image,
            rect,
            transform: self.transform,
            brush: brush.map(|brush| brush.into().to_owned()),
        });
    }

    fn draw_img(&mut self, img: Img<'_>, rect: Rect) {
        self.commands.push(Command::Image {
            image: img.img,
            rect,
            transform: self.transform,
        });
    }

    fn finish(&mut self, pre_present: impl FnOnce()) -> FinishedFrame {
        if self.capture {
            let commands = std::mem::take(&mut self.commands);
            let mut buffer = vec![0; self.size.width as usize * self.size.height as usize * 4];
            self.capture_renderer.reset();
            self.capture_renderer
                .render(|scene| Self::replay(&commands, scene), &mut buffer);
            return FinishedFrame::Captured(image_brush_from_rgba(
                self.size.width as u32,
                self.size.height as u32,
                buffer,
            ));
        }

        let commands = std::mem::take(&mut self.commands);
        // It presents what it drew, and draws nothing if it has no surface to present.
        let mut frame = FinishedFrame::Dropped;
        self.window_renderer.render(|scene| {
            Self::replay(&commands, scene);
            pre_present();
            frame = FinishedFrame::Presented;
        });
        frame
    }

    fn debug_info(&self) -> String {
        "name: Skia\ninfo: AnyRender Skia".to_string()
    }
}

fn image_transform(transform: Affine, rect: Rect, image: &peniko::ImageBrush) -> Affine {
    transform
        .pre_scale_non_uniform(
            rect.width().max(1.0) / image.image.width as f64,
            rect.height().max(1.0) / image.image.height as f64,
        )
        .pre_translate((rect.min_x(), rect.min_y()).into())
}

fn image_brush_from_rgba(width: u32, height: u32, data: Vec<u8>) -> peniko::ImageBrush {
    peniko::ImageBrush::new(ImageData {
        data: Blob::new(Arc::new(data)),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::AlphaPremultiplied,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use floem_renderer::Renderer;
    use floem_renderer::text::GlyphRunProps;
    use parley::layout::PositionedLayoutItem;
    use parley::{FontContext, LayoutContext, StyleProperty};
    use peniko::color::palette::css;
    use peniko::kurbo::{Affine, Line, Point, Rect, Stroke};
    use peniko::{BlendMode, Blob, Color, FontData};

    use super::SkiaRenderer;

    const WIDTH: u32 = 120;
    const HEIGHT: u32 = 120;
    const FONT: &[u8] = include_bytes!("../../../examples/webgpu/fonts/FiraSans-Medium.ttf");

    /// A captured frame: premultiplied RGBA rows. Nothing is drawn at its bottom-right pixel,
    /// which so shows the frame's background.
    struct Frame {
        width: u32,
        height: u32,
        data: Vec<u8>,
    }

    impl Frame {
        fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
            let i = ((y * self.width + x) * 4) as usize;
            self.data[i..i + 4].try_into().unwrap()
        }

        fn background(&self) -> [u8; 4] {
            self.pixel(self.width - 1, self.height - 1)
        }

        fn is_background(&self, x: u32, y: u32) -> bool {
            self.pixel(x, y) == self.background()
        }

        /// How far the pixels in `rect` are from the background, summed over channels.
        fn ink(&self, rect: Rect) -> u64 {
            let background = self.background();
            let mut ink = 0;
            for y in rect.y0 as u32..rect.y1 as u32 {
                for x in rect.x0 as u32..rect.x1 as u32 {
                    let pixel = self.pixel(x, y);
                    for channel in 0..4 {
                        ink += pixel[channel].abs_diff(background[channel]) as u64;
                    }
                }
            }
            ink
        }
    }

    fn capture(font_embolden: f32, draw: impl FnOnce(&mut SkiaRenderer)) -> Frame {
        capture_sized(WIDTH, HEIGHT, font_embolden, draw)
    }

    fn capture_sized(
        width: u32,
        height: u32,
        font_embolden: f32,
        draw: impl FnOnce(&mut SkiaRenderer),
    ) -> Frame {
        let mut renderer = SkiaRenderer::without_window(width, height, 1.0, font_embolden.into());
        renderer.begin(true);
        draw(&mut renderer);
        let image = renderer.finish(|| unreachable!("a capture is not presented"));
        let image = image.captured().expect("a capture returns its frame");
        Frame {
            width,
            height,
            data: image.image.data.data().to_vec(),
        }
    }

    fn opaque(color: Color) -> [u8; 4] {
        color.to_rgba8().to_u8_array()
    }

    fn horizontal_dash(renderer: &mut SkiaRenderer, y: f64, dashes: &[f64]) {
        let stroke = Stroke::new(4.0).with_dashes(0.0, dashes.iter().copied());
        renderer.stroke(&Line::new((0.0, y), (100.0, y)), css::BLUE, &stroke);
    }

    /// "H" shaped with the test font at 40 px, drawn with its baseline at `y = 60`.
    fn draw_text(renderer: &mut SkiaRenderer) {
        draw_slanted(renderer, "H", None);
    }

    /// As [`draw_text`], for `text` with `glyph_transform`.
    fn draw_slanted(renderer: &mut SkiaRenderer, text: &str, glyph_transform: Option<Affine>) {
        let mut font_cx = FontContext::new();
        let families = font_cx
            .collection
            .register_fonts(Blob::new(std::sync::Arc::new(FONT.to_vec())), None);
        let family = font_cx
            .collection
            .family_name(families[0].0)
            .expect("the test font has a family name")
            .to_string();
        let mut layout_cx = LayoutContext::<peniko::Brush>::new();
        let mut builder = layout_cx.ranged_builder(&mut font_cx, text, 1.0, true);
        builder.push_default(StyleProperty::FontFamily(parley::FontFamily::from(
            family.as_str(),
        )));
        builder.push_default(StyleProperty::FontSize(40.0));
        let mut layout = builder.build(text);
        layout.break_all_lines(None);

        for line in layout.lines() {
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(run) = item else {
                    continue;
                };
                let font: FontData = run.run().font().clone();
                let props = GlyphRunProps::new(&font)
                    .font_size(run.run().font_size())
                    .glyph_transform(glyph_transform);
                renderer.draw_glyphs(
                    Point::new(10.0, 60.0 - run.baseline() as f64),
                    &props,
                    run.positioned_glyphs(),
                );
            }
        }
    }

    /// The box the test text's glyph ink falls in.
    const TEXT_BOX: Rect = Rect::new(5.0, 20.0, 60.0, 65.0);

    #[test]
    fn fills_strokes_clips_layers_and_text_reach_the_frame() {
        let frame = capture(0.0, |r| {
            r.fill(&Rect::new(10.0, 10.0, 30.0, 30.0), css::RED, 0.0);
            r.stroke(
                &Line::new((40.0, 20.0), (110.0, 20.0)),
                css::BLUE,
                &Stroke::new(4.0),
            );
            horizontal_dash(r, 40.0, &[10.0, 10.0]);
            r.clip(&Rect::new(0.0, 50.0, 60.0, 70.0));
            r.fill(&Rect::new(0.0, 50.0, 110.0, 70.0), css::RED, 0.0);
            r.clear_clip();
            r.push_layer(
                BlendMode::default(),
                0.5,
                Affine::IDENTITY,
                &Rect::new(0.0, 80.0, 110.0, 100.0),
            );
            r.fill(&Rect::new(0.0, 80.0, 110.0, 100.0), css::RED, 0.0);
            r.pop_layer();
        });

        assert_eq!(frame.pixel(20, 20), opaque(css::RED), "inside the fill");
        assert!(frame.is_background(5, 5), "outside every shape");
        assert_eq!(frame.pixel(75, 20), opaque(css::BLUE), "on the stroke");
        assert_eq!(frame.pixel(5, 40), opaque(css::BLUE), "on a dash");
        assert!(frame.is_background(15, 40), "in a dash gap");
        assert_eq!(frame.pixel(30, 60), opaque(css::RED), "inside the clip");
        assert!(frame.is_background(90, 60), "outside the clip");
        let background = frame.background();
        let red = opaque(css::RED);
        let layered = frame.pixel(60, 90);
        for channel in 0..4 {
            let half_way = (background[channel] as i32 + red[channel] as i32) / 2;
            assert!(
                (layered[channel] as i32 - half_way).abs() <= 2,
                "a half-alpha layer over {background:?}: {layered:?}"
            );
        }

        let text = capture(0.0, draw_text);
        assert!(text.ink(TEXT_BOX) > 0, "the glyph puts ink in its box");
        assert_eq!(
            text.ink(Rect::new(70.0, 0.0, 120.0, 120.0)),
            0,
            "no ink beside the glyph"
        );
    }

    #[test]
    fn a_one_entry_dash_array_leaves_gaps() {
        let frame = capture(0.0, |r| horizontal_dash(r, 40.0, &[10.0]));
        assert_eq!(frame.pixel(5, 40), opaque(css::BLUE), "on a dash");
        assert!(frame.is_background(15, 40), "in a dash gap");
    }

    #[test]
    fn a_capture_leaves_unpainted_pixels_transparent() {
        let frame = capture(0.0, |r| {
            r.fill(&Rect::new(10.0, 10.0, 30.0, 30.0), css::RED, 0.0);
        });
        assert_eq!(frame.pixel(60, 60), [0; 4]);
    }

    #[test]
    fn a_box_shadow_blurs_with_the_window_scale() {
        let reach = |scale: f64| {
            let size = (120.0 * scale) as u32;
            let frame = capture_sized(size, size, 0.0, |r| {
                r.set_transform(Affine::scale(scale));
                r.fill(&Rect::new(40.0, 40.0, 80.0, 80.0), css::BLACK, 6.0);
            });
            let (edge, row) = ((80.0 * scale) as u32, (60.0 * scale) as u32);
            (edge..frame.width)
                .find(|&x| frame.is_background(x, row))
                .expect("the shadow ends inside the frame")
                - edge
        };
        let (at_one, at_two) = (reach(1.0), reach(2.0));
        assert!(
            at_two as f64 >= 1.6 * at_one as f64,
            "blur reach {at_one} px at scale 1, {at_two} px at scale 2"
        );
    }

    /// How far the drawn "I" leans to the right, in degrees: between the middle of its ink a
    /// quarter of the way down and three quarters of the way down.
    fn lean(frame: &Frame) -> f64 {
        let middle = |y: u32| {
            let (mut ink, mut moment) = (0.0, 0.0);
            for x in 0..frame.width {
                let alpha = f64::from(frame.pixel(x, y)[3]);
                ink += alpha;
                moment += alpha * f64::from(x);
            }
            (ink > 0.0).then_some(moment / ink)
        };
        let rows: Vec<u32> = (0..frame.height).filter(|&y| middle(y).is_some()).collect();
        assert!(rows.len() > 20, "the I is drawn over rows {rows:?}");
        let (upper, lower) = (rows[rows.len() / 4], rows[rows.len() * 3 / 4]);
        let run = middle(upper).unwrap() - middle(lower).unwrap();
        run.atan2(f64::from(lower - upper)).to_degrees()
    }

    #[test]
    fn slanted_text_leans_right_by_its_angle() {
        for degrees in [0.0_f64, 14.0] {
            let slant = Affine::skew(degrees.to_radians().tan(), 0.0);
            let frame = capture(0.0, |r| draw_slanted(r, "I", Some(slant)));
            let lean = lean(&frame);
            assert!(
                (lean - degrees).abs() < 1.0,
                "an I slanted by {degrees} degrees leans {lean} degrees to the right"
            );
        }
    }
}
