#![deny(missing_docs)]

//! Action functions that can be called anywhere in a Floem application
//!
//! This module includes a variety of functions that can interact with the window from which the function is being called.
//!
//! This includes, moving the window, resizing the window, adding context menus and overlays, and running a callback after a specified duration.

use std::sync::atomic::AtomicU64;

use floem_reactive::{SignalWith, UpdaterEffect};
use peniko::kurbo::{Point, Size, Vec2};
use winit::window::WindowId;
use winit::window::{ResizeDirection, Theme};

use crate::IntoView;
use crate::platform::{Duration, Instant};

use crate::{
    app::{AppUpdateEvent, add_app_update_event},
    message::{UPDATE_MESSAGES, UpdateMessage},
    platform::menu::Menu,
    view::View,
    view::ViewId,
    views::Decorators,
    window::handle::{try_get_current_view, with_no_current_view, with_root_current},
    window::tracking::shown_theme,
};

#[cfg(not(target_arch = "wasm32"))]
pub use crate::platform::file_action::*;

/// Queues `msg` for the current window. With no current view it is dropped.
pub(crate) fn add_update_message(msg: UpdateMessage) {
    let Some(current_view) = try_get_current_view() else {
        return;
    };
    let _ = UPDATE_MESSAGES.try_with(|msgs| {
        let mut msgs = msgs.borrow_mut();
        msgs.entry(current_view).or_default().push(msg);
    });
}

/// Toggle whether the window is maximized or not.
pub fn toggle_window_maximized() {
    add_update_message(UpdateMessage::ToggleWindowMaximized);
}

/// Set the maximized state of the window.
pub fn set_window_maximized(maximized: bool) {
    add_update_message(UpdateMessage::SetWindowMaximized(maximized));
}

/// Minimize the window.
pub fn minimize_window() {
    add_update_message(UpdateMessage::MinimizeWindow);
}

/// If and while the mouse is pressed, allow the window to be dragged.
pub fn drag_window() {
    add_update_message(UpdateMessage::DragWindow);
}

/// If and while the mouse is pressed, allow the window to be resized.
pub fn drag_resize_window(direction: ResizeDirection) {
    add_update_message(UpdateMessage::DragResizeWindow(direction));
}

/// Move the window by `delta` from where it is, in logical pixels. It does not move on Wayland and
/// Android.
pub fn set_window_delta(delta: Vec2) {
    add_update_message(UpdateMessage::SetWindowDelta(delta));
}

/// Set the window scale.
///
/// This will scale all view elements in the renderer.
pub fn set_window_scale(window_scale: f64) {
    add_update_message(UpdateMessage::WindowScale(window_scale));
}

/// Send a message to the application to open the Inspector for this Window.
pub fn inspect() {
    add_update_message(UpdateMessage::Inspect);
}

/// Set the **global** app theme in all windows.
///
/// Toggles both floem and window themes.
pub fn set_global_theme(theme: Theme) {
    add_app_update_event(AppUpdateEvent::ThemeChanged { theme });
}

/// Set the **window** theme.
///
/// Specify `None` to reset the theme to the system default.
pub fn set_theme(theme: Option<Theme>) {
    add_update_message(UpdateMessage::SetTheme(theme));
}

/// Sets every window to the theme the current window does not show.
///
/// The current window is the one [`current_theme`] reads.
pub fn toggle_global_theme() {
    set_global_theme(other_theme());
}

/// Sets the current window to the theme it does not show.
///
/// The current window is the one [`current_theme`] reads.
pub fn toggle_window_theme() {
    set_theme(Some(other_theme()));
}

/// The theme the current window does not show, or light with no current window.
fn other_theme() -> Theme {
    match current_theme() {
        Some(Theme::Light) => Theme::Dark,
        Some(Theme::Dark) | None => Theme::Light,
    }
}

/// The theme floem shows the current window in, or `None` with no current window.
///
/// In an event handler, a menu action or a timer the current window is the one that code belongs
/// to. In an effect it is the window whose event ran the effect.
///
/// A theme just asked for with [`set_theme`] or [`set_global_theme`] is not shown yet.
pub fn current_theme() -> Option<Theme> {
    shown_theme(&try_get_current_view()?.root())
}

pub(crate) struct Timer {
    pub(crate) token: TimerToken,
    pub(crate) action: Box<dyn FnOnce(TimerToken)>,
    pub(crate) deadline: Instant,
    pub(crate) is_animation: bool,
    pub(crate) window_id: Option<WindowId>,
}

/// A token associated with a timer.
// TODO: what is this for?
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Hash)]
pub struct TimerToken(u64);

impl TimerToken {
    /// A token that does not correspond to any timer.
    pub const INVALID: TimerToken = TimerToken(0);

    /// Create a new token.
    pub fn next() -> TimerToken {
        static TIMER_COUNTER: AtomicU64 = AtomicU64::new(TimerToken::INVALID.0 + 1);
        TimerToken(TIMER_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }

    /// Create a new token from a raw value.
    pub const fn from_raw(id: u64) -> TimerToken {
        TimerToken(id)
    }

    /// Get the raw value for a token.
    pub const fn into_raw(self) -> u64 {
        self.0
    }

    /// Cancel a timer.
    pub fn cancel(self) {
        add_app_update_event(AppUpdateEvent::CancelTimer { timer: self });
    }
}

/// Execute a callback after a specified duration.
pub fn exec_after(duration: Duration, action: impl FnOnce(TimerToken) + 'static) -> TimerToken {
    let view = try_get_current_view();
    let action = move |token| match view {
        Some(view) => with_root_current(view, || action(token)),
        None => with_no_current_view(|| action(token)),
    };

    let token = TimerToken::next();
    let deadline = try_get_current_view().map_or_else(Instant::now, |view| view.now()) + duration;
    add_app_update_event(AppUpdateEvent::RequestTimer {
        timer: Timer {
            token,
            action: Box::new(action),
            deadline,
            is_animation: false,
            window_id: None,
        },
    });
    token
}

/// Execute a callback on the next animation frame, synchronized with the display's refresh rate.
///
/// Returns a [`TimerToken`] that can be used to cancel the callback before it fires.
/// Returns [`TimerToken::INVALID`] if called outside of a window context.
pub fn exec_after_animation_frame(action: impl FnOnce(TimerToken) + 'static) -> TimerToken {
    let Some(view) = try_get_current_view() else {
        return TimerToken::INVALID;
    };
    let Some(window_id) = view.window_id() else {
        return TimerToken::INVALID;
    };

    let action = move |token| with_root_current(view, || action(token));

    let token = TimerToken::next();
    add_app_update_event(AppUpdateEvent::RequestAnimationTimer {
        timer: Timer {
            token,
            action: Box::new(action),
            deadline: Instant::now(), // overridden by handler using monitor refresh rate
            is_animation: true,
            window_id: Some(window_id),
        },
        window_id,
    });
    token
}

/// Debounce an action.
///
/// This tracks a signal and checks if the inner value has changed by checking it's hash and will
/// run the action only once an **uninterrupted** duration has passed.
#[cfg_attr(debug_assertions, track_caller)]
pub fn debounce_action<T, F>(signal: impl SignalWith<T> + 'static, duration: Duration, action: F)
where
    T: std::hash::Hash + 'static,
    F: Fn() + Clone + 'static,
{
    UpdaterEffect::new_stateful(
        move |prev_opt: Option<(u64, Option<TimerToken>)>| {
            use std::hash::Hasher;
            let mut hasher = std::hash::DefaultHasher::new();
            signal.with(|v| v.hash(&mut hasher));
            let hash = hasher.finish();
            let execute = prev_opt
                .map(|(prev_hash, _)| prev_hash != hash)
                .unwrap_or(true);
            (execute, (hash, prev_opt.and_then(|(_, timer)| timer)))
        },
        move |execute, (hash, prev_timer): (u64, Option<TimerToken>)| {
            // Cancel the previous timer if it exists
            if let Some(timer) = prev_timer {
                timer.cancel();
            }
            let timer_token = if execute {
                let action = action.clone();
                Some(exec_after(duration, move |_| {
                    action();
                }))
            } else {
                None
            };
            (hash, timer_token)
        },
    );
}

/// Show a system context menu at the specified position.
///
/// Platform support:
/// - Windows: Yes
/// - macOS: Yes
/// - Linux: Uses a custom Floem View
pub fn show_context_menu(menu: Menu, pos: Option<Point>) {
    add_update_message(UpdateMessage::ShowContextMenu { menu, pos });
}

/// Set the system window menu.
///
/// Platform support:
/// - Windows: Yes
/// - macOS: Yes
/// - Linux: No
/// - wasm32: No
#[cfg(not(target_arch = "wasm32"))]
pub fn set_window_menu(menu: Menu) {
    add_update_message(UpdateMessage::WindowMenu { menu });
}

/// Set the title of the window.
pub fn set_window_title(title: String) {
    add_update_message(UpdateMessage::SetWindowTitle { title });
}

/// Clear the focus from this window
pub fn clear_focus() {
    add_update_message(UpdateMessage::ClearFocus { on: None });
}

/// Focus the window.
///
/// Does nothing in an application configured with
/// [`AppConfig::activate(false)`](crate::AppConfig::activate).
pub fn focus_window() {
    add_update_message(UpdateMessage::FocusWindow);
}

/// Set whether ime input is shown.
pub fn set_ime_allowed(allowed: bool) {
    add_update_message(UpdateMessage::SetImeAllowed { allowed });
}

/// Clears the dead key pressed in this window and not yet completed, so the next key press
/// types its own character: German dead `^` then `e` types `e`, not `ê`.
///
/// Called from a key event handler, it takes effect before the event's handling returns, so a
/// key already queued behind the dead press is not composed with it. Called at any other time,
/// it takes effect on the window's next update. Does nothing where winit cannot reset dead keys
/// (macOS and the web).
pub fn reset_dead_keys() {
    add_update_message(UpdateMessage::ResetDeadKeys);
}

/// Set the ime cursor area.
pub fn set_ime_cursor_area(position: Point, size: Size) {
    add_update_message(UpdateMessage::SetImeCursorArea { position, size });
}

/// Creates a new overlay on the current window.
pub fn add_overlay<V: View + 'static>(view: V) -> ViewId {
    let view = view.style(move |s| s.absolute()).into_any();
    let id = view.id();

    add_update_message(UpdateMessage::AddOverlay { view });
    id
}

/// Removes an overlay from the current window.
pub fn remove_overlay(id: ViewId) {
    add_update_message(UpdateMessage::RemoveOverlay { id });
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::{
        TimerToken, current_theme, exec_after, exec_after_animation_frame, set_window_maximized,
    };
    use crate::{
        app::{APP_UPDATE_EVENTS, AppUpdateEvent},
        message::{CURRENT_RUNNING_VIEW_HANDLE, UPDATE_MESSAGES},
        platform::Duration,
        view::ViewId,
    };

    fn current_view() -> Option<ViewId> {
        CURRENT_RUNNING_VIEW_HANDLE.with_borrow(|current| *current)
    }

    fn set_current(view: Option<ViewId>) {
        CURRENT_RUNNING_VIEW_HANDLE.with_borrow_mut(|current| *current = view);
    }

    /// Takes the queued app update events, firing every timer among them.
    /// Returns how many timers there were.
    fn fire_queued_timers() -> usize {
        let events = APP_UPDATE_EVENTS.with(|events| std::mem::take(&mut *events.borrow_mut()));
        let mut fired = 0;
        for event in events {
            match event {
                AppUpdateEvent::RequestTimer { timer }
                | AppUpdateEvent::RequestAnimationTimer { timer, .. } => {
                    (timer.action)(timer.token);
                    fired += 1;
                }
                _ => {}
            }
        }
        fired
    }

    #[test]
    fn exec_after_with_no_current_view_runs_with_none_current() {
        let other = ViewId::new_root();
        set_current(None);
        let current_in_action = Rc::new(Cell::new(None));
        {
            let current_in_action = current_in_action.clone();
            exec_after(Duration::from_millis(1), move |_| {
                current_in_action.set(Some(current_view()));
            });
        }

        set_current(Some(other));
        assert_eq!(fire_queued_timers(), 1, "one timer is queued");
        assert_eq!(
            current_in_action.get(),
            Some(None),
            "the action runs with no current view, though another was current when it fired"
        );
        assert_eq!(current_view(), Some(other), "the previous view is restored");
    }

    #[test]
    fn exec_after_runs_with_its_makers_root_current_and_restores_the_previous_one() {
        let maker = ViewId::new_root();
        let other = ViewId::new_root();
        set_current(Some(maker));
        let current_in_action = Rc::new(Cell::new(None));
        {
            let current_in_action = current_in_action.clone();
            exec_after(Duration::from_millis(1), move |_| {
                current_in_action.set(current_view());
            });
        }

        set_current(Some(other));
        assert_eq!(fire_queued_timers(), 1, "one timer is queued");
        assert_eq!(
            current_in_action.get(),
            Some(maker),
            "the action runs with the maker's root current"
        );
        assert_eq!(current_view(), Some(other), "the previous view is restored");
    }

    #[test]
    fn an_animation_frame_with_no_current_view_is_invalid_and_never_runs() {
        set_current(None);
        let ran = Rc::new(Cell::new(false));
        let token = {
            let ran = ran.clone();
            exec_after_animation_frame(move |_| ran.set(true))
        };

        assert_eq!(token, TimerToken::INVALID);
        assert_eq!(fire_queued_timers(), 0, "no timer is queued");
        assert!(!ran.get(), "the action never runs");
    }

    #[test]
    fn with_no_current_view_there_is_no_theme_and_window_commands_are_dropped() {
        set_current(None);
        assert_eq!(current_theme(), None);

        set_window_maximized(true);

        let queued = UPDATE_MESSAGES.with_borrow(|msgs| msgs.values().map(Vec::len).sum::<usize>());
        assert_eq!(queued, 0, "the window command is dropped");
    }
}
