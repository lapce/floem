use std::{any::Any, cell::RefCell, rc::Rc, time::Duration};

use crate::{
    AnyView, BoxTree, ElementId, ViewId, WindowState,
    context::{EventCx, PaintCx, UpdateCx},
    easing::Linear,
    event::{
        DragEvent, DragSourceEvent, Event, EventPropagation, InteractionEvent, Phase,
        listener::UpdatePhaseLayout,
    },
    prelude::*,
    prop, prop_extractor,
    style::{
        ContextValue, CursorStyle, CustomStylable, CustomStyle, ExprStyle, FlexDirectionProp,
        Style, StyleClass,
        recalc::{StyleReason, StyleReasonFlags},
    },
    style_class,
    unit::{Pct, Pt},
};
use floem_reactive::Effect;
use peniko::{
    Brush,
    color::palette::css,
    kurbo::{Axis, Rect},
};
use rustc_hash::FxHashMap;
use taffy::{FlexDirection, Overflow};
use ui_events::pointer::PointerEvent;
use understory_box_tree::NodeFlags;

style_class!(
    /// The style class that is applied to all [`Resizable`] views.
    pub ResizableClass
);
style_class!(
    /// The style class that is applied to the handles of a [`Resizable`].
    pub ResizableHandleClass
);

prop!(
    /// The color of the handle
    pub HandleColor: Brush {} = Brush::Solid(css::TRANSPARENT)
);
prop!(
    /// The width of the handle
    pub HandleThickness: Pt {} = Pt(6.)
);
prop!(
    /// The width of the handle that is used for hit testing.
    pub HandleHitTestThickness: Pt {} = Pt(10.)
);
prop!(
    /// The cursor style over the handle.
    /// Defaults to automatically handling the style for you.
    pub HandleCursorStyle: Option<CursorStyle> {} = None
);

prop_extractor! {
    ReStyle {
        direction: FlexDirectionProp,
    }
}
prop_extractor! {
    HandleStyle {
        color: HandleColor,
        thickness: HandleThickness,
        hit_test_thickness: HandleHitTestThickness,
        cursor: HandleCursorStyle,
    }
}

enum PaneMessage {
    SetBasisPercent(Pct),
    ClearBasis,
}

/// What a [`Resizable`] keeps around each view it is given, to size it by.
struct Pane {
    id: ViewId,
    basis: Option<Pct>,
}

impl View for Pane {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_style(&self) -> Option<Style> {
        Some(
            Style::new()
                .apply_opt(self.basis, |s, percent| s.flex_basis(percent))
                .last_child(|s| s.flex_grow(1.0))
                .min_size(0., 0.)
                .overflow_x(Overflow::Clip)
                .overflow_y(Overflow::Clip),
        )
    }

    fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn Any>) {
        if let Ok(msg) = state.downcast::<PaneMessage>() {
            self.id.request_style(StyleReason::view_style());
            self.id.request_layout();
            self.basis = match *msg {
                PaneMessage::SetBasisPercent(percent) => Some(percent),
                PaneMessage::ClearBasis => None,
            }
        }
    }
}

#[derive(Debug, Clone)]
struct Handle {
    /// Access to relevent view ids for message passing
    parent_id: ViewId,
    /// The panes on either side; none while the resizable has fewer panes than it had.
    between: Option<(ViewId, ViewId)>,
    /// The place of `between` in the row.
    at: usize,
    element_id: ElementId,
    box_tree: Rc<RefCell<BoxTree>>,
    handle_style: HandleStyle,
}
impl Handle {
    fn new(parent_id: ViewId) -> Self {
        let box_tree = parent_id.box_tree();
        let element_id = parent_id.create_child_element_id(1);

        Self {
            parent_id,
            between: None,
            at: 0,
            element_id,
            box_tree,
            handle_style: Default::default(),
        }
    }

    fn set_position(&mut self, axis: Axis) {
        let Some((before, after)) = self.between else {
            self.box_tree
                .borrow_mut()
                .set_flags(self.element_id.0, NodeFlags::empty());
            return;
        };
        let parent_content = self.parent_id.local_content_rect();
        let affected_rect = before.layout_rect_in_parent();
        let next_rect = after.layout_rect_in_parent();
        let hit_test_thickness = self.handle_style.hit_test_thickness().0;

        let new_rect = match axis {
            Axis::Horizontal => {
                // Center handle in the gap between children
                let center_x = (affected_rect.x1 + next_rect.x0) / 2.0;
                let half_width = hit_test_thickness / 2.0;
                Rect::new(
                    center_x - half_width,
                    parent_content.y0,
                    center_x + half_width,
                    parent_content.y1,
                )
            }
            Axis::Vertical => {
                // Center handle in the gap between children
                let center_y = (affected_rect.y1 + next_rect.y0) / 2.0;
                let half_height = hit_test_thickness / 2.0;
                Rect::new(
                    parent_content.x0,
                    center_y - half_height,
                    parent_content.x1,
                    center_y + half_height,
                )
            }
        };

        self.box_tree
            .borrow_mut()
            .set_local_bounds(self.element_id.0, new_rect);
        self.box_tree
            .borrow_mut()
            .set_flags(self.element_id.0, NodeFlags::VISIBLE | NodeFlags::PICKABLE);
    }

    fn event(&mut self, cx: &mut EventCx, axis: Axis) {
        let Some((before, after)) = self.between else {
            return;
        };
        match &cx.event {
            Event::Interaction(InteractionEvent::DoubleClick) => {
                // Reset to equal sizes
                before.update_state(PaneMessage::ClearBasis);
                after.update_state(PaneMessage::ClearBasis);
            }
            Event::Pointer(PointerEvent::Down(e)) if crate::event::is_first_button(e.button) => {
                if let Some(pointer_id) = e.pointer.pointer_id {
                    cx.window_state
                        .set_pointer_capture(pointer_id, self.element_id);
                }
            }
            Event::PointerCapture(crate::event::PointerCaptureEvent::Gained(drag)) => {
                cx.start_drag(
                    *drag,
                    crate::event::DragConfig {
                        threshold: 1.,
                        animation_duration: Duration::ZERO,
                        easing: Rc::new(Linear),
                        custom_data: None,
                        track_targets: false,
                    },
                    false,
                );
            }
            Event::Pointer(PointerEvent::Leave(_)) => {
                cx.window_state.clear_cursor(self.element_id);
            }
            Event::Pointer(PointerEvent::Move(_)) => {
                let cursor = match axis {
                    Axis::Horizontal => CursorStyle::ColResize,
                    Axis::Vertical => CursorStyle::RowResize,
                };
                let cursor = self.handle_style.cursor().unwrap_or(cursor);
                cx.window_state.set_cursor(self.element_id, cursor);
            }
            Event::Drag(DragEvent::Source(DragSourceEvent::Move(dme))) => {
                let point = dme.current_state.logical_point();
                let affected_rect = before.layout_rect_in_parent();
                let next_rect = after.layout_rect_in_parent();

                // Calculate the gap between children
                let (_, affected_x1) = affected_rect.get_coords(axis);
                let (next_x0, _) = next_rect.get_coords(axis);
                let gap_size = next_x0 - affected_x1;

                // Use the CURRENT rendered sizes of just these two children
                let pair_total =
                    affected_rect.size().get_coord(axis) + next_rect.size().get_coord(axis);

                if pair_total <= 0.0 {
                    return;
                }

                // The mouse position relative to where the affected child starts
                let mouse_offset = point.get_coord(axis) - affected_rect.origin().get_coord(axis);

                // Subtract half the gap since the handle is centered in it
                let affected_size = mouse_offset - (gap_size / 2.0);

                // What fraction of the pair does the affected child want?
                let affected_fraction = affected_size / pair_total;

                // Apply min/max as fractions
                let min_fraction = 0.1; // 10%
                let max_fraction = 0.9; // 90%
                let clamped_fraction = affected_fraction.clamp(min_fraction, max_fraction);

                // Calculate the new sizes
                let new_affected_size = clamped_fraction * pair_total;
                let new_next_size = (1.0 - clamped_fraction) * pair_total;

                // Convert these pixel sizes to percentages of parent
                let parent_content = self.parent_id.local_content_rect();
                let parent_size = parent_content.size().get_coord(axis);

                if parent_size > 0.0 {
                    let affected_percent = (new_affected_size / parent_size) * 100.0;
                    let next_percent = (new_next_size / parent_size) * 100.0;

                    before.update_state(PaneMessage::SetBasisPercent(Pct(affected_percent)));
                    after.update_state(PaneMessage::SetBasisPercent(Pct(next_percent)));
                }
            }

            _ => {}
        }
    }

    fn style(&mut self, cx: &mut crate::context::StyleCx<'_>, axis: Axis) {
        let resolved = cx.resolve_nested_maps(
            Style::new(),
            &[ResizableHandleClass::class_ref()],
            self.element_id,
        );
        if self
            .handle_style
            .read_style_for(cx, &resolved, self.element_id)
        {
            let cursor = match axis {
                Axis::Horizontal => CursorStyle::ColResize,
                Axis::Vertical => CursorStyle::RowResize,
            };
            let cursor = self.handle_style.cursor().unwrap_or(cursor);
            cx.window_state.set_cursor(self.element_id, cursor);
            cx.window_state.request_paint(self.element_id);
        }
    }

    fn paint(&self, cx: &mut PaintCx<'_>, axis: Axis) {
        if self.between.is_none() {
            return;
        }
        let box_tree = self.box_tree.borrow();
        let rect = box_tree.local_bounds(self.element_id.0).unwrap_or_default();
        let thickness = self.handle_style.thickness().0;

        // Center the actual thickness within the hit-testable rect
        let paint_rect = match axis {
            Axis::Horizontal => {
                let center_x = (rect.x0 + rect.x1) / 2.0;
                let half_thickness = thickness / 2.0;
                Rect::new(
                    center_x - half_thickness,
                    rect.y0,
                    center_x + half_thickness,
                    rect.y1,
                )
            }
            Axis::Vertical => {
                let center_y = (rect.y0 + rect.y1) / 2.0;
                let half_thickness = thickness / 2.0;
                Rect::new(
                    rect.x0,
                    center_y - half_thickness,
                    rect.x1,
                    center_y + half_thickness,
                )
            }
        };

        cx.fill(&paint_rect, &self.handle_style.color(), 0.);
    }
}

/// Views side by side with a handle between each two, which a drag moves.
///
/// ```rust
/// use floem::prelude::*;
/// use floem::views::resizable::Resizable;
///
/// Resizable::new()
///     .children((Label::new("side bar"), Label::new("page")))
///     .style(|s| s.size_full());
/// ```
///
/// Each view it is given is a pane. Panes given by a closure, or by
/// [`keyed_children`](ParentView::keyed_children), come and go with what it reads, and their
/// handles with them. A closure that runs again makes every pane anew, so the sizes a drag or
/// [`custom_sizes`](Self::custom_sizes) gave are lost; with `keyed_children` a pane that stays
/// keeps its size. The last pane takes the room that is left. A style's `flex_col` puts the
/// panes below each other. A double click on a handle gives the panes beside it the size they had
/// before any drag.
pub struct Resizable {
    id: ViewId,
    re_style: ReStyle,
    handles: FxHashMap<ElementId, Handle>,
}

impl View for Resizable {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_class(&self) -> Option<crate::style::StyleClassRef> {
        Some(ResizableClass::class_ref())
    }

    fn style_pass(&mut self, cx: &mut crate::context::StyleCx<'_>) {
        self.match_handles(cx.window_state);
        if cx.reason.flags != StyleReasonFlags::TARGET {
            self.re_style.read(cx);
        }

        // If the reason implies nested style maps must be resolved, restyle everything.
        if cx.reason.needs_resolve_nested_maps() {
            for handle in self.handles.values_mut() {
                handle.style(cx, self.re_style.direction().axis());
            }
            return;
        }

        for (element_id, _reason) in cx.targeted_elements.clone() {
            if let Some(handle) = self.handles.get_mut(&element_id) {
                handle.style(cx, self.re_style.direction().axis());
            }
        }
    }

    fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn std::any::Any>) {
        if let Ok(state) = state.downcast::<ResizableMessage>() {
            match *state {
                ResizableMessage::SetSizesPercent(sizes) => {
                    // self.id.request_style();
                    self.id.request_layout();

                    for (idx, percent) in sizes {
                        let child = self.id.with_children(|children| children.get(idx).copied());
                        if let Some(child) = child {
                            child.update_state(PaneMessage::SetBasisPercent(percent));
                        }
                    }
                }
                ResizableMessage::SetSizesPixels(sizes) => {
                    // self.id.request_style();
                    self.id.request_layout();

                    let axis = self.re_style.direction().axis();

                    for (idx, pixel_size) in sizes {
                        // Convert pixels to percentages for this child and the next
                        let (affected_percent, next_percent) =
                            self.pixels_to_percent_for_pair(idx, pixel_size, axis);

                        let (affected, next) = self.id.with_children(|children| {
                            (children.get(idx).copied(), children.get(idx + 1).copied())
                        });
                        if let Some(child) = affected {
                            child.update_state(PaneMessage::SetBasisPercent(Pct(affected_percent)));
                        }
                        if let Some(next_child) = next {
                            next_child
                                .update_state(PaneMessage::SetBasisPercent(Pct(next_percent)));
                        }
                    }
                }
            }
        }
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        // for this to work we had to set `id.has_layout_listener`.
        if UpdatePhaseLayout::extract(&cx.event).is_some() {
            self.post_layout();
        }
        if cx.phase == Phase::Target
            && let Some(handle) = self.handles.get_mut(&cx.target)
        {
            handle.event(cx, self.re_style.direction().axis());
            return EventPropagation::Stop;
        }

        EventPropagation::Continue
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        // Children are now painted automatically by traversal system
        if let Some(handle) = self.handles.get(&cx.target_id) {
            handle.paint(cx, self.re_style.direction().axis())
        }
    }
}

impl ParentView for Resizable {
    fn holder_of(child: AnyView) -> AnyView {
        let id = ViewId::new();
        id.add_child(child);
        Pane { id, basis: None }.into_any()
    }
}

impl Default for Resizable {
    fn default() -> Self {
        Self::new()
    }
}

enum ResizableMessage {
    SetSizesPercent(Vec<(usize, Pct)>), // (index, percentage)
    SetSizesPixels(Vec<(usize, f64)>),
}

impl Resizable {
    /// Creates a resizable with no panes; [`ParentView`] calls add them.
    pub fn new() -> Self {
        let id = ViewId::new();
        id.register_listener(listener::UpdatePhaseLayout::listener_key());
        Resizable {
            id,
            re_style: ReStyle::default(),
            handles: FxHashMap::default(),
        }
    }

    /// Puts a handle between each two panes that are side by side. A handle stays with its panes,
    /// so that a drag goes on when others come or go.
    /// One that is dragged as its panes go stays at its place in the row, or its drag ends.
    fn match_handles(&mut self, window: &WindowState) {
        let panes = self.id.children();
        let pairs = panes.windows(2).map(|pair| (pair[0], pair[1]));
        let mut pairs: Vec<_> = pairs.enumerate().collect();
        let mut spare = Vec::new();
        for handle in self.handles.values_mut() {
            match pairs.iter().position(|(_, p)| Some(*p) == handle.between) {
                Some(found) => (handle.at, _) = pairs.swap_remove(found),
                None => spare.push(handle),
            }
        }
        spare.retain_mut(|handle| {
            let had_panes = handle.between.take().is_some();
            let dragged = window.is_active(handle.element_id);
            if dragged
                && had_panes
                && let Some(found) = pairs.iter().position(|(at, _)| *at == handle.at)
            {
                handle.between = Some(pairs.swap_remove(found).1);
            }
            !dragged
        });
        let mut made = Vec::new();
        for (at, pair) in pairs {
            let handle = match spare.pop() {
                Some(handle) => handle,
                None => made.push_mut(Handle::new(self.id)),
            };
            handle.between = Some(pair);
            handle.at = at;
        }
        self.handles
            .extend(made.into_iter().map(|handle| (handle.element_id, handle)));
    }

    /// Convert pixel sizes to percentages for adjacent children
    fn pixels_to_percent_for_pair(&self, _idx: usize, pixel_size: f64, axis: Axis) -> (f64, f64) {
        // Get parent size instead of pair size
        let parent_content = self.id.local_content_rect();
        let parent_size = parent_content.size().get_coord(axis);

        if parent_size > 0.0 {
            let affected_percent = (pixel_size / parent_size) * 100.0;
            let next_percent = 100.0 - affected_percent;
            return (affected_percent, next_percent);
        }

        (50.0, 50.0) // Default to equal split
    }

    /// Sets the sizes of panes, each by its place in the row, in pixels. They go to the panes that
    /// are there when `sizes` runs, which it does again when a signal it reads changes.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn custom_sizes(self, sizes: impl Fn() -> Vec<(usize, f64)> + 'static) -> Self {
        let id = self.id;
        Effect::new(move |_| {
            let sizes = sizes();
            id.update_state(ResizableMessage::SetSizesPixels(sizes));
        });
        self
    }

    /// [`custom_sizes`](Self::custom_sizes) in per cent of the resizable's size.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn custom_sizes_pct(self, sizes: impl Fn() -> Vec<(usize, Pct)> + 'static) -> Self {
        let id = self.id;
        Effect::new(move |_| {
            let sizes = sizes();
            id.update_state(ResizableMessage::SetSizesPercent(sizes));
        });
        self
    }

    /// Sets the custom style properties of the handles.
    pub fn resizable_style(
        self,
        style: impl Fn(ResizableCustomStyle) -> ResizableCustomStyle + 'static,
    ) -> Self {
        self.custom_style(style)
    }

    fn post_layout(&mut self) {
        for handle in self.handles.values_mut() {
            handle.set_position(self.re_style.direction().axis());
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct ResizableCustomStyle(Style);
impl From<ResizableCustomStyle> for Style {
    fn from(val: ResizableCustomStyle) -> Self {
        val.0
    }
}
impl From<Style> for ResizableCustomStyle {
    fn from(val: Style) -> Self {
        Self(val)
    }
}
impl CustomStyle for ResizableCustomStyle {
    type StyleClass = ResizableHandleClass;
}

impl CustomStylable<ResizableCustomStyle> for Resizable {
    type DV = Self;
}

impl ResizableCustomStyle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the color of the handle handle.
    ///
    /// # Arguments
    /// * `color` - A `Brush` that sets the handle's color.
    pub fn handle_color(mut self, color: impl Into<Brush>) -> Self {
        self = ResizableCustomStyle(self.0.set(HandleColor, color));
        self
    }

    /// Sets the thickness of the handle.
    ///
    /// # Arguments
    /// * `Thickness` - A `Px` value that sets the handle's thickness.
    pub fn handle_thickness(mut self, width: impl Into<Pt>) -> Self {
        self = ResizableCustomStyle(self.0.set(HandleThickness, width));
        self
    }

    /// Sets the cursor style over the handle.
    ///
    /// # Arguments
    /// * `cursor_style` - An optional `CursorStyle` that sets the handle's cursor style.
    ///   If `None` is provided, default automatic cursor style is used.
    pub fn handle_cursor_style(mut self, cursor_style: impl Into<Option<CursorStyle>>) -> Self {
        self = ResizableCustomStyle(self.0.set(HandleCursorStyle, cursor_style));
        self
    }
}

#[derive(Debug, Default, Clone)]
pub struct ResizableCustomExprStyle(Style);
impl From<ResizableCustomExprStyle> for Style {
    fn from(val: ResizableCustomExprStyle) -> Self {
        val.0
    }
}
impl From<Style> for ResizableCustomExprStyle {
    fn from(val: Style) -> Self {
        Self(val)
    }
}
impl ResizableCustomExprStyle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn style(self, style: impl FnOnce(ExprStyle) -> ExprStyle) -> Self {
        let new: Style = style(self.0.into()).into();
        new.into()
    }

    pub fn hover(self, style: impl FnOnce(Self) -> Self) -> Self {
        let new = self.0.hover(|_| style(Self::default()).into());
        new.into()
    }

    pub fn handle_color<T>(mut self, color: ContextValue<T>) -> Self
    where
        T: Into<Brush> + 'static,
    {
        self = ResizableCustomExprStyle(
            ExprStyle::from(self.0)
                .set_context(HandleColor, color.map(Into::into))
                .into(),
        );
        self
    }

    pub fn handle_thickness<T>(mut self, width: ContextValue<T>) -> Self
    where
        T: Into<Pt> + 'static,
    {
        self = ResizableCustomExprStyle(
            ExprStyle::from(self.0)
                .set_context(HandleThickness, width.map(Into::into))
                .into(),
        );
        self
    }

    pub fn handle_cursor_style<T>(mut self, cursor_style: ContextValue<T>) -> Self
    where
        T: Into<Option<CursorStyle>> + 'static,
    {
        self = ResizableCustomExprStyle(
            ExprStyle::from(self.0)
                .set_context_opt(HandleCursorStyle, cursor_style.map(Into::into))
                .into(),
        );
        self
    }
}

// trait HitExt {
//     fn hit(&self, point: Point, threshhold: f64) -> bool;
// }

// impl<T> HitExt for T
// where
//     T: kurbo::ParamCurveNearest,
// {
//     fn hit(&self, point: Point, threshhold: f64) -> bool {
//         const ACCURACY: f64 = 0.1;
//         let nearest = self.nearest(point, ACCURACY);
//         nearest.distance_sq < threshhold * threshhold
//     }
// }

trait AxisExt {
    fn axis(&self) -> Axis;
}
impl AxisExt for FlexDirection {
    fn axis(&self) -> Axis {
        match self {
            Self::Row | Self::RowReverse => Axis::Horizontal,
            Self::Column | Self::ColumnReverse => Axis::Vertical,
        }
    }
}

#[cfg(test)]
mod tests {
    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
    use peniko::kurbo::{Rect, Shape, Size};

    use super::Resizable;
    use crate::headless::HeadlessHarness;
    use crate::paint::PaintEntry;
    use crate::unit::Pct;
    use crate::view::{HasViewId, ParentView, ViewId};
    use crate::views::{Decorators, Empty};

    /// A window 200 wide with nothing in it but what `make` gives, made as wide.
    fn open(make: impl FnOnce() -> Resizable) -> (HeadlessHarness, ViewId) {
        let mut id = None;
        let mut harness = HeadlessHarness::open(
            |_| {
                let resizable = make().style(|s| s.size_full().padding(0.));
                id = Some(resizable.view_id());
                resizable
            },
            Size::new(200.0, 100.0),
        );
        harness.rebuild();
        (harness, id.expect("the view was made"))
    }

    fn pane(width: f64) -> impl crate::IntoView {
        Empty::new().style(move |s| s.width(width).height_full())
    }

    fn drag(harness: &mut HeadlessHarness, from: f64, to: f64) {
        harness.pointer_down(from, 50.0);
        harness.pointer_move((from + to) / 2.0, 50.0);
        harness.pointer_move(to, 50.0);
        harness.pointer_up(to, 50.0);
    }

    /// Where the middles of the handles drawn are, from left to right.
    fn handles(harness: &mut HeadlessHarness, resizable: ViewId) -> Vec<f64> {
        let record = harness.paint_record();
        let mut handles: Vec<Rect> = record
            .draws_of(resizable)
            .filter_map(|draw| match draw {
                PaintEntry::Fill { path, .. } => Some(path.bounding_box()),
                _ => None,
            })
            .collect();
        handles.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        for handle in &handles {
            assert!(handle.width() > 0.0, "a handle has a width: {handle:?}");
            assert_eq!((handle.y0, handle.y1), (0.0, 100.0));
        }
        let thickness = handles.first().map_or(0.0, |handle| handle.width());
        let as_thick = handles.iter().all(|handle| handle.width() == thickness);
        assert!(as_thick, "one style for all: {handles:?}");
        handles.iter().map(|h| h.center().x.round()).collect()
    }

    /// The widths of the panes, from left to right.
    fn widths(resizable: ViewId) -> Vec<f64> {
        let panes = resizable.children();
        let rects = panes.iter().map(|pane| pane.layout_rect_in_parent());
        rects.map(|rect| rect.width().round()).collect()
    }

    #[test]
    fn the_handle_is_drawn_between_the_children_and_follows_a_drag() {
        let (mut harness, id) = open(|| Resizable::new().children((pane(80.0), pane(120.0))));
        assert_eq!(handles(&mut harness, id), [80.0]);
        drag(&mut harness, 80.0, 120.0);
        assert_eq!(handles(&mut harness, id), [120.0]);
    }

    #[test]
    fn another_button_of_the_mouse_moves_no_handle() {
        use winit::event::{ElementState, MouseButton};
        let (mut harness, id) = open(|| Resizable::new().children((pane(80.0), pane(120.0))));
        for button in [MouseButton::Right, MouseButton::Middle] {
            harness.mouse_button(80.0, 50.0, ElementState::Pressed, button);
            harness.pointer_move(100.0, 50.0);
            harness.pointer_move(120.0, 50.0);
            harness.mouse_button(120.0, 50.0, ElementState::Released, button);
            assert_eq!(handles(&mut harness, id), [80.0], "{button:?}");
        }
    }

    #[test]
    fn a_resizable_with_no_pane_or_one_has_no_handle() {
        let (mut harness, id) = open(Resizable::new);
        assert_eq!(handles(&mut harness, id), [0.0; 0]);
        drag(&mut harness, 80.0, 120.0);
        assert_eq!(widths(id), [0.0; 0]);

        let (mut harness, id) = open(|| Resizable::new().children(pane(80.0)));
        assert_eq!(handles(&mut harness, id), [0.0; 0]);
        drag(&mut harness, 80.0, 120.0);
        assert_eq!(widths(id), [200.0], "the one pane has all the room");
    }

    #[test]
    fn each_of_two_handles_moves_the_panes_beside_it() {
        let (mut harness, id) =
            open(|| Resizable::new().children((pane(50.0), pane(50.0), pane(100.0))));
        assert_eq!(handles(&mut harness, id), [50.0, 100.0]);

        drag(&mut harness, 50.0, 30.0);
        assert_eq!(widths(id), [30.0, 70.0, 100.0]);
        assert_eq!(handles(&mut harness, id), [30.0, 100.0]);

        drag(&mut harness, 100.0, 140.0);
        assert_eq!(widths(id), [30.0, 110.0, 60.0]);
        assert_eq!(handles(&mut harness, id), [30.0, 140.0]);
    }

    /// Panes that come and go, by each way to give a list that changes.
    fn followed(make: impl Fn(RwSignal<Vec<i32>>) -> Resizable) {
        let mut shown = None;
        let (mut harness, id) = open(|| {
            make(*shown.insert(RwSignal::new(vec![40, 60])))
                .resizable_style(|s| s.handle_thickness(7.0))
        });
        let shown = shown.expect("made");
        let mut show = |panes: &[i32]| {
            shown.set(panes.to_vec());
            harness.rebuild();
            (widths(id), handles(&mut harness, id))
        };
        assert_eq!(show(&[40, 60]), (vec![40.0, 160.0], vec![40.0]));
        assert_eq!(
            show(&[40, 60, 100]),
            (vec![40.0, 60.0, 100.0], vec![40.0, 100.0]),
            "one more at the end, which takes the room that is left"
        );
        assert_eq!(
            show(&[30, 40, 60]),
            (vec![30.0, 40.0, 130.0], vec![30.0, 70.0]),
            "one more at the start and one less at the end"
        );
        assert_eq!(show(&[60]), (vec![200.0], vec![]), "one");
        assert_eq!(show(&[]), (vec![], vec![]), "none");
        assert_eq!(
            show(&[50, 100, 40]),
            (vec![50.0, 100.0, 50.0], vec![50.0, 150.0]),
            "three again"
        );
        drag(&mut harness, 50.0, 80.0);
        assert_eq!(widths(id), [80.0, 70.0, 50.0]);
        assert_eq!(handles(&mut harness, id), [80.0, 150.0]);
    }

    #[test]
    fn panes_given_by_a_closure_come_and_go_with_their_handles() {
        followed(by_closure);
    }

    #[test]
    fn panes_given_by_state_or_by_key_come_and_go_with_their_handles() {
        followed(|shown| {
            Resizable::new().children_from(
                move || shown.get(),
                |shown| shown.into_iter().map(|w| pane(w.into())),
            )
        });
        followed(by_key);
    }

    #[test]
    fn a_drag_goes_on_when_a_pane_beside_the_two_goes() {
        let mut shown = None;
        let (mut harness, id) = open(|| by_key(*shown.insert(RwSignal::new(vec![40, 60, 100]))));
        let shown = shown.expect("made");
        assert_eq!(handles(&mut harness, id), [40.0, 100.0]);

        harness.pointer_down(100.0, 50.0);
        harness.pointer_move(110.0, 50.0);
        harness.pointer_move(120.0, 50.0);
        assert_eq!(handles(&mut harness, id), [40.0, 120.0]);
        shown.set(vec![60, 100]);
        harness.rebuild();
        harness.pointer_move(130.0, 50.0);
        assert_eq!(handles(&mut harness, id), [130.0]);
        harness.pointer_up(130.0, 50.0);
        assert_eq!(widths(id), [130.0, 70.0]);
    }

    /// Drags from `from` by 6, shows each of `then`, and moves 4 more.
    fn dragged_as_the_panes_change(
        make: impl Fn(RwSignal<Vec<i32>>) -> Resizable,
        (panes, from): (&[i32], f64),
        then: &[&[i32]],
    ) -> (HeadlessHarness, ViewId) {
        let mut shown = None;
        let (mut harness, id) = open(|| make(*shown.insert(RwSignal::new(panes.to_vec()))));
        harness.pointer_down(from, 50.0);
        harness.pointer_move(from + 3.0, 50.0);
        harness.pointer_move(from + 6.0, 50.0);
        for panes in then {
            shown.expect("made").set(panes.to_vec());
            harness.rebuild();
        }
        harness.pointer_move(from + 10.0, 50.0);
        (harness, id)
    }

    fn by_closure(shown: RwSignal<Vec<i32>>) -> Resizable {
        Resizable::new().children(move || shown.get().into_iter().map(|w| pane(w.into())))
    }

    fn by_key(shown: RwSignal<Vec<i32>>) -> Resizable {
        Resizable::new().keyed_children(move || shown.get(), |w| *w, |w| pane(w.into()))
    }

    #[test]
    fn a_drag_stays_at_its_place_in_the_row_when_all_panes_are_made_again() {
        for at in 0..5 {
            let panes = [30; 6];
            let from = 30.0 * f64::from(at + 1);
            let (_harness, id) = dragged_as_the_panes_change(by_closure, (&panes, from), &[&panes]);
            let mut expected = vec![30.0, 30.0, 30.0, 30.0, 30.0, 50.0];
            expected[at as usize] += 10.0;
            expected[at as usize + 1] -= 10.0;
            assert_eq!(widths(id), expected, "the handle at {at}");
        }
    }

    #[test]
    fn a_drag_ends_when_its_handle_has_no_place_any_more() {
        let to: [&[i32]; _] = [&[60, 100, 30]];
        let (mut harness, id) = dragged_as_the_panes_change(by_key, (&[40, 60, 100], 40.0), &to);
        let unmoved = [54.0, 100.0, 46.0];
        assert_eq!(widths(id), unmoved, "the first pane goes");
        harness.pointer_up(50.0, 50.0);
        assert_eq!(widths(id), unmoved);
        drag(&mut harness, 154.0, 144.0);
        assert_eq!(widths(id), [54.0, 90.0, 56.0], "the next drag");

        let (_harness, id) =
            dragged_as_the_panes_change(by_closure, (&[40, 40, 40, 80], 120.0), &[&[40, 40, 120]]);
        assert_eq!(widths(id), [40.0, 40.0, 120.0], "a pane less");

        let then: [&[i32]; _] = [&[60, 100, 30], &[20, 60, 100]];
        let (_harness, id) = dragged_as_the_panes_change(by_key, (&[40, 60, 100], 40.0), &then);
        assert_eq!(
            widths(id),
            [20.0, 54.0, 126.0],
            "another pane at its old place"
        );
    }

    #[test]
    fn handles_of_panes_that_went_are_used_again() {
        let mut shown = None;
        let (mut harness, id) = open(|| by_key(*shown.insert(RwSignal::new(vec![40, 41, 42]))));
        let shown = shown.expect("made");
        let elements = || id.box_tree().borrow().children_of(id.element_id().0).len();
        let before = elements();
        for first in 43..60 {
            shown.set(vec![first, first + 1, first + 2]);
            harness.rebuild();
        }
        assert_eq!(elements(), before);
    }

    #[test]
    fn sizes_are_taken_in_either_order_of_the_chain() {
        let panes = || (pane(80.0), pane(120.0));
        let (mut harness, id) = open(|| {
            Resizable::new()
                .children(panes())
                .custom_sizes_pct(|| vec![(0, Pct(25.0))])
        });
        assert_eq!(handles(&mut harness, id), [50.0]);
        let (mut harness, id) = open(|| {
            Resizable::new()
                .custom_sizes_pct(|| vec![(0, Pct(25.0))])
                .children(panes())
        });
        assert_eq!(handles(&mut harness, id), [50.0]);
    }
}
