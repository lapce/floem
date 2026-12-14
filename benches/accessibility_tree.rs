//! The per-frame cost of the semantics tree while a platform adapter is active: building the
//! full tree, and applying it to an `accesskit_consumer::Tree` that holds the previous frame's
//! tree, as every adapter does on the UI thread.
//!
//! The window holds 5,000 views: 4,999 labels in a scroll view and a text editor with a 1 MB
//! document.

use std::hint::black_box;

use accesskit_consumer::{NodeRef, Tree, TreeChangeHandler as ChangeHandler};
use criterion::{Criterion, criterion_group, criterion_main};
use floem::accessibility::tree_update;
use floem::headless::{HeadlessHarness, TestRoot};
use floem::prelude::*;
use floem::views::{Scroll, text_editor};

const LABELS: usize = 4_999;
const DOCUMENT_BYTES: usize = 1 << 20;

struct IgnoreChanges;

impl ChangeHandler for IgnoreChanges {
    fn node_added(&mut self, _: &NodeRef) {}
    fn node_updated(&mut self, _: &NodeRef, _: &NodeRef) {}
    fn focus_moved(&mut self, _: Option<&NodeRef>, _: Option<&NodeRef>) {}
    fn node_removed(&mut self, _: &NodeRef) {}
}

fn document() -> String {
    let line = "The quick brown fox jumps over the lazy dog, again and again and again.\n";
    line.repeat(DOCUMENT_BYTES / line.len() + 1)[..DOCUMENT_BYTES].to_string()
}

fn window() -> HeadlessHarness {
    let root = TestRoot::new();
    let labels: Vec<_> = (0..LABELS)
        .map(|i| Label::new(format!("row {i}")).style(|s| s.height(20.0)))
        .collect();
    let view = Stack::new((
        Scroll::new(Stack::vertical_from_iter(labels)).style(|s| s.size(400.0, 600.0)),
        text_editor(document()).style(|s| s.size(400.0, 600.0)),
    ));
    let mut harness = HeadlessHarness::new_with_size(root, view, 800.0, 600.0);
    harness.rebuild();
    harness
}

fn accessibility_tree(c: &mut Criterion) {
    let harness = window();
    let root = harness.root_id();
    let nodes = tree_update(root).nodes.len();
    eprintln!("tree of {nodes} nodes");

    c.bench_function("tree build", |b| b.iter(|| black_box(tree_update(root))));

    let mut tree = Tree::new(tree_update(root), true);
    c.bench_function("tree build and apply", |b| {
        b.iter(|| {
            let update = tree_update(root);
            tree.update_and_process_changes(update, &mut IgnoreChanges);
        })
    });
    black_box(&tree);
}

criterion_group!(benches, accessibility_tree);
criterion_main!(benches);
