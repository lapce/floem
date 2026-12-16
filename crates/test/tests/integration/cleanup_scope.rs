//! A removed view's `on_cleanup` runs while the scope its call built it in is alive, once,
//! whichever way its parent's call removed it.

#![allow(deprecated)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use floem::AnyView;
use floem::animate::{AnimStateCommand, Linear};
use floem::headless::TestRoot;
use floem::prelude::*;
use floem::reactive::Effect;
use floem::views::{DynamicContainer, Empty, Stack};
use floem_test::prelude::*;
use serial_test::serial;

const DURATION: Duration = Duration::from_millis(100);

/// A cleanup's tag and what it read from a signal of its own view's scope.
type Read = (u32, Option<u32>);

/// What each cleanup read, in the order they ran.
#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<Read>>>);

impl Log {
    fn take(&self) -> Vec<Read> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

/// A view for `v` with a child, each with a cleanup that reads a signal made in the scope the
/// view is built in: the child logs `(v + 100, ..)`, the view `(v, ..)`.
fn view(v: u32, log: &Log) -> AnyView {
    let own = RwSignal::new(v);
    let child_own = RwSignal::new(v + 100);
    let child = {
        let log = log.clone();
        Empty::new().on_cleanup(move || {
            log.0
                .borrow_mut()
                .push((v + 100, child_own.try_get_untracked()))
        })
    };
    let log = log.clone();
    Stack::new()
        .children(child)
        .style(|s| s.size(100.0, 20.0))
        .on_cleanup(move || log.0.borrow_mut().push((v, own.try_get_untracked())))
        .into_any()
}

/// As [`view`], with a remove animation of [`DURATION`] for `v == 0`.
fn view_leaving_slowly(v: u32, log: &Log) -> AnyView {
    let view = view(v, log);
    if v != 0 {
        return view;
    }
    view.animation(|a| {
        a.run_on_remove(true)
            .initial_state(AnimStateCommand::Stop)
            .duration(DURATION)
            .keyframe(0, |f| f.style(|s| s.width(0.0)).ease(Linear))
            .keyframe(100, |f| f.style(|s| s.width(100.0)).ease(Linear))
    })
    .into_any()
}

/// Both cleanups of the view for `v`, children first, each reading its own value.
fn cleaned(v: u32) -> Vec<Read> {
    vec![(v + 100, Some(v + 100)), (v, Some(v))]
}

fn harness_for(root: TestRoot, view: impl IntoView + 'static) -> HeadlessHarness {
    let mut harness = HeadlessHarness::new_with_size(root, view.into_any(), 400.0, 400.0);
    harness.rebuild();
    harness
}

fn settle(harness: &mut HeadlessHarness) {
    harness.advance_clock(DURATION * 2);
    harness.rebuild();
    harness.rebuild();
}

/// The calls that replace a view when `value` changes.
#[derive(Clone, Copy, Debug)]
enum Call {
    ChildrenClosure,
    StatefulChildren,
    DynamicContainer,
}

const CALLS: [Call; 3] = [
    Call::ChildrenClosure,
    Call::StatefulChildren,
    Call::DynamicContainer,
];

fn parent(call: Call, value: RwSignal<u32>, make: impl Fn(u32) -> AnyView + 'static) -> AnyView {
    match call {
        Call::ChildrenClosure => Stack::new().children(move || make(value.get())).into_any(),
        Call::StatefulChildren => Stack::new()
            .stateful_children(move || value.get(), move |v| vec![make(v)])
            .into_any(),
        Call::DynamicContainer => DynamicContainer::new(move || value.get(), make).into_any(),
    }
}

#[test]
#[serial]
fn a_replaced_views_cleanup_reads_its_own_scope_once() {
    for call in CALLS {
        let root = TestRoot::new();
        let log = Log::default();
        let value = RwSignal::new(0);
        let make = {
            let log = log.clone();
            move |v| view(v, &log)
        };
        let mut harness = harness_for(root, parent(call, value, make));
        value.set(1);
        settle(&mut harness);
        assert_eq!(log.take(), cleaned(0), "{call:?}");
        value.set(2);
        settle(&mut harness);
        assert_eq!(log.take(), cleaned(1), "{call:?}: the next replacement");
    }
}

#[test]
#[serial]
fn keyed_childrens_removed_views_cleanup_reads_their_own_scope_once() {
    let root = TestRoot::new();
    let log = Log::default();
    let items = RwSignal::new(vec![0, 1, 2]);
    let list = {
        let log = log.clone();
        Stack::new().keyed_children(move || items.get(), |k| *k, move |k| view(k, &log))
    };
    let mut harness = harness_for(root, list);
    items.set(vec![0, 2]);
    settle(&mut harness);
    assert_eq!(log.take(), cleaned(1), "a key that leaves");
    items.set(vec![]);
    settle(&mut harness);
    let mut both = log.take();
    both.sort();
    let mut expected = [cleaned(0), cleaned(2)].concat();
    expected.sort();
    assert_eq!(both, expected, "a clear");
}

#[test]
#[serial]
fn a_waiting_view_replaced_by_a_later_rerun_cleans_up_in_its_own_scope() {
    for call in CALLS {
        let root = TestRoot::new();
        let log = Log::default();
        let value = RwSignal::new(0);
        let make = {
            let log = log.clone();
            move |v| view_leaving_slowly(v, &log)
        };
        let mut harness = harness_for(root, parent(call, value, make));
        value.set(1);
        harness.rebuild();
        value.set(2);
        harness.rebuild();
        assert_eq!(log.take(), cleaned(1), "{call:?}: the waiting view");
        settle(&mut harness);
        assert_eq!(
            log.take(),
            cleaned(0),
            "{call:?}: the leaving view, at its end"
        );
    }
}

#[test]
#[serial]
fn a_waiting_view_whose_parent_is_removed_cleans_up_in_its_own_scope() {
    for call in CALLS {
        let root = TestRoot::new();
        let log = Log::default();
        let value = RwSignal::new(0);
        let show = RwSignal::new(true);
        let make = {
            let log = log.clone();
            move |v| view_leaving_slowly(v, &log)
        };
        let inner = RefCell::new(Some(parent(call, value, make)));
        let outer = Stack::new().keyed_children(
            move || if show.get() { vec![0] } else { vec![] },
            |k| *k,
            move |_| inner.borrow_mut().take().expect("the parent is built once"),
        );
        let mut harness = harness_for(root, outer);
        value.set(1);
        harness.rebuild();
        show.set(false);
        settle(&mut harness);
        let mut seen = log.take();
        seen.sort();
        let mut expected = [cleaned(0), cleaned(1)].concat();
        expected.sort();
        assert_eq!(seen, expected, "{call:?}");
    }
}

#[test]
#[serial]
fn a_waiting_view_whose_parent_is_built_in_the_removing_call_cleans_up_in_its_own_scope() {
    for call in CALLS {
        let root = TestRoot::new();
        let log = Log::default();
        let value = RwSignal::new(0);
        let show = RwSignal::new(true);
        let outer = Stack::new().keyed_children(
            move || if show.get() { vec![0] } else { vec![] },
            |k| *k,
            {
                let log = log.clone();
                move |_| {
                    let log = log.clone();
                    parent(call, value, move |v| view_leaving_slowly(v, &log))
                }
            },
        );
        let mut harness = harness_for(root, outer);
        value.set(1);
        harness.rebuild();
        show.set(false);
        settle(&mut harness);
        let mut seen = log.take();
        seen.sort();
        let mut expected = [cleaned(0), cleaned(1)].concat();
        expected.sort();
        assert_eq!(seen, expected, "{call:?}");
    }
}

#[test]
#[serial]
fn views_waiting_after_two_reruns_clean_up_in_their_own_scope_when_the_parent_is_removed() {
    for call in CALLS {
        let root = TestRoot::new();
        let log = Log::default();
        let value = RwSignal::new(0);
        let show = RwSignal::new(true);
        let make = {
            let log = log.clone();
            move |v| view_leaving_slowly(v, &log)
        };
        let inner = RefCell::new(Some(parent(call, value, make)));
        let outer = Stack::new().keyed_children(
            move || if show.get() { vec![0] } else { vec![] },
            |k| *k,
            move |_| inner.borrow_mut().take().expect("the parent is built once"),
        );
        let mut harness = harness_for(root, outer);
        value.set(1);
        harness.rebuild();
        value.set(2);
        harness.rebuild();
        show.set(false);
        settle(&mut harness);
        let mut seen = log.take();
        seen.sort();
        let mut expected = [cleaned(0), cleaned(1), cleaned(2)].concat();
        expected.sort();
        assert_eq!(seen, expected, "{call:?}");
    }
}

#[test]
#[serial]
fn a_waiting_view_whose_parent_a_dyn_view_removes_cleans_up_in_its_own_scope() {
    for call in CALLS {
        let root = TestRoot::new();
        let log = Log::default();
        let value = RwSignal::new(0);
        let show = RwSignal::new(true);
        let outer = floem::views::dyn_view({
            let log = log.clone();
            move || {
                if show.get() {
                    let log = log.clone();
                    parent(call, value, move |v| view_leaving_slowly(v, &log))
                } else {
                    Empty::new().into_any()
                }
            }
        });
        let mut harness = harness_for(root, outer);
        value.set(1);
        harness.rebuild();
        show.set(false);
        settle(&mut harness);
        let mut seen = log.take();
        seen.sort();
        let mut expected = [cleaned(0), cleaned(1)].concat();
        expected.sort();
        assert_eq!(seen, expected, "{call:?}");
    }
}

#[test]
#[serial]
fn a_leaving_views_cleanup_runs_when_its_remove_animation_ends() {
    for call in CALLS {
        let root = TestRoot::new();
        let log = Log::default();
        let value = RwSignal::new(0);
        let make = {
            let log = log.clone();
            move |v| view_leaving_slowly(v, &log)
        };
        let mut harness = harness_for(root, parent(call, value, make));
        value.set(1);
        harness.rebuild();
        harness.advance_clock(DURATION / 2);
        harness.rebuild();
        assert_eq!(log.take(), vec![], "{call:?}: mid-animation");
        settle(&mut harness);
        assert_eq!(log.take(), cleaned(0), "{call:?}: after it ends");
    }
}

#[test]
#[serial]
fn a_removed_views_effect_reached_by_the_removing_write_does_not_run() {
    for call in CALLS {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let runs = Rc::new(Cell::new(0));
        let make = {
            let runs = runs.clone();
            move |v| {
                if v == 0 {
                    let runs = runs.clone();
                    Effect::new(move |_| {
                        value.track();
                        runs.set(runs.get() + 1);
                    });
                }
                Empty::new().into_any()
            }
        };
        let mut harness = harness_for(root, parent(call, value, make));
        let before = runs.get();
        value.set(1);
        settle(&mut harness);
        assert_eq!(runs.get(), before, "{call:?}");
    }
}

#[test]
#[serial]
fn a_signal_a_cleanup_reads_does_not_rerun_the_parents_call() {
    for call in CALLS {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let outside = RwSignal::new(0);
        let builds = Rc::new(Cell::new(0));
        let make = {
            let builds = builds.clone();
            move |_| {
                builds.set(builds.get() + 1);
                Empty::new()
                    .on_cleanup(move || {
                        outside.get();
                    })
                    .into_any()
            }
        };
        let mut harness = harness_for(root, parent(call, value, make));
        value.set(1);
        settle(&mut harness);
        let before = builds.get();
        outside.set(1);
        settle(&mut harness);
        assert_eq!(builds.get(), before, "{call:?}");
    }
}
