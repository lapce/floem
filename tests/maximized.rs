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
    const NAME: &str = "floem_and_winit_agree_on_whether_a_macos_window_is_maximized";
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
        macos::floem_and_winit_agree();
        println!("test {NAME} ... ok");
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::RefCell;
    use std::fs::File;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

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
            "20 points less wide",
            |window| shrink(window, 12.0, 0.0),
            None,
        ),
        ("maximized again", maximize_anew, Some(true)),
        (
            "8 points less high",
            |window| shrink(window, 0.0, 8.0),
            None,
        ),
        (
            "28 points less high",
            |window| shrink(window, 0.0, 20.0),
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
    ];

    /// What is done to the first window then, with the others closed.
    const ALONE: &[(&str, Step, Option<bool>)] = &[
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

    #[derive(Default)]
    struct App {
        windows: Vec<Box<dyn Window>>,
        step: usize,
        next: Option<Instant>,
        wrong: Rc<RefCell<Vec<String>>>,
    }

    impl ApplicationHandler for App {
        fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
            for (_, attributes) in KINDS {
                self.windows
                    .push(event_loop.create_window(attributes()).unwrap());
            }
        }

        fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
            if self.next.is_some_and(|next| Instant::now() < next) {
                return;
            }
            let steps = || STEPS.iter().chain(ALONE);
            if self.next.is_some() {
                let (what, _, wanted) = steps().nth(self.step).unwrap();
                for (window, (kind, _)) in self.windows.iter().zip(KINDS) {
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
                self.step += 1;
            }
            if self.step == STEPS.len() {
                self.windows.truncate(1);
            }
            let Some((_, act, _)) = steps().nth(self.step) else {
                return event_loop.exit();
            };
            for window in &self.windows {
                act(&**window);
            }
            let settled = if self.step < STEPS.len() { 700 } else { 1500 };
            let next = Instant::now() + Duration::from_millis(settled);
            self.next = Some(next);
            event_loop.set_control_flow(ControlFlow::WaitUntil(next));
        }

        fn window_event(&mut self, _: &dyn ActiveEventLoop, _: WindowId, _: WindowEvent) {}
    }

    pub fn floem_and_winit_agree() {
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
        let app = App::default();
        let wrong = app.wrong.clone();
        EventLoop::new().unwrap().run_app(Box::new(app)).unwrap();
        assert!(wrong.borrow().is_empty(), "{:#?}", wrong.borrow());
    }
}
