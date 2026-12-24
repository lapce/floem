//! Runs a test's app on the main thread and drives it from the test's body.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use floem::automation::{
    AutomationHandle, CloseOutcome, SyntheticButton, SyntheticInput, WindowInfo, WorkCounts,
};
use floem::diagnostics::{DiagnosticKind, DiagnosticsGuard};
use floem::kurbo::{Point, Rect};
use floem::window::WindowId;
use floem::{AppConfig, Application};
use floem_test::AccessibilityTree;
use floem_test::accesskit::{Action, ActionRequest, Role};
use floem_test::kittest::{NodeT, Queryable};
use futures::executor::block_on;
use ui_events::keyboard::{Code, Key, Modifiers};

use crate::tests::TITLE;
use crate::{BOUND, Test};

/// Names the backend: `headless`, the default, or `window`.
pub const BACKEND_VAR: &str = "FLOEM_TEST_BACKEND";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Headless,
    Window,
}

impl Backend {
    pub fn from_env() -> Result<Backend, String> {
        match std::env::var_os(BACKEND_VAR) {
            None => Ok(Backend::Headless),
            Some(name) if name == "headless" => Ok(Backend::Headless),
            Some(name) if name == "window" => Ok(Backend::Window),
            Some(name) => Err(format!(
                "{BACKEND_VAR} is headless or window, not {}",
                name.display()
            )),
        }
    }
}

/// The app under test, as its body sees it. Each call waits for the app's reply, and each one that
/// acts on the app returns once the app has settled.
pub struct App {
    handle: AutomationHandle,
    window: WindowId,
    to_main: mpsc::Sender<ToMain>,
    backend: Backend,
}

/// What a body asks of the main thread, which runs its app.
enum ToMain {
    Expect(DiagnosticKind),
    /// Moves a headless app's clock, then says so.
    Advance(Duration, mpsc::Sender<()>),
}

impl App {
    /// The app, driven through its window `window`.
    fn at(&self, window: WindowId) -> App {
        App {
            handle: self.handle.clone(),
            window,
            to_main: self.to_main.clone(),
            backend: self.backend,
        }
    }

    /// The app, driven through the one window open besides this one.
    #[track_caller]
    pub fn other(&self) -> App {
        let windows = self.windows();
        let mut others = windows.iter().filter(|window| window.id != self.window);
        let other = others.next().expect("another window");
        assert!(others.next().is_none(), "more than two windows are open");
        self.at(other.id)
    }

    /// Waits until the app has no work left.
    #[track_caller]
    fn settle(&self) {
        block_on(self.handle.settle(self.window))
            .unwrap_or_else(|error| panic!("the app did not settle: {error}"));
    }

    /// Lets `time` pass for the app: its timers and animations see it.
    #[track_caller]
    pub fn let_pass(&self, time: Duration) {
        match self.backend {
            Backend::Headless => {
                let (done, moved) = mpsc::channel();
                self.to_main.send(ToMain::Advance(time, done)).unwrap();
                moved.recv().expect("the app's clock moved");
            }
            Backend::Window => thread::sleep(time),
        }
        self.settle();
    }

    /// Presses and releases `key`, sent to the focused view.
    #[track_caller]
    pub fn press_key(&self, key: &str, code: Code) {
        self.input(SyntheticInput::Key {
            key: Key::Character(key.into()),
            code,
            modifiers: Modifiers::empty(),
        });
    }

    /// Enters `text` into the focused view.
    #[track_caller]
    pub fn type_text(&self, text: &str) {
        self.input(SyntheticInput::Text(text.to_string()));
    }

    /// Clicks the middle of the node with `role` and `label`.
    #[track_caller]
    pub fn click(&self, role: Role, label: &str) {
        self.input(self.click_on(role, label));
    }

    /// Clicks the middle of the node with `role` and `label` twice.
    #[track_caller]
    pub fn double_click(&self, role: Role, label: &str) {
        for _ in 0..2 {
            let click = self.click_on(role, label);
            block_on(self.handle.input(self.window, click)).expect("the window takes input");
        }
        self.settle();
    }

    /// [`Self::click`], for a click that ends the app, which then answers nothing more.
    #[track_caller]
    pub fn click_that_ends_the_app(&self, role: Role, label: &str) {
        let click = self.click_on(role, label);
        let _ = block_on(self.handle.input(self.window, click));
    }

    /// [`Self::click`], for a click after which the app always has work left.
    #[cfg(target_os = "windows")]
    #[track_caller]
    pub fn click_that_starts_endless_work(&self, role: Role, label: &str) {
        let click = self.click_on(role, label);
        block_on(self.handle.input(self.window, click)).expect("the window takes input");
    }

    #[track_caller]
    fn click_on(&self, role: Role, label: &str) -> SyntheticInput {
        let (x, y) = self.middle_of(role, label);
        let scale = self.window_info().scale;
        SyntheticInput::Click {
            point: Point::new(x / scale, y / scale),
            button: SyntheticButton::Primary,
            modifiers: Modifiers::empty(),
        }
    }

    #[track_caller]
    fn input(&self, input: SyntheticInput) {
        block_on(self.handle.input(self.window, input)).expect("the window takes input");
        self.settle();
    }

    /// Sends the node with `role` and `label` a click as a screen reader does, with no pointer.
    #[track_caller]
    pub fn act(&self, role: Role, label: &str) {
        let tree = self.tree();
        let node = tree.get_by_role_and_label(role, label);
        let (target_node, target_tree) = node.accesskit_node().locate();
        let request = ActionRequest {
            action: Action::Click,
            target_tree,
            target_node,
            data: None,
        };
        let delivered = block_on(self.handle.perform_action(self.window, request));
        assert_eq!(delivered, Ok(true), "the node takes the action");
        self.settle();
    }

    /// The window's semantics tree, for queries by role, label and value.
    #[track_caller]
    pub fn tree(&self) -> AccessibilityTree {
        block_on(self.handle.tree(self.window))
            .expect("the window's tree")
            .into()
    }

    /// The bounds of the node with `role` and `label`, in physical pixels.
    #[track_caller]
    pub fn bounds_of(&self, role: Role, label: &str) -> Rect {
        let tree = self.tree();
        let node = tree.get_by_role_and_label(role, label);
        let bounds = node.bounding_box().expect("the node has bounds");
        Rect::new(bounds.x0, bounds.y0, bounds.x1, bounds.y1)
    }

    /// The middle of the node with `role` and `label`, in physical pixels.
    #[track_caller]
    pub fn middle_of(&self, role: Role, label: &str) -> (f64, f64) {
        let bounds = self.bounds_of(role, label);
        ((bounds.x0 + bounds.x1) / 2.0, (bounds.y0 + bounds.y1) / 2.0)
    }

    #[track_caller]
    pub fn window_info(&self) -> WindowInfo {
        self.windows()
            .into_iter()
            .find(|window| window.id == self.window)
            .expect("the window is open")
    }

    /// The work done since the last call.
    #[track_caller]
    pub fn counts(&self) -> WorkCounts {
        block_on(self.handle.counts(self.window)).expect("the window's counts")
    }

    /// The colour a screenshot has in the middle of the node with `role` and `label`, as RGBA.
    #[track_caller]
    pub fn colour_of(&self, role: Role, label: &str) -> [u8; 4] {
        let (x, y) = self.middle_of(role, label);
        let shot = block_on(self.handle.screenshot(self.window)).expect("a screenshot");
        self.settle();
        let pixel = (y as usize * shot.width as usize + x as usize) * 4;
        shot.data[pixel..pixel + 4].try_into().unwrap()
    }

    /// Lets time pass until `holds` does.
    #[track_caller]
    pub fn until(&self, what: &str, holds: impl Fn() -> bool) {
        let started = Instant::now();
        while !holds() {
            assert!(started.elapsed() < BOUND / 2, "not in time: {what}");
            self.let_pass(Duration::from_millis(5));
        }
    }

    /// Asks the window to close, as its close button does.
    #[track_caller]
    pub fn request_close(&self) -> CloseOutcome {
        let outcome = block_on(self.handle.close_window(self.window)).expect("the window is open");
        if outcome == CloseOutcome::KeptOpen {
            self.settle();
        }
        outcome
    }

    /// The app's open windows.
    #[track_caller]
    pub fn windows(&self) -> Vec<WindowInfo> {
        block_on(self.handle.windows()).expect("the app runs")
    }

    /// Expects at least one diagnostic of `kind`. Every diagnostic of that kind then passes.
    pub fn expect_diagnostic(&self, kind: DiagnosticKind) {
        self.to_main.send(ToMain::Expect(kind)).unwrap();
    }
}

/// Whether this machine has a GPU for floem to paint with. Its default renderer refuses an adapter
/// that is software, such as lavapipe.
pub fn has_gpu() -> bool {
    static FOUND: OnceLock<bool> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let instance = wgpu::Instance::default();
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .is_ok_and(|adapter| adapter.get_info().device_type != wgpu::DeviceType::Cpu)
    })
}

/// Runs `app` on this thread, the main one, and `body` on another, then exits the process: 0 if
/// the test passed, 101 if it failed.
pub fn run(
    backend: Backend,
    test: &Test,
    app: fn(Application) -> Application,
    body: fn(&App),
) -> ! {
    let mut diagnostics = DiagnosticsGuard::new();
    // An app whose last window has closed still answers its body, and has no windows.
    let config = (test.config)(AppConfig::default().activate(false).exit_on_close(false));
    let ends_itself = test.ended.is_some();
    let (to_main, from_body) = mpsc::channel();
    let start_body = || {
        let handle = AutomationHandle::new();
        thread::Builder::new()
            .name(test.name.to_string())
            .spawn(move || {
                let passed = catch_unwind(AssertUnwindSafe(|| {
                    let window = first_window(&handle);
                    let app = App {
                        handle,
                        window,
                        to_main,
                        backend,
                    };
                    app.settle();
                    body(&app);
                }));
                if passed.is_err() {
                    // The app may be stuck, so its thread is not asked to end.
                    std::process::exit(101);
                }
                if backend == Backend::Window && !ends_itself {
                    Application::quit();
                }
            })
            .expect("a thread for the test's body")
    };
    let body = match backend {
        Backend::Window => {
            let app = app(Application::new_with_config(config));
            let body = start_body();
            app.run();
            body
        }
        Backend::Headless => {
            let mut app = app(Application::new_headless(config)).run_headless();
            let body = start_body();
            // A headless app has no wait for its next event, so it is run on a tick.
            while !body.is_finished() {
                match from_body.recv_timeout(Duration::from_millis(1)) {
                    Ok(ToMain::Advance(time, done)) => {
                        app.advance_clock(time);
                        let _ = done.send(());
                    }
                    Ok(ToMain::Expect(kind)) => {
                        diagnostics.expect(kind);
                    }
                    Err(_) => {}
                }
                let _ = app.settle_within(Duration::ZERO);
            }
            // The loop's last settle can leave a quit queued.
            let _ = app.settle_within(Duration::ZERO);
            assert_eq!(app.exited(), ends_itself, "whether the app has ended");
            body
        }
    };
    body.join().expect("the body's panic is caught");
    for message in from_body.try_iter() {
        if let ToMain::Expect(kind) = message {
            diagnostics.expect(kind);
        }
    }
    if let Some(check) = test.ended {
        check();
    }
    drop(diagnostics);
    std::process::exit(0);
}

/// The app's window titled [`TITLE`] once a window has opened, or the first listed if none is.
fn first_window(handle: &AutomationHandle) -> WindowId {
    loop {
        match block_on(handle.windows()).as_deref() {
            Ok(windows @ [first, ..]) => {
                let titled = windows.iter().find(|window| window.title == TITLE);
                return titled.unwrap_or(first).id;
            }
            Ok([]) => thread::sleep(Duration::from_millis(2)),
            Err(error) => panic!("the app opened no window: {error}"),
        }
    }
}
