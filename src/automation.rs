//! Drive a running floem app from another thread.
//!
//! An [`AutomationHandle`] is made on the UI thread and can be cloned and sent to any thread.
//! Each call queues a request and returns a future of its reply; the UI thread answers requests
//! between frames, in the order they arrive. An action or input request replies after the
//! update, style and layout passes that follow it, so a tree requested next shows its result.
//!
//! Nothing is queued or answered unless a handle exists.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Weak};
use std::thread::{self, ThreadId};
use std::time::Duration;

use accesskit::{ActionRequest, TreeUpdate};
use futures::channel::oneshot;
use parking_lot::Mutex;
use peniko::kurbo::{Point, Size};
use ui_events::keyboard::{Code, Key, Modifiers};
use winit::window::WindowId;

use ui_events::keyboard::KeyState;

use crate::settle::{DEFAULT_SETTLE_BOUND, SettleError};
use crate::window::handle::WindowHandle;

/// A window as [`AutomationHandle::windows`] lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowInfo {
    pub id: WindowId,
    /// The window title, empty when it has none.
    pub title: String,
    /// The size in window logical pixels, the space a node's bounds are in once composed through
    /// the tree's transforms below the root: `size * scale` is the size in physical pixels.
    pub size: Size,
    /// The OS scale times the window's own scale.
    pub scale: f64,
    /// Whether the window has keyboard focus.
    pub focused: bool,
}

/// Input sent to a window through the path real window input takes.
#[derive(Clone, Debug, PartialEq)]
pub enum SyntheticInput {
    /// A press and release of `button` at `point`, in window logical coordinates: the space a
    /// node's bounds are in once composed through the tree's transforms below the root, so the
    /// centre of those bounds clicks the node.
    /// `modifiers` are held for the press and release.
    Click {
        point: Point,
        button: SyntheticButton,
        modifiers: Modifiers,
    },
    /// A press of `button` at `point` with `modifiers` held, alone, so update passes can run
    /// before its release.
    PointerDown {
        point: Point,
        button: SyntheticButton,
        modifiers: Modifiers,
    },
    /// A release of `button` at `point` with `modifiers` held.
    PointerUp {
        point: Point,
        button: SyntheticButton,
        modifiers: Modifiers,
    },
    /// A key press and release with `modifiers` held, sent to the focused view.
    Key {
        key: Key,
        code: Code,
        modifiers: Modifiers,
    },
    /// A press and release of the physical key at `code` with `modifiers` held, as `keyboard`
    /// reports it: the logical key, text and dead keys of that layout on that OS.
    PhysicalKey {
        code: Code,
        modifiers: Modifiers,
        keyboard: crate::keyboard_layout::Keyboard,
    },
    /// Text entered as one IME commit, sent to the focused view.
    Text(String),
}

/// The mouse button of a [`SyntheticInput`] press or release.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SyntheticButton {
    #[default]
    Primary,
    Middle,
    Secondary,
    /// The back button, usually a mouse's fourth.
    Back,
    /// The forward button, usually a mouse's fifth.
    Forward,
}

impl SyntheticButton {
    fn winit(self) -> winit::event::MouseButton {
        match self {
            SyntheticButton::Primary => winit::event::MouseButton::Left,
            SyntheticButton::Middle => winit::event::MouseButton::Middle,
            SyntheticButton::Secondary => winit::event::MouseButton::Right,
            SyntheticButton::Back => winit::event::MouseButton::Back,
            SyntheticButton::Forward => winit::event::MouseButton::Forward,
        }
    }
}

/// A window's rendered contents.
#[derive(Clone, Debug, PartialEq)]
pub struct Screenshot {
    /// The width in physical pixels.
    pub width: u32,
    /// The height in physical pixels.
    pub height: u32,
    /// RGBA8 pixels, row by row, with straight (not premultiplied) alpha.
    pub data: Vec<u8>,
}

impl Screenshot {
    pub(crate) fn from_image(image: &peniko::ImageData) -> Option<Self> {
        let mut data = image.data.data().to_vec();
        if data.len() != image.width as usize * image.height as usize * 4 {
            return None;
        }
        if image.format == peniko::ImageFormat::Bgra8 {
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        if image.alpha_type == peniko::ImageAlphaType::AlphaPremultiplied {
            unpremultiply(&mut data);
        }
        Some(Self {
            width: image.width,
            height: image.height,
            data,
        })
    }
}

/// How many diagnostics an app serving automation keeps between reads.
pub const DIAGNOSTICS_BOUND: usize = 100;

/// The diagnostics raised on the UI thread since the last [`AutomationHandle::diagnostics`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiagnosticsReport {
    /// In the order raised, at most [`DIAGNOSTICS_BOUND`].
    pub diagnostics: Vec<crate::diagnostics::Diagnostic>,
    /// How many were raised past the bound and not kept.
    pub dropped: usize,
}

/// The work a window and its app's thread did since the previous read: what
/// [`AutomationHandle::counts`] and [`HeadlessHarness::counts`](crate::headless::HeadlessHarness::counts)
/// return. Counting is always on and costs an integer add per counted event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkCounts {
    /// Effect, memo and signal tracker runs on the app's thread, first runs included. The
    /// thread's count, shared by its windows.
    pub effect_runs: u64,
    /// Views of the window whose style was recomputed.
    pub restyles: u64,
    /// Layout passes of the window.
    pub layouts: u64,
    /// Frames the window painted. A headless window paints one after each pass over its updates
    /// that leaves a paint requested. A real one paints in its next frame what all updates until
    /// then changed, and a settle does not wait for that.
    pub paints: u64,
}

/// What a window did with a close request from [`AutomationHandle::close_window`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseOutcome {
    /// The window closed.
    Closed,
    /// A `WindowCloseRequested` handler prevented the close, so the window is still open.
    KeptOpen,
}

/// Why an [`AutomationHandle`] call failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutomationError {
    /// The app, or the harness serving the handle, has exited.
    Closed,
    /// No open window has the given id.
    NoWindow,
    /// The window cannot do this, such as a screenshot from the headless harness.
    Unsupported,
    /// The call was made on the UI thread, which must answer it.
    OnUiThread,
}

impl std::fmt::Display for AutomationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            AutomationError::Closed => "the app has exited",
            AutomationError::NoWindow => "no open window has this id",
            AutomationError::Unsupported => "the window does not support this request",
            AutomationError::OnUiThread => "automation calls cannot be made on the UI thread",
        })
    }
}

impl std::error::Error for AutomationError {}

pub(crate) type Reply<T> = oneshot::Sender<Result<T, AutomationError>>;

enum Request {
    Windows(Reply<Vec<WindowInfo>>),
    Tree(WindowId, Reply<TreeUpdate>),
    Action(WindowId, ActionRequest, Reply<bool>),
    Input(WindowId, SyntheticInput, Reply<()>),
    Screenshot(WindowId, Reply<Screenshot>),
    Settle(WindowId, Duration, Reply<Result<(), SettleError>>),
    Diagnostics(Reply<DiagnosticsReport>),
    Counts(WindowId, Reply<WorkCounts>),
    Close(WindowId, Reply<CloseOutcome>),
}

#[derive(Default)]
struct Queue {
    requests: VecDeque<Request>,
    closed: bool,
}

pub(crate) struct Shared {
    ui_thread: ThreadId,
    queue: Mutex<Queue>,
    wake: Box<dyn Fn() + Send + Sync>,
    diagnostics: Mutex<DiagnosticsReport>,
}

impl Shared {
    pub(crate) fn new(wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            ui_thread: thread::current().id(),
            queue: Mutex::new(Queue::default()),
            wake: Box::new(wake),
            diagnostics: Mutex::new(DiagnosticsReport::default()),
        })
    }

    /// Keeps `diagnostic` for the next read, or counts it as dropped past the bound.
    fn collect(&self, diagnostic: &crate::diagnostics::Diagnostic) {
        let mut report = self.diagnostics.lock();
        if report.diagnostics.len() < DIAGNOSTICS_BOUND {
            report.diagnostics.push(diagnostic.clone());
        } else {
            report.dropped += 1;
        }
    }

    /// Fails every pending and later call with [`AutomationError::Closed`].
    pub(crate) fn close(&self) {
        let pending = {
            let mut queue = self.queue.lock();
            queue.closed = true;
            std::mem::take(&mut queue.requests)
        };
        drop(pending);
    }

    fn take(&self) -> VecDeque<Request> {
        std::mem::take(&mut self.queue.lock().requests)
    }
}

/// Lists, reads and drives the windows of a floem app from any thread.
///
/// Make it on the UI thread with [`AutomationHandle::new`], then clone it and send it where it
/// is needed. Each call returns a future that resolves once the UI thread has answered; await it
/// or block on it, but not on the UI thread, where every call fails with
/// [`AutomationError::OnUiThread`]. Calls made before the event loop runs wait until it does, and
/// once the app has exited every call fails with [`AutomationError::Closed`].
///
/// ```no_run
/// use floem::automation::AutomationHandle;
/// use floem::prelude::*;
///
/// let handle = AutomationHandle::new();
/// std::thread::spawn(move || {
///     let windows = futures::executor::block_on(handle.windows()).unwrap();
///     for window in windows {
///         let tree = futures::executor::block_on(handle.tree(window.id)).unwrap();
///         println!("{}: {} nodes", window.title, tree.nodes.len());
///     }
/// });
/// Application::launch(|| "Hello");
/// ```
#[derive(Clone)]
pub struct AutomationHandle {
    shared: Arc<Shared>,
}

thread_local! {
    /// Collects the UI thread's diagnostics for the live app's handles, once one is made.
    static APP_DIAGNOSTICS: std::cell::OnceCell<floem_reactive::DiagnosticHook> =
        const { std::cell::OnceCell::new() };
}

/// Collects the diagnostics raised on this thread for `shared` while the returned hook lives.
pub(crate) fn collect_diagnostics(shared: &Arc<Shared>) -> floem_reactive::DiagnosticHook {
    let shared = Arc::downgrade(shared);
    floem_reactive::on_diagnostic(move |diagnostic| {
        if let Some(shared) = shared.upgrade() {
            shared.collect(diagnostic);
        }
    })
}

/// The live apps' handles, each answered by the event loop of the thread it was made on.
static APP_HANDLES: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

/// This thread's live handles.
fn own_handles() -> Vec<Arc<Shared>> {
    let current = thread::current().id();
    let mut handles = APP_HANDLES.lock();
    handles.retain(|handle| handle.strong_count() > 0);
    handles
        .iter()
        .filter_map(Weak::upgrade)
        .filter(|shared| shared.ui_thread == current)
        .collect()
}

impl AutomationHandle {
    /// Makes a handle for the app on this thread, which must be the UI thread: the thread that
    /// runs the app.
    ///
    /// # Panics
    ///
    /// If [`Application::run`](crate::Application::run) has registered some thread as a UI thread
    /// and this thread is not one. Before any app registers one, and in a process that runs only
    /// headless apps, every thread counts as a UI thread, so a handle made on a thread that never
    /// runs an app is accepted and its calls are never answered.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        assert!(
            floem_reactive::Runtime::is_ui_thread(),
            "AutomationHandle::new was called on thread {:?}, but the app runs on another thread",
            thread::current().id()
        );
        let app_thread = thread::current().id();
        let shared = Shared::new(move || {
            crate::app::Application::send_proxy_event_to(
                app_thread,
                crate::app::UserEvent::Automation,
            )
        });
        APP_HANDLES.lock().push(Arc::downgrade(&shared));
        APP_DIAGNOSTICS.with(|hook| {
            hook.get_or_init(|| {
                floem_reactive::on_diagnostic(|diagnostic| {
                    for shared in own_handles() {
                        shared.collect(diagnostic);
                    }
                })
            });
        });
        Self { shared }
    }

    pub(crate) fn from_shared(shared: Arc<Shared>) -> Self {
        Self { shared }
    }

    /// Lists the open windows.
    pub fn windows(
        &self,
    ) -> impl Future<Output = Result<Vec<WindowInfo>, AutomationError>> + Send + 'static {
        self.call(Request::Windows)
    }

    /// The full semantics tree of `window`, as [`crate::accessibility::tree_update`] builds it.
    pub fn tree(
        &self,
        window: WindowId,
    ) -> impl Future<Output = Result<TreeUpdate, AutomationError>> + Send + 'static {
        self.call(move |reply| Request::Tree(window, reply))
    }

    /// Sends `request` to `window` with [`crate::accessibility::perform_action`]. Resolves to
    /// whether it was delivered, after the update passes that follow it.
    pub fn perform_action(
        &self,
        window: WindowId,
        request: ActionRequest,
    ) -> impl Future<Output = Result<bool, AutomationError>> + Send + 'static {
        self.call(move |reply| Request::Action(window, request, reply))
    }

    /// Sends `input` to `window`. Resolves after the update passes that follow it.
    pub fn input(
        &self,
        window: WindowId,
        input: SyntheticInput,
    ) -> impl Future<Output = Result<(), AutomationError>> + Send + 'static {
        self.call(move |reply| Request::Input(window, input, reply))
    }

    /// Paints `window`'s current state once and returns it.
    pub fn screenshot(
        &self,
        window: WindowId,
    ) -> impl Future<Output = Result<Screenshot, AutomationError>> + Send + 'static {
        self.call(move |reply| Request::Screenshot(window, reply))
    }

    /// Resolves once `window`'s UI thread has no work left, as [`crate::settle`] describes,
    /// waiting at most [`DEFAULT_SETTLE_BOUND`].
    pub fn settle(
        &self,
        window: WindowId,
    ) -> impl Future<Output = Result<(), SettleError>> + Send + 'static {
        self.settle_within(window, DEFAULT_SETTLE_BOUND)
    }

    /// [`Self::settle`], failing with what is still pending once `bound` has passed.
    pub fn settle_within(
        &self,
        window: WindowId,
        bound: Duration,
    ) -> impl Future<Output = Result<(), SettleError>> + Send + 'static {
        let call = self.call(move |reply| Request::Settle(window, bound, reply));
        async move {
            call.await
                .unwrap_or_else(|error| Err(SettleError::Automation(error)))
        }
    }

    /// The diagnostics raised on the UI thread since the last read, each returned once. They are
    /// collected while a handle exists.
    pub fn diagnostics(
        &self,
    ) -> impl Future<Output = Result<DiagnosticsReport, AutomationError>> + Send + 'static {
        self.call(Request::Diagnostics)
    }

    /// The work `window` and its app's thread did since the previous read of `window`'s counts,
    /// through any handle or the harness. Each read starts the next count at zero; the effect
    /// runs are the thread's, so a read of one window resets them for its other windows.
    pub fn counts(
        &self,
        window: WindowId,
    ) -> impl Future<Output = Result<WorkCounts, AutomationError>> + Send + 'static {
        self.call(move |reply| Request::Counts(window, reply))
    }

    /// Asks `window` to close as a window manager's close button does: the window gets the
    /// platform's close request, its `WindowCloseRequested` handlers decide, and the app's own
    /// rules follow, such as ending when its last window closes. Answers once the window has
    /// handled it. When the close ends the app, the answer may not arrive before the app ends.
    pub fn close_window(
        &self,
        window: WindowId,
    ) -> impl Future<Output = Result<CloseOutcome, AutomationError>> + Send + 'static {
        self.call(move |reply| Request::Close(window, reply))
    }

    fn call<T: Send + 'static>(
        &self,
        request: impl FnOnce(Reply<T>) -> Request,
    ) -> impl Future<Output = Result<T, AutomationError>> + Send + 'static {
        let receiver = if thread::current().id() == self.shared.ui_thread {
            Err(AutomationError::OnUiThread)
        } else {
            let (reply, receiver) = oneshot::channel();
            let mut queue = self.shared.queue.lock();
            if queue.closed {
                Err(AutomationError::Closed)
            } else {
                queue.requests.push_back(request(reply));
                drop(queue);
                (self.shared.wake)();
                Ok(receiver)
            }
        };
        async move {
            match receiver {
                Ok(receiver) => receiver.await.unwrap_or(Err(AutomationError::Closed)),
                Err(error) => Err(error),
            }
        }
    }
}

/// The windows a server answers requests for.
pub(crate) trait AutomationWindows {
    fn ids(&self) -> Vec<WindowId>;
    fn window(&mut self, id: WindowId) -> Option<&mut WindowHandle>;
    /// Runs the update passes that follow an action or input request.
    fn run_updates(&mut self, id: WindowId);
    /// Sends `event` to `id` as the platform sends a window event, through the translation real
    /// input takes.
    fn window_event(&mut self, id: WindowId, event: winit::event::WindowEvent);
    /// Runs the app's queued requests, such as closing or opening a window, as the event loop
    /// does after an event.
    fn run_app_updates(&mut self);
    /// Replies on `reply` once `id`, an open window, has no work left, or with what is left
    /// once `bound` has passed.
    fn settle(&mut self, id: WindowId, bound: Duration, reply: Reply<Result<(), SettleError>>);
}

/// Answers the requests queued on `shared` when called, in order. Later ones wait for the next
/// call, so a thread that keeps sending cannot hold the UI thread.
pub(crate) fn serve(shared: &Shared, windows: &mut dyn AutomationWindows) {
    for request in shared.take() {
        match request {
            Request::Diagnostics(reply) => {
                let report = std::mem::take(&mut *shared.diagnostics.lock());
                let _ = reply.send(Ok(report));
            }
            request => answer(request, windows),
        }
    }
}

/// Answers the handles of the app on this thread. A handle whose clones are all dropped is
/// forgotten.
pub(crate) fn serve_app(windows: &mut dyn AutomationWindows) {
    for shared in own_handles() {
        serve(&shared, windows);
    }
}

/// Fails the pending and later calls of the app on this thread, once its event loop has exited.
pub(crate) fn close_app() {
    let current = thread::current().id();
    let handles: Vec<Arc<Shared>> = {
        let mut handles = APP_HANDLES.lock();
        let mut own = Vec::new();
        handles.retain(|handle| match handle.upgrade() {
            Some(shared) if shared.ui_thread == current => {
                own.push(shared);
                false
            }
            Some(_) => true,
            None => false,
        });
        own
    };
    for shared in handles {
        shared.close();
    }
}

fn answer(request: Request, windows: &mut dyn AutomationWindows) {
    match request {
        Request::Windows(reply) => {
            let mut list = Vec::new();
            for id in windows.ids() {
                if let Some(window) = windows.window(id) {
                    list.push(window.automation_info());
                }
            }
            let _ = reply.send(Ok(list));
        }
        Request::Tree(id, reply) => {
            let tree = windows
                .window(id)
                .map(|window| crate::accessibility::tree_update(window.id))
                .ok_or(AutomationError::NoWindow);
            let _ = reply.send(tree);
        }
        Request::Action(id, request, reply) => {
            let Some(window) = windows.window(id) else {
                let _ = reply.send(Err(AutomationError::NoWindow));
                return;
            };
            let delivered = crate::accessibility::perform_action(window.id, request);
            windows.run_updates(id);
            let _ = reply.send(Ok(delivered));
        }
        Request::Input(id, input, reply) => {
            let Some(window) = windows.window(id) else {
                let _ = reply.send(Err(AutomationError::NoWindow));
                return;
            };
            let scale = window.window_state.effective_scale();
            let events = match input {
                SyntheticInput::Key {
                    key,
                    code,
                    modifiers,
                } => key_window_events(&key, code, modifiers),
                SyntheticInput::PhysicalKey {
                    code,
                    modifiers,
                    keyboard,
                } => {
                    let mut events: Vec<_> = [KeyState::Down, KeyState::Up]
                        .into_iter()
                        .flat_map(|state| {
                            window.simulated_key_events(keyboard, code, modifiers, state)
                        })
                        .collect();
                    if !modifiers.is_empty() {
                        events.push(modifiers_changed(Modifiers::empty()));
                    }
                    events
                }
                SyntheticInput::Click {
                    point,
                    button,
                    modifiers,
                } => pointer_window_events(point, scale, button, modifiers, &[true, false]),
                SyntheticInput::PointerDown {
                    point,
                    button,
                    modifiers,
                } => pointer_window_events(point, scale, button, modifiers, &[true]),
                SyntheticInput::PointerUp {
                    point,
                    button,
                    modifiers,
                } => pointer_window_events(point, scale, button, modifiers, &[false]),
                SyntheticInput::Text(text) => vec![winit::event::WindowEvent::Ime(
                    winit::event::Ime::Commit(text),
                )],
            };
            // One input's events arrive as one batch, with the update pass after it, as the
            // event loop runs it after a batch of real events.
            for event in events {
                windows.window_event(id, event);
            }
            windows.run_updates(id);
            let _ = reply.send(Ok(()));
        }
        Request::Diagnostics(reply) => {
            let _ = reply.send(Ok(DiagnosticsReport::default()));
        }
        Request::Close(id, reply) => {
            if windows.window(id).is_none() {
                let _ = reply.send(Err(AutomationError::NoWindow));
                return;
            }
            windows.window_event(id, winit::event::WindowEvent::CloseRequested);
            windows.run_app_updates();
            let outcome = if windows.window(id).is_some() {
                CloseOutcome::KeptOpen
            } else {
                CloseOutcome::Closed
            };
            let _ = reply.send(Ok(outcome));
        }
        Request::Counts(id, reply) => {
            let result = match windows.window(id) {
                None => Err(AutomationError::NoWindow),
                Some(window) => Ok(window.take_counts()),
            };
            let _ = reply.send(result);
        }
        Request::Settle(id, bound, reply) => {
            if windows.window(id).is_none() {
                let _ = reply.send(Err(AutomationError::NoWindow));
                return;
            }
            windows.settle(id, bound, reply);
        }
        Request::Screenshot(id, reply) => {
            let result = match windows.window(id) {
                None => Err(AutomationError::NoWindow),
                Some(window) => window.screenshot().ok_or(AutomationError::Unsupported),
            };
            let _ = reply.send(result);
        }
    }
}

/// The window events a mouse sends to move to `point` and press (`true`) or release `button`
/// there, for each of `presses`, with `modifiers` held: the modifiers change first and are let
/// go after.
pub(crate) fn pointer_window_events(
    point: Point,
    scale: f64,
    button: SyntheticButton,
    modifiers: Modifiers,
    presses: &[bool],
) -> Vec<winit::event::WindowEvent> {
    use winit::event::{ButtonSource, ElementState, PointerSource, WindowEvent};
    let position = dpi::PhysicalPosition::new(point.x * scale, point.y * scale);
    let mut events = Vec::new();
    if !modifiers.is_empty() {
        events.push(modifiers_changed(modifiers));
    }
    events.push(WindowEvent::PointerMoved {
        device_id: None,
        position,
        primary: true,
        source: PointerSource::Mouse,
    });
    events.extend(presses.iter().map(|&pressed| WindowEvent::PointerButton {
        device_id: None,
        state: if pressed {
            ElementState::Pressed
        } else {
            ElementState::Released
        },
        position,
        primary: true,
        button: ButtonSource::Mouse(button.winit()),
        is_macos_activation_click: false,
    }));
    if !modifiers.is_empty() {
        events.push(modifiers_changed(Modifiers::empty()));
    }
    events
}

/// The window event for the keyboard's modifiers becoming `modifiers`.
fn modifiers_changed(modifiers: Modifiers) -> winit::event::WindowEvent {
    winit::event::WindowEvent::ModifiersChanged(winit::event::Modifiers::new(
        crate::headless::to_winit_modifiers(modifiers),
        winit::keyboard::ModifiersKeys::empty(),
    ))
}

/// The window events a keyboard sends for a press and release of `key` at `code` with
/// `modifiers` held: the modifiers change, the key goes down and up, and the modifiers are let go.
pub(crate) fn key_window_events(
    key: &Key,
    code: Code,
    modifiers: Modifiers,
) -> Vec<winit::event::WindowEvent> {
    use winit::event::WindowEvent;
    let key_event = |state| WindowEvent::KeyboardInput {
        device_id: None,
        event: crate::headless::winit_key_event(state, key, code),
        is_synthetic: false,
    };
    let mut events = Vec::new();
    if !modifiers.is_empty() {
        events.push(modifiers_changed(modifiers));
    }
    events.push(key_event(KeyState::Down));
    events.push(key_event(KeyState::Up));
    if !modifiers.is_empty() {
        events.push(modifiers_changed(Modifiers::empty()));
    }
    events
}

/// Converts premultiplied RGBA8 pixels to straight alpha in place.
pub(crate) fn unpremultiply(data: &mut [u8]) {
    for pixel in data.as_chunks_mut::<4>().0 {
        let alpha = pixel[3] as u32;
        if alpha != 0 && alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((*channel as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod diagnostics_tests {
    use std::thread;
    use std::time::Duration;

    use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};

    use super::{DIAGNOSTICS_BOUND, DiagnosticsReport};
    use crate::diagnostics::DiagnosticKind;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::views::Empty;

    /// Two effects that write each other's sources until the run limit skips one, raising one
    /// [`DiagnosticKind::RunLimit`].
    fn run_past_the_limit() {
        let (a, b) = (RwSignal::new(0), RwSignal::new(0));
        let start = RwSignal::new(false);
        Effect::new(move |_| {
            a.get();
            if start.get_untracked() {
                b.update(|v| *v += 1);
            }
        });
        Effect::new(move |_| {
            b.get();
            if start.get_untracked() {
                a.update(|v| *v += 1);
            }
        });
        start.set(true);
        a.update(|v| *v += 1);
    }

    /// Reads the diagnostics from another thread while this one serves the request.
    fn read(harness: &mut HeadlessHarness) -> DiagnosticsReport {
        let handle = harness.automation_handle();
        let caller = thread::spawn(move || futures::executor::block_on(handle.diagnostics()));
        while !caller.is_finished() {
            harness.serve_automation();
            thread::sleep(Duration::from_millis(5));
        }
        caller.join().unwrap().unwrap()
    }

    fn kinds(report: &DiagnosticsReport) -> Vec<DiagnosticKind> {
        report.diagnostics.iter().map(|d| d.kind).collect()
    }

    #[test]
    fn a_diagnostic_raised_in_an_app_serving_automation_is_read_once() {
        let root = TestRoot::new();
        let mut harness = HeadlessHarness::new(root, Empty::new());
        harness.expect_diagnostic(DiagnosticKind::RunLimit);
        harness.automation_handle();
        run_past_the_limit();
        let first = read(&mut harness);
        assert_eq!(
            (kinds(&first), first.dropped),
            (vec![DiagnosticKind::RunLimit], 0)
        );
        assert_eq!(
            read(&mut harness),
            DiagnosticsReport::default(),
            "the second read"
        );
    }

    #[test]
    fn diagnostics_past_the_bound_are_counted_as_dropped() {
        let root = TestRoot::new();
        let mut harness = HeadlessHarness::new(root, Empty::new());
        harness.expect_diagnostic(DiagnosticKind::RunLimit);
        harness.automation_handle();
        for _ in 0..DIAGNOSTICS_BOUND + 3 {
            run_past_the_limit();
        }
        let report = read(&mut harness);
        assert_eq!(
            (report.diagnostics.len(), report.dropped),
            (DIAGNOSTICS_BOUND, 3)
        );
        assert_eq!(
            read(&mut harness),
            DiagnosticsReport::default(),
            "the next read"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{Screenshot, unpremultiply};
    use peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};
    use std::sync::Arc;

    fn image(data: Vec<u8>, format: ImageFormat, alpha_type: ImageAlphaType) -> ImageData {
        ImageData {
            data: Blob::new(Arc::new(data)),
            format,
            alpha_type,
            width: 1,
            height: 2,
        }
    }

    #[test]
    fn a_premultiplied_bgra_image_becomes_straight_rgba() {
        let shot = Screenshot::from_image(&image(
            vec![0, 64, 128, 128, 30, 20, 10, 255],
            ImageFormat::Bgra8,
            ImageAlphaType::AlphaPremultiplied,
        ))
        .unwrap();
        assert_eq!(
            shot,
            Screenshot {
                width: 1,
                height: 2,
                data: vec![255, 128, 0, 128, 10, 20, 30, 255],
            }
        );
    }

    #[test]
    fn a_straight_rgba_image_is_kept_as_it_is() {
        let data = vec![128, 64, 0, 128, 10, 20, 30, 255];
        let shot = Screenshot::from_image(&image(
            data.clone(),
            ImageFormat::Rgba8,
            ImageAlphaType::Alpha,
        ))
        .unwrap();
        assert_eq!(shot.data, data);
    }

    #[test]
    fn an_image_whose_bytes_do_not_match_its_size_is_refused() {
        let shot = Screenshot::from_image(&image(
            vec![0; 7],
            ImageFormat::Rgba8,
            ImageAlphaType::Alpha,
        ));
        assert_eq!(shot, None);
    }

    #[test]
    fn unpremultiply_divides_colour_by_alpha_and_keeps_alpha() {
        let mut data = [
            128, 64, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0, 255, 255, 255, 255,
        ];
        unpremultiply(&mut data);
        assert_eq!(
            data,
            [
                255, 128, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0, 255, 255, 255, 255
            ]
        );
    }
}
