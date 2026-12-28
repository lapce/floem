//! The keys of an Edit menu for the native dialogs of macOS, whose text fields have them from the
//! app's menu bar alone.

use dispatch2::run_on_main;
use objc2::rc::Retained;
use objc2::runtime::Sel;
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem};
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

struct EditKeys {
    item: Retained<NSMenuItem>,
    /// Whether the app had no menu bar and has the one with these keys alone.
    alone: bool,
}

impl EditKeys {
    fn put_in(mtm: MainThreadMarker) -> Self {
        let app = NSApplication::sharedApplication(mtm);
        let item = edit_item(mtm);
        let bar = app.mainMenu();
        let alone = bar.is_none();
        let bar = bar.unwrap_or_else(|| NSMenu::new(mtm));
        // Ahead of the app's own entries, which act on its windows, and behind the app's menu.
        bar.insertItem_atIndex(&item, bar.numberOfItems().min(1));
        if alone {
            app.setMainMenu(Some(&bar));
        }
        Self { item, alone }
    }
}

impl Drop for EditKeys {
    fn drop(&mut self) {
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

/// A hidden title with the entries under it. AppKit sends each to the field that has the focus.
fn edit_item(mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let entries: [(Sel, &NSString); 6] = [
        (sel!(undo:), ns_string!("z")),
        (sel!(redo:), ns_string!("Z")),
        (sel!(cut:), ns_string!("x")),
        (sel!(copy:), ns_string!("c")),
        (sel!(paste:), ns_string!("v")),
        (sel!(selectAll:), ns_string!("a")),
    ];
    let menu = NSMenu::new(mtm);
    for (action, key) in entries {
        // SAFETY: each action takes the sender alone, as a menu's does.
        let entry = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                ns_string!(""),
                Some(action),
                key,
            )
        };
        menu.addItem(&entry);
    }
    let item = NSMenuItem::new(mtm);
    item.setSubmenu(Some(&menu));
    item.setHidden(true);
    item
}
