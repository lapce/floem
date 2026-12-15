//! Reactive children play remove and create animations: a replaced view stays until its remove
//! animations end, then the newest views go in and play their create animations.

#![allow(deprecated)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use floem::AnyView;
use floem::animate::{AnimStateCommand, Animation, Linear};
use floem::headless::TestRoot;
use floem::prelude::*;
use floem::reactive::Effect;
use floem::views::{DynamicContainer, Empty, Stack, Svg};
use floem_test::prelude::*;
use serial_test::serial;

const DURATION: Duration = Duration::from_millis(100);

/// The ways a view gets children that one reactive value replaces.
#[derive(Clone, Copy, Debug)]
enum Call {
    ChildrenClosure,
    DerivedChildren,
    StatefulChildren,
    StatefulChild,
    DerivedChild,
    DynamicContainer,
}

const EVERY_CALL: [Call; 6] = [
    Call::ChildrenClosure,
    Call::DerivedChildren,
    Call::StatefulChildren,
    Call::StatefulChild,
    Call::DerivedChild,
    Call::DynamicContainer,
];

/// The id of the view built for each value, the latest build winning.
#[derive(Clone, Default)]
struct Built(Rc<RefCell<HashMap<u32, ViewId>>>);

impl Built {
    fn id(&self, value: u32) -> ViewId {
        *self
            .0
            .borrow()
            .get(&value)
            .unwrap_or_else(|| panic!("a view was built for {value}"))
    }

    fn was_built(&self, value: u32) -> bool {
        self.0.borrow().contains_key(&value)
    }
}

/// A view for `value` from `make`, its id recorded in `built`.
fn recorded(built: &Built, value: u32, make: &dyn Fn(u32) -> AnyView) -> AnyView {
    let view = make(value);
    built.0.borrow_mut().insert(value, view.id());
    view
}

/// A parent whose children `call` replaces with `make(value)` when `value` changes, and the view
/// whose children they are.
#[allow(deprecated)]
fn parent(
    call: Call,
    value: RwSignal<u32>,
    built: &Built,
    make: impl Fn(u32) -> AnyView + 'static,
) -> (AnyView, ViewId) {
    let make: Rc<dyn Fn(u32) -> AnyView> = Rc::new(make);
    let built = built.clone();
    let view = match call {
        Call::ChildrenClosure => Stack::new()
            .children(move || recorded(&built, value.get(), &*make))
            .into_any(),
        Call::DerivedChildren => Stack::new()
            .derived_children(move || vec![recorded(&built, value.get(), &*make)])
            .into_any(),
        Call::StatefulChildren => Stack::new()
            .stateful_children(
                move || value.get(),
                move |v| vec![recorded(&built, v, &*make)],
            )
            .into_any(),
        Call::StatefulChild => Stack::new()
            .stateful_child(move || value.get(), move |v| recorded(&built, v, &*make))
            .into_any(),
        Call::DerivedChild => Stack::new()
            .derived_child(move || recorded(&built, value.get(), &*make))
            .into_any(),
        Call::DynamicContainer => {
            DynamicContainer::new(move || value.get(), move |v| recorded(&built, v, &*make))
                .into_any()
        }
    };
    let id = view.id();
    (view.style(|s| s.size(200.0, 200.0)).into_any(), id)
}

/// Width 100 to 0 over [`DURATION`] when its view is replaced; still otherwise.
fn remove_animation(a: Animation) -> Animation {
    a.run_on_remove(true)
        .initial_state(AnimStateCommand::Stop)
        .duration(DURATION)
        .keyframe(0, |f| f.style(|s| s.width(0.0)).ease(Linear))
        .keyframe(100, |f| f.style(|s| s.width(100.0)).ease(Linear))
}

/// Width 0 to 100 over [`DURATION`] when its view goes in; still otherwise.
fn create_animation(a: Animation) -> Animation {
    a.run_on_create(true)
        .initial_state(AnimStateCommand::Stop)
        .duration(DURATION)
        .keyframe(0, |f| f.style(|s| s.width(0.0)).ease(Linear))
        .keyframe(100, |f| f.style(|s| s.width(100.0)).ease(Linear))
}

fn leaving_view() -> AnyView {
    Empty::new()
        .style(|s| s.size(100.0, 20.0))
        .animation(remove_animation)
        .into_any()
}

fn plain_view() -> AnyView {
    Empty::new().style(|s| s.size(100.0, 20.0)).into_any()
}

/// Value 0 builds a view with a remove animation, every other value a plain one.
fn zero_leaves_slowly(v: u32) -> AnyView {
    if v == 0 { leaving_view() } else { plain_view() }
}

fn harness_for(root: TestRoot, view: AnyView) -> HeadlessHarness {
    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
    harness.rebuild();
    harness
}

/// Moves the clock past the remove animations and lets the passes settle.
fn past_the_animations(harness: &mut HeadlessHarness) {
    harness.advance_clock(DURATION * 2);
    harness.rebuild();
    harness.rebuild();
}

/// An effect in the current scope that counts its runs, rerun by `probe`.
fn counting_effect(probe: RwSignal<u32>, runs: &Rc<Cell<u32>>) {
    let runs = runs.clone();
    Effect::new(move |_| {
        probe.track();
        runs.set(runs.get() + 1);
    });
}

#[test]
#[serial]
fn a_replaced_view_with_a_remove_animation_stays_until_the_animation_ends() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let built = Built::default();
        let (view, parent_id) = parent(call, value, &built, zero_leaves_slowly);
        let mut harness = harness_for(root, view);
        let leaving = built.id(0);

        value.set(1);
        harness.rebuild();
        assert!(
            leaving.is_valid() && parent_id.children().contains(&leaving),
            "{call:?}: the replaced view is still in the tree"
        );
        assert!(
            leaving.get_layout_rect().height() > 0.0,
            "{call:?}: the replaced view is still laid out"
        );
        if built.was_built(1) {
            assert!(
                !parent_id.children().contains(&built.id(1)),
                "{call:?}: the new view is not yet attached"
            );
        }

        past_the_animations(&mut harness);
        assert!(!leaving.is_valid(), "{call:?}: the replaced view is gone");
        assert_eq!(
            parent_id.children(),
            vec![built.id(1)],
            "{call:?}: the new view is attached"
        );
    }
}

#[test]
#[serial]
fn with_no_remove_animation_a_rerun_replaces_at_once() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let built = Built::default();
        let (view, parent_id) = parent(call, value, &built, |_| plain_view());
        let mut harness = harness_for(root, view);
        let old = built.id(0);

        value.set(1);
        harness.rebuild();
        assert!(!old.is_valid(), "{call:?}: the old view is gone");
        assert_eq!(parent_id.children(), vec![built.id(1)], "{call:?}");
    }
}

#[test]
#[serial]
fn a_new_view_plays_its_create_animation_when_a_rerun_attaches_it() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let built = Built::default();
        let make = |_| {
            Empty::new()
                .style(|s| s.size(100.0, 20.0))
                .animation(create_animation)
                .into_any()
        };
        let (view, _) = parent(call, value, &built, make);
        let mut harness = harness_for(root, view);
        harness.advance_clock(DURATION / 2);
        harness.rebuild();
        assert_eq!(
            built.id(0).get_layout_rect().width(),
            100.0,
            "{call:?}: the first build plays no create animation"
        );

        value.set(1);
        harness.rebuild();
        harness.advance_clock(DURATION / 2);
        harness.rebuild();
        let width = built.id(1).get_layout_rect().width();
        assert!(
            (width - 50.0).abs() < 1.0,
            "{call:?}: the new view's create animation is half way, width {width}"
        );
    }
}

/// Values 0, 1, then 2 while 0's view is still leaving: 1's view never goes in and is
/// disposed, and 2's goes in when 0's animation ends.
#[test]
#[serial]
fn a_rerun_while_waiting_disposes_the_waiting_views_and_the_newest_go_in() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let probe = RwSignal::new(0);
        let runs = Rc::new(Cell::new(0));
        let built = Built::default();
        let make = {
            let runs = runs.clone();
            move |v| {
                if v == 1 {
                    counting_effect(probe, &runs);
                }
                zero_leaves_slowly(v)
            }
        };
        let (view, parent_id) = parent(call, value, &built, make);
        let mut harness = harness_for(root, view);
        let leaving = built.id(0);

        value.set(1);
        harness.rebuild();
        value.set(2);
        harness.rebuild();
        let waiting = built.id(1);
        assert!(!waiting.is_valid(), "{call:?}: value 1's view is disposed");
        let before = runs.get();
        probe.set(1);
        assert_eq!(
            runs.get(),
            before,
            "{call:?}: value 1's effect does not run after it is disposed"
        );
        assert!(
            parent_id.children().contains(&leaving),
            "{call:?}: value 0's view is still leaving"
        );
        if built.was_built(2) {
            assert!(
                !parent_id.children().contains(&built.id(2)),
                "{call:?}: value 2's view waits for value 0's to leave"
            );
        }

        past_the_animations(&mut harness);
        assert!(!leaving.is_valid(), "{call:?}: value 0's view is gone");
        assert_eq!(
            parent_id.children(),
            vec![built.id(2)],
            "{call:?}: value 2's view went in"
        );
    }
}

#[test]
#[serial]
fn removing_the_parent_during_a_wait_disposes_the_waiting_views() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let show = RwSignal::new(true);
        let probe = RwSignal::new(0);
        let runs = Rc::new(Cell::new(0));
        let built = Built::default();
        let make = {
            let runs = runs.clone();
            move |v| {
                if v == 1 {
                    counting_effect(probe, &runs);
                }
                zero_leaves_slowly(v)
            }
        };
        let (view, _) = parent(call, value, &built, make);
        let view = RefCell::new(Some(view));
        let outer = Stack::new().keyed_children(
            move || if show.get() { vec![0] } else { vec![] },
            |k| *k,
            move |_| view.borrow_mut().take().expect("the parent is built once"),
        );
        let mut harness = harness_for(root, outer.into_any());

        value.set(1);
        harness.rebuild();
        show.set(false);
        harness.rebuild();
        let waiting = built.id(1);
        assert!(!waiting.is_valid(), "{call:?}: the waiting view is gone");
        let before = runs.get();
        probe.set(1);
        assert_eq!(
            runs.get(),
            before,
            "{call:?}: the waiting view's effect does not run after"
        );
        past_the_animations(&mut harness);
    }
}

#[test]
#[serial]
fn a_remove_animation_on_a_descendant_holds_the_replacement() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let built = Built::default();
        let make = |v| {
            if v == 0 {
                Stack::new().children(leaving_view()).into_any()
            } else {
                plain_view()
            }
        };
        let (view, parent_id) = parent(call, value, &built, make);
        let mut harness = harness_for(root, view);
        let leaving = built.id(0);

        value.set(1);
        harness.rebuild();
        assert!(
            parent_id.children().contains(&leaving),
            "{call:?}: the replaced view stays while its child animates"
        );
        past_the_animations(&mut harness);
        assert!(!leaving.is_valid(), "{call:?}: then it goes");
    }
}

#[test]
#[serial]
fn a_remove_animation_that_loops_forever_does_not_hold_the_replacement() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let built = Built::default();
        let make = |v| {
            if v == 0 {
                Empty::new()
                    .style(|s| s.size(100.0, 20.0))
                    .animation(|a| remove_animation(a).repeat(true))
                    .into_any()
            } else {
                plain_view()
            }
        };
        let (view, parent_id) = parent(call, value, &built, make);
        let mut harness = harness_for(root, view);
        let old = built.id(0);

        value.set(1);
        harness.rebuild();
        assert!(!old.is_valid(), "{call:?}: replaced at once");
        assert_eq!(parent_id.children(), vec![built.id(1)], "{call:?}");
    }
}

#[test]
#[serial]
fn a_replaced_views_effects_run_until_it_is_removed() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let probe = RwSignal::new(0);
        let runs = Rc::new(Cell::new(0));
        let built = Built::default();
        let make = {
            let runs = runs.clone();
            move |v| {
                if v == 0 {
                    counting_effect(probe, &runs);
                }
                zero_leaves_slowly(v)
            }
        };
        let (view, _) = parent(call, value, &built, make);
        let mut harness = harness_for(root, view);

        value.set(1);
        harness.rebuild();
        let before = runs.get();
        probe.set(1);
        assert_eq!(
            runs.get(),
            before + 1,
            "{call:?}: the leaving view's effect still runs"
        );

        past_the_animations(&mut harness);
        let before = runs.get();
        probe.set(2);
        assert_eq!(
            runs.get(),
            before,
            "{call:?}: the removed view's effect does not run"
        );
    }
}

#[test]
#[serial]
fn one_calls_wait_does_not_delay_another_calls_rerun() {
    let root = TestRoot::new();
    let slow = RwSignal::new(0);
    let quick = RwSignal::new(0);
    let (slow_built, quick_built) = (Built::default(), Built::default());
    let (sb, qb) = (slow_built.clone(), quick_built.clone());
    let view = Stack::new()
        .stateful_children(
            move || slow.get(),
            move |v| vec![recorded(&sb, v, &zero_leaves_slowly)],
        )
        .stateful_children(
            move || quick.get(),
            move |v| vec![recorded(&qb, v, &|_| plain_view())],
        );
    let parent_id = view.view_id();
    let mut harness = harness_for(root, view.into_any());

    slow.set(1);
    harness.rebuild();
    quick.set(1);
    harness.rebuild();
    assert_eq!(
        parent_id.children(),
        vec![slow_built.id(0), quick_built.id(1)],
        "the quick call replaced its child while the slow one waits"
    );

    past_the_animations(&mut harness);
    assert_eq!(
        parent_id.children(),
        vec![slow_built.id(1), quick_built.id(1)]
    );
}

/// Each child's size, in order: the tree and layout the harness sees.
fn shape(parent_id: ViewId) -> Vec<(f64, f64, f64, f64)> {
    parent_id
        .children()
        .into_iter()
        .map(|c| {
            let r = c.get_layout_rect();
            (r.x0, r.y0, r.width(), r.height())
        })
        .collect()
}

#[test]
#[serial]
fn stateful_children_and_dynamic_container_give_the_same_tree_at_each_step() {
    let run = |call: Call| {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let built = Built::default();
        let make = |v: u32| {
            Empty::new()
                .style(move |s| s.size(100.0, 10.0 + v as f64))
                .animation(remove_animation)
                .animation(create_animation)
                .into_any()
        };
        let (view, parent_id) = parent(call, value, &built, make);
        let mut harness = harness_for(root, view);
        let mut steps = vec![shape(parent_id)];
        for (set, advance) in [
            (Some(1), DURATION / 2),
            (Some(2), DURATION / 4),
            (None, DURATION),
            (None, DURATION),
            (Some(3), DURATION * 2),
            (None, DURATION),
        ] {
            if let Some(v) = set {
                value.set(v);
            }
            harness.rebuild();
            steps.push(shape(parent_id));
            harness.advance_clock(advance);
            harness.rebuild();
            steps.push(shape(parent_id));
        }
        steps
    };
    assert_eq!(
        run(Call::StatefulChildren),
        run(Call::DynamicContainer),
        "the same view tree and layout at each step"
    );
}

/// A view that waited for others to leave is styled as a view that went in at once: here a
/// vertical stack's own column direction.
#[test]
#[serial]
fn a_view_that_waited_keeps_its_own_view_style() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let built = Built::default();
        let inner: Rc<RefCell<HashMap<u32, ViewId>>> = Rc::default();
        let make = {
            let inner = inner.clone();
            move |v| {
                let column = Stack::vertical().children((
                    Empty::new().style(|s| s.size(40.0, 10.0)),
                    Empty::new().style(|s| s.size(40.0, 10.0)),
                ));
                inner.borrow_mut().insert(v, column.view_id());
                let outer = Stack::new().children(column);
                if v == 0 {
                    outer.animation(remove_animation).into_any()
                } else {
                    outer.into_any()
                }
            }
        };
        let (view, _) = parent(call, value, &built, make);
        let mut harness = harness_for(root, view);

        value.set(1);
        harness.rebuild();
        past_the_animations(&mut harness);
        let column = inner.borrow()[&1];
        let ys: Vec<f64> = column
            .children()
            .iter()
            .map(|c| c.get_layout_rect().y0)
            .collect();
        assert_eq!(ys, vec![0.0, 10.0], "{call:?}: the stack is still a column");
    }
}

#[test]
#[serial]
fn a_descendant_of_a_new_view_plays_its_create_animation() {
    for old_leaves_slowly in [false, true] {
        for call in EVERY_CALL {
            let root = TestRoot::new();
            let value = RwSignal::new(0);
            let built = Built::default();
            let inner: Rc<RefCell<HashMap<u32, ViewId>>> = Rc::default();
            let make = {
                let inner = inner.clone();
                move |v| {
                    let animated = Empty::new()
                        .style(|s| s.size(100.0, 20.0))
                        .animation(create_animation);
                    inner.borrow_mut().insert(v, animated.view_id());
                    let outer = Stack::new().children(animated);
                    if v == 0 && old_leaves_slowly {
                        outer.animation(remove_animation).into_any()
                    } else {
                        outer.into_any()
                    }
                }
            };
            let (view, _) = parent(call, value, &built, make);
            let mut harness = harness_for(root, view);

            value.set(1);
            harness.rebuild();
            if old_leaves_slowly {
                past_the_animations(&mut harness);
            }
            harness.advance_clock(DURATION / 2);
            harness.rebuild();
            let width = inner.borrow()[&1].get_layout_rect().width();
            assert!(
                (width - 50.0).abs() < 1.0,
                "{call:?}, old view waited for: {old_leaves_slowly}: the descendant's create \
                 animation is half way, width {width}"
            );
        }
    }
}

#[test]
#[serial]
fn a_view_that_went_in_after_a_wait_is_replaced_like_any_other() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let probe = RwSignal::new(0);
        let runs = Rc::new(Cell::new(0));
        let built = Built::default();
        let make = {
            let runs = runs.clone();
            move |v: u32| {
                if v == 1 {
                    counting_effect(probe, &runs);
                }
                if v <= 1 { leaving_view() } else { plain_view() }
            }
        };
        let (view, parent_id) = parent(call, value, &built, make);
        let mut harness = harness_for(root, view);
        value.set(1);
        harness.rebuild();
        past_the_animations(&mut harness);
        let one = built.id(1);
        assert!(parent_id.children().contains(&one), "{call:?}: 1 went in");

        value.set(2);
        harness.rebuild();
        assert!(
            parent_id.children().contains(&one),
            "{call:?}: 1 stays while its remove animation plays"
        );
        past_the_animations(&mut harness);
        assert!(!one.is_valid(), "{call:?}: then 1 is removed");
        let before = runs.get();
        probe.set(probe.get_untracked() + 1);
        assert_eq!(runs.get(), before, "{call:?}: and its effect stops");
    }
}

#[test]
#[serial]
fn a_create_animation_that_loops_forever_is_not_started() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let built = Built::default();
        let make = |_| {
            Empty::new()
                .style(|s| s.size(100.0, 20.0))
                .animation(|a| create_animation(a).repeat(true))
                .into_any()
        };
        let (view, _) = parent(call, value, &built, make);
        let mut harness = harness_for(root, view);
        value.set(1);
        harness.rebuild();
        harness.advance_clock(DURATION / 2);
        harness.rebuild();
        let width = built.id(1).get_layout_rect().width();
        assert_eq!(
            width, 100.0,
            "{call:?}: the looping create animation is not started"
        );
    }
}

/// 40 by 20.
const WIDE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20" viewBox="0 0 40 20"><rect width="40" height="20"/></svg>"#;

#[test]
#[serial]
fn a_view_built_during_a_wait_gets_the_updates_it_sent_before_it_went_in() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let built = Built::default();
        let make = |v: u32| {
            if v == 0 {
                leaving_view()
            } else {
                Svg::new(WIDE_SVG).style(|s| s.width(40.0)).into_any()
            }
        };
        let (view, parent_id) = parent(call, value, &built, make);
        let mut harness = harness_for(root, view);
        value.set(1);
        harness.rebuild();
        past_the_animations(&mut harness);
        let svg = built.id(1);
        assert!(
            parent_id.children().contains(&svg),
            "{call:?}: the svg went in"
        );
        assert_eq!(
            harness.paint_record().draws_of(svg).count(),
            1,
            "{call:?}: the svg draws the content its constructor sent while it waited"
        );
    }
}

/// Value 0 leaves slowly; each other value is a `Stack` holding one `Empty`, recorded by value,
/// whose cleanup listener counts into `cleaned`.
#[allow(clippy::type_complexity)]
fn nested_views() -> (
    impl Fn(u32) -> AnyView + 'static,
    Rc<RefCell<HashMap<u32, ViewId>>>,
    Rc<Cell<u32>>,
) {
    let inner: Rc<RefCell<HashMap<u32, ViewId>>> = Rc::default();
    let cleaned = Rc::new(Cell::new(0));
    let (inner_in, cleaned_in) = (inner.clone(), cleaned.clone());
    let make = move |v: u32| {
        if v == 0 {
            return leaving_view();
        }
        let child = Empty::new().style(|s| s.size(10.0, 10.0));
        let cleaned = cleaned_in.clone();
        child
            .view_id()
            .add_cleanup_listener(Rc::new(move || cleaned.set(cleaned.get() + 1)));
        inner_in.borrow_mut().insert(v, child.view_id());
        Stack::new()
            .child(child)
            .style(|s| s.size(100.0, 20.0))
            .into_any()
    };
    (make, inner, cleaned)
}

#[test]
#[serial]
fn a_rerun_while_waiting_removes_the_waiting_views_descendants() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let built = Built::default();
        let (make, inner, cleaned) = nested_views();
        let (view, _) = parent(call, value, &built, make);
        let mut harness = harness_for(root, view);
        value.set(1);
        harness.rebuild();
        let child = inner.borrow()[&1];
        assert!(
            child.is_valid(),
            "{call:?}: the waiting view's child exists while it waits"
        );

        value.set(2);
        harness.rebuild();
        assert!(
            !child.is_valid(),
            "{call:?}: the dropped waiting view's child is removed"
        );
        assert_eq!(cleaned.get(), 1, "{call:?}: and its cleanup runs once");
    }
}

#[test]
#[serial]
fn removing_the_parent_during_a_wait_removes_the_waiting_views_descendants() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let show = RwSignal::new(true);
        let built = Built::default();
        let (make, inner, cleaned) = nested_views();
        let (view, _) = parent(call, value, &built, make);
        let view = RefCell::new(Some(view));
        let outer = Stack::new().keyed_children(
            move || if show.get() { vec![0] } else { vec![] },
            |k| *k,
            move |_| view.borrow_mut().take().expect("the parent is built once"),
        );
        let mut harness = harness_for(root, outer.into_any());
        value.set(1);
        harness.rebuild();
        let child = inner.borrow()[&1];
        assert!(
            child.is_valid(),
            "{call:?}: the waiting view's child exists while it waits"
        );

        show.set(false);
        harness.rebuild();
        assert!(
            !child.is_valid(),
            "{call:?}: the waiting view's child is removed with the parent"
        );
        assert_eq!(cleaned.get(), 1, "{call:?}: and its cleanup runs once");
    }
}

#[test]
#[serial]
fn closing_the_window_during_a_wait_removes_the_waiting_views() {
    for call in EVERY_CALL {
        let root = TestRoot::new();
        let value = RwSignal::new(0);
        let built = Built::default();
        let (make, inner, cleaned) = nested_views();
        let (view, _) = parent(call, value, &built, make);
        let mut harness = harness_for(root, view);
        value.set(1);
        harness.rebuild();
        let (waiting, child) = (built.id(1), inner.borrow()[&1]);
        assert!(waiting.is_valid() && child.is_valid(), "{call:?}: 1 waits");

        drop(harness);
        assert!(
            !waiting.is_valid(),
            "{call:?}: the waiting view goes with the window"
        );
        assert!(!child.is_valid(), "{call:?}: and its child");
        assert_eq!(cleaned.get(), 1, "{call:?}: whose cleanup runs once");
    }
}
