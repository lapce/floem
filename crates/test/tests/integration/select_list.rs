//! The list to select from in the docs of `VirtualStack`.

use std::cell::RefCell;
use std::rc::Rc;

use floem::accesskit::Role;
use floem::prelude::*;
use floem_test::AccessibilityExt;
use floem_test::kittest::Queryable;
use floem_test::prelude::*;
use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

#[path = "../../../../src/views/select_list_example.rs"]
mod example;

struct Rows {
    harness: HeadlessHarness,
    names: RwSignal<Vec<String>>,
    selected: RwSignal<Option<usize>>,
    opened: Rc<RefCell<Vec<usize>>>,
    list: ViewId,
}

impl Rows {
    fn new(count: usize, selected: Option<usize>) -> Self {
        let root = TestRoot::new();
        let names = RwSignal::new((0..count).map(|index| format!("name {index}")).collect());
        let selected = RwSignal::new(selected);
        let opened = Rc::new(RefCell::new(Vec::new()));
        let open = opened.clone();
        let view = example::select_list(names, selected, move |row| open.borrow_mut().push(row))
            .into_view();
        let list = view.view_id().children()[0];
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);
        harness.settle().unwrap();
        list.request_focus();
        harness.settle().unwrap();
        Rows {
            harness,
            names,
            selected,
            opened,
            list,
        }
    }

    fn press(&mut self, key: NamedKey, code: Code) -> Option<usize> {
        self.harness
            .key_press(Key::Named(key), code, Modifiers::empty());
        self.harness.settle().unwrap();
        self.selected.get_untracked()
    }

    /// Where the selected row starts in the 100 that show.
    fn top(&self) -> f64 {
        let row = self.selected.get_untracked().unwrap() as f64;
        self.list.get_visual_rect_no_clip().y0 + row * 24.0
    }
}

#[test]
fn keys_and_clicks_select_and_open_the_rows_of_the_documented_list() {
    let mut rows = Rows::new(50, None);
    assert_eq!(rows.press(NamedKey::ArrowDown, Code::ArrowDown), Some(0));
    assert_eq!(rows.press(NamedKey::ArrowUp, Code::ArrowUp), Some(0));
    for row in 1..=10 {
        let to = rows.press(NamedKey::ArrowDown, Code::ArrowDown);
        assert_eq!(to, Some(row));
        assert!(
            (0.0..=76.0).contains(&rows.top()),
            "row {row}: {}",
            rows.top()
        );
    }
    assert_eq!(rows.press(NamedKey::End, Code::End), Some(49));
    assert!((70.0..=76.0).contains(&rows.top()), "{}", rows.top());
    assert_eq!(rows.press(NamedKey::ArrowDown, Code::ArrowDown), Some(49));
    assert_eq!(rows.press(NamedKey::ArrowUp, Code::ArrowUp), Some(48));
    assert_eq!(rows.press(NamedKey::Enter, Code::Enter), Some(48));
    assert_eq!(rows.opened.take(), [48]);
    assert_eq!(rows.press(NamedKey::Home, Code::Home), Some(0));
    assert!((0.0..=6.0).contains(&rows.top()), "{}", rows.top());

    rows.harness.click(50.0, 60.0);
    rows.harness.settle().unwrap();
    assert_eq!(rows.selected.get_untracked(), Some(2));
    assert!(rows.opened.borrow().is_empty());
    assert_eq!(rows.press(NamedKey::Enter, Code::Enter), Some(2));
    assert_eq!(
        rows.opened.take(),
        [2],
        "the list has the focus after a click"
    );

    rows.selected.set(None);
    assert_eq!(rows.press(NamedKey::Enter, Code::Enter), None);
    assert_eq!(rows.press(NamedKey::ArrowUp, Code::ArrowUp), Some(49));

    // The selected one has gone: it is as with none.
    rows.names.update(|names| names.truncate(10));
    assert_eq!(rows.press(NamedKey::Enter, Code::Enter), Some(49));
    assert!(rows.opened.borrow().is_empty());
    assert_eq!(rows.press(NamedKey::ArrowUp, Code::ArrowUp), Some(9));
    rows.selected.set(Some(49));
    assert_eq!(rows.press(NamedKey::ArrowDown, Code::ArrowDown), Some(0));

    rows.names.set(Vec::new());
    for (key, code) in [
        (NamedKey::Enter, Code::Enter),
        (NamedKey::ArrowDown, Code::ArrowDown),
        (NamedKey::ArrowUp, Code::ArrowUp),
        (NamedKey::Home, Code::Home),
        (NamedKey::End, Code::End),
    ] {
        assert_eq!(rows.press(key, code), Some(0), "nothing to select");
    }
    assert!(rows.opened.borrow().is_empty());
}

#[test]
fn the_documented_list_opens_with_its_selected_row_in_view() {
    let rows = Rows::new(50, Some(30));
    assert!((0.0..=76.0).contains(&rows.top()), "{}", rows.top());
}

/// What a screen reader has of a list of four rows with the second selected.
#[test]
fn the_documented_list_is_a_list_box_of_options() {
    let rows = Rows::new(4, Some(1));
    let tree = rows.harness.accessibility_tree();
    let list = tree.get_by_role(Role::ListBox);
    let options: Vec<_> = list
        .children()
        .map(|row| {
            (
                row.role(),
                row.data().is_selected(),
                row.data().value().map(String::from),
            )
        })
        .collect();
    let option = |index, selected| {
        (
            Role::ListBoxOption,
            Some(selected),
            Some(format!("name {index}")),
        )
    };
    assert_eq!(
        options,
        [
            option(0, false),
            option(1, true),
            option(2, false),
            option(3, false)
        ]
    );
}
