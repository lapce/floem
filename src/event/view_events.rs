//! What floem tells a view about itself.

use accesskit::ActionRequest;
use peniko::kurbo::{Affine, Point, Rect};

use crate::{
    custom_event,
    event::listener,
    views::{Label, RichText, TextInput},
};

/// A view's box has changed: its size, its place in its parent, or its content box. The first layout
/// counts as a change.
///
/// A scroll, a transform and a parent that moves do not send it, as the view's box stays the same.
/// To follow where the view shows in the window, for a popover beside it say, use
/// [`VisualChanged`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutChanged {
    /// The view's box, in its parent.
    pub new_box: Rect,
    /// The box inside the view's border and padding, in its parent.
    pub new_content_box: Rect,
}
custom_event!(@heard_by listener::LayoutChanged; LayoutChanged, allow_disabled = |_event| true);

impl LayoutChanged {
    /// Get the layout box in the view's local coordinate space (relative to its own origin which is `Point::ZERO`)
    pub fn box_local(&self) -> Rect {
        self.new_box.with_origin(Point::ZERO)
    }

    /// Get the content box in the view's local coordinate space (relative to the box origin)
    pub fn content_box_local(&self) -> Rect {
        self.new_content_box - self.new_box.origin().to_vec2()
    }
}

/// Where a view shows in the window has changed, by its layout, a scroll, or a transform of the view
/// or of one above it.
///
/// It gives the bounds of the part that shows and the transform from the view to the window. For the
/// size of the view alone use [`LayoutChanged`], which a scroll does not send.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisualChanged {
    /// The bounds in the window of the part of the view that no view above it clips. A rotated view
    /// has larger bounds than its box.
    pub new_visual_aabb: Rect,
    /// The new world transform matrix combining all parent and local transforms
    ///
    /// This transform maps from the view's local coordinate space to window coordinates.
    pub new_world_transform: Affine,
}
custom_event!(@heard_by listener::VisualChanged; VisualChanged, allow_disabled = |_event| true);

impl VisualChanged {
    /// Get the visual origin of the view in window coordinates
    ///
    /// This is the corner of [`new_visual_aabb`](Self::new_visual_aabb), so of the part that shows.
    /// The view's own corner, scrolled out or not, is `local_to_window(Point::ZERO)`.
    pub fn visual_window_origin(&self) -> Point {
        self.new_visual_aabb.origin()
    }

    /// Transform a point from the view's local coordinate space to window coordinates
    ///
    /// This applies the full world transform to convert a point in the view's local
    /// coordinate space to its position in the window.
    pub fn local_to_window(&self, local_point: Point) -> Point {
        self.new_world_transform * local_point
    }

    /// Transform a point from window coordinates to the view's local coordinate space
    ///
    /// This applies the inverse world transform to convert a point in window coordinates
    /// to the view's local coordinate space. Returns `None` if the transform is not invertible.
    pub fn window_to_local(&self, window_point: Point) -> Point {
        self.new_world_transform.inverse() * window_point
    }
}

/// Event fired when a text view's overflow state changes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextOverflowChanged {
    /// Whether the text is currently overflowing its bounds
    pub is_overflowing: bool,
}
custom_event!(@heard_by listener::TextOverflowChanged; TextOverflowChanged for Label, RichText, TextInput);

/// An AccessKit action request, delivered to its target view.
///
/// [`perform_action`](crate::accessibility::perform_action) routes it at the target with capture, target and bubble phases. A handler
/// that stops it, or prevents its default, handles the request; otherwise floem's default runs
/// on the target:
///
/// - [`Action::Click`](accesskit::Action::Click): the click Space or Enter sends to a focused view.
/// - [`Action::Focus`](accesskit::Action::Focus): focus the target. [`Action::Blur`](accesskit::Action::Blur): clear focus if the target holds it.
/// - [`Action::ScrollIntoView`](accesskit::Action::ScrollIntoView): scroll the target into view.
/// - Any other action: nothing.
///
/// ```
/// use floem::event::{AccessibilityAction, listener};
/// use floem::accesskit::{Action, ActionData};
/// use floem::prelude::*;
///
/// let level = RwSignal::new(0.0);
/// let slider = Empty::new().on_event_stop(
///     listener::AccessibilityAction,
///     move |_cx, event: &AccessibilityAction| {
///         if let (Action::SetValue, Some(ActionData::NumericValue(value))) =
///             (event.request.action, &event.request.data)
///         {
///             level.set(*value);
///         }
///     },
/// );
/// ```
#[derive(Clone, Debug)]
pub struct AccessibilityAction {
    pub request: ActionRequest,
}

custom_event!(
    @heard_by listener::AccessibilityAction;
    AccessibilityAction,
    debug_fmt = |event, f| std::fmt::Debug::fmt(event, f)
);

#[cfg(test)]
mod tests {
    use peniko::kurbo::Rect;

    use super::LayoutChanged;

    #[test]
    fn the_content_box_in_the_views_own_space_starts_after_its_padding() {
        for (x, y) in [(0., 0.), (30., 40.)] {
            let new_box = Rect::from_origin_size((x, y), (100., 50.));
            let layout = LayoutChanged {
                new_box,
                new_content_box: new_box.inset((-5., -6., -7., -8.)),
            };
            assert_eq!(layout.box_local(), Rect::new(0., 0., 100., 50.));
            assert_eq!(layout.content_box_local(), Rect::new(5., 6., 93., 42.));
        }
    }
}
