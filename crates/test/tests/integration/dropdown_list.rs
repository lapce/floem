//! The open list of a dropdown: what each key and click on it does.

use std::cell::RefCell;
use std::rc::Rc;

use floem::prelude::*;
use floem::views::dropdown::{Dropdown, DropdownOpenChanged};
use floem_test::AccessibilityExt;
use floem_test::accesskit::{Action, ActionRequest, Role, TreeId};
use floem_test::kittest::Queryable;
use floem_test::prelude::*;
use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

/// A dropdown of `count` items with `current` of them, open, with what it tells.
struct Open {
    harness: HeadlessHarness,
    rows: Vec<ViewId>,
    told: Rc<RefCell<Vec<String>>>,
}

impl Open {
    fn new(count: i32, current: i32) -> Self {
        let root = TestRoot::new();
        let rows = Rc::new(RefCell::new(Vec::new()));
        let told = Rc::new(RefCell::new(Vec::new()));
        let (made, opened, accepted) = (rows.clone(), told.clone(), told.clone());
        let view = Dropdown::custom(
            current,
            |item: i32| Label::new(item).into_any(),
            0..count,
            move |_| {
                let row = Empty::new().style(|s| s.size(50.0, 20.0));
                made.borrow_mut().push(row.view_id());
                row.into_any()
            },
        )
        .on_accept(move |item| accepted.borrow_mut().push(format!("accept {item}")))
        .on_event_cont(DropdownOpenChanged::listener(), move |_, open| {
            opened.borrow_mut().push(format!("open {open}"))
        })
        .style(|s| s.size(50.0, 20.0));
        let id = view.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
        harness.settle().unwrap();
        id.request_focus();
        harness.settle().unwrap();
        press(&mut harness, NamedKey::Enter, Code::Enter);
        assert_eq!(told.take(), ["open true"]);
        let list = harness
            .accessibility_tree()
            .get_by_role(Role::ListBox)
            .locate()
            .0;
        // The dropdown gives its list the focus in the window's next frame, which only a real
        // window has.
        assert!(harness.perform_action(ActionRequest {
            action: Action::Focus,
            target_tree: TreeId::ROOT,
            target_node: list,
            data: None,
        }));
        harness.settle().unwrap();
        Open {
            harness,
            rows: rows.take(),
            told,
        }
    }

    fn selected(&self) -> Option<usize> {
        self.rows.iter().position(|row| row.is_selected())
    }

    fn is_open(&self) -> bool {
        let tree = self.harness.accessibility_tree();
        tree.query_by_role(Role::ListBox).is_some()
    }
}

fn press(harness: &mut HeadlessHarness, key: NamedKey, code: Code) {
    harness.key_press(Key::Named(key), code, Modifiers::empty());
    harness.settle().unwrap();
}

const MOVES: [(NamedKey, Code); 4] = [
    (NamedKey::Home, Code::Home),
    (NamedKey::End, Code::End),
    (NamedKey::ArrowUp, Code::ArrowUp),
    (NamedKey::ArrowDown, Code::ArrowDown),
];

#[test]
fn the_keys_move_the_selection_and_take_the_item() {
    for (current, moved_to) in [
        (0, [0, 3, 0, 1]),
        (2, [0, 3, 1, 3]),
        (3, [0, 3, 2, 3]),
        // Not one of the items.
        (9, [0, 3, 3, 0]),
    ] {
        for ((key, code), to) in MOVES.into_iter().zip(moved_to) {
            for (take, code_of_take) in [
                (Key::Named(NamedKey::Enter), Code::Enter),
                (Key::Character(" ".into()), Code::Space),
            ] {
                let case = format!("{key:?} from {current}, then {take:?}");
                let mut open = Open::new(4, current);
                let before = usize::try_from(current).ok().filter(|row| *row < 4);
                assert_eq!(open.selected(), before, "{case}");
                press(&mut open.harness, key, code);
                assert_eq!(open.selected(), Some(to), "{case}");
                assert!(open.told.borrow().is_empty() && open.is_open(), "{case}");
                open.harness
                    .key_press(take, code_of_take, Modifiers::empty());
                open.harness.settle().unwrap();
                assert!(!open.is_open(), "{case}");
                let accepted = format!("accept {to}");
                assert_eq!(open.told.take(), ["open false", &accepted], "{case}");
            }
        }
    }
}

#[test]
fn a_click_takes_the_item_the_current_one_too() {
    for row in 0..3 {
        let mut open = Open::new(3, 1);
        let at = open.rows[row].visual_rect().center();
        open.harness.click(at.x, at.y);
        open.harness.settle().unwrap();
        assert!(!open.is_open(), "item {row}");
        let accepted = format!("accept {row}");
        assert_eq!(open.told.take(), ["open false", &accepted], "item {row}");
    }
}

#[test]
fn escape_closes_the_list_without_taking_an_item() {
    let mut open = Open::new(3, 1);
    press(&mut open.harness, NamedKey::ArrowDown, Code::ArrowDown);
    assert_eq!(open.selected(), Some(2));

    press(&mut open.harness, NamedKey::Escape, Code::Escape);
    assert!(!open.is_open());
    assert_eq!(open.told.take(), ["open false"]);

    // Focus is back on the dropdown.
    press(&mut open.harness, NamedKey::Enter, Code::Enter);
    assert!(open.is_open());
    assert_eq!(open.told.take(), ["open true"]);
}

#[test]
fn enter_takes_the_current_item() {
    let mut open = Open::new(3, 1);
    press(&mut open.harness, NamedKey::Enter, Code::Enter);
    assert!(!open.is_open());
    assert_eq!(open.told.take(), ["open false", "accept 1"]);
}

#[test]
fn a_dropdown_without_items_takes_every_key() {
    for (key, code) in MOVES.into_iter().chain([(NamedKey::Enter, Code::Enter)]) {
        let mut open = Open::new(0, 1);
        press(&mut open.harness, key, code);
        assert!(open.is_open(), "{key:?}");
        assert!(open.told.borrow().is_empty(), "{key:?}");
    }
}
