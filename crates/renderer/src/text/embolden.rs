use peniko::Color;

/// How much thicker than its font a window draws its text.
///
/// vger and tiny-skia follow it to the amount. Skia takes no amount: on macOS anything but
/// `Fixed(0.0)` turns the system's own font smoothing on, and elsewhere nothing changes. Vello
/// draws text as the font has it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum FontEmbolden {
    /// As the system draws its own text: on macOS thicker by an amount that goes by the size and
    /// the color of the text, elsewhere as the font has it.
    #[default]
    Platform,
    /// This much on each side of a stroke, in logical pixels, for all text. 0 is as the font has
    /// it.
    Fixed(f32),
}

impl From<f32> for FontEmbolden {
    fn from(amount: f32) -> Self {
        Self::Fixed(amount)
    }
}

/// What a [`FontEmbolden`] comes to on the system it runs on. For floem's renderers.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EmboldenRule {
    MacOs,
    Fixed(f32),
}

impl From<FontEmbolden> for EmboldenRule {
    fn from(embolden: FontEmbolden) -> Self {
        match embolden {
            FontEmbolden::Fixed(amount) => Self::Fixed(amount),
            FontEmbolden::Platform if cfg!(target_os = "macos") => Self::MacOs,
            FontEmbolden::Platform => Self::Fixed(0.0),
        }
    }
}

impl EmboldenRule {
    /// How far each side of an upright stroke moves outward, in device pixels, for text of
    /// `font_size` device pixels in `color`, in a window where a logical pixel is `scale` device
    /// pixels. A level stroke grows by twice that, all of it upward.
    pub fn strength(self, font_size: f32, scale: f64, color: Color) -> f32 {
        match self {
            Self::MacOs => mac_os_growth(font_size, color) / 2.0,
            Self::Fixed(amount) => amount * scale as f32,
        }
    }
}

/// How much Core Graphics thickens a stroke in all, in device pixels, for text of `font_size`
/// device pixels in `color`. Measured on macOS 15.6 with font smoothing on.
fn mac_os_growth(font_size: f32, color: Color) -> f32 {
    let share = match grey_of_the_same_luminance(color) {
        0..=99 => 0.0117,
        100..=164 => 0.0167,
        165..=207 => 0.0217,
        208..=240 => 0.0267,
        241.. => 0.0317,
    };
    (share * font_size).min(0.6)
}

fn grey_of_the_same_luminance(color: Color) -> u8 {
    let [red, green, blue, _] = color.components.map(|channel| {
        let channel = channel.clamp(0.0, 1.0);
        if channel <= 0.04045 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    });
    let luminance = 0.2126 * red + 0.7152 * green + 0.0722 * blue;
    let grey = if luminance <= 0.003_130_8 {
        luminance * 12.92
    } else {
        1.055 * luminance.powf(1.0 / 2.4) - 0.055
    };
    (grey * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grey(level: u8) -> Color {
        Color::from_rgb8(level, level, level)
    }

    /// Each stroke's growth in x and in y as Core Graphics drew it: smoothing on less off, the
    /// lowest and the highest of Menlo, San Francisco, Helvetica Neue and Fira Sans Medium.
    #[test]
    fn a_stroke_grows_as_core_graphics_was_measured_to_grow_it() {
        let grey_ink = Color::from_rgb8(0xab, 0xb2, 0xbf);
        for (color, size, x, y) in [
            (grey(0), 10.0, (0.117, 0.118), (0.113, 0.117)),
            (grey(0), 13.0, (0.149, 0.152), (0.148, 0.149)),
            (grey(0), 16.0, (0.187, 0.188), (0.180, 0.182)),
            (grey(0), 26.0, (0.304, 0.305), (0.300, 0.301)),
            (grey(0), 48.0, (0.554, 0.563), (0.554, 0.556)),
            (grey(0), 96.0, (0.598, 0.602), (0.598, 0.601)),
            (grey(255), 10.0, (0.315, 0.321), (0.303, 0.313)),
            (grey(255), 13.0, (0.411, 0.414), (0.395, 0.402)),
            (grey(255), 16.0, (0.504, 0.508), (0.491, 0.495)),
            (grey(255), 26.0, (0.598, 0.602), (0.598, 0.602)),
            (grey(255), 48.0, (0.598, 0.602), (0.598, 0.602)),
            (grey(255), 96.0, (0.598, 0.602), (0.598, 0.602)),
            (grey_ink, 10.0, (0.214, 0.219), (0.207, 0.215)),
            (grey_ink, 13.0, (0.281, 0.282), (0.270, 0.274)),
            (grey_ink, 16.0, (0.343, 0.353), (0.337, 0.339)),
            (grey_ink, 26.0, (0.561, 0.563), (0.559, 0.563)),
            (grey_ink, 48.0, (0.596, 0.603), (0.597, 0.603)),
            (grey_ink, 96.0, (0.596, 0.603), (0.597, 0.603)),
        ] {
            let growth = mac_os_growth(size, color);
            for (axis, (lowest, highest)) in [("x", x), ("y", y)] {
                assert!(
                    growth > highest - 0.02 && growth < lowest + 0.02,
                    "{color:?} at {size} px grows by {growth}, measured {lowest} to {highest} in {axis}"
                );
            }
        }
        for (what, color, measured) in [
            ("blue", Color::from_rgb8(0, 0, 255), 0.152),
            ("red", Color::from_rgb8(255, 0, 0), 0.219),
            ("green", Color::from_rgb8(0, 255, 0), 0.348),
            ("yellow", Color::from_rgb8(255, 255, 0), 0.414),
            ("magenta", Color::from_rgb8(255, 0, 255), 0.219),
            ("cyan", Color::from_rgb8(0, 255, 255), 0.348),
            ("#4078f2", Color::from_rgb8(0x40, 0x78, 0xf2), 0.219),
        ] {
            let growth = mac_os_growth(13.0, color);
            assert!(
                (growth - measured).abs() < 0.02,
                "{what} at 13 px grows by {growth}, measured {measured}"
            );
        }
    }

    #[test]
    fn the_share_steps_with_the_greys_core_graphics_steps_at() {
        for (from, to, share) in [
            (0, 99, 0.0117),
            (100, 164, 0.0167),
            (165, 207, 0.0217),
            (208, 240, 0.0267),
            (241, 255, 0.0317),
        ] {
            for level in [from, to] {
                let growth = mac_os_growth(10.0, grey(level));
                assert!(
                    (growth - 10.0 * share).abs() < 1e-4,
                    "a stroke in grey {level} at 10 px grows by {growth}, not {}",
                    10.0 * share
                );
            }
        }
    }

    #[test]
    fn a_color_counts_as_the_grey_of_its_luminance() {
        // Worked out by hand from the sRGB curve: the channel's weight, turned back to sRGB.
        for (color, level) in [
            (Color::from_rgb8(255, 0, 0), 127),
            (Color::from_rgb8(0, 255, 0), 220),
            (Color::from_rgb8(0, 0, 255), 76),
            (Color::from_rgb8(255, 255, 0), 247),
            (grey(99), 99),
            (grey(100), 100),
        ] {
            assert_eq!(grey_of_the_same_luminance(color), level, "{color:?}");
        }
    }

    #[test]
    fn alpha_does_not_count() {
        let faint = Color::from_rgba8(255, 255, 255, 40);
        assert_eq!(mac_os_growth(13.0, faint), mac_os_growth(13.0, grey(255)));
    }

    #[test]
    fn an_amount_of_the_apps_own_is_in_logical_pixels_at_every_size_and_color() {
        for (size, color) in [(10.0, grey(0)), (96.0, grey(255))] {
            let strength = EmboldenRule::from(FontEmbolden::from(0.1)).strength(size, 2.0, color);
            assert!((strength - 0.2).abs() < 1e-6, "{strength}");
        }
    }

    #[test]
    fn the_platforms_own_is_no_thickening_outside_macos() {
        let strength = EmboldenRule::from(FontEmbolden::Platform).strength(13.0, 2.0, grey(255));
        assert_eq!(strength == 0.0, !cfg!(target_os = "macos"), "{strength}");
    }
}
