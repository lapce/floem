//! A run of an effect, updater or tracker that starts inside another run leaves the outer run
//! tracking: its later reads subscribe it, as its reads before the nested run did.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use floem_reactive::{
    Effect, Memo, Runtime, RwSignal, Scope, SignalGet, SignalTracker, SignalUpdate, UpdaterEffect,
};

/// A counter of runs, and a closure that bumps it.
fn runs() -> (Rc<Cell<u32>>, impl Fn() + Clone) {
    let count = Rc::new(Cell::new(0));
    let bump = {
        let count = count.clone();
        move || count.set(count.get() + 1)
    };
    (count, bump)
}

#[test]
fn an_effect_that_creates_an_effect_tracks_what_it_reads_after() {
    let read_after = RwSignal::new(0);
    let (count, bump) = runs();
    Effect::new(move |_| {
        bump();
        Effect::new(|_| {});
        read_after.get();
    });
    assert_eq!(count.get(), 1);

    read_after.set(1);
    assert_eq!(
        count.get(),
        2,
        "the read after the nested effect subscribed the outer effect"
    );

    read_after.set(2);
    assert_eq!(
        count.get(),
        3,
        "and still does after the outer effect's rerun"
    );
}

#[test]
fn an_updater_that_creates_an_effect_tracks_what_it_reads_after() {
    let read_after = RwSignal::new(0);
    let changes = Rc::new(Cell::new(Vec::new()));
    let seen = changes.clone();
    let initial = UpdaterEffect::new(
        move || {
            Effect::new(|_| {});
            read_after.get()
        },
        move |value| {
            let mut all = seen.take();
            all.push(value);
            seen.set(all);
        },
    );
    assert_eq!(initial, 0);

    read_after.set(5);
    assert_eq!(
        changes.take(),
        vec![5],
        "the updater's read after the nested effect is tracked"
    );
}

#[test]
fn an_effect_that_writes_a_signal_another_effect_reads_tracks_what_it_reads_after() {
    let written = RwSignal::new(0);
    let read_after = RwSignal::new(0);
    Effect::new(move |_| {
        written.get();
    });
    let (count, bump) = runs();
    Effect::new(move |_| {
        bump();
        written.update(|n| *n += 1);
        read_after.get();
    });
    assert_eq!(count.get(), 1);

    read_after.set(1);
    assert_eq!(
        count.get(),
        2,
        "the read after the write that ran the other effect subscribed the writer"
    );
}

#[test]
fn a_tracker_whose_closure_creates_an_effect_tracks_what_it_reads_after() {
    let read_after = RwSignal::new(0);
    let (count, bump) = runs();
    let tracker = SignalTracker::new(bump);
    tracker.track(move || {
        Effect::new(|_| {});
        read_after.get();
    });
    assert_eq!(count.get(), 0);

    read_after.set(1);
    assert_eq!(
        count.get(),
        1,
        "the tracker's read after the nested effect is tracked"
    );
}

#[test]
fn an_effect_that_runs_a_tracker_tracks_what_it_reads_after() {
    let read_after = RwSignal::new(0);
    let (count, bump) = runs();
    let tracker = SignalTracker::new(|| {});
    Effect::new(move |_| {
        bump();
        tracker.track(|| {});
        read_after.get();
    });

    read_after.set(1);
    assert_eq!(
        count.get(),
        2,
        "the effect's read after the tracker's run is tracked"
    );
}

#[test]
fn after_a_caught_panic_in_a_tracker_run_the_outer_effect_tracks_what_it_reads_after() {
    let read_after = RwSignal::new(0);
    let (count, bump) = runs();
    let tracker = SignalTracker::new(|| {});
    Effect::new(move |_| {
        bump();
        let caught = catch_unwind(AssertUnwindSafe(|| {
            tracker.track(|| panic!("the tracked closure fails"));
        }));
        assert!(caught.is_err());
        read_after.get();
    });

    read_after.set(1);
    assert_eq!(
        count.get(),
        2,
        "the effect's read after the tracker's panic is tracked"
    );
}

#[test]
fn after_a_caught_panic_in_a_new_memos_computation_the_outer_effect_tracks_what_it_reads_after() {
    let read_after = RwSignal::new(0);
    let (count, bump) = runs();
    Effect::new(move |_| {
        bump();
        let caught = catch_unwind(AssertUnwindSafe(|| {
            Memo::new(|_: Option<&u32>| -> u32 { panic!("the memo's computation fails") });
        }));
        assert!(caught.is_err());
        read_after.get();
    });

    read_after.set(1);
    assert_eq!(
        count.get(),
        2,
        "the effect's read after the memo's panic is tracked"
    );
}

#[test]
fn after_a_caught_panic_in_a_memos_recomputation_the_outer_effect_tracks_what_it_reads_after() {
    let fail = RwSignal::new(false);
    let read_after = RwSignal::new(0);
    let (count, bump) = runs();
    let memo = Memo::new(move |_| {
        if fail.get() {
            panic!("the memo's recomputation fails");
        }
        1
    });
    let caught = catch_unwind(AssertUnwindSafe(|| fail.set(true)));
    assert!(
        caught.is_err(),
        "the failed recomputation leaves the memo stale"
    );
    Effect::new(move |_| {
        bump();
        let caught = catch_unwind(AssertUnwindSafe(|| memo.get()));
        assert!(caught.is_err(), "the read recomputes the stale memo");
        read_after.get();
    });

    read_after.set(1);
    assert_eq!(
        count.get(),
        2,
        "the effect's read after the memo's panic is tracked"
    );
}

#[test]
fn after_a_caught_panic_in_a_nested_effect_the_outer_run_tracks_and_owns_what_it_creates() {
    let read_after = RwSignal::new(0);
    let (count, bump) = runs();
    let scopes = Rc::new(Cell::new(None::<(Scope, Scope)>));
    let created = Rc::new(Cell::new(None::<RwSignal<u32>>));
    let (seen_scopes, seen_created) = (scopes.clone(), created.clone());
    Effect::new(move |_| {
        bump();
        let before = Scope::current();
        let caught = catch_unwind(AssertUnwindSafe(|| {
            Effect::new(|_: Option<()>| panic!("the nested effect fails"));
        }));
        assert!(caught.is_err());
        seen_scopes.set(Some((before, Scope::current())));
        read_after.get();
        seen_created.set(Some(RwSignal::new(7)));
    });
    let (before, after) = scopes.get().unwrap();
    assert!(
        before == after,
        "what the outer run creates after the panic belongs to its own scope"
    );
    let first = created.get().unwrap();

    read_after.set(1);
    assert_eq!(
        count.get(),
        2,
        "the outer run's read after the panic subscribed it"
    );
    assert_eq!(
        first.try_get_untracked(),
        None,
        "the signal created after the panic is disposed when the outer run reruns"
    );
}

#[test]
fn scope_enter_restores_the_previous_scope_when_its_closure_panics() {
    let outer = Scope::new();
    let inner = Scope::new();
    outer.enter(|| {
        let caught = catch_unwind(AssertUnwindSafe(|| inner.enter(|| panic!("fails inside"))));
        assert!(caught.is_err());
        assert!(
            Scope::current() == outer,
            "enter put the previous scope back"
        );
    });
}

#[test]
fn scope_enter_child_restores_the_previous_scope_when_its_closure_panics() {
    let outer = Scope::new();
    let child_fn = Scope::new().enter_child(|_: ()| -> () { panic!("fails inside") });
    outer.enter(|| {
        let caught = catch_unwind(AssertUnwindSafe(|| child_fn(())));
        assert!(caught.is_err());
        assert!(
            Scope::current() == outer,
            "enter_child put the previous scope back"
        );
    });
}

#[test]
#[allow(deprecated)]
fn as_child_of_current_scope_restores_the_previous_scope_when_its_closure_panics() {
    let outer = Scope::new();
    outer.enter(|| {
        let child_fn =
            floem_reactive::as_child_of_current_scope(|_: ()| -> () { panic!("fails inside") });
        let caught = catch_unwind(AssertUnwindSafe(|| child_fn(())));
        assert!(caught.is_err());
        assert!(
            Scope::current() == outer,
            "as_child_of_current_scope put the previous scope back"
        );
    });
}

#[test]
fn a_memo_created_inside_an_effect_leaves_the_effect_tracking() {
    let read_after = RwSignal::new(0);
    let (count, bump) = runs();
    Effect::new(move |_| {
        bump();
        let memo = Memo::new(move |_| read_after.get() * 2);
        memo.get_untracked();
        read_after.get();
    });

    read_after.set(1);
    assert_eq!(count.get(), 2);
}

#[test]
fn a_read_before_a_nested_effect_is_tracked() {
    let read_before = RwSignal::new(0);
    let (count, bump) = runs();
    Effect::new(move |_| {
        bump();
        read_before.get();
        Effect::new(|_| {});
    });

    read_before.set(1);
    assert_eq!(count.get(), 2);
}

#[test]
fn an_effect_created_with_no_run_in_progress_leaves_none_in_progress() {
    assert!(Runtime::get_current_effect().is_none());
    Effect::new(|_| {});
    assert!(Runtime::get_current_effect().is_none());
    let value = UpdaterEffect::new(|| 1, |_| {});
    assert_eq!(value, 1);
    assert!(Runtime::get_current_effect().is_none());
}

#[test]
fn untrack_inside_an_effect_leaves_the_effect_tracking_what_it_reads_after() {
    let read_after = RwSignal::new(0);
    let (count, bump) = runs();
    Effect::new(move |_| {
        bump();
        Effect::untrack(|| Effect::new(|_| {}));
        read_after.get();
    });

    read_after.set(1);
    assert_eq!(count.get(), 2);
}
