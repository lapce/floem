//! What floem tells a view about itself.

use accesskit::ActionRequest;
use peniko::kurbo::{Affine, Point, Rect};

use crate::{custom_event, event::listener};

/// Event fired when a view's layout changes
///
/// This is fired when the view's size or position in the layout changes.
/// It does not fire for visual-only changes from transforms (translation, scale, rotation).
///
/// # Important: Layout vs Visual Coordinates
///
/// **WARNING**: The window coordinates provided by this event (`new_window_origin`, `box_window()`,
/// `content_box_window()`) represent the position in the **box layout tree**, NOT the final visual
/// position after transforms are applied. If transforms like translation, scale, or rotation are
/// applied to this view or its ancestors, the actual rendered position will differ from these coordinates.
///
/// **Use `VisualChanged` instead if you need the actual rendered position in the window after all
/// transforms have been applied.**
///
/// ## When to use LayoutChanged vs VisualChanged
///
/// - Use `LayoutChanged`: When you need layout box sizes or relative positioning within the layout tree
/// - Use `VisualChanged`: When you need to know where the view actually appears on screen, or to
///   position elements relative to the view's visual appearance
///
/// ## Coordinate Spaces in Floem
///
/// **Note**: All event handling and painting in Floem happen in the view's **local coordinate space**.
/// Floem automatically handles transformations to and from local coordinates. You typically don't need
/// window coordinates unless you're positioning elements relative to other views' visual positions or
/// interacting with platform APIs that expect window coordinates.
///
/// Use `box_local()` and `content_box_local()` to get coordinates in the view's local space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutChanged {
    /// The new layout box relative to the parent layout
    pub new_box: Rect,
    /// The new content box relative to the parent layout
    pub new_content_box: Rect,
    /// The position of the layout box's origin in window coordinates (box layout position, NOT visual position)
    ///
    /// **WARNING**: This does point is not the final vistual position of the view because it intentionally does not include transforms.
    /// Use `VisualChanged` for actual rendered position.
    pub new_window_origin: Point,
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

    /// Get the layout box in window coordinates (box layout position, NOT visual position)
    ///
    /// **WARNING**: This does not include transforms. The actual rendered position may differ
    /// if transforms are applied. Use `VisualChanged` for the actual visual position.
    pub fn box_window(&self) -> Rect {
        self.new_box.with_origin(self.new_window_origin)
    }

    /// Get the content box in window coordinates (box layout position, NOT visual position)
    ///
    /// **WARNING**: This does not include transforms. The actual rendered position may differ
    /// if transforms are applied. Use `VisualChanged` for the actual visual position.
    pub fn content_box_window(&self) -> Rect {
        let content_offset = self.new_content_box.origin() - self.new_box.origin();
        self.new_content_box
            .with_origin(self.new_window_origin + content_offset)
    }
}

/// Event fired when a view's visual representation in the window changes.
///
/// This is fired when the view's final rendered position or transform changes,
/// including changes from CSS-like transforms (translation, scale, rotation).
/// This represents the view's actual visual appearance in the window after all
/// transforms have been applied.
///
/// # Important: Visual vs Layout Coordinates
///
/// **Use this event when you need to know where the view actually appears on screen.**
/// The coordinates and transform provided here reflect the final rendered state after
/// all transforms (translation, scale, rotation) from this view and all ancestors have
/// been applied.
///
/// ## When to use VisualChanged vs LayoutChanged
///
/// - Use `VisualChanged`: When you need the actual rendered position on screen, or to position
///   elements relative to where a view visually appears (e.g., tooltips, popovers, overlays)
/// - Use `LayoutChanged`: When you only care about layout box sizes or relative positioning
///   within the layout tree, ignoring transforms
///
/// ## Coordinate Spaces in Floem
///
/// **Note**: All event handling and painting in Floem happen in the view's **local coordinate space**.
/// Floem automatically handles transformations to and from local coordinates. You typically only need
/// visual window coordinates when positioning separate elements (like overlays or platform windows)
/// relative to a view's visual appearance, or when interacting with platform APIs that expect
/// window coordinates.
///
/// ## Use Cases for VisualChanged
///
/// - Positioning tooltips or popovers relative to a transformed view
/// - Implementing drag-and-drop with visual feedback
/// - Coordinating with platform overlays or native windows
/// - Calculating whether two views visually overlap on screen
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisualChanged {
    /// The new axis-aligned bounding box in window coordinates after all transforms
    ///
    /// This is the smallest rectangle that contains the view after all transforms are applied.
    /// For rotated views, this will be larger than the view's layout box.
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
    /// This returns the top-left corner of the visual bounding box after all transforms.
    /// Note that for rotated or scaled views, this may not correspond directly to the
    /// layout box origin transformed by `new_world_transform`.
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
custom_event!(@heard_by listener::TextOverflowChanged; TextOverflowChanged);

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
                new_window_origin: Default::default(),
            };
            assert_eq!(layout.box_local(), Rect::new(0., 0., 100., 50.));
            assert_eq!(layout.content_box_local(), Rect::new(5., 6., 93., 42.));
        }
    }
}
