//! Physical key presses as a named keyboard layout on a named OS reports them.
//!
//! The window events a press gives follow winit's platform code at floem's pin: the logical key,
//! the key without modifiers, the text and the text with all modifiers, the location, and how a
//! dead key composes with the next press. The characters come from recorded layout tables, so
//! a test can type on a German keyboard on macOS from a Linux machine.
//!
//! Sources:
//! - Characters and dead keys at the four levels (none, Shift, AltGr or Option, both): VS Code's
//!   keyboard layout tables (`vscode/`, MIT, see `vscode/LICENSE.txt`). They mark macOS dead keys
//!   and give Linux dead keys as combining marks; Windows dead keys are listed in
//!   `WINDOWS_DEAD_KEYS`.
//! - US International on Linux: Lapce's X11 key probe's recorded keys over US
//!   (`LINUX_US_INTERNATIONAL`), VS Code having no such table.
//! - Composition: the dead key's combining mark and the next character, composed by Unicode
//!   (NFC).

mod tables;

use std::cell::Cell;

use ui_events::keyboard::{Code, KeyState, Modifiers};
use unicode_normalization::UnicodeNormalization;
use winit::event::{ElementState, Ime, WindowEvent};
use winit::keyboard::{Key, KeyLocation, ModifiersState, NamedKey, NativeKey, PhysicalKey};

/// A keyboard layout a test can type on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum KeyboardLayout {
    #[default]
    Us,
    UsInternational,
    German,
    French,
    Spanish,
    Russian,
}

impl KeyboardLayout {
    pub const ALL: [KeyboardLayout; 6] = [
        KeyboardLayout::Us,
        KeyboardLayout::UsInternational,
        KeyboardLayout::German,
        KeyboardLayout::French,
        KeyboardLayout::Spanish,
        KeyboardLayout::Russian,
    ];
}

/// The OS whose keyboard translation a simulated press follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyboardOs {
    MacOs,
    Windows,
    /// Linux on X11.
    Linux,
}

impl KeyboardOs {
    pub const ALL: [KeyboardOs; 3] = [KeyboardOs::MacOs, KeyboardOs::Windows, KeyboardOs::Linux];

    /// The OS floem runs on, or Linux on any other.
    pub const HOST: KeyboardOs = if cfg!(target_os = "macos") {
        KeyboardOs::MacOs
    } else if cfg!(target_os = "windows") {
        KeyboardOs::Windows
    } else {
        KeyboardOs::Linux
    };
}

impl Default for KeyboardOs {
    fn default() -> Self {
        KeyboardOs::HOST
    }
}

/// A layout on an OS.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct Keyboard {
    pub layout: KeyboardLayout,
    pub os: KeyboardOs,
}

impl Keyboard {
    pub fn new(layout: KeyboardLayout, os: KeyboardOs) -> Self {
        Self { layout, os }
    }
}

/// A character a key gives at one level, and whether it is a dead key there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Symbol {
    pub text: String,
    pub dead: bool,
}

/// What a window remembers between simulated presses: the dead key waiting for the next press,
/// and whether the window allows IME.
#[derive(Debug, Default)]
pub(crate) struct SimulatedKeyboard {
    pending_dead: Cell<Option<char>>,
    held: Cell<Modifiers>,
    /// The OS of the last simulated key.
    os: Cell<KeyboardOs>,
}

impl SimulatedKeyboard {
    /// Forgets a pending dead key, as `reset_dead_keys` does on a real window of the last
    /// simulated key's OS: winit's macOS reset does nothing.
    pub(crate) fn reset_dead_key(&self) {
        if self.os.get() != KeyboardOs::MacOs {
            self.pending_dead.set(None);
        }
    }

    /// Keeps `held` in sync when modifiers change outside [`Self::events`], such as from real
    /// platform events or non-layout synthetic inputs.
    pub(crate) fn sync_modifiers(&self, modifiers: Modifiers) {
        self.held.set(modifiers);
    }

    /// The window events `keyboard` gives for `code` going down or up with `modifiers` held,
    /// starting with the modifier change when they differ from those held.
    pub(crate) fn events(
        &self,
        keyboard: Keyboard,
        code: Code,
        modifiers: Modifiers,
        state: KeyState,
        ime_allowed: bool,
    ) -> Vec<WindowEvent> {
        self.os.set(keyboard.os);
        let mut events = Vec::new();
        if self.held.get() != modifiers {
            self.held.set(modifiers);
            events.push(WindowEvent::ModifiersChanged(winit::event::Modifiers::new(
                reported_modifiers(keyboard.os, modifiers),
                winit::keyboard::ModifiersKeys::empty(),
            )));
        }
        let mut pending = self.pending_dead.get();
        events.extend(key_events(
            keyboard,
            code,
            modifiers,
            state,
            ime_allowed,
            &mut pending,
        ));
        self.pending_dead.set(pending);
        events
    }
}

/// The modifiers `os` reports while `modifiers` are held: AltGr sets no modifier on Linux or
/// Windows, and is Option on macOS.
fn reported_modifiers(os: KeyboardOs, modifiers: Modifiers) -> ModifiersState {
    let mut state = ModifiersState::empty();
    for (floem, winit) in [
        (Modifiers::SHIFT, ModifiersState::SHIFT),
        (Modifiers::CONTROL, ModifiersState::CONTROL),
        (Modifiers::ALT, ModifiersState::ALT),
        (Modifiers::META, ModifiersState::META),
    ] {
        if modifiers.contains(floem) {
            state |= winit;
        }
    }
    if os == KeyboardOs::MacOs && modifiers.contains(Modifiers::ALT_GRAPH) {
        state |= ModifiersState::ALT;
    }
    state
}

/// The table level `modifiers` select on `os`: 0 none, 1 Shift, 2 AltGr or Option, 3 both.
fn level(os: KeyboardOs, modifiers: Modifiers) -> usize {
    let shift = modifiers.contains(Modifiers::SHIFT);
    let third = match os {
        KeyboardOs::Linux => modifiers.contains(Modifiers::ALT_GRAPH),
        KeyboardOs::Windows => {
            modifiers.contains(Modifiers::ALT_GRAPH)
                || modifiers.contains(Modifiers::CONTROL | Modifiers::ALT)
        }
        KeyboardOs::MacOs => modifiers.intersects(Modifiers::ALT | Modifiers::ALT_GRAPH),
    };
    usize::from(shift) + 2 * usize::from(third)
}

/// The window events for one key going down or up, given the dead key pending before it.
pub(crate) fn key_events(
    keyboard: Keyboard,
    code: Code,
    modifiers: Modifiers,
    state: KeyState,
    ime_allowed: bool,
    pending: &mut Option<char>,
) -> Vec<WindowEvent> {
    let pressed = state == KeyState::Down;
    let location = location(code);
    let event = |logical_key: Key,
                 key_without_modifiers: Key,
                 text: Option<String>,
                 text_with_all_modifiers: Option<String>| {
        WindowEvent::KeyboardInput {
            device_id: None,
            event: winit::event::KeyEvent {
                physical_key: PhysicalKey::Code(code),
                logical_key,
                text: text.map(Into::into),
                location,
                state: if pressed {
                    ElementState::Pressed
                } else {
                    ElementState::Released
                },
                repeat: false,
                text_with_all_modifiers: text_with_all_modifiers.map(Into::into),
                key_without_modifiers,
            },
            is_synthetic: false,
        }
    };

    if let Some((named, text)) = named_key(code) {
        let mut text = text.map(str::to_string);
        if pressed && pending.take().is_some() && keyboard.os == KeyboardOs::Linux {
            // X11 compose takes the press that cancels it, as the probe shows for Escape.
            text = None;
        }
        return vec![event(
            Key::Named(named),
            Key::Named(named),
            text.clone(),
            text,
        )];
    }

    let Some(symbols) = tables::symbols(keyboard, code) else {
        return vec![event(
            Key::Unidentified(NativeKey::Unidentified),
            Key::Unidentified(NativeKey::Unidentified),
            None,
            None,
        )];
    };
    let os = keyboard.os;
    let ctrl = modifiers.contains(Modifiers::CONTROL);
    let cmd = modifiers.contains(Modifiers::META);
    let symbol = |level: usize| -> Option<&Symbol> {
        symbols[level]
            .as_ref()
            .or_else(|| symbols[level & 1].as_ref())
            .or_else(|| symbols[0].as_ref())
    };
    let own = symbol(0).cloned();
    let at_level = symbol(level(os, modifiers)).cloned();
    let shift_level = symbol(level(os, modifiers & Modifiers::SHIFT)).cloned();

    let character = |s: &Symbol| Key::Character(s.text.as_str().into());
    let dead_char = |s: &Symbol| dead_char(os, s);

    match os {
        KeyboardOs::Linux => {
            let key_without_modifiers = match &own {
                Some(own) if !own.dead => character(own),
                _ => Key::Unidentified(NativeKey::Unidentified),
            };
            let Some(sym) = at_level else {
                return vec![event(
                    Key::Unidentified(NativeKey::Unidentified),
                    key_without_modifiers,
                    None,
                    None,
                )];
            };
            if !pressed {
                let logical = if sym.dead {
                    Key::Unidentified(NativeKey::Unidentified)
                } else {
                    character(&sym)
                };
                let text = (!sym.dead).then(|| sym.text.clone());
                let all = text.as_deref().map(|t| linux_control_text(t, ctrl));
                return vec![event(logical, key_without_modifiers, text, all)];
            }
            if sym.dead {
                if let Some(dead) = pending.take() {
                    let accent = dead_char(&sym);
                    if Some(dead) == accent {
                        // The same dead key twice gives its accent.
                        let text = dead.to_string();
                        if ime_allowed {
                            return vec![WindowEvent::Ime(Ime::Commit(text))];
                        }
                        return vec![event(
                            Key::Character(text.as_str().into()),
                            key_without_modifiers,
                            Some(text.clone()),
                            Some(text),
                        )];
                    }
                    // Another dead key cancels the first and composes nothing.
                    if ime_allowed {
                        return Vec::new();
                    }
                    return vec![event(
                        Key::Unidentified(NativeKey::Unidentified),
                        key_without_modifiers,
                        None,
                        None,
                    )];
                }
                *pending = dead_char(&sym);
                if ime_allowed {
                    return Vec::new();
                }
                return vec![event(
                    Key::Dead(*pending),
                    key_without_modifiers,
                    None,
                    None,
                )];
            }
            if let Some(dead) = pending.take() {
                let composed = if code == Code::Space {
                    Some(dead.to_string())
                } else {
                    compose(dead, &sym.text)
                };
                let Some(composed) = composed else {
                    // Nothing composes: the press is swallowed.
                    if ime_allowed {
                        return Vec::new();
                    }
                    return vec![event(
                        Key::Unidentified(NativeKey::Unidentified),
                        key_without_modifiers,
                        None,
                        None,
                    )];
                };
                if ime_allowed {
                    return vec![WindowEvent::Ime(Ime::Commit(composed))];
                }
                let logical = if code == Code::Space {
                    character(&sym)
                } else {
                    Key::Character(composed.as_str().into())
                };
                return vec![event(
                    logical,
                    key_without_modifiers,
                    Some(composed.clone()),
                    Some(composed),
                )];
            }
            let text = sym.text.clone();
            let all = linux_control_text(&text, ctrl);
            vec![event(
                character(&sym),
                key_without_modifiers,
                Some(text),
                Some(all),
            )]
        }
        KeyboardOs::MacOs => {
            if !pressed && ime_allowed && pending.is_some() {
                // winit-appkit sends no key-up while IME holds marked text.
                return Vec::new();
            }
            let key_without_modifiers = own
                .as_ref()
                .map(|own| Key::Character(spacing(os, own).as_str().into()))
                .unwrap_or(Key::Unidentified(NativeKey::Unidentified));
            // `characters`: what the key types with every modifier, the pending dead key applied.
            let typed = if ctrl || cmd {
                shift_level.clone()
            } else {
                at_level.clone()
            };
            let mut characters = match &typed {
                Some(sym) if sym.dead => None,
                Some(sym) if ctrl => Some(control_text(&sym.text)),
                Some(sym) => Some(sym.text.clone()),
                None => None,
            };
            if pressed {
                let dead_here = typed.as_ref().is_some_and(|s| s.dead);
                if let Some(dead) = pending.take() {
                    let composed = match &typed {
                        Some(_) if code == Code::Space => Some(dead.to_string()),
                        Some(sym) => Some(
                            compose(dead, &sym.text)
                                .unwrap_or_else(|| format!("{dead}{}", sym.text)),
                        ),
                        None => None,
                    };
                    if ime_allowed {
                        return composed
                            .map(|c| vec![WindowEvent::Ime(Ime::Commit(c))])
                            .unwrap_or_default();
                    }
                    if !ctrl && !cmd {
                        characters = composed;
                    }
                } else if dead_here {
                    let accent = typed.as_ref().and_then(dead_char);
                    *pending = accent;
                    if ime_allowed {
                        let preedit = accent.map(String::from).unwrap_or_default();
                        let len = preedit.len();
                        return vec![WindowEvent::Ime(Ime::Preedit(preedit, Some((0, len))))];
                    }
                }
            }
            // winit-appkit `create_key_event`: with neither Control nor Command held the logical
            // key is `characters`; otherwise the character with Shift alone, or a dead key.
            let logical = match &characters {
                Some(text) if !ctrl && !cmd => Key::Character(text.as_str().into()),
                _ => match &shift_level {
                    Some(sym) if sym.dead => Key::Dead(
                        key_without_modifiers
                            .to_text()
                            .and_then(|t| t.chars().next()),
                    ),
                    Some(sym) => character(sym),
                    None => key_without_modifiers.clone(),
                },
            };
            let logical = if code == Code::Space {
                Key::Character(" ".into())
            } else {
                logical
            };
            let text = if pressed {
                logical.to_text().map(str::to_string)
            } else {
                None
            };
            vec![event(logical, key_without_modifiers, text, characters)]
        }
        KeyboardOs::Windows => {
            let key_without_modifiers = own
                .as_ref()
                .map(|own| Key::Character(spacing(os, own).as_str().into()))
                .unwrap_or(Key::Unidentified(NativeKey::Unidentified));
            let Some(sym) = at_level else {
                return vec![event(
                    Key::Unidentified(NativeKey::Unidentified),
                    key_without_modifiers,
                    None,
                    None,
                )];
            };
            let altgr = level(os, modifiers) >= 2;
            // winit-win32: Control alone is left out of the level and keeps the layout's key.
            let ctrl_alone = ctrl && !altgr;
            let preliminary = if sym.dead {
                Key::Dead(dead_char(&sym))
            } else {
                character(&sym)
            };
            if !pressed {
                return vec![event(preliminary, key_without_modifiers, None, None)];
            }
            if sym.dead && pending.is_none() {
                *pending = dead_char(&sym);
                return vec![event(preliminary, key_without_modifiers, None, None)];
            }
            let text = match pending.take() {
                Some(dead) if code == Code::Space => dead.to_string(),
                Some(dead) => {
                    let next = dead_char(&sym)
                        .map(String::from)
                        .unwrap_or(sym.text.clone());
                    compose(dead, &next).unwrap_or_else(|| format!("{dead}{next}"))
                }
                None => sym.text.clone(),
            };
            let multiple =
                unicode_segmentation::UnicodeSegmentation::graphemes(text.as_str(), true).count()
                    > 1;
            let logical = if ctrl_alone || code == Code::Space || sym.dead || multiple {
                preliminary
            } else {
                Key::Character(text.as_str().into())
            };
            let all = if ctrl_alone {
                control_text(&sym.text)
            } else {
                text.clone()
            };
            vec![event(logical, key_without_modifiers, Some(text), Some(all))]
        }
    }
}

/// The location a keyboard reports for the key at `code`.
pub(crate) fn location(code: Code) -> KeyLocation {
    match code {
        Code::ShiftLeft | Code::ControlLeft | Code::AltLeft | Code::MetaLeft => KeyLocation::Left,
        Code::ShiftRight | Code::ControlRight | Code::AltRight | Code::MetaRight => {
            KeyLocation::Right
        }
        Code::Numpad0
        | Code::Numpad1
        | Code::Numpad2
        | Code::Numpad3
        | Code::Numpad4
        | Code::Numpad5
        | Code::Numpad6
        | Code::Numpad7
        | Code::Numpad8
        | Code::Numpad9
        | Code::NumpadAdd
        | Code::NumpadBackspace
        | Code::NumpadClear
        | Code::NumpadClearEntry
        | Code::NumpadComma
        | Code::NumpadDecimal
        | Code::NumpadDivide
        | Code::NumpadEnter
        | Code::NumpadEqual
        | Code::NumpadHash
        | Code::NumpadMemoryAdd
        | Code::NumpadMemoryClear
        | Code::NumpadMemoryRecall
        | Code::NumpadMemoryStore
        | Code::NumpadMemorySubtract
        | Code::NumpadMultiply
        | Code::NumpadParenLeft
        | Code::NumpadParenRight
        | Code::NumpadStar
        | Code::NumpadSubtract => KeyLocation::Numpad,
        _ => KeyLocation::Standard,
    }
}

/// The named key at `code` on every layout, and the text it types.
fn named_key(code: Code) -> Option<(NamedKey, Option<&'static str>)> {
    use NamedKey as N;
    Some(match code {
        Code::Enter | Code::NumpadEnter => (N::Enter, Some("\r")),
        Code::Tab => (N::Tab, Some("\t")),
        Code::Backspace => (N::Backspace, Some("\u{8}")),
        Code::Escape => (N::Escape, Some("\u{1b}")),
        Code::Delete => (N::Delete, Some("\u{7f}")),
        Code::Insert => (N::Insert, None),
        Code::Home => (N::Home, None),
        Code::End => (N::End, None),
        Code::PageUp => (N::PageUp, None),
        Code::PageDown => (N::PageDown, None),
        Code::ArrowUp => (N::ArrowUp, None),
        Code::ArrowDown => (N::ArrowDown, None),
        Code::ArrowLeft => (N::ArrowLeft, None),
        Code::ArrowRight => (N::ArrowRight, None),
        Code::ShiftLeft | Code::ShiftRight => (N::Shift, None),
        Code::ControlLeft | Code::ControlRight => (N::Control, None),
        Code::AltLeft | Code::AltRight => (N::Alt, None),
        Code::MetaLeft | Code::MetaRight => (N::Meta, None),
        Code::CapsLock => (N::CapsLock, None),
        Code::NumLock => (N::NumLock, None),
        Code::ContextMenu => (N::ContextMenu, None),
        Code::F1 => (N::F1, None),
        Code::F2 => (N::F2, None),
        Code::F3 => (N::F3, None),
        Code::F4 => (N::F4, None),
        Code::F5 => (N::F5, None),
        Code::F6 => (N::F6, None),
        Code::F7 => (N::F7, None),
        Code::F8 => (N::F8, None),
        Code::F9 => (N::F9, None),
        Code::F10 => (N::F10, None),
        Code::F11 => (N::F11, None),
        Code::F12 => (N::F12, None),
        _ => return None,
    })
}

/// The combining mark of each accent, and the spacing characters that name it: the first is
/// the one X11 gives for the dead key pressed twice (libX11's Compose table).
const ACCENTS: &[(char, &[char])] = &[
    ('\u{300}', &['`']),
    ('\u{301}', &['´', '\'']),
    ('\u{302}', &['^', 'ˆ']),
    ('\u{303}', &['~', '˜']),
    ('\u{304}', &['¯']),
    ('\u{306}', &['˘']),
    ('\u{307}', &['˙']),
    ('\u{308}', &['¨', '"']),
    ('\u{30a}', &['˚']),
    ('\u{30b}', &['˝']),
    ('\u{30c}', &['ˇ']),
    ('\u{327}', &['¸']),
    ('\u{328}', &['˛']),
];

/// The character winit reports for a dead key: the spacing accent, or on Linux the combining
/// mark itself when the accent has no spacing form.
fn dead_char(os: KeyboardOs, symbol: &Symbol) -> Option<char> {
    let c = symbol.text.chars().next()?;
    if os == KeyboardOs::Linux {
        return Some(
            ACCENTS
                .iter()
                .find(|(mark, _)| *mark == c)
                .map_or(c, |(_, spacing)| spacing[0]),
        );
    }
    Some(c)
}

/// The text of `symbol` with a Linux combining mark replaced by its spacing accent.
fn spacing(os: KeyboardOs, symbol: &Symbol) -> String {
    if symbol.dead {
        dead_char(os, symbol).map(String::from).unwrap_or_default()
    } else {
        symbol.text.clone()
    }
}

/// `next` composed with the dead key `dead` into one character, by Unicode.
fn compose(dead: char, next: &str) -> Option<String> {
    let mark = ACCENTS
        .iter()
        .find(|(mark, spacing)| *mark == dead || spacing.contains(&dead))
        .map(|(mark, _)| *mark)?;
    let composed: String = next.chars().chain([mark]).nfc().collect();
    (composed.chars().count() == 1).then_some(composed)
}

/// The control character Ctrl gives with `text`, or `text` when it has none.
fn control_text(text: &str) -> String {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphabetic() || ('@'..='_').contains(&c) => {
            char::from((c.to_ascii_uppercase() as u8) & 0x1f).to_string()
        }
        _ => text.to_string(),
    }
}

/// libxkbcommon's `XkbToControl`: the text X11 gives with Control held.
fn linux_control_text(text: &str, ctrl: bool) -> String {
    let mut chars = text.chars();
    let (Some(c), None, true) = (chars.next(), chars.next(), ctrl) else {
        return text.to_string();
    };
    let control = if ('@'..'\u{7f}').contains(&c) || c == ' ' {
        (c as u8) & 0x1f
    } else if c == '2' {
        0
    } else if ('3'..='7').contains(&c) {
        c as u8 - b'3' + 0x1b
    } else if c == '8' {
        0x7f
    } else if c == '/' {
        b'_' & 0x1f
    } else {
        return text.to_string();
    };
    char::from(control).to_string()
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use ui_events::keyboard::{Code, KeyState, Modifiers};
    use winit::event::{Ime, WindowEvent};
    use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey};

    use super::{Keyboard, KeyboardLayout, KeyboardOs, SimulatedKeyboard, level, tables};

    /// The modifiers that select `level` on `os`.
    fn level_modifiers(os: KeyboardOs, level: usize) -> Modifiers {
        let mut modifiers = Modifiers::empty();
        if level & 1 != 0 {
            modifiers |= Modifiers::SHIFT;
        }
        if level & 2 != 0 {
            modifiers |= match os {
                KeyboardOs::MacOs => Modifiers::ALT,
                _ => Modifiers::ALT_GRAPH,
            };
        }
        modifiers
    }

    fn key_events(events: &[WindowEvent]) -> Vec<&winit::event::KeyEvent> {
        events
            .iter()
            .filter_map(|event| match event {
                WindowEvent::KeyboardInput { event, .. } => Some(event),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_key_at_each_level_gives_the_character_of_its_table_row() {
        let mut wrong = Vec::new();
        let mut checked = 0;
        for layout in KeyboardLayout::ALL {
            for os in KeyboardOs::ALL {
                let keyboard = Keyboard::new(layout, os);
                for code in tables::codes(keyboard) {
                    if super::named_key(code).is_some() {
                        continue;
                    }
                    let levels = tables::symbols(keyboard, code).unwrap();
                    for (level_index, symbol) in levels.iter().enumerate() {
                        let Some(symbol) = symbol else { continue };
                        let modifiers = level_modifiers(os, level_index);
                        assert_eq!(level(os, modifiers), level_index);
                        let sim = SimulatedKeyboard::default();
                        let events = sim.events(keyboard, code, modifiers, KeyState::Down, false);
                        let event = key_events(&events)[0].clone();
                        checked += 1;
                        let (want_key, want_text) = if symbol.dead {
                            let accent = match os {
                                // winit-appkit: a dead key's logical key names the key's own
                                // character.
                                KeyboardOs::MacOs => {
                                    levels[0].as_ref().and_then(|own| own.text.chars().next())
                                }
                                _ => super::dead_char(os, symbol),
                            };
                            if os == KeyboardOs::MacOs && level_index >= 2 {
                                // winit-appkit: Option's dead key gives no characters, so the
                                // logical key is the Shift level's character.
                                continue;
                            }
                            (Key::Dead(accent), None)
                        } else if code == Code::Space {
                            (Key::Character(" ".into()), Some(symbol.text.as_str()))
                        } else {
                            (
                                Key::Character(symbol.text.as_str().into()),
                                Some(symbol.text.as_str()),
                            )
                        };
                        let got_text = event.text.as_deref();
                        if event.logical_key != want_key
                            || (code != Code::Space && got_text != want_text)
                        {
                            wrong.push(format!(
                                "{layout:?} {os:?} {code:?} level {level_index}: {:?} {:?}, want {want_key:?} {want_text:?}",
                                event.logical_key, got_text
                            ));
                        }
                    }
                }
            }
        }
        assert!(checked > 3000, "checked {checked}");
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn the_tables_read_their_rows_and_dead_keys() {
        use KeyboardLayout::*;
        use KeyboardOs::*;
        let text = |layout, os, code, level: usize| {
            tables::symbols(Keyboard::new(layout, os), code).unwrap()[level]
                .clone()
                .map(|s| (s.text, s.dead))
        };
        // de.darwin.ts: Digit7: ['7', '/', '|', '\\', 0]
        assert_eq!(
            text(German, MacOs, Code::Digit7, 3),
            Some(("\\".into(), false))
        );
        // de.darwin.ts: Equal: ['´', '`', '\'', '˚', 3]
        assert_eq!(
            text(German, MacOs, Code::Equal, 1),
            Some(("`".into(), true))
        );
        assert_eq!(
            text(German, MacOs, Code::Equal, 2),
            Some(("'".into(), false))
        );
        // de.win.ts: Backquote: ['^', '°', '', '', 0, 'VK_OEM_5'], dead by WINDOWS_DEAD_KEYS.
        assert_eq!(
            text(German, Windows, Code::Backquote, 0),
            Some(("^".into(), true))
        );
        assert_eq!(text(German, Windows, Code::Backquote, 2), None);
        // de.linux.ts: Backquote: ['̂', '°', '′', '″', 0], the combining circumflex.
        assert_eq!(
            text(German, Linux, Code::Backquote, 0),
            Some(("\u{302}".into(), true))
        );
        // en.linux.ts: Escape: ['\u001b', ...]
        assert_eq!(
            text(Us, Linux, Code::Escape, 0),
            Some(("\u{1b}".into(), false))
        );
        assert_eq!(
            text(Russian, Windows, Code::KeyA, 0),
            Some(("ф".into(), false))
        );
        assert_eq!(
            text(UsInternational, Linux, Code::Quote, 0),
            Some(("´".into(), true))
        );
        assert_eq!(
            text(UsInternational, Linux, Code::KeyP, 0),
            Some(("p".into(), false))
        );
    }

    #[test]
    fn each_linux_override_names_a_probe_case_and_replaces_a_vscode_row() {
        let probe = include_str!("testdata/x11_probe.tsv");
        for (layout, code, level, text, case) in tables::LINUX_PROBE_OVERRIDES {
            let (run, name) = case.split_once(' ').unwrap();
            assert!(
                probe.lines().any(|l| l == format!("CASE\t{run}\t{name}")),
                "{case}: no such probe case"
            );
            let keyboard = Keyboard::new(*layout, KeyboardOs::Linux);
            let vscode = tables::vscode_rows(keyboard)[code][*level].clone();
            let used = tables::symbols(keyboard, *code).unwrap()[*level].clone();
            assert_ne!(
                vscode, used,
                "{case} {text}: VS Code's table already agrees"
            );
        }
    }

    #[test]
    fn windows_dead_keys_are_exactly_the_listed_ones() {
        for layout in KeyboardLayout::ALL {
            let keyboard = Keyboard::new(layout, KeyboardOs::Windows);
            let mut dead = Vec::new();
            for code in tables::codes(keyboard) {
                for (level, symbol) in tables::symbols(keyboard, code).unwrap().iter().enumerate() {
                    if symbol.as_ref().is_some_and(|s| s.dead) {
                        dead.push((layout, code, level));
                    }
                }
            }
            dead.sort_by_key(|(_, code, level)| (format!("{code:?}"), *level));
            let mut listed: Vec<_> = tables::WINDOWS_DEAD_KEYS
                .iter()
                .copied()
                .filter(|(l, ..)| *l == layout)
                .collect();
            listed.sort_by_key(|(_, code, level)| (format!("{code:?}"), *level));
            assert_eq!(
                dead, listed,
                "{layout:?}: a listed dead key has no character in the table"
            );
        }
    }

    /// A Rust debug string (`"a"`, `"\u{1b}"`) or `None`.
    fn debug_text(s: &str) -> Option<String> {
        let inner = s.strip_prefix('"')?.strip_suffix('"')?;
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next().unwrap() {
                'u' => {
                    let hex: String = chars.by_ref().skip(1).take_while(|c| *c != '}').collect();
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap());
                }
                '0' => out.push('\0'),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                other => out.push(other),
            }
        }
        Some(out)
    }

    /// A winit key as the probe printed it, with an unidentified key's native code dropped.
    fn probe_key(s: &str) -> String {
        if s.starts_with("Unidentified") {
            return "Unidentified".into();
        }
        s.to_string()
    }

    fn printed_key(key: &Key) -> String {
        match key {
            Key::Character(c) => format!("Character({c:?})"),
            Key::Named(n) => format!("Named({n:?})"),
            Key::Dead(c) => format!("Dead({c:?})"),
            Key::Unidentified(_) => "Unidentified".into(),
        }
    }

    fn printed_text(text: Option<&str>) -> String {
        match text {
            Some(t) => format!("{t:?}"),
            None => "None".into(),
        }
    }

    /// The presses a probe case made: `KeyQ Ctrl+Shift`, `dead Backquote then Ctrl+KeyE`,
    /// `dead Quote alone`, `dead Backquote twice`.
    fn case_presses(case: &str) -> Vec<(Code, Modifiers)> {
        let modifiers = |names: &str| {
            let mut modifiers = Modifiers::empty();
            for name in names.split('+') {
                modifiers |= match name {
                    "Shift" => Modifiers::SHIFT,
                    "Ctrl" => Modifiers::CONTROL,
                    "Alt" => Modifiers::ALT,
                    "AltGr" => Modifiers::ALT_GRAPH,
                    "none" | "" => Modifiers::empty(),
                    other => panic!("modifier {other} in {case}"),
                };
            }
            modifiers
        };
        let code =
            |name: &str| Code::from_str(name).unwrap_or_else(|_| panic!("code {name} in {case}"));
        let words: Vec<&str> = case.split(' ').collect();
        match words.as_slice() {
            ["dead", dead, "alone"] => vec![(code(dead), Modifiers::empty())],
            ["dead", dead, "twice"] => vec![(code(dead), Modifiers::empty()); 2],
            ["dead", dead, "then", next] => {
                let (mods, key) = next.rsplit_once('+').unwrap_or(("", next));
                vec![
                    (code(dead), Modifiers::empty()),
                    (code(key), modifiers(mods)),
                ]
            }
            [key, mods] => vec![(code(key), modifiers(mods))],
            _ => panic!("case {case}"),
        }
    }

    /// Every key event and IME commit the X11 probe recorded for the keys of each case, IME off
    /// and on, against what the simulator gives for the same presses.
    #[test]
    fn linux_presses_agree_with_the_x11_probe() {
        let probe = include_str!("testdata/x11_probe.tsv");
        let keyboard = |run: &str| {
            let layout = match run.trim_end_matches("_ime") {
                "us" => KeyboardLayout::Us,
                "us_intl" => KeyboardLayout::UsInternational,
                "de" => KeyboardLayout::German,
                "fr" => KeyboardLayout::French,
                "es" => KeyboardLayout::Spanish,
                "ru" => KeyboardLayout::Russian,
                other => panic!("run {other}"),
            };
            Keyboard::new(layout, KeyboardOs::Linux)
        };
        let mut cases: Vec<(String, String, Vec<String>)> = Vec::new();
        for line in probe.lines().filter(|l| !l.starts_with('#')) {
            let f: Vec<&str> = line.split('\t').collect();
            match f[0] {
                "CASE" => cases.push((f[1].to_string(), f[2].to_string(), Vec::new())),
                "IME" => cases.last_mut().unwrap().2.push(format!("IME {}", f[2])),
                "KEY" => cases.last_mut().unwrap().2.push(format!(
                    "{} {} {} {} {}",
                    f[2],
                    probe_key(f[4]),
                    probe_key(f[5]),
                    printed_text(debug_text(f[6]).as_deref()),
                    printed_text(debug_text(f[7]).as_deref())
                )),
                other => panic!("line kind {other}"),
            }
        }
        let mut wrong = Vec::new();
        let mut compared = 0;
        for (run, case, expected) in &cases {
            // Caps Lock is not simulated; modifier keys pressed alone have no table row.
            if case.starts_with("caps") || case.starts_with("CapsLock") || case.starts_with("lone")
            {
                continue;
            }
            let sim = SimulatedKeyboard::default();
            let ime = run.ends_with("_ime");
            let mut got = Vec::new();
            for (code, modifiers) in case_presses(case) {
                for state in [KeyState::Down, KeyState::Up] {
                    for event in sim.events(keyboard(run), code, modifiers, state, ime) {
                        match event {
                            WindowEvent::KeyboardInput { event, .. } => got.push(format!(
                                "{} {} {} {} {}",
                                if event.state.is_pressed() {
                                    "Pressed"
                                } else {
                                    "Released"
                                },
                                printed_key(&event.logical_key),
                                printed_key(&event.key_without_modifiers),
                                printed_text(event.text.as_deref()),
                                printed_text(event.text_with_all_modifiers.as_deref())
                            )),
                            WindowEvent::Ime(Ime::Commit(text)) => {
                                got.push(format!("IME Commit({text:?})"))
                            }
                            _ => {}
                        }
                    }
                }
            }
            compared += expected.len();
            if &got != expected {
                wrong.push(format!(
                    "{run} {case}:\n  probe {expected:?}\n  sim   {got:?}"
                ));
            }
        }
        assert!(compared > 1000, "compared {compared}");
        assert!(
            wrong.is_empty(),
            "{} cases differ:\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    /// What a text input receives from `events`: pressed keys' text that is not a control
    /// character, and IME commits.
    fn typed(events: &[WindowEvent]) -> String {
        let mut out = String::new();
        for event in events {
            match event {
                WindowEvent::KeyboardInput { event, .. }
                    if event.state == winit::event::ElementState::Pressed =>
                {
                    if let Some(text) = &event.text
                        && !text.chars().any(char::is_control)
                    {
                        out.push_str(text);
                    }
                }
                WindowEvent::Ime(Ime::Commit(text)) => out.push_str(text),
                _ => {}
            }
        }
        out
    }

    /// The events of pressing and releasing each key in turn on a new keyboard.
    fn press(
        keyboard: Keyboard,
        ime: bool,
        keys: &[(Code, Modifiers)],
        reset_after: Option<usize>,
    ) -> Vec<WindowEvent> {
        let sim = SimulatedKeyboard::default();
        let mut events = Vec::new();
        for (i, (code, modifiers)) in keys.iter().enumerate() {
            events.extend(sim.events(keyboard, *code, *modifiers, KeyState::Down, ime));
            events.extend(sim.events(keyboard, *code, *modifiers, KeyState::Up, ime));
            if reset_after == Some(i) {
                sim.reset_dead_key();
            }
        }
        events
    }

    #[test]
    fn a_german_circumflex_composes_as_each_os_composes() {
        let none = Modifiers::empty();
        for os in KeyboardOs::ALL {
            let keyboard = Keyboard::new(KeyboardLayout::German, os);
            // VS Code's macOS German table has `^` on the ISO key macOS reports as
            // IntlBackslash; Linux and Windows have it on Backquote.
            let circumflex = if os == KeyboardOs::MacOs {
                Code::IntlBackslash
            } else {
                Code::Backquote
            };
            // macOS text inputs allow IME, and AppKit composes dead keys through it.
            let ime = os == KeyboardOs::MacOs;
            let typed_keys = |keys: &[Code], reset: Option<usize>| {
                let keys: Vec<_> = keys.iter().map(|c| (*c, none)).collect();
                typed(&press(keyboard, ime, &keys, reset))
            };
            assert_eq!(
                typed_keys(&[circumflex, Code::KeyA], None),
                "â",
                "{os:?} ^ a"
            );
            assert_eq!(
                typed_keys(&[circumflex, Code::Space], None),
                "^",
                "{os:?} ^ Space"
            );
            let unmatched = match os {
                // The X11 probe: the press is swallowed.
                KeyboardOs::Linux => "",
                _ => "^q",
            };
            assert_eq!(
                typed_keys(&[circumflex, Code::KeyQ], None),
                unmatched,
                "{os:?} ^ q"
            );
            // winit's macOS reset does nothing; Linux and Windows clear the pending key.
            let after_reset = if os == KeyboardOs::MacOs { "â" } else { "a" };
            assert_eq!(
                typed_keys(&[circumflex, Code::KeyA], Some(0)),
                after_reset,
                "{os:?} reset"
            );
            if os == KeyboardOs::MacOs {
                assert_eq!(
                    typed_keys(&[Code::Backquote, Code::KeyA], None),
                    "<a",
                    "macOS Backquote a"
                );
            }
        }
    }

    #[test]
    fn macos_option_is_reported_as_alt_and_altgr_elsewhere_as_no_modifier() {
        let reported = |os| {
            let events = press(
                Keyboard::new(KeyboardLayout::German, os),
                false,
                &[(Code::KeyQ, Modifiers::ALT_GRAPH)],
                None,
            );
            match &events[0] {
                WindowEvent::ModifiersChanged(modifiers) => modifiers.state(),
                other => panic!("{os:?}: the first event is {other:?}"),
            }
        };
        assert_eq!(reported(KeyboardOs::MacOs), ModifiersState::ALT);
        assert_eq!(reported(KeyboardOs::Linux), ModifiersState::empty());
        assert_eq!(reported(KeyboardOs::Windows), ModifiersState::empty());
    }

    #[test]
    fn a_windows_dead_key_that_does_not_compose_keeps_the_key_as_its_logical_key() {
        let events = press(
            Keyboard::new(KeyboardLayout::German, KeyboardOs::Windows),
            false,
            &[
                (Code::Backquote, Modifiers::empty()),
                (Code::KeyQ, Modifiers::empty()),
            ],
            None,
        );
        let q = key_events(&events)
            .into_iter()
            .find(|event| {
                event.physical_key == winit::keyboard::PhysicalKey::Code(KeyCode::KeyQ)
                    && event.state == winit::event::ElementState::Pressed
            })
            .expect("the q press");
        // winit-win32: WM_CHAR's "^q" is the text; more than one grapheme falls back to the
        // key without the dead key for the logical key.
        assert_eq!(
            (q.logical_key.clone(), q.text.as_deref()),
            (Key::Character("q".into()), Some("^q"))
        );
    }

    #[test]
    fn escape_ends_a_pending_dead_key_on_linux_as_the_x11_probe_shows() {
        let keyboard = Keyboard::new(KeyboardLayout::German, KeyboardOs::Linux);
        let none = Modifiers::empty();
        let events = press(
            keyboard,
            false,
            &[
                (Code::Backquote, none),
                (Code::Escape, none),
                (Code::KeyA, none),
            ],
            None,
        );
        let escape: Vec<_> = key_events(&events)
            .into_iter()
            .filter(|event| {
                event.physical_key == winit::keyboard::PhysicalKey::Code(KeyCode::Escape)
            })
            .map(|event| event.text.as_deref())
            .collect();
        // de.tsv, "CASE de dead Backquote alone" then "RESET Escape": compose takes the press.
        assert_eq!(
            escape,
            [None, Some("\u{1b}")],
            "Escape's press and release text"
        );
        assert_eq!(typed(&events), "a");
    }

    #[test]
    fn escape_ends_a_pending_dead_key_on_macos_and_windows() {
        let none = Modifiers::empty();
        for os in [KeyboardOs::MacOs, KeyboardOs::Windows] {
            let circumflex = if os == KeyboardOs::MacOs {
                Code::IntlBackslash
            } else {
                Code::Backquote
            };
            let events = press(
                Keyboard::new(KeyboardLayout::German, os),
                false,
                &[(circumflex, none), (Code::Escape, none), (Code::KeyA, none)],
                None,
            );
            assert_eq!(typed(&events), "a", "{os:?}");
        }
    }

    #[test]
    fn a_dead_key_reports_its_accent_and_macos_ime_shows_it_as_preedit() {
        let none = Modifiers::empty();
        let dead = |os, code| {
            let events = press(
                Keyboard::new(KeyboardLayout::German, os),
                false,
                &[(code, none)],
                None,
            );
            key_events(&events)[0].logical_key.clone()
        };
        assert_eq!(
            dead(KeyboardOs::Linux, Code::Backquote),
            Key::Dead(Some('^'))
        );
        assert_eq!(
            dead(KeyboardOs::Windows, Code::Backquote),
            Key::Dead(Some('^'))
        );
        assert_eq!(
            dead(KeyboardOs::MacOs, Code::IntlBackslash),
            Key::Dead(Some('^'))
        );

        let mac = Keyboard::new(KeyboardLayout::German, KeyboardOs::MacOs);
        let events = press(
            mac,
            true,
            &[(Code::IntlBackslash, none), (Code::KeyA, none)],
            None,
        );
        let ime: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                WindowEvent::Ime(ime) => Some(ime.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            ime,
            [
                Ime::Preedit("^".into(), Some((0, 1))),
                Ime::Commit("â".into())
            ]
        );
        // The dead press and the composing press send no key-down; the second key's release does.
        let keys = key_events(&events);
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].state, winit::event::ElementState::Released);
    }

    #[test]
    fn control_and_command_follow_each_os() {
        let us = |os| Keyboard::new(KeyboardLayout::Us, os);
        let one = |keyboard, code, modifiers| {
            let events = press(keyboard, false, &[(code, modifiers)], None);
            let event = key_events(&events)[0].clone();
            (
                event.logical_key,
                event.text.map(|t| t.to_string()),
                event.text_with_all_modifiers.map(|t| t.to_string()),
            )
        };
        let ctrl_shift = Modifiers::CONTROL | Modifiers::SHIFT;
        // German Ctrl+Shift+7: the logical key heeds Shift on every OS.
        for os in KeyboardOs::ALL {
            let (key, ..) = one(
                Keyboard::new(KeyboardLayout::German, os),
                Code::Digit7,
                ctrl_shift,
            );
            assert_eq!(key, Key::Character("/".into()), "{os:?}");
        }
        // Ctrl+A: the character, with the control character as the text with all modifiers.
        for os in KeyboardOs::ALL {
            let (key, _, all) = one(us(os), Code::KeyA, Modifiers::CONTROL);
            assert_eq!(key, Key::Character("a".into()), "{os:?}");
            assert_eq!(all.as_deref(), Some("\u{1}"), "{os:?}");
        }
        // macOS: Option types its level, Command does not.
        let mac_de = Keyboard::new(KeyboardLayout::German, KeyboardOs::MacOs);
        assert_eq!(
            one(mac_de, Code::Digit8, Modifiers::ALT).0,
            Key::Character("{".into())
        );
        assert_eq!(
            one(mac_de, Code::Digit8, Modifiers::META | Modifiers::ALT).0,
            Key::Character("8".into())
        );
        // Windows: left Ctrl+Alt is AltGr.
        let win_de = Keyboard::new(KeyboardLayout::German, KeyboardOs::Windows);
        assert_eq!(
            one(win_de, Code::KeyQ, Modifiers::CONTROL | Modifiers::ALT).0,
            Key::Character("@".into())
        );
        // Linux: Ctrl+Alt is not AltGr.
        let linux_de = Keyboard::new(KeyboardLayout::German, KeyboardOs::Linux);
        assert_eq!(
            one(linux_de, Code::KeyQ, Modifiers::CONTROL | Modifiers::ALT).0,
            Key::Character("q".into())
        );
        assert_eq!(
            one(us(KeyboardOs::Linux), Code::Enter, Modifiers::empty()).0,
            Key::Named(NamedKey::Enter)
        );
    }
}
