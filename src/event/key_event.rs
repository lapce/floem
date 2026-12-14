//! floem's key event: ui-events' keyboard event plus the key without modifiers.

use std::ops::Deref;

use ui_events::keyboard::{Code, Key, KeyState, KeyboardEvent, Location, Modifiers};

/// A key press or release.
///
/// Derefs to [`KeyboardEvent`], so `e.key`, `e.modifiers` and `e.state` read as before.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyEvent {
    /// The keyboard event.
    pub event: KeyboardEvent,
    /// The logical key with no modifiers applied: Shift, AltGr, Caps Lock and the others are
    /// ignored, so Ctrl+Shift+2 on a layout where Shift+2 types "@" has "2" here. Never
    /// [`NamedKey::Dead`](ui_events::keyboard::NamedKey::Dead). Equal to `key` where the
    /// platform does not report it (web, Android, iOS). Match keybindings on this.
    pub key_without_modifiers: Key,
}

impl Deref for KeyEvent {
    type Target = KeyboardEvent;

    fn deref(&self) -> &KeyboardEvent {
        &self.event
    }
}

impl KeyEvent {
    /// A standard-location, non-repeating key event whose key without modifiers is `key`, as
    /// the headless harness and the automation handle send.
    pub(crate) fn synthetic(state: KeyState, key: Key, code: Code, modifiers: Modifiers) -> Self {
        Self {
            event: KeyboardEvent {
                state,
                key: key.clone(),
                code,
                location: Location::Standard,
                modifiers,
                repeat: false,
                is_composing: false,
            },
            key_without_modifiers: key,
        }
    }
}

impl From<KeyboardEvent> for KeyEvent {
    /// A key event whose key without modifiers is its key, for synthetic events and tests.
    fn from(event: KeyboardEvent) -> Self {
        let key_without_modifiers = event.key.clone();
        Self {
            event,
            key_without_modifiers,
        }
    }
}

#[cfg(test)]
mod tests {
    use ui_events::keyboard::{Key, KeyboardEvent, Modifiers};

    use super::KeyEvent;

    #[test]
    fn a_key_event_from_a_keyboard_event_has_its_key_without_modifiers() {
        let event = KeyboardEvent {
            key: Key::Character("@".into()),
            modifiers: Modifiers::SHIFT,
            ..Default::default()
        };
        let key_event = KeyEvent::from(event.clone());
        assert_eq!(key_event.key_without_modifiers, Key::Character("@".into()));
        assert_eq!(key_event.event, event);
    }
}
