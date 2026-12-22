//! Runs a test's app on the main thread and drives it from the test's body.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use floem::automation::{
    AutomationHandle, CloseOutcome, SyntheticButton, SyntheticInput, WorkCounts,
};
use floem::diagnostics::{DiagnosticKind, DiagnosticsGuard};
use floem::kurbo::Point;
use floem::window::WindowId;
use floem::{AppConfig, Application};
use floem_test::accesskit::{Node, NodeId, Role, TreeUpdate};
use futures::executor::block_on;
use ui_events::keyboard::{Code, Key, Modifiers};

#[path = "../integration/support.rs"]
mod support;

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

/// The app under test, as its body sees it. Each call that acts on the app returns once the app
/// has settled.
pub struct App {
    handle: AutomationHandle,
    window: WindowId,
    expected: mpsc::Sender<DiagnosticKind>,
}

impl App {
    /// Waits until the app has no work left.
    #[track_caller]
    pub fn settle(&self) {
        block_on(self.handle.settle(self.window))
            .unwrap_or_else(|error| panic!("the app did not settle: {error}"));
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

    /// Clicks the middle of the node with `role` and `name`.
    #[track_caller]
    pub fn click(&self, role: Role, name: &str) {
        let (tree, id) = self.find(role, name);
        self.input(SyntheticInput::Click {
            point: middle(&tree, id),
            button: SyntheticButton::Primary,
            modifiers: Modifiers::empty(),
        });
    }

    #[track_caller]
    fn input(&self, input: SyntheticInput) {
        block_on(self.handle.input(self.window, input)).expect("the window takes input");
        self.settle();
    }

    /// The node with `role` and `name`, which is its label or else its value.
    #[track_caller]
    pub fn node(&self, role: Role, name: &str) -> Node {
        let (tree, id) = self.find(role, name);
        tree.nodes
            .into_iter()
            .find_map(|(node_id, node)| (node_id == id).then_some(node))
            .unwrap()
    }

    #[track_caller]
    fn find(&self, role: Role, name: &str) -> (TreeUpdate, NodeId) {
        let tree = block_on(self.handle.tree(self.window)).expect("the window's tree");
        let mut found = tree
            .nodes
            .iter()
            .filter(|(_, node)| node.role() == role && name_of(node) == Some(name))
            .map(|(id, _)| *id);
        match (found.next(), found.next()) {
            (Some(id), None) => (tree, id),
            (first, _) => panic!(
                "{} {role:?} named {name:?}; the tree has {:?}",
                if first.is_none() {
                    "no"
                } else {
                    "more than one"
                },
                tree.nodes
                    .iter()
                    .map(|(_, node)| (node.role(), name_of(node)))
                    .collect::<Vec<_>>()
            ),
        }
    }

    /// The work done since the last call.
    #[track_caller]
    pub fn counts(&self) -> WorkCounts {
        block_on(self.handle.counts(self.window)).expect("the window's counts")
    }

    /// The colour a screenshot has in the middle of the node with `role` and `name`, as RGBA.
    #[track_caller]
    pub fn colour_of(&self, role: Role, name: &str) -> [u8; 4] {
        let (tree, id) = self.find(role, name);
        let scale = self
            .windows()
            .into_iter()
            .find(|window| window.id == self.window)
            .expect("the window is open")
            .scale;
        let middle = middle(&tree, id);
        let shot = block_on(self.handle.screenshot(self.window)).expect("a screenshot");
        let (x, y) = ((middle.x * scale) as usize, (middle.y * scale) as usize);
        let pixel = (y * shot.width as usize + x) * 4;
        shot.data[pixel..pixel + 4].try_into().unwrap()
    }

    /// Asks the window to close, as its close button does.
    #[track_caller]
    pub fn request_close(&self) -> CloseOutcome {
        block_on(self.handle.close_window(self.window)).expect("the window is open")
    }

    /// The app's open windows.
    #[track_caller]
    pub fn windows(&self) -> Vec<floem::automation::WindowInfo> {
        block_on(self.handle.windows()).expect("the app runs")
    }

    /// Expects at least one diagnostic of `kind`. Every diagnostic of that kind then passes.
    pub fn expect_diagnostic(&self, kind: DiagnosticKind) {
        self.expected.send(kind).expect("the app's thread runs");
    }
}

fn name_of(node: &Node) -> Option<&str> {
    node.label().or(node.value())
}

/// The middle of node `id` in window logical coordinates.
#[track_caller]
fn middle(tree: &TreeUpdate, id: NodeId) -> Point {
    let bounds = support::composed_bounds(tree, id).expect("the node has bounds");
    Point::new((bounds.x0 + bounds.x1) / 2.0, (bounds.y0 + bounds.y1) / 2.0)
}

/// Runs `app` on this thread, the main one, and `body` on another, then exits the process: 0 if
/// the test passed, 101 if it failed.
pub fn run(backend: Backend, name: &str, app: fn(Application) -> Application, body: fn(&App)) -> ! {
    let mut diagnostics = DiagnosticsGuard::new();
    // The body closes windows and then still talks to the app.
    let config = AppConfig::default().activate(false).exit_on_close(false);
    let (expect, expected) = mpsc::channel();
    let start_body = || {
        let handle = AutomationHandle::new();
        thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let passed = catch_unwind(AssertUnwindSafe(|| {
                    let window = first_window(&handle);
                    let app = App {
                        handle,
                        window,
                        expected: expect,
                    };
                    app.settle();
                    body(&app);
                }));
                if passed.is_err() {
                    // The app may be stuck, so its thread is not asked to end.
                    std::process::exit(101);
                }
                if backend == Backend::Window {
                    floem::quit_app();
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
                let _ = app.settle_within(Duration::ZERO);
                thread::sleep(Duration::from_millis(1));
            }
            body
        }
    };
    body.join().expect("the body's panic is caught");
    for kind in expected.try_iter() {
        diagnostics.expect(kind);
    }
    drop(diagnostics);
    std::process::exit(0);
}

/// The app's first window, once it has opened.
fn first_window(handle: &AutomationHandle) -> WindowId {
    loop {
        match block_on(handle.windows()).as_deref() {
            Ok([window, ..]) => return window.id,
            Ok([]) => thread::sleep(Duration::from_millis(2)),
            Err(error) => panic!("the app opened no window: {error}"),
        }
    }
}
