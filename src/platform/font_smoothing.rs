//! Whether the person has turned off the thickening of text on macOS.

use crate::text::FontEmbolden;

/// What `AppleFontSmoothing` is set to.
#[cfg(any(target_os = "macos", test))]
enum Setting {
    Number(f64),
    Text(String),
}

/// Only a whole number, or a string of one, counts.
#[cfg(any(target_os = "macos", test))]
fn is_off(setting: Option<Setting>) -> bool {
    match setting {
        Some(Setting::Number(number)) => number == 0.0,
        Some(Setting::Text(text)) => text.parse() == Ok(0_i64),
        None => false,
    }
}

#[cfg(any(target_os = "macos", test))]
fn with_setting(chosen: FontEmbolden, setting: impl FnOnce() -> Option<Setting>) -> FontEmbolden {
    match chosen {
        FontEmbolden::Platform if is_off(setting()) => FontEmbolden::Fixed(0.0),
        chosen => chosen,
    }
}

/// What a window with `chosen` in its config draws with.
#[cfg(target_os = "macos")]
pub(crate) fn font_embolden(chosen: FontEmbolden) -> FontEmbolden {
    use objc2_foundation::{NSNumber, NSString, NSUserDefaults, ns_string};

    with_setting(chosen, || {
        let value = NSUserDefaults::standardUserDefaults()
            .objectForKey(ns_string!("AppleFontSmoothing"))?;
        let number = value.downcast_ref::<NSNumber>();
        let text = value.downcast_ref::<NSString>();
        number
            .map(|number| Setting::Number(number.doubleValue()))
            .or_else(|| text.map(|text| Setting::Text(text.to_string())))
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
            ("0", Some(Setting::Number(0.0)), true),
            ("1", Some(Setting::Number(1.0)), false),
            ("0.5", Some(Setting::Number(0.5)), false),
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

    #[test]
    fn an_amount_of_the_apps_own_stands_whatever_the_setting() {
        let zero = || Some(Setting::Number(0.0));
        assert_eq!(
            with_setting(FontEmbolden::Fixed(0.2), zero),
            FontEmbolden::Fixed(0.2)
        );
    }
}
