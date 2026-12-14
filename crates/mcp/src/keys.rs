use std::str::FromStr;

use floem::ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

/// The key for a W3C key value, with the code it has on a US layout, or `Code::Unidentified`
/// when it has none there.
pub(crate) fn parse_key(value: &str) -> Result<(Key, Code), String> {
    let key = match value {
        "Space" => Key::Character(" ".into()),
        _ => match Key::from_str(value) {
            Ok(Key::Character(text)) if text.chars().count() != 1 => {
                return Err(format!(
                    "unknown key {value:?}: give a W3C key value such as Enter, Tab, ArrowDown or a single character"
                ));
            }
            Ok(key) => key,
            Err(_) => return Err(format!("unknown key {value:?}")),
        },
    };
    let code = match &key {
        Key::Character(text) => text
            .chars()
            .next()
            .map_or(Code::Unidentified, character_code),
        Key::Named(named) => named_code(*named),
    };
    Ok((key, code))
}

fn named_code(named: NamedKey) -> Code {
    match named {
        NamedKey::Shift => Code::ShiftLeft,
        NamedKey::Control => Code::ControlLeft,
        NamedKey::Alt => Code::AltLeft,
        NamedKey::Meta => Code::MetaLeft,
        named => Code::from_str(&named.to_string()).unwrap_or(Code::Unidentified),
    }
}

fn character_code(c: char) -> Code {
    let letter = c.to_ascii_uppercase();
    if letter.is_ascii_uppercase() {
        return Code::from_str(&format!("Key{letter}")).unwrap_or(Code::Unidentified);
    }
    if c.is_ascii_digit() {
        return Code::from_str(&format!("Digit{c}")).unwrap_or(Code::Unidentified);
    }
    match c {
        ' ' => Code::Space,
        '!' => Code::Digit1,
        '@' => Code::Digit2,
        '#' => Code::Digit3,
        '$' => Code::Digit4,
        '%' => Code::Digit5,
        '^' => Code::Digit6,
        '&' => Code::Digit7,
        '*' => Code::Digit8,
        '(' => Code::Digit9,
        ')' => Code::Digit0,
        '-' | '_' => Code::Minus,
        '=' | '+' => Code::Equal,
        '[' | '{' => Code::BracketLeft,
        ']' | '}' => Code::BracketRight,
        '\\' | '|' => Code::Backslash,
        ';' | ':' => Code::Semicolon,
        '\'' | '"' => Code::Quote,
        ',' | '<' => Code::Comma,
        '.' | '>' => Code::Period,
        '/' | '?' => Code::Slash,
        '`' | '~' => Code::Backquote,
        _ => Code::Unidentified,
    }
}

pub(crate) fn parse_modifiers(names: &[String]) -> Result<Modifiers, String> {
    let mut modifiers = Modifiers::empty();
    for name in names {
        modifiers |= match name.to_ascii_lowercase().as_str() {
            "ctrl" => Modifiers::CONTROL,
            "shift" => Modifiers::SHIFT,
            "alt" => Modifiers::ALT,
            "meta" => Modifiers::META,
            _ => {
                return Err(format!(
                    "unknown modifier {name:?}: use ctrl, shift, alt or meta"
                ));
            }
        };
    }
    Ok(modifiers)
}

#[cfg(test)]
mod tests {
    use super::{parse_key, parse_modifiers};
    use floem::ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

    #[test]
    fn named_keys_take_their_own_code() {
        for (value, named, code) in [
            ("Enter", NamedKey::Enter, Code::Enter),
            ("Tab", NamedKey::Tab, Code::Tab),
            ("ArrowDown", NamedKey::ArrowDown, Code::ArrowDown),
            ("Escape", NamedKey::Escape, Code::Escape),
            ("Backspace", NamedKey::Backspace, Code::Backspace),
            ("F5", NamedKey::F5, Code::F5),
            ("Shift", NamedKey::Shift, Code::ShiftLeft),
            ("Control", NamedKey::Control, Code::ControlLeft),
            ("Alt", NamedKey::Alt, Code::AltLeft),
            ("Meta", NamedKey::Meta, Code::MetaLeft),
        ] {
            assert_eq!(parse_key(value), Ok((Key::Named(named), code)), "{value}");
        }
    }

    #[test]
    fn characters_take_their_us_layout_code() {
        for (value, code) in [
            ("a", Code::KeyA),
            ("Z", Code::KeyZ),
            ("0", Code::Digit0),
            ("7", Code::Digit7),
            (" ", Code::Space),
            ("Space", Code::Space),
            ("!", Code::Digit1),
            ("@", Code::Digit2),
            ("#", Code::Digit3),
            ("$", Code::Digit4),
            ("%", Code::Digit5),
            ("^", Code::Digit6),
            ("&", Code::Digit7),
            ("*", Code::Digit8),
            ("(", Code::Digit9),
            (")", Code::Digit0),
            ("-", Code::Minus),
            ("=", Code::Equal),
            ("[", Code::BracketLeft),
            ("]", Code::BracketRight),
            ("}", Code::BracketRight),
            ("\\", Code::Backslash),
            (";", Code::Semicolon),
            ("'", Code::Quote),
            (",", Code::Comma),
            (".", Code::Period),
            ("/", Code::Slash),
            ("`", Code::Backquote),
            ("_", Code::Minus),
            ("+", Code::Equal),
            ("{", Code::BracketLeft),
            ("|", Code::Backslash),
            (":", Code::Semicolon),
            ("\"", Code::Quote),
            ("<", Code::Comma),
            (">", Code::Period),
            ("?", Code::Slash),
            ("~", Code::Backquote),
            ("é", Code::Unidentified),
        ] {
            assert_eq!(parse_key(value).map(|(_, code)| code), Ok(code), "{value}");
        }
        assert_eq!(parse_key("Space").unwrap().0, Key::Character(" ".into()));
    }

    #[test]
    fn a_word_that_is_not_a_key_value_fails() {
        assert!(parse_key("Enterr").unwrap_err().contains("Enterr"));
        assert!(parse_key("").is_err());
    }

    #[test]
    fn modifiers_combine_and_an_unknown_one_fails() {
        let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(
            parse_modifiers(&names(&["ctrl", "Shift", "ALT", "meta"])),
            Ok(Modifiers::CONTROL | Modifiers::SHIFT | Modifiers::ALT | Modifiers::META)
        );
        assert_eq!(parse_modifiers(&[]), Ok(Modifiers::empty()));
        assert!(
            parse_modifiers(&names(&["hyper"]))
                .unwrap_err()
                .contains("hyper")
        );
    }
}
