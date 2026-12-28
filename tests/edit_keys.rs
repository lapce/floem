//! What the menu bar of macOS holds while a native dialog is open. It has a `main` of its own
//! because AppKit needs the main thread, where libtest runs no test. No window is shown.

#[cfg(target_os = "macos")]
#[path = "../src/platform/edit_keys.rs"]
mod edit_keys;

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    macos::main();
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem};
    use objc2_foundation::NSString;

    use crate::edit_keys::with_edit_keys;

    type Test = fn(MainThreadMarker);

    const TESTS: [(&str, Test); 4] = [
        ("the_edit_keys_are_there_for_the_dialog_alone", in_a_bar),
        ("the_edit_keys_need_no_bar", without_a_bar),
        ("the_apps_own_edit_keys_are_off_meanwhile", own_keys),
        ("a_bar_set_meanwhile_stays", another_bar),
    ];

    pub(super) fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let has = |flag: &str| args.iter().any(|arg| arg == flag);
        if has("--ignored") {
            return;
        }
        let all = !TESTS.iter().any(|(name, _)| has(name));
        for (name, run) in TESTS {
            if !all && !has(name) {
                continue;
            }
            if has("--list") {
                println!("{name}: test");
            } else {
                run(MainThreadMarker::new().unwrap());
                println!("test {name} ... ok");
            }
        }
    }

    fn bar(mtm: MainThreadMarker) -> Option<Retained<NSMenu>> {
        NSApplication::sharedApplication(mtm).mainMenu()
    }

    fn set_bar(mtm: MainThreadMarker, titles: &[&str]) {
        let menu = NSMenu::new(mtm);
        for title in titles {
            let item = NSMenuItem::new(mtm);
            item.setTitle(&NSString::from_str(title));
            menu.addItem(&item);
        }
        NSApplication::sharedApplication(mtm).setMainMenu(Some(&menu));
    }

    /// The titles in the bar that show.
    fn titles(mtm: MainThreadMarker) -> Vec<String> {
        let items = bar(mtm).unwrap().itemArray();
        let shown = items.iter().filter(|item| !item.isHidden());
        shown.map(|item| item.title().to_string()).collect()
    }

    /// The actions and keys under the hidden titles of the bar.
    fn hidden(mtm: MainThreadMarker) -> Vec<(String, String)> {
        let items = bar(mtm).unwrap().itemArray();
        let hidden = items.iter().filter(|item| item.isHidden());
        let entries = hidden.flat_map(|item| item.submenu().unwrap().itemArray().to_vec());
        let entries = entries.map(|entry| {
            let action = entry.action().unwrap().name().to_str().unwrap().to_string();
            (action, entry.keyEquivalent().to_string())
        });
        entries.collect()
    }

    fn edit_keys() -> Vec<(String, String)> {
        [
            ("undo:", "z"),
            ("redo:", "Z"),
            ("cut:", "x"),
            ("copy:", "c"),
            ("paste:", "v"),
            ("selectAll:", "a"),
        ]
        .map(|(action, key)| (action.to_string(), key.to_string()))
        .to_vec()
    }

    /// What `look` finds as a dialog would run.
    fn in_a_dialog<T: Send>(look: impl FnOnce(MainThreadMarker) -> T + Send) -> T {
        with_edit_keys(|| look(MainThreadMarker::new().unwrap()))
    }

    fn in_a_bar(mtm: MainThreadMarker) {
        set_bar(mtm, &["App", "File"]);
        for _ in 0..2 {
            let found = in_a_dialog(|mtm| (titles(mtm), hidden(mtm)));
            assert_eq!(found, (vec!["App".into(), "File".into()], edit_keys()));
            assert_eq!(bar(mtm).unwrap().numberOfItems(), 2);
            assert_eq!(titles(mtm), ["App", "File"]);
        }
    }

    fn without_a_bar(mtm: MainThreadMarker) {
        NSApplication::sharedApplication(mtm).setMainMenu(None);
        assert_eq!(in_a_dialog(hidden), edit_keys());
        assert!(bar(mtm).is_none());
    }

    /// An app's entries under a title in its bar, and one under a title in that.
    fn own_keys(mtm: MainThreadMarker) {
        const COMMAND: NSEventModifierFlags = NSEventModifierFlags::Command;
        const SHIFT: NSEventModifierFlags = NSEventModifierFlags::Shift;
        const OPTION: NSEventModifierFlags = NSEventModifierFlags::Option;
        set_bar(mtm, &["App", "Edit"]);
        let menu = NSMenu::new(mtm);
        let inner = NSMenu::new(mtm);
        let entry = |menu: &NSMenu, key: &str, modifiers| {
            let entry = NSMenuItem::new(mtm);
            entry.setKeyEquivalent(&NSString::from_str(key));
            entry.setKeyEquivalentModifierMask(modifiers);
            menu.addItem(&entry);
            entry
        };
        let entries = [
            (entry(&menu, "c", COMMAND), true),
            (entry(&menu, "v", COMMAND | OPTION), false),
            (entry(&menu, "z", COMMAND | SHIFT), true),
            (entry(&menu, "Z", COMMAND), true),
            (entry(&menu, "C", COMMAND), false),
            (entry(&menu, "k", COMMAND), false),
            (entry(&menu, "a", OPTION), false),
            (entry(&inner, "v", COMMAND), true),
        ];
        let title = NSMenuItem::new(mtm);
        title.setSubmenu(Some(&inner));
        menu.addItem(&title);
        bar(mtm)
            .unwrap()
            .itemArray()
            .objectAtIndex(1)
            .setSubmenu(Some(&menu));
        let keys = || {
            let keys = entries.iter().map(|(entry, _)| {
                (
                    entry.keyEquivalent().to_string(),
                    entry.keyEquivalentModifierMask(),
                )
            });
            keys.collect::<Vec<_>>()
        };
        let before = keys();
        let keys_in_it = std::sync::Mutex::new(Vec::new());
        in_a_dialog(|mtm| {
            let bar = bar(mtm).unwrap().itemArray();
            let menu = bar.iter().find(|item| item.title().to_string() == "Edit");
            let mut found = Vec::new();
            let entries = menu.unwrap().submenu().unwrap().itemArray();
            for entry in entries.iter() {
                match entry.submenu() {
                    None => found.push(entry.keyEquivalent().to_string()),
                    Some(inner) => {
                        let inner = inner.itemArray();
                        found.extend(inner.iter().map(|e| e.keyEquivalent().to_string()));
                    }
                }
            }
            *keys_in_it.lock().unwrap() = found;
        });
        let expected = entries
            .iter()
            .zip(&before)
            .map(|((_, is_off), (key, _))| match is_off {
                true => String::new(),
                false => key.clone(),
            });
        assert_eq!(*keys_in_it.lock().unwrap(), expected.collect::<Vec<_>>());
        assert_eq!(keys(), before);
    }

    fn another_bar(mtm: MainThreadMarker) {
        for first in [Some("App"), None] {
            match first {
                Some(title) => set_bar(mtm, &[title]),
                None => NSApplication::sharedApplication(mtm).setMainMenu(None),
            }
            in_a_dialog(|mtm| set_bar(mtm, &["Other"]));
            assert_eq!(titles(mtm), ["Other"]);
            assert_eq!(bar(mtm).unwrap().numberOfItems(), 1);
        }
    }
}
