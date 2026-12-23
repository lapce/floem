//! Benchmarks for results arriving from other threads, each at sizes 1, 10, 100 and 1,000: values
//! of `Scope::create_sender` delivered at one idle, and a channel's values reaching a
//! `ChannelSignal`.
//!
//! Each measured body is an `#[inline(never)]` function named `measured_*`, so callgrind can
//! count only the measured work with `--toggle-collect='*measured_*'`. Every value is queued
//! before the measured delivery starts. Each bench checks once, before it is measured, that
//! one delivery receives every value.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

use criterion::{BatchSize, BenchmarkId, Criterion, criterion_group, criterion_main};
use floem::headless::{HeadlessHarness, TestRoot};
use floem::prelude::*;
use floem::reactive::{ChannelSignal, Effect, Scope, deliveries};
use floem::views::Empty;

const SIZES: [usize; 4] = [1, 10, 100, 1000];

fn harness() -> HeadlessHarness {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(root, Empty::new(), 100.0, 100.0);
    harness.set_painting(false);
    harness
}

/// Makes `n` senders whose handlers count their runs, and calls each from a worker thread, joined
/// before this returns.
fn queue_ext_actions(n: usize, runs: &Rc<Cell<usize>>) {
    let actions: Vec<_> = (0..n)
        .map(|_| {
            let runs = runs.clone();
            Scope::current().create_sender(move |value: usize| {
                std::hint::black_box(value);
                runs.set(runs.get() + 1);
            })
        })
        .collect();
    std::thread::spawn(move || {
        for (value, action) in actions.into_iter().enumerate() {
            action(value);
        }
    })
    .join()
    .expect("the worker thread");
}

#[inline(never)]
fn measured_deliver(harness: &mut HeadlessHarness) {
    harness.settle().unwrap();
}

fn bench_ext_actions(c: &mut Criterion) {
    let mut group = c.benchmark_group("n_ext_actions_at_one_idle");
    group.sample_size(10);
    for n in SIZES {
        let mut harness = harness();
        let runs = Rc::new(Cell::new(0));
        let mut checked = false;
        group.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, &n| {
            if !checked {
                queue_ext_actions(n, &runs);
                measured_deliver(&mut harness);
                assert_eq!(
                    runs.replace(0),
                    n,
                    "one idle hands over each of the {n} values"
                );
                checked = true;
            }
            b.iter_batched(
                || queue_ext_actions(n, &runs),
                |()| measured_deliver(&mut harness),
                BatchSize::PerIteration,
            )
        });
    }
    group.finish();
}

/// Makes a `ChannelSignal`, counting the values its reader sees, and sends it `n` values from a
/// worker thread. floem's receiving thread cannot be joined, so this waits until it has queued the
/// values and the channel's end.
fn queue_channel_values(n: usize, seen: &Rc<Cell<usize>>) {
    let (sender, receiver) = sync_channel(0);
    let signal = ChannelSignal::new(receiver);
    {
        let seen = seen.clone();
        Effect::new(move |_| {
            if signal.get().is_some() {
                seen.set(seen.get() + 1);
            }
        });
    }
    std::thread::spawn(move || {
        for value in 0..n {
            sender.send(value).expect("floem's receiving thread");
        }
    })
    .join()
    .expect("the worker thread");
    let started = Instant::now();
    while deliveries::waiting() < n + 1 {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the receiving thread hangs"
        );
        std::thread::yield_now();
    }
}

fn bench_channel_signal(c: &mut Criterion) {
    let mut group = c.benchmark_group("channel_signal_receiving_n_values");
    group.sample_size(10);
    for n in SIZES {
        let mut harness = harness();
        let seen = Rc::new(Cell::new(0));
        let mut checked = false;
        group.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, &n| {
            if !checked {
                queue_channel_values(n, &seen);
                measured_deliver(&mut harness);
                assert_eq!(
                    seen.replace(0),
                    n,
                    "one settle delivers each of the {n} values"
                );
                checked = true;
            }
            b.iter_batched(
                || queue_channel_values(n, &seen),
                |()| measured_deliver(&mut harness),
                BatchSize::PerIteration,
            )
        });
    }
    group.finish();
}

criterion_group!(benches, bench_ext_actions, bench_channel_signal);
criterion_main!(benches);
