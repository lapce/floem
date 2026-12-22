//! What a view asks of the app while it is built, before its harness is made.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use floem::action::{TimerToken, exec_after, exec_after_animation_frame};
use floem::headless::{HeadlessHarness, TestRoot};
use floem::prelude::*;
use floem::views::{Empty, text_editor::TextEditor};

const MS: Duration = Duration::from_millis(1);

fn counter() -> (Rc<Cell<usize>>, impl Fn(TimerToken) + Clone + 'static) {
    let count = Rc::new(Cell::new(0));
    let counted = count.clone();
    (count, move |_| counted.set(counted.get() + 1))
}

/// A view built under a root of its own, with no harness yet.
struct Built(TestRoot, Empty);

impl Built {
    fn new() -> Self {
        Built(TestRoot::new(), Empty::new())
    }

    fn harness(self) -> HeadlessHarness {
        HeadlessHarness::new_with_size(self.0, self.1, 300.0, 200.0)
    }
}

#[test]
fn a_timer_started_while_the_view_is_built_fires_when_the_clock_reaches_it() {
    let view = Built::new();
    let (fired, fire) = counter();
    exec_after(500 * MS, fire);
    let mut harness = view.harness();
    harness.settle().unwrap();
    harness.advance_clock(499 * MS);
    harness.settle().unwrap();
    assert_eq!(fired.get(), 0, "before it is due");
    harness.advance_clock(MS);
    harness.settle().unwrap();
    assert_eq!(fired.get(), 1);
}

#[test]
fn a_text_editor_settles() {
    let root = TestRoot::new();
    let editor = TextEditor::new("hello\nworld").style(|s| s.size(200.0, 100.0));
    let mut harness = HeadlessHarness::new_with_size(root, editor, 300.0, 200.0);
    harness.settle().unwrap();
}

#[test]
fn a_timer_cancelled_while_the_view_is_built_does_not_fire() {
    let view = Built::new();
    let (fired, fire) = counter();
    let timer = exec_after(5 * MS, fire.clone());
    exec_after(5 * MS, fire);
    timer.cancel();
    let mut harness = view.harness();
    harness.advance_clock(5 * MS);
    harness.settle().unwrap();
    assert_eq!(fired.get(), 1, "only the one not cancelled");
}

// A headless window renders nothing, so no frame comes whenever it is asked for.
#[test]
fn an_animation_frame_asked_for_while_the_view_is_built_leaves_nothing_waiting() {
    let view = Built::new();
    exec_after_animation_frame(|_| {});
    let mut harness = view.harness();
    harness.settle().unwrap();
}

#[test]
fn a_window_opened_while_the_view_is_built_opens() {
    let view = Built::new();
    let built = Rc::new(Cell::new(false));
    let building = built.clone();
    floem::window::new_window(
        move |_| {
            building.set(true);
            Empty::new()
        },
        None,
    );
    let mut harness = view.harness();
    harness.settle().unwrap();
    assert!(built.get());
}

#[test]
fn a_timer_counts_from_when_its_harness_is_made() {
    let mut first = Built::new().harness();
    let view = Built::new();
    let (fired, fire) = counter();
    exec_after(500 * MS, fire);
    first.advance_clock(400 * MS);
    first.settle().unwrap();
    let mut second = view.harness();
    second.advance_clock(499 * MS);
    second.settle().unwrap();
    assert_eq!(fired.get(), 0, "499 ms after its harness was made");
    second.advance_clock(MS);
    second.settle().unwrap();
    assert_eq!(fired.get(), 1);
}

#[test]
fn a_view_built_with_no_harness_leaves_nothing_to_the_next_test() {
    for harness_alive in [false, true] {
        let mut other = harness_alive.then(|| Built::new().harness());
        let (fired, fire) = counter();
        let opened = Rc::new(Cell::new(false));
        if !harness_alive {
            exec_after(Duration::ZERO, fire.clone());
        }
        {
            let _root = TestRoot::new();
            exec_after(Duration::ZERO, fire.clone());
            exec_after_animation_frame(fire);
            let opening = opened.clone();
            floem::window::new_window(
                move |_| {
                    opening.set(true);
                    Empty::new()
                },
                None,
            );
            let _view = TextEditor::new("left behind");
        }

        let mut next = Built::new().harness();
        next.settle().unwrap();
        next.advance_clock(1000 * MS);
        next.settle().unwrap();
        if let Some(other) = &mut other {
            other.settle().unwrap();
        }
        assert_eq!(fired.get(), 0, "another harness alive: {harness_alive}");
        assert!(!opened.get(), "another harness alive: {harness_alive}");
    }
}

#[test]
fn a_harness_keeps_its_timer_when_another_view_is_built_beside_it() {
    let mut first = Built::new().harness();
    let (fired, fire) = counter();
    exec_after(MS, fire);
    let _beside = Built::new();
    exec_after(MS, |_| panic!("no harness is made for this one"));
    first.advance_clock(MS);
    first.settle().unwrap();
    assert_eq!(fired.get(), 1);
}

#[test]
fn two_views_built_before_either_harness_each_keep_their_requests() {
    let (fired, fire) = counter();
    let first = Built::new();
    exec_after(MS, fire);
    std::thread::sleep(20 * MS);
    let (fired_second, fire) = counter();
    let second = Built::new();
    exec_after(MS, fire);

    let mut first = first.harness();
    first.advance_clock(MS);
    first.settle().unwrap();
    assert_eq!((fired.get(), fired_second.get()), (1, 0));

    let mut second = second.harness();
    second.settle().unwrap();
    assert_eq!(fired_second.get(), 0, "counted from its own harness");
    second.advance_clock(MS);
    second.settle().unwrap();
    assert_eq!((fired.get(), fired_second.get()), (1, 1));
}
