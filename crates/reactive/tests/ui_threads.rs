//! In its own test binary: its threads register as UI threads, which turns on the process's
//! UI-thread checks.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Barrier};
use std::thread::JoinHandle;

use std::sync::Mutex;
use std::thread::ThreadId;

use floem_reactive::{
    DiagnosticKind, Effect, Memo, Runtime, RwSignal, Scope, SignalGet, SignalTracker, SignalUpdate,
    SyncRwSignal, UpdaterEffect, on_diagnostic,
};

type Job = Box<dyn FnOnce() + Send>;

/// A thread registered as a UI thread with a waker that counts its calls, running the jobs it
/// is sent in order.
struct UiThread {
    jobs: Sender<Job>,
    wakes: Arc<AtomicUsize>,
    thread: JoinHandle<()>,
}

impl UiThread {
    fn start() -> Self {
        let (jobs, receiver) = channel::<Job>();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = wakes.clone();
        let thread = std::thread::spawn(move || {
            Runtime::init_on_ui_thread();
            Runtime::set_sync_effect_waker(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            });
            for job in receiver {
                job();
            }
        });
        Self {
            jobs,
            wakes,
            thread,
        }
    }

    /// Runs `job` on this thread and waits for it.
    fn run<T: Send + 'static>(&self, job: impl FnOnce() -> T + Send + 'static) -> T {
        let (done, result) = channel();
        self.jobs
            .send(Box::new(move || done.send(job()).unwrap()))
            .expect("the UI thread is running");
        result.recv().expect("the job ran")
    }

    /// Creates an effect on this thread that counts its runs after the first.
    fn effect_reading(&self, signal: SyncRwSignal<i32>) -> Arc<AtomicUsize> {
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = runs.clone();
        self.run(move || {
            let first = Cell::new(true);
            Effect::new(move |_| {
                signal.get();
                if !first.replace(false) {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
            });
        });
        runs
    }

    fn id(&self) -> ThreadId {
        self.thread.thread().id()
    }

    /// Collects the diagnostics raised on this thread from now on.
    fn diagnostics(&self) -> Arc<Mutex<Vec<DiagnosticKind>>> {
        let seen: Arc<Mutex<Vec<DiagnosticKind>>> = Default::default();
        let collected = seen.clone();
        self.run(move || {
            std::mem::forget(on_diagnostic(move |d| {
                collected.lock().unwrap().push(d.kind)
            }));
        });
        seen
    }

    /// Creates an effect on this thread reading `signal`; `dropped_on` records the thread the
    /// effect is dropped on.
    fn effect_dropped_on(&self, signal: SyncRwSignal<i32>, dropped_on: Arc<Mutex<Vec<ThreadId>>>) {
        struct OnDrop(Arc<Mutex<Vec<ThreadId>>>);
        impl Drop for OnDrop {
            fn drop(&mut self) {
                self.0.lock().unwrap().push(std::thread::current().id());
            }
        }
        self.run(move || {
            let on_drop = OnDrop(dropped_on);
            Effect::new(move |_| {
                let _ = &on_drop;
                signal.get();
            });
        });
    }

    fn drain(&self) {
        self.run(Runtime::drain_pending_work);
    }

    fn wakes(&self) -> usize {
        self.wakes.load(Ordering::SeqCst)
    }

    fn stop(self) {
        drop(self.jobs);
        self.thread
            .join()
            .expect("the UI thread ends without panicking");
    }
}

/// Runs `test` on a thread of its own, joined while no other test of this binary runs. Its
/// threads' teardown disposes ids no thread owns, which wakes every UI thread, so an overlapping
/// test would count those wakes as its own.
fn alone(test: impl FnOnce() + Send + 'static) {
    static ALONE: Mutex<()> = Mutex::new(());
    let _alone = ALONE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Err(panic) = std::thread::spawn(test).join() {
        std::panic::resume_unwind(panic);
    }
}

fn write_from_worker(signal: SyncRwSignal<i32>, value: i32) {
    std::thread::spawn(move || signal.set(value))
        .join()
        .expect("the writer thread");
}

#[test]
fn two_threads_each_register_as_a_ui_thread() {
    alone(|| {
        let barrier = Arc::new(Barrier::new(2));
        let threads: Vec<_> = (0..2)
            .map(|_| {
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    Runtime::init_on_ui_thread();
                    Runtime::is_ui_thread()
                })
            })
            .collect();
        let registered: Vec<_> = threads.into_iter().map(|t| t.join().ok()).collect();
        assert_eq!(registered, vec![Some(true), Some(true)]);
    });
}

#[test]
fn a_sync_write_from_a_worker_runs_its_effect_on_the_reading_ui_thread_only() {
    alone(|| {
        let a = UiThread::start();
        let b = UiThread::start();
        let signal = SyncRwSignal::new_sync(0);
        let runs = a.effect_reading(signal);
        let (a_wakes, b_wakes) = (a.wakes(), b.wakes());

        write_from_worker(signal, 1);
        b.drain();
        assert_eq!(
            runs.load(Ordering::SeqCst),
            0,
            "ran at the other thread's drain"
        );
        a.drain();
        assert_eq!(
            runs.load(Ordering::SeqCst),
            1,
            "did not run at its thread's drain"
        );
        assert_eq!(
            (a.wakes() - a_wakes, b.wakes() - b_wakes),
            (1, 0),
            "wakes of (reading thread, other thread)"
        );
        a.stop();
        b.stop();
    });
}

#[test]
fn a_sync_write_from_a_worker_runs_each_ui_threads_effect_at_that_threads_drain() {
    alone(|| {
        let a = UiThread::start();
        let b = UiThread::start();
        let signal = SyncRwSignal::new_sync(0);
        let a_runs = a.effect_reading(signal);
        let b_runs = b.effect_reading(signal);

        write_from_worker(signal, 1);
        a.drain();
        let after_a = (a_runs.load(Ordering::SeqCst), b_runs.load(Ordering::SeqCst));
        b.drain();
        let after_b = (a_runs.load(Ordering::SeqCst), b_runs.load(Ordering::SeqCst));
        assert_eq!(
            (after_a, after_b),
            ((1, 0), (1, 1)),
            "runs of (A, B) after each drain"
        );
        a.stop();
        b.stop();
    });
}

#[test]
fn a_sync_write_on_a_ui_thread_runs_its_own_effect_at_once_and_queues_the_other_threads() {
    alone(|| {
        let a = UiThread::start();
        let b = UiThread::start();
        let signal = SyncRwSignal::new_sync(0);
        let a_runs = a.effect_reading(signal);
        let b_runs = b.effect_reading(signal);
        let b_wakes = b.wakes();

        a.run(move || signal.set(1));
        let after_write = (a_runs.load(Ordering::SeqCst), b_runs.load(Ordering::SeqCst));
        b.drain();
        let after_b = (a_runs.load(Ordering::SeqCst), b_runs.load(Ordering::SeqCst));
        assert_eq!(
            (after_write, after_b, b.wakes() - b_wakes),
            ((1, 0), (1, 1), 1),
            "runs of (A, B) after A's write, after B's drain, and B's wakes"
        );
        a.stop();
        b.stop();
    });
}

/// What `job` counts on a UI thread, how often it wakes that thread, and how often it wakes
/// another, with another app in the process or without.
fn beside_another_app(other: bool, job: fn() -> usize) -> (usize, usize, usize) {
    let app = UiThread::start();
    app.run(|| {});
    let other = other.then(UiThread::start);
    if let Some(other) = &other {
        other.run(|| {});
    }
    let counted = app.run(move || {
        let counted = job();
        Runtime::drain_pending_work();
        counted
    });
    let wakes = (app.wakes(), other.as_ref().map_or(0, |other| other.wakes()));
    app.stop();
    if let Some(other) = other {
        other.stop();
    }
    (counted, wakes.0, wakes.1)
}

#[test]
fn what_a_thread_tracks_and_disposes_is_its_own_beside_another_app() {
    /// Tracks `tracked` times and gives the tracker to `end`, then writes, and returns how often
    /// the tracker was told.
    fn told(tracked: usize, end: fn(SignalTracker) -> Option<SignalTracker>) -> usize {
        let signal = RwSignal::new(0);
        let told = Rc::new(Cell::new(0));
        let t = told.clone();
        let tracker = SignalTracker::new(move || t.set(t.get() + 1));
        for _ in 0..tracked {
            tracker.track(|| signal.get());
            Runtime::drain_pending_work();
        }
        let kept = end(tracker);
        Runtime::drain_pending_work();
        signal.set(1);
        Runtime::drain_pending_work();
        drop(kept);
        told.get()
    }

    /// Tracks a signal, then another, writes the one `write` names, and returns how often the
    /// tracker was told.
    fn told_after_moving_on(write: usize) -> usize {
        let signals = [RwSignal::new(0), RwSignal::new(0)];
        let told = Rc::new(Cell::new(0));
        let t = told.clone();
        let tracker = SignalTracker::new(move || t.set(t.get() + 1));
        for signal in signals {
            tracker.track(|| signal.get());
        }
        Runtime::drain_pending_work();
        signals[write].set(1);
        Runtime::drain_pending_work();
        told.get()
    }

    /// Makes something in a scope that reads a signal, disposes the scope, writes, and returns
    /// how often it ran.
    fn ran(make: fn(RwSignal<i32>, Rc<Cell<usize>>)) -> usize {
        let signal = RwSignal::new(0);
        let runs = Rc::new(Cell::new(0));
        let scope = Scope::new();
        scope.enter(|| make(signal, runs.clone()));
        scope.dispose();
        Runtime::drain_pending_work();
        signal.set(1);
        Runtime::drain_pending_work();
        runs.get()
    }

    type Case = (&'static str, usize, fn() -> usize);
    let cases: [Case; 10] = [
        ("tracked once", 1, || told(1, Some)),
        ("tracked twice", 1, || told(2, Some)),
        ("a tracker of what it read before", 0, || {
            told_after_moving_on(0)
        }),
        ("a tracker of what it read last", 1, || {
            told_after_moving_on(1)
        }),
        ("a tracker dropped while it follows", 0, || {
            told(1, |_| None)
        }),
        ("a tracker dropped before it tracks", 0, || {
            told(0, |_| None)
        }),
        ("an effect", 1, || {
            ran(|signal, runs| {
                Effect::new(move |_| {
                    signal.get();
                    runs.set(runs.get() + 1);
                })
            })
        }),
        ("two effects that read their scope's signal", 2, || {
            ran(|_, runs| {
                let own = RwSignal::new(0);
                for _ in 0..2 {
                    let runs = runs.clone();
                    Effect::new(move |_| {
                        own.get();
                        runs.set(runs.get() + 1);
                    });
                }
            })
        }),
        ("an updater", 1, || {
            ran(|signal, runs| {
                UpdaterEffect::new(
                    move || {
                        runs.set(runs.get() + 1);
                        signal.get()
                    },
                    |_| {},
                );
            })
        }),
        ("a memo", 1, || {
            ran(|signal, runs| {
                let memo = Memo::new(move |_| {
                    runs.set(runs.get() + 1);
                    signal.get()
                });
                memo.get();
            })
        }),
    ];
    alone(move || {
        for (name, counted, job) in cases {
            for other in [false, true] {
                assert_eq!(
                    beside_another_app(other, job),
                    (counted, 0, 0),
                    "{name}, beside another app: {other}. (counted, wakes, wakes of the other)"
                );
            }
        }
    });
}

#[test]
fn a_shared_signal_disposed_on_either_thread_stops_each_threads_reader_on_that_thread() {
    alone(|| {
        for on_a in [true, false] {
            let a = UiThread::start();
            let b = UiThread::start();
            let (here, there) = if on_a { (&a, &b) } else { (&b, &a) };
            let (scope, signal) = here.run(|| {
                let scope = Scope::new();
                (scope, scope.enter(|| SyncRwSignal::new_sync(0)))
            });
            let dropped_on: Arc<Mutex<Vec<ThreadId>>> = Default::default();
            a.effect_dropped_on(signal, dropped_on.clone());
            b.effect_dropped_on(signal, dropped_on.clone());
            let before = (here.wakes(), there.wakes());
            here.run(move || scope.dispose());
            assert_eq!(*dropped_on.lock().unwrap(), [here.id()], "at once");
            there.drain();
            assert_eq!(*dropped_on.lock().unwrap(), [here.id(), there.id()]);
            assert_eq!(
                (here.wakes() - before.0, there.wakes() - before.1),
                (0, 1),
                "wakes of (where it was disposed, the other reader's thread)"
            );
            a.stop();
            b.stop();
        }
    });
}

/// The diagnostics a disposed reader raises: one in builds with debug assertions, which alone
/// raise diagnostics.
fn disposed_reader() -> Vec<DiagnosticKind> {
    if cfg!(debug_assertions) {
        vec![DiagnosticKind::DisposedReader]
    } else {
        Vec::new()
    }
}

#[test]
fn a_scope_disposed_from_a_worker_stops_each_threads_reader_on_that_thread() {
    alone(|| {
        let a = UiThread::start();
        let b = UiThread::start();
        let (scope, signal) = a.run(|| {
            let scope = Scope::new();
            (scope, scope.enter(|| SyncRwSignal::new_sync(0)))
        });
        let dropped_on: Arc<Mutex<Vec<ThreadId>>> = Default::default();
        a.effect_dropped_on(signal, dropped_on.clone());
        b.effect_dropped_on(signal, dropped_on.clone());
        let (a_seen, b_seen) = (a.diagnostics(), b.diagnostics());

        std::thread::spawn(move || scope.dispose())
            .join()
            .expect("the disposing thread");
        b.drain();
        a.drain();
        b.drain();
        let mut dropped = dropped_on.lock().unwrap().clone();
        dropped.sort_by_key(|id| format!("{id:?}"));
        let mut expected = vec![a.id(), b.id()];
        expected.sort_by_key(|id| format!("{id:?}"));
        assert_eq!(dropped, expected, "the threads the readers were dropped on");
        assert_eq!(
            (
                a_seen.lock().unwrap().clone(),
                b_seen.lock().unwrap().clone()
            ),
            (disposed_reader(), disposed_reader()),
            "diagnostics of (A, B)"
        );
        a.stop();
        b.stop();
    });
}
