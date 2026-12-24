use crate::window::Window;
use ui_events::pointer::{PointerButton, PointerButtonEvent};

use crate::{
    event::listener,
    view::{IntoView, ParentView, View, ViewId},
};

use super::Decorators;

/// A view that will move the window when the mouse is dragged.
///
/// This can be used to allow dragging the window when the title bar is disabled.
/// [`ParentView`] calls add its children.
pub struct DragWindowArea {
    id: ViewId,
}

impl DragWindowArea {
    /// Creates a drag window area with no children.
    pub fn new() -> Self {
        DragWindowArea { id: ViewId::new() }
            .on_event_stop(
                listener::PointerDown,
                |_cx, PointerButtonEvent { button, .. }| {
                    if button.is_some_and(|b| b == PointerButton::Primary) {
                        Window::current().drag();
                    }
                },
            )
            .on_event_stop(listener::DoubleClick, |_, _| {
                Window::current().toggle_maximized()
            })
    }
}

impl Default for DragWindowArea {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentView for DragWindowArea {}

/// A view that will move the window when the mouse is dragged.
///
/// This can be used to allow dragging the window when the title bar is disabled.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `DragWindowArea::new().children(..)`")]
pub fn drag_window_area<V: IntoView + 'static>(child: V) -> DragWindowArea {
    DragWindowArea::new().children(child)
}

impl View for DragWindowArea {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Drag Window Area".into()
    }
}
