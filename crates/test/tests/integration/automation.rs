//! An automation handle driven from another thread, served by the headless harness.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use floem::accessibility::tree_update;
use floem::automation::{AutomationError, AutomationHandle, SyntheticButton, SyntheticInput};
use floem::kurbo::{Point, Size};
use floem::views::{TextEditor, TextInput};
use floem::window::WindowId;
use floem_test::TestRoot;
use floem_test::accesskit::{Action, ActionRequest, TreeId};
use floem_test::prelude::*;
use futures::executor::block_on;
use serial_test::serial;
use ui_events::keyboard::{Code, Key, Modifiers};

use crate::support::composed_bounds;

/// Runs `work` on a second thread with `handle`, serving the harness until it returns.
fn drive<T: Send + 'static>(
    harness: &mut HeadlessHarness,
    work: impl FnOnce(AutomationHandle) -> T + Send + 'static,
) -> T {
    let handle = harness.automation_handle();
    let worker = thread::spawn(move || work(handle));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !worker.is_finished() {
        assert!(Instant::now() < deadline, "the worker did not finish");
        harness.serve_automation();
        thread::sleep(Duration::from_millis(1));
    }
    worker.join().expect("the worker panicked")
}

fn click(view: ViewId) -> ActionRequest {
    ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: view.accesskit_id(),
        data: None,
    }
}

fn counted(runs: &Rc<Cell<u32>>) -> impl IntoView + use<> {
    let runs = runs.clone();
    Empty::new()
        .style(|s| s.size(40.0, 20.0).focusable())
        .on_click(move |_| runs.set(runs.get() + 1))
}

#[test]
fn the_handle_is_send_sync_and_clone() {
    fn check<T: Send + Sync + Clone>() {}
    check::<AutomationHandle>();
}

#[test]
#[serial]
fn windows_lists_the_harness_window_with_its_size_and_scale() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(root, Empty::new(), 300.0, 200.0);
    harness.set_scale(2.0);
    harness.rebuild();
    let id = harness.window_id();

    let windows = drive(&mut harness, |h| block_on(h.windows())).expect("windows");
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].id, id);
    assert_eq!(windows[0].title, "");
    assert_eq!(windows[0].size, Size::new(300.0, 200.0));
    assert_eq!(windows[0].scale, 2.0);
}

#[test]
#[serial]
fn under_an_app_zoom_the_size_is_in_the_trees_space() {
    let root = TestRoot::new();
    let view = Empty::new().style(|s| s.size_full());
    let view_id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    Window::current().set_scale(2.0);
    harness.rebuild();
    let bounds = tree_update(harness.root_id())
        .nodes
        .into_iter()
        .find(|(node, _)| *node == view_id.accesskit_id())
        .and_then(|(_, node)| node.bounds())
        .expect("the view's bounds");

    let windows = drive(&mut harness, |h| block_on(h.windows())).expect("windows");
    assert_eq!(windows[0].scale, 2.0);
    assert_eq!(windows[0].size, Size::new(bounds.width(), bounds.height()));
    assert_eq!(windows[0].size, Size::new(150.0, 100.0));
}

#[test]
#[serial]
fn a_set_title_reaches_the_tree_and_the_window_list() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(root, Empty::new(), 300.0, 200.0);
    Window::current().set_title("Settings");
    harness.rebuild();
    let root_node = harness.root_id().accesskit_id();
    let tree = tree_update(harness.root_id());
    let label = tree
        .nodes
        .iter()
        .find(|(id, _)| *id == root_node)
        .and_then(|(_, node)| node.label().map(str::to_string));
    assert_eq!(label.as_deref(), Some("Settings"));

    let windows = drive(&mut harness, |h| block_on(h.windows())).expect("windows");
    assert_eq!(windows[0].title, "Settings");
}

#[test]
#[serial]
fn tree_equals_the_windows_semantics_tree() {
    let root = TestRoot::new();
    let view = Stack::new().children((Empty::new().accessible_label("a"), Label::new("b")));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    let id = harness.window_id();

    let tree = drive(&mut harness, move |h| block_on(h.tree(id))).expect("tree");
    assert_eq!(tree, tree_update(harness.root_id()));
}

#[test]
#[serial]
fn perform_action_runs_a_click_and_the_next_tree_shows_it() {
    let root = TestRoot::new();
    let count = RwSignal::new(0);
    let button = Empty::new()
        .style(|s| s.size(40.0, 20.0))
        .on_click(move |_| count.update(|c| *c += 1))
        .semantics(move |node| node.set_label(format!("pressed {}", count.get())));
    let request = click(button.id());
    let mut harness = HeadlessHarness::new_with_size(root, button, 300.0, 200.0);
    let id = harness.window_id();

    let (delivered, tree) = drive(&mut harness, move |h| {
        let delivered = block_on(h.perform_action(id, request));
        (delivered, block_on(h.tree(id)))
    });
    assert_eq!(delivered, Ok(true));
    assert_eq!(count.get_untracked(), 1);
    let tree = tree.expect("tree");
    assert!(
        tree.nodes
            .iter()
            .any(|(_, node)| node.label() == Some("pressed 1")),
        "the tree after the action shows it"
    );
}

#[test]
#[serial]
fn perform_action_on_a_removed_target_is_not_delivered() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let view = counted(&runs).into_view();
    let view_id = view.id();
    let mut harness =
        HeadlessHarness::new_with_size(root, Stack::new().children((view,)), 300.0, 200.0);
    let id = harness.window_id();
    let request = click(view_id);
    view_id.remove();

    let delivered = drive(&mut harness, move |h| {
        block_on(h.perform_action(id, request))
    });
    assert_eq!(delivered, Ok(false));
    assert_eq!(runs.get(), 0);
}

#[test]
#[serial]
fn a_click_at_a_point_runs_the_view_there() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let view = Stack::new()
        .children((Empty::new().style(|s| s.size(40.0, 20.0)), counted(&runs)))
        .style(|s| s.flex_col());
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    let id = harness.window_id();

    let result = drive(&mut harness, move |h| {
        block_on(h.input(
            id,
            SyntheticInput::Click {
                point: Point::new(10.0, 30.0),
                button: SyntheticButton::Primary,
                modifiers: Modifiers::empty(),
            },
        ))
    });
    assert_eq!(result, Ok(()));
    assert_eq!(runs.get(), 1);
}

#[test]
#[serial]
fn at_scale_two_a_click_at_a_nodes_tree_centre_hits_it() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let target = counted(&runs).into_view();
    let target_id = target.id();
    let view = Stack::new()
        .children((Empty::new().style(|s| s.size(60.0, 50.0)), target))
        .style(|s| s.flex_col().padding(7.0).padding_left(70.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    harness.set_scale(2.0);
    harness.rebuild();
    let id = harness.window_id();
    let bounds = composed_bounds(&tree_update(harness.root_id()), target_id.accesskit_id())
        .expect("the target's bounds");
    let centre = Point::new((bounds.x0 + bounds.x1) / 2.0, (bounds.y0 + bounds.y1) / 2.0);

    drive(&mut harness, move |h| {
        block_on(h.input(
            id,
            SyntheticInput::Click {
                point: centre,
                button: SyntheticButton::Primary,
                modifiers: Modifiers::empty(),
            },
        ))
    })
    .expect("input");
    assert_eq!(runs.get(), 1, "clicked at {centre:?}");
}

#[test]
#[serial]
fn a_click_places_a_text_editors_cursor() {
    let root = TestRoot::new();
    let editor = TextEditor::new("first line\nsecond line").style(|s| s.size(300.0, 200.0));
    let cursor = editor.editor().cursor;
    let mut harness = HeadlessHarness::new_with_size(root, editor, 300.0, 200.0);
    let id = harness.window_id();
    assert_eq!(cursor.get_untracked().offset(), 0);

    drive(&mut harness, move |h| {
        block_on(h.input(
            id,
            SyntheticInput::Click {
                point: Point::new(200.0, 30.0),
                button: SyntheticButton::Primary,
                modifiers: Modifiers::empty(),
            },
        ))
    })
    .expect("input");
    assert_eq!(
        cursor.get_untracked().offset(),
        "first line\nsecond line".len(),
        "the click lands past the end of the second line"
    );
}

#[test]
#[serial]
fn a_space_key_press_activates_the_focused_view() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let view = counted(&runs).into_view();
    let view_id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    view_id.request_focus();
    harness.rebuild();
    let id = harness.window_id();

    drive(&mut harness, move |h| {
        block_on(h.input(
            id,
            SyntheticInput::Key {
                key: Key::Character(" ".into()),
                code: Code::Space,
                modifiers: Modifiers::empty(),
            },
        ))
    })
    .expect("input");
    assert_eq!(runs.get(), 1);
}

#[test]
#[serial]
fn text_reaches_the_focused_text_input() {
    let root = TestRoot::new();
    let text = RwSignal::new(String::new());
    let input = TextInput::new_rw(text).style(|s| s.width(100.0));
    let input_id = input.id();
    let mut harness = HeadlessHarness::new_with_size(root, input, 300.0, 200.0);
    input_id.request_focus();
    harness.rebuild();
    let id = harness.window_id();

    drive(&mut harness, move |h| {
        block_on(h.input(id, SyntheticInput::Text("typed".to_string())))
    })
    .expect("input");
    assert_eq!(text.get_untracked(), "typed");
}

#[test]
#[serial]
fn a_call_on_the_ui_thread_fails_at_once() {
    let root = TestRoot::new();
    let harness = HeadlessHarness::new_with_size(root, Empty::new(), 300.0, 200.0);
    let handle = harness.automation_handle();

    assert_eq!(
        block_on(handle.windows()).err(),
        Some(AutomationError::OnUiThread)
    );
}

#[test]
#[serial]
fn an_unknown_window_fails_with_no_window() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(root, Empty::new(), 300.0, 200.0);
    let other_root = TestRoot::new();
    let other = HeadlessHarness::new_with_size(other_root, Empty::new(), 300.0, 200.0);
    let unknown: WindowId = other.window_id();

    let tree = drive(&mut harness, move |h| block_on(h.tree(unknown)));
    assert_eq!(tree.err(), Some(AutomationError::NoWindow));
}

#[test]
#[serial]
fn a_headless_window_answers_a_screenshot_at_its_physical_size() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(root, Empty::new(), 200.0, 100.0);
    harness.set_scale(2.0);
    let id = harness.window_id();

    let screenshot = drive(&mut harness, move |h| block_on(h.screenshot(id)))
        .expect("a headless window answers a screenshot");
    assert_eq!((screenshot.width, screenshot.height), (400, 200));
    assert_eq!(screenshot.data.len(), 400 * 200 * 4);
}

#[test]
#[serial]
fn requests_queued_before_serving_are_answered_in_order() {
    let root = TestRoot::new();
    let order = Rc::new(RefCell::new(Vec::new()));
    let named = |name: &'static str| {
        let order = order.clone();
        Empty::new()
            .style(|s| s.size(20.0, 20.0))
            .on_click(move |_| order.borrow_mut().push(name))
    };
    let (a, b, c) = (named("a"), named("b"), named("c"));
    let requests = [click(b.id()), click(c.id()), click(a.id())];
    let mut harness =
        HeadlessHarness::new_with_size(root, Stack::new().children((a, b, c)), 300.0, 200.0);
    let id = harness.window_id();
    let handle = harness.automation_handle();

    let (queued_tx, queued_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let replies: Vec<_> = requests
            .into_iter()
            .map(|request| handle.perform_action(id, request))
            .collect();
        queued_tx.send(()).unwrap();
        replies.into_iter().map(block_on).collect::<Vec<_>>()
    });
    queued_rx.recv().unwrap();
    harness.serve_automation();
    let replies = worker.join().unwrap();

    assert_eq!(replies, vec![Ok(true), Ok(true), Ok(true)]);
    assert_eq!(*order.borrow(), vec!["b", "c", "a"]);
}

#[test]
#[serial]
fn dropping_the_harness_fails_a_pending_call_with_closed() {
    let root = TestRoot::new();
    let harness = HeadlessHarness::new_with_size(root, Empty::new(), 300.0, 200.0);
    let id = harness.window_id();
    let handle = harness.automation_handle();

    let (queued_tx, queued_rx) = mpsc::channel();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let worker = thread::spawn(move || {
        let pending = handle.tree(id);
        queued_tx.send(()).unwrap();
        let pending = block_on(pending).err();
        go_rx.recv().unwrap();
        let later = block_on(handle.windows()).err();
        (pending, later)
    });
    queued_rx.recv().unwrap();
    drop(harness);
    go_tx.send(()).unwrap();

    let (pending, later) = worker.join().unwrap();
    assert_eq!(pending, Some(AutomationError::Closed));
    assert_eq!(
        later,
        Some(AutomationError::Closed),
        "a later call fails too"
    );
}

/// The locations a focused view's key-down listener sees, as `send` presses each `(key, code)`.
fn key_locations(
    send: impl FnOnce(&mut HeadlessHarness, Vec<(Key, Code)>),
    keys: Vec<(Key, Code)>,
) -> Vec<ui_events::keyboard::Location> {
    use floem::event::KeyEvent;
    let root = TestRoot::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = seen.clone();
    let view = Empty::new()
        .style(|s| s.size(40.0, 20.0).focusable())
        .on_event_stop(listener::KeyDown, move |_, e: &KeyEvent| {
            record.borrow_mut().push(e.location);
        })
        .into_view();
    let view_id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    view_id.request_focus();
    harness.rebuild();
    send(&mut harness, keys);
    seen.take()
}

#[test]
#[serial]
fn a_key_press_reaches_a_view_with_its_location_through_the_harness_and_automation() {
    use ui_events::keyboard::{Location, NamedKey};
    let keys = vec![
        (Key::Named(NamedKey::Shift), Code::ShiftLeft),
        (Key::Character("1".into()), Code::Numpad1),
    ];
    let expected = vec![Location::Left, Location::Numpad];

    let through_harness = key_locations(
        |harness, keys| {
            for (key, code) in keys {
                harness.key_press(key, code, Modifiers::empty());
            }
        },
        keys.clone(),
    );
    assert_eq!(
        through_harness, expected,
        "through HeadlessHarness::key_press"
    );

    let through_automation = key_locations(
        |harness, keys| {
            let id = harness.window_id();
            drive(harness, move |h| {
                for (key, code) in keys {
                    block_on(h.input(
                        id,
                        SyntheticInput::Key {
                            key,
                            code,
                            modifiers: Modifiers::empty(),
                        },
                    ))
                    .expect("input");
                }
            })
        },
        keys,
    );
    assert_eq!(
        through_automation, expected,
        "through automation's key input"
    );
}

/// The key events a focused view's key-down listener sees: key, code, location, modifiers,
/// key without modifiers and dead character.
type SeenKey = (
    Key,
    Code,
    ui_events::keyboard::Location,
    Modifiers,
    Key,
    Option<char>,
);

/// The key-down events a focused view sees as `send` presses each `(code, modifiers)`.
fn physical_keys_seen(
    send: impl FnOnce(&mut HeadlessHarness, Vec<(Code, Modifiers)>),
    keys: Vec<(Code, Modifiers)>,
) -> Vec<SeenKey> {
    use floem::event::KeyEvent;
    let root = TestRoot::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = seen.clone();
    let view = Empty::new()
        .style(|s| s.size(40.0, 20.0).focusable())
        .on_event_stop(listener::KeyDown, move |_, e: &KeyEvent| {
            record.borrow_mut().push((
                e.key.clone(),
                e.code,
                e.location,
                e.modifiers,
                e.key_without_modifiers.clone(),
                e.dead_char,
            ));
        })
        .into_view();
    let view_id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    view_id.request_focus();
    harness.rebuild();
    send(&mut harness, keys);
    seen.take()
}

#[test]
#[serial]
fn a_physical_key_reaches_a_view_alike_through_the_harness_and_automation() {
    use floem::keyboard_layout::{Keyboard, KeyboardLayout, KeyboardOs};
    use ui_events::keyboard::{Location, NamedKey};
    let german_linux = Keyboard::new(KeyboardLayout::German, KeyboardOs::Linux);
    let keys = vec![
        (Code::Digit7, Modifiers::CONTROL | Modifiers::SHIFT),
        (Code::Backquote, Modifiers::empty()),
        (Code::KeyA, Modifiers::empty()),
        (Code::KeyQ, Modifiers::ALT_GRAPH),
        (Code::Numpad1, Modifiers::empty()),
        (Code::ShiftLeft, Modifiers::empty()),
    ];

    let through_harness = physical_keys_seen(
        move |harness, keys| {
            harness.set_keyboard(german_linux);
            for (code, modifiers) in keys {
                harness.physical_key_press(code, modifiers);
            }
        },
        keys.clone(),
    );
    let through_automation = physical_keys_seen(
        move |harness, keys| {
            let id = harness.window_id();
            drive(harness, move |h| {
                for (code, modifiers) in keys {
                    block_on(h.input(
                        id,
                        SyntheticInput::PhysicalKey {
                            code,
                            modifiers,
                            keyboard: german_linux,
                        },
                    ))
                    .expect("input");
                }
            })
        },
        keys,
    );

    let character = |c: &str| Key::Character(c.into());
    let expected = vec![
        (
            character("/"),
            Code::Digit7,
            Location::Standard,
            Modifiers::CONTROL | Modifiers::SHIFT,
            character("7"),
            None,
        ),
        (
            Key::Named(NamedKey::Dead),
            Code::Backquote,
            Location::Standard,
            Modifiers::empty(),
            Key::Named(NamedKey::Unidentified),
            Some('^'),
        ),
        (
            character("â"),
            Code::KeyA,
            Location::Standard,
            Modifiers::empty(),
            character("a"),
            None,
        ),
        (
            character("@"),
            Code::KeyQ,
            Location::Standard,
            Modifiers::empty(),
            character("q"),
            None,
        ),
        (
            character("1"),
            Code::Numpad1,
            Location::Numpad,
            Modifiers::empty(),
            character("1"),
            None,
        ),
        (
            Key::Named(NamedKey::Shift),
            Code::ShiftLeft,
            Location::Left,
            Modifiers::empty(),
            Key::Named(NamedKey::Shift),
            None,
        ),
    ];
    assert_eq!(through_harness, expected, "through HeadlessHarness");
    assert_eq!(through_automation, expected, "through automation");
}

#[test]
#[serial]
fn physical_key_releases_modifiers_and_stays_in_sync_with_other_inputs() {
    use floem::keyboard_layout::{Keyboard, KeyboardLayout, KeyboardOs};
    let mac_us = Keyboard::new(KeyboardLayout::Us, KeyboardOs::MacOs);
    let cmd_alt = Modifiers::META | Modifiers::ALT;

    let root = TestRoot::new();
    let seen: Rc<RefCell<Vec<(Key, Code, Modifiers)>>> = Rc::default();
    let log = seen.clone();
    let view = Empty::new()
        .style(|s| s.size_full().focusable())
        .on_event_stop(listener::KeyDown, move |_, e| {
            log.borrow_mut().push((e.key.clone(), e.code, e.modifiers));
        });
    let view_id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    view_id.request_focus();
    harness.rebuild();

    let id = harness.window_id();
    drive(&mut harness, move |h| {
        // 1. PhysicalKey with Cmd+Option+R.
        block_on(h.input(
            id,
            SyntheticInput::PhysicalKey {
                code: Code::KeyR,
                modifiers: cmd_alt,
                keyboard: mac_us,
            },
        ))
        .expect("first physical key");

        // 2. Plain Key without modifiers must not inherit stuck Cmd+Option.
        block_on(h.input(
            id,
            SyntheticInput::Key {
                key: Key::Character("a".into()),
                code: Code::KeyA,
                modifiers: Modifiers::empty(),
            },
        ))
        .expect("plain key");

        // 3. Click with a modifier resets modifiers to empty on release.
        block_on(h.input(
            id,
            SyntheticInput::Click {
                point: Point::new(10.0, 10.0),
                button: SyntheticButton::Primary,
                modifiers: Modifiers::SHIFT,
            },
        ))
        .expect("shift click");

        // 4. PhysicalKey with Cmd+Option+R again must still carry Cmd+Option (not plain "r").
        block_on(h.input(
            id,
            SyntheticInput::PhysicalKey {
                code: Code::KeyR,
                modifiers: cmd_alt,
                keyboard: mac_us,
            },
        ))
        .expect("second physical key");
    });

    assert_eq!(
        seen.take(),
        vec![
            (Key::Character("r".into()), Code::KeyR, cmd_alt),
            (Key::Character("a".into()), Code::KeyA, Modifiers::empty()),
            (Key::Character("r".into()), Code::KeyR, cmd_alt),
        ]
    );
}

#[test]
#[serial]
fn headless_physical_key_stays_in_sync_after_key_press_resets_modifiers() {
    use floem::keyboard_layout::{Keyboard, KeyboardLayout, KeyboardOs};
    let mac_us = Keyboard::new(KeyboardLayout::Us, KeyboardOs::MacOs);
    let cmd_alt = Modifiers::META | Modifiers::ALT;

    let root = TestRoot::new();
    let seen: Rc<RefCell<Vec<(Key, Code, Modifiers)>>> = Rc::default();
    let log = seen.clone();
    let view = Empty::new()
        .style(|s| s.size_full().focusable())
        .on_event_stop(listener::KeyDown, move |_, e| {
            log.borrow_mut().push((e.key.clone(), e.code, e.modifiers));
        });
    let view_id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    view_id.request_focus();
    harness.rebuild();

    harness.set_keyboard(mac_us);
    harness.physical_key_press(Code::KeyR, cmd_alt);
    harness.key_press(Key::Character("a".into()), Code::KeyA, Modifiers::empty());
    harness.physical_key_press(Code::KeyR, cmd_alt);

    assert_eq!(
        seen.take(),
        vec![
            (Key::Character("r".into()), Code::KeyR, cmd_alt),
            (Key::Character("a".into()), Code::KeyA, Modifiers::empty()),
            (Key::Character("r".into()), Code::KeyR, cmd_alt),
        ]
    );
}

#[test]
#[serial]
fn a_text_input_gets_the_character_a_dead_key_composes_on_every_os() {
    use floem::keyboard_layout::{Keyboard, KeyboardLayout, KeyboardOs};
    for os in KeyboardOs::ALL {
        let keyboard = Keyboard::new(KeyboardLayout::German, os);
        // VS Code's macOS German table has `^` on the key macOS reports as IntlBackslash.
        let circumflex = if os == KeyboardOs::MacOs {
            Code::IntlBackslash
        } else {
            Code::Backquote
        };
        for through_automation in [false, true] {
            let root = TestRoot::new();
            let text = RwSignal::new(String::new());
            let input = TextInput::new_rw(text).style(|s| s.width(100.0));
            let input_id = input.id();
            let mut harness = HeadlessHarness::new_with_size(root, input, 300.0, 200.0);
            input_id.request_focus();
            harness.rebuild();
            let keys = [circumflex, Code::KeyA];
            if through_automation {
                let id = harness.window_id();
                drive(&mut harness, move |h| {
                    for code in keys {
                        block_on(h.input(
                            id,
                            SyntheticInput::PhysicalKey {
                                code,
                                modifiers: Modifiers::empty(),
                                keyboard,
                            },
                        ))
                        .expect("input");
                    }
                });
            } else {
                harness.set_keyboard(keyboard);
                for code in keys {
                    harness.physical_key_press(code, Modifiers::empty());
                }
            }
            assert_eq!(
                text.get_untracked(),
                "â",
                "{os:?}, through automation: {through_automation}"
            );
        }
    }
}

#[test]
#[serial]
fn resetting_dead_keys_on_a_dead_press_leaves_the_next_key_alone_except_on_macos() {
    use floem::event::KeyEvent;
    use floem::keyboard_layout::{Keyboard, KeyboardLayout, KeyboardOs};
    for os in KeyboardOs::ALL {
        let root = TestRoot::new();
        let seen = Rc::new(RefCell::new(Vec::new()));
        let record = seen.clone();
        let view = Empty::new()
            .style(|s| s.size(40.0, 20.0).focusable())
            .on_event_stop(listener::KeyDown, move |_, e: &KeyEvent| {
                if e.dead_char.is_some() {
                    floem::Window::current().reset_dead_keys();
                }
                record.borrow_mut().push(e.key.clone());
            })
            .into_view();
        let view_id = view.id();
        let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
        view_id.request_focus();
        harness.rebuild();
        harness.set_keyboard(Keyboard::new(KeyboardLayout::German, os));
        let circumflex = if os == KeyboardOs::MacOs {
            Code::IntlBackslash
        } else {
            Code::Backquote
        };
        harness.physical_key_press(circumflex, Modifiers::empty());
        harness.physical_key_press(Code::KeyA, Modifiers::empty());
        // winit's macOS reset does nothing, so the dead key still composes there.
        let after_reset = if os == KeyboardOs::MacOs { "â" } else { "a" };
        assert_eq!(
            seen.borrow().last(),
            Some(&Key::Character(after_reset.into())),
            "{os:?}: {:?}",
            seen.borrow()
        );
    }
}

/// The RGBA pixel at `(x, y)` of a screenshot.
fn pixel(shot: &floem::automation::Screenshot, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * shot.width + x) * 4) as usize;
    shot.data[i..i + 4].try_into().unwrap()
}

#[test]
#[serial]
fn a_screenshot_shows_the_state_at_the_time_it_is_asked_for() {
    use floem::peniko::Color;
    let root = TestRoot::new();
    let colour = RwSignal::new(Color::from_rgb8(255, 0, 0));
    let view = Empty::new().style(move |s| s.size_full().background(colour.get()));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);
    let id = harness.window_id();

    let first = drive(&mut harness, move |h| block_on(h.screenshot(id))).expect("screenshot");
    assert_eq!(pixel(&first, 100, 50), [255, 0, 0, 255]);

    colour.set(Color::from_rgb8(0, 0, 255));
    let second = drive(&mut harness, move |h| block_on(h.screenshot(id))).expect("screenshot");
    assert_eq!(pixel(&second, 100, 50), [0, 0, 255, 255]);
}

#[test]
#[serial]
fn a_picture_smaller_than_its_own_size_keeps_its_shadow_and_outline() {
    use floem::peniko::Color;
    const PICTURE: &str = r##"<svg width="200" height="100" viewBox="0 0 200 100" xmlns="http://www.w3.org/2000/svg"><path d="M0 0H200V100H0Z" fill="#0000ff"/></svg>"##;
    let root = TestRoot::new();
    let picture = Svg::new(PICTURE).style(|s| {
        s.size(40.0, 20.0)
            .box_shadow_color(Color::from_rgb8(255, 0, 0))
            .box_shadow_h_offset(0.0)
            .box_shadow_v_offset(20.0)
            .outline(4.0)
            .outline_color(Color::from_rgb8(0, 255, 0))
    });
    let view = Stack::new()
        .children(picture)
        .style(|s| s.size_full().background(Color::WHITE).padding(20.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);
    let id = harness.window_id();
    let shot = drive(&mut harness, move |h| block_on(h.screenshot(id))).expect("screenshot");
    assert_eq!(pixel(&shot, 40, 30), [0, 0, 255, 255], "the picture");
    assert_eq!(pixel(&shot, 40, 18), [0, 255, 0, 255], "the outline");
    assert_eq!(pixel(&shot, 40, 47), [255, 0, 0, 255], "the shadow");
}

#[test]
#[serial]
fn a_screenshot_draws_a_labels_text() {
    use floem::peniko::Color;
    let root = TestRoot::new();
    let label = Label::new("Hello")
        .style(|s| s.font_size(24.0).color(Color::BLACK))
        .into_view();
    let label_id = label.id();
    let view = Stack::new()
        .children((label,))
        .style(|s| s.size_full().background(Color::WHITE).padding(10.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);
    harness.rebuild();
    let id = harness.window_id();
    let bounds = composed_bounds(&tree_update(harness.root_id()), label_id.accesskit_id())
        .expect("the label's bounds");

    let shot = drive(&mut harness, move |h| block_on(h.screenshot(id))).expect("screenshot");
    let inked = (bounds.y0.ceil() as u32..bounds.y1.floor() as u32)
        .flat_map(|y| (bounds.x0.ceil() as u32..bounds.x1.floor() as u32).map(move |x| (x, y)))
        .filter(|(x, y)| pixel(&shot, *x, *y) != [255, 255, 255, 255])
        .count();
    assert!(
        inked > 20,
        "{inked} non-background pixels inside {bounds:?}"
    );
    let outside = pixel(&shot, shot.width - 2, shot.height - 2);
    assert_eq!(
        outside,
        [255, 255, 255, 255],
        "background outside the label"
    );
}

#[test]
#[serial]
fn a_click_through_automation_reads_the_same_counts_from_the_harness_and_the_handle() {
    let root = TestRoot::new();
    let red = RwSignal::new(true);
    let view = Stack::new().children((
        Empty::new()
            .style(move |s| {
                s.size(60.0, 50.0).background(if red.get() {
                    Color::from_rgb8(255, 0, 0)
                } else {
                    Color::from_rgb8(0, 0, 255)
                })
            })
            .on_click(move |_| red.update(|red| *red = !*red)),
        Empty::new().style(|s| s.size(60.0, 50.0)),
    ));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);
    harness.settle().unwrap();
    let id = harness.window_id();
    let click = move |h: &AutomationHandle| {
        block_on(h.input(
            id,
            SyntheticInput::Click {
                point: Point::new(30.0, 25.0),
                button: SyntheticButton::Primary,
                modifiers: Modifiers::empty(),
            },
        ))
        .expect("input");
        block_on(h.settle(id)).expect("settle");
    };
    harness.counts();

    drive(&mut harness, move |h| click(&h));
    let through_harness = harness.counts();
    assert!(through_harness.restyles > 0, "{through_harness:?}");

    let through_automation = drive(&mut harness, move |h| {
        click(&h);
        block_on(h.counts(id)).expect("counts")
    });
    assert!(red.get_untracked(), "the second click turned it back");
    assert_eq!(through_automation, through_harness);
}

/// A 100 by 50 area whose press swaps the child of a container beside it, and whose release
/// records whether the child shown at the press is still in the tree.
fn swap_on_press() -> (impl IntoView, Rc<Cell<Option<bool>>>) {
    let show_first = RwSignal::new(true);
    let first: Rc<Cell<Option<ViewId>>> = Rc::new(Cell::new(None));
    let old_alive_at_release = Rc::new(Cell::new(None));
    let container = Stack::new().children_from(move || show_first.get(), {
        let first = first.clone();
        move |show| {
            let view = Empty::new().style(|s| s.size(10.0, 10.0));
            if show {
                first.set(Some(view.view_id()));
            }
            vec![view.into_any()]
        }
    });
    let recorded = old_alive_at_release.clone();
    let area = Empty::new()
        .style(|s| s.size(100.0, 50.0))
        .on_event_cont(listener::PointerDown, move |_, _| show_first.set(false))
        .on_event_cont(listener::PointerUp, move |_, _| {
            recorded.set(first.get().map(|id| id.is_valid()));
        });
    (
        Stack::new().children((area, container)),
        old_alive_at_release,
    )
}

#[test]
#[serial]
fn the_release_of_an_automation_click_meets_what_its_press_took_away() {
    let root = TestRoot::new();
    let (view, old_alive_at_release) = swap_on_press();
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    harness.settle().unwrap();
    let id = harness.window_id();
    drive(&mut harness, move |h| {
        block_on(h.input(
            id,
            SyntheticInput::Click {
                point: Point::new(50.0, 25.0),
                button: SyntheticButton::Primary,
                modifiers: Modifiers::empty(),
            },
        ))
    })
    .expect("input");
    assert_eq!(
        old_alive_at_release.get(),
        Some(false),
        "the swapped-out child left the tree before the release"
    );
}

#[test]
#[serial]
fn a_press_and_a_release_as_two_inputs_run_the_update_pass_between() {
    let root = TestRoot::new();
    let (view, old_alive_at_release) = swap_on_press();
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 200.0);
    harness.settle().unwrap();
    let id = harness.window_id();
    let point = Point::new(50.0, 25.0);
    let button = SyntheticButton::Primary;
    drive(&mut harness, move |h| {
        block_on(h.input(
            id,
            SyntheticInput::PointerDown {
                point,
                button,
                modifiers: Modifiers::empty(),
            },
        ))
    })
    .expect("press");
    harness.settle().unwrap();
    drive(&mut harness, move |h| {
        block_on(h.input(
            id,
            SyntheticInput::PointerUp {
                point,
                button,
                modifiers: Modifiers::empty(),
            },
        ))
    })
    .expect("release");
    assert_eq!(
        old_alive_at_release.get(),
        Some(false),
        "the swapped-out child left the tree before the release"
    );
}
