use crate::window::Window;
use winit::window::ResizeDirection;

use crate::{
    event::listener,
    style::CursorStyle,
    view::{IntoView, ParentView, View, ViewId},
};

use super::Decorators;

/// A view that will resize the window when the mouse is dragged.
/// [`ParentView`] calls add its children.
///
/// ## Platform-specific
///
/// - **macOS:** Not supported.
/// - **iOS / Android / Web / Orbital:** Not supported.
pub struct DragResizeWindowArea {
    id: ViewId,
}

impl DragResizeWindowArea {
    /// Creates a drag-resize window area with no children, resizing in `direction`.
    ///
    /// ## Platform-specific
    ///
    /// - **macOS:** Not supported.
    /// - **iOS / Android / Web / Orbital:** Not supported.
    pub fn new(direction: ResizeDirection) -> Self {
        DragResizeWindowArea { id: ViewId::new() }
            .on_event_stop(listener::PointerDown, move |_, press| {
                if crate::event::is_first_button(press.button) {
                    Window::current().drag_resize(direction)
                }
            })
            .style(move |s| {
                let cursor = match direction {
                    ResizeDirection::East => CursorStyle::ColResize,
                    ResizeDirection::West => CursorStyle::ColResize,
                    ResizeDirection::North => CursorStyle::RowResize,
                    ResizeDirection::South => CursorStyle::RowResize,
                    ResizeDirection::NorthEast => CursorStyle::NeswResize,
                    ResizeDirection::SouthWest => CursorStyle::NeswResize,
                    ResizeDirection::SouthEast => CursorStyle::NwseResize,
                    ResizeDirection::NorthWest => CursorStyle::NwseResize,
                };
                s.cursor(cursor)
            })
    }
}

impl ParentView for DragResizeWindowArea {}

/// A view that will resize the window when the mouse is dragged.
///
/// ## Platform-specific
///
/// - **macOS:** Not supported.
/// - **iOS / Android / Web / Orbital:** Not supported.
#[doc(hidden)]
#[deprecated(
    since = "0.3.0",
    note = "use `DragResizeWindowArea::new(direction).children(..)`"
)]
pub fn drag_resize_window_area<V: IntoView + 'static>(
    direction: ResizeDirection,
    child: V,
) -> DragResizeWindowArea {
    DragResizeWindowArea::new(direction).children(child)
}

impl View for DragResizeWindowArea {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Drag-Resize Window Area".into()
    }
}
