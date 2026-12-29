//! What each key does in a text field, on each system.

use std::ops::Range;

use ui_events::keyboard::{Code, Key, KeyboardEvent, Modifiers, NamedKey};

use super::field::Motion;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum System {
    Mac,
    Windows,
    Linux,
}

impl System {
    pub const HERE: Self = if cfg!(target_os = "macos") {
        Self::Mac
    } else if cfg!(target_os = "windows") {
        Self::Windows
    } else {
        Self::Linux
    };
}

/// What a key, or a handle of the field, asks of a field.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum KeyCommand {
    Go {
        motion: Motion,
        select: bool,
    },
    Delete(Motion),
    Type(String),
    /// Asked by a handle alone.
    Select(Range<usize>),
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

/// What `event` asks of a field, or `None` for a key that is not the field's. Enter, Escape and
/// Tab are the view's. `page` is the height that Page Up and Page Down go by, and `None` in a
/// field of one line, which has no up and down.
pub(crate) fn command(
    system: System,
    event: &KeyboardEvent,
    page: Option<f64>,
) -> Option<KeyCommand> {
    let mac = system == System::Mac;
    let select = event.modifiers.contains(Modifiers::SHIFT);
    // The locks change no key here.
    let held = event.modifiers & (Modifiers::CONTROL | Modifiers::ALT | Modifiers::META);
    let none = held.is_empty();
    // What goes by words, and what the system's shortcuts are held with.
    let word = held
        == if mac {
            Modifiers::ALT
        } else {
            Modifiers::CONTROL
        };
    let shortcut = held
        == if mac {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        };
    let up_and_down = |motion| page.is_some().then_some(motion);

    let go = |motion| Some(KeyCommand::Go { motion, select });
    match &event.key {
        Key::Named(key) => match key {
            NamedKey::ArrowLeft if none => go(Motion::Left),
            NamedKey::ArrowRight if none => go(Motion::Right),
            NamedKey::ArrowLeft if word => go(Motion::WordLeft),
            NamedKey::ArrowRight if word => go(Motion::WordRight),
            NamedKey::ArrowLeft if mac && shortcut => go(Motion::RowStart),
            NamedKey::ArrowRight if mac && shortcut => go(Motion::RowEnd),
            NamedKey::ArrowUp if none => go(up_and_down(Motion::Up)?),
            NamedKey::ArrowDown if none => go(up_and_down(Motion::Down)?),
            NamedKey::ArrowUp if mac && shortcut => go(up_and_down(Motion::TextStart)?),
            NamedKey::ArrowDown if mac && shortcut => go(up_and_down(Motion::TextEnd)?),
            NamedKey::PageUp if none => go(Motion::PageUp(page?)),
            NamedKey::PageDown if none => go(Motion::PageDown(page?)),
            NamedKey::Home if none => go(Motion::RowStart),
            NamedKey::End if none => go(Motion::RowEnd),
            NamedKey::Home if shortcut => go(Motion::TextStart),
            NamedKey::End if shortcut => go(Motion::TextEnd),
            NamedKey::Backspace if none => Some(KeyCommand::Delete(Motion::Left)),
            NamedKey::Backspace if word => Some(KeyCommand::Delete(Motion::WordLeft)),
            NamedKey::Backspace if mac && shortcut => Some(KeyCommand::Delete(Motion::RowStart)),
            NamedKey::Delete if none && select && !mac => Some(KeyCommand::Cut),
            NamedKey::Delete if none => Some(KeyCommand::Delete(Motion::Right)),
            NamedKey::Delete if word => Some(KeyCommand::Delete(Motion::WordRight)),
            NamedKey::Insert if none && select && !mac => Some(KeyCommand::Paste),
            NamedKey::Insert if shortcut && !select && !mac => Some(KeyCommand::Copy),
            _ => None,
        },
        Key::Character(typed) => {
            // Option gives a Mac's keys their other letters.
            if none || (mac && held == Modifiers::ALT) {
                return Some(KeyCommand::Type(typed.clone()));
            }
            let letter = letter_of(event)?;
            if shortcut {
                return match letter {
                    'a' if !select => Some(KeyCommand::SelectAll),
                    'c' if !select => Some(KeyCommand::Copy),
                    'x' if !select => Some(KeyCommand::Cut),
                    'v' if !select => Some(KeyCommand::Paste),
                    'z' if select => Some(KeyCommand::Redo),
                    'z' => Some(KeyCommand::Undo),
                    'y' if !select && !mac => Some(KeyCommand::Redo),
                    _ => None,
                };
            }
            if mac && held == Modifiers::CONTROL {
                return match letter {
                    'a' => go(Motion::LineStart),
                    'e' => go(Motion::LineEnd),
                    'b' => go(Motion::Left),
                    'f' => go(Motion::Right),
                    'p' => go(up_and_down(Motion::Up)?),
                    'n' => go(up_and_down(Motion::Down)?),
                    'h' if !select => Some(KeyCommand::Delete(Motion::Left)),
                    'd' if !select => Some(KeyCommand::Delete(Motion::Right)),
                    'k' if !select => Some(KeyCommand::Delete(Motion::LineEnd)),
                    _ => None,
                };
            }
            None
        }
    }
}

/// The Latin letter of a shortcut: the one the key gives, and on a keyboard of another script
/// the one that is in its place.
fn letter_of(event: &KeyboardEvent) -> Option<char> {
    if let Key::Character(typed) = &event.key
        && let Some(letter) = typed.chars().next()
        && letter.is_ascii()
    {
        return Some(letter.to_ascii_lowercase());
    }
    let letter = match event.code {
        Code::KeyA => 'a',
        Code::KeyB => 'b',
        Code::KeyC => 'c',
        Code::KeyD => 'd',
        Code::KeyE => 'e',
        Code::KeyF => 'f',
        Code::KeyH => 'h',
        Code::KeyK => 'k',
        Code::KeyN => 'n',
        Code::KeyP => 'p',
        Code::KeyV => 'v',
        Code::KeyX => 'x',
        Code::KeyY => 'y',
        Code::KeyZ => 'z',
        _ => return None,
    };
    Some(letter)
}

#[cfg(test)]
mod tests {
    use super::System::{Linux, Mac, Windows};
    use super::*;

    const PAGE: f64 = 100.0;

    fn asks(system: System, modifiers: Modifiers, key: Key, code: Code) -> Option<KeyCommand> {
        let event = KeyboardEvent {
            key,
            code,
            modifiers,
            ..Default::default()
        };
        command(system, &event, Some(PAGE))
    }

    fn letter(system: System, modifiers: Modifiers, letter: &str) -> Option<KeyCommand> {
        asks(
            system,
            modifiers,
            Key::Character(letter.into()),
            Code::Unidentified,
        )
    }

    fn named(system: System, modifiers: Modifiers, key: NamedKey) -> Option<KeyCommand> {
        asks(system, modifiers, Key::Named(key), Code::Unidentified)
    }

    fn go(motion: Motion) -> Option<KeyCommand> {
        Some(KeyCommand::Go {
            motion,
            select: false,
        })
    }

    #[test]
    fn each_system_has_its_keys_for_words_rows_and_the_whole_text() {
        use NamedKey::*;
        const CONTROL: Modifiers = Modifiers::CONTROL;
        const ALT: Modifiers = Modifiers::ALT;
        const META: Modifiers = Modifiers::META;
        for system in [Linux, Windows] {
            for (modifiers, key, motion) in [
                (CONTROL, ArrowLeft, Motion::WordLeft),
                (CONTROL, ArrowRight, Motion::WordRight),
                (CONTROL, Home, Motion::TextStart),
                (CONTROL, End, Motion::TextEnd),
            ] {
                assert_eq!(
                    named(system, modifiers, key),
                    go(motion),
                    "{system:?} {key:?}"
                );
            }
            for (modifiers, key) in [
                (ALT, ArrowLeft),
                (META, ArrowLeft),
                (CONTROL, ArrowUp),
                (CONTROL, PageUp),
                (CONTROL, PageDown),
                (CONTROL | ALT, ArrowRight),
                (ALT, Backspace),
                (META, Backspace),
            ] {
                assert_eq!(named(system, modifiers, key), None, "{system:?} {key:?}");
            }
        }
        for (modifiers, key, motion) in [
            (ALT, ArrowLeft, Motion::WordLeft),
            (ALT, ArrowRight, Motion::WordRight),
            (META, ArrowLeft, Motion::RowStart),
            (META, ArrowRight, Motion::RowEnd),
            (META, ArrowUp, Motion::TextStart),
            (META, ArrowDown, Motion::TextEnd),
        ] {
            assert_eq!(named(Mac, modifiers, key), go(motion), "{key:?}");
        }
        for (modifiers, key) in [
            (CONTROL, ArrowLeft),
            (CONTROL, PageUp),
            (META, PageUp),
            (META, PageDown),
        ] {
            assert_eq!(named(Mac, modifiers, key), None, "{key:?}");
        }
        for system in [Linux, Windows, Mac] {
            let none = Modifiers::empty();
            for (key, motion) in [
                (ArrowLeft, Motion::Left),
                (ArrowRight, Motion::Right),
                (ArrowUp, Motion::Up),
                (ArrowDown, Motion::Down),
                (Home, Motion::RowStart),
                (End, Motion::RowEnd),
                (PageUp, Motion::PageUp(PAGE)),
                (PageDown, Motion::PageDown(PAGE)),
            ] {
                assert_eq!(named(system, none, key), go(motion), "{system:?} {key:?}");
                let selecting = named(system, Modifiers::SHIFT, key);
                let expected = Some(KeyCommand::Go {
                    motion,
                    select: true,
                });
                assert_eq!(selecting, expected, "{system:?} {key:?}");
            }
        }
    }

    #[test]
    fn each_system_has_its_shortcuts() {
        for (system, held) in [
            (Linux, Modifiers::CONTROL),
            (Windows, Modifiers::CONTROL),
            (Mac, Modifiers::META),
        ] {
            for (key, asked) in [
                ("a", KeyCommand::SelectAll),
                ("c", KeyCommand::Copy),
                ("x", KeyCommand::Cut),
                ("v", KeyCommand::Paste),
                ("z", KeyCommand::Undo),
            ] {
                assert_eq!(letter(system, held, key), Some(asked), "{system:?} {key}");
            }
            // With Shift the key gives a capital.
            let redo = letter(system, held | Modifiers::SHIFT, "Z");
            assert_eq!(redo, Some(KeyCommand::Redo), "{system:?}");
            for key in ["A", "C", "X", "V", "Y"] {
                let asked = letter(system, held | Modifiers::SHIFT, key);
                assert_eq!(asked, None, "{system:?} {key}");
            }
            assert_eq!(letter(system, held, "n"), None, "{system:?}: the app's");
            assert_eq!(
                letter(system, held | Modifiers::ALT, "c"),
                None,
                "{system:?}"
            );
        }
        assert_eq!(
            letter(Linux, Modifiers::CONTROL, "y"),
            Some(KeyCommand::Redo)
        );
        assert_eq!(letter(Mac, Modifiers::META, "y"), None);
        assert_eq!(letter(Linux, Modifiers::META, "c"), None);
        assert_eq!(letter(Mac, Modifiers::CONTROL, "c"), None);
    }

    #[test]
    fn a_shortcut_on_a_keyboard_of_another_script_is_by_the_keys_place() {
        let cyrillic = Key::Character("\u{441}".into());
        let asked = asks(Linux, Modifiers::CONTROL, cyrillic, Code::KeyC);
        assert_eq!(asked, Some(KeyCommand::Copy));
        for (code, letter) in [
            (Code::KeyA, 'a'),
            (Code::KeyB, 'b'),
            (Code::KeyC, 'c'),
            (Code::KeyD, 'd'),
            (Code::KeyE, 'e'),
            (Code::KeyF, 'f'),
            (Code::KeyH, 'h'),
            (Code::KeyK, 'k'),
            (Code::KeyN, 'n'),
            (Code::KeyP, 'p'),
            (Code::KeyV, 'v'),
            (Code::KeyX, 'x'),
            (Code::KeyY, 'y'),
            (Code::KeyZ, 'z'),
        ] {
            let event = KeyboardEvent {
                key: Key::Character("\u{441}".into()),
                code,
                ..Default::default()
            };
            assert_eq!(letter_of(&event), Some(letter));
        }
        // On a Dvorak keyboard the letter counts and not the place.
        let dvorak = asks(
            Linux,
            Modifiers::CONTROL,
            Key::Character("j".into()),
            Code::KeyC,
        );
        assert_eq!(dvorak, None);
    }

    #[test]
    fn option_with_a_letter_types_on_a_mac_alone() {
        let typed = |system, modifiers, text| letter(system, modifiers, text);
        let types = |text: &str| Some(KeyCommand::Type(text.into()));
        assert_eq!(typed(Mac, Modifiers::ALT, "\u{df}"), types("\u{df}"));
        let both = Modifiers::ALT | Modifiers::SHIFT;
        assert_eq!(typed(Mac, both, "\u{cd}"), types("\u{cd}"));
        assert_eq!(typed(Linux, Modifiers::ALT, "s"), None);
        assert_eq!(typed(Windows, Modifiers::ALT, "s"), None);
        for system in [Mac, Linux, Windows] {
            assert_eq!(typed(system, Modifiers::empty(), " "), types(" "));
            assert_eq!(typed(system, Modifiers::SHIFT, "A"), types("A"));
            assert_eq!(typed(system, Modifiers::CAPS_LOCK, "A"), types("A"));
            assert_eq!(typed(system, Modifiers::CONTROL, " "), None);
        }
    }

    #[test]
    fn emacs_keys_are_a_macs() {
        for (key, asked) in [
            ("a", go(Motion::LineStart)),
            ("e", go(Motion::LineEnd)),
            ("b", go(Motion::Left)),
            ("f", go(Motion::Right)),
            ("p", go(Motion::Up)),
            ("n", go(Motion::Down)),
            ("h", Some(KeyCommand::Delete(Motion::Left))),
            ("d", Some(KeyCommand::Delete(Motion::Right))),
            ("k", Some(KeyCommand::Delete(Motion::LineEnd))),
        ] {
            assert_eq!(letter(Mac, Modifiers::CONTROL, key), asked, "{key}");
            if key != "a" {
                assert_eq!(letter(Linux, Modifiers::CONTROL, key), None, "{key}");
            }
            let selecting = match asked {
                Some(KeyCommand::Go { motion, .. }) => Some(KeyCommand::Go {
                    motion,
                    select: true,
                }),
                _ => None,
            };
            let held = Modifiers::CONTROL | Modifiers::SHIFT;
            let capital = key.to_uppercase();
            assert_eq!(letter(Mac, held, &capital), selecting, "{capital}");
        }
    }

    #[test]
    fn deleting_keys() {
        use NamedKey::{Backspace, Delete, Insert};
        let delete = |motion| Some(KeyCommand::Delete(motion));
        for (system, word) in [
            (Linux, Modifiers::CONTROL),
            (Windows, Modifiers::CONTROL),
            (Mac, Modifiers::ALT),
        ] {
            assert_eq!(
                named(system, Modifiers::empty(), Backspace),
                delete(Motion::Left)
            );
            assert_eq!(
                named(system, Modifiers::SHIFT, Backspace),
                delete(Motion::Left)
            );
            assert_eq!(named(system, word, Backspace), delete(Motion::WordLeft));
            assert_eq!(
                named(system, Modifiers::empty(), Delete),
                delete(Motion::Right)
            );
            assert_eq!(named(system, word, Delete), delete(Motion::WordRight));
        }
        assert_eq!(
            named(Mac, Modifiers::META, Backspace),
            delete(Motion::RowStart)
        );
        let cut = named(Windows, Modifiers::SHIFT, Delete);
        assert_eq!(cut, Some(KeyCommand::Cut));
        let paste = named(Linux, Modifiers::SHIFT, Insert);
        assert_eq!(paste, Some(KeyCommand::Paste));
        assert_eq!(named(Mac, Modifiers::SHIFT, Insert), None);
        for system in [Linux, Windows] {
            let copy = named(system, Modifiers::CONTROL, Insert);
            assert_eq!(copy, Some(KeyCommand::Copy));
        }
        assert_eq!(named(Mac, Modifiers::SHIFT, Delete), delete(Motion::Right));
    }

    #[test]
    fn a_field_of_one_line_has_no_up_and_down() {
        for system in [Linux, Windows, Mac] {
            for key in [
                NamedKey::ArrowUp,
                NamedKey::ArrowDown,
                NamedKey::PageUp,
                NamedKey::PageDown,
            ] {
                let event = KeyboardEvent {
                    key: Key::Named(key),
                    ..Default::default()
                };
                assert_eq!(command(system, &event, None), None, "{system:?} {key:?}");
            }
        }
        for (modifiers, key) in [
            (Modifiers::META, Key::Named(NamedKey::ArrowUp)),
            (Modifiers::META, Key::Named(NamedKey::ArrowDown)),
            (Modifiers::CONTROL, Key::Character("p".into())),
            (Modifiers::CONTROL, Key::Character("n".into())),
        ] {
            let event = KeyboardEvent {
                key,
                modifiers,
                ..Default::default()
            };
            assert_eq!(command(Mac, &event, None), None, "{:?}", event.key);
        }
    }
}
