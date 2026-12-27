#![deny(missing_docs)]
//! A toggle button widget. An example can be found in [widget-gallery/button](https://github.com/lapce/floem/tree/main/examples/widget-gallery)
//! in the floem examples.

use crate::style::PropExtractorExt;
use std::{cell::RefCell, rc::Rc, time::Duration};

use floem_reactive::{Effect, SignalGet, SignalUpdate};
use peniko::Brush;
use peniko::kurbo::{Point, Rect, Size};
use ui_events::pointer::PointerEvent;

use crate::custom_event;
use crate::event::Phases;
use crate::event::listener::EventListenerTrait;
use crate::{
    BoxTree, ElementId, Renderer,
    context::{EventCx, PaintCx, UpdateCx},
    easing::Linear,
    event::{
        DragConfig, DragEvent, DragSourceEvent, Event, EventPropagation, InteractionEvent, Phase,
        PointerCaptureEvent, is_first_button, listener::UpdatePhaseLayout,
    },
    prop, prop_extractor,
    style::{FontSize, Foreground, LineHeight, Style},
    style_class,
    unit::Length,
    view::ViewId,
    view::{IntoValue, View},
    views::Decorators,
};

prop!(pub ToggleButtonInset: Length {} = Length::Pt(0.));
prop!(pub ToggleButtonCircleRad: Length {} = Length::Pct(95.));

prop_extractor! {
    ToggleStyle {
        foreground: Foreground,
        inset: ToggleButtonInset,
        circle_rad: ToggleButtonCircleRad,
        font_size: FontSize,
        line_height: LineHeight,
    }
}

style_class!(
    /// A class for styling [ToggleButton] view.
    pub ToggleButtonClass
);

/// Fired at a [`ToggleButton`] when the user toggles it, carrying its new state. Not fired when the
/// button follows the app.
#[derive(Clone, Copy, Debug)]
pub struct ToggleButtonChanged(bool);

custom_event!(ToggleButtonChanged for ToggleButton, bool, |changed| &changed.0);

struct Handle {
    element_id: ElementId,
    box_tree: Rc<RefCell<BoxTree>>,
    position: f64,
    parent_id: ViewId,
    dragged: bool,
    moved_on_down: bool,
    captured: bool,
}

impl Handle {
    fn new(parent_id: ViewId) -> Self {
        Self {
            parent_id,
            element_id: parent_id.create_child_element_id(1),
            box_tree: parent_id.box_tree(),
            position: 0.0,
            dragged: false,
            moved_on_down: false,
            captured: false,
        }
    }

    fn restrict(&mut self, width: f64, radius: f64, inset: f64) {
        self.position = self
            .position
            .max(radius + inset)
            .min(width - radius - inset);
    }

    fn update_bounds(&self, size: Size, radius: f64) {
        let rect = Rect::new(
            self.position - radius,
            0.,
            self.position + radius,
            size.height,
        );
        let mut bt = self.box_tree.borrow_mut();
        bt.set_local_bounds(self.element_id.0, rect);
    }

    /// Ends what a press did to the click after it. A press that is disabled does not tell of
    /// itself, and its click must not be taken for the one of an earlier press.
    fn forget_press(&mut self) {
        self.dragged = false;
        self.moved_on_down = false;
    }

    fn snap(&mut self, state: bool, size: Size, radius: f64, inset: f64) {
        self.position = if state { size.width } else { 0. };
        self.restrict(size.width, radius, inset);
        self.update_bounds(size, radius);
    }

    fn event(
        &mut self,
        cx: &mut EventCx,
        state: &mut bool,
        toggle_size: Size,
        radius: f64,
        inset: f64,
    ) {
        match &cx.event {
            Event::Pointer(PointerEvent::Down(e)) if is_first_button(e) => {
                if let Some(pointer_id) = e.pointer.pointer_id {
                    cx.window_state
                        .set_pointer_capture(pointer_id, self.element_id);
                }
            }
            Event::Pointer(PointerEvent::Cancel(_)) => {
                self.forget_press();
                self.snap(*state, toggle_size, radius, inset);
                cx.window_state.request_paint(self.parent_id);
            }
            Event::PointerCapture(PointerCaptureEvent::Gained(drag)) => {
                self.dragged = false;
                self.captured = true;
                cx.start_drag(*drag, DragConfig::new(1., Duration::ZERO, Linear), false);
            }
            Event::PointerCapture(PointerCaptureEvent::Lost(_)) => {
                self.captured = false;
                if !cx.window_state.is_hovered(self.parent_id) {
                    self.forget_press();
                }
                let new_state = self.position >= toggle_size.width / 2.;
                self.position = if new_state { toggle_size.width } else { 0. };
                self.restrict(toggle_size.width, radius, inset);
                self.update_bounds(toggle_size, radius);
                if new_state != *state {
                    *state = new_state;
                }
                cx.window_state.request_paint(self.parent_id);
            }
            Event::Drag(DragEvent::Source(DragSourceEvent::Move(dme))) => {
                self.dragged = true;
                self.position = dme.current_state.logical_point().x;
                self.restrict(toggle_size.width, radius, inset);
                *state = self.position >= toggle_size.width / 2.;
                self.update_bounds(toggle_size, radius);
                cx.window_state.request_paint(self.parent_id);
            }
            Event::Interaction(InteractionEvent::Click) => {
                if !self.dragged {
                    *state = !*state;
                    self.snap(*state, toggle_size, radius, inset);
                }
                self.forget_press();
            }

            _ => {}
        }
    }

    fn paint(&self, cx: &mut PaintCx, color: Option<Brush>, size: Size, radius: f64) {
        let circle_point = Point::new(self.position, size.to_rect().center().y);
        let circle = crate::kurbo::Circle::new(circle_point, radius);
        if let Some(color) = color {
            cx.fill(&circle, &color, 0.);
        }
    }
}

/// A toggle button.
pub struct ToggleButton {
    id: ViewId,
    state: bool,
    handle: Handle,
    style: ToggleStyle,
}

/// A reactive toggle button.
///
/// When the button is toggled by clicking or dragging the widget, an update will be
/// sent as a [`ToggleButtonChanged`] event.
///
/// By default this toggle button has a style class of [`ToggleButtonClass`] applied
/// with a default style provided.
/// ### Examples
/// ```rust
/// # use floem::reactive::{SignalGet, SignalUpdate, RwSignal};
/// # use floem::views::{Decorators, ToggleButton, ToggleButtonChanged};
/// // An example using read-write signal
/// let state = RwSignal::new(true);
/// let toggle = ToggleButton::new(move || state.get())
///     .on_event_stop(ToggleButtonChanged::listener(), move |_cx, new_state| state.set(*new_state));
/// ```
/// ### Reactivity
/// This function is reactive and will reactively respond to changes.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `ToggleButton::new(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn toggle_button(state: impl Fn() -> bool + 'static) -> ToggleButton {
    ToggleButton::new(state)
}

impl ToggleButton {
    fn length_resolve_cx(&self) -> crate::style::FontSizeCx {
        let font_size = self.style.font_size();
        let line_height = match self.style.line_height() {
            crate::text::LineHeightValue::Pt(value) => f64::from(value),
            crate::text::LineHeightValue::Normal(value) => font_size * f64::from(value),
        };
        crate::style::FontSizeCx::new(font_size, line_height)
    }

    fn circle_radius(&self, size: Size) -> f64 {
        self.style
            .circle_rad()
            .resolve(size.width.min(size.height) / 2.0, &self.length_resolve_cx())
    }

    fn inset(&self, width: f64) -> f64 {
        self.style
            .inset()
            .resolve(width, &self.length_resolve_cx())
            .min(width / 2.0)
    }

    /// Places the handle by state, or keeps it within the track while the pointer holds it.
    fn place_handle(&mut self) {
        if !self.handle.captured {
            self.snap();
            return;
        }
        let size = self.id.local_rect().size();
        let radius = self.circle_radius(size);
        let inset = self.inset(size.width);
        self.handle.restrict(size.width, radius, inset);
        self.handle.update_bounds(size, radius);
    }

    fn snap(&mut self) {
        let size = self.id.local_rect().size();
        let radius = self.circle_radius(size);
        let inset = self.inset(size.width);
        self.handle.snap(self.state, size, radius, inset);
    }

    /// Create new [ToggleButton].
    ///
    /// When the button is toggled by clicking or dragging the widget, an update will be
    /// sent as a [`ToggleButtonChanged`] event.
    ///
    /// By default this toggle button has a style class of [`ToggleButtonClass`] applied
    /// with a default style provided.
    /// ### Examples
    /// ```rust
    /// # use floem::reactive::{SignalGet, SignalUpdate, RwSignal};
    /// # use floem::views::{Decorators, ToggleButton, ToggleButtonChanged};
    /// // An example using read-write signal
    /// let state = RwSignal::new(true);
    /// let toggle = ToggleButton::new(move || state.get())
    ///     .on_event_stop(ToggleButtonChanged::listener(), move |_cx, new_state| state.set(*new_state));
    /// ```
    /// ### Reactivity
    /// `state` is a `bool`, or a closure returning one, which the toggle button follows. See
    /// [`IntoValue`].
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<M>(state: impl IntoValue<bool, M>) -> Self {
        let state = state.into_value().into_fn();
        let id = ViewId::new();
        id.register_listener(UpdatePhaseLayout::listener_key());

        Effect::new(move |_| {
            let state = state();
            id.update_state(state);
        });

        Self {
            id,
            state: false,
            handle: Handle::new(id),
            style: Default::default(),
        }
        .class(ToggleButtonClass)
    }

    /// Create new [ToggleButton] with read-write signal.
    /// ### Examples
    /// ```rust
    /// # use floem::prelude::*;
    /// # use floem::prelude::palette::css;
    /// // Create read-write signal that will hold toggle button state
    /// let state = RwSignal::new(false);
    /// let simple = ToggleButton::new_rw(state);
    /// ```
    /// ### Reactivity
    /// This function will update provided signal on toggle or will be updated if signal changes
    /// due to external signal update.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_rw(state: impl SignalGet<bool> + SignalUpdate<bool> + Copy + 'static) -> Self {
        Self::new(move || state.get()).on_change(move |on| state.set(on))
    }

    /// Runs `on_change` with the new state each time the user toggles the button, not when the app
    /// does.
    ///
    /// It is [`on_event_stop`](Decorators::on_event_stop) with [`ToggleButtonChanged`]. Each call
    /// adds a handler.
    pub fn on_change(self, on_change: impl Fn(bool) + 'static) -> Self {
        self.on_event_stop(ToggleButtonChanged::listener(), move |_cx, state| {
            on_change(*state)
        })
    }

    /// Calls `ontoggle` with the new state when the user toggles the button.
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `on_change(|on| ..)`")]
    pub fn on_toggle(self, ontoggle: impl Fn(bool) + 'static) -> Self {
        self.on_change(ontoggle)
    }

    /// Set styles related to [ToggleButton]:
    /// - handle color
    /// - accent color
    /// - handle inset
    /// - circle radius
    pub fn toggle_style(
        self,
        style: impl Fn(ToggleButtonCustomStyle) -> ToggleButtonCustomStyle + 'static,
    ) -> Self {
        self.style(move |s| s.apply_custom(style(Default::default())))
    }
}

impl View for ToggleButton {
    fn id(&self) -> ViewId {
        self.id
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Switch);
        node.set_toggled(if self.state {
            accesskit::Toggled::True
        } else {
            accesskit::Toggled::False
        });
        node.add_action(accesskit::Action::Click);
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Toggle Button".into()
    }

    fn view_style(&self) -> Option<Style> {
        Some(Style::new().keyboard_navigable())
    }

    fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn std::any::Any>) {
        if let Ok(state) = state.downcast::<bool>() {
            self.state = *state;
            self.snap();
            self.id.request_paint();
        }
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        if UpdatePhaseLayout::extract(&cx.event).is_some() {
            self.place_handle();
            return EventPropagation::Stop;
        }

        if cx.phase != Phase::Target {
            return EventPropagation::Continue;
        }

        let toggle_size = self.id.local_rect().size();
        let radius = self.circle_radius(toggle_size);
        let inset = self.inset(toggle_size.width);

        // Click without active capture — simple toggle (pointer click or keyboard activation)

        if cx.target == self.handle.element_id {
            let old = self.state;
            self.handle
                .event(cx, &mut self.state, toggle_size, radius, inset);
            if self.state != old {
                self.id.route_event_with_caused_by(
                    Event::new_custom(ToggleButtonChanged(self.state)),
                    crate::event::RouteKind::Directed {
                        target: self.id.element_id(),
                        phases: Phases::TARGET,
                    },
                    Some(cx.window_event().clone()),
                );
            }
        } else {
            // Click on the track — move handle to click position then capture
            if let Event::Pointer(PointerEvent::Down(pbe)) = &cx.event
                && is_first_button(pbe)
            {
                let old_state = self.state;
                self.handle.position = pbe.state.logical_point().x;
                self.handle.restrict(toggle_size.width, radius, inset);
                self.handle.update_bounds(toggle_size, radius);
                let new_state = self.handle.position >= toggle_size.width / 2.;
                self.handle.moved_on_down = new_state != old_state;
                if let Some(pointer_id) = pbe.pointer.pointer_id {
                    cx.window_state
                        .set_pointer_capture(pointer_id, self.handle.element_id);
                }
                self.id.request_paint();
            }
            if let Event::Interaction(InteractionEvent::Click) = &cx.event {
                let moved = self.handle.dragged || self.handle.moved_on_down;
                self.handle.forget_press();
                if cx.triggered_by.is_some_and(|e| e.is_keyboard_trigger()) || !moved {
                    self.state = !self.state;
                    self.id.request_semantics();
                    self.id.route_event_with_caused_by(
                        Event::new_custom(ToggleButtonChanged(self.state)),
                        crate::event::RouteKind::Directed {
                            target: self.id.element_id(),
                            phases: Phases::TARGET,
                        },
                        Some(cx.window_event().clone()),
                    );
                    self.snap();
                    self.id.request_paint();
                    return EventPropagation::Stop;
                }
                return EventPropagation::Continue;
            }
        }

        EventPropagation::Continue
    }

    fn style_pass(&mut self, cx: &mut crate::context::StyleCx<'_>) {
        if self.style.read(cx) {
            self.place_handle();
            cx.window_state.request_paint(self.id);
        }
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        if cx.target_id == self.handle.element_id {
            let size = self.id.local_rect().size();
            let radius = self.circle_radius(size);
            self.handle.paint(cx, self.style.foreground(), size, radius);
        }
    }
}

/// Represents a custom style for a [ToggleButton].
#[derive(Debug, Default, Clone)]
pub struct ToggleButtonCustomStyle(Style);
impl From<ToggleButtonCustomStyle> for Style {
    fn from(value: ToggleButtonCustomStyle) -> Self {
        value.0
    }
}

impl ToggleButtonCustomStyle {
    /// Create new styles for [ToggleButton].
    pub fn new() -> Self {
        Self(Style::new())
    }

    /// Sets the color of the toggle handle.
    pub fn handle_color(mut self, color: impl Into<Brush>) -> Self {
        self = Self(self.0.set(Foreground, Some(color.into())));
        self
    }

    /// Sets the accent color of the toggle button (same as background color).
    pub fn accent_color(mut self, color: impl Into<Brush>) -> Self {
        self = Self(self.0.background(color));
        self
    }

    /// Sets the inset of the toggle handle from the edge.
    pub fn handle_inset(mut self, inset: impl Into<Length>) -> Self {
        self = Self(self.0.set(ToggleButtonInset, inset));
        self
    }

    /// Sets the radius of the toggle circle.
    pub fn circle_rad(mut self, rad: impl Into<Length>) -> Self {
        self = Self(self.0.set(ToggleButtonCircleRad, rad));
        self
    }

    /// Sets the styles of the toggle button if `cond` is `true`.
    pub fn apply_if(self, cond: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if cond { f(self) } else { self }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use crate::view::ParentView;
    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
    use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
    use winit::event::{ElementState, MouseButton};

    use super::{ToggleButton, ToggleButtonChanged};
    use crate::event::{DragEvent, DragSourceEvent, Event, InteractionEvent};
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::message::{CENTRAL_UPDATE_MESSAGES, UPDATE_MESSAGES, UpdateMessage};
    use crate::view::ViewId;
    use crate::views::{Decorators, Stack};
    use crate::{HasViewId, IntoView};

    const RADIUS: f64 = 8.0;
    const HEIGHT: f64 = 20.0;

    /// The handle's centre x, from the box tree.
    fn handle_x(toggle: ViewId) -> f64 {
        let box_tree = toggle.box_tree();
        let box_tree = box_tree.borrow();
        let node = toggle.element_id().0;
        let handle = *box_tree.children_of(node).first().expect("a handle node");
        box_tree
            .local_bounds(handle)
            .expect("a live handle")
            .center()
            .x
    }

    fn on_x(width: f64, inset: f64) -> f64 {
        width - RADIUS - inset
    }

    fn off_x(inset: f64) -> f64 {
        RADIUS + inset
    }

    /// A toggle of the given width and handle inset in a larger window, run for one frame.
    fn toggle(
        state: RwSignal<bool>,
        width: RwSignal<f64>,
        inset: RwSignal<f64>,
    ) -> (HeadlessHarness, ViewId) {
        let root = TestRoot::new();
        let toggle = ToggleButton::new_rw(state)
            .toggle_style(move |s| s.circle_rad(RADIUS).handle_inset(inset.get()))
            .style(move |s| s.width(width.get()).height(HEIGHT));
        let id = toggle.view_id();
        let view = Stack::vertical()
            .children((toggle,))
            .style(|s| s.size(200.0, 100.0).items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);
        harness.rebuild();
        frame(&mut harness);
        (harness, id)
    }

    fn frame(harness: &mut HeadlessHarness) {
        harness.process_update_no_paint();
        harness.paint();
        harness.process_update_no_paint();
    }

    #[test]
    fn a_toggle_created_on_draws_its_handle_at_the_end() {
        let (_harness, id) = toggle(RwSignal::new(true), RwSignal::new(40.0), RwSignal::new(2.0));
        assert_eq!(handle_x(id), on_x(40.0, 2.0));
    }

    #[test]
    fn a_toggle_widened_while_on_moves_its_handle_to_the_new_end() {
        let width = RwSignal::new(40.0);
        let (mut harness, id) = toggle(RwSignal::new(false), width, RwSignal::new(2.0));
        harness.click(5.0, HEIGHT / 2.0);
        frame(&mut harness);
        assert_eq!(handle_x(id), on_x(40.0, 2.0), "the click turned it on");
        width.set(80.0);
        frame(&mut harness);
        assert_eq!(handle_x(id), on_x(80.0, 2.0));
    }

    #[test]
    fn a_toggle_narrowed_while_on_keeps_its_handle_at_the_end() {
        let width = RwSignal::new(80.0);
        let state = RwSignal::new(false);
        let (mut harness, id) = toggle(state, width, RwSignal::new(2.0));
        state.set(true);
        frame(&mut harness);
        width.set(40.0);
        frame(&mut harness);
        assert_eq!(handle_x(id), on_x(40.0, 2.0));
    }

    #[test]
    fn state_set_from_outside_moves_the_handle() {
        let state = RwSignal::new(false);
        let (mut harness, id) = toggle(state, RwSignal::new(40.0), RwSignal::new(2.0));
        assert_eq!(handle_x(id), off_x(2.0));
        state.set(true);
        frame(&mut harness);
        assert_eq!(handle_x(id), on_x(40.0, 2.0), "on");
        state.set(false);
        frame(&mut harness);
        assert_eq!(handle_x(id), off_x(2.0), "off again");
    }

    #[test]
    fn a_drag_past_the_middle_ends_with_the_handle_at_the_end() {
        let state = RwSignal::new(false);
        let (mut harness, id) = toggle(state, RwSignal::new(40.0), RwSignal::new(2.0));
        let y = HEIGHT / 2.0;
        harness.pointer_down(off_x(2.0), y);
        harness.pointer_move(15.0, y);
        harness.pointer_move(28.0, y);
        harness.pointer_up(28.0, y);
        frame(&mut harness);
        assert!(state.get_untracked(), "the drag turned it on");
        assert_eq!(handle_x(id), on_x(40.0, 2.0));
    }

    #[test]
    fn a_change_gives_the_event_that_caused_it_as_it_was_in_the_window() {
        let root = TestRoot::new();
        let causes = Rc::new(RefCell::new(Vec::new()));
        let heard = causes.clone();
        let toggle = ToggleButton::new_rw(RwSignal::new(false))
            .toggle_style(|s| s.circle_rad(RADIUS).handle_inset(2.0))
            .style(|s| s.width(40.0).height(HEIGHT))
            .on_event_stop(ToggleButtonChanged::listener(), move |cx, _| {
                heard.borrow_mut().push(cx.triggered_by.cloned())
            });
        let id = toggle.view_id();
        let view = Stack::vertical()
            .children((toggle,))
            .style(|s| s.size(200.0, 100.0).items_start().padding_left(100.0));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);
        frame(&mut harness);
        let y = HEIGHT / 2.0;
        harness.pointer_down(100.0 + off_x(2.0), y);
        harness.pointer_move(115.0, y);
        harness.pointer_move(128.0, y);
        harness.pointer_up(128.0, y);
        frame(&mut harness);
        let caused = causes.take();
        let [Some(Event::Drag(DragEvent::Source(DragSourceEvent::Move(drag))))] = &caused[..]
        else {
            panic!("{caused:?}")
        };
        assert_eq!(drag.start_state.logical_point().x, 100.0 + off_x(2.0));

        id.request_focus();
        frame(&mut harness);
        let enter = Key::Named(NamedKey::Enter);
        harness.key_press(enter, Code::Enter, Modifiers::empty());
        frame(&mut harness);
        let caused = causes.take();
        assert!(
            matches!(
                caused[..],
                [Some(Event::Interaction(InteractionEvent::Click))]
            ),
            "{caused:?}"
        );
    }

    #[test]
    fn a_touch_that_the_system_ends_turns_nothing() {
        let state = RwSignal::new(false);
        let (mut harness, id) = toggle(state, RwSignal::new(100.0), RwSignal::new(2.0));
        harness.touch_down(80.0, HEIGHT / 2.0);
        frame(&mut harness);
        harness.send(winit::event::WindowEvent::PointerLeft {
            device_id: None,
            primary: true,
            position: None,
            // The finger that the harness touches with.
            kind: winit::event::PointerKind::Touch(winit::event::FingerId::from_raw(1)),
        });
        frame(&mut harness);
        assert!(!state.get_untracked(), "it turned on");
        assert_eq!(
            handle_x(id),
            off_x(2.0),
            "the handle stayed where the finger was"
        );
        harness.tap(80.0, HEIGHT / 2.0);
        frame(&mut harness);
        assert!(state.get_untracked(), "the next tap");
        assert_eq!(handle_x(id), on_x(100.0, 2.0));
    }

    #[test]
    fn another_button_of_the_mouse_turns_nothing() {
        let state = RwSignal::new(false);
        let (mut harness, id) = toggle(state, RwSignal::new(100.0), RwSignal::new(2.0));
        let places = [(off_x(2.0), "the handle"), (80.0, "the track")];
        let buttons = [MouseButton::Right, MouseButton::Middle, MouseButton::Back];
        for ((x, what), button) in places.iter().flat_map(|p| buttons.map(|b| (*p, b))) {
            let what = format!("{what}, {button:?}");
            harness.mouse_button(x, HEIGHT / 2.0, ElementState::Pressed, button);
            harness.mouse_button(x, HEIGHT / 2.0, ElementState::Released, button);
            frame(&mut harness);
            assert!(!state.get_untracked(), "a click, {what}");
            harness.mouse_button(x, HEIGHT / 2.0, ElementState::Pressed, button);
            harness.pointer_move(90.0, HEIGHT / 2.0);
            harness.mouse_button(90.0, HEIGHT / 2.0, ElementState::Released, button);
            frame(&mut harness);
            assert!(!state.get_untracked(), "{what}");
            assert_eq!(handle_x(id), off_x(2.0), "{what}");
        }
    }

    #[test]
    fn a_relayout_during_a_drag_leaves_the_handle_under_the_pointer() {
        let width = RwSignal::new(40.0);
        let (mut harness, id) = toggle(RwSignal::new(false), width, RwSignal::new(2.0));
        let y = HEIGHT / 2.0;
        harness.pointer_down(off_x(2.0), y);
        harness.pointer_move(14.0, y);
        harness.pointer_move(18.0, y);
        frame(&mut harness);
        assert_eq!(handle_x(id), 18.0, "the drag moved the handle");
        width.set(44.0);
        frame(&mut harness);
        assert_eq!(handle_x(id), 18.0, "a layout mid-drag moved the handle");
    }

    #[test]
    fn an_inset_change_places_the_handle_again() {
        let state = RwSignal::new(false);
        let inset = RwSignal::new(2.0);
        let (mut harness, id) = toggle(state, RwSignal::new(40.0), inset);
        state.set(true);
        frame(&mut harness);
        inset.set(4.0);
        frame(&mut harness);
        assert_eq!(handle_x(id), on_x(40.0, 4.0));
    }

    #[test]
    fn painting_a_toggle_requests_no_layout() {
        let (mut harness, _id) = toggle(
            RwSignal::new(false),
            RwSignal::new(40.0),
            RwSignal::new(2.0),
        );
        harness.paint();
        let central = CENTRAL_UPDATE_MESSAGES.with_borrow(|msgs| {
            msgs.iter().any(|(_, m)| {
                matches!(
                    m,
                    UpdateMessage::RequestLayout | UpdateMessage::RequestQuietLayout
                )
            })
        });
        let local = UPDATE_MESSAGES.with_borrow(|msgs| {
            msgs.values().flatten().any(|m| {
                matches!(
                    m,
                    UpdateMessage::RequestLayout | UpdateMessage::RequestQuietLayout
                )
            })
        });
        assert!(!central && !local, "the paint requested a layout");
    }
}
