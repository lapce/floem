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
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use winit::application::ApplicationHandler;
    use winit::dpi::{LogicalPosition, LogicalSize};
    use winit::event::{StartCause, WindowEvent};
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::monitor::Fullscreen;
    use winit::platform::macos::WindowAttributesMacOS;
    use winit::window::{Window, WindowAttributes, WindowId};

    use crate::maximized::is_maximized;

    /// Longer than AppKit takes to maximize a window or to bring it to fullscreen.
    const SETTLED: Duration = Duration::from_millis(1200);

    fn attributes() -> WindowAttributes {
        WindowAttributes::default()
            .with_surface_size(LogicalSize::new(300.0, 200.0))
            .with_position(LogicalPosition::new(150.0, 150.0))
    }

    fn hidden_titlebar() -> WindowAttributes {
        let mac = WindowAttributesMacOS::default().with_titlebar_hidden(true);
        attributes().with_platform_attributes(Box::new(mac))
    }

    /// The kinds of window that winit gives another style for a moment to find out.
    const KINDS: &[(&str, fn() -> WindowAttributes)] = &[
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
        ("undecorated and not resizable", || {
            attributes().with_decorations(false).with_resizable(false)
        }),
    ];

    /// What is done to a window, one after the other, and whether it is maximized then. `None` where
    /// that depends on its largest size.
    const STEPS: &[(&str, fn(&dyn Window), Option<bool>)] = &[
        ("as opened", |_| {}, Some(false)),
        ("maximized", |window| window.set_maximized(true), Some(true)),
        (
            "moved a little",
            |window| window.set_outer_position(LogicalPosition::new(40.0, 40.0).into()),
            None,
        ),
        (
            "maximized again",
            |window| window.set_maximized(true),
            Some(true),
        ),
        (
            "restored",
            |window| window.set_maximized(false),
            Some(false),
        ),
        (
            "half the screen",
            |window| {
                let size = window
                    .current_monitor()
                    .unwrap()
                    .current_video_mode()
                    .unwrap();
                let size = size.size().to_logical::<f64>(window.scale_factor());
                window.set_outer_position(LogicalPosition::new(0.0, 0.0).into());
                let _ = window
                    .request_surface_size(LogicalSize::new(size.width / 2.0, size.height).into());
            },
            None,
        ),
        (
            "fullscreen",
            |window| window.set_fullscreen(Some(Fullscreen::Borderless(None))),
            Some(true),
        ),
        ("out of it", |window| window.set_fullscreen(None), None),
    ];

    #[derive(Default)]
    struct App {
        window: Option<Box<dyn Window>>,
        kind: usize,
        step: usize,
        next: Option<Instant>,
        wrong: Rc<RefCell<Vec<String>>>,
    }

    impl ApplicationHandler for App {
        fn can_create_surfaces(&mut self, _: &dyn ActiveEventLoop) {}

        fn new_events(&mut self, event_loop: &dyn ActiveEventLoop, _: StartCause) {
            if self.next.is_some_and(|next| Instant::now() < next) {
                return;
            }
            if let Some(window) = &self.window {
                let (what, _, wanted) = STEPS[self.step];
                let (floem, winit) = (is_maximized(&**window), window.is_maximized());
                if floem != winit || wanted.is_some_and(|wanted| winit != wanted) {
                    let kind = KINDS[self.kind].0;
                    self.wrong.borrow_mut().push(format!(
                        "{kind}, {what}: floem says {floem}, winit {winit}, wanted is {wanted:?}"
                    ));
                }
                self.step += 1;
                if self.step == STEPS.len() {
                    (self.window, self.step, self.kind) = (None, 0, self.kind + 1);
                }
            }
            if self.kind == KINDS.len() {
                self.next = None;
                return event_loop.exit();
            }
            let kind = KINDS[self.kind].1;
            let window = self
                .window
                .get_or_insert_with(|| event_loop.create_window(kind()).unwrap());
            STEPS[self.step].1(&**window);
            let next = Instant::now() + SETTLED;
            self.next = Some(next);
            event_loop.set_control_flow(ControlFlow::WaitUntil(next));
        }

        fn window_event(&mut self, _: &dyn ActiveEventLoop, _: WindowId, _: WindowEvent) {}
    }

    pub fn floem_and_winit_agree() {
        let app = App::default();
        let wrong = app.wrong.clone();
        EventLoop::new().unwrap().run_app(Box::new(app)).unwrap();
        assert!(wrong.borrow().is_empty(), "{:#?}", wrong.borrow());
    }
}
