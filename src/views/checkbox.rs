#![deny(missing_docs)]
//! A checkbox view for boolean selection.

use std::any::Any;
use std::fmt::Display;

use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};

use crate::context::{EventCx, PaintCx, StyleCx, UpdateCx};
use crate::event::Phases;
use crate::event::{Event, EventPropagation, RouteKind, listener};
use crate::style::{Style, StyleClassRef};
use crate::view::{AnyView, ParentView, View, ViewId};
use crate::{
    custom_event, style_class,
    view::{IntoText, IntoValue, IntoView},
    views::{self, Decorators, Stack, Svg},
};

style_class!(
    /// The style class that is applied to checkboxs.
    pub CheckboxClass
);

style_class!(
    /// The style class that is applied to all labeled checkbox stacks.
    pub LabeledCheckboxClass
);

/// The default checkbox SVG
pub const DEFAULT_CHECKBOX_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-2 -2 16 16"><polygon points="5.19,11.83 0.18,7.44 1.82,5.56 4.81,8.17 10,1.25 12,2.75" /></svg>"#;

/// Fired at a [`Checkbox`] when the user changes it, carrying its new checked state.
///
/// Not fired when the checkbox follows a change in what its `checked` closure reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckboxChanged(bool);
impl CheckboxChanged {
    fn extract_inner(&self) -> &bool {
        &self.0
    }
}

custom_event!(CheckboxChanged, bool, CheckboxChanged::extract_inner);

#[cfg_attr(debug_assertions, track_caller)]
fn checkbox_svg(
    checked: impl SignalGet<bool> + 'static,
    check_svg: impl Into<String> + 'static,
) -> Svg {
    let check_svg: String = check_svg.into();
    let update_svg = {
        let check_svg = check_svg.clone();
        move || {
            if checked.get() {
                check_svg.clone()
            } else {
                "".to_string()
            }
        }
    };
    Svg::new(check_svg)
        .update_value(update_svg)
        .class(CheckboxClass)
}

/// Fills the node of the view that takes a checkbox's focus.
fn checkbox_semantics(
    checked: impl SignalGet<bool> + Copy + 'static,
) -> impl Fn(&mut accesskit::Node) + 'static {
    move |node| {
        node.set_role(accesskit::Role::CheckBox);
        node.set_toggled(if checked.get() {
            accesskit::Toggled::True
        } else {
            accesskit::Toggled::False
        });
    }
}

/// The shown checked state: `checked`'s value, set again whenever what its closure reads changes.
#[cfg_attr(debug_assertions, track_caller)]
fn shown_state<M>(checked: impl IntoValue<bool, M>) -> RwSignal<bool> {
    let producer = checked.into_value().into_fn();
    let state = RwSignal::new(producer());
    Effect::new(move |_| state.set(producer()));
    state
}

/// Flips `state` and fires [`CheckboxChanged`] at the checkbox `id`.
fn flip(cx: &EventCx, id: ViewId, state: RwSignal<bool>) {
    let checked = !state.get_untracked();
    state.set(checked);
    id.route_event_with_caused_by(
        Event::new_custom(CheckboxChanged(checked)),
        RouteKind::Directed {
            target: id.get_element_id(),
            phases: Phases::TARGET,
        },
        Some(cx.event.clone()),
    );
}

/// # A customizable checkbox view for boolean selection.
///
/// The `Checkbox` struct provides several constructors, each offering different levels of
/// customization and ease of use. The simplest is the [`Checkbox::new_rw`] constructor, which gets direct access to a signal and will update it when the checkbox is clicked.
///
/// To react when the user changes a checkbox, pass a handler to [`Checkbox::on_change`]:
///
/// ```rust
/// # use floem::prelude::*;
/// let agreed = RwSignal::new(false);
/// Checkbox::labeled(move || agreed.get(), "Agree").on_change(move |checked| agreed.set(checked));
/// ```
///
/// It listens for [`CheckboxChanged`], which the checkbox fires with its new state; listen for
/// that event directly when the handler needs the [`EventCx`].
///
/// The unlabeled forms are the box; the labeled forms are the row of box and label.
///
/// Choose the constructor that best fits your needs based on whether you require labeling
/// and how you prefer to manage the checkbox's state (via closure or direct signal manipulation).
pub struct Checkbox {
    inner: AnyView,
}

impl Checkbox {
    /// Creates a new checkbox checked as `checked` says: a `bool`, or a closure returning one,
    /// which the checkbox follows. See [`IntoValue`].
    ///
    /// A click flips the box and fires [`CheckboxChanged`]; see [`Checkbox::on_change`].
    #[inline]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<M>(checked: impl IntoValue<bool, M>) -> Self {
        Self::new_custom(checked, DEFAULT_CHECKBOX_SVG)
    }

    /// Creates a new checkbox as [`Checkbox::new`] does, with a custom SVG for the check.
    ///
    /// The semantics are the same as [`Checkbox::new`].
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_custom<M>(
        checked: impl IntoValue<bool, M>,
        custom_check: impl Into<String> + Clone + 'static,
    ) -> Self {
        let state = shown_state(checked);
        let svg = checkbox_svg(state.read_only(), custom_check);
        let id = svg.id();
        let inner = svg
            .on_event_stop(listener::Click, move |cx, _| flip(cx, id, state))
            .semantics(checkbox_semantics(state))
            .into_any();
        Checkbox { inner }
    }

    /// Creates a new checkbox with a signal that provides and updates its checked state.
    ///
    /// This method is ideal when you need a checkbox that not only reflects a signal's state but also updates it.
    /// Clicking the checkbox will toggle its state, update the signal and fire [`CheckboxChanged`].
    #[inline]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_rw(checked: impl SignalGet<bool> + SignalUpdate<bool> + Copy + 'static) -> Self {
        Self::new_rw_custom(checked, DEFAULT_CHECKBOX_SVG)
    }

    /// Creates a new checkbox with a signal that provides and updates its checked state and accepts a custom SVG for the symbol.
    ///
    /// The semantics are the same as [`Checkbox::new_rw`].
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_rw_custom(
        checked: impl SignalGet<bool> + SignalUpdate<bool> + Copy + 'static,
        custom_check: impl Into<String> + Clone + 'static,
    ) -> Self {
        Self::new_custom(move || checked.get(), custom_check).writing(checked)
    }

    /// Creates a new labeled checkbox. `checked` is a `bool` or a closure returning one, and
    /// `label` is text or a closure returning it; the checkbox follows a closure. See
    /// [`IntoValue`] and [`IntoText`].
    ///
    /// A click on the box or the label flips the box and fires [`CheckboxChanged`] once.
    #[inline]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn labeled<M, L>(checked: impl IntoValue<bool, M>, label: impl IntoText<L>) -> Self {
        Self::custom_labeled(checked, label, DEFAULT_CHECKBOX_SVG)
    }

    /// Creates a new labeled checkbox as [`Checkbox::labeled`] does, with a custom SVG for the check.
    ///
    /// The semantics are the same as [`Checkbox::labeled`].
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn custom_labeled<M, L>(
        checked: impl IntoValue<bool, M>,
        label: impl IntoText<L>,
        custom_check: impl Into<String> + Clone + 'static,
    ) -> Self {
        let state = shown_state(checked);
        let row = Stack::horizontal();
        let id = row.id();
        let inner = row
            .children((
                checkbox_svg(state.read_only(), custom_check)
                    .on_event_stop(listener::Click, move |cx, _| flip(cx, id, state)),
                views::Label::new(label),
            ))
            .class(LabeledCheckboxClass)
            .on_event_stop(listener::Click, move |cx, _| flip(cx, id, state))
            .semantics(checkbox_semantics(state))
            .style(|s| s.items_center())
            .into_any();
        Checkbox { inner }
    }

    /// Creates a new labeled checkbox with a signal that provides and updates its checked state.
    ///
    /// This method is ideal when you need a labeled checkbox that not only reflects a signal's state but also updates it.
    /// Clicking the checkbox will toggle its state, update the signal and fire [`CheckboxChanged`].
    #[inline]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn labeled_rw<L>(
        checked: impl SignalGet<bool> + SignalUpdate<bool> + Copy + 'static,
        label: impl IntoText<L>,
    ) -> Self {
        Self::custom_labeled_rw(checked, label, DEFAULT_CHECKBOX_SVG)
    }

    /// Creates a new labeled checkbox with a signal that provides and updates its checked state and accepts a custom SVG.
    ///
    /// The semantics are the same as [`Checkbox::labeled_rw`].
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn custom_labeled_rw<L>(
        checked: impl SignalGet<bool> + SignalUpdate<bool> + Copy + 'static,
        label: impl IntoText<L>,
        custom_check: impl Into<String> + Clone + 'static,
    ) -> Self {
        Self::custom_labeled(move || checked.get(), label, custom_check).writing(checked)
    }

    fn writing(self, checked: impl SignalUpdate<bool> + Copy + 'static) -> Self {
        self.on_event_stop(CheckboxChanged::listener(), move |_cx, state| {
            checked.set(*state)
        })
    }

    /// Runs `on_change` with the new checked state each time the user changes the checkbox,
    /// on the [`CheckboxChanged`] event it fires.
    ///
    /// Each call adds a handler. A change in what a `checked` closure reads runs none.
    pub fn on_change(self, on_change: impl Fn(bool) + 'static) -> Self {
        self.on_event_cont(CheckboxChanged::listener(), move |_cx, checked| {
            on_change(*checked)
        })
    }

    /// Calls `action` with the new checked state when the user changes the checkbox.
    #[deprecated(since = "0.3.0", note = "use `Checkbox::on_change`")]
    pub fn on_update(self, action: impl Fn(bool) + 'static) -> Self {
        self.on_change(action)
    }
}

impl View for Checkbox {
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
        "Checkbox".into()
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

/// Renders a checkbox the provided checked signal. See also [`Checkbox::new`] and [`Checkbox::new_rw`].
#[deprecated(since = "0.3.0", note = "use `Checkbox::new(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn checkbox(checked: impl Fn() -> bool + 'static) -> Checkbox {
    Checkbox::new(checked)
}

/// Renders a checkbox using a `checked` signal and custom SVG. See also [`Checkbox::new_rw`] and
#[deprecated(since = "0.3.0", note = "use `Checkbox::new_custom(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn custom_checkbox(
    checked: impl Fn() -> bool + 'static,
    custom_check: impl Into<String> + Clone + 'static,
) -> Checkbox {
    Checkbox::new_custom(checked, custom_check)
}

/// Renders a checkbox using the provided checked signal. See also [`Checkbox::labeled`] and [`Checkbox::labeled_rw`].
#[deprecated(since = "0.3.0", note = "use `Checkbox::labeled(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn labeled_checkbox<S: Display + 'static>(
    checked: impl Fn() -> bool + 'static,
    label: impl Fn() -> S + 'static,
) -> Checkbox {
    Checkbox::labeled(checked, label)
}

/// Renders a checkbox using the a `checked` signal and a custom SVG. See also [`Checkbox::custom_labeled_rw`]
#[deprecated(since = "0.3.0", note = "use `Checkbox::custom_labeled(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn custom_labeled_checkbox<S: Display + 'static>(
    checked: impl Fn() -> bool + 'static,
    label: impl Fn() -> S + 'static,
    custom_check: impl Into<String> + Clone + 'static,
) -> Checkbox {
    Checkbox::custom_labeled(checked, label, custom_check)
}
