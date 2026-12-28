//! The keys of an Edit menu for the native dialogs of macOS, whose text fields have them from the
//! app's menu bar alone.

use dispatch2::run_on_main;
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem};
use objc2_foundation::{NSString, ns_string};

/// Runs `dialog`, which blocks until it is closed, on the main thread, with the edit keys in the
/// menu bar meanwhile. No window of the app gets a key while such a dialog is open, and the keys
/// are out before one does again.
pub(crate) fn with_edit_keys<T: Send>(dialog: impl FnOnce() -> T + Send) -> T {
    run_on_main(|mtm| {
        let _keys = EditKeys::put_in(mtm);
        dialog()
    })
}

/// The actions that AppKit sends to the field with the focus, and their keys, with Command. A
/// capital is with Shift.
fn entries() -> [(Sel, &'static str); 6] {
    [
        (sel!(undo:), "z"),
        (sel!(redo:), "Z"),
        (sel!(cut:), "x"),
        (sel!(copy:), "c"),
        (sel!(paste:), "v"),
        (sel!(selectAll:), "a"),
    ]
}

struct EditKeys {
    item: Retained<NSMenuItem>,
    /// Whether the app had no menu bar and has the one with these keys alone.
    alone: bool,
    /// The app's own entries with these keys, which are off meanwhile.
    off: Vec<(Retained<NSMenuItem>, Retained<NSString>)>,
}

impl EditKeys {
    fn put_in(mtm: MainThreadMarker) -> Self {
        let app = NSApplication::sharedApplication(mtm);
        let item = edit_item(mtm);
        let bar = app.mainMenu();
        let alone = bar.is_none();
        let bar = bar.unwrap_or_else(|| NSMenu::new(mtm));
        // An entry of the app's takes its key also where it cannot run, as under a dialog.
        let mut off = Vec::new();
        take_edit_keys(&bar, &mut off);
        // The first of the bar is the app's menu.
        bar.insertItem_atIndex(&item, bar.numberOfItems().min(1));
        if alone {
            app.setMainMenu(Some(&bar));
        }
        Self { item, alone, off }
    }
}

impl Drop for EditKeys {
    fn drop(&mut self) {
        for (entry, key) in &self.off {
            // Not if the app has given it another key meanwhile.
            if entry.keyEquivalent().is_empty() {
                entry.setKeyEquivalent(key);
            }
        }
        // SAFETY: the menu is asked for on the main thread, and not kept.
        let bar = unsafe { self.item.menu() };
        let Some(bar) = bar else { return };
        bar.removeItem(&self.item);
        let app = NSApplication::sharedApplication(self.item.mtm());
        if self.alone && app.mainMenu().is_some_and(|now| now == bar) {
            app.setMainMenu(None);
        }
    }
}

/// Takes the edit keys from the entries of `menu` and of the menus in it, and adds each to `taken`
/// with the key it had.
fn take_edit_keys(menu: &NSMenu, taken: &mut Vec<(Retained<NSMenuItem>, Retained<NSString>)>) {
    for entry in menu.itemArray() {
        if let Some(menu) = entry.submenu() {
            take_edit_keys(&menu, taken);
        }
        let key = entry.keyEquivalent();
        let mut name = key.to_string();
        let mut modifiers = entry.keyEquivalentModifierMask();
        if modifiers.contains(NSEventModifierFlags::Shift) {
            name = name.to_uppercase();
            modifiers.remove(NSEventModifierFlags::Shift);
        }
        let is_edit_key = entries().iter().any(|(_, key)| *key == name);
        if modifiers == NSEventModifierFlags::Command && is_edit_key {
            entry.setKeyEquivalent(ns_string!(""));
            taken.push((entry, key));
        }
    }
}

/// A hidden title with the entries under it.
fn edit_item(mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let menu = NSMenu::new(mtm);
    for (action, key) in entries() {
        // SAFETY: each action takes the sender alone, as a menu's does.
        let entry = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                ns_string!(""),
                Some(action),
                &NSString::from_str(key),
            )
        };
        menu.addItem(&entry);
    }
    let item = NSMenuItem::new(mtm);
    item.setSubmenu(Some(&menu));
    item.setHidden(true);
    item
}
