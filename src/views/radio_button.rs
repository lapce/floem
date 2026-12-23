//! A radio button, for choosing one value of several.

use std::marker::PhantomData;

use crate::context::EventCx;
use crate::event::Phases;
use crate::event::{Event, RouteKind};
use crate::style::{Style, StyleClass};
use crate::view::{StackOffset, ViewId};
use crate::views::Empty;
use crate::{
    IntoView, custom_event, style_class,
    view::{IntoText, IntoValue, View},
    views::{self, Decorators, Stack},
};
use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate, SignalWith};

style_class!(pub RadioButtonClass);
style_class!(pub RadioButtonDotClass);
style_class!(pub RadioButtonDotSelectedClass);
style_class!(pub LabeledRadioButtonClass);

/// Fired at a [`RadioButton`] when the user makes it the selected one, carrying its value.
///
/// Not fired by a click on the button that is selected already, nor when the button follows a
/// change in what its `selected` closure reads.
#[derive(Debug, Clone, PartialEq)]
pub struct RadioButtonSelected<T: 'static> {
    /// The value the radio button stands for.
    pub value: T,
}
custom_event!(RadioButtonSelected<T> for RadioButton<T>);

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

/// The value shown as selected: `selected`'s, set again whenever what its closure reads changes.
#[cfg_attr(debug_assertions, track_caller)]
fn shown_value<T: Clone + 'static, M>(selected: impl IntoValue<T, M>) -> RwSignal<T> {
    let producer = selected.into_value().into_fn();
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

/// A radio button: a circle that stands for one value of several, with a label beside it if it is
/// given one. It shows as selected while the selected value is its own.
///
/// ```rust
/// # use floem::prelude::*;
/// let size = RwSignal::new(1);
/// RadioButton::new(2, move || size.get())
///     .label("Large")
///     .on_change(move |value| size.set(value));
/// // the same, with the signal written for you
/// RadioButton::new_rw(2, size).label("Large");
/// ```
///
/// [`on_change`](RadioButton::on_change) is the short name for listening for
/// [`RadioButtonSelected`]; listen for that event with [`Decorators::on_event`] when the handler
/// needs the [`EventCx`].
///
/// A radio button is a tab stop, and a click, Enter or Space on it selects it. With a label the
/// radio button is the row of circle and label, so a click on the label counts too.
pub struct RadioButton<T> {
    id: ViewId,
    /// The dot of the button that is selected, in the circle.
    dot: ViewId,
    labeled: bool,
    /// Holds the style of the row once there is a label.
    row_style: StackOffset<Style>,
    value: PhantomData<fn() -> T>,
}

impl<T> RadioButton<T>
where
    T: Eq + PartialEq + Clone + 'static,
{
    /// Creates a radio button that stands for `value` and shows as selected while `selected`
    /// equals it. `selected` is a value, or a closure returning one, which the radio button
    /// follows. See [`IntoValue`].
    ///
    /// A click shows it as selected and fires [`RadioButtonSelected`]; see
    /// [`RadioButton::on_change`].
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<M>(value: T, selected: impl IntoValue<T, M>) -> Self {
        let shown = shown_value(selected);
        let id = ViewId::new();
        let dot = {
            let value = value.clone();
            Empty::new()
                .class(RadioButtonDotClass)
                .style(move |s| s.apply_if(shown.get() != value, |s| s.hide()))
        };
        let dot_id = dot.id();
        id.set_children([dot]);
        let row_style = {
            let view_state = id.state();
            let mut view_state = view_state.borrow_mut();
            let offset = view_state.style.next_offset();
            view_state.style.push(Style::new());
            offset
        };
        RadioButton {
            id,
            dot: dot_id,
            labeled: false,
            row_style,
            value: PhantomData,
        }
        .class(RadioButtonClass)
        .style({
            let value = value.clone();
            move |s| {
                s.keyboard_navigable()
                    .apply_if(shown.get() == value, |s| s.set_selected(true))
            }
        })
        .semantics(radio_button_semantics(value.clone(), shown))
        .on_click(move |cx| {
            if shown.with_untracked(|shown| *shown != value) {
                shown.set(value.clone());
                fire_selected(cx, id, value.clone());
            }
        })
    }

    /// Creates a radio button that stands for `value`, shows as selected while `selected` holds
    /// it, and writes it there when the user selects the button.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_rw(
        value: T,
        selected: impl SignalGet<T> + SignalUpdate<T> + Copy + 'static,
    ) -> Self {
        Self::new(value, move || selected.get()).on_event_stop(
            RadioButtonSelected::listener(),
            move |_cx, event: &RadioButtonSelected<T>| selected.set(event.value.clone()),
        )
    }

    /// Runs `on_change` with the button's value each time the user makes it the selected one: not
    /// on a click on the button that is selected already, and not when the app selects it.
    ///
    /// It is [`on_event_stop`](Decorators::on_event_stop) with [`RadioButtonSelected`]. Each call
    /// adds a handler.
    pub fn on_change(self, on_change: impl Fn(T) + 'static) -> Self {
        self.on_event_stop(
            RadioButtonSelected::listener(),
            move |_cx, selected: &RadioButtonSelected<T>| on_change(selected.value.clone()),
        )
    }

    /// Puts `label` beside the circle: text, or a closure returning it, which the label follows.
    /// See [`IntoText`].
    ///
    /// The radio button is then the row of the two, with [`LabeledRadioButtonClass`]: styles and
    /// listeners given to the button, before or after this, are the row's. A second call replaces
    /// the label.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn label<L>(mut self, label: impl IntoText<L>) -> Self {
        if !self.labeled {
            self.labeled = true;
            self.id.replace_class(
                RadioButtonClass::class_ref(),
                LabeledRadioButtonClass::class_ref(),
            );
            self.id
                .update_style(self.row_style, Style::new().items_center());
        }
        let circle = Stack::new().class(RadioButtonClass);
        circle.id().set_children_ids(vec![self.dot]);
        self.id
            .set_children_vec(vec![circle.into_any(), views::Label::new(label).into_any()]);
        self
    }

    /// A radio button with a label.
    #[doc(hidden)]
    #[deprecated(
        since = "0.3.0",
        note = "use `RadioButton::new(value, selected).label(label)`"
    )]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_labeled<M, L>(
        value: T,
        selected: impl IntoValue<T, M>,
        label: impl IntoText<L>,
    ) -> Self {
        Self::new(value, selected).label(label)
    }

    /// A radio button with a label that writes the signal it shows.
    #[doc(hidden)]
    #[deprecated(
        since = "0.3.0",
        note = "use `RadioButton::new_rw(value, selected).label(label)`"
    )]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_labeled_rw<L>(
        value: T,
        selected: impl SignalGet<T> + SignalUpdate<T> + Copy + 'static,
        label: impl IntoText<L>,
    ) -> Self {
        Self::new_rw(value, selected).label(label)
    }

    /// Calls `action` with the button's value when the user selects it.
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `on_change(|value| ..)`")]
    pub fn on_update(self, action: impl Fn(T) + 'static) -> Self {
        self.on_change(action)
    }
}

impl<T: 'static> View for RadioButton<T> {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_style(&self) -> Option<Style> {
        self.labeled.then(|| Style::new().flex_row())
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "RadioButton".into()
    }
}

/// A radio button that stands for `value` and shows what `selected` returns.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `RadioButton::new(value, selected)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn radio_button<T>(value: T, selected: impl Fn() -> T + 'static) -> RadioButton<T>
where
    T: Eq + PartialEq + Clone + 'static,
{
    RadioButton::new(value, selected)
}

/// A radio button with a label that stands for `value` and shows what `selected` returns.
#[doc(hidden)]
#[deprecated(
    since = "0.3.0",
    note = "use `RadioButton::new(value, selected).label(label)`"
)]
#[cfg_attr(debug_assertions, track_caller)]
pub fn labeled_radio_button<S: std::fmt::Display + 'static, T>(
    value: T,
    selected: impl Fn() -> T + 'static,
    label: impl Fn() -> S + 'static,
) -> RadioButton<T>
where
    T: Eq + PartialEq + Clone + 'static,
{
    RadioButton::new(value, selected).label(label)
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::ParentView;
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
        let _labeled_radio_button =
            RadioButton::new_rw("OptionA".to_string(), actual_value).label(|| "Label for Option A");

        assert_eq!(actual_value.get(), "OptionA");
    }

    #[test]
    fn test_labeled_radio_button_changes_state() {
        let actual_value = RwSignal::new(String::from("OptionA"));
        let _labeled_radio_button =
            RadioButton::new_rw("OptionB".to_string(), actual_value).label(|| "Label for Option B");

        actual_value.set("OptionB".to_string());

        assert_eq!(actual_value.get(), "OptionB");
    }

    /// The views of `radio` with a radio button's circle as their class, as it is drawn.
    fn circle(radio: ViewId) -> ViewId {
        let labeled = radio.children().len() > 1;
        if labeled { radio.children()[0] } else { radio }
    }

    #[test]
    fn an_apps_selected_rule_holds_for_the_selected_button_however_it_is_built() {
        use crate::headless::HeadlessHarness;
        use crate::style::Background;
        use peniko::color::palette::css;

        type Build = fn(i32, RwSignal<i32>) -> RadioButton<i32>;
        let builds: [(&str, Build); 4] = [
            ("new", |n, shown| RadioButton::new(n, move || shown.get())),
            ("new_rw", |n, shown| RadioButton::new_rw(n, shown)),
            ("new, label", |n, shown| {
                RadioButton::new(n, move || shown.get()).label("One")
            }),
            ("new_rw, label", |n, shown| {
                RadioButton::new_rw(n, shown).label("One")
            }),
        ];
        for (name, build) in builds {
            let mut made = None;
            let mut harness = HeadlessHarness::open(
                |_| {
                    let shown = RwSignal::new(1);
                    let radios = [1, 2].map(|n| build(n, shown));
                    made = Some((shown, radios.each_ref().map(|radio| radio.id())));
                    Stack::new().children(radios).style(|s| {
                        s.class(RadioButtonClass, |s| s.selected(|s| s.background(css::RED)))
                    })
                },
                (200.0, 100.0),
            );
            let (shown, ids) = made.unwrap();
            for selected in [1, 2, 1] {
                shown.set(selected);
                harness.settle().unwrap();
                let red = ids.map(|id| {
                    let background = harness.get_computed_style(circle(id)).get(Background);
                    background == Some(css::RED.into())
                });
                assert_eq!(red, [selected == 1, selected == 2], "{name}, {selected}");
            }
        }
    }

    #[test]
    fn a_second_label_takes_the_place_of_the_first() {
        use crate::headless::HeadlessHarness;
        let mut made = None;
        let mut harness = HeadlessHarness::open(
            |_| {
                let radio = RadioButton::new(1, || 1).label("One").label("Two");
                made = Some((radio.id(), radio.dot));
                radio
            },
            (200.0, 100.0),
        );
        harness.settle().unwrap();
        let (radio, dot) = made.unwrap();
        assert_eq!(radio.children().len(), 2);
        assert_eq!(dot.parent(), Some(circle(radio)));
        assert_eq!(circle(radio).children(), [dot]);
        assert!(dot.get_visual_rect().area() > 0.0);
    }
}
