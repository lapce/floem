//! Retained painting: which views a change marks for repainting, and which
//! views a retained paint pass replays instead of painting.
//!
//! The headless renderer cannot replay anything, so these tests force
//! retained passes and observe the traversal's decisions through
//! `get_replay_attempts` (every replay then falls back to painting).

use floem::ViewId;
use floem::headless::{HeadlessHarness, TestRoot};
use floem::paint::{
    clear_paint_order, enable_paint_order_tracking, force_retained_paint_for_tests,
    get_replay_attempts,
};
use floem::prelude::*;
use floem::views::{Container, Empty, Stack};

/// root ─ stack ─ a
///              └ b
///      └ c
struct Tree {
    harness: HeadlessHarness,
    stack: ViewId,
    a: ViewId,
    b: ViewId,
    c: ViewId,
}

impl Tree {
    fn new() -> Self {
        let root = TestRoot::new();
        let a = Empty::new().style(|s| s.size(10.0, 10.0));
        let b = Empty::new().style(|s| s.size(10.0, 10.0));
        let (a_id, b_id) = (a.view_id(), b.view_id());
        let stack = Stack::new((a, b)).style(|s| s.size(50.0, 20.0));
        let stack_id = stack.view_id();
        let c = Empty::new().style(|s| s.size(10.0, 10.0));
        let c_id = c.view_id();
        let view = Container::new(Stack::new((stack, c))).style(|s| s.size(100.0, 100.0));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        force_retained_paint_for_tests(true);
        enable_paint_order_tracking();
        harness.rebuild();
        // The first frame paints (and keeps) everything.
        harness.paint();
        Self {
            harness,
            stack: stack_id,
            a: a_id,
            b: b_id,
            c: c_id,
        }
    }

    /// Replay attempts of the next frame, in paint order.
    fn frame(&mut self) -> Vec<ViewId> {
        self.harness.process_update_no_paint();
        clear_paint_order();
        self.harness.paint();
        get_replay_attempts()
    }
}

#[test]
fn painting_clears_the_flags() {
    let tree = Tree::new();
    for id in [tree.stack, tree.a, tree.b, tree.c] {
        assert_eq!(id.paint_dirty_flags(), (false, false));
    }
}

#[test]
fn a_request_paint_marks_the_view_and_its_ancestors_only() {
    let tree = Tree::new();
    tree.a.request_paint();
    assert_eq!(tree.a.paint_dirty_flags(), (true, false));
    assert_eq!(tree.stack.paint_dirty_flags(), (false, true));
    assert_eq!(tree.b.paint_dirty_flags(), (false, false));
    assert_eq!(tree.c.paint_dirty_flags(), (false, false));
}

#[test]
fn update_state_and_style_requests_mark_the_view() {
    let tree = Tree::new();
    tree.b.update_state(());
    assert_eq!(tree.b.paint_dirty_flags(), (true, false));
    assert_eq!(tree.stack.paint_dirty_flags(), (false, true));

    let mut tree = Tree::new();
    tree.c
        .request_style(floem::style::recalc::StyleReason::full_recalc());
    assert_eq!(tree.c.paint_dirty_flags(), (true, false));
    assert!(
        tree.frame().contains(&tree.stack),
        "the clean branch replays"
    );
}

#[test]
fn a_clean_frame_replays_the_clean_subtrees_of_the_root() {
    let mut tree = Tree::new();
    let attempts = tree.frame();
    assert!(attempts.contains(&tree.stack), "{attempts:?}");
    assert!(attempts.contains(&tree.c), "{attempts:?}");
}

#[test]
fn a_dirty_leaf_repaints_its_path_and_replays_its_siblings() {
    let mut tree = Tree::new();
    tree.a.request_paint();
    let attempts = tree.frame();
    assert!(
        !attempts.contains(&tree.a),
        "the dirty view paints: {attempts:?}"
    );
    assert!(
        !attempts.contains(&tree.stack),
        "its parent paints: {attempts:?}"
    );
    assert!(
        attempts.contains(&tree.b),
        "its sibling replays: {attempts:?}"
    );
    assert!(
        attempts.contains(&tree.c),
        "the other branch replays: {attempts:?}"
    );
    // Painting cleared the marks.
    assert_eq!(tree.a.paint_dirty_flags(), (false, false));
    assert_eq!(tree.stack.paint_dirty_flags(), (false, false));
}

#[test]
fn a_hover_change_marks_the_hovered_view() {
    let mut tree = Tree::new();
    tree.harness.pointer_move(5.0, 5.0);
    assert!(
        tree.a.paint_dirty_flags().0 || tree.stack.paint_dirty_flags().0,
        "a hovered view is marked"
    );
}
