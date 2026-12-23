//! The names of floem 0.2.0 that are kept for widgets and their events, each next to the one it
//! stands for.
#![allow(deprecated)]

use std::cell::RefCell;
use std::fmt::Debug;
use std::rc::Rc;

use floem::event::{EventCx, EventPropagation};
use floem::prelude::*;
use floem::style::StyleClass;
use floem::views::scroll::{self, ScrollHandleClass, ScrollTrackClass};
use floem::views::slider::{self, SliderAccentBarClass, SliderBarClass};
use floem::views::{checkbox, labeled_checkbox, labeled_radio_button, radio_button};
use floem::{AnyView, View};
use floem_test::AccessibilityExt;
use floem_test::kittest::Queryable;
use floem_test::prelude::*;
use ui_events::keyboard::{Code, Key, KeyboardEvent, Modifiers, NamedKey};

type Log = Rc<RefCell<Vec<String>>>;

/// Puts `name` in `log` each time it is called.
fn add<E: ?Sized>(log: &Log) -> impl Fn(&mut EventCx, &E) + 'static {
    let log = log.clone();
    move |_, _| log.borrow_mut().push("it".into())
}

fn value<T: Debug>(log: &Log) -> impl Fn(T) + 'static {
    let log = log.clone();
    move |value| log.borrow_mut().push(format!("{value:?}"))
}

/// What a view told of a click, a double and a secondary click, and F1 pressed and let go, and
/// what the view it is in was told.
fn told(make: impl FnOnce(&Log) -> AnyView) -> Vec<String> {
    let log = Log::default();
    let mut id = None;
    let mut harness = HeadlessHarness::open(
        |_| {
            let view = make(&log).style(|s| s.size(50.0, 50.0).focusable());
            id = Some(view.id());
            let outer = |name: &'static str| {
                let log = log.clone();
                move || log.borrow_mut().push(name.into())
            };
            let (click, double) = (outer("outer click"), outer("outer double click"));
            let (secondary, key) = (outer("outer secondary click"), outer("outer key"));
            Stack::new()
                .children(view)
                .on_event_cont(listener::Click, move |_, _| click())
                .on_event_cont(listener::DoubleClick, move |_, _| double())
                .on_event_cont(listener::SecondaryClick, move |_, _| secondary())
                .on_event_cont(listener::KeyDown, move |_, _| key())
        },
        (100.0, 100.0),
    );
    harness.settle().unwrap();
    harness.click(10.0, 10.0);
    harness.double_click(10.0, 10.0);
    harness.secondary_click(10.0, 10.0);
    id.unwrap().request_focus();
    harness.settle().unwrap();
    for (key, code) in [(NamedKey::F1, Code::F1), (NamedKey::F2, Code::F2)] {
        harness.key_press(Key::Named(key), code, Modifiers::empty());
    }
    harness.settle().unwrap();
    log.take()
}

#[test]
fn the_old_listeners_on_a_view_hear_what_on_event_hears() {
    fn stop_if(stop: bool) -> EventPropagation {
        match stop {
            true => EventPropagation::Stop,
            false => EventPropagation::Continue,
        }
    }
    fn then<E: ?Sized>(
        heard: impl Fn(&mut EventCx, &E) + 'static,
        stop: bool,
    ) -> impl Fn(&mut EventCx, &E) -> EventPropagation + 'static {
        move |cx, event| {
            heard(cx, event);
            stop_if(stop)
        }
    }
    fn f1(event: &KeyboardEvent) -> bool {
        event.key == Key::Named(NamedKey::F1)
    }
    /// Checks that `$old` and `$new`, called on a view with a handler, hear the same.
    macro_rules! same {
        ($name:literal, |$view:ident, $log:ident| $old:expr, $new:expr) => {
            let old = told(|$log| {
                let $view = Empty::new();
                $old.into_any()
            });
            let new = told(|$log| {
                let $view = Empty::new();
                $new.into_any()
            });
            assert!(old.iter().any(|told| told == "it"), "{}: {old:?}", $name);
            assert_eq!(old, new, $name);
        };
    }
    same!(
        "on_click_stop",
        |view, log| {
            let add = add::<()>(log);
            view.on_click_stop(move |cx| add(cx, &()))
        },
        {
            let add = add::<()>(log);
            view.on_click(move |cx| add(cx, &()))
        }
    );
    same!(
        "on_click_cont",
        |view, log| {
            let add = add::<()>(log);
            view.on_click_cont(move |cx| add(cx, &()))
        },
        view.on_event_cont(listener::Click, add(log))
    );
    for stop in [true, false] {
        same!(
            "on_double_click",
            |view, log| {
                let heard = then(add::<()>(log), stop);
                view.on_double_click(move |cx| heard(cx, &()))
            },
            view.on_event(listener::DoubleClick, then(add(log), stop))
        );
        same!(
            "on_secondary_click",
            |view, log| {
                let heard = then(add::<()>(log), stop);
                view.on_secondary_click(move |cx| heard(cx, &()))
            },
            view.on_event(listener::SecondaryClick, then(add(log), stop))
        );
    }
    same!(
        "on_double_click_stop",
        |view, log| {
            let add = add::<()>(log);
            view.on_double_click_stop(move |cx| add(cx, &()))
        },
        view.on_event_stop(listener::DoubleClick, add(log))
    );
    same!(
        "on_double_click_cont",
        |view, log| {
            let add = add::<()>(log);
            view.on_double_click_cont(move |cx| add(cx, &()))
        },
        view.on_event_cont(listener::DoubleClick, add(log))
    );
    same!(
        "on_secondary_click_stop",
        |view, log| {
            let add = add::<()>(log);
            view.on_secondary_click_stop(move |cx| add(cx, &()))
        },
        view.on_event_stop(listener::SecondaryClick, add(log))
    );
    same!(
        "on_secondary_click_cont",
        |view, log| {
            let add = add::<()>(log);
            view.on_secondary_click_cont(move |cx| add(cx, &()))
        },
        view.on_event_cont(listener::SecondaryClick, add(log))
    );
    same!(
        "on_key_down",
        |view, log| view.on_key_down(Key::Named(NamedKey::F1), |m| m.is_empty(), add(log)),
        {
            let add = add::<()>(log);
            view.on_event(listener::KeyDown, move |cx, event| {
                let heard = f1(event);
                heard.then(|| add(cx, &()));
                stop_if(heard)
            })
        }
    );
    same!(
        "on_key_up",
        |view, log| view.on_key_up(Key::Named(NamedKey::F1), |m| m.is_empty(), add(log)),
        {
            let add = add::<()>(log);
            view.on_event(listener::KeyUp, move |cx, event| {
                let heard = f1(event);
                heard.then(|| add(cx, &()));
                stop_if(heard)
            })
        }
    );
}

/// What a widget is to a screen reader, and what it told of a click.
fn widget(make: impl FnOnce(&Log) -> AnyView) -> (String, Vec<String>) {
    let log = Log::default();
    let mut harness = HeadlessHarness::open(
        |_| {
            let view = make(&log);
            Stack::new().children(view).style(|s| s.items_start())
        },
        (100.0, 100.0),
    );
    harness.settle().unwrap();
    let seen: String = harness
        .accessibility_tree()
        .query_all_by(|_| true)
        .map(|node| {
            let (role, label, toggled) = (node.role(), node.label(), node.toggled());
            format!("{role:?} {label:?} {toggled:?} {:?}\n", node.bounding_box())
        })
        .collect();
    harness.click(5.0, 5.0);
    harness.settle().unwrap();
    (seen, log.take())
}

#[test]
fn the_old_ways_to_build_a_widget_build_what_the_new_ones_do() {
    fn same(
        name: &str,
        told: &[&str],
        old: impl FnOnce(&Log) -> AnyView,
        new: impl FnOnce(&Log) -> AnyView,
    ) {
        let (old, new) = (widget(old), widget(new));
        assert_eq!(old, new, "{name}");
        assert_eq!(old.1, told, "{name}");
    }
    same(
        "Button::action",
        &["()"],
        |log| {
            let told = value(log);
            Button::new()
                .children("Go")
                .action(move || told(()))
                .into_any()
        },
        |log| {
            let told = value(log);
            Button::new()
                .children("Go")
                .on_click(move |_| told(()))
                .into_any()
        },
    );
    same(
        "ToggleButton::on_toggle",
        &["true"],
        |log| ToggleButton::new(false).on_toggle(value(log)).into_any(),
        |log| ToggleButton::new(false).on_change(value(log)).into_any(),
    );
    same(
        "checkbox, Checkbox::on_update",
        &["true"],
        |log| checkbox(|| false).on_update(value(log)).into_any(),
        |log| Checkbox::new(|| false).on_change(value(log)).into_any(),
    );
    same(
        "Checkbox::labeled",
        &["false"],
        |log| {
            Checkbox::labeled(true, "Agree")
                .on_change(value(log))
                .into_any()
        },
        |log| {
            Checkbox::new(true)
                .label("Agree")
                .on_change(value(log))
                .into_any()
        },
    );
    same(
        "labeled_checkbox",
        &["false"],
        |log| {
            labeled_checkbox(|| true, || "Agree")
                .on_change(value(log))
                .into_any()
        },
        |log| {
            Checkbox::new(true)
                .label("Agree")
                .on_change(value(log))
                .into_any()
        },
    );
    same(
        "Checkbox::labeled_rw",
        &["true"],
        |log| {
            Checkbox::labeled_rw(RwSignal::new(false), "Agree")
                .on_change(value(log))
                .into_any()
        },
        |log| {
            Checkbox::new_rw(RwSignal::new(false))
                .label("Agree")
                .on_change(value(log))
                .into_any()
        },
    );
    same(
        "radio_button, RadioButton::on_update",
        &["1"],
        |log| radio_button(1, || 2).on_update(value(log)).into_any(),
        |log| RadioButton::new(1, || 2).on_change(value(log)).into_any(),
    );
    same(
        "RadioButton::new_labeled",
        &["1"],
        |log| {
            RadioButton::new_labeled(1, 2, "One")
                .on_change(value(log))
                .into_any()
        },
        |log| {
            RadioButton::new(1, 2)
                .label("One")
                .on_change(value(log))
                .into_any()
        },
    );
    same(
        "labeled_radio_button",
        &["1"],
        |log| {
            labeled_radio_button(1, || 2, || "One")
                .on_change(value(log))
                .into_any()
        },
        |log| {
            RadioButton::new(1, 2)
                .label("One")
                .on_change(value(log))
                .into_any()
        },
    );
    same(
        "RadioButton::new_labeled_rw",
        &["1"],
        |log| {
            RadioButton::new_labeled_rw(1, RwSignal::new(2), "One")
                .on_change(value(log))
                .into_any()
        },
        |log| {
            RadioButton::new_rw(1, RwSignal::new(2))
                .label("One")
                .on_change(value(log))
                .into_any()
        },
    );
}

#[test]
fn the_old_class_names_are_the_new_classes() {
    fn key<C: StyleClass>(_: C) -> floem::style::StyleClassRef {
        C::class_ref()
    }
    assert_eq!(key(scroll::Handle), ScrollHandleClass::class_ref());
    assert_eq!(key(scroll::Track), ScrollTrackClass::class_ref());
    assert_eq!(key(slider::BarClass), SliderBarClass::class_ref());
    assert_eq!(
        key(slider::AccentBarClass),
        SliderAccentBarClass::class_ref()
    );
}
