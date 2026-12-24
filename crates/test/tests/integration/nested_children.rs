//! What is nested in a child that a view builds belongs to that child: it ends with it, before
//! the signals it was given do, whichever call built either. And a keyed list reruns for what its
//! items function reads, not for what its items read while they are built.

#![allow(deprecated)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use floem::AnyView;
use floem::prelude::*;
use floem::reactive::{Context, Scope};
use floem::views::{dyn_container, dyn_stack};
use floem_test::prelude::*;
use serial_test::serial;

type Count = Rc<Cell<u32>>;

fn add(count: &Count) {
    count.set(count.get() + 1);
}

/// A reactive view and what it is made with.
type Nest = fn(Count, RwSignal<u32>, RwSignal<u32>) -> AnyView;

/// Each counts its runs and reads `outer`, which outlives it, and `own`, a signal of the item it
/// is nested in.
const NESTED: [(&str, Nest); 4] = [
    ("keyed_children", |runs, outer, own| {
        let items = move || {
            add(&runs);
            [outer.get() + own.get()]
        };
        let list = Stack::new().keyed_children(items, |n| *n, |_| Empty::new());
        list.into_any()
    }),
    ("children", |runs, outer, own| {
        let children = move || {
            add(&runs);
            Label::new(outer.get() + own.get())
        };
        Stack::new().children(children).into_any()
    }),
    ("children_from", |runs, outer, own| {
        let state = move || {
            add(&runs);
            outer.get() + own.get()
        };
        Stack::new().children_from(state, Label::new).into_any()
    }),
    ("dyn_stack", |runs, outer, own| {
        let items = move || {
            add(&runs);
            [outer.get() + own.get()]
        };
        dyn_stack(items, |n| *n, |_| Empty::new()).into_any()
    }),
];

/// How deep in the item's view the nested one is, in containers built around it.
const DEPTHS: std::ops::Range<usize> = 0..3;

/// Shows `item(n)` for the `n` it is given, and nothing for `None`.
type Outer = fn(RwSignal<Option<u32>>, Rc<dyn Fn(u32) -> AnyView>) -> AnyView;

const OUTER: [(&str, Outer); 5] = [
    ("keyed_children", |shown, item| {
        Stack::new()
            .keyed_children(move || shown.get(), |n| *n, move |n| item(n))
            .into_any()
    }),
    ("dyn_stack", |shown, item| {
        dyn_stack(move || shown.get(), |n| *n, move |n| item(n)).into_any()
    }),
    ("children", |shown, item| {
        Stack::new()
            .children(move || {
                let items: Vec<_> = shown.get().into_iter().map(|n| item(n)).collect();
                items
            })
            .into_any()
    }),
    ("children_from", |shown, item| {
        Stack::new()
            .children_from(
                move || shown.get(),
                move |shown| shown.into_iter().map(|n| item(n)).collect::<Vec<_>>(),
            )
            .into_any()
    }),
    ("dyn_container", |shown, item| {
        dyn_container(
            move || shown.get(),
            move |shown| shown.map_or_else(|| Empty::new().into_any(), |n| item(n)),
        )
        .into_any()
    }),
];

#[test]
#[serial]
fn what_is_nested_in_an_item_ends_with_it() {
    for (outer_name, build_outer) in OUTER {
        for (nested_name, nest) in NESTED {
            for depth in DEPTHS {
                // The first item is there from the start, the second comes in a later run.
                for later in [false, true] {
                    let what = format!(
                        "{nested_name} {depth} deep in an item of {outer_name}, later run: {later}"
                    );
                    let root = TestRoot::new();
                    let shown = RwSignal::new((!later).then_some(1));
                    let (outer, runs) = (RwSignal::new(0), Count::default());
                    let item: Rc<dyn Fn(u32) -> AnyView> = {
                        let runs = runs.clone();
                        Rc::new(move |n| {
                            let own = RwSignal::new(n);
                            (0..depth).fold(nest(runs.clone(), outer, own), |view, _| {
                                Stack::new()
                                    .children((Label::new("beside"), view))
                                    .into_any()
                            })
                        })
                    };
                    let view = Stack::new().children(build_outer(shown, item));
                    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
                    harness.settle().unwrap();
                    if later {
                        assert_eq!(runs.get(), 0, "{what}: none yet");
                        shown.set(Some(2));
                        harness.settle().unwrap();
                    }
                    let built = runs.get();
                    assert!(built > 0, "{what}: built");
                    outer.set(1);
                    harness.settle().unwrap();
                    assert_eq!(
                        runs.get(),
                        built + 1,
                        "{what}: runs while its item is there"
                    );

                    // A diagnostic fails the harness: the item's signals go before no reader.
                    shown.set(None);
                    harness.settle().unwrap_or_else(|e| panic!("{what}: {e}"));
                    outer.set(2);
                    harness.settle().unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert_eq!(runs.get(), built + 1, "{what}: runs after its item is gone");
                }
            }
        }
    }
}

/// A keyed list of `items`, whose items are built by `build` and counted runs in `runs`.
type List = fn(Count, RwSignal<Vec<u32>>, Rc<dyn Fn(u32) -> AnyView>) -> AnyView;

const LISTS: [(&str, List); 2] = [
    ("keyed_children", |runs, items, build| {
        let items = move || {
            add(&runs);
            items.get()
        };
        Stack::new()
            .keyed_children(items, |n| *n, move |n| build(n))
            .into_any()
    }),
    ("dyn_stack", |runs, items, build| {
        let items = move || {
            add(&runs);
            items.get()
        };
        dyn_stack(items, |n| *n, move |n| build(n)).into_any()
    }),
];

#[test]
#[serial]
fn a_signal_read_while_an_item_is_built_does_not_rerun_its_list() {
    for (name, list) in LISTS {
        let root = TestRoot::new();
        let (items, read) = (RwSignal::new(vec![1]), RwSignal::new(0));
        let (runs, builds) = (Count::default(), Count::default());
        let build: Rc<dyn Fn(u32) -> AnyView> = {
            let builds = builds.clone();
            Rc::new(move |n| {
                add(&builds);
                Label::new(n + read.get()).into_any()
            })
        };
        let view = Stack::new().children(list(runs.clone(), items, build));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.settle().unwrap();
        // The first item was built in the list's first run, the second in a later one.
        for (items_shown, n) in [(vec![1], 1), (vec![1, 2], 2)] {
            items.set(items_shown);
            harness.settle().unwrap();
            let before = (runs.get(), builds.get());
            assert_eq!(before.1, n, "{name}: an item is built once");
            read.set(n);
            harness.settle().unwrap();
            assert_eq!((runs.get(), builds.get()), before, "{name}: {n} items");
        }
    }
}

#[test]
#[serial]
fn an_item_that_moves_keeps_its_view_and_what_is_nested_in_it() {
    for (name, list) in LISTS {
        let root = TestRoot::new();
        let items = RwSignal::new(vec![1, 2, 3]);
        let (builds, nested_runs, outer) = (Count::default(), Count::default(), RwSignal::new(0));
        let build: Rc<dyn Fn(u32) -> AnyView> = {
            let (builds, nested_runs) = (builds.clone(), nested_runs.clone());
            Rc::new(move |n| {
                add(&builds);
                let nested_runs = nested_runs.clone();
                Stack::new()
                    .children(move || {
                        add(&nested_runs);
                        Label::new(n + outer.get())
                    })
                    .into_any()
            })
        };
        let list = list(Count::default(), items, build);
        let id = list.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, list, 100.0, 100.0);
        harness.settle().unwrap();
        let before = id.children();
        items.set(vec![3, 1, 2]);
        harness.settle().unwrap();
        let moved = vec![before[2], before[0], before[1]];
        assert_eq!(id.children(), moved, "{name}: the same views");
        assert_eq!(
            (builds.get(), nested_runs.get()),
            (3, 3),
            "{name}: built once"
        );

        items.set(vec![3, 2]);
        harness.settle().unwrap();
        outer.set(1);
        harness.settle().unwrap();
        assert_eq!(
            nested_runs.get(),
            5,
            "{name}: the two that are left ran again"
        );
    }
}

/// A value for the context, by who provides it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Provided(&'static str);

/// What the context says at each build of a nested view.
type Found = Rc<RefCell<Vec<Option<Provided>>>>;

/// A view whose nested one looks the context up each time `again` changes.
type Look = fn(Found, RwSignal<u32>) -> AnyView;

const LOOKS: [(&str, Look); 4] = [
    ("keyed_children", |found, again| {
        let look = move |_| {
            found.borrow_mut().push(Context::get::<Provided>());
            Empty::new()
        };
        Stack::new()
            .keyed_children(move || [again.get()], |n| *n, look)
            .into_any()
    }),
    ("children", |found, again| {
        let look = move || {
            again.get();
            found.borrow_mut().push(Context::get::<Provided>());
            Empty::new()
        };
        Stack::new().children(look).into_any()
    }),
    ("children_from", |found, again| {
        let look = move |_| {
            found.borrow_mut().push(Context::get::<Provided>());
            Empty::new()
        };
        Stack::new()
            .children_from(move || again.get(), look)
            .into_any()
    }),
    ("dyn_stack", |found, again| {
        let look = move |_| {
            found.borrow_mut().push(Context::get::<Provided>());
            Empty::new()
        };
        dyn_stack(move || [again.get()], |n| *n, look).into_any()
    }),
];

#[test]
#[serial]
fn a_nested_view_finds_the_context_of_the_nearest_view_or_item_around_it() {
    for (outer_name, build_outer) in OUTER {
        for (look_name, look) in LOOKS {
            // Who provides it: the item, or a view in it around the nested one, whose scope is
            // made under the item's or on its own. A view finds what it is built inside of: one
            // given to the provider as an argument is built before it.
            for by in ["item", "view", "view on its own"] {
                for later in [false, true] {
                    let what = format!(
                        "{look_name} in an item of {outer_name}, by the {by}, later run: {later}"
                    );
                    let root = TestRoot::new();
                    let shown = RwSignal::new((!later).then_some(1));
                    let (again, found) = (RwSignal::new(0), Found::default());
                    let item: Rc<dyn Fn(u32) -> AnyView> = {
                        let found = found.clone();
                        Rc::new(move |_| {
                            Scope::current().provide_context(Provided("item"));
                            let found = found.clone();
                            let nested = move || Stack::new().children(look(found.clone(), again));
                            if by == "item" {
                                return nested().into_any();
                            }
                            let scope = match by {
                                "view" => Scope::current().create_child(),
                                _ => Scope::new(),
                            };
                            scope.provide_context(Provided(by));
                            let provider = Stack::new();
                            provider.view_id().set_scope(scope);
                            provider.children(nested).into_any()
                        })
                    };
                    let view = Stack::new().children(build_outer(shown, item));
                    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
                    harness.settle().unwrap();
                    shown.set(Some(1));
                    harness.settle().unwrap();
                    for run in 1..3 {
                        again.set(run);
                        harness.settle().unwrap();
                    }
                    assert!(found.borrow().len() >= 3, "{what}: {found:?}");
                    assert!(
                        found.borrow().iter().all(|f| *f == Some(Provided(by))),
                        "{what}: {found:?}"
                    );
                    let looks = found.borrow().len();
                    shown.set(None);
                    harness.settle().unwrap_or_else(|e| panic!("{what}: {e}"));
                    again.set(9);
                    harness.settle().unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert_eq!(
                        found.borrow().len(),
                        looks,
                        "{what}: after its item is gone"
                    );
                }
            }
        }
    }
}

/// The [`NESTED`] ones that a `ParentView` call builds: `dyn_stack` runs as it is made, and ends
/// with the scope it was made in only.
fn calls() -> impl Iterator<Item = (&'static str, Nest)> {
    NESTED.into_iter().filter(|(name, _)| *name != "dyn_stack")
}

#[test]
#[serial]
fn a_view_built_in_one_item_and_shown_in_another_ends_with_the_one_it_was_built_in() {
    for (nested_name, nest) in calls() {
        for (outer_name, build_outer) in OUTER {
            // Whichever item goes first.
            for builder_first in [false, true] {
                let what =
                    format!("{nested_name}, items of {outer_name}, builder first: {builder_first}");
                let root = TestRoot::new();
                let (building, showing) = (RwSignal::new(Some(1)), RwSignal::new(None));
                let (outer, runs) = (RwSignal::new(0), Count::default());
                let built: Rc<RefCell<Option<AnyView>>> = Rc::default();
                let build: Rc<dyn Fn(u32) -> AnyView> = {
                    let (built, runs) = (built.clone(), runs.clone());
                    Rc::new(move |n| {
                        let own = RwSignal::new(n);
                        *built.borrow_mut() = Some(nest(runs.clone(), outer, own));
                        Empty::new().into_any()
                    })
                };
                let show: Rc<dyn Fn(u32) -> AnyView> = Rc::new(move |_| {
                    let view = built.borrow_mut().take().expect("built, shown once");
                    Stack::new().children(view).into_any()
                });
                let view = Stack::new()
                    .children((build_outer(building, build), build_outer(showing, show)));
                let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
                harness.settle().unwrap();
                showing.set(Some(1));
                harness.settle().unwrap();
                let before = runs.get();
                outer.set(1);
                harness.settle().unwrap();
                assert_eq!(runs.get(), before + 1, "{what}: while both are there");

                let order = if builder_first {
                    [building, showing]
                } else {
                    [showing, building]
                };
                for (n, item) in order.into_iter().enumerate() {
                    item.set(None);
                    harness.settle().unwrap_or_else(|e| panic!("{what}: {e}"));
                    outer.set(2 + n as u32);
                    harness.settle().unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert_eq!(runs.get(), before + 1, "{what}: {n} gone");
                }
            }
        }
    }
}

#[test]
#[serial]
fn a_call_made_in_no_scope_or_in_one_that_is_gone_is_set_up_and_ends_with_its_view() {
    for (nested_name, nest) in calls() {
        for gone in [false, true] {
            let what = format!("{nested_name}, in a scope that is gone: {gone}");
            let root = TestRoot::new();
            let (outer, own) = (RwSignal::new(0), RwSignal::new(0));
            let runs = Count::default();
            let nested = if gone {
                let scope = Scope::new();
                let nested = scope.enter(|| nest(runs.clone(), outer, own));
                scope.dispose();
                nested
            } else {
                nest(runs.clone(), outer, own)
            };
            let slot = Rc::new(RefCell::new(Some(nested)));
            let shown = RwSignal::new(true);
            let view = Stack::new().children(move || {
                let nested = shown.get().then(|| slot.borrow_mut().take()).flatten();
                nested.into_iter().collect::<Vec<_>>()
            });
            let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
            harness.settle().unwrap();
            let before = runs.get();
            assert!(before > 0, "{what}: set up");
            outer.set(1);
            harness.settle().unwrap();
            assert_eq!(runs.get(), before + 1, "{what}: follows its signal");
            shown.set(false);
            harness.settle().unwrap();
            outer.set(2);
            harness.settle().unwrap();
            assert_eq!(runs.get(), before + 1, "{what}: after its view is gone");
        }
    }
}

#[test]
#[serial]
fn an_item_gone_before_what_is_nested_in_it_is_set_up_leaves_nothing_behind() {
    for (nested_name, nest) in calls() {
        let root = TestRoot::new();
        let (outer, runs) = (RwSignal::new(0), Count::default());
        // As an item built and dropped in one update: its call is still queued.
        let scope = Scope::new();
        let (own, id) = scope.enter(|| {
            let own = RwSignal::new(0);
            let nested = nest(runs.clone(), outer, own);
            (own, nested.view_id())
        });
        id.remove();
        scope.dispose();
        assert_eq!(own.try_get_untracked(), None, "{nested_name}: its signals");
        let mut harness = HeadlessHarness::new_with_size(root, Empty::new(), 100.0, 100.0);
        harness.settle().unwrap();
        outer.set(1);
        harness.settle().unwrap();
        assert_eq!(runs.get(), 0, "{nested_name}: never set up");
    }
}

/// A cleanup's name and what it read from a signal of its own item.
type Cleaned = (&'static str, Option<u32>);

#[test]
#[serial]
fn cleanups_run_from_the_inside_out_while_the_signals_of_their_items_are_there() {
    for (outer_name, build_outer) in OUTER {
        for (inner_name, build_inner) in OUTER {
            let what = format!("{inner_name} in {outer_name}");
            let root = TestRoot::new();
            let (outer_shown, inner_shown) = (RwSignal::new(Some(1)), RwSignal::new(Some(2)));
            let log: Rc<RefCell<Vec<Cleaned>>> = Rc::default();
            let logged = {
                let log = log.clone();
                move |name, own: RwSignal<u32>| {
                    let log = log.clone();
                    move || log.borrow_mut().push((name, own.try_get_untracked()))
                }
            };
            let item: Rc<dyn Fn(u32) -> AnyView> = Rc::new(move |n| {
                let own = RwSignal::new(n);
                let inner_logged = logged.clone();
                let inner: Rc<dyn Fn(u32) -> AnyView> = Rc::new(move |n| {
                    let own = RwSignal::new(n);
                    Empty::new()
                        .on_cleanup(inner_logged("inner", own))
                        .into_any()
                });
                Stack::new()
                    .children(build_inner(inner_shown, inner))
                    .on_cleanup(logged("outer", own))
                    .into_any()
            });
            let view = Stack::new().children(build_outer(outer_shown, item));
            let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
            harness.settle().unwrap();
            assert_eq!(*log.borrow(), [], "{what}");
            outer_shown.set(None);
            harness.settle().unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(
                *log.borrow(),
                [("inner", Some(2)), ("outer", Some(1))],
                "{what}"
            );
        }
    }
}

/// Makes a view of `(booked, way)` by `build`, which reads another signal too.
type FromValue = fn(RwSignal<bool>, RwSignal<u32>, Rc<dyn Fn((bool, u32)) -> AnyView>) -> AnyView;

const FROM_VALUE: [(&str, FromValue); 2] = [
    ("children_from", |booked, way, build| {
        Stack::new()
            .children_from(move || (booked.get(), way.get()), move |value| build(value))
            .into_any()
    }),
    ("dyn_container", |booked, way, build| {
        dyn_container(move || (booked.get(), way.get()), move |value| build(value)).into_any()
    }),
];

#[test]
#[serial]
fn a_view_made_from_a_value_is_built_again_for_that_value_only() {
    for (name, make) in FROM_VALUE {
        let root = TestRoot::new();
        let (booked, way) = (RwSignal::new(false), RwSignal::new(1));
        let date = RwSignal::new("Monday".to_string());
        let built: Rc<RefCell<Vec<String>>> = Rc::default();
        let build: Rc<dyn Fn((bool, u32)) -> AnyView> = {
            let built = built.clone();
            Rc::new(move |(booked, way)| {
                let message = format!("{booked} {way} {}", date.get());
                built.borrow_mut().push(message.clone());
                Label::new(message).into_any()
            })
        };
        let view = Stack::new().children(make(booked, way, build));
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 100.0);
        let mut builds_after = |write: &dyn Fn()| {
            write();
            harness.settle().unwrap();
            std::mem::take(&mut *built.borrow_mut())
        };
        assert_eq!(builds_after(&|| {}), ["false 1 Monday"], "{name}: first");
        let none: [&str; 0] = [];
        assert_eq!(builds_after(&|| date.set("Tuesday".into())), none, "{name}");
        // From the second build on, too.
        assert_eq!(
            builds_after(&|| booked.set(true)),
            ["true 1 Tuesday"],
            "{name}: booked"
        );
        assert_eq!(
            builds_after(&|| date.set("Friday".into())),
            none,
            "{name}: the message keeps the date it was booked for"
        );
        assert_eq!(
            builds_after(&|| way.set(2)),
            ["true 2 Friday"],
            "{name}: another way"
        );
        assert_eq!(builds_after(&|| date.set("Sunday".into())), none, "{name}");
    }
}

#[test]
#[serial]
fn a_provider_in_an_item_stays_with_it_where_the_list_is_in_another_provider() {
    for (outer_name, build_outer) in OUTER {
        for (nested_name, nest) in calls() {
            for later in [false, true] {
                let what = format!(
                    "{nested_name} in an overlay in an item of {outer_name}, later run: {later}"
                );
                let root = TestRoot::new();
                let shown = RwSignal::new((!later).then_some(1));
                let (outer, runs) = (RwSignal::new(0), Count::default());
                let found = Found::default();
                let item: Rc<dyn Fn(u32) -> AnyView> = {
                    let (runs, found) = (runs.clone(), found.clone());
                    Rc::new(move |n| {
                        Scope::current().provide_context(Provided("item"));
                        let own = RwSignal::new(n);
                        let (runs, found) = (runs.clone(), found.clone());
                        let overlay = Overlay::new().children(move || {
                            let _ = outer.get();
                            found.borrow_mut().push(Context::get::<Provided>());
                            nest(runs.clone(), outer, own)
                        });
                        Stack::new().children(overlay).into_any()
                    })
                };
                let view = Overlay::new().children(move || build_outer(shown, item.clone()));
                let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
                harness.settle().unwrap();
                shown.set(Some(1));
                harness.settle().unwrap();
                for n in 1..3 {
                    outer.set(n);
                    harness.settle().unwrap_or_else(|e| panic!("{what}: {e}"));
                }
                assert!(found.borrow().len() >= 3, "{what}: {found:?}");
                assert!(
                    found.borrow().iter().all(|f| *f == Some(Provided("item"))),
                    "{what}: {found:?}"
                );
                let before = (runs.get(), found.borrow().len());
                shown.set(None);
                harness.settle().unwrap_or_else(|e| panic!("{what}: {e}"));
                outer.set(9);
                harness.settle().unwrap_or_else(|e| panic!("{what}: {e}"));
                assert_eq!(
                    (runs.get(), found.borrow().len()),
                    before,
                    "{what}: after its item is gone"
                );
            }
        }
    }
}
