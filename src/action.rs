//! The old names of what is now on [`Window`], [`Timer`] and [`FileDialog`](crate::FileDialog).

use std::hash::Hash;

use floem_reactive::SignalWith;
use peniko::kurbo::{Point, Size, Vec2};
use winit::window::ResizeDirection;

#[cfg(not(target_arch = "wasm32"))]
use crate::platform::file::{FileDialog, FileInfo};
use crate::{
    platform::{Duration, menu::Menu},
    timer::Timer,
    view::ViewId,
    window::{Window, app_window::remove_overlay_anywhere},
};

macro_rules! on_the_current_window {
    ($($(#[$attr:meta])* $old:ident($($arg:ident: $ty:ty),*) => $new:ident($($with:expr),*), $note:literal;)*) => {
        $(
            /// The method of [`Window`] on [`Window::current`].
            #[doc(hidden)]
            #[deprecated(
                since = "0.3.0",
                note = $note
            )]
            $(#[$attr])*
            pub fn $old($($arg: $ty),*) {
                Window::current().$new($($with),*);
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
    show_context_menu(menu: Menu, pos: Option<Point>) => show_context_menu(menu, pos), "use `Window::show_context_menu`, as in `Window::current()`";
    set_ime_allowed(allowed: bool) => set_ime_allowed(allowed), "use `Window::set_ime_allowed`, as in `Window::current()`";
    set_ime_cursor_area(position: Point, size: Size) => set_ime_cursor_area(position, size), "use `Window::set_ime_cursor_area`, as in `Window::current()`";
}

/// Removes an overlay from the window that has it.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Window::remove_overlay`")]
pub fn remove_overlay(id: ViewId) {
    remove_overlay_anywhere(id);
}

/// [`Timer`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Timer`")]
pub type TimerToken = Timer;

/// [`Timer::after`], with an action that is given the timer.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Timer::after`")]
#[allow(deprecated)]
pub fn exec_after(duration: Duration, action: impl FnOnce(TimerToken) + 'static) -> TimerToken {
    Timer::after_with_itself(duration, action)
}

/// [`Timer::debounce`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Timer::debounce`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn debounce_action<T, F>(signal: impl SignalWith<T> + 'static, duration: Duration, action: F)
where
    T: Hash + 'static,
    F: Fn() + Clone + 'static,
{
    Timer::debounce(signal, duration, action);
}

/// [`FileDialog::open`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `FileDialog::open`")]
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(debug_assertions, track_caller)]
pub fn open_file(options: FileDialog, file_info_action: impl Fn(Option<FileInfo>) + 'static) {
    options.open(file_info_action);
}

/// [`FileDialog::save`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `FileDialog::save`")]
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(debug_assertions, track_caller)]
pub fn save_as(options: FileDialog, file_info_action: impl Fn(Option<FileInfo>) + 'static) {
    options.save(file_info_action);
}
