//! Benchmarks for style computation in Floem.
//!
//! These benchmarks measure the performance of:
//! - Style computation for views with simple styles (first-pass, cold cache)
//! - Restyling views with identical styles (warm cache, cache-hit path)
//! - Style resolution with nested views (inheritance)
//! - Style computation with many property types
//! - Inherited property updates (graduated propagation)
//! - Restyling with stable inherited context (cache validation path)

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use floem::headless::{HeadlessHarness, TestRoot};
use floem::prelude::*;
use floem::style::Background;
use floem::views::{Decorators, Empty, Stack};

/// Create N views with identical styles (good candidate for caching).
fn create_identical_styled_views(n: usize) -> impl IntoView {
    let children: Vec<_> = (0..n)
        .map(|_| {
            Empty::new().style(|s| {
                s.size(20.0, 20.0)
                    .background(palette::css::CORAL)
                    .padding(2.0)
                    .margin(1.0)
            })
        })
        .collect();

    Stack::new()
        .children(children)
        .style(|s| s.size(400.0, 400.0))
}

/// Create N views with different styles (no caching opportunity).
fn create_different_styled_views(n: usize) -> impl IntoView {
    // Pick from a set of distinct colors
    let colors = [
        palette::css::RED,
        palette::css::BLUE,
        palette::css::GREEN,
        palette::css::YELLOW,
        palette::css::PURPLE,
        palette::css::ORANGE,
        palette::css::PINK,
        palette::css::CYAN,
        palette::css::LIME,
        palette::css::TEAL,
    ];

    let children: Vec<_> = (0..n)
        .map(|i| {
            let color = colors[i % colors.len()];
            Empty::new().style(move |s| {
                s.size(20.0, 20.0)
                    .background(color)
                    .padding((i % 10) as f32)
            })
        })
        .collect();

    Stack::new()
        .children(children)
        .style(|s| s.size(400.0, 400.0))
}

/// Create a deep nested tree (tests inheritance).
fn create_deep_styled_tree(depth: usize) -> Stack {
    if depth == 0 {
        Stack::new()
            .children(Empty::new().style(|s| s.size(10.0, 10.0).background(palette::css::GOLD)))
            .style(|s| s.size(20.0, 20.0))
    } else {
        Stack::new()
            .children(create_deep_styled_tree(depth - 1))
            .style(|s| s.size_full().padding(1.0))
    }
}

/// Create views with complex styles (many properties).
fn create_complex_styled_views(n: usize) -> impl IntoView {
    let children: Vec<_> = (0..n)
        .map(|_| {
            Empty::new().style(|s| {
                s.size(50.0, 50.0)
                    .background(palette::css::LIGHT_BLUE)
                    .padding(5.0)
                    .margin(3.0)
                    .border(1.0)
                    .border_color(palette::css::GRAY)
                    .border_radius(4.0)
            })
        })
        .collect();

    Stack::new()
        .children(children)
        .style(|s| s.size(500.0, 500.0))
}

/// First-pass style computation with identical styles (cold cache).
fn bench_identical_styles(c: &mut Criterion) {
    let mut group = c.benchmark_group("style_computation_identical");

    for size in [10, 50, 100, 200].iter() {
        group.bench_with_input(
            BenchmarkId::new("create_and_compute", size),
            size,
            |b, &size| {
                b.iter(|| {
                    let root = TestRoot::new();
                    let view = create_identical_styled_views(size);
                    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
                    harness.set_painting(false);
                    black_box(harness.root_id());
                });
            },
        );
    }

    // Restyle with warm cache — the primary cache use case.
    // Views have hover selectors so request_style(Hover) triggers needs_resolve_nested_maps.
    for size in [10, 50, 100, 200].iter() {
        group.bench_with_input(BenchmarkId::new("restyle", size), size, |b, &size| {
            let root = TestRoot::new();
            let views: Vec<_> = (0..size)
                .map(|_| {
                    Empty::new().style(|s| {
                        s.size(20.0, 20.0)
                            .background(palette::css::CORAL)
                            .padding(2.0)
                            .margin(1.0)
                            .hover(|s| s.background(palette::css::LIGHT_CORAL))
                    })
                })
                .collect();
            let ids: Vec<_> = views.iter().map(|v| v.view_id()).collect();
            let container = Stack::new().children(views).style(|s| s.size(400.0, 400.0));
            let mut harness = HeadlessHarness::new_with_size(root, container, 400.0, 400.0);
            harness.set_painting(false);

            b.iter(|| {
                for id in &ids {
                    id.request_style(floem::style::recalc::StyleReason::with_selector(
                        floem::style::StyleSelector::Hover,
                    ));
                }
                harness.recompute_styles();
                black_box(harness.root_id());
            });
        });
    }

    group.finish();
}

fn bench_different_styles(c: &mut Criterion) {
    let mut group = c.benchmark_group("style_computation_different");

    for size in [10, 50, 100, 200].iter() {
        group.bench_with_input(
            BenchmarkId::new("create_and_compute", size),
            size,
            |b, &size| {
                b.iter(|| {
                    let root = TestRoot::new();
                    let view = create_different_styled_views(size);
                    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
                    harness.set_painting(false);
                    black_box(harness.root_id());
                });
            },
        );
    }

    group.finish();
}

fn bench_deep_nesting(c: &mut Criterion) {
    let mut group = c.benchmark_group("style_computation_deep");

    for depth in [5, 10, 20, 30].iter() {
        group.bench_with_input(
            BenchmarkId::new("create_and_compute", depth),
            depth,
            |b, &depth| {
                b.iter(|| {
                    let root = TestRoot::new();
                    let view = create_deep_styled_tree(depth);
                    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
                    harness.set_painting(false);
                    black_box(harness.root_id());
                });
            },
        );
    }

    group.finish();
}

fn bench_complex_styles(c: &mut Criterion) {
    let mut group = c.benchmark_group("style_computation_complex");

    for size in [10, 50, 100].iter() {
        group.bench_with_input(
            BenchmarkId::new("create_and_compute", size),
            size,
            |b, &size| {
                b.iter(|| {
                    let root = TestRoot::new();
                    let view = create_complex_styled_views(size);
                    let mut harness = HeadlessHarness::new_with_size(root, view, 500.0, 500.0);
                    harness.set_painting(false);
                    black_box(harness.root_id());
                });
            },
        );
    }

    group.finish();
}

/// Measures Style::clone() + property read — does NOT involve style computation or caching.
fn bench_style_clone_and_read(c: &mut Criterion) {
    let mut group = c.benchmark_group("style_clone_and_read");

    // Setup: create views once
    let root = TestRoot::new();
    let views: Vec<_> = (0..100)
        .map(|_| {
            Empty::new().style(|s| {
                s.size(20.0, 20.0)
                    .background(palette::css::CORAL)
                    .padding(2.0)
            })
        })
        .collect();

    let ids: Vec<_> = views.iter().map(|v| v.view_id()).collect();
    let container = Stack::new().children(views).style(|s| s.size(400.0, 400.0));
    let mut harness = HeadlessHarness::new_with_size(root, container, 400.0, 400.0);
    harness.set_painting(false);

    group.bench_function("clone_and_read_100_views", |b| {
        b.iter(|| {
            for id in &ids {
                let style = harness.get_computed_style(*id);
                black_box(style.get(Background));
            }
        });
    });

    group.finish();
}

/// Benchmark re-styling existing views (the use case where cache helps).
///
/// This simulates what happens when interaction state changes (hover, focus, etc.)
/// and views need to be re-styled. With caching, identical style inputs should
/// hit the cache and avoid redundant computation.
fn bench_restyle_views(c: &mut Criterion) {
    let mut group = c.benchmark_group("restyle_views");

    let size = 200;

    // Setup: create views once with identical styles
    let root = TestRoot::new();
    let views: Vec<_> = (0..size)
        .map(|_| {
            Empty::new().style(|s| {
                s.size(20.0, 20.0)
                    .background(palette::css::CORAL)
                    .padding(2.0)
                    .margin(1.0)
            })
        })
        .collect();

    let ids: Vec<_> = views.iter().map(|v| v.view_id()).collect();
    let container = Stack::new().children(views).style(|s| s.size(400.0, 400.0));
    let mut harness = HeadlessHarness::new_with_size(root, container, 400.0, 400.0);
    harness.set_painting(false);

    group.bench_function("request_and_recompute_200", |b| {
        b.iter(|| {
            // Request style recomputation for all views
            for id in &ids {
                id.request_style(floem::style::recalc::StyleReason::with_selector(
                    floem::style::StyleSelector::Hover,
                ));
            }
            // Process the style recomputation
            harness.recompute_styles();
            black_box(harness.root_id());
        });
    });

    group.finish();
}

/// Benchmark re-styling views with hover styles (selector resolution).
///
/// This tests the full selector resolution path where views have conditional
/// styles that depend on interaction state.
fn bench_restyle_with_selectors(c: &mut Criterion) {
    let mut group = c.benchmark_group("restyle_with_selectors");

    let size = 200;

    // Setup: create views with hover styles
    let root = TestRoot::new();
    let views: Vec<_> = (0..size)
        .map(|_| {
            Empty::new().style(|s| {
                s.size(20.0, 20.0)
                    .background(palette::css::CORAL)
                    .hover(|s| s.background(palette::css::LIGHT_CORAL))
                    .active(|s| s.background(palette::css::DARK_RED))
            })
        })
        .collect();

    let ids: Vec<_> = views.iter().map(|v| v.view_id()).collect();
    let container = Stack::new().children(views).style(|s| s.size(400.0, 400.0));
    let mut harness = HeadlessHarness::new_with_size(root, container, 400.0, 400.0);
    harness.set_painting(false);

    group.bench_function("with_hover_active_200", |b| {
        b.iter(|| {
            // Request style recomputation for all views
            for id in &ids {
                id.request_style(floem::style::recalc::StyleReason::with_selector(
                    floem::style::StyleSelector::Hover,
                ));
            }
            // Process the style recomputation
            harness.recompute_styles();
            black_box(harness.root_id());
        });
    });

    group.finish();
}

/// Benchmark inherited prop updates (the use case where graduated propagation helps).
///
/// This tests the scenario where an ancestor sets an inherited prop and descendants
/// use it. When the prop updates, views without selectors can use the inherited-only
/// fast path instead of full selector resolution.
fn bench_inherited_prop_updates(c: &mut Criterion) {
    use floem::peniko::Color;
    use floem::prop;

    // Define an inherited prop for this benchmark
    prop!(
        pub BenchInheritedColor: Color { inherited } = palette::css::BLACK
    );

    let mut group = c.benchmark_group("inherited_prop_updates");

    // Benchmark: deep hierarchy with inherited prop
    for depth in [5, 10, 20].iter() {
        group.bench_with_input(
            BenchmarkId::new("deep_hierarchy", depth),
            depth,
            |b, &depth| {
                let color_signal = RwSignal::new(palette::css::RED);

                fn create_deep_with_inherited(depth: usize) -> Stack {
                    if depth == 0 {
                        Stack::new()
                            .children(Empty::new().style(|s| s.size(10.0, 10.0)))
                            .style(|s| s.size(20.0, 20.0))
                    } else {
                        Stack::new()
                            .children(create_deep_with_inherited(depth - 1))
                            .style(|s| s.size_full().padding(1.0))
                    }
                }

                let root = TestRoot::new();
                let view = Stack::new()
                    .children(create_deep_with_inherited(depth))
                    .style(move |s| {
                        s.size(200.0, 200.0)
                            .set(BenchInheritedColor, color_signal.get())
                    });

                let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
                harness.set_painting(false);

                b.iter(|| {
                    // Toggle the inherited prop
                    color_signal.update(|c| {
                        *c = if *c == palette::css::RED {
                            palette::css::BLUE
                        } else {
                            palette::css::RED
                        };
                    });
                    harness.rebuild();
                    black_box(harness.root_id());
                });
            },
        );
    }

    // Benchmark: wide hierarchy (many siblings) with inherited prop
    for width in [10, 50, 100].iter() {
        group.bench_with_input(
            BenchmarkId::new("wide_hierarchy", width),
            width,
            |b, &width| {
                let color_signal = RwSignal::new(palette::css::RED);

                let root = TestRoot::new();
                let children: Vec<_> = (0..width)
                    .map(|_| Empty::new().style(|s| s.size(20.0, 20.0)))
                    .collect();

                let view = Stack::new().children(children).style(move |s| {
                    s.size(400.0, 400.0)
                        .set(BenchInheritedColor, color_signal.get())
                });

                let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
                harness.set_painting(false);

                b.iter(|| {
                    color_signal.update(|c| {
                        *c = if *c == palette::css::RED {
                            palette::css::BLUE
                        } else {
                            palette::css::RED
                        };
                    });
                    harness.rebuild();
                    black_box(harness.root_id());
                });
            },
        );
    }

    group.finish();
}

/// Benchmark inherited prop updates for views WITH selectors.
///
/// This tests views that have hover/active selectors which cannot use the
/// inherited-only fast path and must do full style resolution.
fn bench_inherited_with_selectors(c: &mut Criterion) {
    use floem::peniko::Color;
    use floem::prop;
    use floem::style::Style;

    prop!(
        pub BenchInheritedColor2: Color { inherited } = palette::css::BLACK
    );

    trait BenchColorExt2 {
        fn with_bench_color2(self) -> Self
        where
            Self: Sized;
    }

    impl BenchColorExt2 for Style {
        fn with_bench_color2(self) -> Self {
            self.with::<BenchInheritedColor2>(|s, c| s.background(c.map(|c| c)))
        }
    }

    let mut group = c.benchmark_group("inherited_with_selectors");

    for width in [10, 50].iter() {
        group.bench_with_input(
            BenchmarkId::new("with_hover_selectors", width),
            width,
            |b, &width| {
                let color_signal = RwSignal::new(palette::css::RED);

                let test_root = TestRoot::new();
                // Views with hover selector - cannot use inherited-only fast path
                let children: Vec<_> = (0..width)
                    .map(|_| {
                        Empty::new().style(|s| {
                            s.size(20.0, 20.0)
                                .with_bench_color2()
                                .hover(|s| s.border(1.0))
                        })
                    })
                    .collect();

                let view = Stack::new().children(children).style(move |s| {
                    s.size(400.0, 400.0)
                        .set(BenchInheritedColor2, color_signal.get())
                });

                let mut harness = HeadlessHarness::new_with_size(test_root, view, 400.0, 400.0);
                harness.set_painting(false);

                b.iter(|| {
                    color_signal.update(|c| {
                        *c = if *c == palette::css::RED {
                            palette::css::BLUE
                        } else {
                            palette::css::RED
                        };
                    });
                    harness.rebuild();
                    black_box(harness.root_id());
                });
            },
        );
    }

    group.finish();
}

/// Benchmark restyling with stable inherited context (cache validation path).
///
/// Children have hover selectors that trigger full style resolution, but the
/// inherited context from the parent is unchanged. This is the ideal case for
/// cache hits — same base style, same interaction state, same inherited context.
fn bench_inherited_stable_context(c: &mut Criterion) {
    let mut group = c.benchmark_group("inherited_stable_context");

    for width in [10, 50, 100].iter() {
        group.bench_with_input(
            BenchmarkId::new("hover_restyle", width),
            width,
            |b, &width| {
                let root = TestRoot::new();
                let children: Vec<_> = (0..width)
                    .map(|_| {
                        Empty::new().style(|s| {
                            s.size(20.0, 20.0)
                                .background(palette::css::CORAL)
                                .hover(|s| s.background(palette::css::LIGHT_CORAL))
                        })
                    })
                    .collect();
                let ids: Vec<_> = children.iter().map(|v| v.view_id()).collect();
                let view = Stack::new()
                    .children(children)
                    .style(|s| s.size(400.0, 400.0));
                let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
                harness.set_painting(false);

                b.iter(|| {
                    for id in &ids {
                        id.request_style(floem::style::recalc::StyleReason::with_selector(
                            floem::style::StyleSelector::Hover,
                        ));
                    }
                    harness.recompute_styles();
                    black_box(harness.root_id());
                });
            },
        );
    }

    group.finish();
}

criterion_group!(
    benches,
    bench_identical_styles,
    bench_different_styles,
    bench_deep_nesting,
    bench_complex_styles,
    bench_style_clone_and_read,
    bench_restyle_views,
    bench_restyle_with_selectors,
    bench_inherited_prop_updates,
    bench_inherited_with_selectors,
    bench_inherited_stable_context,
);
criterion_main!(benches);
