//! The per-frame cost of the semantics tree while a platform adapter is active: a
//! `TreeUpdates` call and its apply to an `accesskit_consumer::Tree` that holds the previous
//! frame's tree, as every adapter does on the UI thread. Each frame's change and its update
//! passes run outside the measured time.
//!
//! The window holds 5,001 views: 4,999 labels in a scroll view, a checkbox and a text editor
//! with a 1 MB document.

use std::hint::black_box;
use std::time::{Duration, Instant};

use accesskit_consumer::{NodeRef, Tree, TreeChangeHandler as ChangeHandler};
use criterion::{Criterion, criterion_group, criterion_main};
use floem::ViewId;
use floem::accessibility::TreeUpdates;
use floem::headless::{HeadlessHarness, TestRoot};
use floem::prelude::*;
use floem::ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
use floem::views::{Checkbox, Scroll, TextEditor};

const LABELS: usize = 4_999;
const DOCUMENT_BYTES: usize = 1 << 20;

/// A frame's change, given the harness and the frame's index.
type Change<'a> = dyn Fn(&mut HeadlessHarness, u64) + 'a;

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

struct Scene {
    harness: HeadlessHarness,
    checkbox: ViewId,
    editor: ViewId,
}

fn scene() -> Scene {
    let root = TestRoot::new();
    let labels: Vec<_> = (0..LABELS)
        .map(|i| Label::new(format!("row {i}")).style(|s| s.height(20.0)))
        .collect();
    let checkbox = Checkbox::new_rw(RwSignal::new(false))
        .label(|| "Wrap")
        .into_view();
    let checkbox_id = checkbox.id();
    let editor = TextEditor::new(document()).style(|s| s.size(400.0, 560.0));
    let editor_id = editor.id();
    let view = Stack::new().children((
        Scroll::new(Stack::vertical().children(labels)).style(|s| s.size(400.0, 600.0)),
        Stack::new()
            .children((checkbox, editor))
            .style(|s| s.flex_col()),
    ));
    let mut harness = HeadlessHarness::new_with_size(root, view, 800.0, 600.0);
    harness.set_painting(false);
    harness.rebuild();
    Scene {
        harness,
        checkbox: checkbox_id,
        editor: editor_id,
    }
}

fn centre(view: ViewId) -> (f64, f64) {
    let rect = view.get_visual_rect_no_clip();
    ((rect.x0 + rect.x1) / 2.0, (rect.y0 + rect.y1) / 2.0)
}

/// Times `iters` stream calls and applies, running `change(harness, i)` and a frame before each.
fn stream_frames(
    harness: &mut HeadlessHarness,
    stream: &mut TreeUpdates,
    tree: &mut Tree,
    iters: u64,
    mut change: impl FnMut(&mut HeadlessHarness, u64),
) -> Duration {
    let mut total = Duration::ZERO;
    for i in 0..iters {
        change(harness, i);
        harness.rebuild();
        let start = Instant::now();
        let update = stream.next_update();
        tree.update_and_process_changes(update, &mut IgnoreChanges);
        total += start.elapsed();
    }
    total
}

/// Prints how many nodes one frame of `change` sends.
fn report(
    name: &str,
    harness: &mut HeadlessHarness,
    stream: &mut TreeUpdates,
    tree: &mut Tree,
    mut change: impl FnMut(&mut HeadlessHarness, u64),
) {
    change(harness, 0);
    harness.rebuild();
    let update = stream.next_update();
    eprintln!("{name}: {} nodes sent", update.nodes.len());
    tree.update_and_process_changes(update, &mut IgnoreChanges);
    change(harness, 1);
    harness.rebuild();
    tree.update_and_process_changes(stream.next_update(), &mut IgnoreChanges);
}

fn accessibility_tree(c: &mut Criterion) {
    let Scene {
        mut harness,
        checkbox,
        editor,
    } = scene();
    let root = harness.root_id();

    c.bench_function("first full tree", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                let start = Instant::now();
                let mut stream = TreeUpdates::new(root);
                let tree = Tree::new(stream.next_update(), true);
                total += start.elapsed();
                black_box(tree);
            }
            total
        })
    });

    let mut stream = TreeUpdates::new(root);
    let first = stream.next_update();
    eprintln!("tree of {} nodes", first.nodes.len());
    let mut tree = Tree::new(first, true);
    let (x, y) = centre(editor);
    harness.click(x, y);
    harness.rebuild();
    tree.update_and_process_changes(stream.next_update(), &mut IgnoreChanges);

    let no_change = |_: &mut HeadlessHarness, _: u64| {};
    let scroll = |h: &mut HeadlessHarness, i: u64| {
        if i.is_multiple_of(2) {
            h.scroll_down(200.0, 300.0, 20.0);
        } else {
            h.scroll_up(200.0, 300.0, 20.0);
        }
    };
    let typing = |h: &mut HeadlessHarness, i: u64| {
        if i.is_multiple_of(2) {
            h.type_text("x");
        } else {
            h.key_press(
                Key::Named(NamedKey::Backspace),
                Code::Backspace,
                Modifiers::empty(),
            );
        }
    };
    let toggle = |h: &mut HeadlessHarness, _: u64| {
        let (x, y) = centre(checkbox);
        h.click(x, y);
    };
    let cases: [(&str, &Change<'_>); 4] = [
        ("stream: no change", &no_change),
        ("stream: one-line wheel scroll", &scroll),
        ("stream: one character typed", &typing),
        ("stream: checkbox toggled", &toggle),
    ];
    for (name, change) in cases {
        report(name, &mut harness, &mut stream, &mut tree, change);
        c.bench_function(name, |b| {
            b.iter_custom(|iters| {
                stream_frames(&mut harness, &mut stream, &mut tree, iters, change)
            })
        });
    }
    black_box(&tree);
}

criterion_group!(benches, accessibility_tree);
criterion_main!(benches);
