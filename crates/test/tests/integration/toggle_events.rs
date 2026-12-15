//! A checkbox reports a user change with `CheckboxChanged`, and a radio button with
//! `RadioButtonSelected`, each routed to the view the constructor returned.

use std::cell::RefCell;
use std::rc::Rc;

use floem::prelude::*;
use floem::views::{Checkbox, CheckboxChanged, RadioButton, RadioButtonSelected};
use floem_test::accesskit::{Role, Toggled};
use floem_test::kittest::Queryable;
use floem_test::prelude::*;
use floem_test::{AccessibilityExt, TestRoot};
use serial_test::serial;
use ui_events::keyboard::{Code, Key, Modifiers};

const CHECK: &str =
    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path d="M1 4l2 2 4-4"/></svg>"#;

type MakeCheckbox = fn(RwSignal<bool>) -> Checkbox;
type MakeRadio = fn(RwSignal<i32>) -> RadioButton<i32>;

/// Every checkbox constructor, each driven by `source`: closure forms read it, `_rw` forms take it.
fn checkboxes() -> [(&'static str, MakeCheckbox, bool); 8] {
    [
        ("new", |v| Checkbox::new(move || v.get()), false),
        (
            "new_custom",
            |v| Checkbox::new_custom(move || v.get(), CHECK),
            false,
        ),
        (
            "labeled",
            |v| Checkbox::labeled(move || v.get(), "Agree"),
            true,
        ),
        (
            "custom_labeled",
            |v| Checkbox::custom_labeled(move || v.get(), "Agree", CHECK),
            true,
        ),
        ("new_rw", Checkbox::new_rw, false),
        (
            "new_rw_custom",
            |v| Checkbox::new_rw_custom(v, CHECK),
            false,
        ),
        ("labeled_rw", |v| Checkbox::labeled_rw(v, "Agree"), true),
        (
            "custom_labeled_rw",
            |v| Checkbox::custom_labeled_rw(v, "Agree", CHECK),
            true,
        ),
    ]
}

/// The radio button constructors that take activation, each representing 1.
fn radios() -> [(&'static str, MakeRadio); 4] {
    [
        ("new", |v| RadioButton::new(1, move || v.get())),
        ("new_labeled", |v| {
            RadioButton::new_labeled(1, move || v.get(), "One")
        }),
        ("new_rw", |v| RadioButton::new_rw(1, v)),
        ("new_labeled_rw", |v| {
            RadioButton::new_labeled_rw(1, v, "One")
        }),
    ]
}

/// Lays `view` out alone at the window's top left.
fn harness(root: TestRoot, view: impl IntoView + 'static) -> HeadlessHarness {
    let view = Stack::new()
        .children((view,))
        .style(|s| s.items_start().size(300.0, 300.0));
    HeadlessHarness::new_with_size(root, view, 300.0, 300.0)
}

fn click(harness: &mut HeadlessHarness, id: ViewId) {
    let middle = harness.get_layout_rect(id).center();
    harness.click(middle.x, middle.y);
}

fn press_space(harness: &mut HeadlessHarness, id: ViewId) {
    id.request_focus();
    harness.rebuild();
    harness.key_press(Key::Character(" ".into()), Code::Space, Modifiers::empty());
}

fn toggled(harness: &HeadlessHarness, role: Role) -> Option<Toggled> {
    harness.accessibility_tree().get_by_role(role).toggled()
}

/// A checkbox built by `make` with its `CheckboxChanged` events recorded.
fn recorded_checkbox(
    make: MakeCheckbox,
    source: RwSignal<bool>,
) -> (Checkbox, ViewId, Rc<RefCell<Vec<bool>>>) {
    let fired = Rc::new(RefCell::new(Vec::new()));
    let record = fired.clone();
    let checkbox = make(source).on_event_stop(CheckboxChanged::listener(), move |_cx, state| {
        record.borrow_mut().push(*state)
    });
    let id = checkbox.id();
    (checkbox, id, fired)
}

/// A radio button built by `make` with its `RadioButtonSelected` events recorded.
fn recorded_radio(
    make: MakeRadio,
    actual: RwSignal<i32>,
) -> (RadioButton<i32>, ViewId, Rc<RefCell<Vec<i32>>>) {
    let fired = Rc::new(RefCell::new(Vec::new()));
    let record = fired.clone();
    let radio = make(actual).on_event_stop(
        RadioButtonSelected::<i32>::listener(),
        move |_cx, selected: &RadioButtonSelected<i32>| record.borrow_mut().push(selected.value),
    );
    let id = radio.id();
    (radio, id, fired)
}

// Checkbox

#[test]
#[serial]
fn a_click_on_each_checkbox_fires_its_new_state_once_per_click() {
    for (name, make, _) in checkboxes() {
        let root = TestRoot::new();
        let source = RwSignal::new(false);
        let (checkbox, id, fired) = recorded_checkbox(make, source);
        let mut harness = harness(root, checkbox);

        click(&mut harness, id);
        assert_eq!(*fired.borrow(), vec![true], "{name}: first click");
        assert_eq!(
            toggled(&harness, Role::CheckBox),
            Some(Toggled::True),
            "{name}"
        );
        click(&mut harness, id);
        assert_eq!(*fired.borrow(), vec![true, false], "{name}: second click");
        assert_eq!(
            toggled(&harness, Role::CheckBox),
            Some(Toggled::False),
            "{name}"
        );
    }
}

#[test]
#[serial]
fn space_on_each_focused_checkbox_fires_its_new_state_once_per_press() {
    for (name, make, _) in checkboxes() {
        let root = TestRoot::new();
        let source = RwSignal::new(false);
        let (checkbox, id, fired) = recorded_checkbox(make, source);
        let mut harness = harness(root, checkbox);

        press_space(&mut harness, id);
        assert_eq!(*fired.borrow(), vec![true], "{name}: first press");
        press_space(&mut harness, id);
        assert_eq!(*fired.borrow(), vec![true, false], "{name}: second press");
    }
}

#[test]
#[serial]
fn a_change_in_what_a_checkbox_reads_shows_and_fires_nothing() {
    for (name, make, _) in checkboxes() {
        let root = TestRoot::new();
        let source = RwSignal::new(false);
        let (checkbox, _, fired) = recorded_checkbox(make, source);
        let mut harness = harness(root, checkbox);
        assert_eq!(
            toggled(&harness, Role::CheckBox),
            Some(Toggled::False),
            "{name}"
        );

        source.set(true);
        harness.rebuild();
        assert_eq!(
            toggled(&harness, Role::CheckBox),
            Some(Toggled::True),
            "{name}"
        );
        assert!(
            fired.borrow().is_empty(),
            "{name}: a source change fires nothing"
        );
    }
}

#[test]
#[serial]
fn a_click_on_a_labeled_checkboxs_box_or_label_fires_once() {
    for (name, make, labeled) in checkboxes() {
        if !labeled {
            continue;
        }
        for part in [0, 1] {
            let root = TestRoot::new();
            let (checkbox, id, fired) = recorded_checkbox(make, RwSignal::new(false));
            let mut harness = harness(root, checkbox);
            let target = id.children()[part];

            click(&mut harness, target);
            assert_eq!(*fired.borrow(), vec![true], "{name}: click on child {part}");
        }
    }
}

#[test]
#[serial]
fn a_click_on_a_signal_checkbox_writes_its_signal_and_fires() {
    for (name, make, _) in checkboxes() {
        if !name.ends_with("_rw") && !name.ends_with("_rw_custom") {
            continue;
        }
        let root = TestRoot::new();
        let source = RwSignal::new(false);
        let (checkbox, id, fired) = recorded_checkbox(make, source);
        let mut harness = harness(root, checkbox);

        click(&mut harness, id);
        assert!(source.get_untracked(), "{name}: the click wrote the signal");
        assert_eq!(*fired.borrow(), vec![true], "{name}");
    }
}

#[test]
#[serial]
fn a_click_on_a_disabled_checkbox_changes_and_fires_nothing() {
    for (name, make, _) in checkboxes() {
        let root = TestRoot::new();
        let source = RwSignal::new(false);
        let fired = Rc::new(RefCell::new(Vec::new()));
        let record = fired.clone();
        let checkbox = make(source)
            .style(|s| s.set_disabled(true))
            .on_event_stop(CheckboxChanged::listener(), move |_cx, state| {
                record.borrow_mut().push(*state)
            });
        let id = checkbox.id();
        let mut harness = harness(root, checkbox);

        click(&mut harness, id);
        assert!(fired.borrow().is_empty(), "{name}: fires nothing");
        assert!(!source.get_untracked(), "{name}: writes nothing");
        assert_eq!(
            toggled(&harness, Role::CheckBox),
            Some(Toggled::False),
            "{name}"
        );
    }
}

#[test]
#[serial]
fn a_checkbox_is_its_box_and_a_labeled_checkbox_is_its_row() {
    for (name, make, labeled) in checkboxes() {
        let root = TestRoot::new();
        let checkbox = make(RwSignal::new(false));
        let id = checkbox.id();
        let harness = harness(root, checkbox);
        let rect = harness.get_layout_rect(id);

        if labeled {
            let children = id.children();
            assert_eq!(
                children.len(),
                2,
                "{name}: the row holds the box and the label"
            );
            for child in children {
                let child_rect = harness.get_layout_rect(child);
                assert!(
                    rect.contains_rect(child_rect),
                    "{name}: the row {rect:?} holds {child_rect:?}"
                );
            }
        } else {
            assert!(id.children().is_empty(), "{name}: the box is the view");
            assert_eq!((rect.width(), rect.height()), (20.0, 20.0), "{name}");
        }
    }
}

// Radio button

#[test]
#[serial]
fn a_click_on_each_radio_button_fires_its_value_on_every_click() {
    for (name, make) in radios() {
        let root = TestRoot::new();
        let actual = RwSignal::new(0);
        let (radio, id, fired) = recorded_radio(make, actual);
        let mut harness = harness(root, radio);

        click(&mut harness, id);
        assert_eq!(*fired.borrow(), vec![1], "{name}: first click");
        assert_eq!(
            toggled(&harness, Role::RadioButton),
            Some(Toggled::True),
            "{name}"
        );
        click(&mut harness, id);
        assert_eq!(
            *fired.borrow(),
            vec![1, 1],
            "{name}: a click on the selected button"
        );
    }
}

#[test]
#[serial]
fn space_on_each_focused_radio_button_fires_its_value() {
    for (name, make) in radios() {
        let root = TestRoot::new();
        let (radio, id, fired) = recorded_radio(make, RwSignal::new(0));
        let mut harness = harness(root, radio);

        press_space(&mut harness, id);
        assert_eq!(*fired.borrow(), vec![1], "{name}: first press");
        press_space(&mut harness, id);
        assert_eq!(*fired.borrow(), vec![1, 1], "{name}: second press");
    }
}

#[test]
#[serial]
fn a_click_on_a_signal_radio_button_writes_its_signal_and_fires() {
    for (name, make) in radios() {
        if !name.ends_with("_rw") {
            continue;
        }
        let root = TestRoot::new();
        let actual = RwSignal::new(0);
        let (radio, id, fired) = recorded_radio(make, actual);
        let mut harness = harness(root, radio);

        click(&mut harness, id);
        assert_eq!(
            actual.get_untracked(),
            1,
            "{name}: the click wrote the signal"
        );
        assert_eq!(*fired.borrow(), vec![1], "{name}");
    }
}

#[test]
#[serial]
#[allow(deprecated)]
fn the_deprecated_on_update_gets_the_represented_value_on_each_radio_click() {
    for (name, make) in radios() {
        let root = TestRoot::new();
        let (seen, record) = handler();
        let radio = make(RwSignal::new(0)).on_update(record);
        let id = radio.id();
        let mut harness = harness(root, radio);

        click(&mut harness, id);
        click(&mut harness, id);
        assert_eq!(
            *seen.borrow(),
            vec![1, 1],
            "{name}: the selected button included"
        );
    }
}

#[test]
#[serial]
fn a_click_on_a_get_radio_button_fires_nothing() {
    let gets: [(&str, MakeRadio); 2] = [
        ("new_get", |v| RadioButton::new_get(1, v)),
        ("new_labeled_get", |v| {
            RadioButton::new_labeled_get(1, v, "One")
        }),
    ];
    for (name, make) in gets {
        let root = TestRoot::new();
        let actual = RwSignal::new(0);
        let (radio, id, fired) = recorded_radio(make, actual);
        let mut harness = harness(root, radio);

        click(&mut harness, id);
        assert!(fired.borrow().is_empty(), "{name}");
        assert_eq!(actual.get_untracked(), 0, "{name}");
    }
}

#[test]
#[serial]
fn a_click_on_a_disabled_radio_button_changes_and_fires_nothing() {
    for (name, make) in radios() {
        let root = TestRoot::new();
        let actual = RwSignal::new(0);
        let fired = Rc::new(RefCell::new(Vec::new()));
        let record = fired.clone();
        let radio = make(actual).style(|s| s.set_disabled(true)).on_event_stop(
            RadioButtonSelected::<i32>::listener(),
            move |_cx, selected: &RadioButtonSelected<i32>| {
                record.borrow_mut().push(selected.value)
            },
        );
        let id = radio.id();
        let mut harness = harness(root, radio);

        click(&mut harness, id);
        assert!(fired.borrow().is_empty(), "{name}: fires nothing");
        assert_eq!(actual.get_untracked(), 0, "{name}: writes nothing");
        assert_eq!(
            toggled(&harness, Role::RadioButton),
            Some(Toggled::False),
            "{name}"
        );
    }
}

#[test]
#[serial]
fn a_radio_button_is_its_circle_and_a_labeled_radio_button_is_its_row() {
    let all: [(&str, MakeRadio, bool); 6] = [
        ("new", radios()[0].1, false),
        ("new_rw", radios()[2].1, false),
        ("new_get", |v| RadioButton::new_get(1, v), false),
        ("new_labeled", radios()[1].1, true),
        ("new_labeled_rw", radios()[3].1, true),
        (
            "new_labeled_get",
            |v| RadioButton::new_labeled_get(1, v, "One"),
            true,
        ),
    ];
    for (name, make, labeled) in all {
        let root = TestRoot::new();
        let radio = make(RwSignal::new(0));
        let id = radio.id();
        let harness = harness(root, radio);
        let rect = harness.get_layout_rect(id);

        if labeled {
            assert_eq!(
                id.children().len(),
                2,
                "{name}: the row holds the circle and the label"
            );
            assert!(
                rect.width() > 20.0,
                "{name}: the row is wider than the circle"
            );
        } else {
            assert_eq!((rect.width(), rect.height()), (20.0, 20.0), "{name}");
        }
    }
}

// on_change

/// A recorder for `on_change` handlers, and the handler that records into it.
fn handler<T: 'static>() -> (Rc<RefCell<Vec<T>>>, impl Fn(T) + 'static) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = seen.clone();
    (seen, move |value| record.borrow_mut().push(value))
}

#[test]
#[serial]
fn on_change_runs_once_per_checkbox_activation_with_the_new_state() {
    for (name, make, _) in checkboxes() {
        let root = TestRoot::new();
        let (seen, record) = handler();
        let checkbox = make(RwSignal::new(false)).on_change(record);
        let id = checkbox.id();
        let mut harness = harness(root, checkbox);

        click(&mut harness, id);
        press_space(&mut harness, id);
        assert_eq!(*seen.borrow(), vec![true, false], "{name}");
    }
}

#[test]
#[serial]
fn two_on_change_handlers_on_a_checkbox_both_run() {
    for (name, make, _) in checkboxes() {
        let root = TestRoot::new();
        let (first, record_first) = handler();
        let (second, record_second) = handler();
        let source = RwSignal::new(false);
        let checkbox = make(source)
            .on_change(record_first)
            .on_change(record_second);
        let id = checkbox.id();
        let mut harness = harness(root, checkbox);

        click(&mut harness, id);
        assert_eq!(*first.borrow(), vec![true], "{name}: the first handler");
        assert_eq!(*second.borrow(), vec![true], "{name}: the second handler");
        if name.contains("_rw") {
            assert!(source.get_untracked(), "{name}: the signal is written too");
        }
    }
}

#[test]
#[serial]
fn a_change_in_what_a_checkbox_reads_or_a_disabled_click_runs_no_on_change() {
    for (name, make, _) in checkboxes() {
        let root = TestRoot::new();
        let (seen, record) = handler();
        let source = RwSignal::new(false);
        let checkbox = make(source).on_change(record);
        let mut harness = harness(root, checkbox);

        source.set(true);
        harness.rebuild();
        assert!(seen.borrow().is_empty(), "{name}: a source change");
    }
    for (name, make, _) in checkboxes() {
        let root = TestRoot::new();
        let (seen, record) = handler();
        let checkbox = make(RwSignal::new(false))
            .style(|s| s.set_disabled(true))
            .on_change(record);
        let id = checkbox.id();
        let mut harness = harness(root, checkbox);

        click(&mut harness, id);
        assert!(seen.borrow().is_empty(), "{name}: a disabled click");
    }
}

#[test]
#[serial]
fn on_change_runs_once_per_radio_button_activation_with_its_value() {
    for (name, make) in radios() {
        let root = TestRoot::new();
        let (seen, record) = handler();
        let actual = RwSignal::new(0);
        let radio = make(actual).on_change(record);
        let id = radio.id();
        let mut harness = harness(root, radio);

        click(&mut harness, id);
        press_space(&mut harness, id);
        assert_eq!(*seen.borrow(), vec![1, 1], "{name}");
        if name.ends_with("_rw") {
            assert_eq!(
                actual.get_untracked(),
                1,
                "{name}: the signal is written too"
            );
        }
    }
}

#[test]
#[serial]
fn two_on_change_handlers_on_a_radio_button_both_run() {
    for (name, make) in radios() {
        let root = TestRoot::new();
        let (first, record_first) = handler();
        let (second, record_second) = handler();
        let radio = make(RwSignal::new(0))
            .on_change(record_first)
            .on_change(record_second);
        let id = radio.id();
        let mut harness = harness(root, radio);

        click(&mut harness, id);
        assert_eq!(*first.borrow(), vec![1], "{name}: the first handler");
        assert_eq!(*second.borrow(), vec![1], "{name}: the second handler");
    }
}

#[test]
#[serial]
fn a_get_disabled_or_followed_radio_button_runs_no_on_change() {
    let gets: [(&str, MakeRadio); 2] = [
        ("new_get", |v| RadioButton::new_get(1, v)),
        ("new_labeled_get", |v| {
            RadioButton::new_labeled_get(1, v, "One")
        }),
    ];
    for (name, make) in gets {
        let root = TestRoot::new();
        let (seen, record) = handler();
        let radio = make(RwSignal::new(0)).on_change(record);
        let id = radio.id();
        let mut harness = harness(root, radio);

        click(&mut harness, id);
        assert!(seen.borrow().is_empty(), "{name}: a click");
    }
    for (name, make) in radios() {
        let root = TestRoot::new();
        let (seen, record) = handler();
        let actual = RwSignal::new(0);
        let radio = make(actual)
            .style(|s| s.set_disabled(true))
            .on_change(record);
        let id = radio.id();
        let mut harness = harness(root, radio);

        actual.set(1);
        harness.rebuild();
        click(&mut harness, id);
        assert!(
            seen.borrow().is_empty(),
            "{name}: a source change or a disabled click"
        );
    }
}
