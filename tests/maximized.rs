//! Asks floem and winit whether a window is maximized, and wants one answer. It has a `main` of its
//! own because AppKit needs the main thread, where libtest runs no test. It shows windows, so it
//! runs only when asked to:
//!
//! ```text
//! FLOEM_TEST_BACKEND=window cargo nextest run -p floem --test maximized
//! ```

#[cfg(target_os = "macos")]
#[path = "../src/platform/maximized.rs"]
mod maximized;

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    const TESTS: [(&str, fn()); 3] = [
        (
            "floem_and_winit_agree_on_whether_a_macos_window_is_maximized",
            macos::floem_and_winit_agree,
        ),
        (
            "floem_and_winit_agree_beside_a_menu_bar_and_a_dock_on_macos",
            macos::floem_and_winit_agree_beside_bars,
        ),
        (
            "floem_and_winit_agree_on_whether_a_macos_window_in_fullscreen_is_maximized",
            macos::floem_and_winit_agree_in_fullscreen,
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
            // winit makes one event loop in a process.
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            failed |= !child.args(["--exact", name]).status().unwrap().success();
        }
    }
    assert!(!failed, "a test failed");
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::RefCell;
    use std::fs::File;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use objc2::runtime::{Imp, Sel};
    use objc2::{ClassType, sel};
    use objc2_app_kit::NSScreen;
    use objc2_foundation::NSRect;
    use winit::application::ApplicationHandler;
    use winit::dpi::{LogicalPosition, LogicalSize};
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::monitor::Fullscreen;
    use winit::platform::macos::WindowAttributesMacOS;
    use winit::window::{Window, WindowAttributes, WindowId};

    use crate::maximized::is_maximized;

    type Kind = fn() -> WindowAttributes;
    type Step = fn(&dyn Window);

    fn attributes() -> WindowAttributes {
        WindowAttributes::default()
            .with_surface_size(LogicalSize::new(300.0, 200.0))
            .with_position(LogicalPosition::new(150.0, 150.0))
    }

    fn hidden_titlebar() -> WindowAttributes {
        let mac = WindowAttributesMacOS::default().with_titlebar_hidden(true);
        attributes().with_platform_attributes(Box::new(mac))
    }

    fn shrink(window: &dyn Window, width: f64, height: f64) {
        let size = window
            .surface_size()
            .to_logical::<f64>(window.scale_factor());
        let _ = window.request_surface_size(
            LogicalSize::new(size.width - width, size.height - height).into(),
        );
    }

    fn place(window: &dyn Window, at: f64) {
        window.set_outer_position(LogicalPosition::new(at, at).into());
    }

    fn half_the_screen(window: &dyn Window) {
        let mode = window.current_monitor().unwrap().current_video_mode();
        let size = mode
            .unwrap()
            .size()
            .to_logical::<f64>(window.scale_factor());
        place(window, 0.0);
        let _ = window.request_surface_size(LogicalSize::new(size.width / 2.0, size.height).into());
    }

    fn fullscreen(window: &dyn Window) {
        window.set_fullscreen(Some(Fullscreen::Borderless(None)));
    }

    /// From a size that is not maximized for anyone, or winit would do nothing.
    fn maximize_anew(window: &dyn Window) {
        shrink(window, 100.0, 100.0);
        window.set_maximized(true);
    }

    /// The kinds of window that winit gives another style for a moment to find out.
    const KINDS: &[(&str, Kind)] = &[
        ("undecorated", || attributes().with_decorations(false)),
        ("with a hidden title bar", hidden_titlebar),
        ("undecorated with a largest size", || {
            attributes()
                .with_decorations(false)
                .with_max_surface_size(LogicalSize::new(800.0, 600.0))
        }),
        ("undecorated and only so high", || {
            attributes()
                .with_decorations(false)
                .with_max_surface_size(LogicalSize::new(9000.0, 600.0))
        }),
        ("not resizable", || attributes().with_resizable(false)),
        ("not resizable with a largest size", || {
            attributes()
                .with_resizable(false)
                .with_max_surface_size(LogicalSize::new(800.0, 600.0))
        }),
        ("undecorated and not resizable with a largest size", || {
            attributes()
                .with_decorations(false)
                .with_resizable(false)
                .with_max_surface_size(LogicalSize::new(800.0, 600.0))
        }),
        ("undecorated and not resizable", || {
            attributes().with_decorations(false).with_resizable(false)
        }),
    ];

    /// What is done to the windows, one after the other, and whether the first is maximized then.
    const STEPS: &[(&str, Step, Option<bool>)] = &[
        ("as opened", |_| {}, Some(false)),
        ("maximized", |window| window.set_maximized(true), Some(true)),
        (
            "8 points less wide",
            |window| shrink(window, 8.0, 0.0),
            None,
        ),
        (
            "12 points less wide",
            |window| shrink(window, 4.0, 0.0),
            None,
        ),
        ("maximized again", maximize_anew, Some(true)),
        (
            "8 points less high",
            |window| shrink(window, 0.0, 8.0),
            None,
        ),
        // To ask winit takes the height of a title bar from a window without one.
        ("maximized for the third time", maximize_anew, Some(true)),
        (
            "28 points less high",
            |window| shrink(window, 0.0, 28.0),
            None,
        ),
        (
            "50 points less high",
            |window| shrink(window, 0.0, 22.0),
            None,
        ),
        ("maximized once more", maximize_anew, Some(true)),
        ("moved", |window| place(window, 40.0), Some(false)),
        ("half the screen", half_the_screen, Some(false)),
        ("restored", |window| window.set_maximized(false), None),
        ("on no screen", |window| place(window, 1e5), Some(false)),
    ];

    /// What is done to the first kind of window alone.
    const IN_FULLSCREEN: &[(&str, Step, Option<bool>)] = &[
        ("maximized", |window| window.set_maximized(true), Some(true)),
        ("fullscreen from maximized", fullscreen, Some(true)),
        ("out of it", |window| window.set_fullscreen(None), None),
        ("half the screen", half_the_screen, Some(false)),
        ("fullscreen from half", fullscreen, Some(true)),
        (
            "out of it",
            |window| window.set_fullscreen(None),
            Some(false),
        ),
    ];

    /// How long a window rests before it is asked. It moves to its new size over some frames.
    const REST: Duration = Duration::from_millis(250);

    struct App {
        kinds: &'static [(&'static str, Kind)],
        steps: &'static [(&'static str, Step, Option<bool>)],
        windows: Vec<Box<dyn Window>>,
        step: usize,
        /// When the windows will have come to rest after a step.
        next: Option<Instant>,
        wrong: Rc<RefCell<Vec<String>>>,
    }

    impl App {
        fn ask(&self) {
            let (what, _, wanted) = self.steps[self.step];
            for (window, (kind, _)) in self.windows.iter().zip(self.kinds) {
                let (floem, winit) = (is_maximized(&**window), window.is_maximized());
                if floem != winit {
                    let wrong = format!("{kind}, {what}: floem says {floem}, winit {winit}");
                    self.wrong.borrow_mut().push(wrong);
                }
            }
            let first = self.windows[0].is_maximized();
            if wanted.is_some_and(|wanted| first != wanted) {
                let wrong = format!("the first window, {what}: winit says {first}");
                self.wrong.borrow_mut().push(wrong);
            }
        }
    }

    impl ApplicationHandler for App {
        fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
            for (_, attributes) in self.kinds {
                let window = event_loop.create_window(attributes()).unwrap();
                self.windows.push(window);
            }
        }

        fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
            if let Some(next) = self.next {
                if Instant::now() < next {
                    return event_loop.set_control_flow(ControlFlow::WaitUntil(next));
                }
                self.ask();
                self.step += 1;
            }
            let Some((what, act, _)) = self.steps.get(self.step) else {
                return event_loop.exit();
            };
            for window in &self.windows {
                act(&**window);
            }
            let animated = what.starts_with("fullscreen") || *what == "out of it";
            let rest = if animated { 6 * REST } else { REST };
            let next = Instant::now() + rest;
            self.next = Some(next);
            event_loop.set_control_flow(ControlFlow::WaitUntil(next));
        }

        fn window_event(&mut self, _: &dyn ActiveEventLoop, _: WindowId, event: WindowEvent) {
            let moves = matches!(
                event,
                WindowEvent::SurfaceResized(_) | WindowEvent::Moved(_)
            );
            if let Some(next) = &mut self.next
                && moves
            {
                *next = (*next).max(Instant::now() + REST);
            }
        }
    }

    fn run(
        kinds: &'static [(&'static str, Kind)],
        steps: &'static [(&'static str, Step, Option<bool>)],
    ) {
        // The lock of `crates/test/tests/window`: real windows take turns.
        let lock = std::env::var_os("FLOEM_TEST_LOCK").map_or_else(
            || std::env::temp_dir().join("floem-window-tests.lock"),
            Into::into,
        );
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lock);
        let lock = lock.expect("the file of the lock");
        lock.lock().expect("the lock of the window tests");
        let wrong = Rc::default();
        let app = App {
            kinds,
            steps,
            windows: Vec::new(),
            step: 0,
            next: None,
            wrong: Rc::clone(&wrong),
        };
        EventLoop::new().unwrap().run_app(Box::new(app)).unwrap();
        assert!(wrong.borrow().is_empty(), "{:#?}", wrong.borrow());
    }

    pub fn floem_and_winit_agree() {
        run(KINDS, STEPS);
    }

    pub fn floem_and_winit_agree_in_fullscreen() {
        run(&KINDS[..1], IN_FULLSCREEN);
    }

    /// The bars of the Mac that this runs on can hide by themselves, and leave the whole screen.
    pub fn floem_and_winit_agree_beside_bars() {
        type VisibleFrame = extern "C-unwind" fn(&NSScreen, Sel) -> NSRect;

        extern "C-unwind" fn visible_frame(screen: &NSScreen, _: Sel) -> NSRect {
            let mut free = screen.frame();
            free.origin.y += 80.0;
            free.size.height -= 80.0 + 25.0;
            free
        }

        let method = NSScreen::class().instance_method(sel!(visibleFrame));
        // SAFETY: it takes and gives what `visibleFrame` does.
        unsafe {
            method
                .unwrap()
                .set_implementation(std::mem::transmute::<VisibleFrame, Imp>(visible_frame))
        };
        run(KINDS, STEPS);
    }
}
