//! `RcTrigger::on_unobserved` runs after the trigger loses its last subscriber, once no run,
//! batch or disposal is in progress and the effects they queued have run, and only if nothing
//! tracks the trigger by then.

use std::cell::Cell;
use std::rc::Rc;

use floem_reactive::{
    Effect, Memo, RcTrigger, RwSignal, Scope, SignalGet, SignalTrack, SignalTracker, SignalUpdate,
    UpdaterEffect,
};

/// A trigger, and how many times its `on_unobserved` callback has run.
fn watched() -> (RcTrigger, Rc<Cell<u32>>) {
    let t = RcTrigger::new();
    let calls = Rc::new(Cell::new(0));
    let c = calls.clone();
    t.on_unobserved(move || c.set(c.get() + 1));
    (t, calls)
}

#[test]
fn runs_once_after_an_effect_reruns_without_reading_it() {
    let (t, calls) = watched();
    let view = t.trigger();
    let on = RwSignal::new(true);
    Effect::new(move |_| {
        if on.get() {
            view.track();
        }
    });
    assert_eq!(calls.get(), 0, "tracked");
    on.set(false);
    assert_eq!(calls.get(), 1, "the rerun did not read it");
    on.set(false);
    assert_eq!(calls.get(), 1, "once per loss");
    on.set(true);
    on.set(false);
    assert_eq!(calls.get(), 2, "a second loss");
}

#[test]
fn runs_after_its_effect_or_the_effects_scope_is_disposed() {
    let (t, calls) = watched();
    let view = t.trigger();
    let scope = Scope::new();
    scope.enter(|| Effect::new(move |_| view.track()));
    scope.dispose();
    assert_eq!(calls.get(), 1, "the scope's disposal");

    let outer = RwSignal::new(0);
    Effect::new(move |_| {
        outer.track();
        Effect::new(move |_| view.track());
    });
    assert_eq!(calls.get(), 1, "a child effect tracks it");
    outer.set(1);
    assert_eq!(
        calls.get(),
        1,
        "the rerun disposes the child and makes a new one that tracks it"
    );
}

#[test]
fn runs_after_a_memo_an_updater_and_a_tracker_stop_reading_it() {
    let on = RwSignal::new(true);

    let (t, memo_calls) = watched();
    let view = t.trigger();
    let memo = Memo::new(move |_| {
        if on.get() {
            view.track();
        }
        on.get()
    });

    let (u, updater_calls) = watched();
    let view = u.trigger();
    UpdaterEffect::new(
        move || {
            if on.get() {
                view.track();
            }
            memo.get()
        },
        |_| {},
    );

    let (k, tracker_calls) = watched();
    let view = k.trigger();
    let tracker = SignalTracker::new(|| {});
    tracker.track(move || {
        on.track();
        view.track();
    });

    on.set(false);
    assert_eq!(memo_calls.get(), 1, "the memo");
    assert_eq!(updater_calls.get(), 1, "the updater");
    tracker.track(|| on.track());
    assert_eq!(tracker_calls.get(), 1, "the tracker");
}

#[test]
fn waits_for_the_batch_or_run_in_progress_and_the_effects_it_queued() {
    let (t, calls) = watched();
    let view = t.trigger();
    let on = RwSignal::new(true);
    Effect::new(move |_| {
        if on.get() {
            view.track();
        }
    });
    Effect::batch(|| {
        on.set(false);
        assert_eq!(calls.get(), 0, "inside the batch");
    });
    assert_eq!(calls.get(), 1, "after the batch");

    on.set(true);
    let seen_in_run = Rc::new(Cell::new(None));
    let seen = seen_in_run.clone();
    let go = RwSignal::new(false);
    let c = calls.clone();
    Effect::new(move |_| {
        if go.get() {
            on.set(false);
            seen.set(Some(c.get()));
        }
    });
    go.set(true);
    assert_eq!(seen_in_run.get(), Some(1), "not during the run that wrote");
    assert_eq!(calls.get(), 2, "after it and the rerun it queued");
}

#[test]
fn waits_for_the_disposal_in_progress() {
    struct Probe(Rc<Cell<u32>>, Rc<Cell<Option<u32>>>);
    impl Drop for Probe {
        fn drop(&mut self) {
            self.1.set(Some(self.0.get()));
        }
    }
    let (t, calls) = watched();
    let view = t.trigger();
    let at_drop = Rc::new(Cell::new(None));
    let probe = Probe(calls.clone(), at_drop.clone());
    let scope = Scope::new();
    scope.enter(|| {
        Effect::new(move |_| {
            let _ = &probe;
            view.track();
        })
    });
    scope.dispose();
    assert_eq!(
        at_drop.get(),
        Some(0),
        "not while the effect is being disposed"
    );
    assert_eq!(calls.get(), 1);
}

#[test]
fn does_not_run_if_the_trigger_is_tracked_again_by_then() {
    let (t, calls) = watched();
    let view = t.trigger();
    let poke = RwSignal::new(0);
    Effect::new(move |_| {
        poke.track();
        view.track();
    });
    poke.set(1);
    assert_eq!(calls.get(), 0, "a rerun that reads it again");

    let first = RwSignal::new(true);
    Effect::new(move |_| {
        if first.get() {
            view.track();
        }
    });
    Effect::new(move |_| {
        if !first.get() {
            view.track();
        }
    });
    Effect::batch(|| {
        poke.set(2);
        first.set(false);
    });
    assert_eq!(
        calls.get(),
        0,
        "another effect took it over in the same flush"
    );
}

#[test]
fn can_read_and_write_signals() {
    let t = RcTrigger::new();
    let view = t.trigger();
    let (source, sink) = (RwSignal::new(5), RwSignal::new(0));
    t.on_unobserved(move || sink.set(source.get() + 1));
    let sink_runs = Rc::new(Cell::new(0));
    let r = sink_runs.clone();
    Effect::new(move |_| {
        sink.track();
        r.set(r.get() + 1);
    });
    let on = RwSignal::new(true);
    Effect::new(move |_| {
        if on.get() {
            view.track();
        }
    });
    on.set(false);
    assert_eq!(sink.get(), 6);
    assert_eq!(sink_runs.get(), 2, "the write reran its reader");
}

#[test]
fn dropping_the_trigger_drops_the_callback() {
    struct Flag(Rc<Cell<bool>>);
    impl Drop for Flag {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    let dropped = Rc::new(Cell::new(false));
    let flag = Flag(dropped.clone());
    let t = RcTrigger::new();
    t.on_unobserved(move || {
        let _ = &flag;
    });
    assert!(!dropped.get());
    drop(t);
    assert!(dropped.get());
}

#[test]
fn two_losses_in_one_batch_run_it_once() {
    let (t, calls) = watched();
    let view = t.trigger();
    let first = Scope::new();
    first.enter(|| Effect::new(move |_| view.track()));
    Effect::batch(|| {
        first.dispose();
        let second = Scope::new();
        second.enter(|| Effect::new(move |_| view.track()));
        second.dispose();
        assert_eq!(calls.get(), 0, "inside the batch");
    });
    assert_eq!(calls.get(), 1, "after the batch");
}
