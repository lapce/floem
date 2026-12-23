use crate::{ScreenLayout, ViewId};
use std::sync::Arc;

use super::bounds::WindowBounds;
use peniko::kurbo::{Point, Rect, Size, Vec2};
use winit::{
    dpi::{LogicalPosition, LogicalSize, PhysicalSize},
    window::{UserAttentionType, Window, WindowId},
};

/// Enum of state updates that can be requested on a window which are processed
/// asynchronously after event processing.
pub(crate) enum WindowUpdate {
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
    /// On some platforms (X11), it is necessary to call `Window::request_attention(Urgency::Default)` to stop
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
trait WindowIdExtSealed: Sized + Copy {}

impl WindowIdExtSealed for WindowId {}

macro_rules! window_id_ext {
    ($($old:ident($($arg:ident: $ty:ty)?) $(-> $ret:ty)? => $new:ident, $note:literal;)*) => {
        /// The methods of [`Window`](super::Window), on winit's id.
        #[doc(hidden)]
        #[deprecated(since = "0.3.0", note = "use `Window`; `Window::from(id)` gives an id's window")]
        #[allow(private_bounds)]
        pub trait WindowIdExt: WindowIdExtSealed {
            $(
                #[doc(hidden)]
                #[deprecated(since = "0.3.0", note = $note)]
                fn $old(&self $(, $arg: $ty)?) $(-> $ret)?;
            )*
        }

        #[allow(deprecated)]
        impl WindowIdExt for WindowId {
            $(
                fn $old(&self $(, $arg: $ty)?) $(-> $ret)? {
                    super::Window::from(*self).$new($($arg)?)
                }
            )*
        }
    };
}

window_id_ext! {
    bounds_on_screen_including_frame() -> Option<Rect> => outer_bounds, "use `Window::outer_bounds`";
    bounds_of_content_on_screen() -> Option<Rect> => inner_bounds, "use `Window::inner_bounds`";
    position_on_screen_including_frame() -> Option<Point> => outer_position, "use `Window::outer_position`";
    position_of_content_on_screen() -> Option<Point> => inner_position, "use `Window::inner_position`";
    monitor_bounds() -> Option<Rect> => monitor_bounds, "use `Window::monitor_bounds`";
    is_visible() -> bool => is_visible, "use `Window::is_visible`";
    is_minimized() -> bool => is_minimized, "use `Window::is_minimized`";
    is_maximized() -> bool => is_maximized, "use `Window::is_maximized`";
    is_document_edited() -> bool => is_document_edited, "use `Window::is_document_edited`";
    set_document_edited(edited: bool) => set_document_edited, "use `Window::set_document_edited`";
    set_visible(visible: bool) => set_visible, "use `Window::set_visible`";
    set_window_inner_bounds(bounds: Rect) => set_inner_bounds, "use `Window::set_inner_bounds`";
    set_window_outer_bounds(bounds: Rect) => set_outer_bounds, "use `Window::set_outer_bounds`";
    maximized(maximized: bool) => set_maximized, "use `Window::set_maximized`";
    minimized(minimized: bool) => set_minimized, "use `Window::set_minimized`";
    set_outer_location(location: Point) => set_outer_position, "use `Window::set_outer_position`";
    set_content_size(size: Size) => set_inner_size, "use `Window::set_inner_size`";
    request_attention(urgency: Urgency) => request_attention, "use `Window::request_attention`";
    force_repaint() -> bool => force_repaint, "use `Window::force_repaint`";
    root_view() -> Option<ViewId> => root_view, "use `Window::root_view`";
    screen_layout() -> Option<ScreenLayout> => screen_layout, "use `Window::screen_layout`";
    scale() -> f64 => scale_factor, "use `Window::scale_factor`";
}

/// Does `update` to `window`. `put_at` is where this turn of the event loop put its frame, since a
/// platform can take a while to move a window and still give the old place. Returns the size if
/// the platform has set one at once.
pub(crate) fn update_window(
    window: &Arc<dyn Window>,
    update: WindowUpdate,
    put_at: &mut Option<Point>,
) -> Option<PhysicalSize<u32>> {
    match update {
        WindowUpdate::Visibility(visible) => window.set_visible(visible),
        #[allow(unused_variables)] // non mac - edited is unused
        WindowUpdate::DocumentEdited(edited) => {
            #[cfg(target_os = "macos")]
            {
                use winit::platform::macos::WindowExtMacOS;
                window.set_document_edited(edited);
            }
        }
        WindowUpdate::OuterBounds(bds) => {
            return place(window, put_at, |bounds| bounds.placing_frame(bds));
        }
        WindowUpdate::InnerBounds(bds) => {
            return place(window, put_at, |bounds| bounds.placing_content(bds));
        }
        WindowUpdate::RequestAttention(att) => window.request_user_attention(att),
        WindowUpdate::Minimize(minimize) => {
            window.set_minimized(minimize);
            if !minimize {
                // If we don't trigger a repaint on macOS,
                // unminimize doesn't happen until an input
                // event arrives. Unrelated to
                // https://github.com/lapce/floem/issues/463 -
                // this is in winit or below.
                maybe_yield_with_repaint(window);
            }
        }
        WindowUpdate::Maximize(maximize) => window.set_maximized(maximize),
        WindowUpdate::OuterLocation(outer) => put(window, put_at, outer),
        WindowUpdate::MoveBy(delta) => {
            let at = put_at.or_else(|| {
                let bounds = WindowBounds::on_screen(&**window)?;
                Some(bounds.to_logical(window.scale_factor()).frame.origin())
            });
            if let Some(at) = at {
                put(window, put_at, at + delta);
            }
        }
        WindowUpdate::InnerSize(size) => {
            return window.request_surface_size(LogicalSize::new(size.width, size.height).into());
        }
    }
    None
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
