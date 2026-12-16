//! A `ViewRef` holds a view's id once the view exists, and is cleared when that view goes.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use floem::AnyView;
use floem::ViewId;
use floem::animate::{AnimStateCommand, Animation, Linear};
use floem::headless::TestRoot;
use floem::prelude::*;
use floem::reactive::Effect;
use floem::views::{Empty, Stack};
use floem_test::prelude::*;
use serial_test::serial;

const DURATION: Duration = Duration::from_millis(100);

fn remove_animation(a: Animation) -> Animation {
    a.run_on_remove(true)
        .initial_state(AnimStateCommand::Stop)
        .duration(DURATION)
        .keyframe(0, |f| f.style(|s| s.width(0.0)).ease(Linear))
        .keyframe(100, |f| f.style(|s| s.width(100.0)).ease(Linear))
}

fn harness_for(root: TestRoot, view: impl IntoView + 'static) -> HeadlessHarness {
    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
    harness.rebuild();
    harness
}

fn past_the_animations(harness: &mut HeadlessHarness) {
    harness.advance_clock(DURATION * 2);
    harness.rebuild();
    harness.rebuild();
}

/// A view shown while `show` is true, by a keyed call.
fn shown_while(show: RwSignal<bool>, view: impl Fn() -> AnyView + 'static) -> Stack {
    Stack::new().keyed_children(
        move || if show.get() { vec![0] } else { vec![] },
        |k| *k,
        move |_| view(),
    )
}

#[test]
#[serial]
fn a_new_ref_is_empty() {
    let _root = TestRoot::new();
    let r = ViewRef::new();
    assert_eq!(r.get_untracked(), None);
}

#[test]
#[serial]
fn a_ref_holds_the_id_of_the_view_it_is_set_on() {
    let _root = TestRoot::new();
    let r = ViewRef::new();
    let view = Empty::new().view_ref(r);
    assert_eq!(r.get_untracked(), Some(view.view_id()), "a view");

    let r = ViewRef::new();
    let label = "text".view_ref(r);
    assert_eq!(r.get_untracked(), Some(label.view_id()), "a string");
}

#[test]
#[serial]
fn a_ref_set_in_a_reactive_call_holds_the_built_views_id() {
    let root = TestRoot::new();
    let r = ViewRef::new();
    let built = Rc::new(Cell::new(None));
    let built_in = built.clone();
    let view = Stack::new().children(move || {
        let view = Empty::new().view_ref(r);
        built_in.set(Some(view.view_id()));
        view
    });
    let _harness = harness_for(root, view);
    assert!(built.get().is_some(), "the call built its view");
    assert_eq!(r.get_untracked(), built.get());
}

#[test]
#[serial]
fn removing_the_view_clears_its_ref() {
    let root = TestRoot::new();
    let r = ViewRef::new();
    let show = RwSignal::new(true);
    let view = shown_while(show, move || Empty::new().view_ref(r).into_any());
    let mut harness = harness_for(root, view);
    assert!(r.get_untracked().is_some(), "set while shown");
    show.set(false);
    harness.rebuild();
    assert_eq!(r.get_untracked(), None, "cleared when removed");
}

#[test]
#[serial]
fn removing_an_ancestor_clears_its_ref() {
    let root = TestRoot::new();
    let r = ViewRef::new();
    let show = RwSignal::new(true);
    let view = shown_while(show, move || {
        Stack::new()
            .children(Stack::new().children(Empty::new().view_ref(r)))
            .into_any()
    });
    let mut harness = harness_for(root, view);
    assert!(r.get_untracked().is_some(), "set while shown");
    show.set(false);
    harness.rebuild();
    assert_eq!(r.get_untracked(), None, "cleared with its ancestor");
}

#[test]
#[serial]
fn a_children_rerun_replacing_the_view_clears_its_ref() {
    let root = TestRoot::new();
    let r = ViewRef::new();
    let with_ref = RwSignal::new(true);
    let view = Stack::new().children(move || {
        if with_ref.get() {
            Empty::new().view_ref(r).into_any()
        } else {
            Empty::new().into_any()
        }
    });
    let mut harness = harness_for(root, view);
    assert!(r.get_untracked().is_some(), "set by the first run");
    with_ref.set(false);
    harness.rebuild();
    assert_eq!(
        r.get_untracked(),
        None,
        "cleared when the rerun replaces the view"
    );
}

/// A `children` closure building one view with `r` for each value of `value`; a view built for
/// 0 has a remove animation when `slow`. Returns the call's view and the ids built, by value.
fn rebuilt_with_ref(
    value: RwSignal<u32>,
    r: ViewRef,
    slow: bool,
) -> (Stack, Rc<std::cell::RefCell<Vec<ViewId>>>) {
    let built: Rc<std::cell::RefCell<Vec<ViewId>>> = Rc::default();
    let built_in = built.clone();
    let view = Stack::new().children(move || {
        let v = value.get();
        let view = Empty::new().style(|s| s.size(100.0, 20.0));
        let view = if slow && v == 0 {
            view.animation(remove_animation).into_any()
        } else {
            view.into_any()
        }
        .view_ref(r);
        built_in.borrow_mut().push(view.view_id());
        view
    });
    (view, built)
}

#[test]
#[serial]
fn after_a_rerun_the_ref_holds_the_new_view() {
    for slow in [false, true] {
        let root = TestRoot::new();
        let r = ViewRef::new();
        let value = RwSignal::new(0);
        let (view, built) = rebuilt_with_ref(value, r, slow);
        let mut harness = harness_for(root, view);
        value.set(1);
        harness.rebuild();
        let new = *built.borrow().last().expect("the rerun built a view");
        assert_eq!(
            r.get_untracked(),
            Some(new),
            "slow {slow}: the new view, at once"
        );
        past_the_animations(&mut harness);
        let old = built.borrow()[0];
        assert!(!old.is_valid(), "slow {slow}: the old view is gone");
        assert_eq!(
            r.get_untracked(),
            Some(new),
            "slow {slow}: removing the old view leaves the new one's id"
        );
    }
}

#[test]
#[serial]
fn removing_the_parent_while_a_new_view_waits_clears_its_ref() {
    let root = TestRoot::new();
    let r = ViewRef::new();
    let value = RwSignal::new(0);
    let show = RwSignal::new(true);
    let (call, built) = rebuilt_with_ref(value, r, true);
    let call = std::cell::RefCell::new(Some(call));
    let view = shown_while(show, move || {
        call.borrow_mut()
            .take()
            .expect("the parent is built once")
            .into_any()
    });
    let mut harness = harness_for(root, view);
    value.set(1);
    harness.rebuild();
    let waiting = *built.borrow().last().expect("the rerun built a view");
    assert_eq!(r.get_untracked(), Some(waiting), "the waiting view's id");

    show.set(false);
    harness.rebuild();
    assert!(!waiting.is_valid(), "the waiting view is disposed");
    assert_eq!(r.get_untracked(), None, "and its ref cleared");
}

#[test]
#[serial]
fn an_effect_reading_a_ref_reruns_when_it_is_set_and_cleared() {
    let root = TestRoot::new();
    let r = ViewRef::new();
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen_in = seen.clone();
    Effect::new(move |_| seen_in.borrow_mut().push(r.get()));
    let show = RwSignal::new(true);
    let view = shown_while(show, move || Empty::new().view_ref(r).into_any());
    let mut harness = harness_for(root, view);
    let id = r.get_untracked().expect("set");
    show.set(false);
    harness.rebuild();
    assert_eq!(*seen.borrow(), vec![None, Some(id), None]);
}

#[test]
#[serial]
fn focus_through_a_ref_focuses_the_view() {
    let root = TestRoot::new();
    let r = ViewRef::new();
    let view = Stack::new().children(
        Empty::new()
            .style(|s| s.size(10.0, 10.0).focusable())
            .view_ref(r),
    );
    let mut harness = harness_for(root, view);
    let id = r.get_untracked().expect("set");
    id.request_focus();
    harness.rebuild();
    assert!(harness.is_focused(id), "the view the ref holds is focused");
}
