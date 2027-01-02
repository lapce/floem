use floem_vger::color::Color;
use floem_vger::defs::*;
use floem_vger::*;
use futures::executor::block_on;
extern crate rand;
mod common;
use common::*;
use std::sync::Arc;

fn load_font() -> fontdue::Font {
    let data = include_bytes!("fonts/DejaVuSerif.ttf").to_vec();
    fontdue::Font::from_bytes(data.as_slice(), fontdue::FontSettings::default())
        .expect("Failed to parse Arial font")
}

/// Render a line of text at the given (x, y) baseline position.
///
/// Note: `render_glyph` does not use vger's transform stack — coordinates
/// are passed directly in screen space, matching how the floem adapter works.
fn render_text_line(
    vger: &mut Vger,
    font: &fontdue::Font,
    text: &str,
    font_size: f32,
    x: f32,
    y: f32,
    paint: PaintIndex,
) {
    let mut cursor_x = x;
    let size = font_size.round() as u32;

    for ch in text.chars() {
        let glyph_id = font.lookup_glyph_index(ch);
        let (metrics, bitmap) = font.rasterize(ch, font_size);

        if metrics.width > 0 && metrics.height > 0 {
            let image = GlyphImage {
                data: bitmap.into(),
                width: metrics.width as u32,
                height: metrics.height as u32,
                left: metrics.xmin,
                top: metrics.height as i32 + metrics.ymin,
                colored: false,
            };

            let key = GlyphKey {
                font_blob_id: 0,
                font_index: 0,
                glyph_id,
                size_bits: (size as f32).to_bits(),
                subpx: (0, 0),
                hint: false,
                embolden_bits: 0,
                synthetic_bold: false,
                skew_bits: 0,
                instance: FontInstance::DEFAULT,
            };
            vger.render_glyph(cursor_x.floor(), y.floor(), key, || image, paint);
        }

        cursor_x += metrics.advance_width;
    }
}

fn setup() -> (Arc<wgpu::Device>, Arc<wgpu::Queue>) {
    let (device, queue) = block_on(common::setup());
    (Arc::new(device), Arc::new(queue))
}

#[test]
fn test_color_hex() {
    let c = Color::hex("#00D4FF").unwrap();
    assert_eq!(c.r, 0.0);
    assert_eq!(c.g, 212.0 / 255.0);
    assert_eq!(c.b, 1.0);
    assert_eq!(c.a, 1.0);

    let c = Color::hex_const("#00D4FF");
    assert_eq!(c.r, 0.0);
    assert_eq!(c.g, 0.831373);
    assert_eq!(c.b, 1.0);
    assert_eq!(c.a, 1.0);

    let c = Color::hex_const("#009BBA");
    assert_eq!(c.r, 0.0);
}

#[test]
#[ignore = "needs a GPU adapter"]
fn fill_circle() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);
    let cyan = vger.color_paint(Color::CYAN);
    vger.fill_circle([100.0, 100.0], 20.0, cyan);

    render_test(&mut vger, &device, &queue, "circle.png", false);

    assert!(png_not_black("circle.png"));
}

#[test]
#[ignore = "needs a GPU adapter"]
fn fill_circle_array() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);
    let cyan = vger.color_paint(Color::CYAN);

    for i in 0..5 {
        vger.fill_circle([100.0 * (i as f32), 100.0], 20.0, cyan);
    }

    render_test(&mut vger, &device, &queue, "circle_array.png", false);
}

#[test]
#[ignore = "needs a GPU adapter"]
fn fill_circle_translate() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);
    let cyan = vger.color_paint(Color::CYAN);
    vger.translate([256.0, 256.0]);
    vger.fill_circle([0.0, 0.0], 20.0, cyan);

    render_test(&mut vger, &device, &queue, "circle_translate.png", false);
}

#[test]
#[ignore = "needs a GPU adapter"]
fn fill_rect() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);
    let cyan = vger.color_paint(Color::CYAN);
    vger.fill_rect(euclid::rect(100.0, 100.0, 100.0, 100.0), 10.0, cyan, 0.0);

    render_test(&mut vger, &device, &queue, "rect.png", false);
}

#[test]
#[ignore = "needs a GPU adapter"]
fn fill_rect_gradient() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);

    let paint = vger.linear_gradient(
        [100.0, 100.0],
        [200.0, 200.0],
        Color::CYAN,
        Color::MAGENTA,
        0.0,
    );

    vger.fill_rect(euclid::rect(100.0, 100.0, 100.0, 100.0), 10.0, paint, 0.0);

    render_test(&mut vger, &device, &queue, "rect_gradient.png", false);
}

#[test]
#[ignore = "needs a GPU adapter"]
fn stroke_rect_gradient() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);

    let paint = vger.linear_gradient(
        [100.0, 100.0],
        [200.0, 200.0],
        Color::CYAN,
        Color::MAGENTA,
        0.0,
    );

    vger.stroke_rect(
        [100.0, 100.0].into(),
        [200.0, 200.0].into(),
        10.0,
        4.0,
        paint,
    );

    render_test(
        &mut vger,
        &device,
        &queue,
        "rect_stroke_gradient.png",
        false,
    );
}

#[test]
#[ignore = "needs a GPU adapter"]
fn stroke_arc_gradient() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);

    let paint = vger.linear_gradient(
        [100.0, 100.0],
        [300.0, 300.0],
        Color::CYAN,
        Color::MAGENTA,
        0.0,
    );

    vger.stroke_arc(
        [200.0, 200.0],
        100.0,
        4.0,
        0.0,
        std::f32::consts::PI / 2.0,
        paint,
    );

    render_test(&mut vger, &device, &queue, "arc_stroke_gradient.png", false);
}

#[test]
#[ignore = "needs a GPU adapter"]
fn segment_stroke_gradient() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);

    let paint = vger.linear_gradient(
        [100.0, 100.0],
        [200.0, 200.0],
        Color::CYAN,
        Color::MAGENTA,
        0.0,
    );

    vger.stroke_segment([100.0, 100.0], [200.0, 200.0], 4.0, paint);

    render_test(
        &mut vger,
        &device,
        &queue,
        "segment_stroke_gradient.png",
        false,
    );
}

#[test]
#[ignore = "needs a GPU adapter"]
fn bezier_stroke_gradient() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);

    let paint = vger.linear_gradient(
        [100.0, 100.0],
        [200.0, 200.0],
        Color::CYAN,
        Color::MAGENTA,
        0.0,
    );

    vger.stroke_bezier([100.0, 100.0], [150.0, 200.0], [200.0, 200.0], 4.0, paint);

    render_test(
        &mut vger,
        &device,
        &queue,
        "bezier_stroke_gradient.png",
        false,
    );
}

fn rand2<T: rand::Rng>(rng: &mut T) -> LocalPoint {
    LocalPoint::new(rng.gen_range(0.0..512.0), rng.gen_range(0.0..512.0))
}

#[test]
#[ignore = "needs a GPU adapter"]
fn path_fill() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);

    let paint = vger.linear_gradient([0.0, 0.0], [512.0, 512.0], Color::CYAN, Color::MAGENTA, 0.0);

    let mut rng = rand::thread_rng();

    let start = rand2(&mut rng);

    vger.move_to(start);

    for _ in 0..10 {
        vger.quad_to(rand2(&mut rng), rand2(&mut rng));
    }

    vger.quad_to(rand2(&mut rng), start);
    vger.fill(paint);

    let png_name = "path_fill.png";
    render_test(&mut vger, &device, &queue, png_name, true);
    assert!(png_not_black(png_name));
}

#[test]
#[ignore = "needs a GPU adapter"]
fn text() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);

    let font = load_font();
    let paint = vger.color_paint(Color::WHITE);
    render_text_line(&mut vger, &font, "Hello, World!", 24.0, 32.0, 256.0, paint);

    let png_name = "text.png";
    render_test(&mut vger, &device, &queue, png_name, true);
    assert!(png_not_black(png_name));
}

#[test]
#[ignore = "needs a GPU adapter"]
fn text_small() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);

    let font = load_font();
    let paint = vger.color_paint(Color::WHITE);
    render_text_line(
        &mut vger,
        &font,
        "Small text at 12px",
        12.0,
        32.0,
        256.0,
        paint,
    );

    let png_name = "text_small.png";
    render_test(&mut vger, &device, &queue, png_name, true);
    assert!(png_not_black(png_name));

    let atlas_png_name = "text_small_atlas.png";
    save_png(
        &vger.glyph_cache.mask_atlas.atlas_texture,
        &floem_vger::atlas::Atlas::get_texture_desc(vger.glyph_cache.size, vger.glyph_cache.size),
        &device,
        &queue,
        atlas_png_name,
    );
}

#[test]
#[ignore = "needs a GPU adapter"]
fn text_scale() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(256.0, 256.0, 2.0);

    let font = load_font();
    let paint = vger.color_paint(Color::WHITE);
    render_text_line(&mut vger, &font, "Scaled 2x", 18.0, 32.0, 128.0, paint);

    let png_name = "text_scale.png";
    render_test(&mut vger, &device, &queue, png_name, true);
    assert!(png_not_black(png_name));

    let atlas_png_name = "text_scale_atlas.png";
    save_png(
        &vger.glyph_cache.mask_atlas.atlas_texture,
        &floem_vger::atlas::Atlas::get_texture_desc(vger.glyph_cache.size, vger.glyph_cache.size),
        &device,
        &queue,
        atlas_png_name,
    );
}

#[test]
#[ignore = "needs a GPU adapter"]
fn text_box() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);

    let paint = vger.linear_gradient([0.0, 0.0], [512.0, 512.0], Color::CYAN, Color::MAGENTA, 0.0);

    let lorem = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua.";

    let font = load_font();

    // Simple word-wrap: render words, break to next line when exceeding max_width.
    let font_size = 18.0f32;
    let line_height = 24.0f32;
    let max_width = 448.0f32;
    let start_x = 32.0f32;
    let start_y = 32.0f32;
    let mut cursor_x = 0.0f32;
    let mut cursor_y = 0.0f32;

    for word in lorem.split_inclusive(' ') {
        let word_width: f32 = word
            .chars()
            .map(|ch| font.metrics(ch, font_size).advance_width)
            .sum();

        if cursor_x + word_width > max_width && cursor_x > 0.0 {
            cursor_x = 0.0;
            cursor_y += line_height;
        }

        render_text_line(
            &mut vger,
            &font,
            word,
            font_size,
            start_x + cursor_x,
            start_y + cursor_y,
            paint,
        );

        cursor_x += word_width;
    }

    let png_name = "text_box.png";
    render_test(&mut vger, &device, &queue, png_name, true);
    assert!(png_not_black(png_name));

    let atlas_png_name = "text_box_atlas.png";
    save_png(
        &vger.glyph_cache.mask_atlas.atlas_texture,
        &floem_vger::atlas::Atlas::get_texture_desc(vger.glyph_cache.size, vger.glyph_cache.size),
        &device,
        &queue,
        atlas_png_name,
    );
}

#[test]
#[ignore = "needs a GPU adapter"]
fn test_scissor() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 2.0);

    vger.scissor(euclid::rect(200.0, 200.0, 100.0, 100.0), 0.0);
    let cyan = vger.color_paint(Color::WHITE);
    vger.fill_rect(euclid::rect(100.0, 100.0, 300.0, 300.0), 10.0, cyan, 0.0);

    let png_name = "scissor.png";
    render_test(&mut vger, &device, &queue, png_name, true);
    assert!(png_not_black(png_name));
}

#[test]
#[ignore = "needs a GPU adapter"]
fn test_scissor_text() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);

    let paint = vger.color_paint(Color::WHITE);

    let font = load_font();
    // Scissor clips rendering to a region; text at (32, 256) should be partially visible.
    vger.scissor(euclid::rect(0.0, 230.0, 300.0, 50.0), 0.0);
    render_text_line(
        &mut vger,
        &font,
        "Clipped text in a scissor rect",
        24.0,
        32.0,
        256.0,
        paint,
    );

    let png_name = "text_box_scissor.png";
    render_test(&mut vger, &device, &queue, png_name, true);
    assert!(png_not_black(png_name));
}

#[test]
#[ignore = "needs a GPU adapter"]
fn segment_stroke_stress() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);

    let paint = vger.linear_gradient([0.0, 0.0], [512.0, 512.0], Color::CYAN, Color::MAGENTA, 0.0);

    for _ in 0..100000 {
        let mut rng = rand::thread_rng();
        let a = rand2(&mut rng);
        let b = rand2(&mut rng);

        vger.stroke_segment(a, b, 4.0, paint);
    }

    render_test(
        &mut vger,
        &device,
        &queue,
        "segment_stroke_stress.png",
        false,
    );
}

#[test]
#[ignore = "needs a GPU adapter"]
fn segment_stroke_vertical() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);

    let paint = vger.linear_gradient(
        [100.0, 100.0],
        [100.0, 200.0],
        Color::CYAN,
        Color::MAGENTA,
        0.0,
    );

    vger.stroke_segment([100.0, 100.0], [100.0, 200.0], 4.0, paint);

    render_test(
        &mut vger,
        &device,
        &queue,
        "segment_stroke_vertical.png",
        false,
    );
}

#[test]
#[ignore = "needs a GPU adapter"]
fn segment_stroke_horizontal() {
    let (device, queue) = setup();

    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );

    vger.begin(512.0, 512.0, 1.0);

    let paint = vger.linear_gradient(
        [100.0, 100.0],
        [200.0, 100.0],
        Color::CYAN,
        Color::MAGENTA,
        0.0,
    );

    vger.stroke_segment([100.0, 100.0], [200.0, 100.0], 4.0, paint);

    render_test(
        &mut vger,
        &device,
        &queue,
        "segment_stroke_horizontal.png",
        false,
    );
}

/// Two glyphs whose keys differ in any one part must get separate cache entries, or the second
/// draws with the first one's raster.
#[test]
#[ignore = "needs a GPU adapter"]
fn each_glyph_key_part_gets_its_own_cache_entry() {
    let (device, queue) = setup();
    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8UnormSrgb,
    );
    vger.begin(64.0, 64.0, 1.0);
    let paint = vger.color_paint(Color::WHITE);
    let image = || GlyphImage {
        data: vec![255u8; 4].into(),
        width: 2,
        height: 2,
        left: 0,
        top: 2,
        colored: false,
    };

    let base = GlyphKey {
        font_blob_id: 0,
        font_index: 0,
        glyph_id: 5,
        size_bits: 24f32.to_bits(),
        subpx: (0, 0),
        hint: false,
        embolden_bits: 0.25f32.to_bits(),
        synthetic_bold: false,
        skew_bits: 0,
        instance: vger.font_instance(&[0]),
    };
    vger.render_glyph(0.0, 0.0, base, image, paint);
    let variants = [
        (
            "font data",
            GlyphKey {
                font_blob_id: 1,
                ..base
            },
        ),
        (
            "face index",
            GlyphKey {
                font_index: 1,
                ..base
            },
        ),
        (
            "glyph",
            GlyphKey {
                glyph_id: 6,
                ..base
            },
        ),
        (
            "size",
            GlyphKey {
                size_bits: 24.4f32.to_bits(),
                ..base
            },
        ),
        (
            "subpixel bin",
            GlyphKey {
                subpx: (1, 0),
                ..base
            },
        ),
        ("hinting", GlyphKey { hint: true, ..base }),
        (
            "synthetic bold",
            GlyphKey {
                synthetic_bold: true,
                ..base
            },
        ),
        (
            "embolden strength",
            GlyphKey {
                embolden_bits: 0.5f32.to_bits(),
                ..base
            },
        ),
        (
            "skew",
            GlyphKey {
                skew_bits: 14f32.to_bits(),
                ..base
            },
        ),
        (
            "variation coordinates",
            GlyphKey {
                instance: vger.font_instance(&[9830]),
                ..base
            },
        ),
    ];
    let mut sharing = Vec::new();
    for (name, key) in variants {
        let rasterised = std::cell::Cell::new(false);
        vger.render_glyph(
            0.0,
            0.0,
            key,
            || {
                rasterised.set(true);
                image()
            },
            paint,
        );
        if !rasterised.get() {
            sharing.push(name);
        }
    }
    assert!(
        sharing.is_empty(),
        "these key parts reused another glyph's entry: {sharing:?}"
    );
}

#[test]
#[ignore = "needs a GPU adapter"]
fn an_identical_glyph_key_reuses_its_entry() {
    let (device, queue) = setup();
    let mut vger = Vger::new(device, queue, wgpu::TextureFormat::Rgba8UnormSrgb);
    vger.begin(64.0, 64.0, 1.0);
    let paint = vger.color_paint(Color::WHITE);
    let key = GlyphKey {
        font_blob_id: 0,
        font_index: 1,
        glyph_id: 5,
        size_bits: 24f32.to_bits(),
        subpx: (1, 2),
        hint: true,
        embolden_bits: 0.25f32.to_bits(),
        synthetic_bold: false,
        skew_bits: 14f32.to_bits(),
        instance: vger.font_instance(&[9830]),
    };
    let rasterised = std::cell::Cell::new(0);
    for _ in 0..2 {
        vger.render_glyph(
            0.0,
            0.0,
            key,
            || {
                rasterised.set(rasterised.get() + 1);
                GlyphImage {
                    data: vec![255u8; 4].into(),
                    width: 2,
                    height: 2,
                    left: 0,
                    top: 2,
                    colored: false,
                }
            },
            paint,
        );
    }
    assert_eq!(rasterised.get(), 1, "the second draw rasterised again");
}

#[test]
#[ignore = "needs a GPU adapter"]
fn clearing_the_glyph_cache_releases_its_font_instances() {
    let (device, queue) = setup();
    let mut vger = Vger::new(device, queue, wgpu::TextureFormat::Rgba8UnormSrgb);
    let before = vger.font_instance(&[9830]);
    assert_eq!(vger.font_instance(&[9830]), before, "stored once");
    vger.glyph_cache.clear();
    assert_ne!(
        vger.font_instance(&[9830]),
        before,
        "the clear kept the instance"
    );
}

#[test]
#[ignore = "needs a GPU adapter"]
fn glyph_that_overflows_a_full_atlas_renders_after_next_begin() {
    let (device, queue) = setup();
    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8Unorm,
    );

    let key = |id: u16| GlyphKey {
        font_blob_id: 0,
        font_index: 0,
        glyph_id: id,
        size_bits: 350.0_f32.to_bits(),
        subpx: (0, 0),
        hint: false,
        embolden_bits: 0,
        synthetic_bold: false,
        skew_bits: 0,
        instance: FontInstance::DEFAULT,
    };
    let solid = |side: u32| GlyphImage {
        data: vec![255_u8; (side * side) as usize].into(),
        width: side,
        height: side,
        left: 0,
        top: side as i32,
        colored: false,
    };

    // Four 350x350 glyphs fill the 2x2 grid of a 1024x1024 atlas (~48% area, below the 70%
    // threshold), so a fifth 350x350 glyph fails to pack on the next frame.
    vger.begin(64.0, 64.0, 1.0);
    let white = vger.color_paint(Color::new(1.0, 1.0, 1.0, 1.0));
    for id in 0..4 {
        vger.render_glyph(0.0, 64.0, key(id), || solid(350), white);
    }
    assert!(!vger.atlas_overflowed());

    // Second frame: atlas is not cleared by the 70% rule; the 5th glyph overflows.
    vger.begin(64.0, 64.0, 1.0);
    let white = vger.color_paint(Color::new(1.0, 1.0, 1.0, 1.0));
    vger.render_glyph(0.0, 64.0, key(4), || solid(350), white);
    assert!(
        vger.atlas_overflowed(),
        "overflowing the atlas must signal that a retry is needed"
    );

    // Retry frame: next `begin` clears the atlas, and key(4) must now pack and render pixels.
    vger.begin(64.0, 64.0, 1.0);
    let white = vger.color_paint(Color::new(1.0, 1.0, 1.0, 1.0));
    vger.render_glyph(0.0, 64.0, key(4), || solid(350), white);
    assert!(!vger.atlas_overflowed());
    let pixels = render_red(&mut vger, &device, &queue, 64);
    assert!(
        pixels.iter().any(|&v| v > 0),
        "glyph that overflowed the atlas remained missing on the retry frame"
    );
}

#[test]
#[ignore = "needs a GPU adapter"]
fn single_frame_atlas_overflow_grows_atlas_on_retry() {
    let (device, queue) = setup();
    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8Unorm,
    );

    let key = |id: u16| GlyphKey {
        font_blob_id: 0,
        font_index: 0,
        glyph_id: id,
        size_bits: 350.0_f32.to_bits(),
        subpx: (0, 0),
        hint: false,
        embolden_bits: 0,
        synthetic_bold: false,
        skew_bits: 0,
        instance: FontInstance::DEFAULT,
    };
    let solid = |side: u32| GlyphImage {
        data: vec![255_u8; (side * side) as usize].into(),
        width: side,
        height: side,
        left: 0,
        top: side as i32,
        colored: false,
    };

    // Five 350x350 glyphs in a single frame cannot fit in an empty 1024x1024 atlas.
    vger.begin(64.0, 64.0, 1.0);
    let white = vger.color_paint(Color::new(1.0, 1.0, 1.0, 1.0));
    for id in 0..5 {
        vger.render_glyph(0.0, 64.0, key(id), || solid(350), white);
    }
    assert!(vger.atlas_overflowed());
    assert_eq!(vger.glyph_cache.size, 1024);

    // Retry frame grows the atlas so all five glyphs fit and render.
    vger.begin(64.0, 64.0, 1.0);
    assert_eq!(vger.glyph_cache.size, 2048);
    let white = vger.color_paint(Color::new(1.0, 1.0, 1.0, 1.0));
    for id in 0..4 {
        vger.render_glyph(-400.0, -400.0, key(id), || solid(350), white);
    }
    vger.render_glyph(0.0, 64.0, key(4), || solid(350), white);
    assert!(!vger.atlas_overflowed());
    let pixels = render_red(&mut vger, &device, &queue, 64);
    assert!(
        pixels.iter().any(|&v| v > 0),
        "fifth glyph must render after the atlas grows"
    );
}

#[test]
#[ignore = "needs a GPU adapter"]
fn empty_glyph_does_not_flag_atlas_overflow() {
    let (device, queue) = setup();
    let mut vger = Vger::new(device, queue, wgpu::TextureFormat::Rgba8Unorm);

    vger.begin(64.0, 64.0, 1.0);
    let white = vger.color_paint(Color::new(1.0, 1.0, 1.0, 1.0));
    let key = GlyphKey {
        font_blob_id: 0,
        font_index: 0,
        glyph_id: 1,
        size_bits: 16.0_f32.to_bits(),
        subpx: (0, 0),
        hint: false,
        embolden_bits: 0,
        synthetic_bold: false,
        skew_bits: 0,
        instance: FontInstance::DEFAULT,
    };
    vger.render_glyph(
        0.0,
        16.0,
        key,
        || GlyphImage {
            data: vec![].into(),
            width: 0,
            height: 0,
            left: 0,
            top: 0,
            colored: false,
        },
        white,
    );
    assert!(!vger.atlas_overflowed());
}

const EDGE_SIZE: u32 = 64;

/// How much of each pixel `draw` covers, from 0 to 1, by row.
fn coverage(draw: impl FnOnce(&mut Vger, PaintIndex)) -> Vec<Vec<f32>> {
    let (device, queue) = setup();
    let mut vger = Vger::new(
        device.clone(),
        queue.clone(),
        wgpu::TextureFormat::Rgba8Unorm,
    );
    vger.begin(EDGE_SIZE as f32, EDGE_SIZE as f32, 1.0);
    let white = vger.color_paint(Color::new(1.0, 1.0, 1.0, 1.0));
    draw(&mut vger, white);
    render_red(&mut vger, &device, &queue, EDGE_SIZE)
        .chunks(EDGE_SIZE as usize)
        .map(|row| row.iter().map(|v| *v as f32 / 255.0).collect())
        .collect()
}

fn edge_rect(x0: f32, y0: f32, x1: f32, y1: f32) -> LocalRect {
    LocalRect::new(LocalPoint::new(x0, y0), LocalSize::new(x1 - x0, y1 - y0))
}

/// How much of the pixel at (`x`, `y`) lies `inside`, by a grid of points.
fn area(x: usize, y: usize, inside: impl Fn(f32, f32) -> bool) -> f32 {
    const N: usize = 32;
    let at = |i: usize| (i as f32 + 0.5) / N as f32;
    let hits = (0..N * N)
        .filter(|i| inside(x as f32 + at(i % N), y as f32 + at(i / N)))
        .count();
    hits as f32 / (N * N) as f32
}

/// The largest difference between `got` and the area `inside` covers, and where it is, over the
/// pixels that `drawn` holds.
fn worst(
    got: &[Vec<f32>],
    drawn: impl Fn(f32, f32) -> bool,
    inside: impl Fn(f32, f32) -> bool,
) -> (f32, (usize, usize)) {
    let mut worst = (0.0, (0, 0));
    for (y, row) in got.iter().enumerate() {
        for (x, got) in row.iter().enumerate() {
            let off = (got - area(x, y, &inside)).abs();
            if drawn(x as f32 + 0.5, y as f32 + 0.5) && off > worst.0 {
                worst = (off, (x, y));
            }
        }
    }
    worst
}

fn in_rounded_rect(half: (f32, f32), radius: f32) -> impl Fn(f32, f32) -> bool {
    move |x, y| {
        let (qx, qy) = (
            (x - 32.0).abs() - half.0 + radius,
            (y - 32.0).abs() - half.1 + radius,
        );
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) < radius
    }
}

#[test]
#[ignore = "needs a GPU adapter"]
fn an_edge_on_a_whole_pixel_is_sharp() {
    type Draw = fn(&mut Vger, PaintIndex);
    let shapes: [(&str, Draw); 4] = [
        ("a rect", |v, paint| {
            v.fill_rect(edge_rect(8.0, 24.0, 56.0, 40.0), 0.0, paint, 0.0)
        }),
        ("two rects that touch", |v, paint| {
            v.fill_rect(edge_rect(8.0, 24.0, 56.0, 31.0), 0.0, paint, 0.0);
            v.fill_rect(edge_rect(8.0, 31.0, 56.0, 40.0), 0.0, paint, 0.0);
        }),
        ("a segment", |v, paint| {
            v.stroke_segment(
                LocalPoint::new(8.0, 32.0),
                LocalPoint::new(56.0, 32.0),
                16.0,
                paint,
            )
        }),
        ("a stroked rect's side", |v, paint| {
            v.stroke_rect(
                LocalPoint::new(-30.0, 32.0),
                LocalPoint::new(94.0, 94.0),
                0.0,
                16.0,
                paint,
            )
        }),
    ];
    for (name, draw) in shapes {
        let column: Vec<f32> = coverage(draw).iter().map(|row| row[32]).collect();
        let want: Vec<f32> = (0..EDGE_SIZE)
            .map(|y| if (24..40).contains(&y) { 1.0 } else { 0.0 })
            .collect();
        assert_eq!(column, want, "{name}, rows 24 to 40, down the middle");
    }
}

#[test]
#[ignore = "needs a GPU adapter"]
fn an_edge_within_a_pixel_covers_its_share_of_it() {
    for at in [0.25, 0.5, 0.75] {
        let rect =
            coverage(|v, paint| v.fill_rect(edge_rect(8.0, 8.0, 56.0, 32.0 + at), 0.0, paint, 0.0));
        // A rect is drawn on the pixels whose middle it holds.
        if at > 0.5 {
            assert!(
                (rect[32][32] - at).abs() < 0.02,
                "{} for {at}",
                rect[32][32]
            );
        }
        let hairline = coverage(|v, paint| {
            v.stroke_segment(
                LocalPoint::new(8.0, 32.5 + at),
                LocalPoint::new(56.0, 32.5 + at),
                1.0,
                paint,
            )
        });
        let (first, second) = (hairline[32][32], hairline[33][32]);
        assert!(
            (first - (1.0 - at)).abs() < 0.02 && (second - at).abs() < 0.02,
            "a hairline {at} into its pixel covers {first} and {second}"
        );
    }
}

#[test]
#[ignore = "needs a GPU adapter"]
fn a_rounded_corner_covers_the_area_of_its_arc() {
    for radius in [4.0, 8.0, 14.0] {
        let filled =
            coverage(|v, paint| v.fill_rect(edge_rect(16.0, 16.0, 48.0, 48.0), radius, paint, 0.0));
        let off = worst(&filled, |_, _| true, in_rounded_rect((16.0, 16.0), radius));
        assert!(off.0 < 0.03, "filled, radius {radius}: off by {off:?}");
        let stroked = coverage(|v, paint| {
            v.stroke_rect(
                LocalPoint::new(16.0, 16.0),
                LocalPoint::new(48.0, 48.0),
                radius,
                2.0,
                paint,
            )
        });
        let (outer, inner) = (
            in_rounded_rect((17.0, 17.0), radius + 1.0),
            in_rounded_rect((15.0, 15.0), radius - 1.0),
        );
        let off = worst(&stroked, |_, _| true, |x, y| outer(x, y) && !inner(x, y));
        assert!(off.0 < 0.03, "stroked, radius {radius}: off by {off:?}");
    }
}

#[test]
#[ignore = "needs a GPU adapter"]
fn a_slanted_segment_covers_its_area() {
    for (dx, dy) in [(20.0, 20.0), (20.0, 10.0), (20.0, 2.0), (3.0, -20.0)] {
        for width in [1.0f32, 6.0] {
            let got = coverage(|v, paint| {
                v.stroke_segment(
                    LocalPoint::new(32.0 - dx, 32.0 - dy),
                    LocalPoint::new(32.0 + dx, 32.0 + dy),
                    width,
                    paint,
                )
            });
            let len = f32::hypot(dx, dy);
            let along = |x: f32, y: f32| ((x - 32.0) * dx + (y - 32.0) * dy).abs() / len;
            let across = |x: f32, y: f32| ((y - 32.0) * dx - (x - 32.0) * dy).abs() / len;
            let off = worst(
                &got,
                |x, y| along(x, y) < len - 2.0,
                |x, y| across(x, y) < width / 2.0,
            );
            assert!(off.0 < 0.05, "({dx}, {dy}), width {width}: off by {off:?}");
        }
    }
}
