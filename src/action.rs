#![deny(missing_docs)]

//! Functions that can be called anywhere in a Floem application: focus and input method within the
//! window, context menus, overlays, timers and files.
//!
//! Those that act on a window act on [`Window::current`]. With no window current they do nothing.

use std::sync::atomic::AtomicU64;

use floem_reactive::{SignalWith, UpdaterEffect};
use peniko::kurbo::{Point, Size, Vec2};
use winit::window::ResizeDirection;
use winit::window::WindowId;

use crate::IntoView;
use crate::platform::{Duration, Instant};

use crate::{
    app::{AppUpdateEvent, add_app_update_event},
    message::{UpdateMessage, tell_window},
    platform::menu::Menu,
    view::View,
    view::ViewId,
    views::Decorators,
    window::Window,
    window::current::{current_root, in_this_window},
};

#[cfg(not(target_arch = "wasm32"))]
pub use crate::platform::file_action::*;

/// Queues `msg` for the current window. With none it is dropped.
pub(crate) fn add_update_message(msg: UpdateMessage) {
    if let Some(root) = current_root() {
        tell_window(root, msg);
    }
}

macro_rules! on_the_current_window {
    ($($(#[$attr:meta])* $old:ident($($arg:ident: $ty:ty)?) => $new:ident($($with:expr)?), $note:literal;)*) => {
        $(
            /// The method of [`Window`] on [`Window::current`].
            #[doc(hidden)]
            #[deprecated(
                since = "0.3.0",
                note = $note
            )]
            $(#[$attr])*
            pub fn $old($($arg: $ty)?) {
                Window::current().$new($($with)?);
            }
        )*
    };
}

on_the_current_window! {
    toggle_window_maximized() => toggle_maximized(), "use `Window::toggle_maximized`, as in `Window::current()`";
    set_window_maximized(maximized: bool) => set_maximized(maximized), "use `Window::set_maximized`, as in `Window::current()`";
    minimize_window() => set_minimized(true), "use `Window::set_minimized`, as in `Window::current()`";
    drag_window() => drag(), "use `Window::drag`, as in `Window::current()`";
    drag_resize_window(direction: ResizeDirection) => drag_resize(direction), "use `Window::drag_resize`, as in `Window::current()`";
    set_window_delta(delta: Vec2) => move_by(delta), "use `Window::move_by`, as in `Window::current()`";
    set_window_scale(window_scale: f64) => set_scale(window_scale), "use `Window::set_scale`, as in `Window::current()`";
    inspect() => open_inspector(), "use `Window::open_inspector`, as in `Window::current()`";
    focus_window() => focus(), "use `Window::focus`, as in `Window::current()`";
    set_window_title(title: String) => set_title(title), "use `Window::set_title`, as in `Window::current()`";
    #[cfg(not(target_arch = "wasm32"))]
    set_window_menu(menu: Menu) => set_menu(menu), "use `Window::set_menu`, as in `Window::current()`";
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
    let action = in_this_window(action);
    let token = TimerToken::next();
    let deadline = current_root().map_or_else(Instant::now, |view| view.now()) + duration;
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
    let Some(view) = current_root() else {
        return TimerToken::INVALID;
    };
    let Some(window_id) = view.window().id() else {
        return TimerToken::INVALID;
    };

    let action = in_this_window(action);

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

/// Clear the focus from this window
pub fn clear_focus() {
    add_update_message(UpdateMessage::ClearFocus { on: None });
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
    use crate::window::Window;
    use std::{cell::Cell, rc::Rc};

    use super::{TimerToken, exec_after, exec_after_animation_frame};
    use crate::{
        app::{APP_UPDATE_EVENTS, AppUpdateEvent},
        message::UPDATE_MESSAGES,
        platform::Duration,
        view::ViewId,
        window::current::current_root,
    };

    fn current_view() -> Option<ViewId> {
        current_root()
    }

    fn set_current(view: Option<ViewId>) {
        crate::window::current::set_or_unset(view);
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
        assert_eq!(Window::current().theme(), None);

        Window::current().set_maximized(true);

        let queued = UPDATE_MESSAGES.with_borrow(|msgs| msgs.values().map(Vec::len).sum::<usize>());
        assert_eq!(queued, 0, "the window command is dropped");
    }
}
