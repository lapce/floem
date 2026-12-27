//! A press moves the focus once it has been told, unless its default was prevented.

use std::cell::RefCell;
use std::rc::Rc;

use floem::event::{EventCallbackConfig, EventPropagation, Phases, listener};
use floem::kurbo::Size;
use floem::prelude::*;
use floem::ui_events::keyboard::{Code, Key, Modifiers};
use floem_test::prelude::*;

type Log = Rc<RefCell<Vec<&'static str>>>;

struct Scene {
    harness: HeadlessHarness,
    text: RwSignal<String>,
    input: ViewId,
    other: ViewId,
    log: Log,
}

/// A text input that has the focus over `other`, which can have it too, of 100 by 50 each.
fn scene<V: IntoView + 'static>(make: impl FnOnce(Empty, ViewId) -> V) -> Scene {
    let log = Log::default();
    let note = |line: &'static str| {
        let log = log.clone();
        move || log.borrow_mut().push(line)
    };
    let mut made = None;
    let mut harness = HeadlessHarness::open(
        |_| {
            let text = RwSignal::new(String::new());
            let (lost, gained) = (note("input lost"), note("other gained"));
            let input = TextInput::new_rw(text)
                .on_event_cont(listener::FocusLost, move |_, _| lost())
                .style(|s| s.size(100.0, 50.0));
            let other = Empty::new();
            let ids = (input.view_id(), other.view_id());
            made = Some((text, ids));
            let other = make(other, ids.0);
            let other = Stack::new()
                .children(other)
                .on_event_cont(listener::FocusGained, move |_, _| gained());
            Stack::vertical().children((input, other))
        },
        Size::new(200.0, 200.0),
    );
    let (text, (input, other)) = made.unwrap();
    harness.settle().unwrap();
    input.request_focus();
    harness.settle().unwrap();
    log.take();
    Scene {
        harness,
        text,
        input,
        other,
        log,
    }
}

fn type_a(harness: &mut HeadlessHarness) {
    harness.key_press(Key::Character("a".into()), Code::KeyA, Modifiers::empty());
}

#[track_caller]
fn the_input_keeps_the_focus(mut scene: Scene) {
    scene.harness.pointer_down(50.0, 75.0);
    assert!(scene.harness.is_focused(scene.input), "while it is held");
    scene.harness.pointer_up(50.0, 75.0);
    assert!(scene.harness.is_focused(scene.input), "after the release");
    assert_eq!(scene.log.take(), [""; 0]);
    type_a(&mut scene.harness);
    assert_eq!(scene.text.get_untracked(), "a");
}

#[test]
fn a_press_prevented_by_the_view_under_it_leaves_the_focus() {
    the_input_keeps_the_focus(scene(|other, _| {
        other
            .on_event_cont(listener::PointerDown, |cx, _| cx.prevent_default())
            .style(|s| s.size(100.0, 50.0).focusable())
    }));
}

#[test]
fn a_press_prevented_on_its_way_leaves_the_focus() {
    for phases in [Phases::CAPTURE, Phases::BUBBLE] {
        the_input_keeps_the_focus(scene(|other, _| {
            let config = EventCallbackConfig { phases };
            Stack::new()
                .children(other.style(|s| s.size(100.0, 50.0).focusable()))
                .on_event_with_config(listener::PointerDown, config, |cx, _| {
                    cx.prevent_default();
                    EventPropagation::Continue
                })
        }));
    }
}

#[test]
fn a_press_is_told_before_the_focus_moves() {
    let seen = Rc::new(RefCell::new(None));
    let press = seen.clone();
    let mut scene = scene(|other, _| {
        other
            .on_event_stop(listener::PointerDown, move |cx, _| {
                *press.borrow_mut() = cx.window_state.focused_view();
            })
            .style(|s| s.size(100.0, 50.0).focusable())
    });
    scene.harness.pointer_down(50.0, 75.0);
    assert_eq!(*seen.borrow(), Some(scene.input), "in the press");
    assert!(scene.harness.is_focused(scene.other), "after it");
    assert_eq!(scene.log.take(), ["input lost", "other gained"]);
}

#[test]
fn a_press_that_gives_the_focus_elsewhere_has_the_last_word() {
    for prevents in [false, true] {
        let mut scene = scene(|other, input| {
            other
                .on_event_cont(listener::PointerDown, move |cx, _| {
                    if prevents {
                        cx.prevent_default();
                    }
                    input.request_focus();
                })
                .style(|s| s.size(100.0, 50.0).focusable())
        });
        scene.harness.pointer_down(50.0, 75.0);
        assert!(scene.harness.is_focused(scene.input), "{prevents}");
    }
}

/// What two listeners on the pressed view do is one: either can prevent the default.
#[test]
fn a_press_prevented_by_one_of_two_listeners_leaves_the_focus() {
    for first in [true, false] {
        the_input_keeps_the_focus(scene(|other, _| {
            let listen = move |view: Empty, prevents: bool| {
                view.on_event_cont(listener::PointerDown, move |cx, _| {
                    if prevents {
                        cx.prevent_default();
                    }
                })
            };
            listen(listen(other, first), !first).style(|s| s.size(100.0, 50.0).focusable())
        }));
    }
}

#[test]
fn a_press_that_is_only_stopped_moves_the_focus() {
    let mut scene = scene(|other, _| {
        let other = other.style(|s| s.size(100.0, 50.0).focusable());
        Stack::new().children(other).on_event_with_config(
            listener::PointerDown,
            EventCallbackConfig {
                phases: Phases::CAPTURE,
            },
            |_, _| EventPropagation::Stop,
        )
    });
    scene.harness.pointer_down(50.0, 75.0);
    assert!(scene.harness.is_focused(scene.other));
}

#[test]
fn a_view_that_a_press_takes_away_leaves_the_focus_to_the_one_around_it() {
    for gone in ["removed", "hidden"] {
        let mut around = None;
        let mut scene = scene(|other, _| {
            let is_gone = RwSignal::new(false);
            let other = other
                .on_event_cont(listener::PointerDown, move |_, _| is_gone.set(true))
                .style(move |s| {
                    let s = s.size(100.0, 50.0).focusable();
                    s.apply_if(gone == "hidden" && is_gone.get(), |s| s.hide())
                });
            let other = RefCell::new(Some(other));
            let inside = Stack::new().children_from(
                move || gone == "removed" && is_gone.get(),
                move |_| match other.take() {
                    Some(other) => other.into_any(),
                    None => Empty::new().into_any(),
                },
            );
            let outer = Stack::new()
                .children(inside)
                .style(|s| s.size(100.0, 50.0).focusable());
            around = Some(outer.view_id());
            outer
        });
        scene.harness.pointer_down(50.0, 75.0);
        assert!(scene.harness.is_focused(around.unwrap()), "{gone}");
        assert!(!scene.harness.is_focused(scene.other), "{gone}");
    }
}

/// Two presses that come together, with no update between them.
#[test]
fn a_second_press_meets_the_focus_that_the_first_one_moved() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let press = seen.clone();
    let mut scene = scene(|other, _| {
        other
            .on_event_cont(listener::PointerDown, move |cx, _| {
                press.borrow_mut().push(cx.window_state.focused_view());
            })
            .style(|s| s.size(100.0, 50.0).focusable())
    });
    scene.harness.queue_events(true);
    for _ in 0..2 {
        scene.harness.pointer_down(50.0, 75.0);
        scene.harness.pointer_up(50.0, 75.0);
    }
    assert_eq!(*seen.borrow(), [Some(scene.input), Some(scene.other)]);
}

#[test]
fn a_text_input_takes_the_letter_typed_while_it_is_pressed() {
    let mut scene = scene(|other, _| other.style(|s| s.size(100.0, 50.0).focusable()));
    scene.harness.click(50.0, 75.0);
    assert!(scene.harness.is_focused(scene.other));
    scene.harness.pointer_down(50.0, 25.0);
    type_a(&mut scene.harness);
    assert_eq!(scene.text.get_untracked(), "a");
}
