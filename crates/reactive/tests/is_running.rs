//! `Runtime::is_running` is true while an effect, memo, updater or tracker runs on this thread,
//! inside `untrack` too, and false outside any run, in a batch or between the runs of a flush.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use floem_reactive::{
    Effect, Memo, Runtime, RwSignal, SignalGet, SignalTrack, SignalTracker, SignalUpdate,
    UpdaterEffect,
};

/// What `is_running` returned each time `seen` was called.
fn recorder() -> (Rc<RefCell<Vec<bool>>>, impl Fn() + Clone) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = {
        let seen = seen.clone();
        move || seen.borrow_mut().push(Runtime::is_running())
    };
    (seen, record)
}

#[test]
fn false_at_top_level_and_in_a_batch() {
    assert!(!Runtime::is_running());
    assert!(!Effect::batch(Runtime::is_running));
}

#[test]
fn true_in_an_effect_run_and_inside_untrack_in_one() {
    let (seen, record) = recorder();
    let s = RwSignal::new(0);
    Effect::new(move |_| {
        s.track();
        record();
        Effect::untrack(&record);
    });
    s.set(1);
    assert_eq!(*seen.borrow(), [true, true, true, true]);
}

#[test]
fn true_in_a_memo_an_updater_and_a_tracker_run() {
    let (seen, record) = recorder();
    let s = RwSignal::new(0);
    let r = record.clone();
    let memo = Memo::new(move |_| {
        r();
        s.get()
    });
    let (r, r2) = (record.clone(), record.clone());
    UpdaterEffect::new(
        move || {
            r();
            memo.get()
        },
        move |_| r2(),
    );
    let r = record.clone();
    let tracker = SignalTracker::new(move || r());
    let r = record.clone();
    tracker.track(move || {
        r();
        s.track();
    });
    seen.borrow_mut().clear();
    s.set(1);
    let seen = seen.borrow();
    assert!(!seen.is_empty(), "the write reran something");
    assert!(seen.iter().all(|&running| running), "{seen:?}");
}

#[test]
fn false_between_the_runs_of_a_flush() {
    struct Probe(Rc<Cell<Option<bool>>>);
    impl Drop for Probe {
        fn drop(&mut self) {
            if self.0.get().is_none() {
                self.0.set(Some(Runtime::is_running()));
            }
        }
    }
    let at_drop = Rc::new(Cell::new(None));
    let s = RwSignal::new(0);
    let a = at_drop.clone();
    Effect::new(move |_| {
        s.track();
        RwSignal::new(Probe(a.clone()));
    });
    s.set(1);
    assert_eq!(
        at_drop.get(),
        Some(false),
        "the last run's signal is disposed before the rerun starts"
    );
}
