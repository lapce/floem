//! A `Stack` takes its children from `ParentView` calls, and each deprecated way to build a plain
//! container builds the tree its replacement builds.

use floem::AnyView;
use floem::headless::TestRoot;
use floem::prelude::*;
use floem::views::{Empty, Stack};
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
