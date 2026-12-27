//! A toggle button widget. An example can be found in widget-gallery/button in the floem examples.

use crate::event::KeyEvent;
use std::ops::RangeInclusive;

use floem_reactive::{SignalGet, SignalUpdate, UpdaterEffect};
use peniko::Brush;
use peniko::color::palette;
use peniko::kurbo::{Circle, Point, RoundedRect, RoundedRectRadii, Size};
use ui_events::keyboard::{Key, KeyState, KeyboardEvent, NamedKey};
use ui_events::pointer::PointerEvent;

use crate::custom_event;
use crate::event::CustomEvent;
use crate::unit::FontSizeCx;
use crate::{
    Renderer,
    event::{Event, EventPropagation, FocusEvent, LayoutChanged, is_first_button, listener},
    prelude::*,
    prop, prop_extractor,
    style::{
        Background, BorderBottomLeftRadius, BorderBottomRightRadius, BorderTopLeftRadius,
        BorderTopRightRadius, ContextValue, CustomStylable, CustomStyle, ExprStyle, FontSize,
        Foreground, Height, LineHeight, Style,
    },
    style_class,
    unit::{Length, LengthAuto, Pct},
    view::{AvailableSpace, IntoValue, MeasureCx, ValueSource, View, ViewId},
    views::Decorators,
};

/// Creates a new [Slider] with a function that returns a percentage value.
/// See [Slider] for more documentation
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Slider::new(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn slider<P: Into<Pct>>(percent: impl Fn() -> P + 'static) -> Slider {
    Slider::new(percent)
}

/// The size of a slider's content where neither its style nor its parent gives one.
const NATURAL_SIZE: Size = Size::new(100.0, 15.0);

enum SliderUpdate {
    Percent(f64),
}

prop!(pub EdgeAlign: bool {} = false);
prop!(pub HandleRadius: Length {} = Length::Pct(98.));

prop_extractor! {
    SliderStyle {
        foreground: Foreground,
        handle_radius: HandleRadius,
        edge_align: EdgeAlign,
        font_size: FontSize,
        line_height: LineHeight,
    }
}
style_class!(pub SliderClass);
style_class!(
    /// The class of the whole bar of a [`Slider`].
    pub SliderBarClass
);
style_class!(
    /// The class of the part of a [`Slider`]'s bar before the handle.
    pub SliderAccentBarClass
);

/// The class [`SliderBarClass`] by its old name, which is a type and a value.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `SliderBarClass`")]
pub type BarClass = SliderBarClass;
/// The value of [`BarClass`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `SliderBarClass`")]
#[allow(non_upper_case_globals)]
pub const BarClass: SliderBarClass = SliderBarClass;
/// The class [`SliderAccentBarClass`] by its old name, which is a type and a value.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `SliderAccentBarClass`")]
pub type AccentBarClass = SliderAccentBarClass;
/// The value of [`AccentBarClass`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `SliderAccentBarClass`")]
#[allow(non_upper_case_globals)]
pub const AccentBarClass: SliderAccentBarClass = SliderAccentBarClass;

prop_extractor! {
    BarStyle {
        border_top_left_radius: BorderTopLeftRadius,
        border_top_right_radius: BorderTopRightRadius,
        border_bottom_left_radius: BorderBottomLeftRadius,
        border_bottom_right_radius: BorderBottomRightRadius,
        color: Background,
        height: Height

    }
}

impl BarStyle {
    fn border_radius(&self) -> crate::style::BorderRadius {
        crate::style::BorderRadius {
            top_left: Some(self.border_top_left_radius()),
            top_right: Some(self.border_top_right_radius()),
            bottom_left: Some(self.border_bottom_left_radius()),
            bottom_right: Some(self.border_bottom_right_radius()),
        }
    }
}

impl SliderStyle {
    fn length_resolve_cx(&self) -> FontSizeCx {
        let font_size = self.font_size();
        let line_height = match self.line_height() {
            crate::text::LineHeightValue::Pt(value) => f64::from(value),
            crate::text::LineHeightValue::Normal(multiplier) => font_size * f64::from(multiplier),
        };
        FontSizeCx::new(font_size, line_height)
    }
}

fn border_radius(style: &BarStyle, size: f64, resolve_cx: &FontSizeCx) -> RoundedRectRadii {
    let border_radius = style.border_radius();
    RoundedRectRadii {
        top_left: crate::view::border_radius(
            border_radius.top_left.unwrap_or(Length::Pt(0.0)),
            size,
            resolve_cx,
        ),
        top_right: crate::view::border_radius(
            border_radius.top_right.unwrap_or(Length::Pt(0.0)),
            size,
            resolve_cx,
        ),
        bottom_left: crate::view::border_radius(
            border_radius.bottom_left.unwrap_or(Length::Pt(0.0)),
            size,
            resolve_cx,
        ),
        bottom_right: crate::view::border_radius(
            border_radius.bottom_right.unwrap_or(Length::Pt(0.0)),
            size,
            resolve_cx,
        ),
    }
}

/// State of a slider at a point in time
#[derive(Debug, Copy, Clone, PartialEq)]
pub struct SliderState {
    /// The value in pixels from the start of the slider
    pub px: f64,
    /// The value as a percentage (0.0 to 100.0)
    pub pct: Pct,
    /// The value mapped to the slider's configured range
    pub value: f64,
}

impl SliderState {
    /// Create a new slider state from a percentage
    pub fn from_percent(
        percent: f64,
        range: &RangeInclusive<f64>,
        step: Option<f64>,
        px: f64,
    ) -> Self {
        let value_range = range.end() - range.start();
        let mut value = range.start() + (value_range * (percent / 100.0));

        if let Some(step) = step {
            value = (value / step).round() * step;
        }

        Self {
            px,
            pct: Pct(percent),
            value,
        }
    }
}

/// Fired at a [`Slider`] when the user moves it, by the pointer or by the arrow keys. Not fired
/// when the slider follows the app.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliderChanged {
    /// The new state of the slider
    pub state: SliderState,
}
custom_event!(SliderChanged for Slider, SliderState, |changed| &changed.state);

/// Event fired that has what the state would be at the current mouse position when hovering over a slider
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliderHover {
    /// The state of the slider
    pub state: SliderState,
}
custom_event!(SliderHover for Slider, SliderState, |hover| &hover.state);

/// The percent [`Slider::new`] takes: a [`Pct`], `f32`, `f64` or `i32`, or a closure returning
/// anything that converts into a [`Pct`], which the slider follows.
pub struct SliderPercent {
    percent: ValueSource<f64>,
}

impl<F, P> From<F> for SliderPercent
where
    F: Fn() -> P + 'static,
    P: Into<Pct>,
{
    fn from(percent: F) -> Self {
        SliderPercent {
            percent: ValueSource::Reactive(Box::new(move || percent().into().0)),
        }
    }
}

impl From<Pct> for SliderPercent {
    fn from(percent: Pct) -> Self {
        SliderPercent {
            percent: ValueSource::Static(percent.0),
        }
    }
}

macro_rules! slider_percent_from_number {
    ($($number:ty),*) => {$(
        impl From<$number> for SliderPercent {
            fn from(percent: $number) -> Self {
                Pct::from(percent).into()
            }
        }
    )*};
}

slider_percent_from_number!(f32, f64, i32);

/// **A reactive slider.**
///
/// You can set the slider to a percent value between 0 and 100.
///
/// The slider is composed of four parts: the main view, the background bar, an accent bar, and a handle.
/// The background bar is separate from the main view because it is shortened when `EdgeAlign` is set to false.
///
/// ```rust
/// # use floem::prelude::*;
/// let volume = RwSignal::new(40.pct());
/// slider::Slider::new(move || volume.get()).on_change(move |state| volume.set(state.pct));
/// ```
///
/// [`on_change`](Slider::on_change) is the short name for listening for [`SliderChanged`]. It
/// runs when the user moves the slider, by the pointer or by the arrow keys, and not when the
/// slider follows the app. [`SliderHover`] tells of the value under the pointer:
///
/// ```rust
/// # use floem::prelude::*;
/// # use floem::views::slider::SliderHover;
/// slider::Slider::new(40.pct())
///     .on_event_stop(SliderHover::listener(), |_, state| println!("{:?}", state.pct));
/// ```
///
/// It is 100 wide and 15 high where neither its style nor its place in the layout says otherwise.
///
/// You can also disable event handling with `Style::set_disabled`. This is useful if you want to use
/// the slider as a progress bar.
///
/// **Styling**:
/// You can use the `Slider::slider_style` method to get access to a `SliderCustomStyle` which has
/// convenient functions with documentation for styling all of the properties of the slider.
///
/// Styling Example:
/// ```rust
/// # use floem::prelude::*;
/// # use floem::peniko::Brush;
/// # use floem::style::Foreground;
/// slider::Slider::new(40.pct())
///     .slider_style(|s| {
///         s.edge_align(true)
///             .handle_radius(50.pct())
///             .bar_color(palette::css::BLACK)
///             .bar_radius(100.pct())
///             .accent_bar_color(palette::css::GREEN)
///             .accent_bar_radius(100.pct())
///             .accent_bar_height(100.pct())
///     });
///```
pub struct Slider {
    id: ViewId,
    held: bool,
    state: SliderState,
    prev_percent: f64,
    base_bar_style: BarStyle,
    accent_bar_style: BarStyle,
    handle: Circle,
    base_bar: RoundedRect,
    accent_bar: RoundedRect,
    style: SliderStyle,
    range: RangeInclusive<f64>,
    step: Option<f64>,
    layout: LayoutChanged,
}

impl View for Slider {
    fn id(&self) -> ViewId {
        self.id
    }

    fn update(&mut self, _cx: &mut crate::context::UpdateCx, state: Box<dyn std::any::Any>) {
        if let Ok(update) = state.downcast::<SliderUpdate>() {
            match *update {
                SliderUpdate::Percent(percent) => {
                    self.state = SliderState::from_percent(
                        percent,
                        &self.range,
                        self.step,
                        self.handle_center_for_percent(percent),
                    );
                }
            }
            self.update_shapes();
        }
    }

    fn event(&mut self, cx: &mut crate::context::EventCx) -> EventPropagation {
        if let Some(new_layout) = listener::LayoutChanged::extract(&cx.event) {
            self.post_layout(new_layout);
        }

        let pos_changed = if let Some(action) =
            crate::event::AccessibilityAction::extract(&cx.event)
        {
            self.perform_accessibility_action(&action.request)
        } else {
            match &cx.event {
                Event::Pointer(PointerEvent::Down(press)) if is_first_button(press) => {
                    if let Some(pointer_id) = press.pointer.pointer_id {
                        cx.window_state.set_pointer_capture(pointer_id, self.id);
                    }
                    self.held = true;
                    self.update_state_from_mouse_pos(press.state.logical_point().x);
                    true
                }
                Event::Pointer(PointerEvent::Up(release)) if is_first_button(release) => {
                    let changed = self.held;
                    if self.held {
                        self.update_state_from_mouse_pos(release.state.logical_point().x);
                        self.clamp_percent();
                    }
                    self.held = false;
                    changed
                }
                Event::Pointer(PointerEvent::Move(pu)) => {
                    if self.held {
                        self.update_state_from_mouse_pos(pu.current.logical_point().x);
                        true
                    } else {
                        // Dispatch hover event with state at current position
                        let hover_state = self.state_from_mouse_pos(pu.current.logical_point().x);
                        self.id.route_event(
                            Event::new_custom(SliderHover { state: hover_state }),
                            crate::event::RouteKind::Directed {
                                target: self.id.element_id(),
                                phases: crate::event::Phases::TARGET,
                            },
                        );
                        false
                    }
                }
                Event::Focus(FocusEvent::Lost)
                | Event::PointerCapture(crate::event::PointerCaptureEvent::Lost(_)) => {
                    self.held = false;
                    false
                }
                Event::Key(KeyEvent {
                    event:
                        KeyboardEvent {
                            state: KeyState::Down,
                            key,
                            ..
                        },
                    ..
                }) => {
                    if *key == Key::Named(NamedKey::ArrowLeft) {
                        let new_percent = (self.state.pct.0 - 10.).clamp(0., 100.);
                        self.update_state_from_percent(new_percent);
                        true
                    } else if *key == Key::Named(NamedKey::ArrowRight) {
                        let new_percent = (self.state.pct.0 + 10.).clamp(0., 100.);
                        self.update_state_from_percent(new_percent);
                        true
                    } else {
                        false
                    }
                }
                _ => false,
            }
        };

        self.clamp_percent();

        if pos_changed && self.state.pct.0 != self.prev_percent {
            self.id.route_event(
                Event::new_custom(SliderChanged { state: self.state }),
                crate::event::RouteKind::Directed {
                    target: self.id.element_id(),
                    phases: crate::event::Phases::TARGET,
                },
            );
            self.update_shapes();
        }

        EventPropagation::Continue
    }

    fn measure(&mut self, cx: &mut MeasureCx) -> Option<Size> {
        // It can be as narrow as its place, so a full row shrinks it.
        let width = match cx.available_width() {
            AvailableSpace::MinContent => 0.0,
            _ => NATURAL_SIZE.width,
        };
        Some(Size::new(width, NATURAL_SIZE.height))
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Slider);
        node.set_numeric_value(self.state.value);
        node.set_min_numeric_value(*self.range.start());
        node.set_max_numeric_value(*self.range.end());
        node.set_numeric_value_step(self.accessibility_step());
        node.set_numeric_value_jump((self.range.end() - self.range.start()) / 10.0);
        node.add_action(accesskit::Action::Increment);
        node.add_action(accesskit::Action::Decrement);
        node.add_action(accesskit::Action::SetValue);
    }

    fn style_pass(&mut self, cx: &mut crate::context::StyleCx<'_>) {
        let style = cx.style();
        let mut paint = false;

        let base_bar_style = style.clone().apply_class(SliderBarClass);
        paint |= self.base_bar_style.read_style(cx, &base_bar_style);

        let accent_bar_style = style.apply_class(SliderAccentBarClass);
        paint |= self.accent_bar_style.read_style(cx, &accent_bar_style);
        paint |= self.style.read(cx);
        if paint {
            cx.window_state.request_paint(self.id);
        }
    }

    fn paint(&mut self, cx: &mut crate::context::PaintCx) {
        cx.fill(
            &self.base_bar,
            &self
                .base_bar_style
                .color()
                .unwrap_or(palette::css::BLACK.into()),
            0.,
        );
        // Apply temporary clip for accent bar
        cx.clip(&self.base_bar);
        cx.fill(
            &self.accent_bar,
            &self
                .accent_bar_style
                .color()
                .unwrap_or(palette::css::TRANSPARENT.into()),
            0.,
        );
        cx.clear_clip();

        if let Some(color) = self.style.foreground() {
            cx.fill(&self.handle, &color, 0.);
        }
    }
}

impl Slider {
    /// Create a new slider at `percent`: a percent, or a closure returning one, which the slider
    /// follows. See [`SliderPercent`].
    ///
    /// Listen to slider changes using the `SliderChanged` event:
    ///
    /// # Example
    /// ```rust
    /// # use floem::event::EventPropagation;
    /// # use floem::prelude::*;
    /// # use floem::views::slider::{self, SliderChanged};
    /// let percent = RwSignal::new(40.pct());
    ///
    /// slider::Slider::new(move || percent.get())
    ///     .on_event(SliderChanged::listener(), move |cx, event| {
    ///         percent.set(event.pct);
    ///         EventPropagation::Continue
    ///     })
    ///     .slider_style(|s| {
    ///         s.handle_radius(0)
    ///             .bar_radius(25.pct())
    ///             .accent_bar_radius(25.pct())
    ///     })
    ///     .style(|s| s.width(200));
    /// ```
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(percent: impl Into<SliderPercent>) -> Self {
        let id = ViewId::new();
        id.register_listener(LayoutChanged::listener_key());
        let initial_percent = percent.into().percent.follow(move |percent| {
            id.update_state(SliderUpdate::Percent(percent));
        });

        let state = SliderState {
            px: 0.0,
            pct: Pct(initial_percent),
            value: initial_percent,
        };

        Slider {
            id,
            held: false,
            state,
            prev_percent: 0.0,
            handle: Default::default(),
            base_bar_style: Default::default(),
            accent_bar_style: Default::default(),
            base_bar: Default::default(),
            accent_bar: Default::default(),
            layout: LayoutChanged {
                new_box: Default::default(),
                new_content_box: Default::default(),
            },
            style: Default::default(),
            range: 0.0..=100.0,
            step: None,
        }
        .class(SliderClass)
    }

    /// Create a new reactive slider.
    ///
    /// This automatically hooks up the event logic and keeps the signal up to date.
    ///
    /// If you need more control over the getting and setting of the value you will want to use [`Slider::new`] which gives you more control but does not automatically keep a signal up to date.
    ///
    /// # Example
    /// ```rust
    /// # use floem::prelude::*;
    /// let percent = RwSignal::new(40.pct());
    ///
    /// slider::Slider::new_rw(percent)
    ///     .slider_style(|s| {
    ///         s.handle_radius(0)
    ///             .bar_radius(25.pct())
    ///             .accent_bar_radius(25.pct())
    ///     })
    ///     .style(|s| s.width(200));
    /// ```
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_rw(percent: impl SignalGet<Pct> + SignalUpdate<Pct> + Copy + 'static) -> Self {
        Self::new(move || percent.get()).on_change(move |state| percent.set(state.pct))
    }

    /// Runs `on_change` with the slider's new state each time the user moves it, by the pointer or
    /// by the arrow keys, not when the app does.
    ///
    /// It is [`on_event_stop`](Decorators::on_event_stop) with [`SliderChanged`]. Each call adds a
    /// handler.
    pub fn on_change(self, on_change: impl Fn(SliderState) + 'static) -> Self {
        self.on_event_stop(SliderChanged::listener(), move |_cx, state| {
            on_change(*state)
        })
    }

    /// Create a new ranged slider at `value`: a value in `range`, or a closure returning one,
    /// which the slider follows. See [`IntoValue`].
    ///
    /// [`on_change`](Slider::on_change) is given the new value in `value`.
    ///
    /// # Example
    /// ```rust
    /// # use floem::prelude::*;
    /// let value = RwSignal::new(-25.0);
    /// let range = -50.0..=100.0;
    ///
    /// slider::Slider::new_ranged(move || value.get(), range)
    ///     .step(5.0)
    ///     .on_change(move |state| value.set(state.value))
    ///     .slider_style(|s| {
    ///         s.handle_radius(0)
    ///             .bar_radius(25.pct())
    ///             .accent_bar_radius(25.pct())
    ///     })
    ///     .style(|s| s.width(200));
    /// ```
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_ranged<M>(value: impl IntoValue<f64, M>, range: RangeInclusive<f64>) -> Self {
        let value = value.into_value().into_fn();
        let id = ViewId::new();
        id.register_listener(LayoutChanged::listener_key());

        let cloned_range = range.clone();

        let initial_percent = UpdaterEffect::new(
            move || {
                let value_range = range.end() - range.start();
                ((value() - range.start()) / value_range) * 100.0
            },
            move |percent| {
                id.update_state(SliderUpdate::Percent(percent));
            },
        );

        let state = SliderState::from_percent(initial_percent, &cloned_range, None, 0.0);

        Slider {
            id,
            held: false,
            state,
            prev_percent: 0.0,
            handle: Default::default(),
            base_bar_style: Default::default(),
            accent_bar_style: Default::default(),
            base_bar: Default::default(),
            accent_bar: Default::default(),
            layout: LayoutChanged {
                new_box: Default::default(),
                new_content_box: Default::default(),
            },
            style: Default::default(),
            range: cloned_range,
            step: None,
        }
        .class(SliderClass)
    }

    fn post_layout(&mut self, layout_changed: &LayoutChanged) {
        self.layout = *layout_changed;
        self.update_shapes();
    }

    fn clamp_percent(&mut self) {
        let clamped = self.state.pct.0.clamp(0., 100.);
        if clamped != self.state.pct.0 {
            self.update_state_from_percent(clamped);
        }
    }

    fn handle_center(&self) -> f64 {
        self.handle_center_for_percent(self.state.pct.0)
    }

    fn handle_center_for_percent(&self, percent: f64) -> f64 {
        let width = self.layout.new_box.size().width - self.handle.radius * 2.;
        width * (percent / 100.) + self.handle.radius
    }

    /// What `Increment` and `Decrement` move by: the step, else a tenth of the range.
    fn accessibility_step(&self) -> f64 {
        self.step
            .unwrap_or((self.range.end() - self.range.start()) / 10.0)
    }

    /// Applies `Increment`, `Decrement` or `SetValue`. Returns whether it was one of them.
    fn perform_accessibility_action(&mut self, request: &accesskit::ActionRequest) -> bool {
        let value = match (request.action, &request.data) {
            (accesskit::Action::Increment, _) => self.state.value + self.accessibility_step(),
            (accesskit::Action::Decrement, _) => self.state.value - self.accessibility_step(),
            (accesskit::Action::SetValue, Some(accesskit::ActionData::NumericValue(value))) => {
                *value
            }
            _ => return false,
        };
        let (start, end) = (*self.range.start(), *self.range.end());
        if end <= start {
            return false;
        }
        let value = match self.step {
            Some(step) => (value / step).round() * step,
            None => value,
        }
        .clamp(start, end);
        let percent = (value - start) / (end - start) * 100.0;
        self.state = SliderState {
            px: self.handle_center_for_percent(percent),
            pct: Pct(percent),
            value,
        };
        self.id.request_semantics();
        true
    }

    /// Update the slider state from a mouse position
    fn update_state_from_mouse_pos(&mut self, mouse_x: f64) {
        let percent = self.mouse_pos_to_percent(mouse_x);
        self.update_state_from_percent(percent);
    }

    /// Update the slider state from a percentage
    fn update_state_from_percent(&mut self, percent: f64) {
        self.state = SliderState::from_percent(
            percent,
            &self.range,
            self.step,
            self.handle_center_for_percent(percent),
        );
        self.id.request_semantics();
    }

    /// Create a slider state from a mouse position without updating self
    fn state_from_mouse_pos(&self, mouse_x: f64) -> SliderState {
        let percent = self.mouse_pos_to_percent(mouse_x);
        SliderState::from_percent(
            percent,
            &self.range,
            self.step,
            self.handle_center_for_percent(percent),
        )
    }

    fn update_shapes(&mut self) {
        self.clamp_percent();
        let size = self.layout.box_local().size();
        let resolve_cx = self.style.length_resolve_cx();

        let circle_radius = self.calculate_handle_radius();
        let width = size.width - circle_radius * 2.;
        let center = width * (self.state.pct.0 / 100.) + circle_radius;
        let circle_point = Point::new(center, size.height / 2.);
        self.handle = crate::kurbo::Circle::new(circle_point, circle_radius);

        let base_bar_height = self
            .base_bar_style
            .height()
            .resolve(size.height, &resolve_cx)
            .unwrap_or(size.height);
        let accent_bar_height = self
            .accent_bar_style
            .height()
            .resolve(size.height, &resolve_cx)
            .unwrap_or(size.height);

        let base_bar_radii = border_radius(&self.base_bar_style, base_bar_height / 2., &resolve_cx);
        let accent_bar_radii =
            border_radius(&self.accent_bar_style, accent_bar_height / 2., &resolve_cx);

        let mut base_bar_length = size.width;
        if !self.style.edge_align() {
            base_bar_length -= self.handle.radius * 2.;
        }

        let base_bar_y_start = size.height / 2. - base_bar_height / 2.;
        let accent_bar_y_start = size.height / 2. - accent_bar_height / 2.;

        let bar_x_start = if self.style.edge_align() {
            0.
        } else {
            self.handle.radius
        };

        self.base_bar = peniko::kurbo::Rect::new(
            bar_x_start,
            base_bar_y_start,
            bar_x_start + base_bar_length,
            base_bar_y_start + base_bar_height,
        )
        .to_rounded_rect(base_bar_radii);
        self.accent_bar = peniko::kurbo::Rect::new(
            bar_x_start,
            accent_bar_y_start,
            self.handle_center(),
            accent_bar_y_start + accent_bar_height,
        )
        .to_rounded_rect(accent_bar_radii);

        self.prev_percent = self.state.pct.0;
        self.id.request_paint();
    }

    /// Calculate the handle radius based on current size and style
    fn calculate_handle_radius(&self) -> f64 {
        let size = self.layout.new_box.size();
        let basis = size.width.min(size.height) / 2.0;
        self.style
            .handle_radius()
            .resolve(basis, &self.style.length_resolve_cx())
    }

    /// Convert mouse x position to percentage, taking handle radius into account
    fn mouse_pos_to_percent(&self, mouse_x: f64) -> f64 {
        let size = self.layout.new_box.size();
        if size.width == 0.0 {
            return 0.0;
        }

        let handle_radius = self.calculate_handle_radius();

        // Clamp mouse position to handle center bounds
        let clamped_x = mouse_x.clamp(handle_radius, size.width - handle_radius);

        // Convert to percentage within the available range
        let available_width = size.width - handle_radius * 2.;
        if available_width <= 0.0 {
            return 0.0;
        }

        let relative_pos = clamped_x - handle_radius;
        (relative_pos / available_width * 100.0).clamp(0.0, 100.0)
    }

    /// Sets the custom style properties of the `Slider`.
    pub fn slider_style(
        self,
        style: impl Fn(SliderCustomStyle) -> SliderCustomStyle + 'static,
    ) -> Self {
        self.custom_style(style)
    }

    /// Sets the step spacing of the `Slider`.
    pub fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }
}

#[derive(Debug, Default, Clone)]
pub struct SliderCustomStyle(Style);
impl From<SliderCustomStyle> for Style {
    fn from(val: SliderCustomStyle) -> Self {
        val.0
    }
}
impl From<Style> for SliderCustomStyle {
    fn from(val: Style) -> Self {
        Self(val)
    }
}
impl CustomStyle for SliderCustomStyle {
    type StyleClass = SliderClass;
}

impl CustomStylable<SliderCustomStyle> for Slider {
    type DV = Self;
}

impl SliderCustomStyle {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the color of the slider handle.
    ///
    /// # Arguments
    /// * `color` - An optional `Brush` that sets the handle's color.
    pub fn handle_color(mut self, color: impl Into<Brush>) -> Self {
        let color = color.into();
        self = SliderCustomStyle(self.0.set(Foreground, Some(color)));
        self
    }

    /// Sets the edge alignment of the slider handle.
    ///
    /// # Arguments
    /// * `align` - A boolean value that determines the alignment of the handle. If `true`, the edges of the handle are within the bar at 0% and 100%. If `false`, the bars are shortened and the handle's center appears at the ends of the bar.
    pub fn edge_align(mut self, align: bool) -> Self {
        self = SliderCustomStyle(self.0.set(EdgeAlign, align));
        self
    }

    /// Sets the radius of the slider handle.
    ///
    /// # Arguments
    /// * `radius` - A `PxPct` value that sets the handle's radius. This can be a pixel value or a percent value relative to the main height of the view.
    pub fn handle_radius(mut self, radius: impl Into<Length>) -> Self {
        self = SliderCustomStyle(self.0.set(HandleRadius, radius));
        self
    }

    /// Sets the color of the slider's bar.
    ///
    /// # Arguments
    /// * `color` - An optional `Brush` that sets the bar's background color.
    pub fn bar_color(mut self, color: impl Into<Brush>) -> Self {
        let color = color.into();
        self = SliderCustomStyle(self.0.class(SliderBarClass, move |s| {
            s.set(Background, Some(color).clone())
        }));
        self
    }

    /// Sets the border radius of the slider's bar.
    ///
    /// # Arguments
    /// * `radius` - A `PxPct` value that sets the bar's border radius. This can be a pixel value or a percent value relative to the bar's height.
    pub fn bar_radius(mut self, radius: impl Into<Length>) -> Self {
        self = SliderCustomStyle(self.0.class(SliderBarClass, |s| s.border_radius(radius)));
        self
    }

    /// Sets the height of the slider's bar.
    ///
    /// # Arguments
    /// * `height` - A `PxPctAuto` value that sets the bar's height. This can be a pixel value, a percent value relative to the view's height, or `Auto` to use the view's height.
    pub fn bar_height(mut self, height: impl Into<LengthAuto>) -> Self {
        self = SliderCustomStyle(self.0.class(SliderBarClass, |s| s.height(height)));
        self
    }

    /// Sets the color of the slider's accent bar.
    ///
    /// # Arguments
    /// * `color` - A `Brush` that sets the accent bar's background color.
    pub fn accent_bar_color(mut self, color: impl Into<Brush>) -> Self {
        let color = Some(color.into());
        self = SliderCustomStyle(self.0.class(SliderAccentBarClass, move |s| {
            s.set(Background, color.clone())
        }));
        self
    }

    /// Sets the border radius of the slider's accent bar.
    ///
    /// # Arguments
    /// * `radius` - A `PxPct` value that sets the accent bar's border radius. This can be a pixel value or a percent value relative to the accent bar's height.
    pub fn accent_bar_radius(mut self, radius: impl Into<Length>) -> Self {
        self = SliderCustomStyle(
            self.0
                .class(SliderAccentBarClass, |s| s.border_radius(radius)),
        );
        self
    }

    /// Sets the height of the slider's accent bar.
    ///
    /// # Arguments
    /// * `height` - A `PxPctAuto` value that sets the accent bar's height. This can be a pixel value, a percent value relative to the view's height, or `Auto` to use the view's height.
    pub fn accent_bar_height(mut self, height: impl Into<LengthAuto>) -> Self {
        self = SliderCustomStyle(self.0.class(SliderAccentBarClass, |s| s.height(height)));
        self
    }
}

#[derive(Debug, Default, Clone)]
pub struct SliderCustomExprStyle(Style);
impl From<SliderCustomExprStyle> for Style {
    fn from(val: SliderCustomExprStyle) -> Self {
        val.0
    }
}
impl From<Style> for SliderCustomExprStyle {
    fn from(val: Style) -> Self {
        Self(val)
    }
}
impl SliderCustomExprStyle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn handle_color<T>(mut self, color: ContextValue<T>) -> Self
    where
        T: Into<Option<Brush>> + 'static,
    {
        self = SliderCustomExprStyle(
            ExprStyle::from(self.0)
                .set_context_opt(Foreground, color.map(Into::into))
                .into(),
        );
        self
    }

    pub fn edge_align<T>(mut self, align: ContextValue<T>) -> Self
    where
        T: Into<bool> + 'static,
    {
        self = SliderCustomExprStyle(
            ExprStyle::from(self.0)
                .set_context(EdgeAlign, align.map(Into::into))
                .into(),
        );
        self
    }

    pub fn handle_radius<T>(mut self, radius: ContextValue<T>) -> Self
    where
        T: Into<Length> + 'static,
    {
        self = SliderCustomExprStyle(
            ExprStyle::from(self.0)
                .set_context(HandleRadius, radius.map(Into::into))
                .into(),
        );
        self
    }

    pub fn bar_color<T>(mut self, color: ContextValue<T>) -> Self
    where
        T: Into<Option<Brush>> + 'static,
    {
        let color = color.map(Into::into);
        self = SliderCustomExprStyle(self.0.class(SliderBarClass, move |s| {
            ExprStyle::from(s)
                .set_context_opt(Background, color.clone())
                .into()
        }));
        self
    }

    pub fn bar_radius<T>(mut self, radius: ContextValue<T>) -> Self
    where
        T: Into<Length> + 'static,
    {
        self = SliderCustomExprStyle(self.0.class(SliderBarClass, move |s| {
            ExprStyle::from(s).border_radius(radius.clone()).into()
        }));
        self
    }

    pub fn bar_height<T>(mut self, height: ContextValue<T>) -> Self
    where
        T: Into<LengthAuto> + 'static,
    {
        self = SliderCustomExprStyle(self.0.class(SliderBarClass, move |s| {
            ExprStyle::from(s).height(height.clone()).into()
        }));
        self
    }

    pub fn accent_bar_color<T>(mut self, color: ContextValue<T>) -> Self
    where
        T: Into<Brush> + 'static,
    {
        let color = color.map(|color| Some(color.into()));
        self = SliderCustomExprStyle(self.0.class(SliderAccentBarClass, move |s| {
            ExprStyle::from(s)
                .set_context_opt(Background, color.clone())
                .into()
        }));
        self
    }

    pub fn accent_bar_radius<T>(mut self, radius: ContextValue<T>) -> Self
    where
        T: Into<Length> + 'static,
    {
        self = SliderCustomExprStyle(self.0.class(SliderAccentBarClass, move |s| {
            ExprStyle::from(s).border_radius(radius.clone()).into()
        }));
        self
    }

    pub fn accent_bar_height<T>(mut self, height: ContextValue<T>) -> Self
    where
        T: Into<LengthAuto> + 'static,
    {
        self = SliderCustomExprStyle(self.0.class(SliderAccentBarClass, move |s| {
            ExprStyle::from(s).height(height.clone()).into()
        }));
        self
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::Slider;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::style::Style;
    use crate::unit::UnitExt;
    use crate::view::{ParentView, View};
    use crate::views::{Decorators, Stack};

    #[test]
    fn a_right_click_leaves_the_value() {
        let root = TestRoot::new();
        let changed = Rc::new(Cell::new(0));
        let slider = Slider::new(|| 10.pct())
            .on_change({
                let changed = changed.clone();
                move |_| changed.set(changed.get() + 1)
            })
            .style(|s| s.size(100, 20));
        let mut harness = HeadlessHarness::new_with_size(root, slider, 200., 100.);
        harness.secondary_click(80., 10.);
        assert_eq!(changed.get(), 0);
        harness.click(80., 10.);
        assert!(changed.get() > 0, "a click");

        harness.pointer_down(50., 10.);
        harness.secondary_click(60., 10.);
        let before = changed.get();
        harness.pointer_move(80., 10.);
        assert!(changed.get() > before, "a right click in a drag ends it");
    }

    #[test]
    fn a_slider_has_a_size_of_its_own_where_nothing_gives_it_one() {
        type Styled = fn(Style) -> Style;
        let alone: Styled = |s| s;
        // In a box of 300 by 200, one that packs its children at the start and one that stretches.
        let cases: [(&str, Styled, Styled, (f64, f64)); 10] = [
            ("in a row", |s| s.items_start(), alone, (100.0, 15.0)),
            (
                "in a column",
                |s| s.flex_col().items_start(),
                alone,
                (100.0, 15.0),
            ),
            (
                "with a width",
                |s| s.flex_col(),
                |s| s.width(200),
                (200.0, 15.0),
            ),
            (
                "with a height",
                |s| s.items_start(),
                |s| s.height(30),
                (100.0, 30.0),
            ),
            ("stretched in a row", alone, alone, (100.0, 200.0)),
            (
                "stretched in a column",
                |s| s.flex_col(),
                alone,
                (300.0, 15.0),
            ),
            (
                "growing",
                |s| s.items_start(),
                |s| s.flex_grow(1.0),
                (300.0, 15.0),
            ),
            (
                "no room",
                |s| s.items_start().width(40),
                alone,
                (40.0, 15.0),
            ),
            ("low", |s| s.flex_col(), |s| s.height(4), (300.0, 4.0)),
            (
                "with a padding",
                |s| s.items_start(),
                |s| s.padding(5),
                (110.0, 25.0),
            ),
        ];
        for theme in [true, false] {
            for (what, around, styled, expected) in cases {
                let root = TestRoot::new();
                let slider = Slider::new(50.pct());
                let id = slider.id();
                let view = Stack::new()
                    .children(slider.style(styled))
                    .style(move |s| around(s.size(300, 200)));
                let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
                if !theme {
                    harness.with_window(|window| window.window_state.drop_default_look());
                }
                harness.rebuild();
                let rect = harness.layout_rect_in_parent(id);
                assert_eq!(
                    (rect.width(), rect.height()),
                    expected,
                    "{what}, theme: {theme}"
                );
            }
        }
    }
}
