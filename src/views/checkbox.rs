#![deny(missing_docs)]
//! A checkbox view for boolean selection.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::fmt::Display;
use std::rc::Rc;

use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};
use peniko::kurbo::Size;

use crate::context::{EventCx, PaintCx, StyleCx, UpdateCx};
use crate::event::Phases;
use crate::event::{Event, RouteKind};
use crate::style::{Style, StyleClass};
use crate::view::{MeasureCx, StackOffset, View, ViewId};
use crate::{
    custom_event, style_class,
    view::{IntoText, IntoValue, IntoView},
    views::{self, Decorators, Svg, SvgClass, SvgOrStyle},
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

custom_event!(CheckboxChanged for Checkbox, bool, |changed| &changed.0);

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
            target: id.element_id(),
            phases: Phases::TARGET,
        },
        Some(cx.window_event().clone()),
    );
}

/// Where the mark is drawn, and what it is.
///
/// The box is the checkbox itself, or the first child of one with a label.
struct Mark {
    drawn_at: Cell<ViewId>,
    icon: RefCell<String>,
}

impl Mark {
    fn show(&self, checked: bool) {
        let svg = if checked {
            self.icon.borrow().clone()
        } else {
            String::new()
        };
        self.drawn_at.get().update_state(SvgOrStyle::Svg(svg));
    }
}

/// A checkbox: a box, with a label beside it if it is given one.
///
/// ```rust
/// # use floem::prelude::*;
/// let agreed = RwSignal::new(false);
/// Checkbox::new(move || agreed.get())
///     .label("Agree")
///     .on_change(move |checked| agreed.set(checked));
/// // the same, with the signal written for you
/// Checkbox::new_rw(agreed).label("Agree");
/// ```
///
/// [`on_change`](Checkbox::on_change) is the short name for listening for [`CheckboxChanged`];
/// listen for that event with [`Decorators::on_event`] when the handler needs the [`EventCx`].
///
/// A checkbox is a tab stop, and a click, Enter or Space on it flips it. With a label the
/// checkbox is the row of box and label, so a click on the label counts too.
pub struct Checkbox {
    id: ViewId,
    state: RwSignal<bool>,
    mark: Rc<Mark>,
    /// The box, while there is no label.
    svg: Option<Svg>,
    /// Holds the style of the row once there is a label.
    row_style: StackOffset<Style>,
}

impl Checkbox {
    /// Creates a checkbox checked as `checked` says: a `bool`, or a closure returning one,
    /// which the checkbox follows. See [`IntoValue`].
    ///
    /// A click flips the box and fires [`CheckboxChanged`]; see [`Checkbox::on_change`].
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<M>(checked: impl IntoValue<bool, M>) -> Self {
        let state = shown_state(checked);
        let id = ViewId::new();
        let mark = Rc::new(Mark {
            drawn_at: Cell::new(id),
            icon: RefCell::new(DEFAULT_CHECKBOX_SVG.to_string()),
        });
        let shown = mark.clone();
        Effect::new(move |_| shown.show(state.get()));
        let svg = Svg::empty(id).class(CheckboxClass);
        let row_style = {
            let view_state = id.state();
            let mut view_state = view_state.borrow_mut();
            let offset = view_state.style.next_offset();
            view_state.style.push(Style::new());
            offset
        };
        Checkbox {
            id,
            state,
            mark,
            svg: Some(svg),
            row_style,
        }
        .on_click(move |cx| flip(cx, id, state))
        .semantics(checkbox_semantics(state))
    }

    /// Creates a checkbox that shows `checked` and writes it when the user changes the checkbox.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_rw(checked: impl SignalGet<bool> + SignalUpdate<bool> + Copy + 'static) -> Self {
        Self::new(move || checked.get()).on_event_stop(
            CheckboxChanged::listener(),
            move |_cx, state| {
                checked.set(*state);
            },
        )
    }

    /// Runs `on_change` with the new state each time the user changes the checkbox, not when the
    /// app does.
    ///
    /// It is [`on_event_stop`](Decorators::on_event_stop) with [`CheckboxChanged`]. Each call adds
    /// a handler.
    pub fn on_change(self, on_change: impl Fn(bool) + 'static) -> Self {
        self.on_event_stop(CheckboxChanged::listener(), move |_cx, checked| {
            on_change(*checked)
        })
    }

    /// Puts `label` beside the box: text, or a closure returning it, which the label follows. See
    /// [`IntoText`].
    ///
    /// The checkbox is then the row of the two, with [`LabeledCheckboxClass`]: styles and
    /// listeners given to the checkbox, before or after this, are the row's. A second call
    /// replaces the label.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn label<L>(mut self, label: impl IntoText<L>) -> Self {
        if self.svg.take().is_some() {
            self.id.remove_class(SvgClass::class_ref());
            self.id.replace_class(
                CheckboxClass::class_ref(),
                LabeledCheckboxClass::class_ref(),
            );
            self.id
                .update_style(self.row_style, Style::new().items_center());
        }
        let svg = Svg::empty(ViewId::new()).class(CheckboxClass);
        self.mark.drawn_at.set(svg.id());
        self.mark.show(self.state.get_untracked());
        self.id
            .set_children_vec(vec![svg.into_any(), views::Label::new(label).into_any()]);
        self
    }

    /// Shows `svg`, the text of an svg, in the box when the checkbox is checked, in place of
    /// [`DEFAULT_CHECKBOX_SVG`].
    pub fn icon(self, svg: impl Into<String>) -> Self {
        self.mark.icon.replace(svg.into());
        self.mark.show(self.state.get_untracked());
        self
    }

    /// A checkbox with a label.
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `Checkbox::new(checked).label(label)`")]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn labeled<M, L>(checked: impl IntoValue<bool, M>, label: impl IntoText<L>) -> Self {
        Self::new(checked).label(label)
    }

    /// A checkbox with a label that writes the signal it shows.
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `Checkbox::new_rw(checked).label(label)`")]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn labeled_rw<L>(
        checked: impl SignalGet<bool> + SignalUpdate<bool> + Copy + 'static,
        label: impl IntoText<L>,
    ) -> Self {
        Self::new_rw(checked).label(label)
    }

    /// Calls `action` with the new checked state when the user changes the checkbox.
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `on_change(|checked| ..)`")]
    pub fn on_update(self, action: impl Fn(bool) + 'static) -> Self {
        self.on_change(action)
    }
}

impl View for Checkbox {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_style(&self) -> Option<Style> {
        match &self.svg {
            Some(svg) => svg.view_style(),
            None => Some(Style::new().flex_row()),
        }
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Checkbox".into()
    }

    fn update(&mut self, cx: &mut UpdateCx, state: Box<dyn Any>) {
        if let Some(svg) = &mut self.svg {
            svg.update(cx, state)
        }
    }

    fn style_pass(&mut self, cx: &mut StyleCx<'_>) {
        if let Some(svg) = &mut self.svg {
            svg.style_pass(cx)
        }
    }

    fn measure(&mut self, cx: &mut MeasureCx) -> Option<Size> {
        self.svg.as_mut().and_then(|svg| svg.measure(cx))
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        if let Some(svg) = &mut self.svg {
            svg.paint(cx)
        }
    }
}

/// A checkbox that shows what `checked` returns.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Checkbox::new(checked)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn checkbox(checked: impl Fn() -> bool + 'static) -> Checkbox {
    Checkbox::new(checked)
}

/// A checkbox with a label that shows what `checked` returns.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Checkbox::new(checked).label(label)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn labeled_checkbox<S: Display + 'static>(
    checked: impl Fn() -> bool + 'static,
    label: impl Fn() -> S + 'static,
) -> Checkbox {
    Checkbox::new(checked).label(label)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use winit::window::Theme;

    use super::{Checkbox, CheckboxClass};
    use crate::style::{Style, theme::tests::window};
    use crate::view::{IntoView, ParentView, View};
    use crate::views::{Decorators, Stack};

    #[test]
    fn a_checkbox_without_the_theme_does_not_grow_with_its_place() {
        type Styled = fn(Style) -> Style;
        let alone: Styled = |s| s;
        // In a box of 300 by 200 that stretches its children.
        let cases: [(&str, Styled, Styled, (f64, f64)); 5] = [
            ("in a row", alone, alone, (16.0, 16.0)),
            ("in a column", |s| s.flex_col(), alone, (16.0, 16.0)),
            (
                "with a width",
                |s| s.flex_col(),
                |s| s.width(30),
                (30.0, 16.0),
            ),
            (
                "with a size",
                |s| s.flex_col(),
                |s| s.size(30, 24),
                (30.0, 24.0),
            ),
            (
                "with a size by its class",
                |s| s.flex_col().class(CheckboxClass, |s| s.size(24, 24)),
                alone,
                (24.0, 24.0),
            ),
        ];
        for checked in [true, false] {
            for (what, around, styled, expected) in cases {
                let id = Cell::new(None);
                let harness = window(false, Theme::Light, || {
                    let checkbox = Checkbox::new(checked);
                    id.set(Some(checkbox.id()));
                    Stack::new()
                        .children(checkbox.style(styled))
                        .style(move |s| around(s.size(300, 200)))
                        .into_any()
                });
                let rect = harness.layout_rect_in_parent(id.get().unwrap());
                assert_eq!(
                    (rect.width(), rect.height()),
                    expected,
                    "{what}, checked: {checked}"
                );
            }
        }

        let boxed = Cell::new(None);
        let harness = window(false, Theme::Light, || {
            let checkbox = Checkbox::new(true).label("label");
            boxed.set(Some(checkbox.id().children()[0]));
            checkbox
                .style(|s| s.size(300, 200).flex_col().items_stretch())
                .into_any()
        });
        let rect = harness.layout_rect_in_parent(boxed.get().unwrap());
        assert_eq!((rect.width(), rect.height()), (16.0, 16.0), "with a label");
    }
}
