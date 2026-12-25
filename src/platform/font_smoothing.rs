//! Whether the person has turned off the thickening of text on macOS.

use crate::text::FontEmbolden;

/// What `AppleFontSmoothing` is set to.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, PartialEq)]
enum Setting {
    Whole(i64),
    Text(String),
    /// A boolean, a fraction or anything else.
    Other,
}

/// Only a whole number, or a string of one, counts.
#[cfg(any(target_os = "macos", test))]
fn is_off(setting: Option<Setting>) -> bool {
    match setting {
        Some(Setting::Whole(number)) => number == 0,
        Some(Setting::Text(text)) => text.parse() == Ok(0_i64),
        Some(Setting::Other) | None => false,
    }
}

#[cfg(any(target_os = "macos", test))]
fn with_setting(chosen: FontEmbolden, setting: impl FnOnce() -> Option<Setting>) -> FontEmbolden {
    match chosen {
        FontEmbolden::Platform if is_off(setting()) => FontEmbolden::Fixed(0.0),
        chosen => chosen,
    }
}

#[cfg(target_os = "macos")]
fn read(value: &objc2::runtime::AnyObject) -> Setting {
    use objc2::encode::Encoding;
    use objc2_foundation::{NSNumber, NSString};

    if let Some(text) = value.downcast_ref::<NSString>() {
        return Setting::Text(text.to_string());
    }
    match value.downcast_ref::<NSNumber>() {
        // A boolean is a number too, encoded as a char.
        Some(number)
            if !matches!(
                number.encoding(),
                Encoding::Char | Encoding::UChar | Encoding::Float | Encoding::Double
            ) =>
        {
            Setting::Whole(number.as_i64())
        }
        _ => Setting::Other,
    }
}

/// What a window with `chosen` in its config draws with.
#[cfg(target_os = "macos")]
pub(crate) fn font_embolden(chosen: FontEmbolden) -> FontEmbolden {
    use objc2_foundation::{NSUserDefaults, ns_string};

    with_setting(chosen, || {
        NSUserDefaults::standardUserDefaults()
            .objectForKey(ns_string!("AppleFontSmoothing"))
            .map(|value| read(&value))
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
    fn a_setting_of_zero_turns_the_platforms_own_thickening_off() {
        let text = |text: &str| Some(Setting::Text(text.to_string()));
        for (what, setting, off) in [
            ("not set", None, false),
            ("0", Some(Setting::Whole(0)), true),
            ("1", Some(Setting::Whole(1)), false),
            ("of another type", Some(Setting::Other), false),
            ("\"0\"", text("0"), true),
            ("\"2\"", text("2"), false),
            ("\"no\"", text("no"), false),
            ("an empty string", text(""), false),
        ] {
            let expected = if off {
                FontEmbolden::Fixed(0.0)
            } else {
                FontEmbolden::Platform
            };
            assert_eq!(
                with_setting(FontEmbolden::Platform, || setting),
                expected,
                "AppleFontSmoothing: {what}"
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_boolean_and_a_fraction_are_no_whole_number() {
        use objc2_foundation::{NSNumber, NSString};

        assert_eq!(read(&NSNumber::new_i64(0)), Setting::Whole(0));
        assert_eq!(read(&NSNumber::new_i32(2)), Setting::Whole(2));
        assert_eq!(read(&NSNumber::new_bool(false)), Setting::Other);
        assert_eq!(read(&NSNumber::new_f64(0.0)), Setting::Other);
        let text = NSString::from_str("0");
        assert_eq!(read(&text), Setting::Text("0".to_string()));
    }

    #[test]
    fn an_amount_of_the_apps_own_stands_whatever_the_setting() {
        let zero = || Some(Setting::Whole(0));
        assert_eq!(
            with_setting(FontEmbolden::Fixed(0.2), zero),
            FontEmbolden::Fixed(0.2)
        );
    }
}
