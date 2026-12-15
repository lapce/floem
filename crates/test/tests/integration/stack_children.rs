//! A `Stack` takes its children from `ParentView` calls, and each deprecated way to build a plain
//! container builds the tree its replacement builds.

use floem::headless::TestRoot;
use floem::kurbo::Rect;
use floem::prelude::*;
use floem::taffy::FlexDirection;
#[allow(deprecated)]
use floem::views::{Container, Empty, Stack, StackExt, dyn_stack, dyn_view};
use floem::{AnyView, ViewId};
use floem_test::prelude::*;
use serial_test::serial;

/// `n` empty views, the i-th `10 * (i + 1)` wide, so their rects show their order.
fn sized(n: usize) -> Vec<Empty> {
    (0..n)
        .map(|i| Empty::new().style(move |s| s.size(10.0 * (i + 1) as f64, 10.0)))
        .collect()
}

#[test]
#[serial]
#[allow(deprecated)]
fn a_vec_of_views_sent_with_update_state_leaves_a_stacks_children() {
    let root = TestRoot::new();
    let stack = Stack::from_iter(sized(2));
    let id = stack.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, stack, 100.0, 100.0);
    harness.rebuild();
    let before = id.children();
    assert_eq!(before.len(), 2, "the stack was built with two children");
    let replacement: Vec<AnyView> = sized(3).into_iter().map(IntoView::into_any).collect();
    id.update_state(replacement);
    harness.rebuild();
    assert_eq!(
        id.children(),
        before,
        "a Vec of views sent with update_state replaced the stack's children"
    );
}

fn three() -> (Empty, Empty, Empty) {
    let mut views = sized(3).into_iter();
    let mut next = || views.next().unwrap();
    (next(), next(), next())
}

fn one() -> Empty {
    sized(1).pop().unwrap()
}

/// Rects in pre-order, each with its child count.
type Tree = Vec<(Rect, usize)>;

/// `id`'s rect and those of its descendants, in pre-order, each with its child count.
fn tree(harness: &HeadlessHarness, id: ViewId) -> Tree {
    let mut out = vec![(harness.get_layout_rect(id), id.children().len())];
    for child in id.children() {
        out.extend(tree(harness, child));
    }
    out
}

/// The tree `build` makes as a window's root, once built and again after `after_build`
/// and an update.
fn trees(build: impl FnOnce(RwSignal<usize>) -> AnyView) -> (Tree, Tree) {
    let root = TestRoot::new();
    let source = RwSignal::new(2);
    let view = build(source);
    let id = view.id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    let built = tree(&harness, id);
    source.set(3);
    harness.rebuild();
    (built, tree(&harness, id))
}

/// `deprecated` builds the tree `replacement` builds, and the same tree again after their
/// source changes.
fn assert_same_tree(
    deprecated: impl FnOnce(RwSignal<usize>) -> AnyView,
    replacement: impl FnOnce(RwSignal<usize>) -> AnyView,
) {
    let (deprecated, replacement) = (trees(deprecated), trees(replacement));
    assert!(
        deprecated.0.len() > 1,
        "the tree under test has children: {deprecated:?}"
    );
    assert_eq!(deprecated.0, replacement.0, "built");
    assert_eq!(deprecated.1, replacement.1, "after the source changed");
}

#[test]
#[serial]
fn each_constructor_takes_its_children_from_parent_view_calls_in_call_order() {
    type Constructor = (&'static str, fn() -> Stack);
    let constructors: [Constructor; 4] = [
        ("new", Stack::new),
        ("horizontal", Stack::horizontal),
        ("vertical", Stack::vertical),
        ("with_id", || Stack::with_id(ViewId::new())),
    ];
    for (name, constructor) in constructors {
        let root = TestRoot::new();
        let (a, b, c) = three();
        let expected = vec![a.view_id(), b.view_id(), c.view_id()];
        let stack = constructor().children((a, b)).children(c);
        let id = stack.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, stack, 200.0, 200.0);
        harness.rebuild();
        assert_eq!(id.children(), expected, "Stack::{name}");
    }
}

#[test]
#[serial]
fn with_id_builds_the_stack_on_the_id_it_is_given() {
    let _root = TestRoot::new();
    let id = ViewId::new();
    assert_eq!(Stack::with_id(id).view_id(), id);
}

/// Whether the children of the stack `build` makes sit in a row (`true`) or a column (`false`).
fn lays_out_in_a_row(build: fn() -> Stack) -> bool {
    let root = TestRoot::new();
    let stack = build().children(three());
    let id = stack.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, stack, 200.0, 200.0);
    harness.rebuild();
    let rects: Vec<Rect> = id
        .children()
        .into_iter()
        .map(|child| harness.get_layout_rect(child))
        .collect();
    let row = rects
        .windows(2)
        .all(|w| w[0].x1 <= w[1].x0 && w[0].y0 == w[1].y0);
    let column = rects
        .windows(2)
        .all(|w| w[0].y1 <= w[1].y0 && w[0].x0 == w[1].x0);
    assert!(
        row != column,
        "children neither a row nor a column: {rects:?}"
    );
    row
}

#[test]
#[serial]
fn horizontal_and_vertical_lay_out_a_row_and_a_column_that_a_style_overrides() {
    assert!(lays_out_in_a_row(Stack::horizontal), "horizontal");
    assert!(!lays_out_in_a_row(Stack::vertical), "vertical");
    assert!(
        !lays_out_in_a_row(|| Stack::horizontal().style(|s| s.flex_col())),
        "horizontal styled as a column"
    );
    assert!(
        lays_out_in_a_row(|| Stack::vertical().style(|s| s.flex_row())),
        "vertical styled as a row"
    );
}

#[test]
#[serial]
fn a_mapped_iterator_is_a_list_of_children() {
    let root = TestRoot::new();
    let count = RwSignal::new(2);
    let stack = Stack::new()
        .children((0..3).map(|_| Empty::new()))
        .derived_children(move || (0..count.get()).map(|_| Empty::new()));
    let id = stack.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, stack, 200.0, 200.0);
    harness.rebuild();
    assert_eq!(id.children().len(), 3 + 2, "built");
    count.set(4);
    harness.rebuild();
    assert_eq!(
        id.children().len(),
        3 + 4,
        "after the derived source went to 4"
    );
}

/// One view, `10 * n` wide.
fn sized_by(n: usize) -> Empty {
    Empty::new().style(move |s| s.size(10.0 * n as f64, 10.0))
}

#[test]
#[serial]
#[allow(deprecated)]
fn container_new_builds_what_stack_new_children_builds() {
    assert_same_tree(
        |_| Container::new(one()).into_any(),
        |_| Stack::new().children(one()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn container_with_id_builds_what_stack_with_id_children_builds() {
    assert_same_tree(
        |_| Container::with_id(ViewId::new(), one()).into_any(),
        |_| Stack::with_id(ViewId::new()).children(one()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn container_derived_builds_what_stack_new_derived_children_builds() {
    assert_same_tree(
        |n| Container::derived(move || sized_by(n.get())).into_any(),
        |n| {
            Stack::new()
                .derived_children(move || sized_by(n.get()))
                .into_any()
        },
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn the_container_method_builds_what_stack_new_children_builds() {
    assert_same_tree(
        |_| one().container().into_any(),
        |_| Stack::new().children(one()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn the_container_function_builds_what_stack_new_children_builds() {
    assert_same_tree(
        |_| floem::views::container(one()).into_any(),
        |_| Stack::new().children(one()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn stack_from_iter_builds_what_stack_new_children_builds() {
    assert_same_tree(
        |_| Stack::from_iter(sized(3)).into_any(),
        |_| Stack::new().children(sized(3)).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn horizontal_from_iter_builds_what_horizontal_children_builds() {
    assert_same_tree(
        |_| Stack::horizontal_from_iter(sized(3)).into_any(),
        |_| Stack::horizontal().children(sized(3)).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn vertical_from_iter_builds_what_vertical_children_builds() {
    assert_same_tree(
        |_| Stack::vertical_from_iter(sized(3)).into_any(),
        |_| Stack::vertical().children(sized(3)).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn from_iter_with_id_and_a_direction_builds_what_with_id_children_with_that_direction_builds() {
    assert_same_tree(
        |_| {
            Stack::from_iter_with_id(ViewId::new(), sized(3), Some(FlexDirection::Column))
                .into_any()
        },
        |_| {
            Stack::with_id(ViewId::new())
                .children(sized(3))
                .style(|s| s.flex_direction(FlexDirection::Column))
                .into_any()
        },
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn from_iter_with_id_builds_what_with_id_children_builds() {
    assert_same_tree(
        |_| Stack::from_iter_with_id(ViewId::new(), sized(3), None).into_any(),
        |_| Stack::with_id(ViewId::new()).children(sized(3)).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn dyn_view_builds_what_stack_new_derived_children_builds() {
    assert_same_tree(
        |n| dyn_view(move || sized_by(n.get())).into_any(),
        |n| {
            Stack::new()
                .derived_children(move || sized_by(n.get()))
                .into_any()
        },
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn dyn_stack_builds_what_stack_new_keyed_children_builds() {
    assert_same_tree(
        |n| dyn_stack(move || 0..n.get(), |i| *i, |i| sized_by(i + 1)).into_any(),
        |n| {
            Stack::new()
                .keyed_children(move || 0..n.get(), |i| *i, |i| sized_by(i + 1))
                .into_any()
        },
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn a_tuples_stack_builds_what_stack_new_children_with_that_direction_builds() {
    assert_same_tree(
        |_| ViewTuple::stack(three(), FlexDirection::Column).into_any(),
        |_| {
            Stack::new()
                .children(three())
                .style(|s| s.flex_direction(FlexDirection::Column))
                .into_any()
        },
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn a_tuples_v_stack_builds_what_vertical_children_builds() {
    assert_same_tree(
        |_| three().v_stack().into_any(),
        |_| Stack::vertical().children(three()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn a_tuples_h_stack_builds_what_horizontal_children_builds() {
    assert_same_tree(
        |_| three().h_stack().into_any(),
        |_| Stack::horizontal().children(three()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn an_iterators_stack_builds_what_stack_new_children_with_that_direction_builds() {
    assert_same_tree(
        |_| StackExt::stack(sized(3), FlexDirection::Column).into_any(),
        |_| {
            Stack::new()
                .children(sized(3))
                .style(|s| s.flex_direction(FlexDirection::Column))
                .into_any()
        },
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn an_iterators_v_stack_builds_what_vertical_children_builds() {
    assert_same_tree(
        |_| sized(3).v_stack().into_any(),
        |_| Stack::vertical().children(sized(3)).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn an_iterators_h_stack_builds_what_horizontal_children_builds() {
    assert_same_tree(
        |_| sized(3).h_stack().into_any(),
        |_| Stack::horizontal().children(sized(3)).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn the_stack_function_builds_what_stack_new_children_builds() {
    assert_same_tree(
        |_| floem::views::stack(three()).into_any(),
        |_| Stack::new().children(three()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn the_h_stack_function_builds_what_horizontal_children_builds() {
    assert_same_tree(
        |_| floem::views::h_stack(three()).into_any(),
        |_| Stack::horizontal().children(three()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn the_v_stack_function_builds_what_vertical_children_builds() {
    assert_same_tree(
        |_| floem::views::v_stack(three()).into_any(),
        |_| Stack::vertical().children(three()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn stack_from_iter_function_builds_what_stack_new_children_builds() {
    assert_same_tree(
        |_| floem::views::stack_from_iter(sized(3)).into_any(),
        |_| Stack::new().children(sized(3)).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn h_stack_from_iter_function_builds_what_horizontal_children_builds() {
    assert_same_tree(
        |_| floem::views::h_stack_from_iter(sized(3)).into_any(),
        |_| Stack::horizontal().children(sized(3)).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn v_stack_from_iter_function_builds_what_vertical_children_builds() {
    assert_same_tree(
        |_| floem::views::v_stack_from_iter(sized(3)).into_any(),
        |_| Stack::vertical().children(sized(3)).into_any(),
    );
}
