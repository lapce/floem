//! Which views a key press reaches, and how many times: a shortcut goes along the focus path,
//! then to the other views listening for it; a typing key goes along the focus path only.

use std::cell::Cell;
use std::rc::Rc;

use floem::context::{EventCallbackConfig, Phases};
use floem::event::{Event, EventCx, EventPropagation, listener};
use floem::prelude::*;
use floem_test::prelude::*;
use serial_test::serial;
use ui_events::keyboard::{Code, Key, KeyState, Modifiers};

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

// Unchanged

#[test]
#[serial]
fn a_view_off_the_focus_path_gets_a_shortcut_the_path_left_unhandled_once() {
    let root = TestRoot::new();
    let target = focusable();
    let id = target.id();
    let (other, count) = continuing(Empty::new().style(|s| s.size(20.0, 20.0)));
    let mut harness = harness(root, Stack::new().children((target, other)));
    focus(&mut harness, id);

    ctrl_s(&mut harness);
    assert_eq!(count.get(), 1);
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
fn with_no_focus_each_listening_view_is_offered_a_shortcut_once() {
    let root = TestRoot::new();
    let (first, first_count) = continuing(Empty::new().style(|s| s.size(20.0, 20.0)));
    let (second, second_count) = continuing(Empty::new().style(|s| s.size(20.0, 20.0)));
    let mut harness = harness(root, Stack::new().children((first, second)));

    ctrl_s(&mut harness);
    assert_eq!(first_count.get(), 1, "first");
    assert_eq!(second_count.get(), 1, "second");
}

#[test]
#[serial]
fn with_no_focus_the_first_view_that_handles_a_shortcut_ends_the_offer() {
    let root = TestRoot::new();
    let (first, first_count) = listen(
        Empty::new().style(|s| s.size(20.0, 20.0)),
        EventCallbackConfig::default().phases,
        EventPropagation::Stop,
    );
    let (second, second_count) = continuing(Empty::new().style(|s| s.size(20.0, 20.0)));
    let mut harness = harness(root, Stack::new().children((first, second)));

    ctrl_s(&mut harness);
    assert_eq!(first_count.get(), 1, "first, which handles it");
    assert_eq!(second_count.get(), 0, "second");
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

// Changed: an ancestor is not the key's target

#[test]
#[serial]
fn an_ancestors_target_only_listener_gets_no_shortcut_while_one_off_the_path_gets_it_once() {
    let root = TestRoot::new();
    let target = focusable();
    let id = target.id();
    let (parent, ancestor_count) = listen(
        Stack::new().children(target),
        Phases::TARGET,
        EventPropagation::Continue,
    );
    let (other, other_count) = listen(
        Empty::new().style(|s| s.size(20.0, 20.0)),
        Phases::TARGET,
        EventPropagation::Continue,
    );
    let mut harness = harness(root, Stack::new().children((parent, other)));
    focus(&mut harness, id);

    ctrl_s(&mut harness);
    assert_eq!(
        ancestor_count.get(),
        0,
        "the ancestor's target-only listener"
    );
    assert_eq!(
        other_count.get(),
        1,
        "the target-only listener off the path"
    );
}
