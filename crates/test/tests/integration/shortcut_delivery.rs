//! Which views a key press reaches, and how many times: those on the way to the view with the
//! focus, and with none the app's view. A shortcut goes no other way than a letter.

use std::cell::Cell;
use std::rc::Rc;

use floem::event::{Event, EventCx, EventPropagation, listener};
use floem::event::{EventCallbackConfig, Phases};
use floem::prelude::*;
use floem_test::prelude::*;
use serial_test::serial;
use ui_events::keyboard::{Code, Key, KeyState, Modifiers, NamedKey};

/// Counts the KeyDown events a listener with `phases` on `view` gets, continuing or stopping.
fn listen<V: IntoView + 'static>(
    view: V,
    phases: Phases,
    propagation: EventPropagation,
) -> (impl IntoView, Rc<Cell<u32>>) {
    let count = Rc::new(Cell::new(0));
    let counted = count.clone();
    let stop = matches!(propagation, EventPropagation::Stop);
    let view = view.on_event_with_config(
        listener::KeyDown,
        EventCallbackConfig { phases },
        move |_, _| {
            counted.set(counted.get() + 1);
            if stop {
                EventPropagation::Stop
            } else {
                EventPropagation::Continue
            }
        },
    );
    (view, count)
}

fn continuing<V: IntoView + 'static>(view: V) -> (impl IntoView, Rc<Cell<u32>>) {
    listen(
        view,
        EventCallbackConfig::default().phases,
        EventPropagation::Continue,
    )
}

fn focusable() -> Empty {
    Empty::new().style(|s| s.size(20.0, 20.0).focusable())
}

/// Focuses `id` and checks that it took.
fn focus(harness: &mut HeadlessHarness, id: ViewId) {
    id.request_focus();
    harness.rebuild();
    assert!(harness.is_focused(id), "the view takes focus");
}

fn ctrl_s(harness: &mut HeadlessHarness) {
    harness.key_press(Key::Character("s".into()), Code::KeyS, Modifiers::CONTROL);
}

fn harness(root: TestRoot, view: impl IntoView + 'static) -> HeadlessHarness {
    HeadlessHarness::new_with_size(root, view, 200.0, 200.0)
}

// Each view on the focus path sees a shortcut once

#[test]
#[serial]
fn a_focused_views_continuing_listener_gets_a_shortcut_once() {
    let root = TestRoot::new();
    let target = focusable();
    let id = target.id();
    let (target, count) = continuing(target);
    let mut harness = harness(root, Stack::new().children((target,)));
    focus(&mut harness, id);

    ctrl_s(&mut harness);
    assert_eq!(count.get(), 1);
}

#[test]
#[serial]
fn an_ancestors_continuing_listener_gets_a_shortcut_once() {
    let root = TestRoot::new();
    let target = focusable();
    let id = target.id();
    let (parent, count) = continuing(Stack::new().children(target));
    let mut harness = harness(root, Stack::new().children((parent,)));
    focus(&mut harness, id);

    ctrl_s(&mut harness);
    assert_eq!(count.get(), 1);
}

/// A focusable view that counts the KeyDown events its `View::event` sees.
struct KeyCounter {
    id: ViewId,
    seen: Rc<Cell<u32>>,
}

impl View for KeyCounter {
    fn id(&self) -> ViewId {
        self.id
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        if let Event::Key(key) = &cx.event
            && key.state == KeyState::Down
        {
            self.seen.set(self.seen.get() + 1);
        }
        EventPropagation::Continue
    }
}

#[test]
#[serial]
fn a_focused_custom_view_sees_a_shortcut_once_in_its_event_and_once_in_its_listener() {
    let root = TestRoot::new();
    let seen = Rc::new(Cell::new(0));
    let counter = KeyCounter {
        id: ViewId::new(),
        seen: seen.clone(),
    }
    .style(|s| s.size(20.0, 20.0).focusable());
    let id = counter.id();
    let (counter, heard) = continuing(counter);
    let mut harness = harness(root, Stack::new().children((counter,)));
    focus(&mut harness, id);

    ctrl_s(&mut harness);
    assert_eq!(seen.get(), 1, "View::event");
    assert_eq!(heard.get(), 1, "the listener");
}

// No other view does

const SHORTCUTS: [(NamedKey, Code); 5] = [
    (NamedKey::Delete, Code::Delete),
    (NamedKey::Escape, Code::Escape),
    (NamedKey::F2, Code::F2),
    (NamedKey::Tab, Code::Tab),
    (NamedKey::PageDown, Code::PageDown),
];

/// Presses keys that write nothing, and tells how many.
fn press_shortcuts(harness: &mut HeadlessHarness) -> u32 {
    for (key, code) in SHORTCUTS {
        harness.key_press(Key::Named(key), code, Modifiers::empty());
    }
    let with_modifiers = [Modifiers::CONTROL, Modifiers::ALT, Modifiers::META];
    for modifiers in with_modifiers {
        harness.key_press(Key::Character("d".into()), Code::KeyD, modifiers);
    }
    (SHORTCUTS.len() + with_modifiers.len()) as u32
}

#[test]
#[serial]
fn a_view_off_the_focus_path_gets_no_shortcut() {
    let root = TestRoot::new();
    let button = Button::new().children("Button");
    let id = button.id();
    // Tab stays here.
    let button = button.on_event_cont(listener::KeyDown, |cx, _| cx.prevent_default());
    let (other, count) = continuing(focusable());
    let (around, around_count) = continuing(Stack::new().children(button));
    let mut harness = harness(root, Stack::new().children((around, other)));
    focus(&mut harness, id);

    let pressed = press_shortcuts(&mut harness);
    assert_eq!(around_count.get(), pressed, "the view around the focus");
    assert_eq!(count.get(), 0, "the view off the path");
}

#[test]
#[serial]
fn delete_in_one_list_takes_nothing_from_another() {
    let root = TestRoot::new();
    let left = [2, 2].map(|rows| Rc::new(Cell::new(rows)));
    let list = |rows: &Rc<Cell<i32>>| {
        let rows = rows.clone();
        let view = focusable();
        let id = view.id();
        let view = view.on_event(listener::KeyDown, move |_, key| {
            if key.key != Key::Named(NamedKey::Delete) || rows.get() == 0 {
                return EventPropagation::Continue;
            }
            rows.set(rows.get() - 1);
            EventPropagation::Stop
        });
        (view, id)
    };
    let ((first, _), (second, id)) = (list(&left[0]), list(&left[1]));
    let mut harness = harness(root, Stack::new().children((first, second)));
    focus(&mut harness, id);

    for _ in 0..3 {
        harness.key_press(
            Key::Named(NamedKey::Delete),
            Code::Delete,
            Modifiers::empty(),
        );
    }
    assert_eq!(left.map(|rows| rows.get()), [2, 0]);
}

#[test]
#[serial]
fn a_shortcut_stopped_on_the_focus_path_reaches_no_view_off_it() {
    let root = TestRoot::new();
    let target = focusable();
    let id = target.id();
    let (target, stopped) = listen(
        target,
        EventCallbackConfig::default().phases,
        EventPropagation::Stop,
    );
    let (other, count) = continuing(Empty::new().style(|s| s.size(20.0, 20.0)));
    let mut harness = harness(root, Stack::new().children((target, other)));
    focus(&mut harness, id);

    ctrl_s(&mut harness);
    assert_eq!(stopped.get(), 1, "the focused view handles it");
    assert_eq!(count.get(), 0, "the view off the path");
}

#[test]
#[serial]
fn with_no_focus_the_apps_view_alone_gets_each_shortcut_once() {
    let root = TestRoot::new();
    let (inner, inner_count) = continuing(Empty::new().style(|s| s.size(20.0, 20.0)));
    let app = Stack::new()
        .children(inner)
        .on_event_cont(listener::KeyDown, |cx, _| cx.prevent_default());
    let (app, count) = continuing(app);
    let mut harness = harness(root, app);

    let pressed = press_shortcuts(&mut harness);
    assert_eq!(count.get(), pressed, "the app's view");
    assert_eq!(inner_count.get(), 0, "a view in it");
}

#[test]
#[serial]
fn a_typing_key_reaches_the_focus_path_once_and_no_view_off_it() {
    let root = TestRoot::new();
    let target = focusable();
    let id = target.id();
    let (target, focused_count) = continuing(target);
    let (other, other_count) = continuing(Empty::new().style(|s| s.size(20.0, 20.0)));
    let mut harness = harness(root, Stack::new().children((target, other)));
    focus(&mut harness, id);

    harness.key_press(Key::Character("s".into()), Code::KeyS, Modifiers::empty());
    assert_eq!(focused_count.get(), 1, "the focused view");
    assert_eq!(other_count.get(), 0, "the view off the path");
}

#[test]
#[serial]
fn an_ancestors_capture_only_listener_gets_a_shortcut_once() {
    let root = TestRoot::new();
    let target = focusable();
    let id = target.id();
    let (parent, count) = listen(
        Stack::new().children(target),
        Phases::CAPTURE,
        EventPropagation::Continue,
    );
    let mut harness = harness(root, Stack::new().children((parent,)));
    focus(&mut harness, id);

    ctrl_s(&mut harness);
    assert_eq!(count.get(), 1);
}

// An ancestor is not the key's target

#[test]
#[serial]
fn an_ancestors_target_only_listener_gets_no_shortcut() {
    let root = TestRoot::new();
    let target = focusable();
    let id = target.id();
    let (parent, ancestor_count) = listen(
        Stack::new().children(target),
        Phases::TARGET,
        EventPropagation::Continue,
    );
    let mut harness = harness(root, Stack::new().children((parent,)));
    focus(&mut harness, id);

    ctrl_s(&mut harness);
    assert_eq!(
        ancestor_count.get(),
        0,
        "the ancestor's target-only listener"
    );
}
