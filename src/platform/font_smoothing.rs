//! Whether the person has turned off the thickening of text on macOS.

use crate::text::FontEmbolden;

#[cfg(any(target_os = "macos", test))]
fn unless_off(chosen: FontEmbolden, is_off: impl FnOnce() -> bool) -> FontEmbolden {
    match chosen {
        FontEmbolden::Platform if is_off() => FontEmbolden::Fixed(0.0),
        chosen => chosen,
    }
}

/// Whether AppKit takes `value` for 0, which by measurement on macOS 15.6 it does with `false`,
/// 0.5 and any string that does not start with a number. `integerForKey` reads some strings
/// otherwise.
#[cfg(target_os = "macos")]
fn is_zero(value: &objc2::runtime::AnyObject) -> bool {
    use objc2_foundation::{NSNumber, NSString};

    // Only these two have an integer value: an array asked for it throws.
    let number = value.downcast_ref::<NSNumber>();
    let text = value.downcast_ref::<NSString>();
    number
        .map(|number| number.integerValue())
        .or_else(|| text.map(|text| text.integerValue()))
        == Some(0)
}

/// What a window with `chosen` in its config draws with.
#[cfg(target_os = "macos")]
pub(crate) fn font_embolden(chosen: FontEmbolden) -> FontEmbolden {
    use objc2_foundation::{NSUserDefaults, ns_string};

    unless_off(chosen, || {
        NSUserDefaults::standardUserDefaults()
            .objectForKey(ns_string!("AppleFontSmoothing"))
            .is_some_and(|value| is_zero(&value))
    })
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn font_embolden(chosen: FontEmbolden) -> FontEmbolden {
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setting_turns_off_the_platforms_own_thickening_and_not_the_apps() {
        let (platform, own) = (FontEmbolden::Platform, FontEmbolden::Fixed(0.2));
        assert_eq!(unless_off(platform, || true), FontEmbolden::Fixed(0.0));
        assert_eq!(unless_off(platform, || false), platform);
        assert_eq!(unless_off(own, || true), own);
    }

    /// Which values leave an `NSTextField`'s text thin and which do not, as measured on macOS
    /// 15.6.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_value_is_zero_where_appkit_takes_it_for_zero() {
        use objc2_foundation::{NSArray, NSNumber, NSString};

        for (text, zero) in [
            ("0", true),
            ("00", true),
            (" 0", true),
            ("0.9", true),
            ("", true),
            ("NO", true),
            ("YES", true),
            ("abc", true),
            ("2", false),
            (" 2", false),
            ("+1", false),
            ("-1", false),
            ("1.5", false),
            ("2x", false),
        ] {
            assert_eq!(is_zero(&NSString::from_str(text)), zero, "{text:?}");
        }
        for (number, zero) in [
            (NSNumber::new_i64(0), true),
            (NSNumber::new_bool(false), true),
            (NSNumber::new_f64(0.0), true),
            (NSNumber::new_f64(0.5), true),
            (NSNumber::new_f64(-0.5), true),
            (NSNumber::new_i64(2), false),
            (NSNumber::new_i64(-1), false),
            (NSNumber::new_bool(true), false),
            (NSNumber::new_f64(1.5), false),
        ] {
            assert_eq!(is_zero(&number), zero, "{number:?}");
        }
        assert!(!is_zero(&NSArray::<NSString>::new()), "an array");
    }
}
