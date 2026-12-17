//! Headless harness for UI testing and benchmarking.
//!
//! This module provides utilities for running Floem views without creating
//! an actual window. It allows simulating user interactions and verifying
//! view behavior in tests and benchmarks.
//!
//! # Example
//!
//! ```rust,no_run
//! use floem::headless::{HeadlessHarness, TestRoot};
//! use floem::prelude::*;
//!
//! let root = TestRoot::new();
//! let mut harness = HeadlessHarness::new(
//!     root,
//!     Stack::new().children((
//!         Button::new().children("Behind").style(|s| s.z_index(1)),
//!         Button::new().children("In Front").style(|s| s.z_index(10)),
//!     ))
//! );
//!
//! // Simulate a click at (50, 50)
//! let result = harness.pointer_down(50.0, 50.0);
//! ```

use std::cell::RefCell;
use std::rc::Rc;

use peniko::kurbo::{Point, Size};

use crate::context::InteractionState;
use crate::event::path::hit_test;
use crate::event::{Event, ImeEvent, KeyEvent};
use crate::paint::{PaintRecord, Renderer};
use crate::platform::{Duration, Instant};
use crate::style::{Style, StyleSelector};
use crate::view::IntoView;
use crate::view::ViewId;
use crate::window::clock::Clock;
use crate::window::handle::{WindowHandle, set_current_view};
use crate::{ElementId, View};
use ui_events::keyboard::{Code, Key, KeyState, Modifiers};

/// A test root that owns a root ViewId and sets it as the current view.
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
    pub fn new() -> Self {
        let root_id = ViewId::new_root();
        root_id.set_clock(Clock::Held(Instant::now()));
        set_current_view(root_id);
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
/// HeadlessHarness manages a view tree and provides methods to simulate
/// user interactions without creating an actual window.
///
/// Internally, it uses a headless `WindowHandle` to ensure behavior
/// matches real window behavior, including the full `process_update()` cycle
/// for style recalculation and layout.
///
/// When dropped, it fails the test on any [diagnostic](crate::diagnostics) raised on its thread
/// while it lived that the test did not expect with [`Self::expect_diagnostic`], unless
/// [`Self::ignore_diagnostics`] turned the check off. A harness's teardown, which stops every
/// effect of its views, is not checked, whether its own or another's on the same thread.
pub struct HeadlessHarness {
    pub(crate) window_handle: WindowHandle,
    timers: Timers,
    diagnostics: Option<crate::diagnostics::DiagnosticsGuard>,
    automation: std::cell::OnceCell<(
        std::sync::Arc<crate::automation::Shared>,
        floem_reactive::DiagnosticHook,
    )>,
}

impl HeadlessHarness {
    /// Create a new headless harness with the given root view.
    ///
    /// The view will be set up with default size (800x600) and scale (1.0).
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
        Self::from_window_handle(WindowHandle::new_headless(root.id(), view, size, 1.0))
    }

    pub(crate) fn from_window_handle(window_handle: WindowHandle) -> Self {
        Self {
            window_handle,
            timers: Timers::default(),
            diagnostics: Some(crate::diagnostics::DiagnosticsGuard::for_harness()),
            automation: std::cell::OnceCell::new(),
        }
    }

    /// Set the window size and rebuild layout.
    pub fn set_size(&mut self, width: f64, height: f64) -> &mut Self {
        self.window_handle.size(Size::new(width, height));
        self
    }

    /// Set the window scale factor.
    pub fn set_scale(&mut self, scale: f64) -> &mut Self {
        self.window_handle.os_scale(scale);
        self
    }

    /// Moves the time animations and style transitions read forward by `by`. That time stands
    /// still otherwise, however long the test takes.
    pub fn advance_clock(&mut self, by: Duration) {
        let root = self.root_id();
        let mut clock = root.clock();
        clock.advance(by);
        root.set_clock(clock);
    }

    /// Repeats floem's work until none is left, as [`crate::settle`] describes, waiting at most
    /// [`DEFAULT_SETTLE_BOUND`](crate::settle::DEFAULT_SETTLE_BOUND). It does not move the
    /// clock: a timer or animation not yet due is not pending.
    pub fn settle(&mut self) -> Result<(), crate::settle::SettleError> {
        self.settle_within(crate::settle::DEFAULT_SETTLE_BOUND)
    }

    /// [`Self::settle`], failing with what is still pending once `bound` has passed.
    pub fn settle_within(&mut self, bound: Duration) -> Result<(), crate::settle::SettleError> {
        settle_window(&mut self.window_handle, &mut self.timers, bound)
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
    /// Note: When using the headless WindowHandle, this is typically called
    /// automatically via `process_update_no_paint()` after event dispatch.
    pub fn rebuild(&mut self) {
        self.process_update_no_paint();
        // process a second time to handle updates after processing deferred updates
        self.process_update_no_paint();
    }

    /// process update messages
    ///
    /// this can be used so that style requests can be integrated into the window state without restyling
    pub fn process_update_messages(&mut self) {
        self.window_handle.process_update_messages();
    }

    /// Run pending reactive effects and process all updates.
    ///
    /// Returns `true` if a repaint would be scheduled (style or layout changed).
    /// This is the return value from the underlying `WindowHandle::process_update_no_paint()`.
    ///
    /// Use this method when you need to verify that style/layout changes
    /// trigger repaints:
    /// ```rust,ignore
    /// signal.set(new_value);
    /// let needs_repaint = harness.process_update_no_paint();
    /// assert!(needs_repaint, "Style change should trigger repaint");
    /// ```
    pub fn process_update_no_paint(&mut self) {
        // Process any scheduled updates (style/layout requests from previous frame)
        self.window_handle.process_scheduled_updates();

        // Run style and layout passes, returning whether paint is needed
        self.window_handle.process_update_no_paint()
    }

    /// Get the root view ID.
    pub fn root_id(&self) -> ViewId {
        self.window_handle.id
    }

    /// Returns the `winit::window::WindowId` of the underlying headless window.
    pub fn window_id(&self) -> winit::window::WindowId {
        self.window_handle.window_id()
    }

    /// Dispatch an event to the view tree.
    ///
    /// This uses the full WindowHandle event dispatch and processing,
    /// including the `process_update()` cycle that handles:
    /// - Update messages
    /// - Style recalculation
    /// - Layout passes
    pub fn dispatch_event(&mut self, event: Event) -> EventResult {
        self.window_handle.event(event);
        // the normal floem window will drive updates when rendering frames. the headless window processes updates after all events
        self.process_update_no_paint();
        #[cfg(test)]
        if self.window_handle.show_pending_context_menu() {
            self.process_update_no_paint();
        }

        // Note: WindowHandle::event() doesn't return propagation info,
        // so we return a basic result. The important thing is that the
        // full process_update() cycle runs.
        EventResult {
            handled: true,
            consumed: false,
        }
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
            crate::automation::serve(
                &shared,
                &mut HarnessWindow {
                    window: &mut self.window_handle,
                    timers: &mut self.timers,
                },
            );
        }
    }

    /// Simulate a pointer down event at the given position.
    pub fn pointer_down(&mut self, x: f64, y: f64) -> EventResult {
        self.dispatch_event(create_pointer_down(x, y))
    }

    /// Simulate a pointer up event at the given position.
    pub fn pointer_up(&mut self, x: f64, y: f64) -> EventResult {
        self.dispatch_event(create_pointer_up(x, y))
    }

    /// Simulate a pointer move event to the given position.
    pub fn pointer_move(&mut self, x: f64, y: f64) -> EventResult {
        self.dispatch_event(create_pointer_move(x, y))
    }

    /// Simulate a pointer leave window event to the given position.
    pub fn pointer_leave(&mut self) -> EventResult {
        self.dispatch_event(create_pointer_leave())
    }

    /// Simulate a click (pointer down + pointer up) at the given position.
    pub fn click(&mut self, x: f64, y: f64) -> EventResult {
        self.pointer_down(x, y);
        self.pointer_up(x, y)
    }

    /// Simulate a double click at the given position.
    pub fn double_click(&mut self, x: f64, y: f64) -> EventResult {
        self.dispatch_event(create_pointer_down_with_count(x, y, 2));
        self.dispatch_event(create_pointer_up_with_count(x, y, 2))
    }

    /// Simulate a secondary (right) click at the given position.
    pub fn secondary_click(&mut self, x: f64, y: f64) -> EventResult {
        self.dispatch_event(create_secondary_pointer_down(x, y));
        self.dispatch_event(create_secondary_pointer_up(x, y))
    }

    /// Simulate a key press with `key`, `code` and `modifiers` held, sent as the window would
    /// send it to the focused view.
    ///
    /// The key without modifiers is `key` itself.
    pub fn key_down(&mut self, key: Key, code: Code, modifiers: Modifiers) -> EventResult {
        self.dispatch_event(Event::Key(KeyEvent::synthetic(
            KeyState::Down,
            key,
            code,
            modifiers,
        )))
    }

    /// Simulate a key release, as [`Self::key_down`] presses a key.
    pub fn key_up(&mut self, key: Key, code: Code, modifiers: Modifiers) -> EventResult {
        self.dispatch_event(Event::Key(KeyEvent::synthetic(
            KeyState::Up,
            key,
            code,
            modifiers,
        )))
    }

    /// Simulate a key press and release.
    ///
    /// Space or Enter on a focused view activates it, as real input does.
    pub fn key_press(&mut self, key: Key, code: Code, modifiers: Modifiers) -> EventResult {
        self.key_down(key.clone(), code, modifiers);
        self.key_up(key, code, modifiers)
    }

    /// Simulate text entry: `text` as one IME commit, routed to the focused view.
    pub fn type_text(&mut self, text: &str) -> EventResult {
        self.dispatch_event(Event::Ime(ImeEvent::Commit(text.to_string())))
    }

    /// Simulate a touch down event at the given position.
    ///
    /// Touch pointers automatically get implicit capture per W3C Pointer Events spec.
    pub fn touch_down(&mut self, x: f64, y: f64) -> EventResult {
        self.dispatch_event(create_touch_down(x, y))
    }

    /// Simulate a touch up event at the given position.
    pub fn touch_up(&mut self, x: f64, y: f64) -> EventResult {
        self.dispatch_event(create_touch_up(x, y))
    }

    /// Simulate a touch move event to the given position.
    pub fn touch_move(&mut self, x: f64, y: f64) -> EventResult {
        self.dispatch_event(create_touch_move(x, y))
    }

    /// Simulate a tap (touch down + touch up) at the given position.
    pub fn tap(&mut self, x: f64, y: f64) -> EventResult {
        self.touch_down(x, y);
        self.touch_up(x, y)
    }

    /// Simulate a scroll wheel event at the given position.
    ///
    /// `delta_x` and `delta_y` are the scroll amounts in pixels.
    /// These are raw scroll deltas - the scroll view negates them internally.
    /// Typically: negative `delta_y` = scroll down (see lower content).
    pub fn scroll(&mut self, x: f64, y: f64, delta_x: f64, delta_y: f64) -> EventResult {
        self.dispatch_event(create_scroll_event(x, y, delta_x, delta_y))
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
    /// This is converted to pixel delta using a default line height of 20 pixels.
    pub fn scroll_lines(&mut self, x: f64, y: f64, lines_x: f32, lines_y: f32) -> EventResult {
        self.dispatch_event(create_scroll_lines_event(x, y, lines_x, lines_y))
    }

    /// Find the visual id at the given position (hit test).
    pub fn element_id_at(&self, x: f64, y: f64) -> Option<ElementId> {
        hit_test(self.root_id(), Point::new(x, y)).and_then(|v| v.last().copied())
    }

    /// Check if a view is currently in the "active" state
    /// active: pointer down and not up with the pointer in the element either by
    ///   1: remaining in or
    ///   2: returning into the element
    /// or keyboard trigger is down).
    pub fn is_active(&self, id: impl Into<ElementId>) -> bool {
        self.window_handle.window_state.is_active(id)
    }

    /// Check if a view is currently hovered.
    pub fn is_hovered(&self, id: impl Into<ElementId>) -> bool {
        self.window_handle.window_state.is_hovered(id)
    }

    #[cfg(test)]
    pub(crate) fn window_state_mut(&mut self) -> &mut crate::window::state::WindowState {
        &mut self.window_handle.window_state
    }

    /// Check if a view is currently focused.
    pub fn is_focused(&self, id: impl Into<ElementId>) -> bool {
        self.window_handle.window_state.is_focused(id)
    }

    /// Check if a view has pointer capture.
    pub fn has_capture(&self, id: impl Into<ElementId>) -> bool {
        self.window_handle.window_state.has_capture(id)
    }

    /// Get the current interaction state for a view.
    ///
    /// This returns the same state used during style computation to determine
    /// which style selectors (hover, active, focused, etc.) apply to the view.
    pub fn get_interaction_state(&mut self, id: impl Into<ElementId>) -> InteractionState {
        let id: ElementId = id.into();
        let view_id = id.owning_id();
        crate::style::StyleCx::get_interact_state(&self.window_handle.window_state, view_id)
    }

    /// Check if a view has styles defined for the given selector.
    ///
    /// For example, `has_style_for_selector(id, StyleSelector::Active)` returns true
    /// if the view has an `:active` style defined.
    pub fn has_style_for_selector(&mut self, id: ViewId, selector: StyleSelector) -> bool {
        self.window_handle
            .window_state
            .has_style_for_sel(id, selector)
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
    /// let style = harness.get_computed_style(id);
    /// let bg = style.get(Background);
    /// assert!(bg.is_some(), "Background should be set when :active");
    /// ```
    pub fn get_computed_style(&self, id: ViewId) -> Style {
        id.state().borrow().computed_style.clone()
    }

    /// Trigger a style recalculation pass.
    ///
    /// This runs the full process_update cycle which includes style recalculation.
    /// With the headless WindowHandle, this is typically called automatically
    /// after event dispatch, but can be called manually if needed.
    pub fn recompute_styles(&mut self) {
        self.window_handle.process_update_no_paint();
    }

    /// Request style recalculation for views with Active selector, then recompute.
    ///
    /// This simulates the full pointer-up flow:
    /// 1. Run style recalculation via process_update
    pub fn process_pointer_up_styles(&mut self) {
        // requests for style updates caused by mouse events are handled in the event code

        // Run full update cycle
        self.window_handle.process_update_no_paint();
    }

    /// Check if a repaint was requested.
    ///
    /// This is useful for verifying that style changes trigger repaints.
    pub fn paint_requested(&self) -> bool {
        self.window_handle.window_state.request_paint
    }

    /// Clear the paint request flag.
    ///
    /// Call this before an operation to then check if it triggered a repaint.
    pub fn clear_paint_request(&mut self) {
        self.window_handle.window_state.request_paint = false;
    }

    /// Check if a view has pending style changes.
    pub fn has_pending_style_change(&self, id: ViewId) -> bool {
        self.window_handle
            .window_state
            .style_dirty
            .contains_key(&id)
    }

    /// Check if there are scheduled updates for the next frame.
    ///
    /// This is useful for testing transitions, which schedule style updates
    /// to animate across frames.
    pub fn has_scheduled_updates(&self) -> bool {
        !self.window_handle.window_state.scheduled_updates.is_empty()
    }

    /// Check if a view is in the style_dirty set.
    ///
    /// Views in this set will be processed during the next style pass.
    pub fn is_style_dirty(&self, id: ViewId) -> bool {
        self.window_handle
            .window_state
            .style_dirty
            .contains_key(&id)
    }

    /// Get the layout rectangle for a view.
    ///
    /// This is the rectangle in window coordinates where the view is positioned.
    pub fn get_layout_rect(&self, id: ViewId) -> peniko::kurbo::Rect {
        id.get_layout_rect()
    }

    /// Get the size of a view from its layout.
    pub fn get_size(&self, id: ViewId) -> Option<Size> {
        id.get_size()
    }

    pub fn get_view(&self, id: ViewId) -> Rc<RefCell<Box<dyn View + 'static>>> {
        id.view()
    }

    /// Get the content rectangle for a view (excluding padding/borders).
    pub fn get_content_rect(&self, id: ViewId) -> peniko::kurbo::Rect {
        id.get_content_rect()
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
    pub fn paint_record(&mut self) -> PaintRecord {
        let state = &self.window_handle.window_state;
        let record = PaintRecord::new(state.root_size * state.os_scale, state.effective_scale());
        let previous = std::mem::replace(
            self.window_handle.paint_state.renderer_mut(),
            Renderer::Recording(record),
        );
        self.window_handle.paint();
        match std::mem::replace(self.window_handle.paint_state.renderer_mut(), previous) {
            Renderer::Recording(record) => record,
            _ => unreachable!("the recording renderer is swapped out only here"),
        }
    }

    /// Trigger a paint operation (without returning the image).
    ///
    /// This runs the full paint cycle including overlays and drag overlay.
    pub fn paint(&mut self) {
        self.window_handle.paint();
    }
}

/// The timers `exec_after` requested on a harness's thread, which it runs itself: a harness has
/// no app to run them.
type Timers = std::collections::HashMap<crate::action::TimerToken, crate::action::Timer>;

/// Moves the timer requests and cancels queued on this thread into `timers`. Animation-frame
/// timers stay queued: a harness paints no frames.
fn take_timers(timers: &mut Timers) {
    use crate::app::{APP_UPDATE_EVENTS, AppUpdateEvent};
    let events = APP_UPDATE_EVENTS.with(|events| std::mem::take(&mut *events.borrow_mut()));
    let mut kept = Vec::new();
    for event in events {
        match event {
            AppUpdateEvent::RequestTimer { timer } => {
                timers.insert(timer.token, timer);
            }
            AppUpdateEvent::CancelTimer { timer } if timers.contains_key(&timer) => {
                timers.remove(&timer);
            }
            event => kept.push(event),
        }
    }
    APP_UPDATE_EVENTS.with(|events| {
        let mut events = events.borrow_mut();
        kept.append(&mut events);
        *events = kept;
    });
}

/// Settles a harness's window, as [`HeadlessHarness::settle`] describes.
fn settle_window(
    window: &mut WindowHandle,
    timers: &mut Timers,
    bound: Duration,
) -> Result<(), crate::settle::SettleError> {
    let state = RefCell::new((window, timers));
    crate::settle::settle_with(
        bound,
        || {
            let (window, timers) = &mut *state.borrow_mut();
            settle_pass(window, timers);
        },
        || {
            let (window, timers) = &mut *state.borrow_mut();
            pending(window, timers)
        },
    )
}

/// One round of a harness's work: ext actions fired on this thread, queued effects, due timers,
/// then the update passes.
fn settle_pass(window: &mut WindowHandle, timers: &mut Timers) {
    crate::ext_event::run_ext_triggers();
    floem_reactive::Runtime::drain_pending_work();
    take_timers(timers);
    crate::app::handle::run_due_timers(timers, window.id.now(), |_| true);
    window.process_scheduled_updates();
    window.process_update_no_paint();
}

/// What a harness's settle still waits for.
fn pending(window: &mut WindowHandle, timers: &mut Timers) -> Vec<crate::settle::PendingItem> {
    use crate::settle::{PendingItem, PendingKind};
    take_timers(timers);
    let now = window.id.now();
    let mut items = Vec::new();
    if floem_reactive::Runtime::has_pending_work() {
        items.push(PendingItem::of(PendingKind::Effects));
    }
    if crate::ext_event::ext_triggers_queued_here() {
        items.push(PendingItem::of(PendingKind::ExtActions));
    }
    if window.has_pending_updates() {
        items.push(PendingItem::of(PendingKind::Updates));
    }
    if timers.values().any(|timer| timer.deadline <= now) {
        items.push(PendingItem::of(PendingKind::Timers));
    }
    items.extend(crate::settle::guards_here());
    items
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
        // Clean up the view tree and reactive scope to ensure test isolation.
        // Without this, views and reactive effects from previous tests can
        // persist in VIEW_STORAGE and interfere with subsequent tests.
        crate::diagnostics::harness_teardown(|| self.window_handle.cleanup());
        if let Some((shared, _)) = self.automation.get() {
            shared.close();
        }
        if let Some(problems) = problems {
            panic!("{problems}");
        }
    }
}

struct HarnessWindow<'a> {
    window: &'a mut WindowHandle,
    timers: &'a mut Timers,
}

impl crate::automation::AutomationWindows for HarnessWindow<'_> {
    fn ids(&self) -> Vec<winit::window::WindowId> {
        vec![self.window.window_id()]
    }

    fn window(&mut self, id: winit::window::WindowId) -> Option<&mut WindowHandle> {
        (id == self.window.window_id()).then_some(&mut *self.window)
    }

    fn run_updates(&mut self, _id: winit::window::WindowId) {
        self.window.process_scheduled_updates();
        self.window.process_update_no_paint();
    }

    fn settle(
        &mut self,
        _id: winit::window::WindowId,
        bound: Duration,
        reply: crate::automation::Reply<Result<(), crate::settle::SettleError>>,
    ) {
        let _ = reply.send(Ok(settle_window(self.window, self.timers, bound)));
    }
}

/// Create a pointer down event at the given position.
fn create_pointer_down(x: f64, y: f64) -> Event {
    create_pointer_down_with_count(x, y, 1)
}

/// Create a pointer down event at the given position with a specific click count.
fn create_pointer_down_with_count(x: f64, y: f64, count: u8) -> Event {
    use ui_events::pointer::{
        PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerType,
    };

    Event::Pointer(PointerEvent::Down(PointerButtonEvent {
        state: ui_events::pointer::PointerState {
            position: dpi::PhysicalPosition::new(x, y),
            count,
            ..Default::default()
        },
        button: Some(PointerButton::Primary),
        pointer: PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        },
    }))
}

/// Create a pointer up event at the given position.
fn create_pointer_up(x: f64, y: f64) -> Event {
    create_pointer_up_with_count(x, y, 1)
}

/// Create a pointer up event at the given position with a specific click count.
fn create_pointer_up_with_count(x: f64, y: f64, count: u8) -> Event {
    use ui_events::pointer::{
        PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerType,
    };

    Event::Pointer(PointerEvent::Up(PointerButtonEvent {
        state: ui_events::pointer::PointerState {
            position: dpi::PhysicalPosition::new(x, y),
            count,
            ..Default::default()
        },
        button: Some(PointerButton::Primary),
        pointer: PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        },
    }))
}

/// Create a secondary (right) pointer down event at the given position.
fn create_secondary_pointer_down(x: f64, y: f64) -> Event {
    use ui_events::pointer::{
        PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerType,
    };

    Event::Pointer(PointerEvent::Down(PointerButtonEvent {
        state: ui_events::pointer::PointerState {
            position: dpi::PhysicalPosition::new(x, y),
            count: 1,
            ..Default::default()
        },
        button: Some(PointerButton::Secondary),
        pointer: PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        },
    }))
}

/// Create a secondary (right) pointer up event at the given position.
fn create_secondary_pointer_up(x: f64, y: f64) -> Event {
    use ui_events::pointer::{
        PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerType,
    };

    Event::Pointer(PointerEvent::Up(PointerButtonEvent {
        state: ui_events::pointer::PointerState {
            position: dpi::PhysicalPosition::new(x, y),
            count: 1,
            ..Default::default()
        },
        button: Some(PointerButton::Secondary),
        pointer: PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        },
    }))
}

/// Create a pointer move event to the given position.
fn create_pointer_move(x: f64, y: f64) -> Event {
    use ui_events::pointer::{PointerEvent, PointerId, PointerInfo, PointerType, PointerUpdate};

    Event::Pointer(PointerEvent::Move(PointerUpdate {
        pointer: PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        },
        current: ui_events::pointer::PointerState {
            position: dpi::PhysicalPosition::new(x, y),
            count: 0,
            ..Default::default()
        },
        coalesced: Vec::new(),
        predicted: Vec::new(),
    }))
}

/// Create a pointer move event to the given position.
fn create_pointer_leave() -> Event {
    use ui_events::pointer::{PointerEvent, PointerId, PointerInfo, PointerType};

    Event::Pointer(PointerEvent::Leave(PointerInfo {
        pointer_id: Some(PointerId::PRIMARY),
        persistent_device_id: None,
        pointer_type: PointerType::Mouse,
    }))
}

/// Create a touch pointer down event at the given position.
fn create_touch_down(x: f64, y: f64) -> Event {
    use ui_events::pointer::{
        PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerType,
    };

    Event::Pointer(PointerEvent::Down(PointerButtonEvent {
        state: ui_events::pointer::PointerState {
            position: dpi::PhysicalPosition::new(x, y),
            count: 1,
            ..Default::default()
        },
        button: Some(PointerButton::Primary),
        pointer: PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Touch,
        },
    }))
}

/// Create a touch pointer up event at the given position.
fn create_touch_up(x: f64, y: f64) -> Event {
    use ui_events::pointer::{
        PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerType,
    };

    Event::Pointer(PointerEvent::Up(PointerButtonEvent {
        state: ui_events::pointer::PointerState {
            position: dpi::PhysicalPosition::new(x, y),
            count: 1,
            ..Default::default()
        },
        button: Some(PointerButton::Primary),
        pointer: PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Touch,
        },
    }))
}

/// Create a touch pointer move event to the given position.
fn create_touch_move(x: f64, y: f64) -> Event {
    use ui_events::pointer::{PointerEvent, PointerId, PointerInfo, PointerType, PointerUpdate};

    Event::Pointer(PointerEvent::Move(PointerUpdate {
        pointer: PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Touch,
        },
        current: ui_events::pointer::PointerState {
            position: dpi::PhysicalPosition::new(x, y),
            count: 0,
            ..Default::default()
        },
        coalesced: Vec::new(),
        predicted: Vec::new(),
    }))
}

/// Create a scroll event with pixel delta at the given position.
fn create_scroll_event(x: f64, y: f64, delta_x: f64, delta_y: f64) -> Event {
    use dpi::PhysicalPosition;
    use ui_events::ScrollDelta;
    use ui_events::pointer::{
        PointerEvent, PointerId, PointerInfo, PointerScrollEvent, PointerType,
    };

    Event::Pointer(PointerEvent::Scroll(PointerScrollEvent {
        state: ui_events::pointer::PointerState {
            position: PhysicalPosition::new(x, y),
            count: 0,
            ..Default::default()
        },
        delta: ScrollDelta::PixelDelta(PhysicalPosition::new(delta_x, delta_y)),
        pointer: PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        },
    }))
}

/// Create a scroll event with line delta at the given position.
fn create_scroll_lines_event(x: f64, y: f64, lines_x: f32, lines_y: f32) -> Event {
    use dpi::PhysicalPosition;
    use ui_events::ScrollDelta;
    use ui_events::pointer::{
        PointerEvent, PointerId, PointerInfo, PointerScrollEvent, PointerType,
    };

    Event::Pointer(PointerEvent::Scroll(PointerScrollEvent {
        state: ui_events::pointer::PointerState {
            position: PhysicalPosition::new(x, y),
            count: 0,
            ..Default::default()
        },
        delta: ScrollDelta::LineDelta(lines_x, lines_y),
        pointer: PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        },
    }))
}

// Hit test functionality has been moved to crate::event::path module.
// Use crate::event::clear_hit_test_cache to clear the cache when needed.

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
    use winit::event::ElementState::{Pressed, Released};
    use winit::event::WindowEvent;
    use winit::keyboard::{Key as WKey, KeyCode, KeyLocation, ModifiersState, NamedKey as WNamed};

    use super::{HeadlessHarness, TestRoot};
    use crate::app::headless::tests::{Seen, translated};
    use crate::event::listener;
    use crate::style::Style;
    use crate::view::HasViewId;
    use crate::views::{Decorators, Empty};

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
                (Key::Named(NamedKey::Shift), Code::ShiftLeft, Modifiers::SHIFT),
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

    #[test]
    fn a_harness_key_press_reaches_a_view_as_a_real_windows_translation() {
        for row in rows() {
            let expected = translated(&row.events);
            assert_eq!(expected.len(), 2, "row {} translates to {expected:?}", row.name);
            assert_eq!(received(&row), expected, "row: {}", row.name);
        }
    }

    fn counter() -> (Rc<std::cell::Cell<u32>>, impl crate::view::IntoView) {
        let clicks = Rc::new(std::cell::Cell::new(0));
        let seen = clicks.clone();
        let view = Empty::new()
            .style(|s: Style| s.size(100.0, 100.0))
            .on_event_stop(listener::Click, move |_, _| seen.set(seen.get() + 1));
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
        let closed = |flag: &Rc<std::cell::Cell<bool>>| {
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
    #[should_panic(expected = "a HeadlessApp cannot start on a thread whose HeadlessHarness is alive")]
    fn starting_a_headless_app_while_a_harness_lives_panics() {
        let root = TestRoot::new();
        let _harness = HeadlessHarness::new(root, Empty::new());
        let _app = crate::Application::new_headless(crate::AppConfig::default()).run_headless();
    }

    #[test]
    #[should_panic(expected = "a HeadlessHarness cannot start on a thread where a HeadlessApp runs")]
    fn starting_a_harness_while_a_headless_app_runs_panics() {
        let _app = crate::Application::new_headless(crate::AppConfig::default()).run_headless();
        let root = TestRoot::new();
        let _harness = HeadlessHarness::new(root, Empty::new());
    }

}
