//! Whose menu the menu bar of macOS shows as windows open and close, read from AppKit in a running
//! app. It has a `main` of its own because AppKit needs the main thread, where libtest runs no
//! test. It shows windows, so it runs only when asked to:
//!
//! ```text
//! FLOEM_TEST_BACKEND=window cargo nextest run -p floem --test menu_bar
//! ```

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    const TESTS: [(&str, fn()); 2] = [
        (
            "the_menu_bar_shows_the_apps_menu_while_no_window_has_one",
            macos::the_apps_menu,
        ),
        (
            "the_menu_bar_keeps_quit_after_the_last_window_of_an_app_without_a_menu",
            macos::the_bare_menu,
        ),
    ];
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    let ignored = !std::env::var("FLOEM_TEST_BACKEND").is_ok_and(|backend| backend == "window");
    if has("--ignored") && !ignored {
        return;
    }
    let named = |name: &str| args.iter().any(|arg| arg == name);
    let asked = |name: &str| named(name) || TESTS.iter().all(|(other, _)| !named(other));
    let tests: Vec<_> = TESTS.into_iter().filter(|(name, _)| asked(name)).collect();
    let alone = tests.len() == 1;
    let mut failed = false;
    for (name, run) in tests {
        if has("--list") {
            println!("{name}: test");
        } else if ignored {
            println!("test {name} ... ignored, needs FLOEM_TEST_BACKEND=window");
        } else if alone {
            run();
            println!("test {name} ... ok");
        } else {
            // An app takes the whole process.
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            failed |= !child.args(["--exact", name]).status().unwrap().success();
        }
    }
    assert!(!failed, "a test failed");
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use floem::menu::PredefinedMenuItem;
    use floem::prelude::*;
    use floem::window::{Window, WindowConfig};
    use floem::{Application, Menu, Timer};
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSMenu};

    /// The titles in the menu bar, without the first, which shows the app's name.
    fn bar() -> Vec<String> {
        let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
        app.mainMenu().map_or_else(Vec::new, |menu| titles(&menu))[1..].to_vec()
    }

    fn titles(menu: &NSMenu) -> Vec<String> {
        let items = menu.itemArray();
        items.iter().map(|item| item.title().to_string()).collect()
    }

    fn submenu(at: isize) -> objc2::rc::Retained<NSMenu> {
        let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
        let menu = app.mainMenu().expect("a menu bar");
        let item = menu.itemAtIndex(at).expect("the title");
        item.submenu().expect("the menu under it")
    }

    fn menu(title: &str, item: &str, action: impl Fn() + 'static) -> Menu {
        Menu::new()
            .submenu("", |menu| menu.predefined(&PredefinedMenuItem::quit(None)))
            .submenu(title, |menu| menu.item(item, |item| item.action(action)))
    }

    thread_local! {
        static LAST: RefCell<Option<Window>> = const { RefCell::new(None) };
    }

    fn open() {
        let config = WindowConfig::default().size((200.0, 100.0));
        Window::open(
            |window| {
                LAST.set(Some(window));
                Empty::new().window_menu(|| menu("Own", "Nothing", || {}))
            },
            config,
        );
    }

    fn close_last() {
        LAST.take().expect("a window").close();
    }

    type Step = (&'static str, fn(), fn() -> bool);

    /// Does each of `steps` once what the one before waits for is there, then quits.
    fn run(steps: Vec<Step>) {
        let done = Rc::new(RefCell::new(Vec::new()));
        let app = Application::new();
        next(steps.into_iter(), done.clone());
        app.run();
        assert_eq!(done.borrow().last(), Some(&"end"));
    }

    fn next(mut steps: std::vec::IntoIter<Step>, done: Rc<RefCell<Vec<&'static str>>>) {
        Timer::after(Duration::from_millis(50), move || {
            let Some((name, act, there)) = steps.next() else {
                done.borrow_mut().push("end");
                return Application::quit();
            };
            act();
            wait(name, there, Instant::now(), steps, done);
        });
    }

    fn wait(
        name: &'static str,
        there: fn() -> bool,
        since: Instant,
        steps: std::vec::IntoIter<Step>,
        done: Rc<RefCell<Vec<&'static str>>>,
    ) {
        Timer::after(Duration::from_millis(50), move || {
            if there() {
                return next(steps, done);
            }
            if since.elapsed() > Duration::from_secs(5) {
                // A panic does not get through AppKit's callbacks.
                eprintln!("{name}: the menu bar has {:?}", bar());
                std::process::exit(1);
            }
            wait(name, there, since, steps, done);
        });
    }

    pub(super) fn the_apps_menu() {
        Application::set_menu(menu("File", "New Window", open));
        run(vec![
            ("set before the app is made", || {}, || bar() == ["File"]),
            (
                "New Window",
                || submenu(1).performActionForItemAtIndex(0),
                || bar() == ["Own"],
            ),
            (
                "another menu set behind the window's",
                || Application::set_menu(menu("Edit", "New Window", open)),
                || bar() == ["Own"],
            ),
            ("closed", close_last, || bar() == ["Edit"]),
            (
                "a third menu set while it shows",
                || Application::set_menu(menu("View", "New Window", open)),
                || bar() == ["View"],
            ),
            (
                "New Window again",
                || submenu(1).performActionForItemAtIndex(0),
                || bar() == ["Own"],
            ),
        ]);
    }

    pub(super) fn the_bare_menu() {
        run(vec![
            ("a window", open, || bar() == ["Own"]),
            ("closed", close_last, || bar().is_empty()),
            (
                "what is left",
                || {},
                || {
                    let titles = titles(&submenu(0));
                    titles.len() == 5
                        && titles[0].starts_with("Hide ")
                        && titles[4].starts_with("Quit ")
                },
            ),
        ]);
    }
}
