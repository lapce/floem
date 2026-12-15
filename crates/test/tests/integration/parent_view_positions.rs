//! Each `ParentView` call keeps its own children: in call order, through every update of any
//! call, removed from the view tree when the call drops them, and stopped with the parent.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use floem::headless::TestRoot;
use floem::prelude::*;
use floem::reactive::{Effect, Scope};
use floem::view::ParentView;
use floem::views::{Empty, Overlay, Stem};
use floem_test::prelude::*;
use serial_test::serial;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Method {
    Child,
    Children,
    DerivedChild,
    StatefulChild,
    DerivedChildren,
    KeyedChildren,
    /// `derived_children` whose closure returns one view.
    DerivedChildrenOne,
    StatefulChildren,
}

use Method::*;

const METHODS: [Method; 8] = [
    Child,
    Children,
    DerivedChild,
    StatefulChild,
    DerivedChildren,
    KeyedChildren,
    DerivedChildrenOne,
    StatefulChildren,
];

const REACTIVE: [Method; 6] = [
    DerivedChild,
    StatefulChild,
    DerivedChildren,
    KeyedChildren,
    DerivedChildrenOne,
    StatefulChildren,
];

const MANY: [Method; 3] = [DerivedChildren, KeyedChildren, StatefulChildren];

impl Method {
    fn reactive(self) -> bool {
        REACTIVE.contains(&self)
    }

    fn many(self) -> bool {
        MANY.contains(&self)
    }

    /// The counts a test steps a call through: grow, shrink, empty, refill for a call of
    /// many children; a new child each step for a call of one.
    fn steps(self) -> &'static [usize] {
        if self.many() { &[3, 1, 0, 2] } else { &[3, 4] }
    }
}

/// Every child the tests build, by `ViewId`: its tag, "<call>" or "<call>.<n>", and how often
/// an effect inside it has run.
#[derive(Clone)]
struct Tags {
    tags: Rc<RefCell<HashMap<ViewId, String>>>,
    runs: Rc<RefCell<HashMap<ViewId, usize>>>,
    /// Effects inside built children track this.
    tick: RwSignal<u32>,
}

impl Tags {
    fn new() -> Self {
        Self {
            tags: Rc::default(),
            runs: Rc::default(),
            tick: RwSignal::new(0),
        }
    }

    /// A child tagged `tag`, with an effect that tracks [`Self::tick`].
    fn view(&self, tag: String) -> Empty {
        let view = Empty::new();
        let id = view.view_id();
        self.tags.borrow_mut().insert(id, tag);
        let (runs, tick) = (self.runs.clone(), self.tick);
        Effect::new(move |_| {
            tick.get();
            *runs.borrow_mut().entry(id).or_default() += 1;
        });
        view
    }

    fn tag(&self, id: ViewId) -> String {
        self.tags
            .borrow()
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("untagged {id:?}"))
    }

    /// `parent`'s children's tags, in order.
    fn of(&self, parent: ViewId) -> Vec<String> {
        parent.children().into_iter().map(|c| self.tag(c)).collect()
    }

    /// How many children tagged for `call` have been built.
    fn builds(&self, call: &str) -> usize {
        self.tags
            .borrow()
            .values()
            .filter(|t| owner(t) == call)
            .count()
    }

    fn runs(&self, id: ViewId) -> usize {
        self.runs.borrow().get(&id).copied().unwrap_or(0)
    }
}

fn owner(tag: &str) -> &str {
    tag.split('.').next().unwrap_or(tag)
}

/// One `ParentView` call: its method, its name in tags, and the count it shows.
struct Call {
    method: Method,
    name: String,
    count: RwSignal<usize>,
}

impl Call {
    fn new(method: Method, name: &str, count: usize) -> Self {
        Self {
            method,
            name: name.to_string(),
            count: RwSignal::new(count),
        }
    }

    /// The tags of this call's children, in order, at its current count.
    fn expected(&self) -> Vec<String> {
        let name = &self.name;
        match self.method {
            Child | DerivedChild | StatefulChild | DerivedChildrenOne => vec![name.clone()],
            Children => vec![format!("{name}.0"), format!("{name}.1")],
            DerivedChildren | KeyedChildren | StatefulChildren => (0..self.count.get_untracked())
                .map(|i| format!("{name}.{i}"))
                .collect(),
        }
    }

    #[allow(deprecated)]
    fn add<P: ParentView>(&self, parent: P, tags: &Tags) -> P {
        let (t, name, count) = (tags.clone(), self.name.clone(), self.count);
        match self.method {
            Child => parent.child(t.view(name)),
            Children => parent.children([t.view(format!("{name}.0")), t.view(format!("{name}.1"))]),
            DerivedChild => parent.derived_child(move || {
                count.get();
                t.view(name.clone())
            }),
            StatefulChild => {
                parent.stateful_child(move || count.get(), move |_| t.view(name.clone()))
            }
            DerivedChildren => parent.derived_children(move || {
                (0..count.get())
                    .map(|i| t.view(format!("{name}.{i}")))
                    .collect::<Vec<_>>()
            }),
            KeyedChildren => parent.keyed_children(
                move || 0..count.get(),
                |i| *i,
                move |i| t.view(format!("{name}.{i}")),
            ),
            DerivedChildrenOne => parent.derived_children(move || {
                count.get();
                t.view(name.clone())
            }),
            StatefulChildren => parent.stateful_children(
                move || count.get(),
                move |n| {
                    (0..n)
                        .map(|i| t.view(format!("{name}.{i}")))
                        .collect::<Vec<_>>()
                },
            ),
        }
    }
}

/// `calls` on a new `Stem`, built in a harness: the harness and the stem's id.
fn build(calls: &[Call], tags: &Tags) -> (HeadlessHarness, ViewId) {
    let root = TestRoot::new();
    let stem = calls
        .iter()
        .fold(Stem::new(), |stem, call| call.add(stem, tags))
        .style(|s| s.size(100.0, 100.0));
    let id = stem.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, stem, 100.0, 100.0);
    harness.rebuild();
    (harness, id)
}

fn expected(calls: &[Call]) -> Vec<String> {
    calls.iter().flat_map(Call::expected).collect()
}

/// Steps each reactive call in `calls` through its counts. After the first build and after
/// each step: the children are in call order, and every child of the other calls is the same
/// view in the same order. Returns each failure.
fn step_through(calls: &[Call]) -> Vec<String> {
    let tags = Tags::new();
    let (mut harness, id) = build(calls, &tags);
    let mut failures = Vec::new();
    let in_order = |when: &str| {
        let (got, want) = (tags.of(id), expected(calls));
        (got != want).then(|| format!("{when}: {got:?}, expected {want:?}"))
    };
    failures.extend(in_order("after the first build"));
    for call in calls.iter().filter(|c| c.method.reactive()) {
        let others = || -> Vec<ViewId> {
            id.children()
                .into_iter()
                .filter(|&c| owner(&tags.tag(c)) != call.name)
                .collect()
        };
        for &n in call.method.steps() {
            let before = others();
            call.count.set(n);
            harness.rebuild();
            let when = format!("after {} ({:?}) went to {n}", call.name, call.method);
            failures.extend(in_order(&when));
            if others() != before {
                failures.push(format!(
                    "{when}: another call's children moved or were rebuilt"
                ));
            }
        }
    }
    failures
}

#[test]
#[serial]
fn every_pair_of_calls_keeps_its_children_in_call_order_through_each_update() {
    let mut failures = Vec::new();
    for a in METHODS {
        for b in METHODS {
            let between = [
                Call::new(Child, "s0", 0),
                Call::new(a, "a", 2),
                Call::new(Child, "s1", 0),
                Call::new(b, "b", 2),
                Call::new(Child, "s2", 0),
            ];
            let adjacent = [Call::new(a, "a", 2), Call::new(b, "b", 2)];
            for (layout, calls) in [
                ("between static children", &between[..]),
                ("adjacent", &adjacent[..]),
            ] {
                for failure in step_through(calls) {
                    failures.push(format!("{a:?} then {b:?}, {layout}: {failure}"));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[serial]
fn adjacent_empty_calls_that_refill_second_then_first_keep_call_order() {
    let mut failures = Vec::new();
    for a in MANY {
        for b in MANY {
            let tags = Tags::new();
            let calls = [Call::new(a, "a", 0), Call::new(b, "b", 0)];
            let (mut harness, id) = build(&calls, &tags);
            for call in [&calls[1], &calls[0]] {
                call.count.set(2);
                harness.rebuild();
                let (got, want) = (tags.of(id), expected(&calls));
                if got != want {
                    failures.push(format!(
                        "{a:?} then {b:?}, after {} refilled: {got:?}, expected {want:?}",
                        call.name
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[serial]
fn a_call_empty_at_the_first_build_fills_at_its_own_position() {
    let mut failures = Vec::new();
    for method in MANY {
        let tags = Tags::new();
        let calls = [
            Call::new(Child, "s0", 0),
            Call::new(method, "x", 0),
            Call::new(Child, "s1", 0),
        ];
        let (mut harness, id) = build(&calls, &tags);
        calls[1].count.set(2);
        harness.rebuild();
        let got = tags.of(id);
        if got != ["s0", "x.0", "x.1", "s1"] {
            failures.push(format!(
                "{method:?} filled after an empty first build: {got:?}"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[serial]
fn constructor_children_stay_before_each_reactive_calls_children() {
    let mut failures = Vec::new();
    for method in REACTIVE {
        let root = TestRoot::new();
        let tags = Tags::new();
        let call = Call::new(method, "x", 2);
        let overlay = call
            .add(Overlay::new(tags.view("o".to_string())), &tags)
            .style(|s| s.size(100.0, 100.0));
        let id = overlay.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, overlay, 100.0, 100.0);
        harness.rebuild();
        let mut check = |when: String| {
            let mut want = vec!["o".to_string()];
            want.extend(call.expected());
            let got = tags.of(id);
            if got != want {
                failures.push(format!("{method:?}, {when}: {got:?}, expected {want:?}"));
            }
        };
        check("after the first build".to_string());
        for &n in method.steps() {
            call.count.set(n);
            harness.rebuild();
            check(format!("after going to {n}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[serial]
fn each_child_a_call_drops_leaves_the_view_tree_and_stops_its_effects() {
    let mut failures = Vec::new();
    for method in REACTIVE {
        let tags = Tags::new();
        let calls = [Call::new(method, "x", 2)];
        let (mut harness, id) = build(&calls, &tags);
        let before = id.children();
        calls[0].count.set(if method.many() { 1 } else { 3 });
        harness.rebuild();
        let after = id.children();
        let dropped: Vec<ViewId> = before.into_iter().filter(|c| !after.contains(c)).collect();
        if dropped.is_empty() {
            failures.push(format!("{method:?}: the update dropped no child"));
        }
        let runs: Vec<usize> = dropped.iter().map(|&c| tags.runs(c)).collect();
        tags.tick.update(|t| *t += 1);
        harness.rebuild();
        for (&child, runs) in dropped.iter().zip(runs) {
            if child.is_valid() {
                failures.push(format!(
                    "{method:?}: dropped {} is still valid",
                    tags.tag(child)
                ));
            }
            if tags.runs(child) != runs {
                failures.push(format!(
                    "{method:?}: dropped {}'s effect still runs",
                    tags.tag(child)
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[serial]
fn a_child_removed_from_the_tree_stays_out_when_another_call_updates() {
    let tags = Tags::new();
    let calls = [Call::new(Child, "s", 0), Call::new(DerivedChildren, "x", 1)];
    let (mut harness, id) = build(&calls, &tags);
    let removed = id.children()[0];
    assert_eq!(tags.tag(removed), "s", "the static child comes first");
    id.request_remove_views(vec![removed]);
    harness.rebuild();
    calls[1].count.set(2);
    harness.rebuild();
    assert_eq!(tags.of(id), ["x.0", "x.1"], "after x went to 2");
}

/// `calls` on a `Stem` inside a root `Stem`, built, then the inner stem removed: the harness
/// and the tags.
fn removed_parent(calls: &[Call]) -> (HeadlessHarness, Tags) {
    let root_view = TestRoot::new();
    let tags = Tags::new();
    let parent = calls
        .iter()
        .fold(Stem::new(), |stem, call| call.add(stem, &tags));
    let parent_id = parent.view_id();
    let root = Stem::new().children(parent).style(|s| s.size(100.0, 100.0));
    let root_id = root.view_id();
    let mut harness = HeadlessHarness::new_with_size(root_view, root, 100.0, 100.0);
    harness.rebuild();
    assert!(
        !parent_id.children().is_empty(),
        "the parent was built with children"
    );
    root_id.request_remove_views(vec![parent_id]);
    harness.rebuild();
    assert!(!parent_id.is_valid(), "the parent was removed");
    (harness, tags)
}

#[test]
#[serial]
fn after_the_parents_removal_a_source_change_builds_no_child() {
    let mut failures = Vec::new();
    for method in REACTIVE {
        let calls = [Call::new(method, "x", 2)];
        let (mut harness, tags) = removed_parent(&calls);
        let builds = tags.builds("x");
        calls[0].count.set(3);
        harness.rebuild();
        if tags.builds("x") != builds {
            failures.push(format!(
                "{method:?}: {} children built",
                tags.builds("x") - builds
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[serial]
fn after_the_parents_removal_no_childs_effect_runs() {
    let mut failures = Vec::new();
    for calls in [
        vec![Call::new(DerivedChild, "x", 1)],
        vec![Call::new(StatefulChild, "x", 1)],
        vec![
            Call::new(DerivedChildren, "x", 1),
            Call::new(DerivedChildren, "y", 1),
        ],
        vec![
            Call::new(KeyedChildren, "x", 1),
            Call::new(KeyedChildren, "y", 1),
        ],
        vec![Call::new(DerivedChildrenOne, "x", 1)],
        vec![
            Call::new(StatefulChildren, "x", 1),
            Call::new(StatefulChildren, "y", 1),
        ],
    ] {
        let methods: Vec<Method> = calls.iter().map(|c| c.method).collect();
        let (mut harness, tags) = removed_parent(&calls);
        // Every child the calls built, including one a later call replaced in the list.
        let children: Vec<ViewId> = tags.tags.borrow().keys().copied().collect();
        let runs: Vec<usize> = children.iter().map(|&c| tags.runs(c)).collect();
        tags.tick.update(|t| *t += 1);
        harness.rebuild();
        for (&child, runs) in children.iter().zip(runs) {
            if tags.runs(child) != runs {
                failures.push(format!(
                    "{methods:?}: {}'s effect still runs",
                    tags.tag(child)
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[derive(Clone, Copy, Debug)]
enum ScopedCall {
    DerivedChildren,
    StatefulChildren,
    KeyedChildren,
}

const SCOPED_CALLS: [ScopedCall; 3] = [
    ScopedCall::DerivedChildren,
    ScopedCall::StatefulChildren,
    ScopedCall::KeyedChildren,
];

/// A view with a scope of its own, holding an effect on `probe`. `runs` gets one entry per
/// view built, counting its effect's runs.
fn scoped_child(probe: RwSignal<u32>, runs: Rc<RefCell<Vec<u32>>>) -> Empty {
    let build = {
        let mut runs = runs.borrow_mut();
        runs.push(0);
        runs.len() - 1
    };
    let scope = Scope::current().create_child();
    scope.enter(|| {
        Effect::new(move |_| {
            probe.get();
            runs.borrow_mut()[build] += 1;
        })
    });
    let view = Empty::new();
    view.view_id().set_scope(scope);
    view
}

/// An `Overlay`, whose own scope is set, with one `call` building a [`scoped_child`] per run
/// of `source`, inside a root `Stem`: the harness, the root's and the overlay's ids.
fn scoped_parent(
    call: ScopedCall,
    source: RwSignal<u32>,
    probe: RwSignal<u32>,
    runs: &Rc<RefCell<Vec<u32>>>,
) -> (HeadlessHarness, ViewId, ViewId) {
    let root_view = TestRoot::new();
    let overlay = Overlay::base();
    assert!(
        overlay.scope().is_some(),
        "an Overlay has a scope of its own"
    );
    let runs = runs.clone();
    let overlay = match call {
        ScopedCall::DerivedChildren => overlay.derived_children(move || {
            source.get();
            vec![scoped_child(probe, runs.clone())]
        }),
        ScopedCall::StatefulChildren => overlay.stateful_children(
            move || source.get(),
            move |_| vec![scoped_child(probe, runs.clone())],
        ),
        ScopedCall::KeyedChildren => overlay.keyed_children(
            move || [source.get()],
            |key| *key,
            move |_| scoped_child(probe, runs.clone()),
        ),
    };
    let overlay_id = overlay.view_id();
    let root = Stem::new()
        .children(overlay)
        .style(|s| s.size(100.0, 100.0));
    let root_id = root.view_id();
    let mut harness = HeadlessHarness::new_with_size(root_view, root, 100.0, 100.0);
    harness.rebuild();
    (harness, root_id, overlay_id)
}

#[test]
#[serial]
fn a_child_scope_a_call_replaces_stops_its_effects_under_a_parent_with_a_scope() {
    let mut failures = Vec::new();
    for call in SCOPED_CALLS {
        let (source, probe) = (RwSignal::new(0), RwSignal::new(0));
        let runs = Rc::new(RefCell::new(Vec::new()));
        let (mut harness, _, _) = scoped_parent(call, source, probe, &runs);
        source.set(1);
        harness.rebuild();
        probe.set(1);
        harness.rebuild();
        let runs = runs.borrow().clone();
        if runs != [1, 2] {
            failures.push(format!(
                "{call:?}: effect runs per child built {runs:?}, expected [1, 2]"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[serial]
fn after_the_parents_removal_no_child_scopes_effect_runs_under_a_parent_with_a_scope() {
    let mut failures = Vec::new();
    for call in SCOPED_CALLS {
        let (source, probe) = (RwSignal::new(0), RwSignal::new(0));
        let runs = Rc::new(RefCell::new(Vec::new()));
        let (mut harness, root_id, overlay_id) = scoped_parent(call, source, probe, &runs);
        root_id.request_remove_views(vec![overlay_id]);
        harness.rebuild();
        assert!(!overlay_id.is_valid(), "{call:?}: the overlay was removed");
        probe.set(1);
        harness.rebuild();
        let runs = runs.borrow().clone();
        if runs != [1] {
            failures.push(format!(
                "{call:?}: effect runs per child built {runs:?}, expected [1]"
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
