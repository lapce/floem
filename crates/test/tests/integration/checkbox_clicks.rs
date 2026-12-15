//! A click toggles each checkbox constructor's state once, on the box and on the label.

use std::cell::RefCell;
use std::rc::Rc;

use floem::AnyView;
use floem::prelude::*;
use floem::views::{
    Checkbox, ValueContainer, checkbox, custom_checkbox, custom_labeled_checkbox, labeled_checkbox,
};
use floem_test::prelude::*;
use serial_test::serial;

const CHECK: &str =
    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><path d="M1 4l2 2 4-4"/></svg>"#;

/// A closure checkbox constructor.
type ClosureCheckbox = fn() -> ValueContainer<bool>;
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
    let middle = harness.get_layout_rect(id).center();
    harness.click(middle.x, middle.y);
}

/// The values a closure checkbox delivers to its `on_update`.
fn recorded(checkbox: ValueContainer<bool>) -> (ValueContainer<bool>, Rc<RefCell<Vec<bool>>>) {
    let delivered = Rc::new(RefCell::new(Vec::new()));
    let record = delivered.clone();
    let checkbox = checkbox.on_update(move |value| record.borrow_mut().push(value));
    (checkbox, delivered)
}

#[test]
#[serial]
fn a_click_on_a_closure_checkbox_delivers_the_negated_value_once() {
    let constructors: [(&str, ClosureCheckbox); 4] = [
        ("Checkbox::new", || Checkbox::new(|| true)),
        ("Checkbox::new_custom", || {
            Checkbox::new_custom(|| true, CHECK)
        }),
        ("checkbox", || checkbox(|| true)),
        ("custom_checkbox", || custom_checkbox(|| true, CHECK)),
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
    let constructors: [(&str, ClosureCheckbox); 4] = [
        ("Checkbox::labeled", || {
            Checkbox::labeled(|| true, || "Agree")
        }),
        ("Checkbox::custom_labeled", || {
            Checkbox::custom_labeled(|| true, || "Agree", CHECK)
        }),
        ("labeled_checkbox", || labeled_checkbox(|| true, || "Agree")),
        ("custom_labeled_checkbox", || {
            custom_labeled_checkbox(|| true, || "Agree", CHECK)
        }),
    ];
    for (name, make) in constructors {
        for part in ["box", "label"] {
            let root = TestRoot::new();
            let (view, delivered) = recorded(make());
            let id = view.id();
            let mut harness = harness(root, view);
            let row = id.children()[0];
            let parts = row.children();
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
        ("Checkbox::new_rw", |checked| {
            Checkbox::new_rw(checked).into_any()
        }),
        ("Checkbox::new_rw_custom", |checked| {
            Checkbox::new_rw_custom(checked, CHECK).into_any()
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
        ("Checkbox::labeled_rw", |checked| {
            Checkbox::labeled_rw(checked, || "Agree").into_any()
        }),
        ("Checkbox::custom_labeled_rw", |checked| {
            Checkbox::custom_labeled_rw(checked, || "Agree", CHECK).into_any()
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
