//! Scrolling a virtual stack by steps of less than a row and of several, with each way to give
//! the sizes of its items.

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use floem::headless::{HeadlessHarness, TestRoot};
use floem::prelude::*;

#[derive(Clone, Copy, Debug)]
enum Sizing {
    Measured,
    Fixed,
    PerItem,
}

fn scrolled(rows: usize, sizing: Sizing) -> HeadlessHarness {
    let root = TestRoot::new();
    let stack = VirtualStack::with_view(
        move || 0..rows,
        |_| Empty::new().style(|s| s.size(100.0, 20.0).flex_shrink(0.0_f32)),
    );
    let stack = match sizing {
        Sizing::Measured => stack,
        Sizing::Fixed => stack.item_size_fixed(|| 20.0),
        Sizing::PerItem => stack.item_size_fn(|_| 20.0),
    };
    let view = Scroll::new(stack).style(|s| s.size(100.0, 400.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 400.0);
    harness.rebuild();
    harness
}

fn bench_scroll(c: &mut Criterion) {
    let mut group = c.benchmark_group("virtual_stack_scroll");
    for rows in [1_000, 10_000] {
        for sizing in [Sizing::Measured, Sizing::Fixed, Sizing::PerItem] {
            let mut harness = scrolled(rows, sizing);
            let id = BenchmarkId::new(format!("{sizing:?}"), rows);
            group.bench_function(id, |b| {
                b.iter(|| {
                    for by in [7.0, 7.0, 130.0, -7.0, -7.0, -130.0] {
                        harness.scroll_down(50.0, 50.0, by);
                    }
                })
            });
        }
    }
    group.finish();
}

criterion_group!(benches, bench_scroll);
criterion_main!(benches);
