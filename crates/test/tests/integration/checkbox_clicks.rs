//! A click toggles the state of a checkbox once, on the box and on the label.

use std::cell::RefCell;
use std::rc::Rc;

use floem::AnyView;
use floem::prelude::*;
use floem::views::Checkbox;
use floem_test::prelude::*;
use serial_test::serial;

const CHECK: &str =
    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path d="M1 4l2 2 4-4"/></svg>"#;

/// A closure checkbox constructor.
type ClosureCheckbox = fn() -> Checkbox;
/// A signal checkbox constructor.
type SignalCheckbox = fn(RwSignal<bool>) -> AnyView;

/// Lays `view` out alone at the window's top left.
fn harness(root: TestRoot, view: impl IntoView + 'static) -> HeadlessHarness {
    let view = Stack::new()
        .children((view,))
        .style(|s| s.items_start().size(300.0, 300.0));
    HeadlessHarness::new_with_size(root, view, 300.0, 300.0)
}

/// Clicks the middle of `id`, whose ancestors all sit at the window's origin.
fn click(harness: &mut HeadlessHarness, id: ViewId) {
    let middle = harness.layout_rect_in_parent(id).center();
    harness.click(middle.x, middle.y);
}

/// The values a closure checkbox delivers to `on_change`.
fn recorded(checkbox: Checkbox) -> (Checkbox, Rc<RefCell<Vec<bool>>>) {
    let delivered = Rc::new(RefCell::new(Vec::new()));
    let record = delivered.clone();
    let checkbox = checkbox.on_change(move |value| record.borrow_mut().push(value));
    (checkbox, delivered)
}

#[test]
#[serial]
fn a_click_on_a_closure_checkbox_delivers_the_negated_value_once() {
    let constructors: [(&str, ClosureCheckbox); 2] = [
        ("new", || Checkbox::new(|| true)),
        ("new, icon", || Checkbox::new(|| true).icon(CHECK)),
    ];
    for (name, make) in constructors {
        let root = TestRoot::new();
        let (view, delivered) = recorded(make());
        let id = view.id();
        let mut harness = harness(root, view);

        click(&mut harness, id);
        assert_eq!(*delivered.borrow(), vec![false], "{name}");
    }
}

#[test]
#[serial]
fn a_click_on_a_labeled_closure_checkboxs_box_or_label_delivers_the_negated_value_once() {
    let constructors: [(&str, ClosureCheckbox); 2] = [
        ("new, label", || Checkbox::new(|| true).label(|| "Agree")),
        ("new, label, icon", || {
            Checkbox::new(|| true).label(|| "Agree").icon(CHECK)
        }),
    ];
    for (name, make) in constructors {
        for part in ["box", "label"] {
            let root = TestRoot::new();
            let (view, delivered) = recorded(make());
            let id = view.id();
            let mut harness = harness(root, view);
            let parts = id.children();
            let target = if part == "box" { parts[0] } else { parts[1] };

            click(&mut harness, target);
            assert_eq!(
                *delivered.borrow(),
                vec![false],
                "{name}, a click on its {part}"
            );
        }
    }
}

#[test]
#[serial]
fn a_click_on_a_signal_checkbox_toggles_its_signal_once() {
    let constructors: [(&str, SignalCheckbox); 2] = [
        ("new_rw", |checked| Checkbox::new_rw(checked).into_any()),
        ("new_rw, icon", |checked| {
            Checkbox::new_rw(checked).icon(CHECK).into_any()
        }),
    ];
    for (name, make) in constructors {
        let root = TestRoot::new();
        let checked = RwSignal::new(true);
        let view = make(checked);
        let id = view.id();
        let mut harness = harness(root, view);

        click(&mut harness, id);
        assert!(
            !checked.get_untracked(),
            "{name}: unchecked after one click"
        );
        click(&mut harness, id);
        assert!(checked.get_untracked(), "{name}: checked after two");
    }
}

#[test]
#[serial]
fn a_click_on_a_labeled_signal_checkboxs_box_or_label_toggles_its_signal_once() {
    let constructors: [(&str, SignalCheckbox); 2] = [
        ("new_rw, label", |checked| {
            Checkbox::new_rw(checked).label(|| "Agree").into_any()
        }),
        ("new_rw, label, icon", |checked| {
            Checkbox::new_rw(checked)
                .label(|| "Agree")
                .icon(CHECK)
                .into_any()
        }),
    ];
    for (name, make) in constructors {
        for part in ["box", "label"] {
            let root = TestRoot::new();
            let checked = RwSignal::new(true);
            let view = make(checked);
            let id = view.id();
            let mut harness = harness(root, view);
            let parts = id.children();
            let target = if part == "box" { parts[0] } else { parts[1] };

            click(&mut harness, target);
            assert!(
                !checked.get_untracked(),
                "{name}, a click on its {part}: unchecked after one click"
            );
        }
    }
}

#[test]
#[serial]
fn a_click_is_the_cause_of_the_change_that_a_checkbox_or_a_radio_button_tells() {
    use floem::context::EventCx;
    use floem::event::{Event, InteractionEvent};
    use floem::views::{CheckboxChanged, RadioButton, RadioButtonSelected};
    let causes = Rc::new(RefCell::new(Vec::new()));
    for is_radio in [false, true] {
        let root = TestRoot::new();
        let heard = causes.clone();
        let hear = move |cx: &mut EventCx| heard.borrow_mut().push(cx.triggered_by.cloned());
        let view = if is_radio {
            RadioButton::new(1, 0)
                .on_event_stop(RadioButtonSelected::<i32>::listener(), move |cx, _| {
                    hear(cx)
                })
                .into_any()
        } else {
            Checkbox::new(false)
                .on_event_stop(CheckboxChanged::listener(), move |cx, _| hear(cx))
                .into_any()
        };
        let id = view.view_id();
        let mut harness = harness(root, view);
        click(&mut harness, id);
        let causes = causes.take();
        assert!(
            matches!(
                causes[..],
                [Some(Event::Interaction(InteractionEvent::Click))]
            ),
            "{causes:?}"
        );
    }
}
