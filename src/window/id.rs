use crate::{ScreenLayout, ViewId, layout::screen_layout_for_window};
use std::{cell::RefCell, collections::HashMap, sync::Arc};

use super::bounds::WindowBounds;
use super::tracking::{
    force_window_repaint, monitor_bounds, root_view_id, window_bounds_on_screen, with_window,
};
use peniko::kurbo::{Point, Rect, Size, Vec2};
use winit::{
    dpi::{LogicalPosition, LogicalSize, PhysicalSize},
    window::{UserAttentionType, Window, WindowId},
};

// Using thread_local for consistency with static vars in updates.rs, but I suspect these
// are thread_local not because thread-locality is desired, but only because static mutability is
// desired - but that's a patch for another day.
thread_local! {
    /// Holding pen for window state changes, processed as part of the event loop cycle
    pub(crate) static WINDOW_UPDATE_MESSAGES: RefCell<HashMap<WindowId, Vec<WindowUpdate>>> = Default::default();
}

/// Enum of state updates that can be requested on a window which are processed
/// asynchronously after event processing.
#[allow(dead_code)] // DocumentEdited is seen as unused on non-mac builds
enum WindowUpdate {
    Visibility(bool),
    InnerBounds(Rect),
    OuterBounds(Rect),
    // Since both inner bounds and outer bounds require some fudgery because winit
    // only supports setting outer location and *inner* bounds, it is a good idea
    // also to support setting the two things winit supports directly:
    OuterLocation(Point),
    MoveBy(Vec2),
    InnerSize(Size),
    RequestAttention(Option<UserAttentionType>),
    Minimize(bool),
    Maximize(bool),
    // macOS only
    #[allow(unused_variables)] // seen as unused on linux, etc.
    DocumentEdited(bool),
}

/// Delegate enum for `winit`'s [`UserAttentionType`](https://docs.rs/winit/latest/winit/window/enum.UserAttentionType.html)
///
/// This is used for making the window's icon bounce in the macOS dock or the equivalent of that on
/// other platforms.
#[derive(Default, Copy, Clone, Debug, Eq, PartialEq)]
pub enum Urgency {
    Critical,
    Informational,

    /// The default attention type (equivalent of passing `None` to `winit::Window::request_user_attention())`).
    /// On some platforms (X11), it is necessary to call `WindowId.request_attention(Urgency::Default)` to stop
    /// the attention-seeking behavior of the window.
    #[default]
    Default,
}

impl From<Urgency> for Option<UserAttentionType> {
    fn from(urgency: Urgency) -> Self {
        match urgency {
            Urgency::Critical => Some(UserAttentionType::Critical),
            Urgency::Informational => Some(UserAttentionType::Informational),
            Urgency::Default => None,
        }
    }
}

/// Ensures `WindowIdExt` cannot be implemented on arbitrary types.
trait WindowIdExtSealed: Sized + Copy {
    fn add_window_update(&self, msg: WindowUpdate);
}

impl WindowIdExtSealed for WindowId {
    fn add_window_update(&self, msg: WindowUpdate) {
        WINDOW_UPDATE_MESSAGES.with_borrow_mut(|map| match map.entry(*self) {
            std::collections::hash_map::Entry::Occupied(updates) => {
                updates.into_mut().push(msg);
            }
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert(vec![msg]);
            }
        });
    }
}

/// Extends `WindowId` to give instances methods to retrieve properties of the associated window,
/// much as `ViewId` does.
///
/// Methods may return None if the view is not realized on-screen, or
/// if information needed to compute the result is not available on the current platform or
/// available on the current platform but not from the calling thread.
///
/// **Platform support notes:**
///  * macOS: Many of the methods here, if called from a thread other than `main`, are
///    blocking because accessing most window properties may only be done from the main
///    thread on that OS.
///  * Android & Wayland: the platform does not say where a window is, so the bounds and positions
///    on the screen are `None`, and a window cannot be moved.
///  * Web: the window is the canvas, and its place in the page's viewport stands for its place on
///    the screen.
#[allow(private_bounds)]
pub trait WindowIdExt: WindowIdExtSealed {
    /// Get the bounds of this window on the screen, including its titlebar and native window
    /// borders.
    fn bounds_on_screen_including_frame(&self) -> Option<Rect>;
    /// Get the bounds of the content of this window on the screen, excluding its titlebar and
    /// native window borders.
    fn bounds_of_content_on_screen(&self) -> Option<Rect>;
    /// Get the location of the window on the screen, including any OS titlebar.
    fn position_on_screen_including_frame(&self) -> Option<Point>;
    /// Get the location of the window's content on the screen, **excluding** any OS titlebar.
    fn position_of_content_on_screen(&self) -> Option<Point>;
    /// Get the logical bounds of the monitor this window is on.
    fn monitor_bounds(&self) -> Option<Rect>;
    /// Determine if this window is currently visible.  Note that if a
    /// call to set a window visible which is invisible has happened within
    /// the current event loop cycle, the state returned will not reflect that.
    fn is_visible(&self) -> bool;
    /// Determine if this window is currently minimized. Note that if a
    /// call to minimize or unminimize this window, and it is currently in the
    /// opposite state, has happened the current event loop cycle, the state
    /// returned will not reflect that.
    fn is_minimized(&self) -> bool;

    /// Determine if this window is currently maximize. Note that if a
    /// call to maximize or unmaximize this window, and it is currently in the
    /// opposite state, has happened the current event loop cycle, the state
    /// returned will not reflect that.
    fn is_maximized(&self) -> bool;

    /// Determine if the window decorations should indicate an edited, unsaved
    /// document.  Platform-dependent: Will only ever return `true` on macOS.
    fn is_document_edited(&self) -> bool;

    /// Instruct the window manager to indicate in the window's decorations
    /// that the window contains an unsaved, edited document.  Only has an
    /// effect on macOS.
    #[allow(unused_variables)] // edited unused on non-mac builds
    fn set_document_edited(&self, edited: bool) {
        #[cfg(target_os = "macos")]
        self.add_window_update(WindowUpdate::DocumentEdited(edited))
    }

    /// Set this window's visible state, hiding or showing it if it has been
    /// hidden
    fn set_visible(&self, visible: bool) {
        self.add_window_update(WindowUpdate::Visibility(visible))
    }

    /// Move and resize this window so that its content has these bounds on the screen.
    fn set_window_inner_bounds(&self, bounds: Rect) {
        self.add_window_update(WindowUpdate::InnerBounds(bounds))
    }

    /// Move and resize this window so that it has these bounds on the screen with its titlebar and
    /// native window borders.
    fn set_window_outer_bounds(&self, bounds: Rect) {
        self.add_window_update(WindowUpdate::OuterBounds(bounds))
    }

    /// Change this window's maximized state.
    fn maximized(&self, maximized: bool) {
        self.add_window_update(WindowUpdate::Maximize(maximized))
    }

    /// Change this window's minimized state.
    fn minimized(&self, minimized: bool) {
        self.add_window_update(WindowUpdate::Minimize(minimized))
    }

    /// Move this window so that it is there on the screen, with its titlebar and native window
    /// borders.
    fn set_outer_location(&self, location: Point) {
        self.add_window_update(WindowUpdate::OuterLocation(location))
    }

    /// Ask the OS's windowing framework to update the size of the window
    /// based on the passed size for its *content* (excluding titlebar, frame
    /// or other decorations).
    fn set_content_size(&self, size: Size) {
        self.add_window_update(WindowUpdate::InnerSize(size))
    }

    /// Cause the desktop to perform some attention-drawing behavior that draws
    /// the user's attention specifically to this window - e.g. bouncing in
    /// the dock on macOS.  On X11, after calling this method with some urgency
    /// other than `None`, it is necessary to *clear* the attention-seeking state
    /// by calling this method again with `Urgency::None`.
    fn request_attention(&self, urgency: Urgency) {
        self.add_window_update(WindowUpdate::RequestAttention(urgency.into()))
    }

    /// Force a repaint of this window through the native window's repaint mechanism,
    /// bypassing floem's normal repaint mechanism.
    ///
    /// This method may be removed or deprecated in the future, but has been needed
    /// in [some situations](https://github.com/lapce/floem/issues/463), and to
    /// address a few ongoing issues in `winit` (window unmaximize is delayed until
    /// an external event triggers a repaint of the requesting window), and may
    /// be needed as a workaround if other such issues are discovered until they
    /// can be addressed.
    ///
    /// Returns true if the repaint request was issued successfully (i.e. there is
    /// an actual system-level window corresponding to this `WindowId`).
    fn force_repaint(&self) -> bool;

    /// Get the root view of this window.
    fn root_view(&self) -> Option<ViewId>;

    /// Get a layout of this window in relation to the monitor on which it currently
    /// resides, if any.
    fn screen_layout(&self) -> Option<ScreenLayout>;

    /// Get the dots-per-inch scaling of this window or 1.0 if the platform does not
    /// support it (Android).
    fn scale(&self) -> f64;

    /// Run a closure with this window's native [`raw_window_handle::WindowHandle`], returning the
    /// closure's result, or `None` if there is no live OS window for this id (or the platform could
    /// not produce a handle).
    ///
    /// This is a backend-neutral handle (`raw-window-handle` is a crate Floem already depends on),
    /// so embedders can integrate native children — e.g. attaching a child webview via `wry`'s
    /// `build_as_child` — against the parent window without Floem exposing its windowing-backend
    /// types. The handle is only valid for the duration of `f`.
    fn with_window_handle<F, T>(&self, f: F) -> Option<T>
    where
        F: FnOnce(raw_window_handle::WindowHandle<'_>) -> T;
}

impl WindowIdExt for WindowId {
    fn bounds_on_screen_including_frame(&self) -> Option<Rect> {
        window_bounds_on_screen(self).map(|bounds| bounds.frame)
    }

    fn bounds_of_content_on_screen(&self) -> Option<Rect> {
        window_bounds_on_screen(self).map(|bounds| bounds.content)
    }

    fn position_on_screen_including_frame(&self) -> Option<Point> {
        window_bounds_on_screen(self).map(|bounds| bounds.frame.origin())
    }

    fn position_of_content_on_screen(&self) -> Option<Point> {
        window_bounds_on_screen(self).map(|bounds| bounds.content.origin())
    }

    fn monitor_bounds(&self) -> Option<Rect> {
        monitor_bounds(self)
    }

    fn is_visible(&self) -> bool {
        with_window(self, |window| window.is_visible().unwrap_or(false)).unwrap_or(false)
    }

    fn is_minimized(&self) -> bool {
        with_window(self, |window| window.is_minimized().unwrap_or(false)).unwrap_or(false)
    }

    fn is_maximized(&self) -> bool {
        with_window(self, |window| window.is_maximized()).unwrap_or(false)
    }

    #[cfg(target_os = "macos")]
    #[allow(dead_code)]
    fn is_document_edited(&self) -> bool {
        use winit::platform::macos::WindowExtMacOS;
        with_window(self, |window| window.is_document_edited()).unwrap_or(false)
    }

    #[cfg(not(target_os = "macos"))]
    #[allow(dead_code)]
    fn is_document_edited(&self) -> bool {
        false
    }

    fn force_repaint(&self) -> bool {
        force_window_repaint(self)
    }

    fn root_view(&self) -> Option<ViewId> {
        root_view_id(self)
    }

    fn screen_layout(&self) -> Option<ScreenLayout> {
        with_window(self, move |window| screen_layout_for_window(*self, window)).unwrap_or(None)
    }

    fn scale(&self) -> f64 {
        with_window(self, |window| window.scale_factor()).unwrap_or(1.0)
    }

    fn with_window_handle<F, T>(&self, f: F) -> Option<T>
    where
        F: FnOnce(raw_window_handle::WindowHandle<'_>) -> T,
    {
        use raw_window_handle::HasWindowHandle;
        // `Window: HasWindowHandle` (Floem already relies on this internally to build its render
        // surface); hand the closure the resulting `WindowHandle`, which itself impls
        // `HasWindowHandle` for use with e.g. `wry`'s `build_as_child`.
        with_window(self, move |window| window.window_handle().ok().map(f)).flatten()
    }
}

/// Moves the window `id` from where it is.
pub(crate) fn move_window_by(id: &WindowId, delta: Vec2) {
    id.add_window_update(WindowUpdate::MoveBy(delta));
}

/// Drops the state changes requested on the window `id`.
pub(crate) fn drop_window_updates(id: &WindowId) {
    WINDOW_UPDATE_MESSAGES.with_borrow_mut(|map| map.remove(id));
}

/// Called by `ApplicationHandle` at the end of the event loop callback. `applied` takes each
/// surface size the platform applied at once.
pub(crate) fn process_window_updates(
    id: &WindowId,
    applied: &mut dyn FnMut(PhysicalSize<u32>),
) -> bool {
    let mut result = false;
    if let Some(items) = WINDOW_UPDATE_MESSAGES.with_borrow_mut(|map| map.remove(id)) {
        result = !items.is_empty();
        // A platform can take a while to move a window, so what comes next cannot ask it.
        let mut put_at = None;
        for update in items {
            match update {
                WindowUpdate::Visibility(visible) => {
                    with_window(id, |window| {
                        window.set_visible(visible);
                    });
                }
                #[allow(unused_variables)] // non mac - edited is unused
                WindowUpdate::DocumentEdited(edited) => {
                    #[cfg(target_os = "macos")]
                    with_window(id, |window| {
                        use winit::platform::macos::WindowExtMacOS;
                        window.set_document_edited(edited);
                    });
                }
                WindowUpdate::OuterBounds(bds) => {
                    with_window(id, |window| {
                        place(window, &mut put_at, |bounds| bounds.placing_frame(bds))
                    })
                    .flatten()
                    .into_iter()
                    .for_each(&mut *applied);
                }
                WindowUpdate::InnerBounds(bds) => {
                    with_window(id, |window| {
                        place(window, &mut put_at, |bounds| bounds.placing_content(bds))
                    })
                    .flatten()
                    .into_iter()
                    .for_each(&mut *applied);
                }
                WindowUpdate::RequestAttention(att) => {
                    with_window(id, |window| {
                        window.request_user_attention(att);
                    });
                }
                WindowUpdate::Minimize(minimize) => {
                    with_window(id, |window| {
                        window.set_minimized(minimize);
                        if !minimize {
                            // If we don't trigger a repaint on macOS,
                            // unminimize doesn't happen until an input
                            // event arrives. Unrelated to
                            // https://github.com/lapce/floem/issues/463 -
                            // this is in winit or below.
                            maybe_yield_with_repaint(window);
                        }
                    });
                }
                WindowUpdate::Maximize(maximize) => {
                    with_window(id, |window| window.set_maximized(maximize));
                }
                WindowUpdate::OuterLocation(outer) => {
                    with_window(id, |window| put(window, &mut put_at, outer));
                }
                WindowUpdate::MoveBy(delta) => {
                    let at = put_at.or_else(|| Some(window_bounds_on_screen(id)?.frame.origin()));
                    if let Some(at) = at {
                        with_window(id, |window| put(window, &mut put_at, at + delta));
                    }
                }
                WindowUpdate::InnerSize(size) => {
                    with_window(id, |window| {
                        window
                            .request_surface_size(LogicalSize::new(size.width, size.height).into())
                    })
                    .flatten()
                    .into_iter()
                    .for_each(&mut *applied);
                }
            }
        }
    }
    result
}

fn put(window: &Arc<dyn Window>, put_at: &mut Option<Point>, at: Point) {
    window.set_outer_position(LogicalPosition::new(at.x, at.y).into());
    *put_at = Some(at);
}

/// Gives the window's content the size, and moves its frame to where, [`WindowBounds`] works out
/// from where the window is now. Returns the size if the platform has set it at once.
fn place(
    window: &Arc<dyn Window>,
    put_at: &mut Option<Point>,
    placing: impl FnOnce(WindowBounds) -> (Point, Size),
) -> Option<PhysicalSize<u32>> {
    let bounds = WindowBounds::on_screen_or_corner(&**window);
    let (at, size) = placing(bounds.to_logical(window.scale_factor()));
    // The size goes first, as which corner a resize keeps is up to the platform.
    let applied = window.request_surface_size(LogicalSize::new(size.width, size.height).into());
    put(window, put_at, at);
    applied
}

/// Some operations - notably minimize and restoring visibility - don't take
/// effect on macOS until something triggers a repaint in the target window - the
/// issue is below the level of floem's event loops and seems to be in winit or
/// deeper.  Workaround is to force the window to repaint.
#[allow(unused_variables)] // non mac builds see `window` as unused
fn maybe_yield_with_repaint(window: &Arc<dyn Window>) {
    #[cfg(target_os = "macos")]
    {
        window.request_redraw();
        let main = Some("main") != std::thread::current().name();
        if !main {
            // attempt to get out of the way of the main thread
            std::thread::yield_now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window::MockWindow;
    use crate::window::tracking::store_window_id_mapping;

    #[test]
    fn a_move_starts_from_where_the_same_turn_put_the_window() {
        let window: Arc<dyn Window> = Arc::new(MockWindow::new());
        let id = window.id();
        store_window_id_mapping(ViewId::new(), id, &window);
        let asked = || {
            process_window_updates(&id, &mut |_| {});
            let mock = window.cast_ref::<MockWindow>().unwrap();
            let asked = mock.take_asked_positions().into_iter();
            asked
                .map(|at| {
                    let at = at.to_logical::<f64>(1.0);
                    (at.x, at.y)
                })
                .collect::<Vec<_>>()
        };
        let there = Rect::new(30.0, 40.0, 230.0, 240.0);
        let delta = Vec2::new(10.0, 5.0);

        move_window_by(&id, delta);
        move_window_by(&id, delta);
        assert_eq!(asked(), [(10.0, 5.0), (20.0, 10.0)]);

        id.set_window_outer_bounds(there);
        move_window_by(&id, delta);
        assert_eq!(asked(), [(30.0, 40.0), (40.0, 45.0)]);

        id.set_window_inner_bounds(there);
        move_window_by(&id, delta);
        assert_eq!(asked(), [(30.0, 40.0), (40.0, 45.0)]);

        id.set_outer_location(there.origin());
        move_window_by(&id, delta);
        assert_eq!(asked(), [(30.0, 40.0), (40.0, 45.0)]);

        move_window_by(&id, delta);
        assert_eq!(asked(), [(10.0, 5.0)], "a later turn asks the window");
    }
}
