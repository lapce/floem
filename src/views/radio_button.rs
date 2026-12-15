use crate::view::ParentView;
use crate::views::Empty;
use crate::{
    IntoView,
    style::StyleSelector,
    style_class,
    view::View,
    views::{self, Decorators, Stack},
};
use floem_reactive::{SignalGet, SignalUpdate};

use super::{ValueContainer, create_value_container_signals};

style_class!(pub RadioButtonClass);
style_class!(pub RadioButtonDotClass);
style_class!(pub RadioButtonDotSelectedClass);
style_class!(pub LabeledRadioButtonClass);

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

/// The `RadioButton` struct provides various methods to create and manage radio buttons.
///
/// # Constructors
/// - [`RadioButton::new`]
/// - [`RadioButton::new_labeled`]
pub struct RadioButton;

impl RadioButton {
    /// Creates a new radio button with a closure that determines its selected state.
    ///
    /// This method is useful when you want a radio button whose state is determined by a closure.
    /// The state can be dynamically updated by the closure, and the radio button will reflect these changes.
    #[allow(clippy::new_ret_no_self)]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<T>(represented_value: T, actual_value: impl Fn() -> T + 'static) -> ValueContainer<T>
    where
        T: Eq + PartialEq + Clone + 'static,
    {
        let (inbound_signal, outbound_signal) = create_value_container_signals(actual_value);

        let semantics = radio_button_semantics(represented_value.clone(), inbound_signal);

        ValueContainer::new(
            radio_button_svg(represented_value.clone(), inbound_signal.read_only())
                .style(|s| s.keyboard_navigable())
                .action(move || {
                    outbound_signal.set(represented_value.clone());
                })
                .semantics(semantics),
            move || outbound_signal.get(),
        )
    }

    /// Creates a new radio button with a signal that provides its selected state.
    ///
    /// Use this method when you have a signal that provides the current state of the radio button.
    /// The radio button will automatically update its state based on the signal.
    pub fn new_get<T>(
        represented_value: T,
        actual_value: impl SignalGet<T> + Copy + 'static,
    ) -> impl IntoView
    where
        T: Eq + PartialEq + Clone + 'static,
    {
        let clone = represented_value.clone();
        let semantics = radio_button_semantics(represented_value.clone(), actual_value);
        radio_button_svg(represented_value, actual_value)
            .style(move |s| {
                s.keyboard_navigable()
                    .apply_if(clone == actual_value.get(), |s| s.set_selected(true))
            })
            .semantics(semantics)
    }

    /// Creates a new radio button with a signal that provides and updates its selected state.
    ///
    /// This method is ideal when you need a radio button that not only reflects a signal's state but also updates it.
    /// Clicking the radio button will set the signal to the represented value.
    pub fn new_rw<T>(
        represented_value: T,
        actual_value: impl SignalGet<T> + SignalUpdate<T> + Copy + 'static,
    ) -> impl IntoView
    where
        T: Eq + PartialEq + Clone + 'static,
    {
        let cloneable_represented_value = represented_value.clone();
        let cloneable_represented_value_ = represented_value.clone();

        radio_button_svg(cloneable_represented_value.clone(), actual_value)
            .style(move |s| {
                s.keyboard_navigable()
                    .apply_if(cloneable_represented_value_ == actual_value.get(), |s| {
                        s.set_selected(true)
                    })
            })
            .action(move || {
                actual_value.set(cloneable_represented_value.clone());
            })
            .semantics(radio_button_semantics(represented_value, actual_value))
    }

    /// Creates a new labeled radio button with a closure that determines its selected state.
    ///
    /// This method is useful when you want a labeled radio button whose state is determined by a closure.
    /// The label is also provided by a closure, allowing for dynamic updates.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_labeled<S: std::fmt::Display + 'static, T>(
        represented_value: T,
        actual_value: impl Fn() -> T + 'static,
        label: impl Fn() -> S + 'static,
    ) -> ValueContainer<T>
    where
        T: Eq + PartialEq + Clone + 'static,
    {
        let (inbound_signal, outbound_signal) = create_value_container_signals(actual_value);
        let clone = represented_value.clone();
        let semantics = radio_button_semantics(represented_value.clone(), inbound_signal);

        ValueContainer::new(
            Stack::horizontal()
                .children((
                    radio_button_svg(represented_value.clone(), inbound_signal.read_only()),
                    views::Label::derived(label),
                ))
                .class(LabeledRadioButtonClass)
                .style(move |s| {
                    s.items_center()
                        .keyboard_navigable()
                        .apply_if(clone == inbound_signal.get(), |s| {
                            s.apply_selectors(&[StyleSelector::Selected])
                        })
                })
                .action(move || {
                    outbound_signal.set(represented_value.clone());
                })
                .semantics(semantics),
            move || outbound_signal.get(),
        )
    }

    /// Creates a new labeled radio button with a signal that provides its selected state.
    ///
    /// Use this method when you have a signal that provides the current state of the radio button and you also want a label.
    /// The radio button and label will automatically update based on the signal.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_labeled_get<S: std::fmt::Display + 'static, T>(
        represented_value: T,
        actual_value: impl SignalGet<T> + Copy + 'static,
        label: impl Fn() -> S + 'static,
    ) -> impl IntoView
    where
        T: Eq + PartialEq + Clone + 'static,
    {
        let clone = represented_value.clone();
        let semantics = radio_button_semantics(represented_value.clone(), actual_value);
        Stack::horizontal()
            .children((
                radio_button_svg(represented_value, actual_value),
                views::Label::derived(label),
            ))
            .class(LabeledRadioButtonClass)
            .style(move |s| {
                s.items_center()
                    .keyboard_navigable()
                    .apply_if(clone == actual_value.get(), |s| s.set_selected(true))
            })
            .semantics(semantics)
    }

    /// Creates a new labeled radio button with a signal that provides and updates its selected state.
    ///
    /// This method is ideal when you need a labeled radio button that not only reflects a signal's state but also updates it.
    /// Clicking the radio button will set the signal to the represented value.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_labeled_rw<S: std::fmt::Display + 'static, T>(
        represented_value: T,
        actual_value: impl SignalGet<T> + SignalUpdate<T> + Copy + 'static,
        label: impl Fn() -> S + 'static,
    ) -> impl IntoView
    where
        T: Eq + PartialEq + Clone + 'static,
    {
        let cloneable_represented_value = represented_value.clone();
        let cloneable_represented_value_ = represented_value.clone();

        Stack::horizontal()
            .children((
                radio_button_svg(cloneable_represented_value.clone(), actual_value),
                views::Label::derived(label),
            ))
            .class(LabeledRadioButtonClass)
            .style(move |s| {
                s.items_center().keyboard_navigable().apply_if(
                    cloneable_represented_value_.clone() == actual_value.get(),
                    |s| s.set_selected(true),
                )
            })
            .action(move || {
                actual_value.set(cloneable_represented_value.clone());
            })
            .semantics(radio_button_semantics(represented_value, actual_value))
    }
}

/// Renders a radio button that appears as selected if the signal equals the given enum value.
/// Can be combined with a label and a stack with a click event (as in `examples/widget-gallery`).
#[deprecated(since = "0.3.0", note = "use `RadioButton::new(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn radio_button<T>(
    represented_value: T,
    actual_value: impl Fn() -> T + 'static,
) -> ValueContainer<T>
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
) -> ValueContainer<T>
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
