//! In its own test binary: its threads register as UI threads, which turns on the process's
//! UI-thread checks.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Barrier};
use std::thread::JoinHandle;

use floem_reactive::{Effect, Runtime, SignalGet, SignalUpdate, SyncRwSignal};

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
            let first = std::cell::Cell::new(true);
            Effect::new(move |_| {
                signal.get();
                if !first.replace(false) {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
            });
        });
        runs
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

fn write_from_worker(signal: SyncRwSignal<i32>, value: i32) {
    std::thread::spawn(move || signal.set(value))
        .join()
        .expect("the writer thread");
}

#[test]
fn two_threads_each_register_as_a_ui_thread() {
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
}

#[test]
fn a_sync_write_from_a_worker_runs_its_effect_on_the_reading_ui_thread_only() {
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
}

#[test]
fn a_sync_write_from_a_worker_runs_each_ui_threads_effect_at_that_threads_drain() {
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
}

#[test]
fn a_sync_write_on_a_ui_thread_runs_its_own_effect_at_once_and_queues_the_other_threads() {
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
}
