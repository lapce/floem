//! The short name each widget has for its own event, beside the event in full.

use std::cell::RefCell;
use std::fmt::Debug;
use std::rc::Rc;

use floem::AnyView;
use floem::kurbo::{Rect, Size};
use floem::prelude::*;
use floem::views::dropdown::{Dropdown, DropdownAccept, DropdownOpenChanged};
use floem::views::scroll::ScrollChanged;
use floem::views::slider::{Slider, SliderChanged, SliderState};
use floem::views::{
    Checkbox, CheckboxChanged, RadioButton, RadioButtonSelected, TextInputEnter, ToggleButton,
    ToggleButtonChanged,
};
use floem_test::prelude::*;
use serial_test::serial;
use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

type Log = Rc<RefCell<Vec<String>>>;

/// Puts what a short name gives in `short`, and what the event gives in `full`.
#[derive(Clone, Default)]
struct Told {
    short: Log,
    full: Log,
}

fn into<T: Debug>(log: &Log, name: &'static str) -> impl Fn(T) + 'static {
    let log = log.clone();
    move |value| log.borrow_mut().push(format!("{name} {value:?}"))
}

enum Do {
    Click(f64, f64),
    Press(NamedKey, Code),
    Space,
    Wheel(f64),
}

/// Opens what `make` builds at 200 by 100, does each step, and returns what it told of in full,
/// which is what the short names were given. Nothing is told while the widget is built, but for
/// `first`.
fn told(make: impl Fn(&Told) -> AnyView, first: &[&str], steps: &[Do]) -> Vec<String> {
    let told = Told::default();
    let mut id = None;
    let mut harness = HeadlessHarness::open(
        |_| {
            let view = make(&told);
            assert_eq!(told.short.borrow().len(), 0, "told while it is built");
            id = Some(view.id());
            Stack::new().children(view).style(|s| s.items_start())
        },
        Size::new(200.0, 100.0),
    );
    let id = id.expect("the view was made");
    harness.settle().unwrap();
    assert_eq!(*told.short.borrow(), *told.full.borrow());
    assert_eq!(told.full.take(), first, "told before anything was done");
    told.short.take();
    for step in steps {
        match step {
            Do::Click(x, y) => _ = harness.click(*x, *y),
            Do::Wheel(by) => _ = harness.scroll_down(10.0, 10.0, *by),
            Do::Press(key, code) => {
                id.request_focus();
                harness.rebuild();
                harness.key_press(Key::Named(*key), *code, Modifiers::empty());
            }
            Do::Space => {
                id.request_focus();
                harness.rebuild();
                harness.key_press(Key::Character(" ".into()), Code::Space, Modifiers::empty());
            }
        }
        harness.settle().unwrap();
    }
    assert_eq!(*told.short.borrow(), *told.full.borrow());
    told.full.take()
}

const ENTER: Do = Do::Press(NamedKey::Enter, Code::Enter);

#[test]
#[serial]
fn a_checkbox_and_a_toggle_button_tell_of_a_change_by_the_user() {
    let steps = [Do::Click(5.0, 5.0), Do::Space, ENTER];
    let expected = ["change true", "change false", "change true"];
    let checkbox = |to: &Told| {
        let full = into(&to.full, "change");
        Checkbox::new(false)
            .on_change(into(&to.short, "change"))
            .on_event_stop(CheckboxChanged::listener(), move |_, on: &bool| full(*on))
            .into_any()
    };
    assert_eq!(told(checkbox, &[], &steps), expected);
    let toggle = |to: &Told| {
        let full = into(&to.full, "change");
        ToggleButton::new(false)
            .on_change(into(&to.short, "change"))
            .on_event_stop(ToggleButtonChanged::listener(), move |_, on| full(*on))
            .into_any()
    };
    assert_eq!(told(toggle, &[], &steps), expected);
}

#[test]
#[serial]
fn a_radio_button_tells_when_the_user_makes_it_the_selected_one() {
    let radio = |selected: i32| {
        move |to: &Told| {
            let full = into(&to.full, "change");
            RadioButton::new(7, selected)
                .on_change(into(&to.short, "change"))
                .on_event_stop(
                    RadioButtonSelected::listener(),
                    move |_, now: &RadioButtonSelected<i32>| full(now.value),
                )
                .into_any()
        }
    };
    for step in [Do::Click(5.0, 5.0), Do::Space, ENTER] {
        let steps = [step, Do::Click(5.0, 5.0), Do::Space, ENTER];
        assert_eq!(told(radio(1), &[], &steps), ["change 7"]);
        assert_eq!(
            told(radio(7), &[], &steps),
            [""; 0],
            "it is the selected one"
        );
    }
}

#[test]
#[serial]
fn a_slider_tells_of_each_move_by_the_user() {
    let slider = |to: &Told| {
        let (short, full) = (into(&to.short, "change"), into(&to.full, "change"));
        let value = |state: SliderState| state.value.round();
        Slider::new_ranged(20.0, 0.0..=200.0)
            .on_change(move |state| short(value(state)))
            .on_event_stop(SliderChanged::listener(), move |_, state| {
                full(value(*state))
            })
            .style(|s| s.size(200.0, 10.0))
            .slider_style(|s| s.handle_radius(0))
            .into_any()
    };
    let right = Do::Press(NamedKey::ArrowRight, Code::ArrowRight);
    let steps = [Do::Click(100.0, 5.0), Do::Click(100.0, 5.0), right];
    assert_eq!(told(slider, &[], &steps), ["change 100.0", "change 120.0"]);
}

#[test]
#[serial]
fn a_dropdown_tells_that_it_opens_and_of_the_item_taken() {
    let dropdown = |to: &Told| {
        let (open, accept) = (into(&to.full, "open"), into(&to.full, "accept"));
        Dropdown::custom(
            2,
            |item: i32| Label::new(item).into_any(),
            1..=3,
            |_| Empty::new().style(|s| s.size(50.0, 20.0)).into_any(),
        )
        .on_open(into(&to.short, "open"))
        .on_accept(into(&to.short, "accept"))
        .on_event_stop(DropdownOpenChanged::listener(), move |_, is_open| {
            open(*is_open)
        })
        .on_event_stop(
            DropdownAccept::listener(),
            move |_, taken: &DropdownAccept<i32>| accept(taken.value),
        )
        .style(|s| s.size(50.0, 20.0))
        .into_any()
    };
    let steps = [Do::Click(5.0, 5.0), Do::Click(15.0, 35.0)];
    assert_eq!(
        told(dropdown, &[], &steps),
        ["open true", "open false", "accept 1"]
    );
    let twice = [ENTER, Do::Click(5.0, 5.0)];
    assert_eq!(told(dropdown, &[], &twice), ["open true", "open false"]);
}

#[test]
#[serial]
fn a_scroll_tells_of_the_part_that_shows() {
    let scroll = |to: &Told| {
        let full = into(&to.full, "scroll");
        Scroll::new(Empty::new().style(|s| s.size(50.0, 200.0).flex_shrink(0.0)))
            .on_scroll(into(&to.short, "scroll"))
            .on_event_stop(ScrollChanged::listener(), move |_, change| {
                assert_eq!(change.offset, change.viewport.origin().to_vec2());
                full(change.viewport)
            })
            .style(|s| s.size(50.0, 40.0))
            .into_any()
    };
    let part = |y: f64| format!("scroll {:?}", Rect::new(0.0, y, 50.0, y + 40.0));
    let first = part(0.0);
    assert_eq!(
        told(scroll, &[&first], &[Do::Wheel(30.0), Do::Wheel(500.0)]),
        [part(30.0), part(160.0)]
    );
}

#[test]
#[serial]
fn a_text_input_tells_of_enter() {
    let input = |to: &Told| {
        let (short, full) = (into(&to.short, "enter"), into(&to.full, "enter"));
        TextInput::new_rw(RwSignal::new(String::new()))
            .on_enter(short)
            .on_event_stop(TextInputEnter::listener(), move |_, text| {
                full(text.clone())
            })
            .into_any()
    };
    let steps = [Do::Click(5.0, 5.0), Do::Space, ENTER];
    assert_eq!(told(input, &[], &steps), ["enter \" \""]);
}

#[test]
#[serial]
fn a_click_on_a_view_inside_another_runs_the_inner_handler_alone() {
    let nested = |to: &Told| {
        let (inner, outer) = (into(&to.short, "inner"), into(&to.short, "outer"));
        // The event in full, by which the two logs are the same.
        let full = into(&to.full, "inner");
        Stack::new()
            .children(
                Empty::new()
                    .on_click(move |_| inner(()))
                    .on_event_stop(floem::event::listener::Click, move |_, _| full(()))
                    .style(|s| s.size(20.0, 20.0).focusable()),
            )
            .on_click(move |_| outer(()))
            .style(|s| s.size(50.0, 50.0).focusable())
            .into_any()
    };
    let told_by = |step: Do| {
        let told = Told::default();
        let mut inner = None;
        let mut harness = HeadlessHarness::open(
            |_| {
                let view = nested(&told);
                inner = Some(view.id());
                view
            },
            Size::new(200.0, 100.0),
        );
        // Children are attached at the first update.
        harness.settle().unwrap();
        let inner = inner.expect("made").children()[0];
        inner.request_focus();
        harness.rebuild();
        match step {
            Do::Click(x, y) => _ = harness.click(x, y),
            Do::Press(key, code) => {
                _ = harness.key_press(Key::Named(key), code, Modifiers::empty())
            }
            _ => _ = harness.key_press(Key::Character(" ".into()), Code::Space, Modifiers::empty()),
        }
        harness.settle().unwrap();
        told.short.take()
    };
    assert_eq!(told_by(Do::Click(5.0, 5.0)), ["inner ()"]);
    assert_eq!(told_by(ENTER), ["inner ()"]);
    assert_eq!(told_by(Do::Space), ["inner ()"]);
    assert_eq!(told_by(Do::Click(30.0, 30.0)), ["outer ()"]);
}
