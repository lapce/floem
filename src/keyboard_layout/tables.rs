use std::collections::HashMap;
use std::str::FromStr;
use std::sync::OnceLock;

use ui_events::keyboard::Code;

use super::{Keyboard, KeyboardLayout, KeyboardOs, Symbol};

/// A key's symbols at the four levels: none, Shift, AltGr or Option, both.
pub(crate) type Levels = [Option<Symbol>; 4];

/// The dead keys of Windows layouts, which VS Code's tables leave unmarked: the key and its
/// level. From Microsoft's layout pages (learn.microsoft.com/globalization/windows-keyboard-layouts):
/// KBDUSX, KBDGR, KBDFR and KBDSP; US and Russian have none.
pub(crate) const WINDOWS_DEAD_KEYS: &[(KeyboardLayout, Code, usize)] = &[
    (KeyboardLayout::UsInternational, Code::Quote, 0),
    (KeyboardLayout::UsInternational, Code::Quote, 1),
    (KeyboardLayout::UsInternational, Code::Backquote, 0),
    (KeyboardLayout::UsInternational, Code::Backquote, 1),
    (KeyboardLayout::UsInternational, Code::Digit6, 1),
    (KeyboardLayout::German, Code::Backquote, 0),
    (KeyboardLayout::German, Code::Equal, 0),
    (KeyboardLayout::German, Code::Equal, 1),
    (KeyboardLayout::French, Code::BracketLeft, 0),
    (KeyboardLayout::French, Code::BracketLeft, 1),
    (KeyboardLayout::French, Code::Digit2, 2),
    (KeyboardLayout::French, Code::Digit7, 2),
    (KeyboardLayout::Spanish, Code::BracketLeft, 0),
    (KeyboardLayout::Spanish, Code::BracketLeft, 1),
    (KeyboardLayout::Spanish, Code::Quote, 0),
    (KeyboardLayout::Spanish, Code::Quote, 1),
    (KeyboardLayout::Spanish, Code::Digit4, 2),
];

/// US International on Linux (X11 `us(intl)`), the keys Lapce's key probe recorded at the
/// levels none, Shift and AltGr; a `^`-prefixed entry is a dead key. Other keys are US's.
pub(crate) const LINUX_US_INTERNATIONAL: &[(Code, [&str; 3])] = &[
    (Code::KeyA, ["a", "A", "á"]),
    (Code::KeyQ, ["q", "Q", "ä"]),
    (Code::KeyS, ["s", "S", "ß"]),
    (Code::KeyZ, ["z", "Z", "æ"]),
    (Code::KeyJ, ["j", "J", "ï"]),
    (Code::Digit1, ["1", "!", "¡"]),
    (Code::Digit4, ["4", "$", "¤"]),
    (Code::Digit6, ["6", "^^", "¼"]),
    (Code::Digit7, ["7", "&", "½"]),
    (Code::Digit8, ["8", "*", "¾"]),
    (Code::Slash, ["/", "?", "¿"]),
    (Code::Period, [".", ">", "^˙"]),
    (Code::Comma, [",", "<", "ç"]),
    (Code::Semicolon, [";", ":", "¶"]),
    (Code::Quote, ["^´", "^¨", "'"]),
    (Code::BracketLeft, ["[", "{", "«"]),
    (Code::Backquote, ["^`", "^~", "`"]),
    (Code::Equal, ["=", "+", "×"]),
    (Code::Minus, ["-", "_", "¥"]),
    (Code::IntlBackslash, ["\\", "|", "\\"]),
];

/// Linux keys where Lapce's X11 key probe recorded another character than VS Code's table: the
/// layout, key, level, the probe's character (`^`-prefixed for a dead key) and the probe case.
pub(crate) const LINUX_PROBE_OVERRIDES: &[(KeyboardLayout, Code, usize, &str, &str)] = &[
    (
        KeyboardLayout::Us,
        Code::IntlBackslash,
        2,
        "<",
        "us IntlBackslash AltGr",
    ),
    (
        KeyboardLayout::French,
        Code::Comma,
        2,
        "•",
        "fr Comma AltGr",
    ),
    (
        KeyboardLayout::Spanish,
        Code::Comma,
        2,
        "•",
        "es Comma AltGr",
    ),
    (
        KeyboardLayout::Spanish,
        Code::Semicolon,
        2,
        "^~",
        "es Semicolon AltGr",
    ),
    (
        KeyboardLayout::Spanish,
        Code::Equal,
        2,
        "^¸",
        "es Equal AltGr",
    ),
    (
        KeyboardLayout::Russian,
        Code::Digit8,
        2,
        "8",
        "ru Digit8 AltGr",
    ),
    (
        KeyboardLayout::Russian,
        Code::IntlBackslash,
        2,
        "/",
        "ru IntlBackslash AltGr",
    ),
];

/// A probe entry: `^`-prefixed for a dead key.
fn probe_symbol(s: &str) -> Symbol {
    match s.strip_prefix('^').filter(|rest| !rest.is_empty()) {
        Some(rest) => Symbol {
            text: rest.to_string(),
            dead: true,
        },
        None => Symbol {
            text: s.to_string(),
            dead: false,
        },
    }
}

/// The VS Code table for a layout on an OS, `None` for US International on Linux.
fn vscode_table(keyboard: Keyboard) -> Option<&'static str> {
    use KeyboardLayout as L;
    use KeyboardOs as O;
    Some(match (keyboard.layout, keyboard.os) {
        (L::Us, O::MacOs) => include_str!("vscode/en.darwin.ts"),
        (L::Us, O::Windows) => include_str!("vscode/en.win.ts"),
        (L::Us, O::Linux) => include_str!("vscode/en.linux.ts"),
        (L::UsInternational, O::MacOs) => include_str!("vscode/en-intl.darwin.ts"),
        (L::UsInternational, O::Windows) => include_str!("vscode/en-intl.win.ts"),
        (L::UsInternational, O::Linux) => return None,
        (L::German, O::MacOs) => include_str!("vscode/de.darwin.ts"),
        (L::German, O::Windows) => include_str!("vscode/de.win.ts"),
        (L::German, O::Linux) => include_str!("vscode/de.linux.ts"),
        (L::French, O::MacOs) => include_str!("vscode/fr.darwin.ts"),
        (L::French, O::Windows) => include_str!("vscode/fr.win.ts"),
        (L::French, O::Linux) => include_str!("vscode/fr.linux.ts"),
        (L::Spanish, O::MacOs) => include_str!("vscode/es.darwin.ts"),
        (L::Spanish, O::Windows) => include_str!("vscode/es.win.ts"),
        (L::Spanish, O::Linux) => include_str!("vscode/es.linux.ts"),
        (L::Russian, O::MacOs) => include_str!("vscode/ru.darwin.ts"),
        (L::Russian, O::Windows) => include_str!("vscode/ru.win.ts"),
        (L::Russian, O::Linux) => include_str!("vscode/ru.linux.ts"),
    })
}

/// The symbols of the key at `code` on `keyboard`, or `None` for a key the table has no
/// characters for.
pub(crate) fn symbols(keyboard: Keyboard, code: Code) -> Option<Levels> {
    tables().get(&keyboard)?.get(&code).cloned()
}

/// Every key `keyboard`'s table gives characters for.
#[cfg(test)]
pub(crate) fn codes(keyboard: Keyboard) -> Vec<Code> {
    tables()[&keyboard].keys().copied().collect()
}

fn tables() -> &'static HashMap<Keyboard, HashMap<Code, Levels>> {
    static TABLES: OnceLock<HashMap<Keyboard, HashMap<Code, Levels>>> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut tables = HashMap::new();
        for layout in KeyboardLayout::ALL {
            for os in KeyboardOs::ALL {
                let keyboard = Keyboard::new(layout, os);
                tables.insert(keyboard, table(keyboard));
            }
        }
        tables
    })
}

fn table(keyboard: Keyboard) -> HashMap<Code, Levels> {
    let mut table = vscode_rows(keyboard);
    if keyboard.os == KeyboardOs::Linux {
        // VS Code recorded Linux with Num Lock off, where a digit is the Shift level; the
        // simulator types with Num Lock on, as macOS and Windows tables have it.
        for (code, levels) in table.iter_mut() {
            if super::location(*code) == winit::keyboard::KeyLocation::Numpad && levels[0].is_none()
            {
                levels[0] = levels[1].clone();
                levels[2] = levels[3].clone();
            }
        }
        for (layout, code, level, text, _) in LINUX_PROBE_OVERRIDES {
            if *layout == keyboard.layout
                && let Some(levels) = table.get_mut(code)
            {
                levels[*level] = Some(probe_symbol(text));
            }
        }
    }
    table
}

/// The rows of `keyboard`'s VS Code table, with Linux US International's probe keys.
pub(crate) fn vscode_rows(keyboard: Keyboard) -> HashMap<Code, Levels> {
    let Some(source) = vscode_table(keyboard) else {
        let mut table = table(Keyboard::new(KeyboardLayout::Us, KeyboardOs::Linux));
        for (code, levels) in LINUX_US_INTERNATIONAL {
            let symbol = |s: &str| Some(probe_symbol(s));
            table.insert(
                *code,
                [
                    symbol(levels[0]),
                    symbol(levels[1]),
                    symbol(levels[2]),
                    None,
                ],
            );
        }
        return table;
    };
    let mut table = HashMap::new();
    for line in source.lines() {
        let Some((code, row)) = parse_row(line) else {
            continue;
        };
        let (texts, mask) = row;
        let mut levels: Levels = Default::default();
        for (level, text) in texts.into_iter().enumerate() {
            if text.is_empty() {
                continue;
            }
            let dead = match keyboard.os {
                KeyboardOs::MacOs => mask & (1 << level) != 0,
                KeyboardOs::Linux => {
                    let mut chars = text.chars();
                    matches!((chars.next(), chars.next()), (Some(c), None) if ('\u{300}'..='\u{36f}').contains(&c))
                }
                KeyboardOs::Windows => WINDOWS_DEAD_KEYS.contains(&(keyboard.layout, code, level)),
            };
            levels[level] = Some(Symbol { text, dead });
        }
        if levels.iter().any(Option::is_some) {
            table.insert(code, levels);
        }
    }
    table
}

/// A row of a VS Code table: `\t\tKeyA: ['a', 'A', 'æ', 'Æ', 0],`, with an optional virtual key
/// name after the dead-key mask on Windows.
fn parse_row(line: &str) -> Option<(Code, ([String; 4], u32))> {
    let (name, rest) = line.trim().split_once(": [")?;
    let code = Code::from_str(name).ok()?;
    let mut rest = rest.strip_suffix("],")?;
    let mut texts: [String; 4] = Default::default();
    for text in &mut texts {
        let (parsed, after) = parse_string(rest)?;
        *text = parsed;
        rest = after.strip_prefix(", ")?;
    }
    let mask = rest.split(',').next()?.trim().parse().ok()?;
    Some((code, (texts, mask)))
}

/// A single-quoted JavaScript string at the start of `s`, and what follows it.
fn parse_string(s: &str) -> Option<(String, &str)> {
    let mut chars = s.strip_prefix('\'')?.char_indices();
    let mut out = String::new();
    while let Some((i, c)) = chars.next() {
        match c {
            '\'' => return Some((out, &s[i + 2..])),
            '\\' => {
                let (_, escaped) = chars.next()?;
                out.push(match escaped {
                    'b' => '\u{8}',
                    't' => '\t',
                    'r' => '\r',
                    'n' => '\n',
                    'u' => {
                        let hex: String = (0..4)
                            .filter_map(|_| chars.next().map(|(_, c)| c))
                            .collect();
                        char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?
                    }
                    other => other,
                });
            }
            c => out.push(c),
        }
    }
    None
}
