//! Headless harness for UI testing and benchmarking.
//!
//! This module provides utilities for running Floem views without creating
//! an actual window. It allows simulating user interactions and verifying
//! view behavior in tests and benchmarks.
//!
//! # Example
//!
//! ```rust
//! use floem::headless::HeadlessHarness;
//! use floem::prelude::*;
//!
//! let clicks = RwSignal::new(0);
//! let mut harness = HeadlessHarness::open(
//!     move |_| {
//!         Button::new()
//!             .children("Add")
//!             .on_click(move |_| clicks.update(|n| *n += 1))
//!             .style(|s| s.size(100, 40))
//!     },
//!     (100., 40.),
//! );
//!
//! harness.click(50., 20.);
//! assert_eq!(clicks.get(), 1);
//! ```

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;
use std::sync::Arc;

use peniko::kurbo::{Point, Size};

use crate::HeadlessApp;
use crate::context::InteractionState;
use crate::event::path::hit_test;
use crate::event::{Event, ScrollDelta, ScrollPhase, ScrollSource};
use crate::paint::PaintRecord;
use crate::platform::{Duration, Instant};
use crate::style::{Style, StyleSelector};
use crate::view::IntoView;
use crate::view::ViewId;
use crate::views::Empty;
use crate::window::clock::Clock;
use crate::window::current::set_current_root;
use crate::window::handle::{HeadlessConfig, WindowHandle};
use crate::window::mock::MockWindow;
use crate::{ElementId, View, Window};
use ui_events::keyboard::{Code, Key, KeyState, Modifiers};
use winit::window::WindowId;

/// The root of a window, made before its views, for a test that needs the root itself or has its
/// views before it opens a window. Other tests open theirs with [`HeadlessHarness::open`].
///
/// Create it before building the views a `HeadlessHarness` will show, so they
/// join its root and box tree. A view built before it belongs to another root,
/// and attaching it under this one panics.
///
/// # Example
///
/// ```rust,no_run
/// use floem::headless::{TestRoot, HeadlessHarness};
/// use floem::views::{Decorators, Empty};
///
/// let root = TestRoot::new();
/// let view = Empty::new().style(|s| s.size(100.0, 100.0));
/// let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
/// ```
#[derive(Debug, Copy, Clone)]
pub struct TestRoot {
    root_id: ViewId,
}

impl TestRoot {
    /// Create a new test root and set it as the current view.
    ///
    /// After calling this, all views created will use this root's box tree.
    ///
    /// What is asked of the app from now until this root's harness is made, such as a timer or a
    /// new window, is kept for that harness. What was asked before any root was made, with no
    /// harness alive, is dropped when the next harness is made: make the root first.
    pub fn new() -> Self {
        let root_id = ViewId::new_root();
        let now = crate::app::headless::now_here();
        root_id.set_clock(Clock::Held(now));
        set_current_root(root_id);
        crate::app::headless::hold_requests(root_id);
        Self { root_id }
    }

    /// Get the root ViewId.
    pub fn id(&self) -> ViewId {
        self.root_id
    }
}

impl Default for TestRoot {
    fn default() -> Self {
        Self::new()
    }
}

/// Result of an event dispatch operation.
#[derive(Debug, Clone)]
pub struct EventResult {
    /// Whether the event was handled (propagation stopped).
    pub handled: bool,
    /// Whether a pointer event was consumed.
    pub consumed: bool,
}

/// A headless harness for UI testing and benchmarking.
///
/// [`Self::open`] shows a view in a window that has no platform window behind it. The harness
/// then clicks, scrolls and types in it, and reads what it shows.
///
/// Its input runs what it caused. After a change from anywhere else, such as a signal the test
/// writes:
///
/// - [`Self::rebuild`] runs the updates and the layout of this window once, and paints a frame.
/// - [`Self::settle`] repeats that, in every window of the thread's harnesses, until nothing is
///   left to do, and waits for the values other threads are still to send. Use it when the change
///   goes through a thread, a future or another window. It does not move the clock: for a timer
///   or an animation call [`Self::advance_clock`] first.
///
/// Each harness is one window of its thread's [`HeadlessApp`], on floem's
/// own app code: the first harness alive on a thread starts the app, each harness adds its
/// own window, and the last one dropped ends the app. Its pointer, wheel, key and text helpers
/// send the platform's window events, which go through the same handling as a real window's.
///
/// After a pass over its updates that leaves a paint requested, it paints one frame, as a real
/// window does, so a view whose `paint` panics fails the test. The frame's draws are checked and
/// dropped: a view that leaves a clip or a layer pushed, or pops one another view pushed,
/// panics. Look at what a view draws with [`Self::paint_record`], and turn this painting off
/// with [`Self::set_painting`].
///
/// Dropping it closes its window as a real window closes: a
/// [`WindowClosed`](crate::event::listener::WindowClosed) listener runs, and the window's root
/// is no longer the one views are built under, so [`open`](Self::open) another, or make a
/// [`TestRoot`] before building more. A harness dropped while its thread panics runs no listener.
///
/// When dropped, it fails the test on any [diagnostic](crate::diagnostics) raised on its thread
/// while it lived that the test did not expect with [`Self::expect_diagnostic`], unless
/// [`Self::ignore_diagnostics`] turned the check off. A harness's teardown, which stops every
/// effect of its views, is not checked, whether its own or another's on the same thread.
pub struct HeadlessHarness {
    window: WindowId,
    root: ViewId,
    modifiers: Modifiers,
    queues_events: bool,
    keyboard: crate::keyboard_layout::Keyboard,
    diagnostics: Option<crate::diagnostics::DiagnosticsGuard>,
    automation: std::cell::OnceCell<(
        std::sync::Arc<crate::automation::Shared>,
        floem_reactive::DiagnosticHook,
    )>,
}

/// The headless app the harnesses alive on a thread share, and how many there are.
struct HarnessApp {
    app: Option<HeadlessApp>,
    harnesses: usize,
}

impl Drop for HarnessApp {
    fn drop(&mut self) {
        // A harness leaked on a test's panic leaves its window in the app; tearing that window
        // down at thread exit can hang, as `LeakOnPanic` describes.
        if self.harnesses > 0 {
            std::mem::forget(self.app.take());
        }
    }
}

thread_local! {
    static HARNESS_APP: RefCell<Option<HarnessApp>> = const { RefCell::new(None) };
}

/// Whether a harness is alive on this thread.
pub(crate) fn harness_alive_here() -> bool {
    HARNESS_APP.with_borrow(Option::is_some)
}

fn with_app<R>(f: impl FnOnce(&mut HeadlessApp) -> R) -> R {
    HARNESS_APP.with_borrow_mut(|slot| {
        f(slot
            .as_mut()
            .and_then(|shared| shared.app.as_mut())
            .expect("a harness's app runs while the harness lives"))
    })
}

const WINDOW_CLOSED: &str = "the harness's window is closed";

fn run_updates(window: &mut WindowHandle) {
    window.process_scheduled_updates();
    window.process_update_no_paint();
}

impl HeadlessHarness {
    /// Opens a window of `size` that shows the view `view` makes, as
    /// [`Window::open`](crate::Window::open) does in an app. The view's function is given the
    /// window.
    ///
    /// # Example
    ///
    /// ```rust
    /// use floem::headless::HeadlessHarness;
    /// use floem::prelude::*;
    ///
    /// let name = RwSignal::new("Ada");
    /// let mut harness = HeadlessHarness::open(move |_| Label::new(move || name.get()), (200., 100.));
    /// harness.clear_paint_request();
    ///
    /// name.set("Grace");
    /// harness.rebuild();
    /// assert!(harness.paint_requested());
    /// ```
    ///
    /// # Panics
    ///
    /// If `view` panics. The window is closed first, so the thread can open another.
    pub fn open<V: IntoView + 'static>(
        view: impl FnOnce(Window) -> V,
        size: impl Into<Size>,
    ) -> Self {
        let root = TestRoot::new().id();
        let size = size.into();
        let window = Arc::new(MockWindow::with_size(size.width as u32, size.height as u32));
        let window_id = winit::window::Window::id(&*window);
        let mut panicked = None;
        let harness = Self::from_window(root, || {
            let build = || match catch_unwind(AssertUnwindSafe(|| {
                view(Window::from(window_id)).into_any()
            })) {
                Ok(view) => view,
                Err(panic) => {
                    panicked = Some(panic);
                    crate::app::headless::drop_requests(root);
                    Empty::new().into_any()
                }
            };
            WindowHandle::new_headless_on(
                root,
                build,
                window,
                size,
                1.0,
                false,
                HeadlessConfig::default(),
            )
        });
        if let Some(panic) = panicked {
            drop(harness);
            resume_unwind(panic);
        }
        harness
    }

    /// Create a new headless harness with the given root view.
    ///
    /// The view will be set up with default size (800x600) and scale (1.0).
    ///
    /// A lazy view (`Box<dyn Fn() -> V>`) is built inside the window's scope, so what it makes
    /// ends when the harness drops. A view built before it is handed over keeps what it made in
    /// the scope it was built in.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use floem::headless::{TestRoot, HeadlessHarness};
    /// use floem::views::{Decorators, Empty};
    ///
    /// let root = TestRoot::new();
    /// let view = Empty::new().style(|s| s.size(100.0, 100.0));
    /// let harness = HeadlessHarness::new(root, view);
    /// ```
    pub fn new(root: TestRoot, view: impl IntoView) -> Self {
        Self::new_with_size(root, view, 800.0, 600.0)
    }

    /// Create a new headless harness with the given root view and window size.
    ///
    /// Use this when you need to create views before creating the harness.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use floem::headless::{TestRoot, HeadlessHarness};
    /// use floem::views::{Decorators, Empty};
    ///
    /// let root = TestRoot::new();
    /// let view = Empty::new().style(|s| s.size(100.0, 100.0));
    /// let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    /// ```
    pub fn new_with_size(root: TestRoot, view: impl IntoView, width: f64, height: f64) -> Self {
        let size = Size::new(width, height);
        let root = root.id();
        Self::from_window(root, || WindowHandle::new_headless(root, view, size, 1.0))
    }

    /// Starts this thread's harness app, unless it runs already.
    ///
    /// # Panics
    ///
    /// If a [`HeadlessApp`] runs on this thread.
    fn start_app_here(root: ViewId) {
        HARNESS_APP.with_borrow_mut(|slot| {
            slot.get_or_insert_with(|| {
                assert!(
                    !crate::app::headless_app_runs_here(),
                    "a HeadlessHarness cannot start on a thread where a HeadlessApp runs"
                );
                let now = match root.clock() {
                    Clock::Held(at) => at,
                    Clock::System => Instant::now(),
                };
                HarnessApp {
                    app: Some(HeadlessApp::start_for_harnesses(now)),
                    harnesses: 0,
                }
            });
        });
    }

    /// Starts the app, then builds the window with `build` and adopts it.
    pub(crate) fn from_window(root: ViewId, build: impl FnOnce() -> WindowHandle) -> Self {
        // The app must run before the window's first update, which can raise app updates.
        Self::start_app_here(root);
        let window_handle = build();
        let window = window_handle.window_id();
        let asked_from = root.now();
        HARNESS_APP.with_borrow_mut(|slot| {
            let shared = slot.as_mut().expect("the harness app runs");
            shared.harnesses += 1;
            if let Some(app) = shared.app.as_mut() {
                app.adopt_window(window_handle);
            }
        });
        crate::app::headless::release_requests(root, asked_from);
        Self {
            window,
            root,
            modifiers: Modifiers::empty(),
            queues_events: false,
            keyboard: Default::default(),
            diagnostics: Some(crate::diagnostics::DiagnosticsGuard::for_harness()),
            automation: std::cell::OnceCell::new(),
        }
    }

    /// Runs `f` on the harness's window.
    ///
    /// # Panics
    ///
    /// If the app has closed the window.
    pub(crate) fn with_window<R>(&self, f: impl FnOnce(&mut WindowHandle) -> R) -> R {
        with_app(|app| f(app.window_mut(self.window).expect(WINDOW_CLOSED)))
    }

    /// The work the window and this thread did since the previous read, through the harness or
    /// an [`AutomationHandle`](crate::automation::AutomationHandle). Each read starts the next
    /// count at zero.
    pub fn counts(&self) -> crate::automation::WorkCounts {
        self.with_window(WindowHandle::take_counts)
    }

    /// Whether the app has closed the harness's window: a close request nothing prevented,
    /// `Window::close` or `Application::quit`. Input, a frame or a read of its views then panics.
    pub fn is_window_closed(&self) -> bool {
        with_app(|app| app.window_mut(self.window).is_none())
    }

    fn assert_open(&self) {
        assert!(!self.is_window_closed(), "{WINDOW_CLOSED}");
    }

    /// Resizes the window to `width` by `height` logical pixels, as the platform's resize event
    /// does, then runs the window's pending updates and the app's queued work.
    ///
    /// The event carries whole physical pixels, so a size that is not whole at the window's OS
    /// scale rounds to the nearest one that is.
    pub fn set_size(&mut self, width: f64, height: f64) -> &mut Self {
        let os_scale = self.with_window(|window| window.window_state.os_scale);
        let size = dpi::LogicalSize::new(width, height).to_physical(os_scale);
        self.send(winit::event::WindowEvent::SurfaceResized(size));
        self
    }

    /// Sets the window's OS scale factor and keeps its logical size, as the platform does: a
    /// scale event, then a resize event with that size at the new scale, rounded as
    /// [`Self::set_size`] rounds. Each is followed by the window's pending updates and the app's
    /// queued work.
    pub fn set_scale(&mut self, scale: f64) -> &mut Self {
        let size = self.with_window(|window| window.window_state.root_size);
        self.send(winit::event::WindowEvent::ScaleFactorChanged {
            scale_factor: scale,
            surface_size_writer: winit::event::SurfaceSizeWriter::new(std::sync::Weak::new()),
        });
        self.set_size(size.width, size.height)
    }

    /// Moves the time animations and style transitions read forward by `by`, for every window
    /// of the thread's harnesses. That time stands still otherwise, however long the test takes.
    ///
    /// On the way it runs the timers that fall due and the frames each window asks for, a 60th of
    /// a second apart, in the order of their times, as
    /// [`HeadlessApp::advance_clock`](crate::HeadlessApp::advance_clock) says.
    pub fn advance_clock(&mut self, by: Duration) {
        with_app(|app| app.advance_clock(by));
    }

    /// Repeats floem's work until none is left, as [`crate::settle`] describes, waiting at most
    /// [`DEFAULT_SETTLE_BOUND`](crate::settle::DEFAULT_SETTLE_BOUND). It does not move the
    /// clock: a timer or animation not yet due is not pending. It runs every window of the
    /// thread's harnesses.
    pub fn settle(&mut self) -> Result<(), crate::settle::SettleError> {
        self.settle_within(crate::settle::DEFAULT_SETTLE_BOUND)
    }

    /// [`Self::settle`], failing with what is still pending once `bound` has passed.
    pub fn settle_within(&mut self, bound: Duration) -> Result<(), crate::settle::SettleError> {
        with_app(|app| app.settle_within(bound))
    }

    /// Expects at least one diagnostic of `kind` before the harness is dropped. See
    /// [`DiagnosticsGuard::expect`](crate::diagnostics::DiagnosticsGuard::expect).
    pub fn expect_diagnostic(&mut self, kind: crate::diagnostics::DiagnosticKind) -> &mut Self {
        if let Some(guard) = &mut self.diagnostics {
            guard.expect(kind);
        }
        self
    }

    /// Expects a diagnostic of `kind` naming the site at `file:line`. See
    /// [`DiagnosticsGuard::expect_at`](crate::diagnostics::DiagnosticsGuard::expect_at).
    pub fn expect_diagnostic_at(
        &mut self,
        kind: crate::diagnostics::DiagnosticKind,
        file: &str,
        line: u32,
    ) -> &mut Self {
        if let Some(guard) = &mut self.diagnostics {
            guard.expect_at(kind, file, line);
        }
        self
    }

    /// Turns off the check of the diagnostics raised while the harness lives.
    pub fn ignore_diagnostics(&mut self) -> &mut Self {
        if let Some(guard) = &mut self.diagnostics {
            guard.ignore();
        }
        self
    }

    /// Run all passes: style → layout → compute_layout.
    ///
    /// This must be called after any changes to view styles or structure
    /// for events to be dispatched correctly.
    ///
    /// Then paints one frame if a paint was requested. An event's own updates run and paint
    /// without this.
    pub fn rebuild(&mut self) {
        self.process_update_no_paint();
        // process a second time to handle updates after processing deferred updates
        self.process_update_no_paint();
        self.with_window(WindowHandle::paint_headless_frame);
    }

    /// process update messages
    ///
    /// this can be used so that style requests can be integrated into the window state without restyling
    #[doc(hidden)]
    pub fn process_update_messages(&mut self) {
        self.with_window(|window| window.process_update_messages());
    }

    /// Run pending reactive effects and process all updates, without painting. A paint they
    /// request is painted by the next update that paints, such as [`Self::rebuild`] or
    /// [`Self::settle`]; [`Self::paint_requested`] says whether one is.
    #[doc(hidden)]
    pub fn process_update_no_paint(&mut self) {
        self.with_window(run_updates);
    }

    /// Whether the events sent from now on come in a burst, with no update between them. What
    /// runs the updates, such as [`Self::rebuild`], runs those of all of them.
    #[doc(hidden)]
    pub fn queue_events(&mut self, queue: bool) {
        self.queues_events = queue;
    }

    /// Get the root view ID.
    pub fn root_id(&self) -> ViewId {
        self.root
    }

    /// Returns the `winit::window::WindowId` of the underlying headless window.
    pub fn window_id(&self) -> winit::window::WindowId {
        self.window
    }

    /// Dispatch an event to the view tree.
    ///
    /// The event goes straight to the window, without the platform's translation, then the
    /// update passes and the app's work that follows run as after a window event.
    pub fn dispatch_event(&mut self, event: Event) -> EventResult {
        self.assert_open();
        with_app(|app| {
            if let Some(window) = app.window_mut(self.window) {
                window.input(event);
                if self.queues_events {
                    return;
                }
                run_updates(window);
            }
            app.pump();
            self.after_event(app);
        });
        EventResult {
            handled: true,
            consumed: false,
        }
    }

    /// Sends a platform window event to the window, as a real window's event loop delivers it.
    pub(crate) fn send(&mut self, event: winit::event::WindowEvent) -> EventResult {
        self.clone_send(event)
    }

    /// The update passes a real window runs when it next paints, then the frame, then the app's
    /// work they queue.
    fn after_event(&self, app: &mut HeadlessApp) {
        if self.queues_events {
            return;
        }
        if let Some(window) = app.window_mut(self.window) {
            run_updates(window);
            #[cfg(test)]
            if window.show_pending_context_menu() {
                run_updates(window);
            }
            window.paint_headless_frame();
        }
        app.pump();
    }

    /// The window's scale from logical to physical pixels.
    fn scale(&self) -> f64 {
        self.with_window(|window| window.window_state.effective_scale())
    }

    fn physical(&self, x: f64, y: f64) -> dpi::PhysicalPosition<f64> {
        let scale = self.scale();
        dpi::PhysicalPosition::new(x * scale, y * scale)
    }

    /// An [`AutomationHandle`](crate::automation::AutomationHandle) for this harness's window.
    ///
    /// The harness has no event loop: calls from other threads wait until
    /// [`Self::serve_automation`] answers them, and fail with
    /// [`AutomationError::Closed`](crate::automation::AutomationError::Closed) once the harness
    /// is dropped. A screenshot is not supported.
    pub fn automation_handle(&self) -> crate::automation::AutomationHandle {
        let (shared, _) = self.automation.get_or_init(|| {
            let shared = crate::automation::Shared::new(|| {});
            let hook = crate::automation::collect_diagnostics(&shared);
            (shared, hook)
        });
        crate::automation::AutomationHandle::from_shared(shared.clone())
    }

    /// Answers the requests queued on [`Self::automation_handle`] so far, in order, running the
    /// update passes that follow each action or input.
    pub fn serve_automation(&mut self) {
        if let Some(shared) = self.automation.get().map(|(shared, _)| shared.clone()) {
            with_app(|app| {
                crate::automation::serve(
                    &shared,
                    &mut HarnessWindow {
                        app,
                        window: self.window,
                    },
                );
            });
        }
    }

    fn mouse_move(&self, x: f64, y: f64) -> winit::event::WindowEvent {
        winit::event::WindowEvent::PointerMoved {
            device_id: None,
            position: self.physical(x, y),
            primary: true,
            source: winit::event::PointerSource::Mouse,
        }
    }

    pub(crate) fn mouse_button(
        &self,
        x: f64,
        y: f64,
        state: winit::event::ElementState,
        button: winit::event::MouseButton,
    ) -> EventResult {
        self.clone_send(self.mouse_move(x, y));
        self.clone_send(winit::event::WindowEvent::PointerButton {
            device_id: None,
            state,
            position: self.physical(x, y),
            primary: true,
            button: winit::event::ButtonSource::Mouse(button),
            is_macos_activation_click: false,
        })
    }

    /// Sends a platform window event to the window, as a real window's event loop delivers it,
    /// for helpers that hold `&self`.
    fn clone_send(&self, event: winit::event::WindowEvent) -> EventResult {
        self.assert_open();
        with_app(|app| {
            if self.queues_events {
                app.deliver_window_event(self.window, event);
            } else {
                app.send_window_event(self.window, event);
            }
            self.after_event(app);
        });
        EventResult {
            handled: true,
            consumed: false,
        }
    }

    /// Simulate a pointer down event at the given position: the mouse moves there, then its
    /// primary button is pressed.
    pub fn pointer_down(&mut self, x: f64, y: f64) -> EventResult {
        self.mouse_button(
            x,
            y,
            winit::event::ElementState::Pressed,
            winit::event::MouseButton::Left,
        )
    }

    /// Simulate a pointer up event at the given position: the mouse moves there, then its
    /// primary button is released.
    pub fn pointer_up(&mut self, x: f64, y: f64) -> EventResult {
        self.mouse_button(
            x,
            y,
            winit::event::ElementState::Released,
            winit::event::MouseButton::Left,
        )
    }

    /// Simulate a pointer move event to the given position.
    pub fn pointer_move(&mut self, x: f64, y: f64) -> EventResult {
        let event = self.mouse_move(x, y);
        self.send(event)
    }

    /// Simulate the pointer leaving the window.
    pub fn pointer_leave(&mut self) -> EventResult {
        self.send(winit::event::WindowEvent::PointerLeft {
            device_id: None,
            position: None,
            primary: true,
            kind: winit::event::PointerKind::Mouse,
        })
    }

    /// Simulate a click (pointer down + pointer up) at the given position.
    ///
    /// As with a real mouse, a click at the same place within the double-click time of the last
    /// one counts as its second click.
    pub fn click(&mut self, x: f64, y: f64) -> EventResult {
        self.pointer_down(x, y);
        self.pointer_up(x, y)
    }

    /// Simulate a double click at the given position: two clicks, the second counted as a
    /// double click.
    pub fn double_click(&mut self, x: f64, y: f64) -> EventResult {
        self.click(x, y);
        self.click(x, y)
    }

    /// Simulate a secondary (right) click at the given position.
    pub fn secondary_click(&mut self, x: f64, y: f64) -> EventResult {
        self.mouse_button(
            x,
            y,
            winit::event::ElementState::Pressed,
            winit::event::MouseButton::Right,
        );
        self.mouse_button(
            x,
            y,
            winit::event::ElementState::Released,
            winit::event::MouseButton::Right,
        )
    }

    /// Sends the modifiers change a keyboard sends before a key with `modifiers` held, if they
    /// differ from those held now.
    fn hold(&mut self, modifiers: Modifiers) {
        if modifiers != self.modifiers {
            self.modifiers = modifiers;
            self.send(winit::event::WindowEvent::ModifiersChanged(
                winit::event::Modifiers::new(
                    to_winit_modifiers(modifiers),
                    winit::keyboard::ModifiersKeys::empty(),
                ),
            ));
        }
    }

    fn key(&mut self, state: KeyState, key: Key, code: Code, modifiers: Modifiers) -> EventResult {
        self.hold(modifiers);
        self.send(winit::event::WindowEvent::KeyboardInput {
            device_id: None,
            event: winit_key_event(state, &key, code),
            is_synthetic: false,
        })
    }

    /// Simulate a key press with `key`, `code` and `modifiers` held, sent as a keyboard sends it
    /// to the window: the modifiers change, if any, then the key.
    ///
    /// The key without modifiers is `key` itself.
    pub fn key_down(&mut self, key: Key, code: Code, modifiers: Modifiers) -> EventResult {
        self.key(KeyState::Down, key, code, modifiers)
    }

    /// Simulate a key release, as [`Self::key_down`] presses a key.
    pub fn key_up(&mut self, key: Key, code: Code, modifiers: Modifiers) -> EventResult {
        self.key(KeyState::Up, key, code, modifiers)
    }

    /// Simulate a key press and release.
    ///
    /// Space or Enter on a focused view activates it, as real input does.
    pub fn key_press(&mut self, key: Key, code: Code, modifiers: Modifiers) -> EventResult {
        self.key_down(key.clone(), code, modifiers);
        self.key_up(key, code, modifiers)
    }

    /// Sets the layout and OS that [`Self::physical_key_down`] types on. Until set it is US on
    /// the host OS. Only the key events change; floem's own per-OS code still follows the host.
    pub fn set_keyboard(&mut self, keyboard: crate::keyboard_layout::Keyboard) {
        self.keyboard = keyboard;
    }

    fn physical_key(&mut self, state: KeyState, code: Code, modifiers: Modifiers) -> EventResult {
        let keyboard = self.keyboard;
        let events = self
            .with_window(|window| window.simulated_key_events(keyboard, code, modifiers, state));
        self.modifiers = modifiers;
        let mut result = EventResult {
            handled: false,
            consumed: false,
        };
        for event in events {
            result = self.send(event);
        }
        result
    }

    /// Simulate the physical key at `code` going down with `modifiers` held, as the keyboard
    /// set by [`Self::set_keyboard`] reports it: the modifiers change, then the key event that
    /// layout gives on that OS, or its IME events while the focused view allows IME and the OS
    /// routes a dead key through IME. A dead key composes with the next key.
    pub fn physical_key_down(&mut self, code: Code, modifiers: Modifiers) -> EventResult {
        self.physical_key(KeyState::Down, code, modifiers)
    }

    /// Simulate the physical key at `code` going up, as [`Self::physical_key_down`] presses it.
    pub fn physical_key_up(&mut self, code: Code, modifiers: Modifiers) -> EventResult {
        self.physical_key(KeyState::Up, code, modifiers)
    }

    /// Simulate a physical key press and release, as [`Self::physical_key_down`] describes.
    pub fn physical_key_press(&mut self, code: Code, modifiers: Modifiers) -> EventResult {
        self.physical_key_down(code, modifiers);
        self.physical_key_up(code, modifiers)
    }

    /// Simulate text entry: `text` as one IME commit, routed to the focused view.
    pub fn type_text(&mut self, text: &str) -> EventResult {
        self.send(winit::event::WindowEvent::Ime(winit::event::Ime::Commit(
            text.to_string(),
        )))
    }

    fn touch(&self, state: Option<winit::event::ElementState>, x: f64, y: f64) -> EventResult {
        let finger_id = winit::event::FingerId::from_raw(1);
        let position = self.physical(x, y);
        self.clone_send(match state {
            None => winit::event::WindowEvent::PointerMoved {
                device_id: None,
                position,
                primary: true,
                source: winit::event::PointerSource::Touch {
                    finger_id,
                    force: None,
                },
            },
            Some(state) => winit::event::WindowEvent::PointerButton {
                device_id: None,
                state,
                position,
                primary: true,
                button: winit::event::ButtonSource::Touch {
                    finger_id,
                    force: None,
                },
                is_macos_activation_click: false,
            },
        })
    }

    /// Simulate a touch down event at the given position.
    ///
    /// Touch pointers automatically get implicit capture per W3C Pointer Events spec.
    pub fn touch_down(&mut self, x: f64, y: f64) -> EventResult {
        self.touch(Some(winit::event::ElementState::Pressed), x, y)
    }

    /// Simulate a touch up event at the given position.
    pub fn touch_up(&mut self, x: f64, y: f64) -> EventResult {
        self.touch(Some(winit::event::ElementState::Released), x, y)
    }

    /// Simulate a touch move event to the given position.
    pub fn touch_move(&mut self, x: f64, y: f64) -> EventResult {
        self.touch(None, x, y)
    }

    /// Simulate a tap (touch down + touch up) at the given position.
    pub fn tap(&mut self, x: f64, y: f64) -> EventResult {
        self.touch_down(x, y);
        self.touch_up(x, y)
    }

    /// Sends one wheel event at the given position: the mouse moves there, then the wheel turns.
    ///
    /// A listener of [`PointerWheel`](crate::event::listener::PointerWheel) gets `delta`, `phase`
    /// and `source` as they are, but for a held Shift, which turns a wheel sideways. `delta` has
    /// the system's sign: negative scrolls down. Its pixels are physical ones and its lines are
    /// lines, not notches of a wheel.
    ///
    /// ```
    /// use floem::dpi::PhysicalPosition;
    /// use floem::event::{ScrollDelta, ScrollPhase, ScrollSource};
    /// use floem::headless::HeadlessHarness;
    /// use floem::prelude::*;
    ///
    /// let list = || Scroll::new(Empty::new().style(|s| s.size(100.0, 1000.0)));
    /// let mut harness = HeadlessHarness::open(|_| list(), (100.0, 100.0));
    /// let line = ScrollDelta::LineDelta(0.0, -1.0);
    /// harness.wheel(50.0, 50.0, line, ScrollPhase::Moved, ScrollSource::Wheel);
    /// let pixels = ScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -12.5));
    /// harness.wheel(50.0, 50.0, pixels, ScrollPhase::Started, ScrollSource::Touchpad);
    /// ```
    pub fn wheel(
        &mut self,
        x: f64,
        y: f64,
        delta: ScrollDelta,
        phase: ScrollPhase,
        source: ScrollSource,
    ) -> EventResult {
        self.send(self.mouse_move(x, y));
        with_app(|app| {
            let window = app.window_mut(self.window).expect(WINDOW_CLOSED);
            window.simulated_wheel(delta, phase, source);
            self.after_event(app);
        });
        EventResult {
            handled: true,
            consumed: false,
        }
    }

    /// Simulate a scroll wheel event at the given position: the mouse moves there, then the
    /// wheel turns.
    ///
    /// `delta_x` and `delta_y` are the scroll amounts in pixels.
    /// These are raw scroll deltas - the scroll view negates them internally.
    /// Typically: negative `delta_y` = scroll down (see lower content).
    ///
    /// Each call is a gesture of its own: scroll an inner view to its end, scroll once more, and the
    /// view around it moves. The events of [`wheel`](Self::wheel) can belong to one gesture.
    pub fn scroll(&mut self, x: f64, y: f64, delta_x: f64, delta_y: f64) -> EventResult {
        let delta = ScrollDelta::PixelDelta(dpi::PhysicalPosition::new(delta_x, delta_y));
        self.gesture_of_its_own(x, y, delta)
    }

    /// Sends a wheel event that belongs to no gesture before it or after it.
    fn gesture_of_its_own(&mut self, x: f64, y: f64, delta: ScrollDelta) -> EventResult {
        self.with_window(|window| window.window_state.gestures = Default::default());
        let result = self.wheel(x, y, delta, ScrollPhase::Moved, ScrollSource::Wheel);
        if !self.is_window_closed() {
            self.with_window(|window| window.window_state.gestures = Default::default());
        }
        result
    }

    /// Simulate scrolling down (to see lower content).
    ///
    /// `amount` is how many pixels to scroll down (positive value).
    pub fn scroll_down(&mut self, x: f64, y: f64, amount: f64) -> EventResult {
        // Negative delta because scroll view negates it
        self.scroll(x, y, 0.0, -amount)
    }

    /// Simulate scrolling up (to see higher content).
    ///
    /// `amount` is how many pixels to scroll up (positive value).
    pub fn scroll_up(&mut self, x: f64, y: f64, amount: f64) -> EventResult {
        // Positive delta because scroll view negates it
        self.scroll(x, y, 0.0, amount)
    }

    /// Simulate scrolling right (to see content further right).
    ///
    /// `amount` is how many pixels to scroll right (positive value).
    pub fn scroll_right(&mut self, x: f64, y: f64, amount: f64) -> EventResult {
        self.scroll(x, y, -amount, 0.0)
    }

    /// Simulate scrolling left (to see content further left).
    ///
    /// `amount` is how many pixels to scroll left (positive value).
    pub fn scroll_left(&mut self, x: f64, y: f64, amount: f64) -> EventResult {
        self.scroll(x, y, amount, 0.0)
    }

    /// Simulate a line-based scroll wheel event at the given position.
    ///
    /// `lines_x` and `lines_y` are the number of lines to scroll.
    /// A line goes 40 logical pixels for a view that gives no line height of its own, on every
    /// system. It is a line, not a notch of the wheel, which is 3 lines on Linux and what the user
    /// has set on Windows.
    ///
    /// The content is where the wheel takes it when this returns, though it glides there in a
    /// window. The clock does not move. After [`wheel`](Self::wheel) it glides as the clock moves.
    pub fn scroll_lines(&mut self, x: f64, y: f64, lines_x: f32, lines_y: f32) -> EventResult {
        self.with_window(|window| window.window_state.wheel_jumps = true);
        let delta = ScrollDelta::LineDelta(lines_x, lines_y);
        let result = self.gesture_of_its_own(x, y, delta);
        if !self.is_window_closed() {
            self.with_window(|window| window.window_state.wheel_jumps = false);
        }
        result
    }

    /// Find the visual id at the given position (hit test).
    pub fn element_id_at(&self, x: f64, y: f64) -> Option<ElementId> {
        self.assert_open();
        hit_test(self.root_id(), Point::new(x, y)).and_then(|v| v.last().copied())
    }

    /// Check if a view is currently in the "active" state
    /// active: pointer down and not up with the pointer in the element either by
    ///   1: remaining in or
    ///   2: returning into the element
    /// or keyboard trigger is down).
    pub fn is_active(&self, id: impl Into<ElementId>) -> bool {
        self.with_window(|window| window.window_state.is_active(id))
    }

    /// Check if a view is currently hovered.
    pub fn is_hovered(&self, id: impl Into<ElementId>) -> bool {
        self.with_window(|window| window.window_state.is_hovered(id))
    }

    /// Check if a view is currently focused.
    pub fn is_focused(&self, id: impl Into<ElementId>) -> bool {
        self.with_window(|window| window.window_state.is_focused(id))
    }

    #[cfg(test)]
    pub(crate) fn is_ime_allowed(&self) -> bool {
        self.with_window(|window| window.ime_allowed)
    }

    /// Check if a view has pointer capture.
    pub fn has_capture(&self, id: impl Into<ElementId>) -> bool {
        self.with_window(|window| window.window_state.has_capture(id))
    }

    /// Get the current interaction state for a view.
    ///
    /// This returns the same state used during style computation to determine
    /// which style selectors (hover, active, focused, etc.) apply to the view.
    pub fn interaction_state(&mut self, id: impl Into<ElementId>) -> InteractionState {
        let id: ElementId = id.into();
        let view_id = id.owning_id();
        self.with_window(|window| {
            crate::style::StyleCx::get_interact_state(&window.window_state, view_id)
        })
    }

    /// Check if a view has styles defined for the given selector.
    ///
    /// For example, `has_style_for_selector(id, StyleSelector::Active)` returns true
    /// if the view has an `:active` style defined.
    pub fn has_style_for_selector(&mut self, id: ViewId, selector: StyleSelector) -> bool {
        self.with_window(|window| window.window_state.has_style_for_sel(id, selector))
    }

    /// Get the computed style for a view.
    ///
    /// This returns a clone of the fully computed style after all style passes have run.
    /// Use this to verify that style changes (e.g., from :active or :hover selectors)
    /// are being applied correctly.
    ///
    /// # Example
    /// ```rust,ignore
    /// use floem::style::Background;
    ///
    /// harness.pointer_down(50.0, 50.0);
    /// let style = harness.computed_style(id);
    /// let bg = style.get(Background);
    /// assert!(bg.is_some(), "Background should be set when :active");
    /// ```
    pub fn computed_style(&self, id: ViewId) -> Style {
        self.assert_open();
        id.state().borrow().computed_style.clone()
    }

    /// Trigger a style recalculation pass.
    ///
    /// This runs the full process_update cycle which includes style recalculation.
    /// With the headless WindowHandle, this is typically called automatically
    /// after event dispatch, but can be called manually if needed.
    #[doc(hidden)]
    pub fn recompute_styles(&mut self) {
        self.with_window(|window| {
            window.process_update_no_paint();
            window.paint_headless_frame();
        });
    }

    /// Request style recalculation for views with Active selector, then recompute.
    ///
    /// This simulates the full pointer-up flow:
    /// 1. Run style recalculation via process_update
    #[doc(hidden)]
    pub fn process_pointer_up_styles(&mut self) {
        // requests for style updates caused by mouse events are handled in the event code

        // Run full update cycle
        self.with_window(|window| {
            window.process_update_no_paint();
            window.paint_headless_frame();
        });
    }

    /// Turns off the frame a pass over the window's updates paints when a paint was requested, or
    /// turns it on again. It is on when the harness is made. A benchmark that times updates turns
    /// it off. A paint requested meanwhile is painted by the next pass once it is on. Other
    /// windows, of other harnesses or opened by the app, keep painting.
    pub fn set_painting(&mut self, on: bool) -> &mut Self {
        self.with_window(|window| window.paints_headless_frames = on);
        self
    }

    /// Whether a paint was requested since the last [`Self::clear_paint_request`], whether or not
    /// an update has painted a frame for it.
    ///
    /// With [`Self::clear_paint_request`] it tells whether a change paints:
    ///
    /// ```rust
    /// # use floem::headless::HeadlessHarness;
    /// # use floem::prelude::*;
    /// let (shown, unseen) = (RwSignal::new(1), RwSignal::new(1));
    /// let mut harness = HeadlessHarness::open(move |_| Label::new(move || shown.get()), (200., 100.));
    ///
    /// harness.rebuild();
    /// harness.clear_paint_request();
    /// unseen.set(2);
    /// harness.rebuild();
    /// assert!(!harness.paint_requested());
    ///
    /// shown.set(2);
    /// harness.rebuild();
    /// assert!(harness.paint_requested());
    /// ```
    pub fn paint_requested(&self) -> bool {
        self.with_window(|window| window.paint_requested())
    }

    /// Clear the paint request flag.
    ///
    /// Call it before a change, and ask [`Self::paint_requested`] after it, to test whether the
    /// change paints. A paint requested and not yet painted is cancelled.
    pub fn clear_paint_request(&mut self) {
        self.with_window(WindowHandle::clear_paint_request);
    }

    /// Check if a view has pending style changes.
    #[doc(hidden)]
    pub fn has_pending_style_change(&self, id: ViewId) -> bool {
        self.with_window(|window| window.window_state.style_dirty.contains_key(&id))
    }

    /// Check if there are scheduled updates for the next frame.
    ///
    /// This is useful for testing transitions, which schedule style updates
    /// to animate across frames.
    #[doc(hidden)]
    pub fn has_scheduled_updates(&self) -> bool {
        self.with_window(|window| !window.window_state.scheduled_updates.is_empty())
    }

    /// Check if a view is in the style_dirty set.
    ///
    /// Views in this set will be processed during the next style pass.
    #[doc(hidden)]
    pub fn is_style_dirty(&self, id: ViewId) -> bool {
        self.with_window(|window| window.window_state.style_dirty.contains_key(&id))
    }

    /// `id`'s [`ViewId::layout_rect_in_parent`].
    pub fn layout_rect_in_parent(&self, id: ViewId) -> peniko::kurbo::Rect {
        self.assert_open();
        id.layout_rect_in_parent()
    }

    /// `id`'s [`ViewId::size`].
    pub fn size(&self, id: ViewId) -> Option<Size> {
        self.assert_open();
        id.size()
    }

    /// The view behind `id`.
    pub fn view(&self, id: ViewId) -> Rc<RefCell<Box<dyn View + 'static>>> {
        self.assert_open();
        id.view()
    }

    /// `id`'s [`ViewId::content_rect_in_parent`].
    pub fn content_rect_in_parent(&self, id: ViewId) -> peniko::kurbo::Rect {
        self.assert_open();
        id.content_rect_in_parent()
    }

    // ========================================================================
    // Paint
    // ========================================================================

    /// Paint one frame, including overlays and the drag preview, and return its draws in paint
    /// order.
    ///
    /// The draws are those tiny-skia would receive, whatever backend the build enables.
    ///
    /// # Example
    /// ```rust,ignore
    /// let record = harness.paint_record();
    /// // Views in the order they were painted, back to front.
    /// let order = record.paint_order();
    /// ```
    ///
    /// # Panics
    ///
    /// If a view leaves a clip or a layer pushed at the end of the frame, or pops one another view
    /// pushed.
    pub fn paint_record(&mut self) -> PaintRecord {
        self.with_window(WindowHandle::record_frame)
    }

    /// Trigger a paint operation (without returning the image).
    ///
    /// This runs the full paint cycle including overlays and drag overlay.
    pub fn paint(&mut self) {
        self.with_window(|window| window.paint());
    }
}

/// The winit key event a keyboard sends for `key` at `code`, its key without modifiers `key`
/// itself.
pub(crate) fn winit_key_event(state: KeyState, key: &Key, code: Code) -> winit::event::KeyEvent {
    let logical_key = to_winit_key(key);
    let text = match &logical_key {
        winit::keyboard::Key::Character(c) => Some(c.clone()),
        _ => None,
    };
    winit::event::KeyEvent {
        physical_key: winit::keyboard::PhysicalKey::Code(code),
        logical_key: logical_key.clone(),
        text: text.clone(),
        location: key_location(code),
        state: match state {
            KeyState::Down => winit::event::ElementState::Pressed,
            KeyState::Up => winit::event::ElementState::Released,
        },
        repeat: false,
        text_with_all_modifiers: text,
        key_without_modifiers: logical_key,
    }
}

/// The location a keyboard reports for the key at `code`.
fn key_location(code: Code) -> winit::keyboard::KeyLocation {
    use winit::keyboard::KeyLocation;
    match code {
        Code::ShiftLeft | Code::ControlLeft | Code::AltLeft | Code::MetaLeft => KeyLocation::Left,
        Code::ShiftRight | Code::ControlRight | Code::AltRight | Code::MetaRight => {
            KeyLocation::Right
        }
        Code::Numpad0
        | Code::Numpad1
        | Code::Numpad2
        | Code::Numpad3
        | Code::Numpad4
        | Code::Numpad5
        | Code::Numpad6
        | Code::Numpad7
        | Code::Numpad8
        | Code::Numpad9
        | Code::NumpadAdd
        | Code::NumpadBackspace
        | Code::NumpadClear
        | Code::NumpadClearEntry
        | Code::NumpadComma
        | Code::NumpadDecimal
        | Code::NumpadDivide
        | Code::NumpadEnter
        | Code::NumpadEqual
        | Code::NumpadHash
        | Code::NumpadMemoryAdd
        | Code::NumpadMemoryClear
        | Code::NumpadMemoryRecall
        | Code::NumpadMemoryStore
        | Code::NumpadMemorySubtract
        | Code::NumpadMultiply
        | Code::NumpadParenLeft
        | Code::NumpadParenRight
        | Code::NumpadStar
        | Code::NumpadSubtract => KeyLocation::Numpad,
        _ => KeyLocation::Standard,
    }
}

pub(crate) fn to_winit_modifiers(modifiers: Modifiers) -> winit::keyboard::ModifiersState {
    use winit::keyboard::ModifiersState;
    let mut state = ModifiersState::empty();
    for (floem, winit) in [
        (Modifiers::SHIFT, ModifiersState::SHIFT),
        (Modifiers::CONTROL, ModifiersState::CONTROL),
        (Modifiers::ALT, ModifiersState::ALT),
        (Modifiers::META, ModifiersState::META),
    ] {
        if modifiers.contains(floem) {
            state |= winit;
        }
    }
    state
}

/// The winit key a keyboard reports for `key`, the inverse of floem's translation.
#[allow(deprecated)]
fn to_winit_key(key: &Key) -> winit::keyboard::Key {
    use ui_events::keyboard::NamedKey as N;
    use winit::keyboard::{Key as WK, NamedKey as W, NativeKey};
    let named = |key: &N| -> Option<W> {
        Some(match key {
            N::Alt => W::Alt,
            N::AltGraph => W::AltGraph,
            N::CapsLock => W::CapsLock,
            N::Control => W::Control,
            N::Fn => W::Fn,
            N::FnLock => W::FnLock,
            N::NumLock => W::NumLock,
            N::ScrollLock => W::ScrollLock,
            N::Shift => W::Shift,
            N::Symbol => W::Symbol,
            N::SymbolLock => W::SymbolLock,
            N::Meta => W::Meta,
            N::Hyper => W::Hyper,
            N::Super => W::Super,
            N::Enter => W::Enter,
            N::Tab => W::Tab,
            N::ArrowDown => W::ArrowDown,
            N::ArrowLeft => W::ArrowLeft,
            N::ArrowRight => W::ArrowRight,
            N::ArrowUp => W::ArrowUp,
            N::End => W::End,
            N::Home => W::Home,
            N::PageDown => W::PageDown,
            N::PageUp => W::PageUp,
            N::Backspace => W::Backspace,
            N::Clear => W::Clear,
            N::Copy => W::Copy,
            N::CrSel => W::CrSel,
            N::Cut => W::Cut,
            N::Delete => W::Delete,
            N::EraseEof => W::EraseEof,
            N::ExSel => W::ExSel,
            N::Insert => W::Insert,
            N::Paste => W::Paste,
            N::Redo => W::Redo,
            N::Undo => W::Undo,
            N::Accept => W::Accept,
            N::Again => W::Again,
            N::Attn => W::Attn,
            N::Cancel => W::Cancel,
            N::ContextMenu => W::ContextMenu,
            N::Escape => W::Escape,
            N::Execute => W::Execute,
            N::Find => W::Find,
            N::Help => W::Help,
            N::Pause => W::Pause,
            N::Play => W::Play,
            N::Props => W::Props,
            N::Select => W::Select,
            N::ZoomIn => W::ZoomIn,
            N::ZoomOut => W::ZoomOut,
            N::BrightnessDown => W::BrightnessDown,
            N::BrightnessUp => W::BrightnessUp,
            N::Eject => W::Eject,
            N::LogOff => W::LogOff,
            N::Power => W::Power,
            N::PowerOff => W::PowerOff,
            N::PrintScreen => W::PrintScreen,
            N::Hibernate => W::Hibernate,
            N::Standby => W::Standby,
            N::WakeUp => W::WakeUp,
            N::AllCandidates => W::AllCandidates,
            N::Alphanumeric => W::Alphanumeric,
            N::CodeInput => W::CodeInput,
            N::Compose => W::Compose,
            N::Convert => W::Convert,
            N::FinalMode => W::FinalMode,
            N::GroupFirst => W::GroupFirst,
            N::GroupLast => W::GroupLast,
            N::GroupNext => W::GroupNext,
            N::GroupPrevious => W::GroupPrevious,
            N::ModeChange => W::ModeChange,
            N::NextCandidate => W::NextCandidate,
            N::NonConvert => W::NonConvert,
            N::PreviousCandidate => W::PreviousCandidate,
            N::Process => W::Process,
            N::SingleCandidate => W::SingleCandidate,
            N::HangulMode => W::HangulMode,
            N::HanjaMode => W::HanjaMode,
            N::JunjaMode => W::JunjaMode,
            N::Eisu => W::Eisu,
            N::Hankaku => W::Hankaku,
            N::Hiragana => W::Hiragana,
            N::HiraganaKatakana => W::HiraganaKatakana,
            N::KanaMode => W::KanaMode,
            N::KanjiMode => W::KanjiMode,
            N::Katakana => W::Katakana,
            N::Romaji => W::Romaji,
            N::Zenkaku => W::Zenkaku,
            N::ZenkakuHankaku => W::ZenkakuHankaku,
            N::Soft1 => W::Soft1,
            N::Soft2 => W::Soft2,
            N::Soft3 => W::Soft3,
            N::Soft4 => W::Soft4,
            N::ChannelDown => W::ChannelDown,
            N::ChannelUp => W::ChannelUp,
            N::Close => W::Close,
            N::MailForward => W::MailForward,
            N::MailReply => W::MailReply,
            N::MailSend => W::MailSend,
            N::MediaClose => W::MediaClose,
            N::MediaFastForward => W::MediaFastForward,
            N::MediaPause => W::MediaPause,
            N::MediaPlay => W::MediaPlay,
            N::MediaPlayPause => W::MediaPlayPause,
            N::MediaRecord => W::MediaRecord,
            N::MediaRewind => W::MediaRewind,
            N::MediaStop => W::MediaStop,
            N::MediaTrackNext => W::MediaTrackNext,
            N::MediaTrackPrevious => W::MediaTrackPrevious,
            N::New => W::New,
            N::Open => W::Open,
            N::Print => W::Print,
            N::Save => W::Save,
            N::SpellCheck => W::SpellCheck,
            N::Key11 => W::Key11,
            N::Key12 => W::Key12,
            N::AudioBalanceLeft => W::AudioBalanceLeft,
            N::AudioBalanceRight => W::AudioBalanceRight,
            N::AudioBassBoostDown => W::AudioBassBoostDown,
            N::AudioBassBoostToggle => W::AudioBassBoostToggle,
            N::AudioBassBoostUp => W::AudioBassBoostUp,
            N::AudioFaderFront => W::AudioFaderFront,
            N::AudioFaderRear => W::AudioFaderRear,
            N::AudioSurroundModeNext => W::AudioSurroundModeNext,
            N::AudioTrebleDown => W::AudioTrebleDown,
            N::AudioTrebleUp => W::AudioTrebleUp,
            N::AudioVolumeDown => W::AudioVolumeDown,
            N::AudioVolumeUp => W::AudioVolumeUp,
            N::AudioVolumeMute => W::AudioVolumeMute,
            N::MicrophoneToggle => W::MicrophoneToggle,
            N::MicrophoneVolumeDown => W::MicrophoneVolumeDown,
            N::MicrophoneVolumeUp => W::MicrophoneVolumeUp,
            N::MicrophoneVolumeMute => W::MicrophoneVolumeMute,
            N::SpeechCorrectionList => W::SpeechCorrectionList,
            N::SpeechInputToggle => W::SpeechInputToggle,
            N::LaunchApplication1 => W::LaunchApplication1,
            N::LaunchApplication2 => W::LaunchApplication2,
            N::LaunchCalendar => W::LaunchCalendar,
            N::LaunchContacts => W::LaunchContacts,
            N::LaunchMail => W::LaunchMail,
            N::LaunchMediaPlayer => W::LaunchMediaPlayer,
            N::LaunchMusicPlayer => W::LaunchMusicPlayer,
            N::LaunchPhone => W::LaunchPhone,
            N::LaunchScreenSaver => W::LaunchScreenSaver,
            N::LaunchSpreadsheet => W::LaunchSpreadsheet,
            N::LaunchWebBrowser => W::LaunchWebBrowser,
            N::LaunchWebCam => W::LaunchWebCam,
            N::LaunchWordProcessor => W::LaunchWordProcessor,
            N::BrowserBack => W::BrowserBack,
            N::BrowserFavorites => W::BrowserFavorites,
            N::BrowserForward => W::BrowserForward,
            N::BrowserHome => W::BrowserHome,
            N::BrowserRefresh => W::BrowserRefresh,
            N::BrowserSearch => W::BrowserSearch,
            N::BrowserStop => W::BrowserStop,
            N::AppSwitch => W::AppSwitch,
            N::Call => W::Call,
            N::Camera => W::Camera,
            N::CameraFocus => W::CameraFocus,
            N::EndCall => W::EndCall,
            N::GoBack => W::GoBack,
            N::GoHome => W::GoHome,
            N::HeadsetHook => W::HeadsetHook,
            N::LastNumberRedial => W::LastNumberRedial,
            N::Notification => W::Notification,
            N::MannerMode => W::MannerMode,
            N::VoiceDial => W::VoiceDial,
            N::TV => W::TV,
            N::TV3DMode => W::TV3DMode,
            N::TVAntennaCable => W::TVAntennaCable,
            N::TVAudioDescription => W::TVAudioDescription,
            N::TVAudioDescriptionMixDown => W::TVAudioDescriptionMixDown,
            N::TVAudioDescriptionMixUp => W::TVAudioDescriptionMixUp,
            N::TVContentsMenu => W::TVContentsMenu,
            N::TVDataService => W::TVDataService,
            N::TVInput => W::TVInput,
            N::TVInputComponent1 => W::TVInputComponent1,
            N::TVInputComponent2 => W::TVInputComponent2,
            N::TVInputComposite1 => W::TVInputComposite1,
            N::TVInputComposite2 => W::TVInputComposite2,
            N::TVInputHDMI1 => W::TVInputHDMI1,
            N::TVInputHDMI2 => W::TVInputHDMI2,
            N::TVInputHDMI3 => W::TVInputHDMI3,
            N::TVInputHDMI4 => W::TVInputHDMI4,
            N::TVInputVGA1 => W::TVInputVGA1,
            N::TVMediaContext => W::TVMediaContext,
            N::TVNetwork => W::TVNetwork,
            N::TVNumberEntry => W::TVNumberEntry,
            N::TVPower => W::TVPower,
            N::TVRadioService => W::TVRadioService,
            N::TVSatellite => W::TVSatellite,
            N::TVSatelliteBS => W::TVSatelliteBS,
            N::TVSatelliteCS => W::TVSatelliteCS,
            N::TVSatelliteToggle => W::TVSatelliteToggle,
            N::TVTerrestrialAnalog => W::TVTerrestrialAnalog,
            N::TVTerrestrialDigital => W::TVTerrestrialDigital,
            N::TVTimer => W::TVTimer,
            N::AVRInput => W::AVRInput,
            N::AVRPower => W::AVRPower,
            N::ColorF0Red => W::ColorF0Red,
            N::ColorF1Green => W::ColorF1Green,
            N::ColorF2Yellow => W::ColorF2Yellow,
            N::ColorF3Blue => W::ColorF3Blue,
            N::ColorF4Grey => W::ColorF4Grey,
            N::ColorF5Brown => W::ColorF5Brown,
            N::ClosedCaptionToggle => W::ClosedCaptionToggle,
            N::Dimmer => W::Dimmer,
            N::DisplaySwap => W::DisplaySwap,
            N::DVR => W::DVR,
            N::Exit => W::Exit,
            N::FavoriteClear0 => W::FavoriteClear0,
            N::FavoriteClear1 => W::FavoriteClear1,
            N::FavoriteClear2 => W::FavoriteClear2,
            N::FavoriteClear3 => W::FavoriteClear3,
            N::FavoriteRecall0 => W::FavoriteRecall0,
            N::FavoriteRecall1 => W::FavoriteRecall1,
            N::FavoriteRecall2 => W::FavoriteRecall2,
            N::FavoriteRecall3 => W::FavoriteRecall3,
            N::FavoriteStore0 => W::FavoriteStore0,
            N::FavoriteStore1 => W::FavoriteStore1,
            N::FavoriteStore2 => W::FavoriteStore2,
            N::FavoriteStore3 => W::FavoriteStore3,
            N::Guide => W::Guide,
            N::GuideNextDay => W::GuideNextDay,
            N::GuidePreviousDay => W::GuidePreviousDay,
            N::Info => W::Info,
            N::InstantReplay => W::InstantReplay,
            N::Link => W::Link,
            N::ListProgram => W::ListProgram,
            N::LiveContent => W::LiveContent,
            N::Lock => W::Lock,
            N::MediaApps => W::MediaApps,
            N::MediaAudioTrack => W::MediaAudioTrack,
            N::MediaLast => W::MediaLast,
            N::MediaSkipBackward => W::MediaSkipBackward,
            N::MediaSkipForward => W::MediaSkipForward,
            N::MediaStepBackward => W::MediaStepBackward,
            N::MediaStepForward => W::MediaStepForward,
            N::MediaTopMenu => W::MediaTopMenu,
            N::NavigateIn => W::NavigateIn,
            N::NavigateNext => W::NavigateNext,
            N::NavigateOut => W::NavigateOut,
            N::NavigatePrevious => W::NavigatePrevious,
            N::NextFavoriteChannel => W::NextFavoriteChannel,
            N::NextUserProfile => W::NextUserProfile,
            N::OnDemand => W::OnDemand,
            N::Pairing => W::Pairing,
            N::PinPDown => W::PinPDown,
            N::PinPMove => W::PinPMove,
            N::PinPToggle => W::PinPToggle,
            N::PinPUp => W::PinPUp,
            N::PlaySpeedDown => W::PlaySpeedDown,
            N::PlaySpeedReset => W::PlaySpeedReset,
            N::PlaySpeedUp => W::PlaySpeedUp,
            N::RandomToggle => W::RandomToggle,
            N::RcLowBattery => W::RcLowBattery,
            N::RecordSpeedNext => W::RecordSpeedNext,
            N::RfBypass => W::RfBypass,
            N::ScanChannelsToggle => W::ScanChannelsToggle,
            N::ScreenModeNext => W::ScreenModeNext,
            N::Settings => W::Settings,
            N::SplitScreenToggle => W::SplitScreenToggle,
            N::STBInput => W::STBInput,
            N::STBPower => W::STBPower,
            N::Subtitle => W::Subtitle,
            N::Teletext => W::Teletext,
            N::VideoModeNext => W::VideoModeNext,
            N::Wink => W::Wink,
            N::ZoomToggle => W::ZoomToggle,
            N::F1 => W::F1,
            N::F2 => W::F2,
            N::F3 => W::F3,
            N::F4 => W::F4,
            N::F5 => W::F5,
            N::F6 => W::F6,
            N::F7 => W::F7,
            N::F8 => W::F8,
            N::F9 => W::F9,
            N::F10 => W::F10,
            N::F11 => W::F11,
            N::F12 => W::F12,
            N::F13 => W::F13,
            N::F14 => W::F14,
            N::F15 => W::F15,
            N::F16 => W::F16,
            N::F17 => W::F17,
            N::F18 => W::F18,
            N::F19 => W::F19,
            N::F20 => W::F20,
            N::F21 => W::F21,
            N::F22 => W::F22,
            N::F23 => W::F23,
            N::F24 => W::F24,
            N::F25 => W::F25,
            N::F26 => W::F26,
            N::F27 => W::F27,
            N::F28 => W::F28,
            N::F29 => W::F29,
            _ => return None,
        })
    };
    match key {
        Key::Character(c) => WK::Character(c.as_str().into()),
        Key::Named(N::Dead) => WK::Dead(None),
        Key::Named(key) => named(key).map_or(WK::Unidentified(NativeKey::Unidentified), WK::Named),
    }
}

/// A harness's window, served to its automation handle.
struct HarnessWindow<'a> {
    app: &'a mut HeadlessApp,
    window: WindowId,
}

impl crate::automation::AutomationWindows for HarnessWindow<'_> {
    fn ids(&self) -> Vec<winit::window::WindowId> {
        vec![self.window]
    }

    fn window(&mut self, id: winit::window::WindowId) -> Option<&mut WindowHandle> {
        if id == self.window {
            self.app.window_mut(id)
        } else {
            None
        }
    }

    fn run_updates(&mut self, id: winit::window::WindowId) {
        self.app.pump();
        if let Some(window) = self.app.window_mut(id) {
            run_updates(window);
            window.paint_headless_frame();
        }
    }

    fn window_event(&mut self, id: winit::window::WindowId, event: winit::event::WindowEvent) {
        if id == self.window {
            self.app.deliver_window_event(id, event);
        }
    }

    fn run_app_updates(&mut self) {
        self.app.pump();
    }

    fn settle(
        &mut self,
        _id: winit::window::WindowId,
        bound: Duration,
        reply: crate::automation::Reply<Result<(), crate::settle::SettleError>>,
    ) {
        let _ = reply.send(Ok(self.app.settle_within(bound)));
    }
}

#[cfg(test)]
/// A harness that is not torn down when its test panics. Tearing down a window whose tree holds a
/// view from another window's box tree does not end, so a failed cross-window assertion would
/// hang instead of failing.
pub(crate) struct LeakOnPanic(Option<HeadlessHarness>);

#[cfg(test)]
impl LeakOnPanic {
    pub(crate) fn new(harness: HeadlessHarness) -> Self {
        Self(Some(harness))
    }
}

#[cfg(test)]
impl std::ops::Deref for LeakOnPanic {
    type Target = HeadlessHarness;
    fn deref(&self) -> &HeadlessHarness {
        self.0.as_ref().unwrap()
    }
}

#[cfg(test)]
impl std::ops::DerefMut for LeakOnPanic {
    fn deref_mut(&mut self) -> &mut HeadlessHarness {
        self.0.as_mut().unwrap()
    }
}

#[cfg(test)]
impl Drop for LeakOnPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            std::mem::forget(self.0.take());
        }
    }
}

impl Drop for HeadlessHarness {
    fn drop(&mut self) {
        let problems = self
            .diagnostics
            .take()
            .and_then(crate::diagnostics::DiagnosticsGuard::finish);
        let window = HARNESS_APP.with_borrow_mut(|slot| {
            slot.as_mut()
                .and_then(|shared| shared.app.as_mut())
                .and_then(|app| app.remove_window(self.window))
        });
        if let Some(mut window) = window {
            crate::diagnostics::harness_teardown(|| window.close_dropped());
        }
        if let Some((shared, _)) = self.automation.get() {
            shared.close();
        }
        let ended = HARNESS_APP.with_borrow_mut(|slot| {
            let shared = slot.as_mut()?;
            shared.harnesses -= 1;
            if shared.harnesses == 0 {
                slot.take()
            } else {
                None
            }
        });
        drop(ended);
        floem_reactive::debug::write_effect_write_report();
        floem_reactive::debug::write_memo_count_report();
        floem_reactive::debug::write_run_trace();
        if let Some(problems) = problems {
            panic!("{problems}");
        }
    }
}

// Hit test functionality has been moved to crate::event::path module.
// Use crate::event::clear_hit_test_cache to clear the cache when needed.

#[cfg(test)]
mod tests {
    use crate::Application;
    use crate::window::Window;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use peniko::kurbo::Size;
    use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
    use winit::dpi::PhysicalSize;
    use winit::event::ElementState::{Pressed, Released};
    use winit::event::WindowEvent;
    use winit::keyboard::{Key as WKey, KeyCode, KeyLocation, ModifiersState, NamedKey as WNamed};

    use super::{Duration, HeadlessHarness, TestRoot, harness_alive_here, with_app};
    use crate::app::headless::tests::{Seen, translated};
    use crate::event::{EventCx, EventPropagation, listener};
    use crate::reactive::{Effect, RwSignal, SignalGet, SignalUpdate};
    use crate::style::Style;
    use crate::view::{HasViewId, ParentView, View};
    use crate::views::{Decorators, Empty, Label, Stack};
    use crate::window::current::{current_root, open_roots};
    use crate::{HeadlessApp, ViewId};

    /// A view that, on the update message it sends itself when made, schedules `ran` to be set
    /// after the next animation frame. The message is handled in the window's first update.
    struct SchedulesOnFirstUpdate {
        id: crate::ViewId,
        ran: Rc<Cell<bool>>,
    }

    impl SchedulesOnFirstUpdate {
        fn new(ran: Rc<Cell<bool>>) -> Self {
            let id = crate::ViewId::new();
            id.update_state(());
            Self { id, ran }
        }
    }

    impl crate::View for SchedulesOnFirstUpdate {
        fn id(&self) -> crate::ViewId {
            self.id
        }

        fn update(&mut self, _cx: &mut crate::context::UpdateCx, _state: Box<dyn std::any::Any>) {
            let ran = self.ran.clone();
            crate::Timer::next_frame(move || ran.set(true));
        }
    }

    fn assert_a_frame_request_made_while_built_reaches_the_app(
        build: fn(TestRoot, SchedulesOnFirstUpdate) -> HeadlessHarness,
    ) {
        let root = TestRoot::new();
        let ran = Rc::new(Cell::new(false));
        let mut harness = build(root, SchedulesOnFirstUpdate::new(ran.clone()));
        harness.settle().expect("the harness settles");
        assert!(
            crate::app::APP_UPDATE_EVENTS.with_borrow(Vec::is_empty),
            "the app took the frame request"
        );
        // A headless window cannot render, so the app drops its animation-frame callbacks.
        assert!(!ran.get());
    }

    #[test]
    fn a_frame_request_made_while_the_window_is_built_reaches_the_app() {
        assert_a_frame_request_made_while_built_reaches_the_app(|root, view| {
            HeadlessHarness::new_with_size(root, view, 100.0, 100.0)
        });
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32"))]
    fn a_frame_request_made_while_a_context_menu_window_is_built_reaches_the_app() {
        assert_a_frame_request_made_while_built_reaches_the_app(|root, view| {
            HeadlessHarness::new_with_context_menu(root, view, 100.0, 100.0)
        });
    }

    #[test]
    fn a_harness_with_nothing_queued_while_built_does_the_same_first_work() {
        let root = TestRoot::new();
        let mut harness = HeadlessHarness::new_with_size(
            root,
            Empty::new().style(|s| s.size(10.0, 10.0)),
            100.0,
            100.0,
        );
        harness.settle().unwrap();
        assert_eq!(
            harness.counts(),
            crate::automation::WorkCounts {
                effect_runs: 1,
                restyles: 2,
                layouts: 1,
                paints: 1,
            },
            "the window's build and first settle"
        );
    }

    #[test]
    fn what_a_lazy_view_makes_ends_with_the_harness_and_a_built_view_s_state_stays() {
        use floem_reactive::{RwSignal, SignalGet};
        let made: Rc<Cell<Option<RwSignal<u32>>>> = Rc::new(Cell::new(None));
        let lazy: Box<dyn Fn() -> Empty> = Box::new({
            let made = made.clone();
            move || {
                made.set(Some(RwSignal::new(7)));
                Empty::new()
            }
        });
        let mut harness = HeadlessHarness::new(TestRoot::new(), lazy);
        harness.settle().unwrap();
        let signal = made.get().expect("the lazy view was built");
        assert_eq!(
            signal.try_get_untracked(),
            Some(7),
            "while the harness lives"
        );
        drop(harness);
        assert_eq!(
            signal.try_get_untracked(),
            None,
            "the lazy view's signal after the drop"
        );

        let callers = RwSignal::new(8);
        let mut harness = HeadlessHarness::new(TestRoot::new(), Empty::new());
        harness.settle().unwrap();
        drop(harness);
        assert_eq!(
            callers.try_get_untracked(),
            Some(8),
            "the caller's signal after the drop"
        );
    }

    fn key(
        code: KeyCode,
        logical_key: WKey,
        location: KeyLocation,
        state: winit::event::ElementState,
    ) -> WindowEvent {
        let text = match &logical_key {
            WKey::Character(c) => Some(c.clone()),
            _ => None,
        };
        WindowEvent::KeyboardInput {
            device_id: None,
            event: winit::event::KeyEvent {
                physical_key: winit::keyboard::PhysicalKey::Code(code),
                logical_key: logical_key.clone(),
                text: text.clone(),
                location,
                state,
                repeat: false,
                text_with_all_modifiers: text,
                key_without_modifiers: logical_key,
            },
            is_synthetic: false,
        }
    }

    fn mods(state: ModifiersState) -> WindowEvent {
        WindowEvent::ModifiersChanged(winit::event::Modifiers::new(
            state,
            winit::keyboard::ModifiersKeys::empty(),
        ))
    }

    /// A press and release through the harness, and the winit events a keyboard sends for it:
    /// the modifiers held, then the key down and up. The key without modifiers is the key itself,
    /// as the harness documents.
    struct Row {
        name: &'static str,
        key: Key,
        code: Code,
        modifiers: Modifiers,
        events: Vec<WindowEvent>,
    }

    fn row(
        name: &'static str,
        (k, code, modifiers): (Key, Code, Modifiers),
        (wkey, wcode, location, wmods): (WKey, KeyCode, KeyLocation, ModifiersState),
    ) -> Row {
        let mut events = Vec::new();
        if !wmods.is_empty() {
            events.push(mods(wmods));
        }
        events.push(key(wcode, wkey.clone(), location, Pressed));
        events.push(key(wcode, wkey, location, Released));
        Row {
            name,
            key: k,
            code,
            modifiers,
            events,
        }
    }

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    fn wch(c: &str) -> WKey {
        WKey::Character(c.into())
    }

    fn rows() -> Vec<Row> {
        use KeyLocation::{Left, Numpad, Standard};
        vec![
            row(
                "plain letter",
                (ch("a"), Code::KeyA, Modifiers::empty()),
                (wch("a"), KeyCode::KeyA, Standard, ModifiersState::empty()),
            ),
            row(
                "Shift on its own",
                (
                    Key::Named(NamedKey::Shift),
                    Code::ShiftLeft,
                    Modifiers::SHIFT,
                ),
                (
                    WKey::Named(WNamed::Shift),
                    KeyCode::ShiftLeft,
                    Left,
                    ModifiersState::SHIFT,
                ),
            ),
            row(
                "Shift and a letter",
                (ch("A"), Code::KeyA, Modifiers::SHIFT),
                (wch("A"), KeyCode::KeyA, Standard, ModifiersState::SHIFT),
            ),
            row(
                "AltGr",
                (ch("@"), Code::KeyQ, Modifiers::CONTROL | Modifiers::ALT),
                (
                    wch("@"),
                    KeyCode::KeyQ,
                    Standard,
                    ModifiersState::CONTROL | ModifiersState::ALT,
                ),
            ),
            row(
                "Cmd shortcut",
                (ch("c"), Code::KeyC, Modifiers::META),
                (wch("c"), KeyCode::KeyC, Standard, ModifiersState::META),
            ),
            row(
                "Enter",
                (Key::Named(NamedKey::Enter), Code::Enter, Modifiers::empty()),
                (
                    WKey::Named(WNamed::Enter),
                    KeyCode::Enter,
                    Standard,
                    ModifiersState::empty(),
                ),
            ),
            row(
                "Shift and an arrow",
                (
                    Key::Named(NamedKey::ArrowLeft),
                    Code::ArrowLeft,
                    Modifiers::SHIFT,
                ),
                (
                    WKey::Named(WNamed::ArrowLeft),
                    KeyCode::ArrowLeft,
                    Standard,
                    ModifiersState::SHIFT,
                ),
            ),
            row(
                "numpad digit",
                (ch("5"), Code::Numpad5, Modifiers::empty()),
                (wch("5"), KeyCode::Numpad5, Numpad, ModifiersState::empty()),
            ),
        ]
    }

    fn received(row: &Row) -> Seen {
        let seen: Rc<RefCell<Seen>> = Default::default();
        let root = TestRoot::new();
        let (down, up) = (seen.clone(), seen.clone());
        let view = Empty::new()
            .style(|s: Style| s.size(100.0, 100.0).focusable())
            .on_event_stop(listener::KeyDown, move |_, e| {
                down.borrow_mut().push((true, e.clone()))
            })
            .on_event_stop(listener::KeyUp, move |_, e| {
                up.borrow_mut().push((false, e.clone()))
            });
        let id = view.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        id.request_focus();
        harness.settle().unwrap();
        harness.key_press(row.key.clone(), row.code, row.modifiers);
        harness.settle().unwrap();
        seen.take()
    }

    /// Rows of 20 in a scroll view of 100 by 100, with nothing at the window's corner, each of which logs when the pointer enters it.
    fn rows_that_hear_the_pointer() -> (HeadlessHarness, Rc<RefCell<Vec<usize>>>, ViewId) {
        use crate::event::listener;

        let entered = Rc::new(RefCell::new(Vec::new()));
        let log = entered.clone();
        let mut id = None;
        let mut harness = HeadlessHarness::open(
            |_| {
                let rows: Vec<_> = (0..100)
                    .map(|row| {
                        let log = log.clone();
                        Empty::new()
                            .on_event_cont(listener::PointerEnter, move |_, _| {
                                log.borrow_mut().push(row)
                            })
                            .style(|s| s.size(100.0, 20.0).flex_shrink(0.0))
                    })
                    .collect();
                let rows = Stack::vertical().children(rows);
                let scroll =
                    crate::views::Scroll::new(rows).style(|s| s.size(100.0, 100.0).margin(10.0));
                id = Some(scroll.id());
                scroll
            },
            (120.0, 120.0),
        );
        harness.settle().unwrap();
        (harness, entered, id.unwrap())
    }

    fn enter(harness: &mut HeadlessHarness, x: f64, y: f64) {
        let position = harness.physical(x, y);
        harness.send(winit::event::WindowEvent::PointerEntered {
            device_id: None,
            position,
            primary: true,
            kind: winit::event::PointerKind::Mouse,
        });
        harness.settle().unwrap();
    }

    /// Fingers that leave the touchpad after a swipe of 200 ms at 800 pixels a second.
    fn swipe(harness: &mut HeadlessHarness) {
        use crate::event::{ScrollDelta, ScrollPhase, ScrollSource};

        harness.with_window(|window| window.makes_momentum = true);
        let pixels = |y| ScrollDelta::PixelDelta((0.0, y).into());
        let source = ScrollSource::Touchpad;
        harness.wheel(50.0, 50.0, pixels(0.0), ScrollPhase::Started, source);
        for _ in 0..20 {
            harness.advance_clock(Duration::from_millis(10));
            harness.wheel(50.0, 50.0, pixels(-8.0), ScrollPhase::Moved, source);
        }
        harness.wheel(50.0, 50.0, pixels(0.0), ScrollPhase::Ended, source);
    }

    #[test]
    fn what_moves_under_the_last_place_of_a_pointer_that_left_is_not_hovered() {
        let (mut harness, entered, scroll) = rows_that_hear_the_pointer();
        swipe(&mut harness);
        harness.pointer_leave();
        harness.settle().unwrap();
        assert!(!entered.borrow().is_empty(), "the pointer was there");
        entered.borrow_mut().clear();
        // Momentum goes on, and so does a scroll that an app asks for.
        let before = scroll.child_translation().y;
        harness.advance_clock(Duration::from_secs(3));
        assert!(scroll.child_translation().y > before + 100.0);
        assert_eq!(*entered.borrow(), [0; 0]);
        assert!(!harness.is_hovered(scroll));

        enter(&mut harness, 50.0, 50.0);
        assert_eq!(entered.borrow().len(), 1);
        assert!(harness.is_hovered(scroll));
    }

    /// On a finer screen the swipe is as many of its pixels, and half as far.
    #[test]
    fn momentum_brings_rows_under_a_pointer_that_rests_and_they_hear_it() {
        for (scale, went, rows) in [(1.0, 360.0, 11..=20), (2.0, 180.0, 7..=11)] {
            let (mut harness, entered, scroll) = rows_that_hear_the_pointer();
            harness.set_scale(scale);
            swipe(&mut harness);
            harness.settle().unwrap();
            entered.borrow_mut().clear();
            harness.advance_clock(Duration::from_secs(3));
            assert_eq!(scroll.child_translation().y, went, "{scale}");
            assert_eq!(*entered.borrow(), Vec::from_iter(rows), "{scale}");
            assert!(harness.is_hovered(scroll));
        }
    }

    #[test]
    fn a_window_under_a_resting_pointer_knows_where_it_is_as_it_enters() {
        let (mut harness, entered, scroll) = rows_that_hear_the_pointer();
        enter(&mut harness, 50.0, 70.0);
        assert_eq!(*entered.borrow(), [3]);
        // No move of the pointer comes before the wheel.
        harness.send(winit::event::WindowEvent::MouseWheel {
            device_id: None,
            delta: winit::event::MouseScrollDelta::PixelDelta((0.0, -30.0).into()),
            phase: winit::event::TouchPhase::Moved,
            source: winit::event::ScrollSource::Finger,
        });
        harness.settle().unwrap();
        assert_eq!(scroll.child_translation().y, 30.0);
    }

    #[test]
    fn a_wheel_of_the_platform_keeps_its_phase_and_source() {
        use crate::event::{PointerWheelEvent, ScrollDelta, ScrollPhase, ScrollSource, listener};

        let seen = Rc::new(RefCell::new(None::<PointerWheelEvent>));
        let see = seen.clone();
        let mut harness = HeadlessHarness::open(
            |_| {
                Empty::new()
                    .on_event_stop(listener::PointerWheel, move |_, wheel| {
                        *see.borrow_mut() = Some(wheel.clone());
                    })
                    .style(|s| s.size_full())
            },
            (100.0, 100.0),
        );
        harness.settle().unwrap();
        harness.pointer_move(10.0, 10.0);
        harness.send(winit::event::WindowEvent::MouseWheel {
            device_id: None,
            delta: winit::event::MouseScrollDelta::LineDelta(0.0, -1.0),
            phase: winit::event::TouchPhase::Ended,
            source: winit::event::ScrollSource::Finger,
        });
        let wheel = seen.take().expect("a wheel event");
        let line = ScrollDelta::LineDelta(0.0, -1.0);
        assert_eq!(wheel.delta, line, "a line in a headless window is no notch");
        assert_eq!(wheel.phase, ScrollPhase::Ended);
        assert_eq!(wheel.source, ScrollSource::Touchpad);
    }

    #[test]
    fn a_harness_key_press_reaches_a_view_as_a_real_windows_translation() {
        for row in rows() {
            let expected = translated(&row.events);
            assert_eq!(
                expected.len(),
                2,
                "row {} translates to {expected:?}",
                row.name
            );
            assert_eq!(received(&row), expected, "row: {}", row.name);
        }
    }

    fn counter() -> (Rc<Cell<u32>>, impl crate::view::IntoView) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let view = Empty::new()
            .style(|s: Style| s.size(100.0, 100.0))
            .on_click(move |_| seen.set(seen.get() + 1));
        (clicks, view)
    }

    #[test]
    fn two_harnesses_on_one_thread_each_drive_their_own_window() {
        let root_a = TestRoot::new();
        let (clicks_a, view_a) = counter();
        let mut a = HeadlessHarness::new_with_size(root_a, view_a, 100.0, 100.0);
        let root_b = TestRoot::new();
        let (clicks_b, view_b) = counter();
        let mut b = HeadlessHarness::new_with_size(root_b, view_b, 100.0, 100.0);
        a.click(10.0, 10.0);
        assert_eq!((clicks_a.get(), clicks_b.get()), (1, 0));
        b.click(10.0, 10.0);
        a.settle().unwrap();
        b.settle().unwrap();
        assert_eq!((clicks_a.get(), clicks_b.get()), (1, 1));
    }

    #[test]
    fn a_close_prevented_in_one_harness_does_not_keep_the_others_window_open() {
        use crate::event::{Event, WindowEvent};
        let closed = |flag: &Rc<Cell<bool>>| {
            let flag = flag.clone();
            move || flag.set(true)
        };
        let (kept_closed, plain_closed) = (Rc::default(), Rc::default());
        let root_kept = TestRoot::new();
        let kept_view = Empty::new()
            .style(|s: Style| s.size(100.0, 100.0))
            .on_event_cont(listener::WindowCloseRequested, |cx, _| cx.prevent_default())
            .on_cleanup(closed(&kept_closed));
        let mut kept = HeadlessHarness::new_with_size(root_kept, kept_view, 100.0, 100.0);
        let root_plain = TestRoot::new();
        let plain_view = Empty::new()
            .style(|s: Style| s.size(100.0, 100.0))
            .on_cleanup(closed(&plain_closed));
        let mut plain = HeadlessHarness::new_with_size(root_plain, plain_view, 100.0, 100.0);
        kept.dispatch_event(Event::Window(WindowEvent::CloseRequested));
        plain.dispatch_event(Event::Window(WindowEvent::CloseRequested));
        kept.settle().unwrap();
        assert_eq!((kept_closed.get(), plain_closed.get()), (false, true));
    }

    #[test]
    fn dropping_one_harness_leaves_the_other_working() {
        let root_a = TestRoot::new();
        let (_, view_a) = counter();
        let a = HeadlessHarness::new_with_size(root_a, view_a, 100.0, 100.0);
        let root_b = TestRoot::new();
        let (clicks_b, view_b) = counter();
        let mut b = HeadlessHarness::new_with_size(root_b, view_b, 100.0, 100.0);
        drop(a);
        b.click(10.0, 10.0);
        b.settle().unwrap();
        assert_eq!(clicks_b.get(), 1);
    }

    #[test]
    fn once_every_harness_is_dropped_the_thread_runs_a_fresh_app() {
        let root = TestRoot::new();
        let (_, view) = counter();
        drop(HeadlessHarness::new_with_size(root, view, 100.0, 100.0));
        drop(crate::Application::new_headless(crate::AppConfig::default()).run_headless());
        let root = TestRoot::new();
        let (clicks, view) = counter();
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.click(10.0, 10.0);
        assert_eq!(clicks.get(), 1);
    }

    #[test]
    #[should_panic(
        expected = "a HeadlessApp cannot start on a thread whose HeadlessHarness is alive"
    )]
    fn starting_a_headless_app_while_a_harness_lives_panics() {
        let root = TestRoot::new();
        let _harness = HeadlessHarness::new(root, Empty::new());
        let _app = crate::Application::new_headless(crate::AppConfig::default()).run_headless();
    }

    #[test]
    #[should_panic(
        expected = "a HeadlessHarness cannot start on a thread where a HeadlessApp runs"
    )]
    fn starting_a_harness_while_a_headless_app_runs_panics() {
        let _app = crate::Application::new_headless(crate::AppConfig::default()).run_headless();
        let root = TestRoot::new();
        let _harness = HeadlessHarness::new(root, Empty::new());
    }

    fn cleanups(view: impl crate::view::IntoView) -> (Rc<Cell<u32>>, impl crate::view::IntoView) {
        use crate::views::Decorators;
        let count = Rc::new(Cell::new(0));
        let seen = count.clone();
        (
            count,
            view.into_view()
                .on_cleanup(move || seen.set(seen.get() + 1)),
        )
    }

    #[test]
    fn a_window_the_app_closes_is_reported_closed_and_its_drop_does_nothing_more() {
        use crate::event::{Event, WindowEvent};
        let root_a = TestRoot::new();
        let (cleaned, view_a) = cleanups(Empty::new().style(|s: Style| s.size(100.0, 100.0)));
        let mut a = HeadlessHarness::new_with_size(root_a, view_a, 100.0, 100.0);
        let root_b = TestRoot::new();
        let (clicks_b, view_b) = counter();
        let mut b = HeadlessHarness::new_with_size(root_b, view_b, 100.0, 100.0);
        a.dispatch_event(Event::Window(WindowEvent::CloseRequested));
        a.settle().unwrap();
        assert!(a.is_window_closed());
        assert!(!b.is_window_closed());
        assert_eq!(cleaned.get(), 1, "the window's cleanup ran");
        drop(a);
        assert_eq!(cleaned.get(), 1, "the drop ran no cleanup again");
        b.click(10.0, 10.0);
        assert_eq!(clicks_b.get(), 1);
    }

    /// A view that runs `on_closed` when its window closes, and the count of its runs.
    fn closed_listener(
        on_closed: impl Fn() + 'static,
    ) -> (Rc<Cell<u32>>, impl crate::view::IntoView) {
        let count = Rc::new(Cell::new(0));
        let seen = count.clone();
        let view = Empty::new().on_event_cont(listener::WindowClosed, move |_, _| {
            seen.set(seen.get() + 1);
            on_closed();
        });
        (count, view)
    }

    #[test]
    fn dropping_a_harness_runs_its_window_closed_listener_once() {
        let root = TestRoot::new();
        let (closed, view) = closed_listener(|| {});
        let harness = HeadlessHarness::new(root, view);
        assert_eq!(closed.get(), 0, "while the harness lives");
        drop(harness);
        assert_eq!(closed.get(), 1, "once it is dropped");
    }

    #[test]
    fn a_harness_dropped_during_a_panic_runs_no_window_closed_listener() {
        let root = TestRoot::new();
        let (closed, view) = closed_listener(|| {});
        let harness = HeadlessHarness::new(root, view);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _harness = harness;
            panic!("the test's own panic");
        }));
        assert!(panicked.is_err());
        assert_eq!(closed.get(), 0);
    }

    #[test]
    fn after_the_only_harness_drops_no_view_is_current() {
        let harness = HeadlessHarness::new(TestRoot::new(), Empty::new());
        drop(harness);
        assert_eq!(crate::window::current::current_root(), None);
    }

    #[test]
    fn dropping_a_harness_keeps_another_live_windows_root_current() {
        let a = HeadlessHarness::new(TestRoot::new(), Empty::new());
        let b = HeadlessHarness::new(TestRoot::new(), Empty::new());
        assert_eq!(crate::window::current::current_root(), Some(b.root_id()));
        drop(a);
        assert_eq!(
            Empty::new().view_id().try_root(),
            Some(b.root_id()),
            "the root of a view built after the drop"
        );
    }

    #[test]
    fn dropping_the_current_harness_leaves_no_view_current_while_another_lives() {
        let _a = HeadlessHarness::new(TestRoot::new(), Empty::new());
        let b = HeadlessHarness::new(TestRoot::new(), Empty::new());
        drop(b);
        assert_eq!(crate::window::current::current_root(), None);
    }

    /// Whether each of the thread's message queues, and its app update events, is empty.
    fn queues_empty() -> [(&'static str, bool); 5] {
        use crate::message::{
            CENTRAL_DEFERRED_UPDATE_MESSAGES, CENTRAL_UPDATE_MESSAGES, DEFERRED_UPDATE_MESSAGES,
            UPDATE_MESSAGES,
        };
        [
            (
                "central",
                CENTRAL_UPDATE_MESSAGES.with_borrow(|m| m.is_empty()),
            ),
            ("window", UPDATE_MESSAGES.with_borrow(|m| m.is_empty())),
            (
                "central deferred",
                CENTRAL_DEFERRED_UPDATE_MESSAGES.with_borrow(|m| m.is_empty()),
            ),
            (
                "window deferred",
                DEFERRED_UPDATE_MESSAGES.with_borrow(|m| m.is_empty()),
            ),
            (
                "app update events",
                crate::app::APP_UPDATE_EVENTS.with_borrow(Vec::is_empty),
            ),
        ]
    }

    #[test]
    fn what_a_closed_listener_queues_is_gone_once_the_last_harness_drops() {
        let root = TestRoot::new();
        let left = crate::ViewId::new_root();
        let (closed, view) = closed_listener(move || {
            left.update_state(());
            left.update_state_deferred(());
            crate::Timer::after(std::time::Duration::ZERO, || {});
            Window::open(|_| Empty::new(), None);
            Window::current().set_title("closing");
        });
        drop(HeadlessHarness::new(root, view));
        assert_eq!(closed.get(), 1);
        assert_eq!(queues_empty(), queues_empty().map(|(name, _)| (name, true)));
    }

    #[test]
    fn what_is_queued_after_the_app_closed_the_window_is_gone_once_the_harness_drops() {
        let harness = closed_harness();
        let left = crate::ViewId::new_root();
        left.update_state(());
        left.update_state_deferred(());
        drop(harness);
        assert_eq!(queues_empty(), queues_empty().map(|(name, _)| (name, true)));
    }

    /// A view that keeps the `u32` states it is sent.
    struct Receives {
        id: crate::ViewId,
        got: Rc<RefCell<Vec<u32>>>,
    }

    impl crate::View for Receives {
        fn id(&self) -> crate::ViewId {
            self.id
        }

        fn update(&mut self, _cx: &mut crate::context::UpdateCx, state: Box<dyn std::any::Any>) {
            self.got.borrow_mut().push(*state.downcast().unwrap());
        }
    }

    #[test]
    fn what_a_closed_listener_sends_another_live_harnesss_view_arrives() {
        let root_b = TestRoot::new();
        let id = crate::ViewId::new();
        let got = Rc::new(RefCell::new(Vec::new()));
        let mut b = HeadlessHarness::new(
            root_b,
            Receives {
                id,
                got: got.clone(),
            },
        );
        let root_a = TestRoot::new();
        let (_, view) = closed_listener(move || {
            id.update_state(1u32);
            id.update_state_deferred(2u32);
        });
        drop(HeadlessHarness::new(root_a, view));
        b.settle().unwrap();
        assert_eq!(*got.borrow(), [1, 2]);
    }

    #[test]
    fn a_timer_one_harness_queued_runs_after_another_harness_drops() {
        let a = HeadlessHarness::new(TestRoot::new(), Empty::new());
        let mut b = HeadlessHarness::new(TestRoot::new(), Empty::new());
        let fired = Rc::new(Cell::new(false));
        let ran = fired.clone();
        crate::Timer::after(std::time::Duration::from_millis(5), move || ran.set(true));
        drop(a);
        b.advance_clock(std::time::Duration::from_millis(5));
        b.settle().unwrap();
        assert!(fired.get());
    }

    #[test]
    fn a_timer_a_closed_listener_starts_runs_while_another_harness_lives() {
        let root = TestRoot::new();
        let fired = Rc::new(Cell::new(false));
        let ran = fired.clone();
        let (_, view) = closed_listener(move || {
            let ran = ran.clone();
            crate::Timer::after(std::time::Duration::from_millis(5), move || ran.set(true));
        });
        let a = HeadlessHarness::new(root, view);
        let mut b = HeadlessHarness::new(TestRoot::new(), Empty::new());
        drop(a);
        b.advance_clock(std::time::Duration::from_millis(5));
        b.settle().unwrap();
        assert!(fired.get());
    }

    #[test]
    fn a_window_told_to_close_before_its_harness_is_made_closes() {
        for close in [Window::close, Window::request_close] {
            let root = TestRoot::new();
            close(&Window::current());
            let mut harness = HeadlessHarness::new(root, Empty::new());
            harness.settle().unwrap();
            assert!(harness.is_window_closed());
        }
    }

    fn closed_harness() -> HeadlessHarness {
        use crate::event::{Event, WindowEvent};
        let root = TestRoot::new();
        let mut harness = HeadlessHarness::new_with_size(
            root,
            Empty::new().style(|s: Style| s.size(100.0, 100.0)),
            100.0,
            100.0,
        );
        harness.dispatch_event(Event::Window(WindowEvent::CloseRequested));
        assert!(harness.is_window_closed());
        harness
    }

    #[test]
    #[should_panic(expected = "the harness's window is closed")]
    fn input_to_a_closed_window_panics() {
        closed_harness().click(10.0, 10.0);
    }

    #[test]
    #[should_panic(expected = "the harness's window is closed")]
    fn a_frame_of_a_closed_window_panics() {
        closed_harness().paint();
    }

    #[test]
    #[should_panic(expected = "the harness's window is closed")]
    fn a_read_of_a_closed_windows_layout_panics() {
        let harness = closed_harness();
        harness.layout_rect_in_parent(harness.root_id());
    }

    #[test]
    #[should_panic(expected = "the harness's window is closed")]
    fn a_hit_test_of_a_closed_window_panics() {
        closed_harness().element_id_at(10.0, 10.0);
    }

    #[test]
    fn quitting_closes_every_harness_window_and_the_next_harness_starts_a_fresh_app() {
        let root_a = TestRoot::new();
        let (cleaned_a, view_a) = cleanups(
            Empty::new()
                .style(|s: Style| s.size(100.0, 100.0))
                .on_click(|_| Application::quit()),
        );
        let mut a = HeadlessHarness::new_with_size(root_a, view_a, 100.0, 100.0);
        let root_b = TestRoot::new();
        let (cleaned_b, view_b) = cleanups(Empty::new().style(|s: Style| s.size(100.0, 100.0)));
        let mut b = HeadlessHarness::new_with_size(root_b, view_b, 100.0, 100.0);
        a.click(10.0, 10.0);
        a.settle().unwrap();
        b.settle().unwrap();
        assert!(a.is_window_closed() && b.is_window_closed());
        assert_eq!((cleaned_a.get(), cleaned_b.get()), (1, 1));
        drop((a, b));
        let root = TestRoot::new();
        let (clicks, view) = counter();
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.click(10.0, 10.0);
        assert!(!harness.is_window_closed());
        assert_eq!(clicks.get(), 1);
    }

    #[test]
    fn a_harness_settle_does_what_a_frame_of_it_asked_the_app_for() {
        for (name, ask) in [
            ("quit", Application::quit as fn()),
            ("reopen", Application::reopen as fn()),
        ] {
            for frame in 1..=8 {
                let left = Rc::new(Cell::new(0));
                let id = Rc::new(Cell::new(None::<crate::ViewId>));
                let root = TestRoot::new();
                let canvas = crate::views::Canvas::new({
                    let (left, id) = (left.clone(), id.clone());
                    move |_, _| match left.get() {
                        0 => {}
                        1 => {
                            left.set(0);
                            ask();
                        }
                        more => {
                            left.set(more - 1);
                            let id = id.get().expect("the canvas");
                            crate::Timer::after(std::time::Duration::ZERO, move || {
                                id.request_paint()
                            });
                        }
                    }
                })
                .style(|s| s.size_full());
                id.set(Some(crate::View::id(&canvas)));
                let mut harness = HeadlessHarness::new_with_size(root, canvas, 100.0, 100.0);
                harness.settle().unwrap();
                left.set(frame);
                id.get().expect("the canvas").request_paint();
                harness.settle().unwrap();
                assert!(
                    !crate::Application::events_queued(),
                    "{name} asked for in frame {frame} is left"
                );
                assert_eq!(left.get(), 0, "{name} was asked for in frame {frame}");
                assert_eq!(
                    harness.is_window_closed(),
                    name == "quit",
                    "{name} asked for in frame {frame}"
                );
            }
        }
    }

    #[test]
    fn closing_the_last_harness_window_does_not_end_the_app() {
        use crate::event::{Event, WindowEvent};
        let closed = closed_harness();
        let root = TestRoot::new();
        let (clicks, view) = counter();
        let mut other = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        other.click(10.0, 10.0);
        other.dispatch_event(Event::Window(WindowEvent::CloseRequested));
        drop(other);
        let root = TestRoot::new();
        let (later_clicks, view) = counter();
        let mut later = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        later.click(10.0, 10.0);
        assert_eq!((clicks.get(), later_clicks.get()), (1, 1));
        drop(closed);
    }

    /// A view that counts double clicks, whose first click handler takes `first_click_takes`.
    fn double_clicks(
        first_click_takes: std::time::Duration,
    ) -> (Rc<Cell<u32>>, impl crate::view::IntoView) {
        let doubles = Rc::new(Cell::new(0));
        let seen = doubles.clone();
        let first = Cell::new(true);
        let view = Empty::new()
            .style(|s: Style| s.size(100.0, 100.0))
            .on_event_cont(listener::Click, move |_, _| {
                if first.replace(false) {
                    std::thread::sleep(first_click_takes);
                }
            })
            .on_event_stop(listener::DoubleClick, move |_, _| seen.set(seen.get() + 1));
        (doubles, view)
    }

    #[test]
    fn double_click_is_one_double_click_however_long_its_first_click_takes() {
        let root = TestRoot::new();
        let (doubles, view) = double_clicks(std::time::Duration::from_millis(600));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.double_click(50.0, 50.0);
        assert_eq!(doubles.get(), 1);
    }

    #[test]
    fn three_clicks_in_a_row_are_one_double_click_which_comes_after_its_click() {
        for stop in [false, true] {
            let heard = Rc::new(RefCell::new(Vec::new()));
            let then = |name: &'static str| {
                let heard = heard.clone();
                move |_: &mut EventCx, _: &()| {
                    heard.borrow_mut().push(name);
                    match stop {
                        true => EventPropagation::Stop,
                        false => EventPropagation::Continue,
                    }
                }
            };
            let root = TestRoot::new();
            let view = Empty::new()
                .style(|s: Style| s.size(100.0, 100.0))
                .on_event(listener::DoubleClick, then("double click"))
                .on_event(listener::Click, then("click"));
            let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
            for after in [&["click"][..], &["click", "double click"], &["click"]] {
                harness.click(50.0, 50.0);
                assert_eq!(heard.take(), after, "each stops the event: {stop}");
            }
        }
    }

    #[test]
    fn two_clicks_the_held_clock_does_not_separate_are_a_double_click() {
        let root = TestRoot::new();
        let (doubles, view) = double_clicks(std::time::Duration::from_millis(600));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.click(50.0, 50.0);
        harness.click(50.0, 50.0);
        assert_eq!(doubles.get(), 1);
    }

    #[test]
    fn two_clicks_the_held_clock_puts_past_the_interval_are_single_clicks() {
        let root = TestRoot::new();
        let (doubles, view) = double_clicks(std::time::Duration::ZERO);
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.click(50.0, 50.0);
        harness.advance_clock(std::time::Duration::from_secs(2));
        harness.click(50.0, 50.0);
        assert_eq!(doubles.get(), 0);
    }

    #[test]
    fn a_double_click_after_a_click_elsewhere_is_one_double_click() {
        use std::time::Duration;
        for pause in [Duration::ZERO, Duration::from_secs(5)] {
            let root = TestRoot::new();
            let (doubles, view) = double_clicks(Duration::ZERO);
            let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
            harness.click(10.0, 10.0);
            harness.click(30.0, 30.0);
            harness.advance_clock(pause);
            harness.double_click(50.0, 50.0);
            assert_eq!(doubles.get(), 1, "after {pause:?}");
        }
    }

    #[test]
    fn a_right_click_and_a_left_one_are_no_double_click() {
        let root = TestRoot::new();
        let (doubles, view) = double_clicks(std::time::Duration::ZERO);
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.secondary_click(50.0, 50.0);
        harness.click(50.0, 50.0);
        harness.secondary_click(50.0, 50.0);
        assert_eq!(doubles.get(), 0);
    }

    #[test]
    fn a_headless_window_paints_once_for_a_change_and_once_for_each_screenshot() {
        use crate::reactive::{SignalGet, SignalUpdate};
        let root = TestRoot::new();
        let colour = crate::reactive::RwSignal::new(peniko::color::palette::css::RED);
        let view = Empty::new().style(move |s| s.size_full().background(colour.get()).focusable());
        let view_id = view.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 50.0);
        view_id.request_focus();
        harness.rebuild();
        harness.counts();

        colour.set(peniko::color::palette::css::BLUE);
        crate::Timer::after(std::time::Duration::from_millis(5), || {});
        harness.advance_clock(std::time::Duration::from_millis(10));
        harness.key_press(Key::Character("a".into()), Code::KeyA, Modifiers::empty());
        harness.click(10.0, 10.0);
        harness.settle().unwrap();
        assert_eq!(harness.counts().paints, 1, "one frame for the colour");

        assert!(harness.with_window(|window| window.screenshot()).is_some());
        assert_eq!(harness.counts().paints, 1);
        assert!(harness.with_window(|window| window.screenshot()).is_some());
        harness.settle().unwrap();
        assert!(harness.with_window(|window| window.screenshot()).is_some());
        assert_eq!(
            harness.counts().paints,
            3,
            "two screenshots, and the frame the first leaves requested"
        );
    }

    /// Three empty views in a row, the middle one's background read from a signal.
    fn three_views() -> (HeadlessHarness, crate::reactive::RwSignal<peniko::Color>) {
        use crate::reactive::SignalGet;
        let root = TestRoot::new();
        let colour = crate::reactive::RwSignal::new(peniko::color::palette::css::RED);
        use crate::view::ParentView;
        let view = crate::views::Stack::horizontal().children((
            Empty::new().style(|s| s.size(20.0, 20.0)),
            Empty::new().style(move |s| s.size(20.0, 20.0).background(colour.get())),
            Empty::new().style(|s| s.size(20.0, 20.0)),
        ));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 50.0);
        harness.settle().unwrap();
        harness.counts();
        (harness, colour)
    }

    #[test]
    fn a_signal_write_one_effect_reads_counts_one_effect_run() {
        use crate::reactive::{Effect, SignalGet, SignalUpdate};
        let (harness, _) = three_views();
        let count = crate::reactive::RwSignal::new(0);
        Effect::new(move |_| {
            count.get();
        });
        harness.counts();

        count.set(1);
        assert_eq!(
            harness.counts(),
            crate::automation::WorkCounts {
                effect_runs: 1,
                ..Default::default()
            }
        );
    }

    #[test]
    fn a_style_change_on_one_view_counts_its_restyle_only() {
        use crate::reactive::SignalUpdate;
        let (mut harness, colour) = three_views();

        colour.set(peniko::color::palette::css::BLUE);
        harness.settle().unwrap();
        let counts = harness.counts();
        assert_eq!(counts.restyles, 1, "{counts:?}");
        assert_eq!(counts.paints, 1, "{counts:?}");
    }

    #[test]
    fn hovering_one_view_counts_only_its_restyle() {
        use crate::view::ParentView;
        let root = TestRoot::new();
        let view = crate::views::Stack::horizontal().children((
            Empty::new().style(|s| s.size(20.0, 20.0)),
            Empty::new().style(|s| {
                s.size(20.0, 20.0)
                    .hover(|s| s.background(peniko::color::palette::css::RED))
            }),
            Empty::new().style(|s| s.size(20.0, 20.0)),
        ));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 50.0);
        harness.settle().unwrap();
        harness.counts();

        harness.pointer_move(30.0, 10.0);
        harness.settle().unwrap();
        let counts = harness.counts();
        assert_eq!(counts.restyles, 1, "{counts:?}");
    }

    #[test]
    fn a_resize_counts_one_layout_pass() {
        let (mut harness, _) = three_views();

        harness.set_size(120.0, 60.0);
        harness.settle().unwrap();
        let counts = harness.counts();
        assert_eq!(counts.layouts, 1, "{counts:?}");
        assert_eq!(counts.paints, 1, "{counts:?}");
    }

    #[test]
    fn a_screenshot_counts_one_paint_and_settling_with_nothing_to_do_counts_nothing() {
        let (mut harness, _) = three_views();

        harness.settle().unwrap();
        assert_eq!(harness.counts(), crate::automation::WorkCounts::default());
        assert!(harness.with_window(|window| window.screenshot()).is_some());
        assert_eq!(harness.counts().paints, 1);
    }

    #[test]
    fn a_second_read_with_nothing_between_gives_zeros() {
        use crate::reactive::SignalUpdate;
        let (mut harness, colour) = three_views();
        colour.set(peniko::color::palette::css::BLUE);
        harness.set_size(120.0, 60.0);
        harness.settle().unwrap();
        assert!(harness.with_window(|window| window.screenshot()).is_some());

        let first = harness.counts();
        assert!(
            first.effect_runs > 0 && first.restyles > 0 && first.layouts > 0 && first.paints > 0,
            "{first:?}"
        );
        assert_eq!(harness.counts(), crate::automation::WorkCounts::default());
    }

    /// `resize` runs what a `WindowResized` listener queues and lays the view out before it
    /// returns.
    fn assert_a_resize_runs_the_work_it_queues(resize: fn(&mut HeadlessHarness), width: f64) {
        let root = TestRoot::new();
        let ran = Rc::new(Cell::new(false));
        let seen = ran.clone();
        let view = Empty::new()
            .style(|s: Style| s.width_full().height(10.0))
            .on_event_cont(listener::WindowResized, move |_, _| {
                let seen = seen.clone();
                crate::Timer::after(std::time::Duration::ZERO, move || seen.set(true));
            });
        let id = view.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.settle().unwrap();
        ran.set(false);
        resize(&mut harness);
        assert_eq!(
            (ran.get(), id.layout_rect_in_parent().width()),
            (true, width),
            "the listener's timer ran, and the view's width"
        );
    }

    #[test]
    fn set_size_runs_the_updates_and_app_work_the_resize_queues() {
        assert_a_resize_runs_the_work_it_queues(
            |harness| {
                harness.set_size(400.0, 300.0);
            },
            400.0,
        );
    }

    #[test]
    fn set_scale_runs_the_app_work_the_resize_queues() {
        assert_a_resize_runs_the_work_it_queues(
            |harness| {
                harness.set_scale(2.0);
            },
            100.0,
        );
    }

    #[test]
    fn a_resize_at_os_scale_2_gives_the_logical_size_asked_for() {
        let root = TestRoot::new();
        let resized = Rc::new(RefCell::new(Vec::new()));
        let view = {
            let resized = resized.clone();
            Empty::new().on_event_cont(listener::WindowResized, move |_, size: &Size| {
                resized.borrow_mut().push(*size)
            })
        };
        let mut harness = HeadlessHarness::new_with_size(root, view, 100., 100.);
        harness.set_scale(2.);
        resized.borrow_mut().clear();

        harness.set_size(400., 300.);

        assert_eq!(*resized.borrow(), [Size::new(400., 300.)]);
        harness.with_window(|window| {
            assert_eq!(window.window_state.root_size, Size::new(400., 300.));
        });
    }

    /// The surface size and scale the platform window reports.
    fn platform_window(harness: &HeadlessHarness) -> (PhysicalSize<u32>, f64) {
        harness.with_window(|window| (window.window.surface_size(), window.window.scale_factor()))
    }

    #[test]
    fn the_platform_window_reports_the_size_and_scale_a_harness_sets() {
        let root = TestRoot::new();
        let mut harness = HeadlessHarness::new_with_size(root, Empty::new(), 800., 600.);
        let on_screen = |harness: &HeadlessHarness| {
            Window::from(harness.window_id())
                .inner_bounds()
                .map(|bounds| bounds.size())
        };

        harness.set_scale(2.);
        assert_eq!(
            platform_window(&harness),
            (PhysicalSize::new(1600, 1200), 2.)
        );
        assert_eq!(
            harness.with_window(|window| window.window_state.root_size),
            Size::new(800., 600.),
            "a scale change keeps the logical size"
        );
        assert_eq!(on_screen(&harness), Some(Size::new(800., 600.)));

        harness.set_size(400., 300.);
        assert_eq!(platform_window(&harness), (PhysicalSize::new(800, 600), 2.));
        assert_eq!(on_screen(&harness), Some(Size::new(400., 300.)));
    }

    #[test]
    fn a_resize_rounds_to_whole_physical_pixels() {
        let root = TestRoot::new();
        let mut harness = HeadlessHarness::new_with_size(root, Empty::new(), 100., 100.);
        let size =
            |harness: &HeadlessHarness| harness.with_window(|window| window.window_state.root_size);

        harness.set_size(100.4, 50.5);
        assert_eq!(size(&harness), Size::new(100., 51.), "halves round up");

        harness.set_scale(2.);
        harness.set_size(100.4, 50.6);
        assert_eq!(size(&harness), Size::new(100.5, 50.5));
    }

    /// A 100x100 harness on a canvas painted by `paint`, built but not updated.
    fn painted_by(paint: impl Fn(&mut crate::context::PaintCx) + 'static) -> HeadlessHarness {
        let root = TestRoot::new();
        let view = crate::views::Canvas::new(move |cx, _| paint(cx)).style(|s| s.size_full());
        HeadlessHarness::new_with_size(root, view, 100.0, 100.0)
    }

    fn square() -> peniko::kurbo::Rect {
        peniko::kurbo::Rect::new(0.0, 0.0, 10.0, 10.0)
    }

    fn push_layer(cx: &mut crate::context::PaintCx) {
        use floem_renderer::Renderer;
        cx.push_layer(
            peniko::Mix::Normal,
            0.5,
            peniko::kurbo::Affine::IDENTITY,
            &square(),
        );
    }

    #[test]
    #[should_panic(expected = "the view's paint ran")]
    fn a_click_paints_the_view() {
        painted_by(|_| panic!("the view's paint ran")).click(5.0, 5.0);
    }

    #[test]
    #[should_panic(expected = "(Canvas) left a clip pushed at the end of the frame")]
    fn a_view_that_leaves_a_clip_pushed_fails_the_update_that_paints_it() {
        painted_by(|cx| cx.clip(&square())).rebuild();
    }

    #[test]
    #[should_panic(expected = "(Canvas) left a layer pushed at the end of the frame")]
    fn a_view_that_leaves_a_layer_pushed_fails_the_update_that_paints_it() {
        painted_by(push_layer).rebuild();
    }

    #[test]
    #[should_panic(expected = "(Canvas) left a clip pushed at the end of the frame")]
    fn a_clip_is_not_popped_by_popping_a_layer() {
        painted_by(|cx| {
            cx.clip(&square());
            floem_renderer::Renderer::pop_layer(&mut **cx);
        })
        .rebuild();
    }

    #[test]
    fn popping_with_nothing_pushed_passes_the_frame_check() {
        let mut harness = painted_by(|cx| {
            cx.clear_clip();
            floem_renderer::Renderer::pop_layer(&mut **cx);
        });
        harness.rebuild();
        assert_eq!(harness.counts().paints, 1);
    }

    #[test]
    #[should_panic(expected = "(Canvas) popped a clip pushed by ")]
    fn a_view_that_pops_its_parents_clip_is_named_rather_than_the_parent() {
        use crate::view::ParentView;
        let root = TestRoot::new();
        let child = crate::views::Canvas::new(|cx, _| cx.clear_clip()).style(|s| s.size_full());
        let view = crate::views::Stack::new().children(child).style(|s| {
            s.size_full()
                .overflow_x(taffy::Overflow::Hidden)
                .overflow_y(taffy::Overflow::Hidden)
        });
        HeadlessHarness::new_with_size(root, view, 100.0, 100.0).rebuild();
    }

    #[test]
    #[should_panic(expected = "(Canvas) left a clip pushed at the end of the frame")]
    fn paint_record_checks_the_frame_it_records() {
        painted_by(|cx| cx.clip(&square())).paint_record();
    }

    #[test]
    fn clips_and_layers_popped_in_order_pass_the_frame_check() {
        let mut harness = painted_by(|cx| {
            cx.clip(&square());
            push_layer(cx);
            cx.clip(&square());
            cx.clear_clip();
            floem_renderer::Renderer::pop_layer(&mut **cx);
            cx.clear_clip();
        });
        harness.rebuild();
        assert_eq!(harness.counts().paints, 1);
    }

    #[test]
    fn an_update_paints_one_frame_when_a_paint_was_requested_and_none_otherwise() {
        use crate::reactive::SignalUpdate;
        let (mut harness, colour) = three_views();
        colour.set(peniko::color::palette::css::BLUE);
        harness.rebuild();
        assert_eq!(harness.counts().paints, 1, "a colour change");
        harness.rebuild();
        assert_eq!(harness.counts().paints, 0, "nothing changed");
        harness.settle().unwrap();
        assert_eq!(harness.counts().paints, 0, "nothing changed in a settle");
    }

    /// Draws its number in a box of a fixed size, and asks for a layout when it is given another
    /// or, if `in_paint`, each time it paints.
    struct Number {
        id: ViewId,
        number: u32,
        drawn: Rc<RefCell<Vec<u32>>>,
        in_paint: bool,
    }

    impl View for Number {
        fn id(&self) -> ViewId {
            self.id
        }

        fn update(&mut self, _: &mut crate::context::UpdateCx, state: Box<dyn std::any::Any>) {
            self.number = *state.downcast().unwrap();
            self.id.request_layout();
        }

        fn paint(&mut self, _: &mut crate::context::PaintCx) {
            self.drawn.borrow_mut().push(self.number);
            if self.in_paint {
                self.id.request_layout();
            }
        }
    }

    type Drawn = Rc<RefCell<Vec<u32>>>;

    fn draws_a_number(in_paint: bool) -> (HeadlessHarness, ViewId, Drawn) {
        let root = TestRoot::new();
        let drawn = Drawn::default();
        let id = ViewId::new();
        let view = Number {
            id,
            number: 0,
            drawn: drawn.clone(),
            in_paint,
        };
        let view = view.style(|s: Style| s.size(50.0, 20.0));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.settle().unwrap();
        harness.advance_clock(Duration::from_secs(1));
        drawn.borrow_mut().clear();
        harness.counts();
        (harness, id, drawn)
    }

    #[test]
    fn a_view_that_asks_for_a_layout_is_painted_once_though_no_box_moves() {
        let (mut harness, id, drawn) = draws_a_number(false);
        for number in [1, 2] {
            id.update_state(number);
            for _ in 0..3 {
                id.request_layout();
            }
            harness.advance_clock(Duration::from_secs(1));
            assert_eq!(drawn.take(), [number]);
        }
        harness.counts();
        harness.advance_clock(Duration::from_secs(1));
        assert_eq!(harness.counts().paints, 0, "at rest");
    }

    #[test]
    fn a_view_that_asks_for_a_layout_as_it_paints_does_not_paint_for_ever() {
        let (mut harness, id, drawn) = draws_a_number(true);
        id.update_state(7_u32);
        harness.advance_clock(Duration::from_secs(1));
        assert_eq!(drawn.take(), [7]);
        assert_eq!(harness.counts().paints, 1);
    }

    #[test]
    fn a_layout_that_a_view_asks_for_as_it_paints_is_done_and_painted() {
        /// Finds out as it paints that it needs to be wider.
        struct Grows {
            id: ViewId,
            width: f64,
            drawn: Rc<RefCell<Vec<f64>>>,
        }

        impl View for Grows {
            fn id(&self) -> ViewId {
                self.id
            }

            fn measure(&mut self, _: &mut crate::view::MeasureCx) -> Option<Size> {
                Some(Size::new(self.width, 10.0))
            }

            fn paint(&mut self, _: &mut crate::context::PaintCx) {
                self.drawn.borrow_mut().push(self.id.local_rect().width());
                if self.width < 40.0 {
                    self.width = 40.0;
                    self.id.request_mark_view_layout_dirty();
                    self.id.request_layout();
                }
            }
        }

        let root = TestRoot::new();
        let drawn = Rc::new(RefCell::new(Vec::new()));
        let grows = Grows {
            id: ViewId::new(),
            width: 20.0,
            drawn: drawn.clone(),
        };
        let row = Stack::horizontal().children(grows);
        let mut harness = HeadlessHarness::new_with_size(root, row, 100.0, 100.0);
        harness.settle().unwrap();
        harness.advance_clock(Duration::from_secs(1));
        assert_eq!(*drawn.borrow(), [20.0, 40.0]);
    }

    #[test]
    fn a_view_that_requests_a_paint_while_painting_settles_and_paints_again_at_the_next_pass() {
        let mut harness = painted_by(|cx| cx.target_id.owning_id().request_paint());
        let bound = std::time::Duration::from_secs(2);
        assert_eq!(harness.settle_within(bound), Ok(()));
        assert_eq!(harness.counts().paints, 1, "the first settle");
        assert_eq!(harness.settle_within(bound), Ok(()));
        assert_eq!(harness.counts().paints, 1, "the second settle");
        harness.rebuild();
        assert_eq!(harness.counts().paints, 1, "a rebuild");
    }

    #[test]
    fn a_paint_that_asks_for_another_from_a_zero_delay_timer_does_not_hold_an_input_call() {
        let paints = Rc::new(Cell::new(0));
        let seen = paints.clone();
        let mut harness = painted_by(move |cx| {
            seen.set(seen.get() + 1);
            assert!(seen.get() < 100, "one input call keeps painting");
            let id = cx.target_id.owning_id();
            crate::Timer::after(std::time::Duration::ZERO, move || id.request_paint());
        });
        harness.pointer_move(5.0, 5.0);
        let first = paints.get();
        assert!(first > 0);
        harness.pointer_move(6.0, 6.0);
        assert!(paints.get() > first, "the next call paints what was asked");
    }

    #[test]
    fn a_dispatched_event_paints_what_its_listener_asks_for() {
        use crate::event::{Event, WindowEvent};
        let root = TestRoot::new();
        let view = Empty::new().style(|s: Style| s.size_full());
        let id = view.view_id();
        let view = view.on_event_cont(listener::WindowGainedFocus, move |_, _| id.request_paint());
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.settle().unwrap();
        harness.counts();
        harness.dispatch_event(Event::Window(WindowEvent::FocusGained));
        assert_eq!(harness.counts().paints, 1);
    }

    #[test]
    fn automation_input_to_a_harness_paints_what_it_changes() {
        use crate::automation::{SyntheticButton, SyntheticInput};
        let root = TestRoot::new();
        let view = Empty::new().style(|s: Style| s.size_full());
        let id = view.view_id();
        let view = view.on_event_cont(listener::PointerDown, move |_, _| id.request_paint());
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.settle().unwrap();
        let (handle, window) = (harness.automation_handle(), harness.window_id());
        harness.counts();
        std::thread::spawn(move || {
            let input = SyntheticInput::PointerDown {
                point: peniko::kurbo::Point::new(5.0, 5.0),
                button: SyntheticButton::Primary,
                modifiers: Modifiers::empty(),
            };
            drop(handle.input(window, input));
        })
        .join()
        .unwrap();
        harness.serve_automation();
        assert_eq!(harness.counts().paints, 1);
    }

    /// A harness of a 400 by 300 window at `scale`, whose view fills it and calls `resize` on a
    /// click, clicked and settled. Also the view, and the sizes the window was told of by then.
    fn resized_by_its_app(
        scale: f64,
        resize: impl Fn(Window) + 'static,
    ) -> (HeadlessHarness, crate::ViewId, Vec<Size>) {
        let root = TestRoot::new();
        let sizes = Rc::new(std::cell::RefCell::new(Vec::new()));
        let heard = sizes.clone();
        let view = Empty::new();
        let id = view.view_id();
        let view = view
            .style(|s| s.size_full())
            .on_event_cont(listener::WindowResized, move |_, size| {
                heard.borrow_mut().push(*size)
            })
            .on_event_cont(listener::Click, move |_, _| resize(id.window()));
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
        harness.set_scale(scale);
        sizes.borrow_mut().clear();
        harness.click(5.0, 5.0);
        harness.settle().unwrap();
        let sizes = sizes.take();
        (harness, id, sizes)
    }

    #[test]
    fn a_window_is_laid_out_at_the_size_its_app_asks_for() {
        const ASKED: Size = Size::new(500.0, 200.0);
        type Call = fn(Window);
        let calls: [(&str, Call); 3] = [
            ("content size", |window| window.set_inner_size(ASKED)),
            ("inner bounds", |window| {
                window.set_inner_bounds(ASKED.to_rect())
            }),
            ("outer bounds", |window| {
                window.set_outer_bounds(ASKED.to_rect())
            }),
        ];
        for scale in [1.0, 2.0] {
            for (name, call) in calls {
                let (_harness, view, sizes) = resized_by_its_app(scale, call);
                let case = format!("{name} at scale {scale}");
                assert_eq!(
                    view.layout_rect_in_parent().size(),
                    ASKED,
                    "{case}: the view"
                );
                assert_eq!(sizes, [ASKED], "{case}: the window was told");
            }
        }
    }

    #[test]
    fn a_window_asked_for_the_size_it_has_is_not_told_of_a_resize() {
        let (_harness, _, sizes) =
            resized_by_its_app(1.0, |window| window.set_inner_size(Size::new(400.0, 300.0)));
        assert_eq!(sizes, []);
    }

    #[test]
    fn a_harnesss_size_still_sets_the_window_after_its_app_resized_it() {
        let (mut harness, view, _) =
            resized_by_its_app(2.0, |window| window.set_inner_size(Size::new(500.0, 200.0)));
        harness.set_size(320.0, 240.0);
        assert_eq!(view.layout_rect_in_parent().size(), Size::new(320.0, 240.0));
    }

    #[test]
    fn a_settle_through_a_harnesss_handle_ends_after_the_frame_a_click_changed() {
        use crate::automation::{AutomationHandle, SyntheticButton, SyntheticInput};
        use crate::reactive::SignalUpdate;
        use futures::executor::block_on;
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let (started, handle) = std::sync::mpsc::channel::<AutomationHandle>();
        let served = std::thread::spawn(move || {
            let root = TestRoot::new();
            let clicks = crate::reactive::RwSignal::new(0);
            let view = crate::views::Canvas::new(move |_, _| {
                crate::reactive::SignalGet::get(&clicks);
            })
            .style(|s| s.size_full())
            .on_event_cont(listener::Click, move |_, _| clicks.update(|c| *c += 1));
            let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
            started.send(harness.automation_handle()).unwrap();
            while let Err(std::sync::mpsc::TryRecvError::Empty) = stopped.try_recv() {
                harness.serve_automation();
                std::thread::yield_now();
            }
        });
        let handle = handle.recv().expect("the harness started");
        let window = block_on(handle.windows()).unwrap()[0].id;
        let unpainted = (0..200)
            .filter(|_| {
                block_on(handle.counts(window)).unwrap();
                let click = SyntheticInput::Click {
                    point: crate::kurbo::Point::new(5.0, 5.0),
                    button: SyntheticButton::Primary,
                    modifiers: Modifiers::empty(),
                };
                block_on(handle.input(window, click)).unwrap();
                block_on(handle.settle(window)).unwrap();
                block_on(handle.counts(window)).unwrap().paints == 0
            })
            .count();
        drop(stop);
        served.join().expect("the harness's thread ends");
        assert_eq!(unpainted, 0, "rounds settled with no frame painted");
    }

    #[test]
    fn an_automation_action_on_a_harness_paints_what_it_changes() {
        let root = TestRoot::new();
        let view = Empty::new().style(|s: Style| s.size_full());
        let id = view.view_id();
        let view = view.on_click(move |_| id.request_paint());
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.settle().unwrap();
        let (handle, window) = (harness.automation_handle(), harness.window_id());
        let click = accesskit::ActionRequest {
            action: accesskit::Action::Click,
            target_tree: accesskit::TreeId::ROOT,
            target_node: id.accesskit_id(),
            data: None,
        };
        harness.counts();
        std::thread::spawn(move || drop(handle.perform_action(window, click)))
            .join()
            .unwrap();
        harness.serve_automation();
        assert_eq!(harness.counts().paints, 1);
    }

    #[test]
    fn the_style_recalculation_methods_paint_what_was_requested() {
        let (mut harness, _) = three_views();
        for recalculate in [
            HeadlessHarness::recompute_styles,
            HeadlessHarness::process_pointer_up_styles,
        ] {
            harness.root_id().request_paint();
            recalculate(&mut harness);
            assert_eq!(harness.counts().paints, 1);
        }
    }

    #[test]
    fn with_painting_off_nothing_paints_until_it_is_on_again() {
        use crate::reactive::SignalUpdate;
        let (mut harness, colour) = three_views();
        harness.set_painting(false);
        colour.set(peniko::color::palette::css::BLUE);
        harness.rebuild();
        harness.settle().unwrap();
        harness.click(5.0, 5.0);
        assert_eq!(harness.counts().paints, 0, "while it is off");
        harness.set_painting(true);
        assert_eq!(harness.counts().paints, 0, "turning it on paints nothing");
        harness.rebuild();
        assert_eq!(harness.counts().paints, 1, "the request that waited");
    }

    #[test]
    fn a_paint_request_shows_until_cleared_though_its_frame_was_painted() {
        use crate::reactive::SignalUpdate;
        let (mut harness, colour) = three_views();
        harness.clear_paint_request();
        harness.rebuild();
        assert!(!harness.paint_requested(), "nothing changed");
        colour.set(peniko::color::palette::css::BLUE);
        harness.rebuild();
        assert_eq!(harness.counts().paints, 1);
        assert!(harness.paint_requested(), "after the frame");
        harness.clear_paint_request();
        assert!(!harness.paint_requested(), "once cleared");
    }

    #[test]
    fn process_update_no_paint_leaves_its_request_to_the_next_update_that_paints() {
        use crate::reactive::SignalUpdate;
        let (mut harness, colour) = three_views();
        colour.set(peniko::color::palette::css::BLUE);
        harness.process_update_no_paint();
        assert_eq!(harness.counts().paints, 0);
        harness.settle().unwrap();
        assert_eq!(harness.counts().paints, 1);
    }

    #[test]
    fn a_screenshot_after_a_painted_update_shows_the_current_frame() {
        use crate::reactive::{SignalGet, SignalUpdate};
        let root = TestRoot::new();
        let colour = crate::reactive::RwSignal::new(peniko::color::palette::css::RED);
        let view = Empty::new().style(move |s| s.size_full().background(colour.get()));
        let mut harness = HeadlessHarness::new_with_size(root, view, 10.0, 10.0);
        let first_pixel = |harness: &mut HeadlessHarness| {
            harness.settle().unwrap();
            let shot = harness.with_window(|window| window.screenshot()).unwrap();
            shot.data[..4].to_vec()
        };
        assert_eq!(first_pixel(&mut harness), [255, 0, 0, 255]);
        colour.set(peniko::color::palette::css::BLUE);
        assert_eq!(first_pixel(&mut harness), [0, 0, 255, 255]);
    }

    #[cfg(feature = "editor")]
    /// What a window shows and did once a view that asks for much has been built in it.
    #[derive(Debug, PartialEq)]
    struct Shown {
        /// The title and size of each of the app's windows.
        windows: Vec<(String, winit::dpi::PhysicalSize<u32>)>,
        own_window: bool,
        timers: Vec<&'static str>,
        overlay: peniko::kurbo::Rect,
        editor: peniko::kurbo::Rect,
        typed: String,
        clicks: usize,
        style: Option<peniko::Brush>,
    }

    #[cfg(feature = "editor")]
    #[test]
    fn open_gives_the_harness_the_long_form_gives() {
        use crate::style::StyleThemeExt;
        use crate::view::IntoView;
        use crate::views::{Button, TextEditor};
        use crate::window::WindowConfig;

        type Parts = Rc<RefCell<Option<(ViewId, ViewId, crate::prelude::editor::Editor)>>>;

        let shown = |open: &dyn Fn(Box<dyn FnOnce(Window) -> Stack>) -> HeadlessHarness| {
            let timers = Rc::new(RefCell::new(Vec::new()));
            let clicks = Rc::new(Cell::new(0));
            let own = Rc::new(Cell::new(false));
            let parts: Parts = Default::default();
            let view = {
                let (timers, clicks, own, parts) =
                    (timers.clone(), clicks.clone(), own.clone(), parts.clone());
                move |window: Window| {
                    own.set(Window::current() == window);
                    window.set_title("Built");
                    Window::open(|_| Empty::new(), WindowConfig::default().title("Other"));
                    for (name, ms) in [("later", 20), ("soon", 10)] {
                        let timers = timers.clone();
                        crate::Timer::after(Duration::from_millis(ms), move || {
                            timers.borrow_mut().push(name)
                        });
                    }
                    let overlay = window
                        .add_overlay(|| Empty::new().style(|s| s.size(30, 20).inset_left(7)))
                        .unwrap();
                    let editor = TextEditor::new("one").style(|s| s.size(200, 100));
                    *parts.borrow_mut() = Some((overlay, editor.id(), editor.editor().clone()));
                    Stack::vertical().children((
                        editor.into_any(),
                        Button::new()
                            .on_click(move |_| clicks.set(clicks.get() + 1))
                            .style(|s| s.size(50, 50).with_theme(|s, t| s.background(t.primary())))
                            .into_any(),
                    ))
                }
            };
            let mut harness = open(Box::new(view));
            harness.settle().unwrap();
            harness.advance_clock(Duration::from_millis(30));
            harness.settle().unwrap();
            let (overlay, editor, doc) = parts.take().unwrap();
            harness.click(100., 50.);
            harness.type_text("x");
            harness.click(25., 125.);
            harness.settle().unwrap();
            let button = harness.element_id_at(25., 125.).unwrap().owning_id();
            let windows = with_app(|app| {
                let windows = app.windows();
                let told = |id| {
                    let window = &app.window_mut(id).unwrap().window;
                    (window.title(), window.surface_size())
                };
                windows.into_iter().map(told).collect()
            });
            let picture = harness.with_window(|window| window.screenshot()).unwrap();
            let shown = Shown {
                windows,
                own_window: own.get(),
                timers: timers.take(),
                overlay: harness.layout_rect_in_parent(overlay),
                editor: harness.layout_rect_in_parent(editor),
                typed: doc.doc().text().to_string(),
                clicks: clicks.get(),
                style: harness.computed_style(button).get(crate::style::Background),
            };
            (shown, picture)
        };

        let (opened, picture) = shown(&|view| HeadlessHarness::open(view, (300., 200.)));
        let (long, long_picture) = shown(&|view| {
            let root = TestRoot::new();
            HeadlessHarness::new_with_size(root, view(Window::current()), 300., 200.)
        });
        assert_eq!(
            opened.windows[0],
            ("Built".into(), PhysicalSize::new(300, 200))
        );
        assert_eq!(opened.windows[1].0, "Other");
        assert!(opened.own_window);
        assert_eq!(opened.timers, ["soon", "later"]);
        assert_eq!(opened.clicks, 1);
        assert!(opened.typed.contains('x'), "{}", opened.typed);
        assert_eq!(opened, long);
        assert_eq!(
            (picture.width, picture.height),
            (long_picture.width, long_picture.height)
        );
        assert!(picture.data == long_picture.data, "the pictures differ");
    }

    #[test]
    fn a_view_that_panics_leaves_the_thread_fit_for_the_next_harness() {
        let ran = Rc::new(Cell::new(0));
        let tick = RwSignal::new(0);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let ran = ran.clone();
            let _ = HeadlessHarness::open(
                move |_| -> Empty {
                    Effect::new(move |_| {
                        tick.get();
                        ran.set(ran.get() + 1);
                    });
                    crate::Timer::after(Duration::ZERO, || panic!("a timer of the lost window"));
                    Window::open(|_| Empty::new(), None);
                    panic!("no view today");
                },
                (100., 100.),
            );
        }));
        let message = *panicked.unwrap_err().downcast::<&str>().unwrap();
        assert_eq!(message, "no view today", "the view's own panic is told");
        assert!(!harness_alive_here());
        assert_eq!(open_roots(), []);
        assert_eq!(current_root(), None);
        let before = ran.get();
        tick.set(1);
        assert_eq!(ran.get(), before, "the window's effects are gone");

        let mut next =
            HeadlessHarness::open(|_| Empty::new().style(|s| s.size(40, 40)), (100., 100.));
        next.advance_clock(Duration::from_secs(1));
        next.settle().unwrap();
        assert_eq!(with_app(|app| app.windows().len()), 1);
        drop(next);
        // A test that runs a whole app can follow on the thread too.
        let app = HeadlessApp::start(Application::new_headless(Default::default()));
        drop(app);
    }

    #[test]
    fn a_view_that_panics_leaves_the_harness_beside_it_alone() {
        let count = RwSignal::new(0);
        let mut beside = HeadlessHarness::open(
            move |_| Label::new(move || count.get()).on_click(move |_| count.set(1)),
            (100., 100.),
        );
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = HeadlessHarness::open(
                |_| -> Empty {
                    Window::open(|_| Empty::new(), None);
                    panic!("no view today");
                },
                (100., 100.),
            );
        }));
        assert!(panicked.is_err());
        beside.click(5., 5.);
        beside.settle().unwrap();
        assert_eq!(count.get(), 1);
        assert_eq!(with_app(|app| app.windows().len()), 1);
    }

    #[test]
    fn harnesses_open_one_after_the_other_and_side_by_side() {
        let open = |count: RwSignal<i32>| {
            HeadlessHarness::open(
                move |window| {
                    assert_eq!(Window::current(), window);
                    Empty::new().style(|s| s.size(100, 100)).on_click(move |_| {
                        assert_eq!(Window::current(), window);
                        count.update(|n| *n += 1);
                    })
                },
                (100., 100.),
            )
        };
        for _ in 0..2 {
            let clicks = RwSignal::new(0);
            open(clicks).click(50., 50.);
            assert_eq!(clicks.get(), 1);
        }
        let (a, b) = (RwSignal::new(0), RwSignal::new(0));
        let (mut first, mut second) = (open(a), open(b));
        first.click(50., 50.);
        assert_eq!((a.get(), b.get()), (1, 0));
        second.click(50., 50.);
        second.click(50., 50.);
        assert_eq!((a.get(), b.get()), (1, 2));
        drop(first);
        second.click(50., 50.);
        assert_eq!((a.get(), b.get()), (1, 3));
    }
}
