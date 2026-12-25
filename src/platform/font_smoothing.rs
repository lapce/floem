//! Whether the person has turned off the thickening of text on macOS.

use crate::text::FontEmbolden;

#[cfg(any(target_os = "macos", test))]
fn unless_off(chosen: FontEmbolden, is_off: impl FnOnce() -> bool) -> FontEmbolden {
    match chosen {
        FontEmbolden::Platform if is_off() => FontEmbolden::Fixed(0.0),
        chosen => chosen,
    }
}

/// Whether `key` is set to what AppKit takes for 0. By measurement on macOS 15.6 that is also
/// `false`, 0.5 and any string that does not start with a number.
#[cfg(target_os = "macos")]
fn is_off(defaults: &objc2_foundation::NSUserDefaults, key: &objc2_foundation::NSString) -> bool {
    defaults.objectForKey(key).is_some() && defaults.integerForKey(key) == 0
}

/// What a window with `chosen` in its config draws with.
#[cfg(target_os = "macos")]
pub(crate) fn font_embolden(chosen: FontEmbolden) -> FontEmbolden {
    use objc2_foundation::{NSUserDefaults, ns_string};

    unless_off(chosen, || {
        is_off(
            &NSUserDefaults::standardUserDefaults(),
            ns_string!("AppleFontSmoothing"),
        )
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

    /// Which values thicken an `NSTextField`'s text and which do not, as measured on macOS 15.6.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_value_is_off_where_appkit_takes_it_for_off() {
        use objc2::rc::Retained;
        use objc2::runtime::AnyObject;
        use objc2_foundation::{NSDictionary, NSNumber, NSString, NSUserDefaults};

        let text = |text: &str| -> Retained<AnyObject> { NSString::from_str(text).into() };
        let number = |number: Retained<NSNumber>| -> Retained<AnyObject> { number.into() };
        let defaults = NSUserDefaults::standardUserDefaults();
        let unset = NSString::from_str("floem test of font smoothing, not set");
        assert!(!is_off(&defaults, &unset), "not set");
        for (index, (value, off)) in [
            (number(NSNumber::new_i64(0)), true),
            (number(NSNumber::new_bool(false)), true),
            (number(NSNumber::new_f64(0.0)), true),
            (number(NSNumber::new_f64(0.5)), true),
            (text("0"), true),
            (text("NO"), true),
            (text(""), true),
            (text("abc"), true),
            (text("0.9"), true),
            (text(" 0"), true),
            (number(NSNumber::new_i64(2)), false),
            (number(NSNumber::new_i64(-1)), false),
            (number(NSNumber::new_bool(true)), false),
            (number(NSNumber::new_f64(1.5)), false),
            (text("2"), false),
            (text("2x"), false),
        ]
        .into_iter()
        .enumerate()
        {
            let key = NSString::from_str(&format!("floem test of font smoothing {index}"));
            let registered = NSDictionary::from_slices(&[&*key], &[&*value]);
            // SAFETY: the values are property list types. What is registered lives in this
            // process alone.
            unsafe { defaults.registerDefaults(&registered) };
            assert_eq!(is_off(&defaults, &key), off, "{value:?}");
        }
    }
}
