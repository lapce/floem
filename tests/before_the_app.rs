//! What is asked of the app before it is made comes through once it runs, in an app on the
//! platform's event loop. It has a `main` of its own because an event loop needs the main thread,
//! where libtest runs no test. It shows windows, so it runs only when asked to:
//!
//! ```text
//! FLOEM_TEST_BACKEND=window cargo nextest run -p floem --test before_the_app
//! ```

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use floem::prelude::*;
use floem::window::{Theme, Window, WindowConfig};
use floem::{Application, Timer};

const NAME: &str = "a_theme_a_window_and_a_timer_asked_for_before_the_app_come_through";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    let ignored = !std::env::var("FLOEM_TEST_BACKEND").is_ok_and(|backend| backend == "window");
    if has("--ignored") && !ignored {
        return;
    }
    if has("--list") {
        println!("{NAME}: test");
    } else if ignored {
        println!("test {NAME} ... ignored, needs FLOEM_TEST_BACKEND=window");
    } else {
        end_if_it_stands_still();
        a_theme_a_window_and_a_timer();
        println!("test {NAME} ... ok");
    }
}

fn end_if_it_stands_still() {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(20));
        eprintln!("{NAME}: the app stands still");
        std::process::exit(1);
    });
}

fn config() -> WindowConfig {
    WindowConfig::default().size((200.0, 100.0))
}

fn a_theme_a_window_and_a_timer() {
    // Two themes, since one of them is the platform's.
    for theme in [Theme::Light, Theme::Dark] {
        Application::set_global_theme(theme);
    }
    let windows = Rc::new(RefCell::new(Vec::new()));
    let hold = windows.clone();
    Window::open(
        move |window| {
            hold.borrow_mut().push(window);
            Empty::new()
        },
        config(),
    );
    let ran = Rc::new(Cell::new(false));
    let run = ran.clone();
    let first = windows.clone();
    Timer::after(Duration::from_millis(300), move || {
        let themes: Vec<_> = first.borrow().iter().map(Window::theme).collect();
        assert_eq!(themes, [Some(Theme::Dark); 2]);
        // What is asked while the app runs comes through too.
        Timer::after(Duration::from_millis(50), move || {
            run.set(true);
            Application::quit();
        });
    });
    Application::new()
        .open_window(
            move |window| {
                windows.borrow_mut().push(window);
                Empty::new()
            },
            config(),
        )
        .run();
    assert!(ran.get());
}
