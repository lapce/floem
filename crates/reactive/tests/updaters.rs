//! An updater reruns for what its `compute` reads. What its `on_change` reads does not count, in
//! any run, and what `on_change` makes belongs to the updater.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use floem_reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate, UpdaterEffect};

/// Makes an updater of `state` whose `on_change` runs the closure given to it.
type Make = fn(RwSignal<i32>, Rc<dyn Fn(i32)>);

const UPDATERS: [(&str, Make); 3] = [
    ("new", |state, on_change| {
        UpdaterEffect::new(move || state.get(), move |value| on_change(value));
    }),
    ("new_stateful", |state, on_change| {
        UpdaterEffect::new_stateful(
            move |runs: Option<u32>| (state.get(), runs.unwrap_or(0) + 1),
            move |value, runs| {
                on_change(value);
                runs
            },
        );
    }),
    ("Scope::create_updater", |state, on_change| {
        Scope::current().create_updater(move || state.get(), move |value| on_change(value));
    }),
];

#[test]
fn what_on_change_reads_does_not_rerun_it() {
    for (name, make) in UPDATERS {
        let (state, other) = (RwSignal::new(0), RwSignal::new(0));
        let seen: Rc<RefCell<Vec<(i32, i32)>>> = Rc::default();
        let log = seen.clone();
        make(
            state,
            Rc::new(move |value| log.borrow_mut().push((value, other.get()))),
        );
        other.set(1);
        assert_eq!(*seen.borrow(), [], "{name}: before the state changes");
        state.set(1);
        assert_eq!(*seen.borrow(), [(1, 1)], "{name}: the state changes");
        other.set(2);
        other.set(3);
        assert_eq!(*seen.borrow(), [(1, 1)], "{name}: after it changed");
        state.set(2);
        assert_eq!(*seen.borrow(), [(1, 1), (2, 3)], "{name}: and again");
    }
}

#[test]
fn a_signal_that_on_change_writes_and_compute_reads_reruns_it() {
    for (name, make) in UPDATERS {
        let state = RwSignal::new(0);
        let seen: Rc<RefCell<Vec<i32>>> = Rc::default();
        let log = seen.clone();
        make(
            state,
            Rc::new(move |value| {
                log.borrow_mut().push(value);
                if value < 3 {
                    state.set(value + 1);
                }
            }),
        );
        state.set(1);
        assert_eq!(*seen.borrow(), [1, 2, 3], "{name}");
    }
}

#[test]
fn what_on_change_makes_tracks_and_ends_with_the_next_run() {
    for (name, make) in UPDATERS {
        let (state, read) = (RwSignal::new(0), RwSignal::new(0));
        let runs = Rc::new(Cell::new(0));
        let kept: Rc<Cell<Option<RwSignal<i32>>>> = Rc::default();
        let scope = Scope::new();
        scope.enter(|| {
            let (runs, kept) = (runs.clone(), kept.clone());
            make(
                state,
                Rc::new(move |value| {
                    kept.set(Some(RwSignal::new(value)));
                    let runs = runs.clone();
                    Effect::new(move |_| {
                        read.get();
                        runs.set(runs.get() + 1);
                    });
                }),
            );
        });
        state.set(1);
        let first = kept.get().unwrap();
        read.set(1);
        assert_eq!(runs.get(), 2, "{name}: the effect made in it tracks");

        state.set(2);
        assert_eq!(first.try_get_untracked(), None, "{name}: the last run's");
        assert_eq!(kept.get().unwrap().get_untracked(), 2, "{name}: this run's");
        assert_eq!(runs.get(), 3, "{name}");
        read.set(2);
        assert_eq!(runs.get(), 4, "{name}: only this run's effect is left");

        scope.dispose();
        read.set(3);
        assert_eq!(runs.get(), 4, "{name}: it ends with the updater");
        assert_eq!(kept.get().unwrap().try_get_untracked(), None, "{name}");
    }
}
