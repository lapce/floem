//! Decorators turn a value into its view where they are called: a string or number becomes a
//! `Label`, a `NavigationStack` builder becomes the stack. A `NavigationStack` builds its routes
//! in a scope it owns, found from its place in the tree.

use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use floem::prelude::*;
use floem::reactive::{Context, Effect, Scope};
use floem::style::FontSize;
use floem::views::{Empty, Label, NavigationStack, Stack};
use floem_test::prelude::*;
use serial_test::serial;

fn styled(s: floem::style::Style) -> floem::style::Style {
    s.font_size(20.0).padding(5.0)
}

/// The text, font size and layout rect of `id`.
fn shown(harness: &HeadlessHarness, id: ViewId) -> (String, f64, floem::kurbo::Rect) {
    let name = View::debug_name(&**harness.get_view(id).borrow()).to_string();
    let size = harness.get_computed_style(id).get(FontSize);
    (name, size, harness.get_layout_rect(id))
}

/// The views `make` returns, a decorated value and `Label::new(value).style(styled)`, side by
/// side in two equal cells.
fn beside_label<IV: IntoView>(
    make: impl FnOnce() -> (IV, Label),
) -> (HeadlessHarness, ViewId, ViewId) {
    let root = TestRoot::new();
    let (decorated, plain) = make();
    let decorated = decorated.into_view();
    let decorated_id = decorated.id();
    let plain_id = plain.id();
    let cell = |s: floem::style::Style| s.size(200.0, 50.0);
    let view = Stack::new()
        .children((
            Stack::new().children(decorated).style(cell),
            Stack::new().children(plain).style(cell),
        ))
        .style(|s| s.flex_col());
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);
    harness.rebuild();
    (harness, decorated_id, plain_id)
}

fn assert_like_label<IV: IntoView>(at: &str, make: impl FnOnce() -> (IV, Label)) {
    let (harness, decorated, plain) = beside_label(make);
    let (d_name, d_size, d_rect) = shown(&harness, decorated);
    let (p_name, p_size, p_rect) = shown(&harness, plain);
    assert_eq!(d_name, p_name, "{at}: the same text");
    assert_eq!(d_size, 20.0, "{at}: the style applies");
    assert_eq!(d_size, p_size, "{at}: the same font size");
    assert_eq!(
        d_rect.size(),
        p_rect.size(),
        "{at}: the same layout size, {d_rect:?} against {p_rect:?}"
    );
    assert_eq!(d_rect.x0, p_rect.x0, "{at}: the same layout x");
}

#[test]
#[serial]
fn a_decorated_string_or_number_shows_as_a_label_with_the_style() {
    assert_like_label("&str", || {
        ("seven".style(styled), Label::new("seven").style(styled))
    });
    assert_like_label("String", || {
        (
            String::from("seven").style(styled),
            Label::new(String::from("seven")).style(styled),
        )
    });
    assert_like_label("i32", || {
        (7i32.style(styled), Label::new(7i32).style(styled))
    });
    assert_like_label("usize", || {
        (7usize.style(styled), Label::new(7usize).style(styled))
    });
}

#[test]
#[serial]
#[allow(deprecated)]
fn a_lazy_view_converts_to_a_label_on_its_own_id() {
    let root = TestRoot::new();
    let lazy = floem::LazyView::new("lazy");
    let id = lazy.id;
    let label = lazy.into_view();
    assert_eq!(label.id(), id, "the label has the lazy view's id");
    let harness = HeadlessHarness::new_with_size(root, label, 100.0, 50.0);
    assert!(
        View::debug_name(&**harness.get_view(id).borrow()).contains("lazy"),
        "it shows the text"
    );
}

/// A stack whose scope provides `42`, and its id.
fn providing_context() -> (Stack, ViewId) {
    let scope = Scope::current().create_child();
    scope.provide_context(42i32);
    let parent = Stack::new().style(|s| s.size(100.0, 100.0));
    let id = parent.view_id();
    id.set_scope(scope);
    (parent, id)
}

/// A route view that records the `i32` context it is built in.
fn recording(seen: &Rc<Cell<Option<i32>>>) -> impl Fn(u32) -> Empty + 'static {
    let seen = seen.clone();
    move |_| {
        seen.set(Context::get::<i32>());
        Empty::new()
    }
}

#[test]
#[serial]
fn a_navigation_stack_with_a_view_function_builds_routes_in_its_parents_context() {
    let root = TestRoot::new();
    let seen = Rc::new(Cell::new(None));
    let (parent, _) = providing_context();
    let stack = NavigationStack::new(vec![1u32]).view(recording(&seen));
    let _harness = HeadlessHarness::new_with_size(root, parent.children(stack), 100.0, 100.0);
    assert_eq!(seen.get(), Some(42), "the route sees its parent's context");
}

/// A route item that builds its own view, recording the `i32` context it is built in.
type SelfBuilding = Box<dyn Fn() -> Empty>;

#[test]
#[serial]
fn a_decorated_navigation_stack_builds_routes_in_its_parents_context() {
    for decorated in [false, true] {
        let root = TestRoot::new();
        let seen = Rc::new(Cell::new(None));
        let record = Rc::new(recording(&seen));
        let path = move || {
            let record = record.clone();
            [Box::new(move || record(0)) as SelfBuilding]
        };
        let (parent, _) = providing_context();
        let stack = NavigationStack::new(path).key(|_| 0u8);
        let view = if decorated {
            parent.children(stack.style(|s| s.size(50.0, 50.0)))
        } else {
            parent.children(stack)
        };
        let _harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        assert_eq!(
            seen.get(),
            Some(42),
            "decorated {decorated}: the route sees its parent's context"
        );
    }
}

/// A route view whose effect counts its runs, rerun by `probe`.
fn counting(probe: RwSignal<u32>, runs: &Rc<Cell<u32>>) -> impl Fn(u32) -> Empty + 'static {
    let runs = runs.clone();
    move |_| {
        let runs = runs.clone();
        Effect::new(move |_| {
            probe.track();
            runs.set(runs.get() + 1);
        });
        Empty::new()
    }
}

#[test]
#[serial]
fn a_navigation_stack_removed_on_its_own_stops_its_routes_effects() {
    let root = TestRoot::new();
    let probe = RwSignal::new(0);
    let runs = Rc::new(Cell::new(0));
    let stack = NavigationStack::new(vec![1u32]).view(counting(probe, &runs));
    let stack_id = stack.view_id();
    let parent = Stack::new().children(stack);
    let parent_id = parent.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);
    assert_eq!(runs.get(), 1, "the route was built");

    parent_id.request_remove_views(vec![stack_id]);
    harness.rebuild();
    probe.set(1);
    assert_eq!(runs.get(), 1, "the route's effect no longer runs");
}

#[test]
#[serial]
fn a_navigation_stack_removed_by_a_rerun_stops_its_routes_effects() {
    let root = TestRoot::new();
    let probe = RwSignal::new(0);
    let shown = RwSignal::new(true);
    let runs = Rc::new(Cell::new(0));
    let route = Rc::new(counting(probe, &runs));
    let view = Stack::new().children(move || {
        let route = route.clone();
        if shown.get() {
            NavigationStack::new(vec![1u32])
                .view(move |n| route(n))
                .into_any()
        } else {
            Empty::new().into_any()
        }
    });
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    assert_eq!(runs.get(), 1, "the route was built");

    shown.set(false);
    harness.rebuild();
    probe.set(1);
    assert_eq!(runs.get(), 1, "the route's effect no longer runs");
}

/// Runs `attach`, which must panic, and returns the panic's message.
fn panic_message(attach: impl FnOnce()) -> String {
    let payload = catch_unwind(AssertUnwindSafe(attach))
        .expect_err("attaching a view built under another root panics");
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .expect("the panic carries a message")
}

#[test]
#[serial]
fn a_decorated_string_built_in_a_children_closure_under_a_second_root_goes_in() {
    let _first = TestRoot::new();
    let second = TestRoot::new();
    let built = Rc::new(RefCell::new(Vec::new()));
    let record = built.clone();
    let view = Stack::new().children(move || {
        let label = "inside".style(styled).into_view();
        record.borrow_mut().push(label.id());
        label
    });
    let view_id = view.view_id();
    let mut harness = HeadlessHarness::new_with_size(second, view, 100.0, 100.0);
    harness.rebuild();
    let built = built.borrow();
    assert_eq!(built.len(), 1, "built once");
    assert_eq!(view_id.children(), *built, "the label went in");
}

#[test]
#[serial]
fn a_decorated_string_built_under_another_root_panics_in_the_children_call() {
    let _first = TestRoot::new();
    let parent = Stack::new();
    let parent_id = parent.view_id();
    let second = TestRoot::new();
    let message = panic_message(|| {
        let _ = parent.children("elsewhere".style(styled));
    });
    assert!(
        message.contains(&format!("{parent_id:?}")),
        "the message names the parent: {message}"
    );
    let _harness = HeadlessHarness::new_with_size(second, Empty::new(), 100.0, 100.0);
}

/// A value with a hand-written `IntoView`: the view type, its intermediate and the conversion
/// to it.
struct Badge(&'static str);

impl IntoView for Badge {
    type V = Label;
    type Intermediate = Label;

    fn into_intermediate(self) -> Self::Intermediate {
        Label::new(self.0)
    }
}

#[test]
#[serial]
fn a_hand_written_into_view_converts_and_decorates() {
    assert_like_label("Badge", || {
        (Badge("new").style(styled), Label::new("new").style(styled))
    });
}

fn leaving_slowly(a: floem::animate::Animation) -> floem::animate::Animation {
    a.run_on_remove(true)
        .initial_state(floem::animate::AnimStateCommand::Stop)
        .duration(std::time::Duration::from_millis(100))
        .keyframe(0, |f| f.style(|s| s.width(0.0)))
        .keyframe(100, |f| f.style(|s| s.width(100.0)))
}

#[test]
#[serial]
fn a_navigation_stack_built_while_another_view_leaves_builds_routes_in_the_context_above() {
    let root = TestRoot::new();
    let seen = Rc::new(Cell::new(None));
    let record = Rc::new(recording(&seen));
    let value = RwSignal::new(0);
    let (parent, _) = providing_context();
    let replacing = Stack::new().stateful_children(
        move || value.get(),
        move |v| {
            if v == 0 {
                Empty::new()
                    .style(|s| s.size(100.0, 20.0))
                    .animation(leaving_slowly)
                    .into_any()
            } else {
                let record = record.clone();
                NavigationStack::new(vec![1u32])
                    .view(move |n| record(n))
                    .into_any()
            }
        },
    );
    let mut harness =
        HeadlessHarness::new_with_size(root, parent.children(replacing), 100.0, 100.0);
    value.set(1);
    harness.rebuild();
    harness.advance_clock(std::time::Duration::from_millis(200));
    harness.rebuild();
    harness.rebuild();
    assert_eq!(seen.get(), Some(42), "the route sees the context above");
}

#[test]
#[serial]
fn routes_pushed_at_separate_navigations_share_the_stacks_routes_scope() {
    let root = TestRoot::new();
    let path = RwSignal::new(vec![1u32]);
    let parents: Rc<RefCell<Vec<Option<Scope>>>> = Rc::default();
    let record = parents.clone();
    let stack = NavigationStack::new(path).view(move |_| {
        record.borrow_mut().push(Scope::current().parent());
        Empty::new()
    });
    let mut harness = HeadlessHarness::new_with_size(root, stack, 100.0, 100.0);
    path.set(vec![1, 2]);
    harness.rebuild();
    path.set(vec![1, 2, 3]);
    harness.rebuild();
    let parents = parents.borrow();
    assert_eq!(parents.len(), 3, "three routes built");
    assert!(parents[0].is_some(), "a route's scope has a parent");
    assert!(
        parents.iter().all(|p| *p == parents[0]),
        "one routes scope: {parents:?}"
    );
}
