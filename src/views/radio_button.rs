use std::any::Any;
use std::marker::PhantomData;

use crate::context::{EventCx, PaintCx, StyleCx, UpdateCx};
use crate::event::Phases;
use crate::event::{Event, EventPropagation, RouteKind, listener};
use crate::style::{Style, StyleClassRef};
use crate::view::{AnyView, ParentView, ViewId};
use crate::views::Empty;
use crate::{
    IntoView, custom_event,
    style::StyleSelector,
    style_class,
    view::{IntoText, IntoValue, View},
    views::{self, Decorators, Stack},
};
use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};

style_class!(pub RadioButtonClass);
style_class!(pub RadioButtonDotClass);
style_class!(pub RadioButtonDotSelectedClass);
style_class!(pub LabeledRadioButtonClass);

/// Fired at a [`RadioButton`] each time the user activates it, carrying the value it represents.
///
/// Fired on every activation, the already selected button included. Not fired when the radio
/// button follows a change in what its `actual_value` closure reads.
#[derive(Debug, Clone, PartialEq)]
pub struct RadioButtonSelected<T: 'static> {
    /// The value the activated radio button represents.
    pub value: T,
}
custom_event!(RadioButtonSelected<T>);

fn radio_button_svg<T>(represented_value: T, actual_value: impl SignalGet<T> + 'static) -> impl View
where
    T: Eq + PartialEq + Clone + 'static,
{
    Stack::new()
        .children(Empty::new().class(RadioButtonDotClass).style(move |s| {
            s.apply_if(actual_value.get() != represented_value, |s| {
                s.display(taffy::style::Display::None)
            })
        }))
        .class(RadioButtonClass)
}

/// Fills the node of the view that takes a radio button's focus.
fn radio_button_semantics<T>(
    represented_value: T,
    actual_value: impl SignalGet<T> + 'static,
) -> impl Fn(&mut accesskit::Node) + 'static
where
    T: Eq + PartialEq + Clone + 'static,
{
    move |node| {
        node.set_role(accesskit::Role::RadioButton);
        node.set_toggled(if actual_value.get() == represented_value {
            accesskit::Toggled::True
        } else {
            accesskit::Toggled::False
        });
    }
}

/// The shown value: `actual_value`'s, set again whenever what its closure reads changes.
#[cfg_attr(debug_assertions, track_caller)]
fn shown_value<T: Clone + 'static, M>(actual_value: impl IntoValue<T, M>) -> RwSignal<T> {
    let producer = actual_value.into_value().into_fn();
    let state = RwSignal::new(producer());
    Effect::new(move |_| state.set(producer()));
    state
}

/// Fires [`RadioButtonSelected`] with `value` at the radio button `id`.
fn fire_selected<T: Clone + 'static>(cx: &EventCx, id: ViewId, value: T) {
    id.route_event_with_caused_by(
        Event::new_custom(RadioButtonSelected { value }),
        RouteKind::Directed {
            target: id.get_element_id(),
            phases: Phases::TARGET,
        },
        Some(cx.event.clone()),
    );
}

/// A radio button, selected when the value it follows equals the value it represents.
///
/// To react when the user activates a radio button, pass a handler to
/// [`RadioButton::on_change`]:
///
/// ```rust
/// # use floem::prelude::*;
/// let size = RwSignal::new(1);
/// RadioButton::new_labeled(2, move || size.get(), "Large").on_change(move |value| size.set(value));
/// ```
///
/// It listens for [`RadioButtonSelected`], which the radio button fires with the value it
/// represents; listen for that event directly when the handler needs the [`EventCx`].
///
/// The unlabeled forms are the circle; the labeled forms are the row of circle and label.
///
/// # Constructors
/// - [`RadioButton::new`]
/// - [`RadioButton::new_labeled`]
pub struct RadioButton<T> {
    inner: AnyView,
    value: PhantomData<fn() -> T>,
}

impl<T> RadioButton<T>
where
    T: Eq + PartialEq + Clone + 'static,
{
    fn from_inner(inner: impl IntoView) -> Self {
        RadioButton {
            inner: inner.into_any(),
            value: PhantomData,
        }
    }

    fn writing(self, actual_value: impl SignalUpdate<T> + Copy + 'static) -> Self {
        self.on_event_stop(
            RadioButtonSelected::listener(),
            move |_cx, selected: &RadioButtonSelected<T>| actual_value.set(selected.value.clone()),
        )
    }

    /// Creates a new radio button, selected when `actual_value` equals `represented_value`.
    /// `actual_value` is a value or a closure returning one, which the radio button follows. See
    /// [`IntoValue`].
    ///
    /// Activating it shows it as selected and fires [`RadioButtonSelected`]; see
    /// [`RadioButton::on_change`].
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<M>(represented_value: T, actual_value: impl IntoValue<T, M>) -> Self {
        let shown = shown_value(actual_value);
        let semantics = radio_button_semantics(represented_value.clone(), shown);

        let circle = radio_button_svg(represented_value.clone(), shown.read_only());
        let id = circle.id();
        Self::from_inner(
            circle
                .style(|s| s.keyboard_navigable())
                .on_event_stop(listener::Click, move |cx, _| {
                    shown.set(represented_value.clone());
                    fire_selected(cx, id, represented_value.clone());
                })
                .semantics(semantics),
        )
    }

    /// Creates a new radio button with a signal that provides its selected state.
    ///
    /// Use this method when you have a signal that provides the current state of the radio button.
    /// The radio button will automatically update its state based on the signal. It does not
    /// respond to activation.
    pub fn new_get(represented_value: T, actual_value: impl SignalGet<T> + Copy + 'static) -> Self {
        let clone = represented_value.clone();
        let semantics = radio_button_semantics(represented_value.clone(), actual_value);
        Self::from_inner(
            radio_button_svg(represented_value, actual_value)
                .style(move |s| {
                    s.keyboard_navigable()
                        .apply_if(clone == actual_value.get(), |s| s.set_selected(true))
                })
                .semantics(semantics),
        )
    }

    /// Creates a new radio button with a signal that provides and updates its selected state.
    ///
    /// This method is ideal when you need a radio button that not only reflects a signal's state but also updates it.
    /// Clicking the radio button will set the signal to the represented value and fire
    /// [`RadioButtonSelected`].
    pub fn new_rw(
        represented_value: T,
        actual_value: impl SignalGet<T> + SignalUpdate<T> + Copy + 'static,
    ) -> Self {
        let cloneable_represented_value = represented_value.clone();
        let cloneable_represented_value_ = represented_value.clone();

        let circle = radio_button_svg(cloneable_represented_value.clone(), actual_value);
        let id = circle.id();
        Self::from_inner(
            circle
                .style(move |s| {
                    s.keyboard_navigable()
                        .apply_if(cloneable_represented_value_ == actual_value.get(), |s| {
                            s.set_selected(true)
                        })
                })
                .on_event_stop(listener::Click, move |cx, _| {
                    fire_selected(cx, id, cloneable_represented_value.clone());
                })
                .semantics(radio_button_semantics(represented_value, actual_value)),
        )
        .writing(actual_value)
    }

    /// Creates a new labeled radio button, selected as [`RadioButton::new`] is. `label` is text
    /// or a closure returning it, which the radio button follows. See [`IntoText`].
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_labeled<M, L>(
        represented_value: T,
        actual_value: impl IntoValue<T, M>,
        label: impl IntoText<L>,
    ) -> Self {
        let shown = shown_value(actual_value);
        let clone = represented_value.clone();
        let semantics = radio_button_semantics(represented_value.clone(), shown);

        let row = Stack::horizontal();
        let id = row.id();
        Self::from_inner(
            row.children((
                radio_button_svg(represented_value.clone(), shown.read_only()),
                views::Label::new(label),
            ))
            .class(LabeledRadioButtonClass)
            .style(move |s| {
                s.items_center()
                    .keyboard_navigable()
                    .apply_if(clone == shown.get(), |s| {
                        s.apply_selectors(&[StyleSelector::Selected])
                    })
            })
            .on_event_stop(listener::Click, move |cx, _| {
                shown.set(represented_value.clone());
                fire_selected(cx, id, represented_value.clone());
            })
            .semantics(semantics),
        )
    }

    /// Creates a new labeled radio button with a signal that provides its selected state.
    ///
    /// Use this method when you have a signal that provides the current state of the radio button and you also want a label.
    /// The radio button and label will automatically update based on the signal. It does not
    /// respond to activation.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_labeled_get<L>(
        represented_value: T,
        actual_value: impl SignalGet<T> + Copy + 'static,
        label: impl IntoText<L>,
    ) -> Self {
        let clone = represented_value.clone();
        let semantics = radio_button_semantics(represented_value.clone(), actual_value);
        Self::from_inner(
            Stack::horizontal()
                .children((
                    radio_button_svg(represented_value, actual_value),
                    views::Label::new(label),
                ))
                .class(LabeledRadioButtonClass)
                .style(move |s| {
                    s.items_center()
                        .keyboard_navigable()
                        .apply_if(clone == actual_value.get(), |s| s.set_selected(true))
                })
                .semantics(semantics),
        )
    }

    /// Creates a new labeled radio button with a signal that provides and updates its selected state.
    ///
    /// This method is ideal when you need a labeled radio button that not only reflects a signal's state but also updates it.
    /// Clicking the radio button will set the signal to the represented value and fire
    /// [`RadioButtonSelected`].
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_labeled_rw<L>(
        represented_value: T,
        actual_value: impl SignalGet<T> + SignalUpdate<T> + Copy + 'static,
        label: impl IntoText<L>,
    ) -> Self {
        let cloneable_represented_value = represented_value.clone();
        let cloneable_represented_value_ = represented_value.clone();

        let row = Stack::horizontal();
        let id = row.id();
        Self::from_inner(
            row.children((
                radio_button_svg(cloneable_represented_value.clone(), actual_value),
                views::Label::new(label),
            ))
            .class(LabeledRadioButtonClass)
            .style(move |s| {
                s.items_center().keyboard_navigable().apply_if(
                    cloneable_represented_value_.clone() == actual_value.get(),
                    |s| s.set_selected(true),
                )
            })
            .on_event_stop(listener::Click, move |cx, _| {
                fire_selected(cx, id, cloneable_represented_value.clone());
            })
            .semantics(radio_button_semantics(represented_value, actual_value)),
        )
        .writing(actual_value)
    }

    /// Runs `on_change` with the represented value each time the user activates the radio
    /// button, on the [`RadioButtonSelected`] event it fires, the already selected button
    /// included.
    ///
    /// Each call adds a handler. A change in what an `actual_value` closure reads runs none.
    pub fn on_change(self, on_change: impl Fn(T) + 'static) -> Self {
        self.on_event_cont(
            RadioButtonSelected::listener(),
            move |_cx, selected: &RadioButtonSelected<T>| on_change(selected.value.clone()),
        )
    }

    /// Calls `action` with the represented value each time the user activates the radio button.
    #[deprecated(since = "0.3.0", note = "use `RadioButton::on_change`")]
    pub fn on_update(self, action: impl Fn(T) + 'static) -> Self {
        self.on_change(action)
    }
}

impl<T: 'static> View for RadioButton<T> {
    fn id(&self) -> ViewId {
        self.inner.id()
    }

    fn view_style(&self) -> Option<Style> {
        self.inner.view_style()
    }

    fn view_class(&self) -> Option<StyleClassRef> {
        self.inner.view_class()
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "RadioButton".into()
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        View::semantics(&self.inner, node)
    }

    fn update(&mut self, cx: &mut UpdateCx, state: Box<dyn Any>) {
        self.inner.update(cx, state)
    }

    fn style_pass(&mut self, cx: &mut StyleCx<'_>) {
        self.inner.style_pass(cx)
    }

    fn event_capture(&mut self, cx: &mut EventCx) -> EventPropagation {
        self.inner.event_capture(cx)
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        self.inner.event(cx)
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        self.inner.paint(cx)
    }

    fn post_paint(&mut self, cx: &mut PaintCx) {
        self.inner.post_paint(cx)
    }
}

/// Renders a radio button that appears as selected if the signal equals the given enum value.
/// Can be combined with a label and a stack with a click event (as in `examples/widget-gallery`).
#[deprecated(since = "0.3.0", note = "use `RadioButton::new(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn radio_button<T>(
    represented_value: T,
    actual_value: impl Fn() -> T + 'static,
) -> RadioButton<T>
where
    T: Eq + PartialEq + Clone + 'static,
{
    RadioButton::new(represented_value, actual_value)
}

/// Renders a radio button that appears as selected if the signal equals the given enum value.
#[deprecated(since = "0.3.0", note = "use `RadioButton::new_labeled(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn labeled_radio_button<S: std::fmt::Display + 'static, T>(
    represented_value: T,
    actual_value: impl Fn() -> T + 'static,
    label: impl Fn() -> S + 'static,
) -> RadioButton<T>
where
    T: Eq + PartialEq + Clone + 'static,
{
    RadioButton::new_labeled(represented_value, actual_value, label)
}

#[cfg(test)]
mod test {
    use super::*;
    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};

    #[test]
    fn test_radio_button_new_initial_value() {
        let actual_value = RwSignal::new(String::from("Option1"));
        let _radio_button = RadioButton::new_rw("Option1".to_string(), actual_value);
        assert_eq!(actual_value.get(), "Option1");
    }

    #[test]
    fn test_radio_button_new_changes_state() {
        let actual_value = RwSignal::new(String::from("Option1"));
        let _radio_button = RadioButton::new_rw("Option2".to_string(), actual_value);
        actual_value.set("Option2".to_string());
        assert_eq!(actual_value.get(), "Option2");
    }

    #[test]
    fn test_labeled_radio_button_initial_value() {
        let actual_value = RwSignal::new(String::from("OptionA"));
        let _labeled_radio_button = RadioButton::new_labeled_rw(
            "OptionA".to_string(),
            actual_value,
            || "Label for Option A",
        );

        assert_eq!(actual_value.get(), "OptionA");
    }

    #[test]
    fn test_labeled_radio_button_changes_state() {
        let actual_value = RwSignal::new(String::from("OptionA"));
        let _labeled_radio_button = RadioButton::new_labeled_rw(
            "OptionB".to_string(),
            actual_value,
            || "Label for Option B",
        );

        actual_value.set("OptionB".to_string());

        assert_eq!(actual_value.get(), "OptionB");
    }

    #[test]
    fn test_radio_button_new_get() {
        let actual_value = RwSignal::new(String::from("Option1"));
        let _radio_button = RadioButton::new_get("Option1".to_string(), actual_value);
        assert_eq!(actual_value.get(), "Option1");
    }

    #[test]
    fn test_radio_button_new_labeled_get() {
        let actual_value = RwSignal::new(String::from("OptionA"));
        let _labeled_radio_button = RadioButton::new_labeled_get(
            "OptionA".to_string(),
            actual_value,
            || "Label for Option A",
        );

        assert_eq!(actual_value.get(), "OptionA");
    }
}
