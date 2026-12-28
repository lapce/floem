#![deny(missing_docs)]
//! Scroll View

use crate::style::PropExtractorExt;
use floem_reactive::Effect;
use peniko::kurbo::{Affine, Axis, Point, Rect, RoundedRect, RoundedRectRadii, Stroke, Vec2};
use peniko::{Brush, Color};
use std::{cell::RefCell, rc::Rc};
use taffy::Overflow;
use ui_events::pointer::PointerEvent;

use crate::easing::Linear;
use crate::event::{
    DragEvent, DragSourceEvent, PointerCaptureEvent, RouteKind, ScrollDelta, ScrollSource,
    ScrollTo, is_first_button,
};
use crate::message::UpdateMessage;
use crate::platform::{Duration, Instant};
use crate::prelude::EventListenerTrait;
use crate::prelude::listener::UpdatePhaseLayout;
use crate::style::ScrollbarWidth;
use crate::{
    BoxTree, ElementId, Renderer,
    context::{EventCx, PaintCx, StyleCx},
    event::{Event, EventPropagation, Phase},
    prop, prop_extractor,
    style::{
        Background, BorderBottomLeftRadius, BorderBottomRightRadius, BorderColorOrText,
        BorderTopLeftRadius, BorderTopRightRadius, CustomStylable, CustomStyle, OverflowX,
        OverflowY, Style, StyleClass,
    },
    style_class,
    unit::{Length, Pt},
    view::{IntoView, View},
};
use crate::{Timer, ViewId, custom_event};
use understory_box_tree::NodeFlags;

use super::Decorators;

/// Fired at a [`Scroll`] when the part of its content that shows changes: when the user or the
/// app scrolls, and when the scroll view or its content changes size. The first layout, which
/// gives that part its size, counts.
///
/// Several changes in one update of the window are told as one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollChanged {
    /// How far the content is shown scrolled from its start: whole pixels of the screen, but for
    /// the end of the content.
    pub offset: Vec2,
    /// The part of the content that shows: a rect in the content, `offset` from its corner and of
    /// the size the scroll view has room for.
    pub viewport: Rect,
}
custom_event!(ScrollChanged for Scroll);

#[derive(Debug, Clone, Copy)]
enum ScrollState {
    EnsureVisible(Rect),
    ScrollDelta(Vec2),
    ScrollTo(Point),
    ScrollToPercent(f32),
    ScrollToElement(ElementId),
    /// A frame of a [`Glide`].
    Glide,
    /// Fires [`ScrollChanged`] if what shows is not what was told last.
    Tell,
}

struct ScrollEventResult {
    propagation: EventPropagation,
    new_offset: Option<Vec2>,
}

/// A wheel's way to where it scrolls to.
#[derive(Default)]
struct Glide {
    x: OnAxis,
    y: OnAxis,
    /// The time of its last frame. None before the first.
    at: Option<Instant>,
}

/// The way on one axis from the last notch, or what else began it, to its end. It is a cubic, from
/// the speed the content had to rest. Times are in seconds.
#[derive(Clone, Copy, Debug, Default)]
struct Way {
    from: f64,
    to: f64,
    /// The speed it begins with, which is towards `to`.
    speed: f64,
    /// How long it takes.
    time: f64,
    /// When it began. None before the first frame.
    since: Option<Instant>,
}

impl Way {
    /// The time a notch takes that leaves `left` pixels of the screen to go: Chrome's, which is
    /// shorter the more is left, so that the content rests soon after a wheel turned fast.
    fn time_for(left: f64) -> f64 {
        const LONGEST: (f64, f64) = (120.0, 0.2);
        const SHORTEST: (f64, f64) = (480.0, 0.1);
        let part = (left - LONGEST.0) / (SHORTEST.0 - LONGEST.0);
        LONGEST.1 + (SHORTEST.1 - LONGEST.1) * part.clamp(0.0, 1.0)
    }

    /// The way from `from`, which the content passes at `speed`, to `to` in at most `time`.
    fn new(from: f64, to: f64, speed: f64, time: f64) -> Self {
        let left = (to - from).abs();
        let towards = speed * (to - from).signum();
        // Slower than twice the mean speed it would creep off, faster than three times it would
        // pass its end.
        let (time, speed) = if left == 0.0 || time <= 0.0 {
            (0.0, 0.0)
        } else if towards <= 0.0 {
            (time, 3.0 * left / time)
        } else {
            let time = time.min(3.0 * left / towards);
            (time, towards.max(2.0 * left / time))
        };
        Self {
            from,
            to,
            speed: speed * (to - from).signum(),
            time,
            since: None,
        }
    }

    /// How long it has gone at `now`.
    fn gone(&self, now: Instant) -> f64 {
        let since = self.since.unwrap_or(now);
        now.saturating_duration_since(since).as_secs_f64()
    }

    /// Whether it is over after `gone`. Frames of a display are not whole parts of its time.
    fn is_over(&self, gone: f64) -> bool {
        gone + 1e-4 >= self.time
    }

    fn place(&self, gone: f64) -> f64 {
        if self.is_over(gone) {
            return self.to;
        }
        let part = gone / self.time;
        let (two, three) = (part * part, part * part * part);
        self.from
            + self.speed * self.time * (three - 2.0 * two + part)
            + (self.to - self.from) * (3.0 * two - 2.0 * three)
    }

    fn speed_after(&self, gone: f64) -> f64 {
        if self.is_over(gone) {
            return 0.0;
        }
        let part = gone / self.time;
        self.speed * (3.0 * part * part - 4.0 * part + 1.0)
            + (self.to - self.from) / self.time * 6.0 * (part - part * part)
    }
}

/// A [`Glide`] on one axis.
#[derive(Clone, Copy, Default)]
struct OnAxis {
    /// The way of the last frame. All that comes before the next one begins from there, so that two
    /// notches between two frames are one of their sum.
    shown: Way,
    way: Way,
}

impl Glide {
    /// A glide of no length at `place`.
    fn at_rest(place: Vec2) -> Self {
        let rest = |place| {
            let way = Way::new(place, place, 0.0, 0.0);
            OnAxis { shown: way, way }
        };
        Self {
            x: rest(place.x),
            y: rest(place.y),
            at: None,
        }
    }

    fn target(&self) -> Vec2 {
        Vec2::new(self.x.way.to, self.y.way.to)
    }

    /// Takes it on to `target` from `place`, where its last frame put the content: by a notch, if
    /// `scale` tells how many pixels of the screen one has, or with the time that it has left. An
    /// axis whose end stays goes on as it was.
    fn turn(&mut self, target: Vec2, place: Vec2, scale: Option<f64>) {
        for (axis, to, place) in [
            (&mut self.x, target.x, place.x),
            (&mut self.y, target.y, place.y),
        ] {
            let OnAxis { shown, way } = axis;
            if to == way.to {
                continue;
            }
            if to == shown.to {
                *way = *shown;
                continue;
            }
            let speed = self.at.map_or(0.0, |at| shown.speed_after(shown.gone(at)));
            let time = match scale {
                Some(scale) => Way::time_for((to - place).abs() * scale),
                None => way.time - self.at.map_or(0.0, |at| way.gone(at)),
            };
            *way = Way::new(place, to, speed, time);
        }
    }

    /// The next frame, at `now`, and whether it is the last. The first comes at the time of its
    /// notch, and moves as if it were `frame` later.
    fn next(&mut self, now: Instant, frame: Duration) -> (Vec2, bool) {
        let began = self.at.or(now.checked_sub(frame)).unwrap_or(now);
        self.at = Some(now);
        let go = |axis: &mut OnAxis| {
            axis.way.since.get_or_insert(began);
            axis.shown = axis.way;
            let gone = axis.way.gone(now);
            (axis.way.place(gone), axis.way.is_over(gone))
        };
        let ((x, x_over), (y, y_over)) = (go(&mut self.x), go(&mut self.y));
        (Vec2::new(x, y), x_over && y_over)
    }
}

trait Vec2Ext {
    /// Returns a new Vec2 with the maximum x and y components from self and other
    fn max_by_component(self, other: Self) -> Self;

    /// Returns a new Vec2 with the minimum x and y components from self and other
    fn min_by_component(self, other: Self) -> Self;
}

impl Vec2Ext for Vec2 {
    fn max_by_component(self, other: Self) -> Self {
        Vec2::new(self.x.max(other.x), self.y.max(other.y))
    }

    fn min_by_component(self, other: Self) -> Self {
        Vec2::new(self.x.min(other.x), self.y.min(other.y))
    }
}

#[derive(Debug, Clone)]
struct ScrollHandle {
    element_id: ElementId,
    box_tree: Rc<RefCell<BoxTree>>,
    axis: Axis,
    /// The initial pointer position when dragging started
    style: ScrollTrackStyle,
    initial_offset: Vec2,
}

impl ScrollHandle {
    fn new(parent_id: ViewId, axis: Axis) -> Self {
        let box_tree = parent_id.box_tree();
        let element_id = parent_id.create_child_element_id(2);

        Self {
            element_id,
            box_tree,
            axis,
            style: Default::default(),
            initial_offset: Vec2::ZERO,
        }
    }

    fn style(&mut self, cx: &mut StyleCx) {
        let resolved = cx.resolve_nested_maps(
            Style::new(),
            &[ScrollHandleClass::class_ref()],
            self.element_id,
        );
        if self.style.read_style_for(cx, &resolved, self.element_id) {
            self.element_id.owning_id().request_paint();
        }
    }

    /// Handles an event while the content is on its way to `end`, or there.
    fn event(&mut self, cx: &mut EventCx, parent_id: ViewId, end: Vec2) -> ScrollEventResult {
        match &cx.event {
            Event::Pointer(PointerEvent::Down(e)) => {
                if let Some(pointer_id) = e.pointer.pointer_id
                    && is_first_button(e)
                {
                    cx.window_state
                        .set_pointer_capture(pointer_id, self.element_id);
                }
                cx.window_state.request_paint(parent_id);
            }
            Event::PointerCapture(PointerCaptureEvent::Gained(drag)) => {
                self.initial_offset = end;
                cx.start_drag(
                    *drag,
                    crate::event::DragConfig::new(0., Duration::ZERO, Linear),
                    false,
                );
            }
            Event::Drag(DragEvent::Source(DragSourceEvent::Move(dme))) => {
                let pos = dme.current_state.logical_point();

                // Calculate scale (content_size / viewport_size)
                let viewport_size = parent_id.local_content_rect().size().get_coord(self.axis);
                let content_size = scrolled_size(parent_id).get_coord(self.axis);
                let scale = content_size / viewport_size;

                let scroll_delta = (pos.get_coord(self.axis)
                    - dme.start_state.logical_point().get_coord(self.axis))
                    * scale;

                let mut new_offset: Vec2 = self.initial_offset;
                new_offset.set_coord(
                    self.axis,
                    self.initial_offset.get_coord(self.axis) + scroll_delta,
                );

                // Apply scroll
                let viewport_size_vec = parent_id.local_content_rect().size();
                let content_size_vec = scrolled_size(parent_id);
                let max_scroll = (content_size_vec.to_vec2() - viewport_size_vec.to_vec2())
                    .max_by_component(Vec2::ZERO);

                let new_offset = new_offset
                    .max_by_component(Vec2::ZERO)
                    .min_by_component(max_scroll);

                return ScrollEventResult {
                    propagation: EventPropagation::Stop,
                    new_offset: Some(new_offset),
                };
            }

            _ => {
                return ScrollEventResult {
                    propagation: EventPropagation::Continue,
                    new_offset: None,
                };
            }
        }
        ScrollEventResult {
            propagation: EventPropagation::Stop,
            new_offset: None,
        }
    }

    fn set_position(
        &mut self,
        scroll_offset: Vec2,
        viewport: Rect,
        full_rect: Rect,
        content_size: peniko::kurbo::Size,
        bar: BarPlace,
    ) {
        let viewport_size = viewport.size().get_coord(self.axis);
        let content_size_val = content_size.get_coord(self.axis);

        // Hide the scrollbar unless content exceeds the viewport by more than 1px.
        if content_size_val <= viewport_size + 1.0 {
            // Hide the handle
            self.box_tree
                .borrow_mut()
                .set_flags(self.element_id.0, NodeFlags::empty());
            return;
        }

        // Calculate scrollbar handle size and position
        let percent_visible = viewport_size / content_size_val;
        let max_scroll = content_size_val - viewport_size;
        let scroll_offset_val = scroll_offset.get_coord(self.axis);

        let percent_scrolled = if max_scroll > 0.0 {
            scroll_offset_val / max_scroll
        } else {
            0.0
        };

        let track_length = bar.track_length;
        let handle_length = (percent_visible * track_length).ceil().max(15.);
        let available_travel = track_length - handle_length;
        let handle_offset = (available_travel * percent_scrolled).ceil();

        let rect = bar.rect(self.axis, full_rect, handle_offset, handle_length);
        self.box_tree
            .borrow_mut()
            .set_local_bounds(self.element_id.0, rect);
        self.box_tree
            .borrow_mut()
            .set_flags(self.element_id.0, bar.flags());
    }

    fn paint(&self, cx: &mut PaintCx) {
        let box_tree = self.box_tree.borrow();
        let rect = box_tree.local_bounds(self.element_id.0).unwrap_or_default();

        let radius = if self.style.rounded() {
            match self.axis {
                Axis::Vertical => RoundedRectRadii::from_single_radius((rect.x1 - rect.x0) / 2.),
                Axis::Horizontal => RoundedRectRadii::from_single_radius((rect.y1 - rect.y0) / 2.),
            }
        } else {
            let size = rect.size().min_side();
            let border_radius = self.style.border_radius();
            RoundedRectRadii {
                top_left: crate::view::border_radius(
                    border_radius.top_left.unwrap_or(Length::Pt(0.)),
                    size,
                    &cx.font_size_cx,
                ),
                top_right: crate::view::border_radius(
                    border_radius.top_right.unwrap_or(Length::Pt(0.)),
                    size,
                    &cx.font_size_cx,
                ),
                bottom_left: crate::view::border_radius(
                    border_radius.bottom_left.unwrap_or(Length::Pt(0.)),
                    size,
                    &cx.font_size_cx,
                ),
                bottom_right: crate::view::border_radius(
                    border_radius.bottom_right.unwrap_or(Length::Pt(0.)),
                    size,
                    &cx.font_size_cx,
                ),
            }
        };

        let edge_width = self.style.border().0;
        let rect_with_border = rect.inset(-edge_width / 2.0);
        let rounded_rect = rect_with_border.to_rounded_rect(radius);

        cx.fill(
            &rounded_rect,
            &self.style.background().unwrap_or(HANDLE_COLOR),
            0.0,
        );

        if edge_width > 0.0
            && let Some(color) = self.style.border_color().right
        {
            cx.stroke(&rounded_rect, &color, &Stroke::new(edge_width));
        }
    }
}

#[derive(Debug, Clone)]
struct ScrollTrack {
    element_id: ElementId,
    handle_element_id: ElementId,
    box_tree: Rc<RefCell<BoxTree>>,
    axis: Axis,
    style: ScrollTrackStyle,
    track_start: f64,
    track_length: f64,
}

impl ScrollTrack {
    fn new(parent_id: ViewId, handle_element_id: ElementId, axis: Axis) -> Self {
        let box_tree = parent_id.box_tree();
        let element_id = parent_id.create_child_element_id(1);

        Self {
            element_id,
            handle_element_id,
            box_tree,
            axis,
            style: Default::default(),
            track_start: 0.0,
            track_length: 0.0,
        }
    }

    fn style(&mut self, cx: &mut StyleCx) {
        let resolved = cx.resolve_nested_maps(
            Style::new(),
            &[ScrollTrackClass::class_ref()],
            self.element_id,
        );
        if self.style.read_style_for(cx, &resolved, self.element_id) {
            self.element_id.owning_id().request_paint();
        }
    }

    /// Handles an event while the content is on its way to `end`, or there.
    fn event(&mut self, cx: &mut EventCx, parent_id: ViewId, end: Vec2) -> ScrollEventResult {
        match &cx.event {
            Event::Pointer(PointerEvent::Down(e)) => {
                if let Some(pointer_id) = e.pointer.pointer_id
                    && is_first_button(e)
                {
                    cx.window_state
                        .set_pointer_capture(pointer_id, self.handle_element_id);
                }
                let pos = e.state.logical_point();

                // Inline click_track logic
                let viewport = parent_id.local_content_rect();
                let content_size = scrolled_size(parent_id);

                let pos_val = pos.get_coord(self.axis) - self.track_start;
                let viewport_size = viewport.size().get_coord(self.axis);
                let content_size_val = content_size.get_coord(self.axis);

                let track_length = self.track_length;
                let percent_visible = viewport_size / content_size_val;
                let handle_length = (percent_visible * track_length).ceil().max(15.);
                let max_scroll = content_size_val - viewport_size;

                let available_travel = track_length - handle_length;

                let target_handle_offset = (pos_val - handle_length / 2.0)
                    .max(0.0)
                    .min(available_travel);
                let target_percent = if available_travel > 0.0 {
                    target_handle_offset / available_travel
                } else {
                    0.0
                };

                let new_offset = (target_percent * max_scroll).clamp(0.0, max_scroll);

                cx.window_state.request_paint(parent_id);

                let mut offset = end;
                offset.set_coord(self.axis, new_offset);
                ScrollEventResult {
                    propagation: EventPropagation::Stop,
                    new_offset: Some(offset),
                }
            }
            _ => ScrollEventResult {
                propagation: EventPropagation::Continue,
                new_offset: None,
            },
        }
    }

    fn set_position(
        &mut self,
        viewport: Rect,
        full_rect: Rect,
        content_size: peniko::kurbo::Size,
        bar: BarPlace,
    ) {
        let viewport_size = viewport.size().get_coord(self.axis);
        let content_size_val = content_size.get_coord(self.axis);

        // Hide the scrollbar unless content exceeds the viewport by more than 1px.
        if content_size_val <= viewport_size + 1.0 {
            // Hide the track
            self.box_tree
                .borrow_mut()
                .set_flags(self.element_id.0, NodeFlags::empty());
            return;
        }

        self.track_start = full_rect.origin().to_vec2().get_coord(self.axis);
        self.track_length = bar.track_length;
        let rect = bar.rect(self.axis, full_rect, 0.0, bar.track_length);
        self.box_tree
            .borrow_mut()
            .set_local_bounds(self.element_id.0, rect);
        self.box_tree
            .borrow_mut()
            .set_flags(self.element_id.0, bar.flags());
    }

    fn paint(&self, cx: &mut PaintCx) {
        let box_tree = self.box_tree.borrow();
        let rect = box_tree.local_bounds(self.element_id.0).unwrap_or_default();

        if let Some(color) = self.style.background() {
            cx.fill(&rect, &color, 0.0);
        }
    }
}

/// Where one axis's bar goes, shared by its track and handle.
#[derive(Debug, Clone, Copy)]
struct BarPlace {
    thickness: f64,
    inset: f64,
    /// The track's length along the axis, from the start edge.
    track_length: f64,
    painted: bool,
}

impl BarPlace {
    /// The bar's rect from `start` along the axis for `length`, at the far edge across it.
    fn rect(&self, axis: Axis, full_rect: Rect, start: f64, length: f64) -> Rect {
        match axis {
            Axis::Vertical => {
                let x1 = full_rect.x1 - self.inset;
                let y0 = full_rect.y0 + start;
                Rect::new(x1 - self.thickness, y0, x1, y0 + length)
            }
            Axis::Horizontal => {
                let y1 = full_rect.y1 - self.inset;
                let x0 = full_rect.x0 + start;
                Rect::new(x0, y1 - self.thickness, x0 + length, y1)
            }
        }
    }

    fn flags(&self) -> NodeFlags {
        if self.painted {
            NodeFlags::VISIBLE | NodeFlags::PICKABLE
        } else {
            NodeFlags::empty()
        }
    }
}

style_class!(
    /// Style class that will be applied to the handles of the scroll view
    pub ScrollHandleClass
);
style_class!(
    /// Style class that will be applied to the scroll tracks of the scroll view
    pub ScrollTrackClass
);

/// The class [`ScrollHandleClass`] by its old name, which is a type and a value.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `ScrollHandleClass`")]
pub type Handle = ScrollHandleClass;
/// The value of [`Handle`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `ScrollHandleClass`")]
#[allow(non_upper_case_globals)]
pub const Handle: ScrollHandleClass = ScrollHandleClass;
/// The class [`ScrollTrackClass`] by its old name, which is a type and a value.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `ScrollTrackClass`")]
pub type Track = ScrollTrackClass;
/// The value of [`Track`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `ScrollTrackClass`")]
#[allow(non_upper_case_globals)]
pub const Track: ScrollTrackClass = ScrollTrackClass;

prop!(
    /// Determines if scroll handles should be rounded (defaults to true on macOS).
    pub Rounded: bool {} = cfg!(target_os = "macos")
);
prop!(
    /// Defines the border width of a scroll track in pixels.
    pub Border: Pt {} = Pt(0.0)
);

prop_extractor! {
    ScrollTrackStyle {
        background: Background,
        border_top_left_radius: BorderTopLeftRadius,
        border_top_right_radius: BorderTopRightRadius,
        border_bottom_left_radius: BorderBottomLeftRadius,
        border_bottom_right_radius: BorderBottomRightRadius,
        border_color: BorderColorOrText,
        border: Border,
        rounded: Rounded,
    }
}

impl ScrollTrackStyle {
    fn border_radius(&self) -> crate::style::BorderRadius {
        crate::style::BorderRadius {
            top_left: Some(self.border_top_left_radius()),
            top_right: Some(self.border_top_right_radius()),
            bottom_left: Some(self.border_bottom_left_radius()),
            bottom_right: Some(self.border_bottom_right_radius()),
        }
    }
}

prop!(
    /// The vertical bar's distance from the scroll view's right edge, in pixels.
    pub VerticalInset: Pt {} = Pt(0.0)
);

prop!(
    /// The horizontal bar's distance from the scroll view's bottom edge, in pixels.
    pub HorizontalInset: Pt {} = Pt(0.0)
);

prop!(
    /// Controls the visibility of scroll bars. When true, bars are hidden.
    pub HideBars: bool {} = false
);

prop!(
    /// Controls whether scroll bars are shown when not scrolling. When false, bars are only shown during scroll interactions.
    pub ShowBarsWhenIdle: bool {} = true
);

prop!(
    /// Determines if pointer wheel events should propagate to parent elements.
    pub PropagatePointerWheel: bool {} = true
);

prop!(
    /// When true, vertical scroll input is interpreted as horizontal scrolling.
    pub VerticalScrollAsHorizontal: bool {} = false
);

prop!(
    /// Whether a mouse wheel moves the content over several frames. When false, it jumps. The
    /// content rests at most 200 ms after the last notch.
    pub SmoothWheel: bool {} = true
);

prop_extractor!(ScrollStyle {
    vertical_bar_inset: VerticalInset,
    horizontal_bar_inset: HorizontalInset,
    hide_bar: HideBars,
    show_bars_when_idle: ShowBarsWhenIdle,
    propagate_pointer_wheel: PropagatePointerWheel,
    vertical_scroll_as_horizontal: VerticalScrollAsHorizontal,
    smooth_wheel: SmoothWheel,
    overflow_x: OverflowX,
    overflow_y: OverflowY,
    scrollbar_width: ScrollbarWidth,
});

const HANDLE_COLOR: Brush = Brush::Solid(Color::from_rgba8(0, 0, 0, 120));

style_class!(
    /// Style class that is applied to every scroll view
    pub ScrollClass
);

/// A view that shows a part of its content at a time, which the wheel, a drag of a bar or the app
/// moves.
///
/// ```rust
/// # use floem::prelude::*;
/// let top = RwSignal::new(0.0);
/// Scroll::new(Label::new("a long text")).on_scroll(move |part| top.set(part.y0));
/// ```
///
/// [`on_scroll`](Scroll::on_scroll) is the short name for listening for [`ScrollChanged`], which
/// has the offset too. [`scroll_style`](Scroll::scroll_style) styles the bars.
pub struct Scroll {
    id: ViewId,
    child: ViewId,
    /// How far the content is scrolled, with the part of a pixel that slow scrolling adds up. It
    /// is shown at whole pixels of the screen, by [`Self::place`], and that is what others learn.
    scroll_offset: Vec2,
    glide: Option<Glide>,
    /// Whether a [`ScrollState::Glide`] is on its way.
    gliding: bool,
    /// The pixels of the screen in a logical one, as last seen.
    scale: f64,
    v_handle: ScrollHandle,
    h_handle: ScrollHandle,
    v_track: ScrollTrack,
    h_track: ScrollTrack,
    scroll_style: ScrollStyle,
    /// The offset and largest offset the semantics node was last asked to show.
    reported: (Vec2, Vec2),
    /// The part of the content that [`ScrollChanged`] told of last.
    told: Rect,
    /// Whether a [`ScrollState::Tell`] is on its way.
    telling: bool,
}

/// Create a new scroll view
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "Use Scroll::new() instead")]
pub fn scroll<V: IntoView + 'static>(child: V) -> Scroll {
    Scroll::new(child)
}

impl Scroll {
    /// Creates a new scroll view wrapping the given child view.
    ///
    /// ## Example
    /// ```rust
    /// use floem::views::*;
    ///
    /// let content = Label::new("Scrollable content");
    /// let scrollable = Scroll::new(content);
    /// ```
    pub fn new(child: impl IntoView) -> Self {
        let id = ViewId::new();
        id.register_listener(UpdatePhaseLayout::listener_key());

        let child = child.into_any();
        let child_id = child.id();
        id.add_child(child);
        // we need to first set the clip rect to zero so that virtual items don't set a large initial size
        id.set_box_tree_clip(Some(RoundedRect::from_rect(Rect::ZERO, 0.)));

        let v_handle = ScrollHandle::new(id, Axis::Vertical);
        let h_handle = ScrollHandle::new(id, Axis::Horizontal);

        Scroll {
            id,
            child: child_id,
            scroll_offset: Vec2::ZERO,
            glide: None,
            gliding: false,
            scale: 1.0,
            v_track: ScrollTrack::new(id, v_handle.element_id, Axis::Vertical),
            h_track: ScrollTrack::new(id, h_handle.element_id, Axis::Horizontal),
            v_handle,
            h_handle,
            scroll_style: Default::default(),
            reported: (Vec2::ZERO, Vec2::ZERO),
            told: Rect::ZERO,
            telling: false,
        }
        .class(ScrollClass)
    }
}

impl Scroll {
    /// Runs `on_scroll` with the part of the content that shows each time that part changes: when
    /// the user or the app scrolls, and when the scroll view or its content changes size. The
    /// first layout counts.
    ///
    /// It is [`on_event_stop`](Decorators::on_event_stop) with [`ScrollChanged`]. Each call adds
    /// a handler.
    ///
    /// ```rust
    /// # use floem::prelude::*;
    /// let top = RwSignal::new(0.0);
    /// Scroll::new(Label::new("a long text")).on_scroll(move |part| top.set(part.y0));
    /// ```
    pub fn on_scroll(self, on_scroll: impl Fn(Rect) + 'static) -> Self {
        self.on_event_stop(ScrollChanged::listener(), move |_, change| {
            on_scroll(change.viewport)
        })
    }

    /// Styles the bars of the scroll view: their handles, their tracks and when they show.
    ///
    /// ```rust
    /// # use floem::prelude::*;
    /// Scroll::new(Label::new("a long text")).scroll_style(|s| s.hide_bars(true));
    /// ```
    pub fn scroll_style(
        self,
        style: impl Fn(ScrollCustomStyle) -> ScrollCustomStyle + 'static,
    ) -> Self {
        self.custom_style(style)
    }

    /// Ensures that a specific rectangular area is visible within the scroll view by automatically
    /// scrolling to it if necessary.
    ///
    /// # Reactivity
    /// The viewport will automatically update to include the target rectangle whenever the rectangle's
    /// position or size changes, as determined by the `to` function which will update any time there are
    /// changes in the signals that it depends on.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn ensure_visible(self, to: impl Fn() -> Rect + 'static) -> Self {
        self.ensure_visible_when(move || Some(to()))
    }

    /// [`Self::ensure_visible`], which leaves the scroll where it is when `to` gives nothing.
    #[cfg_attr(debug_assertions, track_caller)]
    pub(crate) fn ensure_visible_when(self, to: impl Fn() -> Option<Rect> + 'static) -> Self {
        let id = self.id();
        Effect::new(move |_| {
            if let Some(rect) = to() {
                id.update_state_deferred(ScrollState::EnsureVisible(rect));
            }
        });

        self
    }

    /// Scrolls the view by the specified delta vector.
    ///
    /// # Reactivity
    /// The scroll position will automatically update whenever the delta vector changes,
    /// as determined by the `delta` function which will update any time there are changes in the signals that it depends on.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn scroll_delta(self, delta: impl Fn() -> Vec2 + 'static) -> Self {
        let id = self.id();
        Effect::new(move |_| {
            let delta = delta();
            id.update_state(ScrollState::ScrollDelta(delta));
        });

        self
    }

    /// Scrolls the view to the specified target point.
    ///
    /// # Reactivity
    /// The scroll position will automatically update whenever the target point changes,
    /// as determined by the `origin` function which will update any time there are changes in the signals that it depends on.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn scroll_to(self, origin: impl Fn() -> Option<Point> + 'static) -> Self {
        let id = self.id();
        Effect::new(move |_| {
            if let Some(origin) = origin() {
                id.update_state_deferred(ScrollState::ScrollTo(origin));
            }
        });

        self
    }

    /// Scrolls the view to the specified percentage (0-100) of its scrollable content.
    ///
    /// # Reactivity
    /// The scroll position will automatically update whenever the target percentage changes,
    /// as determined by the `percent` function which will update any time there are changes in the signals that it depends on.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn scroll_to_percent(self, percent: impl Fn() -> f32 + 'static) -> Self {
        let id = self.id();
        Effect::new(move |_| {
            let percent = percent() / 100.;
            id.update_state_deferred(ScrollState::ScrollToPercent(percent));
        });
        self
    }

    /// Scrolls the view to make a specific view visible.
    ///
    /// # Reactivity
    /// The scroll position will automatically update whenever the target view changes,
    /// as determined by the `view` function which will update any time there are changes in the signals that it depends on.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn scroll_to_view(self, view: impl Fn() -> Option<ViewId> + 'static) -> Self {
        let id = self.id();
        Effect::new(move |_| {
            if let Some(view) = view() {
                id.update_state_deferred(ScrollState::ScrollToElement(view.element_id()));
            }
        });

        self
    }
}

/// The size of what a scroll view scrolls over: its viewport plus the range taffy gives its node,
/// which counts the child's margin box, in-flow content past the child, and absolute
/// descendants whose containing block is inside the scroll view.
fn scrolled_size(scroll: ViewId) -> peniko::kurbo::Size {
    let viewport = scroll.local_content_rect().size();
    let Some(layout) = scroll.taffy_layout(scroll.taffy_node()) else {
        return viewport;
    };
    peniko::kurbo::Size::new(
        viewport.width + f64::from(layout.scroll_width()),
        viewport.height + f64::from(layout.scroll_height()),
    )
}

/// internal methods
impl Scroll {
    /// The offset, or where a glide takes it.
    fn end(&self) -> Vec2 {
        let glide = self.glide.as_ref();
        glide.map_or(self.scroll_offset, Glide::target)
    }

    /// `offset`, or the nearest to it that the content has.
    fn in_range(&self, offset: Vec2) -> Vec2 {
        offset
            .max_by_component(Vec2::ZERO)
            .min_by_component(self.max_scroll())
    }

    /// Where the content is shown, which is all that an app is told.
    fn shown(&self) -> Vec2 {
        self.id.child_translation()
    }

    /// Moves the content to `offset`, and returns whether that is another than before.
    fn place(&mut self, offset: Vec2) -> bool {
        let offset = self.in_range(offset);
        let moved = offset != self.scroll_offset;
        self.scroll_offset = offset;
        let end = self.max_scroll();
        // On whole pixels of the screen, but for the end, which nothing may cut off.
        let place = |offset: f64, end: f64| match (offset * self.scale).round() / self.scale {
            _ if offset >= end => end,
            on_pixels => on_pixels.min(end),
        };
        let place = Vec2::new(place(offset.x, end.x), place(offset.y, end.y));
        let shown = self.id.set_child_translation(place);
        if moved || shown {
            self.set_positions();
        }
        moved || shown
    }

    /// Moves the content to `offset` at once, and ends a glide.
    fn jump_to(&mut self, offset: Vec2) -> bool {
        self.glide = None;
        self.place(offset)
    }

    /// Moves the content to where an app or an assistive tool wants it. To be sent where it is
    /// shown changes nothing: two views that follow each other send each other there in a glide.
    /// Nor does less than a pixel from its end, which another view may round.
    fn send_to(&mut self, offset: Vec2) -> bool {
        let (to, shown, end) = (self.in_range(offset), self.shown(), self.max_scroll());
        let is_there = |to: f64, shown: f64, end: f64| {
            to == shown || shown == end && (to - shown).abs() * self.scale < 1.0
        };
        if is_there(to.x, shown.x, end.x) && is_there(to.y, shown.y, end.y) {
            return false;
        }
        self.jump_to(to)
    }

    /// Keeps the offset, and the end of a glide, within the content's range.
    fn stay_in_range(&mut self) -> bool {
        let end = self.in_range(self.end());
        let moved = self.place(self.scroll_offset);
        if let Some(glide) = &mut self.glide {
            glide.turn(end, self.scroll_offset, None);
        }
        moved
    }

    /// Moves the content to `offset` from frame to frame, or at once if the style says so.
    fn glide_to(&mut self, offset: Vec2) {
        let target = self.in_range(offset);
        if !self.scroll_style.smooth_wheel() || target == self.scroll_offset {
            self.jump_to(target);
            return;
        }
        let place = self.scroll_offset;
        let glide = self.glide.get_or_insert_with(|| Glide::at_rest(place));
        glide.turn(target, place, Some(self.scale));
        self.ask_for_frame();
    }

    fn ask_for_frame(&mut self) {
        if !self.gliding {
            self.gliding = true;
            let id = self.id;
            Timer::next_frame(move || id.update_state(ScrollState::Glide));
        }
    }

    /// Whether the view has a size. A hidden one has none, and no range to scroll in.
    fn is_laid_out(&self) -> bool {
        self.id.local_rect().area() > 0.0
    }

    /// Takes a glide on by one frame of a window whose frames are `frame` long. In a hidden view
    /// it waits for the layout that shows it.
    fn glide_on(&mut self, frame: Duration) {
        self.gliding = false;
        if !self.is_laid_out() {
            return;
        }
        let now = self.id.now();
        let Some(glide) = &mut self.glide else {
            return;
        };
        let (offset, is_last) = glide.next(now, frame);
        if is_last {
            self.jump_to(offset);
        } else {
            self.place(offset);
            self.ask_for_frame();
        }
    }

    /// The part of the content that shows.
    fn viewport(&self) -> Rect {
        let size = self.id.local_content_rect().size();
        Rect::from_origin_size(self.shown().to_point(), size)
    }

    /// Asks for [`ScrollChanged`] once this update's layout and scrolls are done.
    fn tell_later(&mut self) {
        if !self.telling && self.viewport() != self.told {
            self.telling = true;
            self.id.update_state_deferred(ScrollState::Tell);
        }
    }

    fn tell(&mut self) {
        self.telling = false;
        let viewport = self.viewport();
        if viewport == self.told {
            return;
        }
        self.told = viewport;
        self.id.route_event(
            Event::new_custom(ScrollChanged {
                offset: self.shown(),
                viewport,
            }),
            RouteKind::Directed {
                target: self.id.element_id(),
                phases: crate::event::Phases::TARGET,
            },
        );
    }

    /// The largest offset on each axis: the content size minus the viewport, never below 0, and
    /// 0 on an axis that does not scroll.
    fn max_scroll(&self) -> Vec2 {
        let viewport_size = self.id.local_content_rect().size();
        let content_size = scrolled_size(self.id);
        let mut max_scroll =
            (content_size.to_vec2() - viewport_size.to_vec2()).max_by_component(Vec2::ZERO);
        if !matches!(self.scroll_style.overflow_x(), taffy::Overflow::Scroll) {
            max_scroll.x = 0.0;
        }
        if !matches!(self.scroll_style.overflow_y(), taffy::Overflow::Scroll) {
            max_scroll.y = 0.0;
        }
        max_scroll
    }

    /// Applies a scroll action targeted at this view. Returns whether it was one.
    fn perform_accessibility_action(&mut self, request: &accesskit::ActionRequest) -> bool {
        use accesskit::{Action, ActionData, ScrollUnit};
        let step = match request.data {
            Some(ActionData::ScrollUnit(ScrollUnit::Page)) => {
                self.id.local_content_rect().size().to_vec2()
            }
            _ => {
                let line = crate::event::default_line();
                Vec2::new(line, line)
            }
        };
        match (request.action, &request.data) {
            (Action::ScrollUp, _) => self.jump_to(self.end() - Vec2::new(0.0, step.y)),
            (Action::ScrollDown, _) => self.jump_to(self.end() + Vec2::new(0.0, step.y)),
            (Action::ScrollLeft, _) => self.jump_to(self.end() - Vec2::new(step.x, 0.0)),
            (Action::ScrollRight, _) => self.jump_to(self.end() + Vec2::new(step.x, 0.0)),
            (Action::SetScrollOffset, Some(ActionData::SetScrollOffset(offset))) => {
                self.send_to(Vec2::new(offset.x, offset.y))
            }
            _ => return false,
        };
        true
    }

    /// Ensure that an entire area is visible in the scroll view.
    ///
    /// Scrolls the minimum distance necessary to make the entire rect visible.
    /// If the rect is larger than the viewport, prioritizes showing the top-left.
    ///
    /// # Arguments
    /// * `rect` - The rectangle in content coordinates (relative to the child's layout)
    fn do_ensure_visible(&mut self, rect: Rect) {
        let viewport = self.id.local_content_rect();
        let viewport_size = viewport.size();

        // Calculate the rect's position relative to current scroll position
        let visible_rect = Rect::from_origin_size(self.end().to_point(), viewport_size);

        // If rect is already fully visible, no need to scroll
        if visible_rect.contains_rect(rect) {
            return;
        }

        let mut new_offset = self.end();

        // Scroll horizontally if needed
        if rect.width() > viewport_size.width {
            // Rect is wider than viewport - show left edge
            new_offset.x = rect.x0;
        } else if rect.x0 < visible_rect.x0 {
            // Rect is cut off on left - scroll left
            new_offset.x = rect.x0;
        } else if rect.x1 > visible_rect.x1 {
            // Rect is cut off on right - scroll right
            new_offset.x = rect.x1 - viewport_size.width;
        }

        // Scroll vertically if needed
        if rect.height() > viewport_size.height {
            // Rect is taller than viewport - show top edge
            new_offset.y = rect.y0;
        } else if rect.y0 < visible_rect.y0 {
            // Rect is cut off on top - scroll up
            new_offset.y = rect.y0;
        } else if rect.y1 > visible_rect.y1 {
            // Rect is cut off on bottom - scroll down
            new_offset.y = rect.y1 - viewport_size.height;
        }

        self.jump_to(new_offset);
    }

    /// Scrolls as little as shows `rect`. One larger than the view fills it then, and is left where
    /// it is if it does already.
    fn show_nearest(&mut self, rect: Rect) {
        let view = self.id.local_content_rect().size();
        let nearest = |at: f64, view: f64, from: f64, to: f64| {
            let to = to - view;
            at.clamp(from.min(to), from.max(to))
        };
        let at = self.end();
        let to = Vec2::new(
            nearest(at.x, view.width, rect.x0, rect.x1),
            nearest(at.y, view.height, rect.y0, rect.y1),
        );
        if to != at {
            self.jump_to(to);
        }
    }

    /// Where an element is in the content.
    fn rect_of(&self, scroll_to: ScrollTo) -> Option<Rect> {
        let child_element_id = self.child.element_id();
        let box_tree = self.id.box_tree();
        let mut box_tree = box_tree.borrow_mut();

        let target_local_rect = scroll_to
            .rect
            .or_else(|| box_tree.local_bounds(scroll_to.id.0))?;

        let target_transform = box_tree
            .world_transform(scroll_to.id.0)
            .unwrap_or(Affine::IDENTITY);
        let child_transform = box_tree
            .world_transform(child_element_id.0)
            .unwrap_or(Affine::IDENTITY);

        let target_world_rect = target_transform.transform_rect_bbox(target_local_rect);
        let child_world_origin = child_transform * Point::ZERO;

        Some(Rect::new(
            target_world_rect.x0 - child_world_origin.x,
            target_world_rect.y0 - child_world_origin.y,
            target_world_rect.x1 - child_world_origin.x,
            target_world_rect.y1 - child_world_origin.y,
        ))
    }

    fn set_positions(&mut self) {
        self.tell_later();
        let reported = (self.shown(), self.max_scroll());
        if reported != self.reported {
            self.reported = reported;
            self.id.request_semantics();
        }
        let viewport = self.id.local_content_rect();
        let full_rect = self.id.local_padding_rect();
        let content_size = (viewport.size().to_vec2() + self.max_scroll()).to_size();
        let thickness = self.scroll_style.scrollbar_width().0;
        let v_inset = self.scroll_style.vertical_bar_inset().0;
        let h_inset = self.scroll_style.horizontal_bar_inset().0;
        let painted = self.bars_painted();

        let v_present = content_size.height > viewport.height() + 1.0;
        let v_bar = BarPlace {
            thickness,
            inset: v_inset,
            track_length: full_rect.height(),
            painted,
        };
        let corner = if v_present {
            thickness + v_inset + h_inset
        } else {
            0.0
        };
        let h_bar = BarPlace {
            thickness,
            inset: h_inset,
            track_length: full_rect.width() - corner,
            painted,
        };

        self.v_track
            .set_position(viewport, full_rect, content_size, v_bar);
        self.h_track
            .set_position(viewport, full_rect, content_size, h_bar);
        self.v_handle
            .set_position(self.scroll_offset, viewport, full_rect, content_size, v_bar);
        self.h_handle
            .set_position(self.scroll_offset, viewport, full_rect, content_size, h_bar);
    }

    fn bars_painted(&self) -> bool {
        !self.scroll_style.hide_bar() && self.scroll_style.show_bars_when_idle()
    }
}

impl View for Scroll {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Scroll".into()
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        use accesskit::Action;
        let max_scroll = self.max_scroll();
        node.set_role(accesskit::Role::ScrollView);
        node.set_scroll_x(self.shown().x);
        node.set_scroll_x_min(0.0);
        node.set_scroll_x_max(max_scroll.x);
        node.set_scroll_y(self.shown().y);
        node.set_scroll_y_min(0.0);
        node.set_scroll_y_max(max_scroll.y);
        for action in [
            Action::ScrollUp,
            Action::ScrollDown,
            Action::ScrollLeft,
            Action::ScrollRight,
            Action::SetScrollOffset,
        ] {
            node.add_action(action);
        }
    }

    fn view_style(&self) -> Option<Style> {
        Some(
            Style::new()
                .items_start()
                .overflow_x(Overflow::Scroll)
                .overflow_y(Overflow::Scroll),
        )
    }

    fn update(&mut self, cx: &mut crate::context::UpdateCx, state: Box<dyn std::any::Any>) {
        self.scale = cx.window_state.effective_scale();
        if let Ok(state) = state.downcast::<ScrollState>() {
            match *state {
                ScrollState::EnsureVisible(rect) => {
                    self.do_ensure_visible(rect);
                }
                ScrollState::ScrollDelta(delta) => {
                    self.jump_to(self.end() + delta);
                }
                ScrollState::ScrollTo(origin) => {
                    self.send_to(origin.to_vec2());
                }
                ScrollState::ScrollToPercent(percent) => {
                    let target_offset = self.max_scroll() * (percent as f64);

                    self.send_to(target_offset);
                }
                ScrollState::Glide => {
                    self.glide_on(cx.window_state.frame);
                    cx.window_state.request_paint(self.id);
                }
                ScrollState::Tell => return self.tell(),
                ScrollState::ScrollToElement(id) => {
                    if let Some(rect) = self.rect_of(ScrollTo { id, rect: None }) {
                        self.do_ensure_visible(rect);
                    }
                }
            }
            self.id.request_box_tree_update_for_view();
        }
    }

    fn style_pass(&mut self, cx: &mut crate::context::StyleCx<'_>) {
        if self.scroll_style.read(cx) {
            self.set_positions();
            self.id.request_paint();
        }

        // If the reason implies nested style maps must be resolved, restyle everything.
        if cx.reason.needs_resolve_nested_maps() {
            self.v_handle.style(cx);
            self.h_handle.style(cx);
            self.v_track.style(cx);
            self.h_track.style(cx);
            return;
        }

        for (element_id, _reason) in cx.targeted_elements.clone() {
            if element_id == self.v_handle.element_id {
                self.v_handle.style(cx);
            } else if element_id == self.h_handle.element_id {
                self.h_handle.style(cx);
            } else if element_id == self.v_track.element_id {
                self.v_track.style(cx);
            } else if element_id == self.h_track.element_id {
                self.h_track.style(cx);
            }
        }
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        self.scale = cx.window_state.effective_scale();
        // in order to use this we had to set `id.has_layout_listener`.
        if UpdatePhaseLayout::extract(&cx.event).is_some() {
            // The content can be shorter now, or the view longer, than the offset allows for.
            // A hidden view has no size, and comes back where it was.
            if self.is_laid_out() {
                if self.stay_in_range() {
                    cx.window_state.request_paint(self.id);
                }
                if self.glide.is_some() {
                    self.ask_for_frame();
                }
            }
            self.set_positions();
            return EventPropagation::Stop;
        }

        if let Some(action) = crate::event::AccessibilityAction::extract(&cx.event)
            && action.request.target_node == self.id.accesskit_id()
            && self.perform_accessibility_action(&action.request.clone())
        {
            return EventPropagation::Stop;
        }

        if let Some(scroll_to) = ScrollTo::extract(&cx.event) {
            let Some(rect) = self.rect_of(*scroll_to) else {
                return EventPropagation::Continue;
            };
            let view = self.id.local_content_rect();
            if cx.window_state.scrolls_to_focus {
                self.show_nearest(rect);
                let shown = rect - self.end() + view.origin().to_vec2();
                // Told anew, as the box of what this one has scrolled is yet to move.
                self.id.add_update_message(UpdateMessage::ScrollTo {
                    id: self.id.element_id(),
                    rect: Some(shown.intersect(view)),
                    is_focus: true,
                });
                return EventPropagation::Stop;
            }
            self.do_ensure_visible(rect);
            let visible_rect = Rect::from_origin_size(self.end().to_point(), view.size());
            return if visible_rect.contains_rect(rect) {
                EventPropagation::Stop
            } else {
                EventPropagation::Continue
            };
        }
        // Handle events targeted at our visual IDs (handles and tracks)
        if cx.phase == Phase::Target {
            let (id, end) = (self.id, self.end());
            let handle = if cx.target == self.v_handle.element_id {
                Some(&mut self.v_handle)
            } else if cx.target == self.h_handle.element_id {
                Some(&mut self.h_handle)
            } else {
                None
            };
            if let Some(result) = handle.map(|handle| handle.event(cx, id, end)) {
                if matches!(cx.event, Event::Pointer(PointerEvent::Down(_))) {
                    self.glide = None;
                }
                if let Some(new_offset) = result.new_offset
                    && self.jump_to(new_offset)
                {
                    cx.window_state.request_paint(self.id);
                }
                return result.propagation;
            }
            let track = if cx.target == self.v_track.element_id {
                Some(&mut self.v_track)
            } else if cx.target == self.h_track.element_id {
                Some(&mut self.h_track)
            } else {
                None
            };
            if let Some(result) = track.map(|track| track.event(cx, id, end)) {
                if let Some(new_offset) = result.new_offset {
                    self.glide_to(new_offset);
                    cx.window_state.request_paint(self.id);
                }
                return result.propagation;
            }
        }

        // Handle scroll wheel events in bubble phase
        if let Event::PointerWheel(wheel) = &cx.event {
            let lets_out = self.scroll_style.propagate_pointer_wheel();
            if !cx.window_state.gestures.is_open_to(self.id) {
                return if lets_out {
                    EventPropagation::Continue
                } else {
                    EventPropagation::Stop
                };
            }
            let size = self.id.local_rect().size();
            let delta = wheel.scroll_delta(None, Some(size));
            let delta = if self.scroll_style.vertical_scroll_as_horizontal()
                && delta.x == 0.0
                && delta.y != 0.0
            {
                Vec2::new(delta.y, delta.x)
            } else {
                delta
            };

            let in_pixels = matches!(wheel.delta, ScrollDelta::PixelDelta(_));
            let by_fingers = matches!(
                wheel.source,
                ScrollSource::Touchpad | ScrollSource::Momentum
            );
            let moved = if by_fingers {
                self.glide.is_some() | self.jump_to(self.scroll_offset + delta)
            } else {
                let end = self.end();
                let glides = wheel.source == ScrollSource::Wheel && !in_pixels;
                if !glides || cx.window_state.wheel_jumps {
                    self.jump_to(end + delta);
                } else {
                    self.glide_to(end + delta);
                }
                self.end() != end
            };

            if moved {
                cx.window_state.request_paint(self.id);
            }
            if delta != Vec2::ZERO && (moved || !lets_out) {
                cx.window_state.gestures.hold(self.id, moved);
            }

            return if lets_out && !moved {
                EventPropagation::Continue
            } else {
                EventPropagation::Stop
            };
        }

        EventPropagation::Continue
    }

    fn paint(&mut self, cx: &mut crate::context::PaintCx) {
        // The range or the scale can have changed since the last layout. This is cheap.
        self.scale = cx.window_state.effective_scale();
        self.stay_in_range();

        // Check which visual node we're painting
        // Scroll view creates multiple visual IDs for scrollbars/tracks
        if cx.target_id == self.id.element_id() {
            // Main scroll container - children painted automatically by traversal
        } else if cx.target_id == self.v_handle.element_id {
            // Painting vertical scrollbar handle
            if self.bars_painted() {
                self.v_handle.paint(cx);
            }
        } else if cx.target_id == self.h_handle.element_id {
            // Painting horizontal scrollbar handle
            if self.bars_painted() {
                self.h_handle.paint(cx);
            }
        } else if cx.target_id == self.v_track.element_id {
            // Painting vertical scrollbar track
            if self.bars_painted() {
                self.v_track.paint(cx);
            }
        } else if cx.target_id == self.h_track.element_id {
            // Painting horizontal scrollbar track
            if self.bars_painted() {
                self.h_track.paint(cx);
            }
        }
    }
}
/// Represents a custom style for a `Scroll`.
#[derive(Default, Debug, Clone)]
pub struct ScrollCustomStyle(Style);
impl From<ScrollCustomStyle> for Style {
    fn from(value: ScrollCustomStyle) -> Self {
        value.0
    }
}
impl From<Style> for ScrollCustomStyle {
    fn from(value: Style) -> Self {
        Self(value)
    }
}
impl CustomStyle for ScrollCustomStyle {
    type StyleClass = ScrollClass;
}

impl CustomStylable<ScrollCustomStyle> for Scroll {
    type DV = Self;
}

impl ScrollCustomStyle {
    /// Creates a new `ScrollCustomStyle`.
    pub fn new() -> Self {
        Self(Style::new())
    }

    /// Configures the scroll view to allow the viewport to be smaller than the inner content,
    /// while still taking up the full available space in its container.
    ///
    /// Use this when you need a scroll view that can shrink its viewport size to fit within
    /// the container, ensuring the content remains scrollable even if the inner content is
    /// greater than the parent size.
    ///
    /// Internally this does a `s.min_size(0., 0.).size_full()`.
    pub fn shrink_to_fit(mut self) -> Self {
        self = Self(
            self.0
                .min_size(0., 0.)
                .size_full()
                .flex_grow(1.0)
                .flex_basis(0.),
        );
        self
    }

    /// Sets the background color for the handle.
    pub fn handle_background(mut self, color: impl Into<Brush>) -> Self {
        self = Self(
            self.0
                .class(ScrollHandleClass, |s| s.background(color.into())),
        );
        self
    }

    /// Sets the border radius for the handle.
    pub fn handle_border_radius(mut self, border_radius: impl Into<Length>) -> Self {
        self = Self(
            self.0
                .class(ScrollHandleClass, |s| s.border_radius(border_radius)),
        );
        self
    }

    /// Sets the border color for the handle.
    pub fn handle_border_color(mut self, border_color: impl Into<Brush>) -> Self {
        self = Self(
            self.0
                .class(ScrollHandleClass, |s| s.border_color(border_color)),
        );
        self
    }

    /// Sets the border thickness for the handle.
    pub fn handle_border(mut self, border: impl Into<Pt>) -> Self {
        self = Self(self.0.class(ScrollHandleClass, |s| s.set(Border, border)));
        self
    }

    /// Sets whether the handle should have rounded corners.
    pub fn handle_rounded(mut self, rounded: impl Into<bool>) -> Self {
        self = Self(self.0.class(ScrollHandleClass, |s| s.set(Rounded, rounded)));
        self
    }

    /// Sets the background color for the track.
    pub fn track_background(mut self, color: impl Into<Brush>) -> Self {
        self = Self(
            self.0
                .class(ScrollTrackClass, |s| s.background(color.into())),
        );
        self
    }

    /// Sets the border radius for the track.
    pub fn track_border_radius(mut self, border_radius: impl Into<Length>) -> Self {
        self = Self(
            self.0
                .class(ScrollTrackClass, |s| s.border_radius(border_radius)),
        );
        self
    }

    /// Sets the border color for the track.
    pub fn track_border_color(mut self, border_color: impl Into<Brush>) -> Self {
        self = Self(
            self.0
                .class(ScrollTrackClass, |s| s.border_color(border_color)),
        );
        self
    }

    /// Sets the border thickness for the track.
    pub fn track_border(mut self, border: impl Into<Pt>) -> Self {
        self = Self(self.0.class(ScrollTrackClass, |s| s.set(Border, border)));
        self
    }

    /// Sets whether the track should have rounded corners.
    pub fn track_rounded(mut self, rounded: impl Into<bool>) -> Self {
        self = Self(self.0.class(ScrollTrackClass, |s| s.set(Rounded, rounded)));
        self
    }

    /// Moves the vertical bar, track and handle, in from the right edge.
    pub fn vertical_bar_inset(mut self, inset: impl Into<Pt>) -> Self {
        self = Self(self.0.set(VerticalInset, inset));
        self
    }

    /// Moves the horizontal bar, track and handle, up from the bottom edge.
    pub fn horizontal_bar_inset(mut self, inset: impl Into<Pt>) -> Self {
        self = Self(self.0.set(HorizontalInset, inset));
        self
    }

    /// Moves the vertical bar in from the right edge.
    #[doc(hidden)]
    #[deprecated(
        since = "0.3.0",
        note = "use `vertical_bar_inset`, which moves the whole bar"
    )]
    pub fn vertical_track_inset(self, inset: impl Into<Pt>) -> Self {
        self.vertical_bar_inset(inset)
    }

    /// Moves the horizontal bar up from the bottom edge.
    #[doc(hidden)]
    #[deprecated(
        since = "0.3.0",
        note = "use `horizontal_bar_inset`, which moves the whole bar"
    )]
    pub fn horizontal_track_inset(self, inset: impl Into<Pt>) -> Self {
        self.horizontal_bar_inset(inset)
    }

    /// Controls the visibility of the scroll bars.
    pub fn hide_bars(mut self, hide: impl Into<bool>) -> Self {
        self = Self(self.0.set(HideBars, hide));
        self
    }

    /// Sets whether the pointer wheel events should be propagated.
    pub fn propagate_pointer_wheel(mut self, propagate: impl Into<bool>) -> Self {
        self = Self(self.0.set(PropagatePointerWheel, propagate));
        self
    }

    /// Sets whether a mouse wheel, or a press beside a bar's handle, moves the content over several
    /// frames, as it does unless this is `false`. Then the content jumps. Otherwise it rests at most
    /// 200 ms after the last notch, sooner after a fast turn, as in Chrome.
    ///
    /// For all of an app, set it on [`ScrollClass`] in the app's theme or its root view:
    ///
    /// ```rust
    /// # use floem::prelude::*;
    /// # use floem::views::scroll::{ScrollClass, ScrollCustomStyle};
    /// Stack::new().style(|s| {
    ///     s.class(ScrollClass, |s| {
    ///         s.apply_custom(ScrollCustomStyle::new().smooth_wheel(false))
    ///     })
    /// });
    /// ```
    pub fn smooth_wheel(mut self, smooth: impl Into<bool>) -> Self {
        self = Self(self.0.set(SmoothWheel, smooth));
        self
    }

    /// Sets whether vertical scrolling should be interpreted as horizontal scrolling.
    pub fn vertical_scroll_as_horizontal(mut self, vert_as_horiz: impl Into<bool>) -> Self {
        self = Self(self.0.set(VerticalScrollAsHorizontal, vert_as_horiz));
        self
    }

    /// Controls whether scroll bars are shown when not scrolling. When false, bars are only shown during scroll interactions.
    pub fn show_bars_when_idle(mut self, show: impl Into<bool>) -> Self {
        self = Self(self.0.set(ShowBarsWhenIdle, show));
        self
    }
}

/// A trait that adds a `scroll` method to any type that implements `IntoView`. Use [`Scroll::new`].
#[doc(hidden)]
pub trait ScrollExt {
    /// Wrap the view in a scroll view.
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `Scroll::new(..)`")]
    fn scroll(self) -> Scroll;
}

impl<T: IntoView + 'static> ScrollExt for T {
    fn scroll(self) -> Scroll {
        Scroll::new(self)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use dpi::PhysicalPosition;
    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
    use peniko::kurbo::{Point, Rect, Size};

    use super::{
        HorizontalInset, Scroll, ScrollChanged, ScrollCustomStyle, Style, VerticalInset,
        scrolled_size,
    };
    use crate::event::{ScrollDelta, ScrollPhase, ScrollSource, listener};
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::platform::Duration;
    use crate::view::ParentView;
    use crate::view::{View, ViewId};
    use crate::views::{Checkbox, Decorators, Empty, Stack, Svg, img_dynamic};
    use crate::{AnyView, ElementId, IntoView};

    /// A 100x100 scroll view's id and its bars' element ids.
    struct Bars {
        scroll: ViewId,
        v_track: ElementId,
        v_handle: ElementId,
        h_track: ElementId,
        h_handle: ElementId,
    }

    impl Bars {
        fn of(scroll: &Scroll) -> Self {
            Self {
                scroll: scroll.id(),
                v_track: scroll.v_track.element_id,
                v_handle: scroll.v_handle.element_id,
                h_track: scroll.h_track.element_id,
                h_handle: scroll.h_handle.element_id,
            }
        }

        fn rect(&self, bar: ElementId) -> Rect {
            self.scroll
                .box_tree()
                .borrow()
                .local_bounds(bar.0)
                .expect("the bar is in the box tree")
        }
    }

    /// A 100x100 scroll view over content that overflows both ways, styled by `style`.
    fn scroll_over(
        style: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
    ) -> (HeadlessHarness, Bars) {
        let root = TestRoot::new();
        let content = Empty::new().style(|s| s.min_size(400.0, 400.0));
        let scroll = Scroll::new(content).style(move |s| style(s.size(100.0, 100.0)));
        let bars = Bars::of(&scroll);
        let harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
        (harness, bars)
    }

    /// Each would otherwise be told of before the next, by a whole update.
    #[test]
    fn turns_of_the_wheel_that_come_at_once_take_one_update() {
        let told = Rc::new(Cell::new(0));
        let mut harness = HeadlessHarness::open(
            |_| {
                let told = told.clone();
                Scroll::new(Empty::new().style(|s| s.size(50.0, 1000.0).flex_shrink(0.0)))
                    .on_event_cont(ScrollChanged::listener(), move |_, _| {
                        told.set(told.get() + 1)
                    })
                    .style(|s| s.size(50.0, 90.0))
            },
            (100.0, 100.0),
        );
        harness.settle().unwrap();
        told.set(0);
        harness.queue_events(true);
        for turn in 0..10 {
            // The harness has the mouse move before each.
            harness.scroll(25.0 + f64::from(turn), 50.0, 0.0, -5.0);
        }
        harness.queue_events(false);
        harness.settle().unwrap();
        assert_eq!(told.get(), 1);
    }

    #[test]
    fn the_vertical_handle_is_drawn_at_its_rect() {
        use crate::paint::PaintEntry;
        use peniko::kurbo::Shape;
        let (mut harness, bars) = scroll_over(|s| s.scrollbar_width(8.0));
        harness.rebuild();
        let record = harness.paint_record();
        let fills: Vec<Rect> = record
            .draws_of(bars.scroll)
            .filter_map(|draw| match draw {
                PaintEntry::Fill { path, .. } => Some(path.bounding_box()),
                _ => None,
            })
            .collect();
        let handle = bars.rect(bars.v_handle);
        assert!(
            fills.iter().any(|fill| {
                let off = (fill.origin() - handle.origin()).hypot();
                let grown = (fill.size() - handle.size()).to_vec2().hypot();
                off < 0.01 && grown < 0.01
            }),
            "no fill at the handle's {handle:?}: {fills:?}"
        );
    }

    #[test]
    fn a_bar_is_as_thick_as_the_scrollbar_width_at_its_edge_moved_in_by_its_inset() {
        for width in [0.0, 8.0, 20.0] {
            let (_harness, bars) = scroll_over(move |s| {
                s.scrollbar_width(width)
                    .set(VerticalInset, 3.0)
                    .set(HorizontalInset, 2.0)
            });
            for (name, bar) in [("track", bars.v_track), ("handle", bars.v_handle)] {
                let rect = bars.rect(bar);
                assert_eq!(
                    (rect.x0, rect.x1),
                    (100.0 - 3.0 - width, 100.0 - 3.0),
                    "vertical {name} with scrollbar_width({width})"
                );
            }
            for (name, bar) in [("track", bars.h_track), ("handle", bars.h_handle)] {
                let rect = bars.rect(bar);
                assert_eq!(
                    (rect.y0, rect.y1),
                    (100.0 - 2.0 - width, 100.0 - 2.0),
                    "horizontal {name} with scrollbar_width({width})"
                );
            }
        }
    }

    #[test]
    fn a_handle_is_as_long_as_the_visible_share_of_its_track() {
        let (_harness, bars) = scroll_over(|s| s.scrollbar_width(8.0));
        // 100 of 400 visible on a 100 px track.
        assert_eq!(bars.rect(bars.v_handle).height(), 25.0, "vertical handle");
    }

    #[test]
    fn the_horizontal_bar_runs_to_the_corner_when_the_content_fits_vertically() {
        let root = TestRoot::new();
        // At the edge of the 1 px a scroll allows before it shows a vertical bar.
        let content = Empty::new().style(|s| s.min_width(400.0).height(101.0));
        let scroll = Scroll::new(content).style(|s| {
            s.size(100.0, 100.0)
                .scrollbar_width(8.0)
                .set(VerticalInset, 3.0)
                .set(HorizontalInset, 2.0)
        });
        let bars = Bars::of(&scroll);
        let _harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
        assert_eq!(bars.rect(bars.h_track).x1, 100.0, "horizontal track end");
    }

    #[test]
    fn the_bars_of_a_scroll_view_with_a_border_are_inside_the_border() {
        let (mut harness, bars) = scroll_over(|s| {
            s.border_left(1.0)
                .border_top(2.0)
                .border_right(3.0)
                .border_bottom(4.0)
                .padding(5.0)
                .scrollbar_width(8.0)
        });
        let track = Rect::new(89.0, 2.0, 97.0, 96.0);
        assert_eq!(bars.rect(bars.v_track), track, "vertical track");
        let track = Rect::new(1.0, 88.0, 89.0, 96.0);
        assert_eq!(bars.rect(bars.h_track), track, "horizontal track");
        assert_eq!(bars.rect(bars.v_handle).y0, 2.0, "vertical handle at rest");
        assert_eq!(
            bars.rect(bars.h_handle).x0,
            1.0,
            "horizontal handle at rest"
        );

        // The handle's middle goes to a press on the track.
        for at in [60.0, 40.0] {
            harness.click(93.0, at);
            harness.rebuild();
            let handle = bars.rect(bars.v_handle).center().y;
            assert!((handle - at).abs() <= 1.0, "{handle}, not {at}");
        }
        harness.scroll_down(50.0, 50.0, 1000.0);
        harness.rebuild();
        assert_eq!(
            bars.rect(bars.v_handle).y1,
            96.0,
            "vertical handle at the end"
        );
    }

    #[test]
    fn a_live_inset_change_moves_the_bar_on_the_next_frame() {
        let inset = RwSignal::new(0.0);
        let (mut harness, bars) = scroll_over(move |s| s.set(VerticalInset, inset.get()));
        assert_eq!(bars.rect(bars.v_track).x1, 100.0);

        inset.set(6.0);
        harness.rebuild();

        assert_eq!(
            bars.rect(bars.v_track).x1,
            94.0,
            "the vertical track after its inset went from 0 to 6"
        );
        assert_eq!(
            bars.rect(bars.v_handle).x1,
            94.0,
            "the vertical handle after its inset went from 0 to 6"
        );
    }

    #[test]
    fn a_live_scrollbar_width_change_changes_the_bar_thickness_on_the_next_frame() {
        let width = RwSignal::new(8.0);
        let (mut harness, bars) = scroll_over(move |s| s.scrollbar_width(width.get()));
        assert_eq!(bars.rect(bars.v_track).width(), 8.0);

        width.set(14.0);
        harness.rebuild();

        assert_eq!(
            bars.rect(bars.v_track).width(),
            14.0,
            "the vertical track after the width went from 8 to 14"
        );
        assert_eq!(
            bars.rect(bars.h_handle).height(),
            14.0,
            "the horizontal handle after the width went from 8 to 14"
        );
    }

    #[test]
    fn the_horizontal_bar_ends_short_of_the_vertical_bar_when_both_are_present() {
        let (mut harness, bars) = scroll_over(|s| {
            s.scrollbar_width(8.0)
                .set(VerticalInset, 3.0)
                .set(HorizontalInset, 2.0)
        });
        harness.scroll_right(50.0, 50.0, 10_000.0);
        harness.rebuild();

        // The vertical bar's thickness plus both insets, as at 31fa8f4.
        let end = 100.0 - (8.0 + 3.0 + 2.0);
        assert_eq!(bars.rect(bars.h_track).x1, end, "horizontal track end");
        assert_eq!(
            bars.rect(bars.h_handle).x1,
            end,
            "horizontal handle at the end of its travel"
        );
    }

    #[test]
    fn right_padding_of_the_bar_thickness_and_inset_keeps_fitting_content_clear_of_the_bar() {
        let root = TestRoot::new();
        let child = Empty::new().style(|s| s.width_full().height(400.0));
        let child_id = child.id();
        let scroll = Scroll::new(child).style(|s| {
            s.size(100.0, 100.0)
                .scrollbar_width(8.0)
                .set(VerticalInset, 3.0)
                .padding_right(11.0)
        });
        let bars = Bars::of(&scroll);
        let _harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);

        let child_right = child_id.layout_rect_in_parent().x1;
        let bar_left = bars.rect(bars.v_track).x0;
        assert!(
            child_right <= bar_left,
            "the child ends at {child_right}, the vertical bar starts at {bar_left}"
        );
    }

    #[test]
    fn bottom_padding_of_the_bar_thickness_and_inset_keeps_fitting_content_clear_of_the_bar() {
        let root = TestRoot::new();
        let child = Empty::new().style(|s| s.min_width(400.0).height_full());
        let child_id = child.id();
        let scroll = Scroll::new(child).style(|s| {
            s.size(100.0, 100.0)
                .scrollbar_width(8.0)
                .set(HorizontalInset, 3.0)
                .padding_bottom(11.0)
        });
        let bars = Bars::of(&scroll);
        let _harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);

        let child_bottom = child_id.layout_rect_in_parent().y1;
        let bar_top = bars.rect(bars.h_track).y0;
        assert!(
            child_bottom <= bar_top,
            "the child ends at {child_bottom}, the horizontal bar starts at {bar_top}"
        );
    }

    #[test]
    fn content_scrolling_sideways_passes_under_the_vertical_bar_and_clears_it_at_the_end() {
        let root = TestRoot::new();
        let child = Empty::new().style(|s| s.min_size(400.0, 400.0));
        let child_id = child.id();
        let scroll = Scroll::new(child).style(|s| {
            s.size(100.0, 100.0)
                .scrollbar_width(8.0)
                .set(VerticalInset, 3.0)
                .padding_right(11.0)
        });
        let bars = Bars::of(&scroll);
        let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
        let bar_left = bars.rect(bars.v_track).x0;
        let child_right =
            || child_id.layout_rect_in_parent().x1 - bars.scroll.child_translation().x;

        harness.scroll_right(50.0, 50.0, 50.0);
        harness.rebuild();
        assert!(
            child_right() > bar_left,
            "part way, the child ends at {} under the bar starting at {bar_left}",
            child_right()
        );

        harness.scroll_right(50.0, 50.0, 10_000.0);
        harness.rebuild();
        assert!(
            child_right() <= bar_left,
            "at the end, the child ends at {}, the bar starts at {bar_left}",
            child_right()
        );
    }

    #[test]
    #[allow(deprecated)]
    fn the_deprecated_track_inset_setters_set_the_bar_insets() {
        let new = crate::style::Style::from(
            ScrollCustomStyle::new()
                .vertical_bar_inset(5.0)
                .horizontal_bar_inset(7.0),
        );
        let old = crate::style::Style::from(
            ScrollCustomStyle::new()
                .vertical_track_inset(5.0)
                .horizontal_track_inset(7.0),
        );
        for (name, style) in [("new", &new), ("deprecated", &old)] {
            assert_eq!(style.get(VerticalInset).0, 5.0, "{name} vertical inset");
            assert_eq!(style.get(HorizontalInset).0, 7.0, "{name} horizontal inset");
        }
    }

    /// A 100x100 scroll view at the window's top left over `child`, laid out.
    fn scroll_of(
        root: TestRoot,
        child: impl crate::IntoView,
        scroll_style: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
        configure: impl FnOnce(Scroll) -> Scroll,
    ) -> (HeadlessHarness, Bars) {
        let scroll = configure(
            Scroll::new(child)
                .style(move |s| scroll_style(s.size(100.0, 100.0).scrollbar_width(8.0))),
        );
        let bars = Bars::of(&scroll);
        let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
        harness.rebuild();
        (harness, bars)
    }

    /// Scrolls as far down and right as the wheel goes and returns the offset reached.
    fn scroll_to_the_end(harness: &mut HeadlessHarness, bars: &Bars) -> peniko::kurbo::Vec2 {
        harness.scroll_down(50.0, 50.0, 10_000.0);
        harness.scroll_right(50.0, 50.0, 10_000.0);
        harness.rebuild();
        bars.scroll.child_translation()
    }

    /// A 100 x 200 child holding a 100 x 50 box styled by `boxed` at top 500, and the box's id.
    fn tall_child_with_a_box(
        child: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
        boxed: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
    ) -> (impl crate::IntoView, ViewId) {
        let placed = Empty::new()
            .style(move |s| boxed(s.inset_left(0.0).inset_top(500.0).size(100.0, 50.0)));
        let placed_id = placed.id();
        let child = Stack::new()
            .children((placed,))
            .style(move |s| child(s.size(100.0, 200.0)));
        (child, placed_id)
    }

    #[test]
    fn an_absolute_box_past_the_child_extends_the_scroll_range_to_reach_it() {
        let root = TestRoot::new();
        let (child, placed) = tall_child_with_a_box(|s| s, |s| s.absolute());
        let (mut harness, bars) = scroll_of(root, child, |s| s, |s| s);
        let end = scroll_to_the_end(&mut harness, &bars);
        assert_eq!(end.y, 450.0, "the scroll reaches the box's bottom at 550");
        let shown = placed.visual_rect();
        assert_eq!(
            shown.height(),
            50.0,
            "at the end the whole box is shown: {shown:?}"
        );
    }

    #[test]
    fn a_fixed_box_past_the_child_leaves_the_scroll_range_at_the_child() {
        let root = TestRoot::new();
        let (child, _) = tall_child_with_a_box(|s| s, |s| s.fixed());
        let (mut harness, bars) = scroll_of(root, child, |s| s, |s| s);
        assert_eq!(scroll_to_the_end(&mut harness, &bars).y, 100.0);
    }

    #[test]
    fn an_absolute_box_placed_against_a_view_outside_the_scroll_leaves_the_range_at_the_child() {
        let root = TestRoot::new();
        let (child, _) = tall_child_with_a_box(
            |s| s.position(crate::style::Position::Static),
            |s| s.absolute(),
        );
        let scroll = Scroll::new(child).style(|s| {
            s.position(crate::style::Position::Static)
                .size(100.0, 100.0)
        });
        let bars = Bars::of(&scroll);
        let view = Stack::new()
            .children((scroll,))
            .style(|s| s.size(100.0, 100.0));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.rebuild();
        assert_eq!(scroll_to_the_end(&mut harness, &bars).y, 100.0);
    }

    #[test]
    fn in_flow_content_wider_than_the_child_extends_the_horizontal_range() {
        let root = TestRoot::new();
        let wide = Empty::new().style(|s| s.min_width(300.0).height(50.0));
        let child = Stack::new()
            .children((wide,))
            .style(|s| s.size(200.0, 100.0));
        let (mut harness, bars) = scroll_of(root, child, |s| s, |s| s);
        assert_eq!(
            scroll_to_the_end(&mut harness, &bars).x,
            200.0,
            "a 300-wide grandchild in a 100-wide viewport"
        );
    }

    #[test]
    fn a_childs_top_margin_adds_to_the_range_so_its_bottom_can_be_reached() {
        let root = TestRoot::new();
        let child = Empty::new().style(|s| s.size(100.0, 200.0).margin_top(20.0));
        let child_id = child.id();
        let (mut harness, bars) = scroll_of(root, child, |s| s, |s| s);
        assert_eq!(scroll_to_the_end(&mut harness, &bars).y, 120.0);
        let bottom = child_id.visual_rect_no_clip().y1;
        assert!(
            bottom <= 100.0,
            "at the end the child ends at {bottom}, inside the viewport"
        );
    }

    #[test]
    fn the_vertical_handle_follows_the_extended_range() {
        let root = TestRoot::new();
        let (child, _) = tall_child_with_a_box(|s| s, |s| s.absolute());
        let (mut harness, bars) = scroll_of(root, child, |s| s, |s| s);
        let handle = bars.rect(bars.v_handle);
        let track = bars.rect(bars.v_track);
        assert_eq!(
            handle.height(),
            (100.0_f64 * 100.0 / 550.0).ceil(),
            "the handle shows 100 of 550"
        );
        scroll_to_the_end(&mut harness, &bars);
        let handle = bars.rect(bars.v_handle);
        assert_eq!(
            handle.y1, track.y1,
            "at the end the handle reaches the track's end"
        );
    }

    #[test]
    fn scroll_to_and_scroll_to_percent_reach_into_the_extended_range() {
        let root = TestRoot::new();
        let (child, _) = tall_child_with_a_box(|s| s, |s| s.absolute());
        let (harness, bars) = scroll_of(
            root,
            child,
            |s| s,
            |s| s.scroll_to(|| Some(peniko::kurbo::Point::new(0.0, 400.0))),
        );
        assert_eq!(bars.scroll.child_translation().y, 400.0, "scroll_to");
        drop(harness);

        let root = TestRoot::new();
        let (child, _) = tall_child_with_a_box(|s| s, |s| s.absolute());
        let (_harness, bars) = scroll_of(root, child, |s| s, |s| s.scroll_to_percent(|| 50.0));
        assert_eq!(
            bars.scroll.child_translation().y,
            225.0,
            "scroll_to_percent(50), half of 450"
        );
    }

    #[test]
    fn an_axis_that_does_not_scroll_shows_no_bar_for_content_past_it() {
        let root = TestRoot::new();
        let wide = Empty::new().style(|s| s.min_width(300.0).height(50.0));
        let child = Stack::new()
            .children((wide,))
            .style(|s| s.size(100.0, 400.0));
        let (_harness, bars) = scroll_of(
            root,
            child,
            |s| s.overflow_x(taffy::Overflow::Hidden),
            |s| s,
        );
        let flags = |bar: ElementId| {
            bars.scroll
                .box_tree()
                .borrow()
                .flags(bar.0)
                .expect("the bar is in the box tree")
        };
        assert!(
            flags(bars.h_track).is_empty() && flags(bars.h_handle).is_empty(),
            "a horizontal bar shows on an axis with overflow hidden"
        );
        assert!(
            !flags(bars.v_handle).is_empty(),
            "the vertical bar still shows"
        );
    }

    /// A view that grows while it shows the end of its content shows the end in that update.
    #[test]
    fn a_scroll_view_that_grows_stays_within_its_content() {
        let height = RwSignal::new(50.0);
        let mut content = None;
        let mut harness = HeadlessHarness::open(
            |_| {
                let view = Empty::new().style(|s| s.size(50.0, 400.0).flex_shrink(0.0));
                content = Some(view.id());
                Scroll::new(view).style(move |s| s.size(50.0, height.get()))
            },
            (200.0, 200.0),
        );
        harness.scroll_down(10.0, 10.0, 1000.0);
        harness.settle().unwrap();
        let top = || content.unwrap().visual_rect_no_clip().y0;
        assert_eq!(top(), -350.0);
        height.set(100.0);
        harness.rebuild();
        assert_eq!(top(), -300.0);
    }

    /// A hidden view has no size, and its content none either.
    #[test]
    fn a_scroll_view_hidden_and_shown_again_is_where_it_was() {
        let hidden = RwSignal::new(false);
        let mut content = None;
        let mut harness = HeadlessHarness::open(
            |_| {
                let view = Empty::new().style(|s| s.size(50.0, 400.0).flex_shrink(0.0));
                content = Some(view.id());
                Stack::new()
                    .children(Scroll::new(view).style(|s| s.size(50.0, 50.0)))
                    .style(move |s| s.apply_if(hidden.get(), |s| s.hide()))
            },
            (200.0, 200.0),
        );
        harness.scroll_down(10.0, 10.0, 120.0);
        for hide in [true, false] {
            hidden.set(hide);
            harness.settle().unwrap();
        }
        assert_eq!(content.unwrap().visual_rect_no_clip().y0, -120.0);
    }

    // A wheel's glide.

    const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60);

    /// A 100x100 scroll view over content 10,000 high, what it told of its offset, and how many
    /// wheel events it let go on to the view outside.
    struct Wheeled {
        harness: HeadlessHarness,
        bars: Bars,
        told: Rc<RefCell<Vec<f64>>>,
        offset: Rc<Cell<f64>>,
        outside: Rc<Cell<usize>>,
    }

    impl Wheeled {
        fn new() -> Self {
            Self::with(|s| s, 10_000.0)
        }

        fn with(
            custom: impl Fn(ScrollCustomStyle) -> ScrollCustomStyle + 'static,
            height: f64,
        ) -> Self {
            Self::sized(custom, 100.0, height)
        }

        fn sized(
            custom: impl Fn(ScrollCustomStyle) -> ScrollCustomStyle + 'static,
            width: f64,
            height: f64,
        ) -> Self {
            let root = TestRoot::new();
            let told = Rc::new(RefCell::new(Vec::new()));
            let offset = Rc::new(Cell::new(0.0));
            let (tell, at) = (told.clone(), offset.clone());
            let content = Empty::new().style(move |s| s.size(width, height).flex_shrink(0.0));
            let scroll = Scroll::new(content)
                .style(|s| s.size(100.0, 100.0))
                .scroll_style(custom)
                .on_event_stop(ScrollChanged::listener(), move |_, change| {
                    tell.borrow_mut().push(change.offset.y);
                    at.set(change.offset.y);
                });
            let bars = Bars::of(&scroll);
            let outside = Rc::new(Cell::new(0));
            let count = outside.clone();
            let view = Stack::new()
                .children(scroll)
                .on_event_cont(listener::PointerWheel, move |_, _| {
                    count.set(count.get() + 1)
                });
            let harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
            told.borrow_mut().clear();
            Self {
                harness,
                bars,
                told,
                offset,
                outside,
            }
        }

        /// Returns whether the scroll view kept the event.
        fn wheel(&mut self, delta: ScrollDelta) -> bool {
            let before = self.outside.get();
            let (phase, source) = (ScrollPhase::Moved, ScrollSource::Wheel);
            self.harness.wheel(50.0, 50.0, delta, phase, source);
            self.outside.get() == before
        }

        /// Moves fingers on a touchpad so that they move the content down by `by`.
        fn touch(&mut self, by: f64) {
            let delta = ScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -by));
            let (phase, source) = (ScrollPhase::Moved, ScrollSource::Touchpad);
            self.harness.wheel(50.0, 50.0, delta, phase, source);
        }

        /// The offset in each frame of a glide that begins now, from the first, which comes at once.
        fn frames(&mut self, frame: Duration) -> Vec<f64> {
            let mut offsets = Vec::new();
            let mut next = Duration::from_nanos(1);
            loop {
                self.harness.advance_clock(next);
                offsets.push(self.offset());
                if !waits(&self.harness) {
                    return offsets;
                }
                next = frame;
            }
        }

        /// Turns the wheel so that it moves the content down by `by`.
        fn turn(&mut self, by: f64) -> bool {
            self.wheel(ScrollDelta::LineDelta(0.0, (-by / 40.0) as f32))
        }

        /// The offset it told of last.
        fn offset(&self) -> f64 {
            self.offset.get()
        }

        /// Moves the clock by the length of a frame and returns the offset. After a pause that is
        /// two frames, since the first comes at once.
        fn frame(&mut self) -> f64 {
            self.harness.advance_clock(FRAME);
            self.offset()
        }

        /// Moves the clock by `until` and returns what it told on the way.
        fn offsets(&mut self, until: Duration) -> Vec<f64> {
            self.told.borrow_mut().clear();
            self.harness.advance_clock(until);
            self.told.borrow().clone()
        }

        fn shown(&self) -> f64 {
            self.bars.scroll.child_translation().y
        }
    }

    /// How long a glide of `way` pixels of the screen takes in ms, as in Chrome's
    /// `EaseInOutSegmentDuration`.
    fn length(way: f64) -> f64 {
        match way {
            ..=120.0 => 200.0,
            480.0.. => 100.0,
            _ => 200.0 - (way - 120.0) / 3.6,
        }
    }

    /// Where a glide of `way` from rest is `ms` after it set out, at scale 1. The cubic that begins
    /// with three times its mean speed and ends at rest is `1 - (1 - u)^3`.
    fn on_the_way(way: f64, ms: f64) -> f64 {
        way * (1.0 - (1.0 - (ms / length(way)).min(1.0)).powi(3))
    }

    #[test]
    fn a_notch_glides_from_the_frame_it_comes_in_to_its_end() {
        for (scale, way, length) in [
            (1.0, 40.0, 200.0),
            (1.0, 120.0, 200.0),
            (2.0, 120.0, 166.667),
            (1.0, 300.0, 150.0),
            (2.0, 150.0, 150.0),
            (1.0, 480.0, 100.0),
            (2.0, 240.0, 100.0),
            (1.0, 9_000.0, 100.0),
        ] {
            let mut view = Wheeled::new();
            view.harness.set_scale(scale);
            let tenth = Duration::from_secs_f64(length / 1e4);
            view.harness.with_window(|window| {
                window.frame_clock = crate::window::frame_clock::FrameClock::new(tenth, false)
            });
            view.turn(way);
            assert!(view.offsets(Duration::ZERO).is_empty(), "the clock stands");
            // It sets out one frame before the first, which comes at the notch's own time.
            let offsets = view.frames(tenth);
            let case = format!("{way} at {scale}: {offsets:?}");
            assert_eq!(offsets.len(), 10, "{case}");
            for (tenth, offset) in (1..).zip(&offsets) {
                let left = (1.0 - f64::from(tenth) / 10.0).powi(3);
                let right = way - way * left;
                assert!((offset - right).abs() < 0.501, "{tenth}, {right}: {case}");
            }
            assert_eq!(offsets.last(), Some(&way), "{case}");
        }
    }

    /// The times after the last of `count` notches of `way`, `every` ms, until 10 pixels are left,
    /// and until the last frame.
    fn rests(way: f64, count: usize, every: u64) -> [f64; 2] {
        let mut view = Wheeled::with(|s| s, 100_000.0);
        view.turn(way);
        for _ in 1..count {
            view.harness.advance_clock(Duration::from_millis(every));
            view.turn(way);
        }
        let end = way * count as f64;
        let mut near = None;
        for ms in 0..400 {
            if end - view.offset() <= 10.0 {
                near.get_or_insert(f64::from(ms));
            }
            if ms > 0 && !waits(&view.harness) {
                assert_eq!(view.offset(), end);
                return [near.unwrap(), f64::from(ms)];
            }
            view.harness.advance_clock(Duration::from_millis(1));
        }
        panic!("it goes on and on");
    }

    #[test]
    fn the_content_rests_soon_after_the_last_notch_however_many_came_before() {
        // The notches, and the times until 10 pixels are left and until it rests, worked out by
        // themselves. A frame can come a little earlier or later against the notch.
        for (way, count, every, near, rest) in [
            (80.0, 1, 0, 83.0, 183.0),
            (80.0, 20, 80, 147.0, 197.0),
            (80.0, 20, 27, 120.0, 154.0),
            (240.0, 20, 80, 130.0, 163.0),
            (480.0, 20, 50, 83.0, 83.0),
        ] {
            let [is_near, rests] = rests(way, count, every);
            let case = format!("{count} of {way} every {every} ms: {is_near}, {rests}");
            assert!((is_near - near).abs() <= 17.0, "{case}");
            assert!((rests - rest).abs() <= 17.0, "{case}");
            assert!(rests <= if way < 480.0 { 217.0 } else { 117.0 }, "{case}");
        }
    }

    /// What is on its way before a test's own notches.
    #[derive(Clone, Copy, Debug)]
    enum Before {
        Rest,
        /// A way from rest, which goes on the same if it is begun again at any time.
        Down,
        /// One that began while the last went slowly, and does not.
        DownAgain,
        /// The other axis.
        Across,
    }

    #[test]
    fn notches_between_two_frames_are_one_of_their_sum() {
        for before in [
            Before::Rest,
            Before::Down,
            Before::DownAgain,
            Before::Across,
        ] {
            for notches in [
                &[40.0, 40.0][..],
                &[120.0, -40.0],
                &[-40.0, 120.0],
                &[-400.0, 440.0],
                &[40.0, 40.0, 200.0],
                &[90.0, -90.0],
            ] {
                let [apart, at_once] = [false, true].map(|at_once| {
                    let mut view = Wheeled::sized(|s| s, 1000.0, 10_000.0);
                    view.harness.scroll_down(50.0, 50.0, 500.0);
                    match before {
                        Before::Rest => {}
                        Before::Down => _ = view.turn(300.0),
                        Before::DownAgain => {
                            view.turn(40.0);
                            view.harness.advance_clock(FRAME * 9);
                            view.turn(150.0);
                        }
                        Before::Across => {
                            view.wheel(ScrollDelta::LineDelta(-3.0, 0.0));
                        }
                    }
                    view.frame();
                    let sum = notches.iter().sum::<f64>();
                    match at_once {
                        true if sum == 0.0 => {}
                        true => _ = view.turn(sum),
                        false => notches.iter().for_each(|notch| _ = view.turn(*notch)),
                    }
                    (0..15).map(|_| view.frame()).collect::<Vec<_>>()
                });
                assert_eq!(apart, at_once, "{notches:?} after {before:?}");
            }
        }
    }

    #[test]
    fn a_notch_takes_the_content_on_at_the_speed_it_has() {
        // 3 times the mean speed of a way from rest, or against the one it goes; else its own
        // speed, but at least twice the mean, and in a shorter time where it is too fast for it.
        for (speed, to, begins, time) in [
            (0.0, 100.0, 1500.0, 0.2),
            (-700.0, 100.0, 1500.0, 0.2),
            (700.0, -100.0, -1500.0, 0.2),
            (400.0, 100.0, 1000.0, 0.2),
            (1200.0, 100.0, 1200.0, 0.2),
            (-1200.0, -100.0, -1200.0, 0.2),
            (3000.0, 100.0, 3000.0, 0.1),
        ] {
            let way = super::Way::new(0.0, to, speed, 0.2);
            let case = format!("{speed} to {to}: {way:?}");
            assert!((way.speed - begins).abs() < 1e-9, "{case}");
            assert!((way.time - time).abs() < 1e-9, "{case}");
            assert!((way.speed_after(0.0) - begins).abs() < 1e-9, "{case}");
            let between = |gone| (way.place(gone + 1e-6) - way.place(gone - 1e-6)) / 2e-6;
            for part in 1..9 {
                let gone = time * f64::from(part) / 10.0;
                assert!(
                    (way.speed_after(gone) - between(gone)).abs() < 1e-3,
                    "{case}"
                );
            }
            assert_eq!((way.place(time), way.speed_after(time)), (to, 0.0));
        }
    }

    #[test]
    fn a_glide_on_one_axis_leaves_the_other_as_it_was() {
        let ways = |across: bool| {
            let root = TestRoot::new();
            let content = Empty::new().style(|s| s.size(5000.0, 5000.0).flex_shrink(0.0));
            let scroll = Scroll::new(content).style(|s| s.size(100.0, 100.0));
            let id = scroll.id();
            let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
            let turn = |harness: &mut HeadlessHarness, x: f32, y: f32| {
                let delta = ScrollDelta::LineDelta(-x, -y);
                let (phase, source) = (ScrollPhase::Moved, ScrollSource::Wheel);
                harness.wheel(50.0, 50.0, delta, phase, source);
            };
            // The second begins while the first goes slowly.
            turn(&mut harness, 0.0, 1.0);
            harness.advance_clock(FRAME * 9);
            turn(&mut harness, 0.0, 2.0);
            let mut offsets = Vec::new();
            for frame in 0..25 {
                if across && frame == 8 {
                    turn(&mut harness, 3.0, 0.0);
                }
                harness.advance_clock(FRAME);
                offsets.push(id.child_translation());
            }
            offsets
        };
        let (alone, both) = (ways(false), ways(true));
        let down =
            |offsets: &[peniko::kurbo::Vec2]| offsets.iter().map(|at| at.y).collect::<Vec<_>>();
        assert_eq!(down(&alone), down(&both));
        assert!(alone[7].y < 120.0, "down is on its way still");
        // From the last frame on it takes the 200 ms of 120 pixels, though little is left down.
        for (frame, at) in (1..).zip(&both[8..]) {
            let right = on_the_way(120.0, f64::from(frame) * 1000.0 / 60.0);
            assert!((at.x - right).abs() < 0.501, "{frame}: {} {right}", at.x);
        }
    }

    #[test]
    fn content_whose_length_goes_on_changing_does_not_keep_a_glide_going() {
        let height = RwSignal::new(260.0);
        let root = TestRoot::new();
        let content = Empty::new().style(move |s| s.size(100.0, height.get()).flex_shrink(0.0));
        let scroll = Scroll::new(content).style(|s| s.size(100.0, 100.0));
        let id = scroll.id();
        let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
        let turn = |harness: &mut HeadlessHarness, lines: f32| {
            let delta = ScrollDelta::LineDelta(0.0, -lines);
            let (phase, source) = (ScrollPhase::Moved, ScrollSource::Wheel);
            harness.wheel(50.0, 50.0, delta, phase, source);
        };
        turn(&mut harness, 1.0);
        harness.advance_clock(FRAME * 9);
        turn(&mut harness, 3.0);
        let mut offsets = Vec::new();
        // 200 ms are 12 frames, and the first comes at once.
        for frame in 1..=11 {
            height.set(260.0 - f64::from(frame));
            harness.advance_clock(FRAME);
            offsets.push(id.child_translation().y);
        }
        assert!(offsets[5] < 154.0, "it is on its way: {offsets:?}");
        harness.advance_clock(FRAME);
        assert!(!waits(&harness), "it is over");
        assert_eq!(id.child_translation().y, 149.0, "the end of the content");
    }

    #[test]
    fn a_glide_that_is_over_asks_for_no_frame() {
        let mut view = Wheeled::new();
        view.turn(60.0);
        view.harness.advance_clock(Duration::from_secs(1));
        view.harness.counts();
        view.told.borrow_mut().clear();
        view.harness.advance_clock(Duration::from_secs(1));
        let counts = view.harness.counts();
        assert_eq!((counts.restyles, counts.layouts, counts.paints), (0, 0, 0));
        assert!(!waits(&view.harness));
        assert_eq!(*view.told.borrow(), [0.0; 0]);
        // The next one sets out anew.
        view.turn(100.0);
        let first = view.offsets(Duration::from_nanos(1));
        assert_eq!(first.len(), 1);
        assert!((first[0] - 60.0 - on_the_way(100.0, 1000.0 / 60.0)).abs() < 0.501);
    }

    #[test]
    fn notches_at_any_times_end_on_their_sum_and_never_turn_or_pass_it() {
        // A small generator, so that a failure comes again.
        let mut seed = 7_u64;
        let mut any = move |below: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % below
        };
        for list in 0..60 {
            let one_way = list % 2 == 0;
            let mut view = Wheeled::with(|s| s, 1100.0);
            let (mut end, mut last) = (0.0_f64, 0.0);
            for _ in 0..=any(12) {
                let way = if one_way || any(2) == 0 { 1.0 } else { -1.0 };
                let notch = way * 20.0 * (1 + any(12)) as f64;
                let before = end;
                end = (end + notch).clamp(0.0, 1000.0);
                assert_eq!(view.turn(notch), end != before, "whether it moved");
                let pause = Duration::from_micros(any(400_000));
                for offset in view.offsets(pause) {
                    // Never past its end, and never away from it.
                    let (left, was_left) = (end - offset, end - last);
                    assert!(
                        left * was_left >= 0.0,
                        "{list}: past {end}: {last}, {offset}"
                    );
                    assert!(
                        left.abs() < was_left.abs(),
                        "{list}: from {last} to {offset}"
                    );
                    last = offset;
                }
            }
            view.harness.advance_clock(Duration::from_secs(1));
            assert_eq!((view.offset(), view.shown()), (end, end), "{list}");
        }
    }

    #[test]
    fn the_way_is_the_same_at_60_and_at_144_frames_a_second() {
        // The times are counted from a frame before the first, so each starts by its own frame.
        for rate in [60.0, 144.0] {
            let mut view = Wheeled::with(|s| s, 20_000.0);
            let frame = Duration::from_secs_f64(1.0 / rate);
            view.harness.with_window(|window| {
                window.frame_clock = crate::window::frame_clock::FrameClock::new(frame, false)
            });
            view.turn(10_000.0);
            let offsets = view.frames(frame);
            assert_eq!(offsets.len() as f64, (rate * 0.1).ceil());
            for (turn, offset) in offsets.iter().enumerate() {
                let right = on_the_way(10_000.0, (turn + 1) as f64 * 1000.0 / rate);
                assert!((offset - right).abs() < 0.501, "{rate}: {offset} {right}");
            }
        }
    }

    #[test]
    fn the_content_moves_by_whole_pixels_of_the_screen_and_an_app_is_told_those() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let mut view = Wheeled::new();
            view.harness.set_scale(scale);
            view.turn(140.0);
            for offset in view.frames(FRAME) {
                let pixels = offset * scale;
                assert!((pixels - pixels.round()).abs() < 1e-9, "{scale}: {offset}");
            }
            assert_eq!((view.offset(), view.shown()), (140.0, 140.0));
            // A slow swipe adds up, a tenth of a pixel of the screen at a time.
            view.told.borrow_mut().clear();
            for _ in 0..12 {
                view.touch(0.1);
            }
            assert_eq!(*view.told.borrow(), [140.0 + 1.0 / scale], "{scale}");
            assert_eq!(view.shown(), view.offset());
        }
    }

    /// Nothing of the last line is cut, and an app that waits for the end is told of it.
    #[test]
    fn the_end_of_the_content_is_shown_to_the_last_part_of_a_pixel() {
        // 0.15 before its end the content is on the nearest pixel, but not past the end.
        for (height, before) in [(300.25, 200.0), (300.75, 200.75)] {
            let told = Rc::new(Cell::new(Rect::ZERO));
            let tell = told.clone();
            let root = TestRoot::new();
            let content = Empty::new().style(move |s| s.size(100.0, height).flex_shrink(0.0));
            let scroll = Scroll::new(content)
                .style(|s| s.size(100.0, 100.0))
                .on_scroll(move |shown| tell.set(shown));
            let id = scroll.id();
            let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
            harness.scroll_down(50.0, 50.0, height - 100.0 - 0.15);
            assert_eq!(id.child_translation().y, before, "{height}");
            harness.scroll_down(50.0, 50.0, 10.0);
            assert_eq!(id.child_translation().y, height - 100.0);
            assert_eq!(told.get().y1, height);
        }
    }

    #[test]
    fn what_jumps_ends_a_glide() {
        let mut view = Wheeled::new();
        view.turn(500.0);
        let at = view.frame();
        assert!((1.0..400.0).contains(&at));
        view.touch(10.0);
        assert_eq!(view.offset(), at + 10.0, "a touchpad");
        assert_eq!(view.offsets(Duration::from_secs(1)), [0.0; 0]);

        let to = RwSignal::new(None);
        let root = TestRoot::new();
        let content = Empty::new().style(|s| s.size(100.0, 10_000.0).flex_shrink(0.0));
        let scroll = Scroll::new(content)
            .style(|s| s.size(100.0, 100.0))
            .scroll_to(move || to.get());
        let id = scroll.id();
        let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
        harness.wheel(
            50.0,
            50.0,
            ScrollDelta::LineDelta(0.0, -5.0),
            ScrollPhase::Moved,
            ScrollSource::Wheel,
        );
        harness.advance_clock(FRAME);
        to.set(Some(Point::new(0.0, 30.0)));
        harness.advance_clock(Duration::from_secs(1));
        assert_eq!(id.child_translation().y, 30.0, "scroll_to");
    }

    #[test]
    fn only_notches_of_a_wheel_glide() {
        for (lines, source, glides) in [
            (-1.0, ScrollSource::Wheel, true),
            (-0.25, ScrollSource::Wheel, true),
            (-1.0, ScrollSource::Touchpad, false),
            (-1.0, ScrollSource::Momentum, false),
            (-0.75, ScrollSource::Unknown, false),
        ] {
            let mut view = Wheeled::new();
            let delta = ScrollDelta::LineDelta(0.0, lines);
            view.harness
                .wheel(50.0, 50.0, delta, ScrollPhase::Moved, source);
            let jumped = view.offset() == f64::from(-lines) * 40.0;
            assert_eq!(jumped, !glides, "{lines} of {source:?}");
        }
    }

    #[test]
    fn content_that_shrinks_takes_the_end_of_a_glide_with_it() {
        let height = RwSignal::new(1000.0);
        let root = TestRoot::new();
        let content = Empty::new().style(move |s| s.size(100.0, height.get()).flex_shrink(0.0));
        let scroll = Scroll::new(content).style(|s| s.size(100.0, 100.0));
        let id = scroll.id();
        let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
        harness.wheel(
            50.0,
            50.0,
            ScrollDelta::LineDelta(0.0, -11.0),
            ScrollPhase::Moved,
            ScrollSource::Wheel,
        );
        harness.advance_clock(FRAME);
        height.set(500.0);
        harness.advance_clock(FRAME);
        assert!(id.child_translation().y < 400.0, "it is still on its way");
        height.set(1000.0);
        harness.advance_clock(Duration::from_secs(1));
        assert_eq!(id.child_translation().y, 400.0);
    }

    #[test]
    fn a_press_on_the_track_glides_and_a_drag_from_there_counts_from_its_end() {
        // The handle is 15 long and goes 85 for 9900 of the content.
        let x = 95.0;
        for frames in [0, 1, 40] {
            let mut view = Wheeled::new();
            view.harness.pointer_down(x, 50.0);
            for _ in 0..frames {
                view.frame();
            }
            let end = (50.0 - 7.5) / 85.0 * 9900.0;
            if frames == 1 {
                assert!((1.0..end - 1.0).contains(&view.offset()), "it glides");
            }
            view.harness.pointer_move(x, 51.0);
            assert!(
                (view.offset() - end - 100.0).abs() < 1e-6,
                "after {frames} frames: {} from {end}",
                view.offset()
            );
        }
    }

    #[test]
    fn a_handle_taken_in_a_glide_holds_the_content_where_it_is() {
        let mut view = Wheeled::new();
        view.turn(5000.0);
        let at = view.frame();
        let handle = view.bars.rect(view.bars.v_handle);
        view.harness.pointer_down(95.0, handle.center().y);
        assert_eq!(view.offsets(Duration::from_secs(1)), [0.0; 0]);
        view.harness.pointer_move(95.0, handle.center().y + 1.0);
        assert!((view.offset() - at - 100.0).abs() < 1e-6);
    }

    #[test]
    fn a_finger_drags_from_the_track_as_the_mouse_does() {
        let mut view = Wheeled::new();
        view.harness.touch_down(95.0, 50.0);
        let end = 42.5 / 85.0 * 9900.0;
        view.harness.touch_move(95.0, 51.0);
        assert!((view.offset() - end - 100.0).abs() < 1e-6);
        view.harness.touch_up(95.0, 51.0);
        view.harness.pointer_move(95.0, 80.0);
        assert!((view.offset() - end - 100.0).abs() < 1e-6, "let go");
    }

    #[test]
    fn a_pen_drags_from_the_track_as_the_mouse_does() {
        use winit::event::{
            ButtonSource, ElementState::Pressed, PointerSource, TabletToolButton::Contact,
            TabletToolData, TabletToolKind::Pen, WindowEvent,
        };
        let mut view = Wheeled::new();
        view.harness.send(WindowEvent::PointerButton {
            device_id: None,
            state: Pressed,
            position: (95.0, 50.0).into(),
            primary: true,
            button: ButtonSource::TabletTool {
                kind: Pen,
                button: Contact,
                data: TabletToolData::default(),
            },
            is_macos_activation_click: false,
        });
        view.harness.send(WindowEvent::PointerMoved {
            device_id: None,
            position: (95.0, 51.0).into(),
            primary: true,
            source: PointerSource::TabletTool {
                kind: Pen,
                data: TabletToolData::default(),
            },
        });
        let end = 42.5 / 85.0 * 9900.0;
        assert!((view.offset() - end - 100.0).abs() < 1e-6);
    }

    #[test]
    fn a_right_press_drags_nothing_from_the_track_after_a_first_press_with_no_release() {
        use winit::event::{ElementState::Pressed, MouseButton};
        let mut view = Wheeled::new();
        view.harness
            .mouse_button(20.0, 50.0, Pressed, MouseButton::Left);
        view.harness
            .mouse_button(95.0, 50.0, Pressed, MouseButton::Right);
        view.harness.advance_clock(Duration::from_secs(1));
        let at = view.offset();
        view.harness.pointer_move(95.0, 60.0);
        assert_eq!(view.offset(), at);
    }

    /// As after a press that moved the window, whose release the system keeps.
    #[test]
    fn a_right_press_takes_no_handle_after_a_first_press_with_no_release() {
        use winit::event::{ElementState::Pressed, MouseButton};
        let mut view = Wheeled::new();
        let handle = view.bars.rect(view.bars.v_handle).center();
        view.harness
            .mouse_button(20.0, 50.0, Pressed, MouseButton::Left);
        view.harness
            .mouse_button(handle.x, handle.y, Pressed, MouseButton::Right);
        view.harness.pointer_move(handle.x, handle.y + 10.0);
        assert_eq!(view.offset(), 0.0);
    }

    #[test]
    fn a_notch_at_the_end_goes_to_the_view_outside_though_the_glide_goes_on() {
        let mut view = Wheeled::with(|s| s, 200.0);
        assert!(view.turn(80.0));
        assert!(view.turn(80.0), "20 are left");
        assert!(!view.turn(80.0));
        assert!((1.0..99.0).contains(&view.frame()), "it is on its way");
        assert!(!view.turn(80.0));
        assert!(view.turn(-20.0));
        view.harness.advance_clock(Duration::from_secs(1));
        assert_eq!(view.offset(), 80.0);
    }

    #[test]
    fn a_wheel_jumps_where_the_style_says_so() {
        let mut view = Wheeled::with(|s| s.smooth_wheel(false), 10_000.0);
        assert!(view.turn(100.0));
        assert_eq!(view.offset(), 100.0);
        view.harness.pointer_down(95.0, 50.0);
        assert_eq!(view.offset(), 42.5 / 85.0 * 9900.0, "the track");
    }

    #[test]
    fn the_first_frame_of_a_glide_comes_and_moves_as_soon_as_the_clock_does() {
        let mut view = Wheeled::new();
        view.turn(100.0);
        let first = view.offsets(Duration::from_nanos(1));
        assert_eq!(first.len(), 1);
        assert!((first[0] - on_the_way(100.0, 1000.0 / 60.0)).abs() < 0.501);
    }

    /// In a glide the content ends where it would if the wheel had jumped.
    #[test]
    fn what_asks_for_a_step_or_a_part_in_a_glide_counts_from_its_end() {
        let root = TestRoot::new();
        let (by, part) = (RwSignal::new(0.0), RwSignal::new(None));
        let content = Empty::new().style(|s| s.size(100.0, 10_000.0).flex_shrink(0.0));
        let scroll = Scroll::new(content)
            .style(|s| s.size(100.0, 100.0))
            .scroll_delta(move || peniko::kurbo::Vec2::new(0.0, by.get()))
            .ensure_visible_when(move || part.get());
        let id = scroll.id();
        let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
        let begin = |harness: &mut HeadlessHarness| {
            harness.scroll_up(50.0, 50.0, 10_000.0);
            let (delta, source) = (ScrollDelta::LineDelta(0.0, -5.0), ScrollSource::Wheel);
            harness.wheel(50.0, 50.0, delta, ScrollPhase::Moved, source);
            harness.advance_clock(FRAME);
            let at = id.child_translation().y;
            assert!((1.0..199.0).contains(&at), "it is on its way: {at}");
        };
        let ends_at = |harness: &mut HeadlessHarness, end: f64, what: &str| {
            harness.settle().unwrap();
            harness.advance_clock(Duration::from_secs(1));
            assert_eq!(id.child_translation().y, end, "{what}");
        };

        begin(&mut harness);
        by.set(30.0);
        ends_at(&mut harness, 230.0, "scroll_delta");

        begin(&mut harness);
        part.set(Some(Rect::new(0.0, 210.0, 10.0, 290.0)));
        ends_at(&mut harness, 200.0, "a part that shows at the end");
        begin(&mut harness);
        part.set(Some(Rect::new(0.0, 250.0, 10.0, 320.0)));
        ends_at(&mut harness, 220.0, "a part that shows in part");

        begin(&mut harness);
        id.update_state(super::ScrollState::ScrollDelta(peniko::kurbo::Vec2::ZERO));
        ends_at(&mut harness, 200.0, "no step");
    }

    #[test]
    fn parts_of_a_notch_lose_nothing_of_the_notch_before() {
        let mut view = Wheeled::new();
        let (wheel, unnamed) = (ScrollSource::Wheel, ScrollSource::Unknown);
        for (lines, source) in [(3.0, wheel), (1.5, unnamed), (3.0, wheel), (1.5, unnamed)] {
            let delta = ScrollDelta::LineDelta(0.0, -lines);
            view.harness
                .wheel(50.0, 50.0, delta, ScrollPhase::Moved, source);
            view.harness.advance_clock(Duration::from_millis(8));
        }
        view.harness.advance_clock(Duration::from_secs(1));
        assert_eq!(view.shown(), 360.0);
    }

    /// Each one's `on_scroll` tells the other's `scroll_to`, which tells the first where it is.
    #[test]
    fn two_views_kept_in_step_glide_the_whole_way() {
        let mut ids = None;
        let mut harness = HeadlessHarness::open(
            |_| {
                let left_to = RwSignal::new(None::<Point>);
                let right_to = RwSignal::new(None::<Point>);
                let tall = || Empty::new().style(|s| s.size(100.0, 5000.0).flex_shrink(0.0));
                let left = Scroll::new(tall())
                    .scroll_to(move || left_to.get())
                    .on_scroll(move |shown| right_to.set(Some(shown.origin())))
                    .style(|s| s.size(100.0, 100.0));
                let right = Scroll::new(tall())
                    .scroll_to(move || right_to.get())
                    .on_scroll(move |shown| left_to.set(Some(shown.origin())))
                    .style(|s| s.size(100.0, 100.0));
                ids = Some([left.id(), right.id()]);
                Stack::horizontal().children((left, right))
            },
            (200.0, 100.0),
        );
        harness.settle().unwrap();
        let (delta, source) = (ScrollDelta::LineDelta(0.0, -3.0), ScrollSource::Wheel);
        harness.wheel(50.0, 50.0, delta, ScrollPhase::Moved, source);
        for _ in 0..80 {
            harness.advance_clock(FRAME);
            harness.settle().unwrap();
        }
        let shown = ids.unwrap().map(|id| id.child_translation().y);
        assert_eq!(shown, [120.0, 120.0]);
    }

    /// A pixel is one of the screen's.
    #[test]
    fn a_view_leaves_its_end_when_it_is_sent_a_pixel_of_a_finer_screen_away() {
        let to = RwSignal::new(None);
        let root = TestRoot::new();
        let content = Empty::new().style(|s| s.size(100.0, 300.25).flex_shrink(0.0));
        let scroll = Scroll::new(content)
            .style(|s| s.size(100.0, 100.0))
            .scroll_to(move || to.get());
        let id = scroll.id();
        let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
        harness.set_scale(2.0);
        for (sent, shown) in [(1000.0, 200.25), (200.0, 200.25), (199.5, 199.5)] {
            to.set(Some(Point::new(0.0, sent)));
            harness.settle().unwrap();
            assert_eq!(id.child_translation().y, shown, "sent to {sent}");
        }
    }

    /// Fingers move the inner view alone, by less than a pixel too, and the outer one once the
    /// inner is at its end.
    #[test]
    fn fingers_on_a_view_in_another_move_one_of_the_two() {
        let mut ids = None;
        let mut harness = HeadlessHarness::open(
            |_| {
                let tall = |height: f64| {
                    Empty::new().style(move |s| s.size(100.0, height).flex_shrink(0.0))
                };
                let inner =
                    Scroll::new(tall(150.0)).style(|s| s.size(100.0, 100.0).flex_shrink(0.0));
                let inner_id = inner.id();
                let content = Stack::vertical().children((inner, tall(500.0)));
                let outer = Scroll::new(content).style(|s| s.size(100.0, 100.0));
                ids = Some([inner_id, outer.id()]);
                outer
            },
            (100.0, 100.0),
        );
        harness.settle().unwrap();
        let mut swipe = |by: &[f64]| {
            let source = ScrollSource::Touchpad;
            let pixels = |y: f64| ScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -y));
            harness.wheel(50.0, 50.0, pixels(0.0), ScrollPhase::Started, source);
            for by in by {
                harness.wheel(50.0, 50.0, pixels(*by), ScrollPhase::Moved, source);
            }
            harness.wheel(50.0, 50.0, pixels(0.0), ScrollPhase::Ended, source);
            harness.advance_clock(Duration::from_secs(1));
            harness.settle().unwrap();
            ids.unwrap().map(|id| id.child_translation().y)
        };
        assert_eq!(swipe(&[20.0]), [20.0, 0.0]);
        assert_eq!(
            swipe(&[0.25, 0.25]),
            [21.0, 0.0],
            "half a pixel, which rounds up"
        );
        assert_eq!(swipe(&[100.0]), [50.0, 0.0], "no further in this swipe");
        assert_eq!(
            swipe(&[30.0]),
            [50.0, 30.0],
            "at its end it lets the next go on"
        );

        // Fingers end a glide, and the view that glided keeps them.
        let places = |harness: &mut HeadlessHarness, time| {
            harness.advance_clock(time);
            ids.unwrap().map(|id| id.child_translation().y)
        };
        let notch = ScrollDelta::LineDelta(0.0, 1.0);
        harness.wheel(50.0, 20.0, notch, ScrollPhase::Moved, ScrollSource::Wheel);
        assert_eq!(places(&mut harness, FRAME), [33.0, 30.0]);
        let by = ScrollDelta::PixelDelta(PhysicalPosition::new(0.0, 5.0));
        harness.wheel(50.0, 20.0, by, ScrollPhase::Started, ScrollSource::Touchpad);
        assert_eq!(places(&mut harness, Duration::from_secs(1)), [28.0, 30.0]);
    }

    /// Two views in step whose ends lie at different heights, and not on a pixel.
    #[test]
    fn a_view_at_its_end_stays_there_when_another_sends_it_less_than_a_pixel_off() {
        let to = RwSignal::new(None);
        let root = TestRoot::new();
        let content = Empty::new().style(|s| s.size(100.0, 300.25).flex_shrink(0.0));
        let scroll = Scroll::new(content)
            .style(|s| s.size(100.0, 100.0))
            .scroll_to(move || to.get());
        let id = scroll.id();
        let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
        for (sent, shown) in [
            (1000.0, 200.25),
            (200.0, 200.25),
            (199.0, 199.0),
            // Not at its end it goes where it is sent.
            (198.4, 198.0),
        ] {
            to.set(Some(Point::new(0.0, sent)));
            harness.settle().unwrap();
            assert_eq!(id.child_translation().y, shown, "sent to {sent}");
        }
        // At its end, another with more content sends it past that. It still glides away.
        to.set(Some(Point::new(0.0, 1000.0)));
        harness.settle().unwrap();
        let (delta, source) = (ScrollDelta::LineDelta(0.0, 1.0), ScrollSource::Wheel);
        harness.wheel(50.0, 50.0, delta, ScrollPhase::Moved, source);
        to.set(Some(Point::new(0.0, 2000.0)));
        harness.advance_clock(Duration::from_secs(1));
        assert_eq!(id.child_translation().y, 160.0);
    }

    /// Whether the window asks for another frame.
    fn waits(harness: &HeadlessHarness) -> bool {
        harness.with_window(|window| window.next_tick().is_some())
    }

    #[test]
    fn a_scroll_view_hidden_in_a_glide_waits_and_is_at_its_end_when_it_shows() {
        let hidden = RwSignal::new(false);
        let root = TestRoot::new();
        let content = Empty::new().style(|s| s.size(100.0, 1000.0).flex_shrink(0.0));
        let scroll = Scroll::new(content)
            .style(move |s| s.size(100.0, 100.0).apply_if(hidden.get(), |s| s.hide()));
        let id = scroll.id();
        let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
        let (delta, source) = (ScrollDelta::LineDelta(0.0, -5.0), ScrollSource::Wheel);
        harness.wheel(50.0, 50.0, delta, ScrollPhase::Moved, source);
        harness.advance_clock(FRAME);
        let at = id.child_translation().y;
        assert!((1.0..199.0).contains(&at), "it is on its way: {at}");
        hidden.set(true);
        harness.advance_clock(Duration::from_secs(1));
        assert!(!waits(&harness), "a hidden view asks for frames");
        hidden.set(false);
        harness.advance_clock(Duration::from_secs(1));
        assert_eq!(id.child_translation().y, 200.0);
        assert!(!waits(&harness));
    }

    #[test]
    fn a_glide_ended_and_begun_again_before_its_frame_asks_for_one() {
        let mut view = Wheeled::new();
        let asked = |view: &Wheeled| {
            view.harness
                .with_window(|window| window.frame_actions.len())
        };
        for _ in 0..3 {
            view.turn(100.0);
            view.touch(1.0);
        }
        view.turn(100.0);
        assert_eq!(asked(&view), 1);
        for _ in 0..3 {
            view.frame();
            assert_eq!(asked(&view), 1);
        }
        assert_eq!(view.offsets(FRAME).len(), 1, "a frame moves it once");
        view.harness.advance_clock(Duration::from_secs(1));
        assert_eq!((view.offset(), asked(&view)), (103.0, 0));
    }

    #[test]
    fn a_layout_and_a_paint_leave_a_glide_on_its_way() {
        let width = RwSignal::new(100.0);
        let root = TestRoot::new();
        let content = Empty::new().style(|s| s.size(50.0, 1000.0).flex_shrink(0.0));
        let scroll = Scroll::new(content).style(move |s| s.size(width.get(), 100.0));
        let id = scroll.id();
        let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
        let (delta, source) = (ScrollDelta::LineDelta(0.0, -10.0), ScrollSource::Wheel);
        harness.wheel(20.0, 50.0, delta, ScrollPhase::Moved, source);
        for turn in 1..=5 {
            harness.advance_clock(FRAME);
            let at = id.child_translation().y;
            width.set(100.0 - f64::from(turn));
            harness.settle().unwrap();
            id.request_paint();
            harness.rebuild();
            assert_eq!(id.child_translation().y, at, "the clock stands");
            assert!(waits(&harness), "after {turn} layouts");
        }
        harness.advance_clock(Duration::from_secs(1));
        assert_eq!(id.child_translation().y, 400.0);
    }

    #[test]
    fn scroll_lines_ends_where_the_glide_does_with_the_clock_at_rest() {
        let mut view = Wheeled::new();
        view.harness.scroll_lines(50.0, 50.0, 0.0, -3.0);
        assert_eq!((view.offset(), view.shown()), (120.0, 120.0));
        view.turn(100.0);
        view.frame();
        view.harness.scroll_lines(50.0, 50.0, 0.0, -3.0);
        assert_eq!(view.offset(), 340.0);
        assert_eq!(view.offsets(Duration::from_secs(1)), [0.0; 0]);
        view.turn(100.0);
        assert!(view.frame() < 440.0, "the next one glides");
    }

    /// What a scroll view of 100x50 scrolls over, with `view` in a row of its own.
    fn scrolled_over(view: impl FnOnce() -> AnyView) -> Size {
        let root = TestRoot::new();
        let row = Stack::new().children(view()).style(|s| s.items_start());
        let scroll = Scroll::new(row).style(|s| s.size(100.0, 50.0));
        let id = View::id(&scroll);
        let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 50.0);
        harness.rebuild();
        scrolled_size(id)
    }

    #[test]
    fn a_picture_is_scrolled_over_as_far_as_its_box_goes() {
        const PICTURE: &str = r##"<svg width="200" height="100" viewBox="0 0 200 100" xmlns="http://www.w3.org/2000/svg"><path d="M0 0H200V100H0Z" fill="#000000"/></svg>"##;
        let pixels = peniko::ImageData {
            data: vec![0_u8; 200 * 100 * 4].into(),
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::Alpha,
            width: 200,
            height: 100,
        };
        let image = move || peniko::ImageBrush::new(pixels.clone());
        type Made = Box<dyn Fn() -> AnyView>;
        let pictures: [(&str, Made); 2] = [
            (
                "an image",
                Box::new(move || img_dynamic(image.clone()).into_any()),
            ),
            ("an svg", Box::new(|| Svg::new(PICTURE).into_any())),
        ];
        type Styled = fn(Style) -> Style;
        let boxes: [(&str, Styled, (f64, f64)); 7] = [
            ("smaller", |s| s.size(40.0, 20.0), (100.0, 50.0)),
            ("narrower", |s| s.size(40.0, 80.0), (100.0, 80.0)),
            ("lower", |s| s.size(150.0, 20.0), (150.0, 50.0)),
            ("its own size", |s| s, (200.0, 100.0)),
            ("larger", |s| s.size(300.0, 150.0), (300.0, 150.0)),
            (
                "smaller, with a border",
                |s| s.size(40.0, 20.0).border(3.0).padding(4.0),
                (100.0, 50.0),
            ),
            ("no larger than", |s| s.max_size(120.0, 60.0), (120.0, 60.0)),
        ];
        for (what, picture) in &pictures {
            for (name, own, (width, height)) in boxes {
                let found = scrolled_over(|| picture().style(own).into_any());
                assert_eq!(found, Size::new(width, height), "{what}, {name}");
            }
            let found = scrolled_over(|| {
                Stack::vertical()
                    .children(picture().style(|s| s.height(20.0)))
                    .style(|s| s.width(60.0))
                    .into_any()
            });
            assert_eq!(found, Size::new(100.0, 50.0), "{what}, stretched");
        }
        let checkbox = || Checkbox::new(true).icon(PICTURE).into_any();
        assert_eq!(scrolled_over(checkbox), Size::new(100.0, 50.0));
    }

    #[test]
    fn a_view_that_measures_more_than_its_box_is_scrolled_to_its_end() {
        struct Drawn(ViewId);
        impl View for Drawn {
            fn id(&self) -> ViewId {
                self.0
            }
            fn measure(&mut self, _cx: &mut crate::view::MeasureCx) -> Option<Size> {
                Some(Size::new(200.0, 100.0))
            }
        }
        let drawn = || {
            let small = Drawn(ViewId::new()).style(|s| s.size(40.0, 20.0));
            small.into_any()
        };
        assert_eq!(scrolled_over(drawn), Size::new(200.0, 100.0));
    }

    #[test]
    fn a_border_of_the_handle_that_no_style_colors_has_the_text_color() {
        use crate::paint::PaintEntry;
        use crate::views::scroll::ScrollHandleClass;
        use peniko::{Brush, color::palette::css};

        let (mut harness, bars) = scroll_over(|s| {
            s.color(css::RED)
                .class(ScrollHandleClass, |s| s.set(super::Border, 2.0))
        });
        let record = harness.paint_record();
        let edges = record
            .draws_of(bars.scroll)
            .filter_map(|entry| match entry {
                PaintEntry::Stroke { brush, .. } => Some(brush.clone()),
                _ => None,
            });
        assert_eq!(edges.collect::<Vec<_>>(), vec![Brush::Solid(css::RED); 2]);
    }
}
