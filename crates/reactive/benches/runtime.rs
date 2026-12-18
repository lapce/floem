//! Benchmarks for the reactive runtime's hot paths, each at sizes 1, 10, 100 and 1,000.
//!
//! Each measured body is an `#[inline(never)]` function named `measured_*`, so callgrind can
//! count only the measured work with `--toggle-collect='*measured_*'`. Each bench checks once,
//! before it is measured, that one iteration does the work it names.
//!
//! A `measured_*` function defines no closure: code generic over one carries the function's
//! name in its symbol, matches the pattern, and toggles collection off.

use std::cell::Cell;
use std::hint::black_box;
use std::rc::Rc;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use floem_reactive::{
    Effect, Emitter, Memo, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate,
};

const SIZES: [usize; 4] = [1, 10, 100, 1000];

/// Counts calls.
#[derive(Clone, Default)]
struct Counter(Rc<Cell<usize>>);

impl Counter {
    fn add(&self) {
        self.0.set(self.0.get() + 1);
    }

    fn take(&self) -> usize {
        self.0.replace(0)
    }
}

/// One signal read by `n` effects.
struct FanOut {
    signal: RwSignal<usize>,
    runs: Counter,
}

fn fan_out(n: usize) -> FanOut {
    let signal = RwSignal::new(0);
    let runs = Counter::default();
    for _ in 0..n {
        let runs = runs.clone();
        Effect::new(move |_| {
            signal.track();
            runs.add();
        });
    }
    runs.take();
    FanOut { signal, runs }
}

#[inline(never)]
fn measured_write_to_fan_out(fan_out: &FanOut, value: usize) {
    fan_out.signal.set(value);
}

fn bench_fan_out(c: &mut Criterion) {
    let mut group = c.benchmark_group("signal_write_to_n_effects");
    for n in SIZES {
        let bench = fan_out(n);
        let mut value = 1;
        let mut checked = false;
        group.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, _| {
            if !checked {
                measured_write_to_fan_out(&bench, 1);
                assert_eq!(
                    bench.runs.take(),
                    n,
                    "a write runs each of the {n} effects once"
                );
                checked = true;
            }
            b.iter(|| {
                value += 1;
                measured_write_to_fan_out(&bench, black_box(value));
            })
        });
    }
    group.finish();
}

/// A chain of `n` memos, each reading the one before, the first reading `source`.
struct MemoChain {
    source: RwSignal<usize>,
    last: Memo<usize>,
    computes: Counter,
}

fn memo_chain(n: usize) -> MemoChain {
    let source = RwSignal::new(0);
    let computes = Counter::default();
    let mut last = {
        let computes = computes.clone();
        Memo::new(move |_| {
            computes.add();
            source.get()
        })
    };
    for _ in 1..n {
        let before = last;
        let computes = computes.clone();
        last = Memo::new(move |_| {
            computes.add();
            before.get() + 1
        });
    }
    computes.take();
    MemoChain {
        source,
        last,
        computes,
    }
}

#[inline(never)]
fn measured_memo_chain_read(chain: &MemoChain, value: usize) -> usize {
    chain.source.set(value);
    chain.last.get_untracked()
}

fn bench_memo_chain(c: &mut Criterion) {
    let mut group = c.benchmark_group("memo_chain_read_after_write");
    for n in SIZES {
        let chain = memo_chain(n);
        let mut value = 1;
        let mut checked = false;
        group.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, _| {
            if !checked {
                assert_eq!(measured_memo_chain_read(&chain, 1), n);
                assert_eq!(
                    chain.computes.take(),
                    n,
                    "a read computes each of the {n} memos once"
                );
                checked = true;
            }
            b.iter(|| {
                value += 1;
                black_box(measured_memo_chain_read(&chain, black_box(value)))
            })
        });
    }
    group.finish();
}

/// `n` signals read by one effect.
struct Batch {
    signals: Vec<RwSignal<usize>>,
    runs: Counter,
}

fn batch(n: usize) -> Batch {
    let signals: Vec<_> = (0..n).map(|_| RwSignal::new(0)).collect();
    let runs = Counter::default();
    {
        let signals = signals.clone();
        let runs = runs.clone();
        Effect::new(move |_| {
            for signal in &signals {
                signal.track();
            }
            runs.add();
        });
    }
    runs.take();
    Batch { signals, runs }
}

#[inline(never)]
fn measured_batch_of_writes(batch: &Batch, value: usize) {
    batch_of_writes(batch, value)
}

fn batch_of_writes(batch: &Batch, value: usize) {
    Effect::batch(|| {
        for signal in &batch.signals {
            signal.set(value);
        }
    });
}

fn bench_batch(c: &mut Criterion) {
    let mut group = c.benchmark_group("batch_of_n_writes_one_effect");
    for n in SIZES {
        let bench = batch(n);
        let mut value = 1;
        let mut checked = false;
        group.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, _| {
            if !checked {
                measured_batch_of_writes(&bench, 1);
                assert_eq!(
                    bench.runs.take(),
                    1,
                    "a batch of {n} writes runs the effect once"
                );
                checked = true;
            }
            b.iter(|| {
                value += 1;
                measured_batch_of_writes(&bench, black_box(value));
            })
        });
    }
    group.finish();
}

/// An emitter with `handlers` handlers, each counting its calls.
fn emitter(handlers: usize) -> (Emitter<usize>, Counter) {
    let emitter = Emitter::new();
    let calls = Counter::default();
    for _ in 0..handlers {
        let calls = calls.clone();
        emitter.on(move |value: &usize| {
            black_box(value);
            calls.add();
        });
    }
    (emitter, calls)
}

#[inline(never)]
fn measured_emit(emitter: &Emitter<usize>, value: usize) {
    emitter.emit(value);
}

#[inline(never)]
fn measured_emits_in_a_batch(emitter: &Emitter<usize>, emits: usize) {
    emits_in_a_batch(emitter, emits)
}

fn emits_in_a_batch(emitter: &Emitter<usize>, emits: usize) {
    Effect::batch(|| {
        for value in 0..emits {
            emitter.emit(value);
        }
    });
}

fn bench_emit(c: &mut Criterion) {
    let mut group = c.benchmark_group("emit_to_n_handlers");
    for n in SIZES {
        let (emitter, calls) = emitter(n);
        let mut checked = false;
        group.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, _| {
            if !checked {
                measured_emit(&emitter, 0);
                assert_eq!(
                    calls.take(),
                    n,
                    "an emit calls each of the {n} handlers once"
                );
                checked = true;
            }
            b.iter(|| measured_emit(&emitter, black_box(1)))
        });
    }
    group.finish();

    let mut group = c.benchmark_group("n_emits_in_one_batch");
    for n in SIZES {
        let (emitter, calls) = emitter(1);
        let mut checked = false;
        group.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, &n| {
            if !checked {
                measured_emits_in_a_batch(&emitter, n);
                assert_eq!(
                    calls.take(),
                    n,
                    "{n} emits in a batch call the handler {n} times"
                );
                checked = true;
            }
            b.iter(|| measured_emits_in_a_batch(&emitter, black_box(n)))
        });
    }
    group.finish();
}

/// Counts its drops.
struct Dropped(Counter);

impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.add();
    }
}

#[inline(never)]
fn measured_scope_create_and_dispose(n: usize, signals: &Counter, effects: &Counter) {
    scope_create_and_dispose(n, signals, effects)
}

fn scope_create_and_dispose(n: usize, signals: &Counter, effects: &Counter) {
    let scope = Scope::new();
    scope.enter(|| {
        for _ in 0..n {
            let signal = RwSignal::new(Dropped(signals.clone()));
            let held = Dropped(effects.clone());
            Effect::new(move |_| {
                let _ = &held;
                signal.track();
            });
        }
    });
    scope.dispose();
}

fn bench_scope(c: &mut Criterion) {
    let mut group = c.benchmark_group("scope_with_n_signals_and_effects");
    for n in SIZES {
        let (signals, effects) = (Counter::default(), Counter::default());
        let mut checked = false;
        group.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, &n| {
            if !checked {
                measured_scope_create_and_dispose(n, &signals, &effects);
                assert_eq!(
                    (signals.take(), effects.take()),
                    (n, n),
                    "disposing the scope drops its {n} signals and {n} effects"
                );
                checked = true;
            }
            b.iter(|| measured_scope_create_and_dispose(black_box(n), &signals, &effects))
        });
    }
    group.finish();
}

criterion_group!(
    benches,
    bench_fan_out,
    bench_memo_chain,
    bench_batch,
    bench_emit,
    bench_scope
);
criterion_main!(benches);
