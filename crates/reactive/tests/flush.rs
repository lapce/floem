//! A write made while an effect runs, a flush runs or a batch is open queues the effects it
//! reaches; they run when the outermost of these ends, before it returns.

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use floem_reactive::{
    Effect, Memo, Runtime, RwSignal, SignalGet, SignalTracker, SignalUpdate, UpdaterEffect,
};
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

/// While one tracing dispatcher exists, tracing-core takes a log site's interest from the first
/// thread to reach it, so a test thread with no subscriber could turn the site off for a capture
/// running alongside. Two idle dispatchers make it ask every live dispatcher under a lock that
/// waits for a capture's registration; with one, it skips the lock whenever no capture is alive.
fn keep_idle_dispatchers() {
    static IDLE: std::sync::OnceLock<[tracing::Dispatch; 2]> = std::sync::OnceLock::new();
    IDLE.get_or_init(|| {
        [(), ()].map(|()| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()))
    });
}

type Log = Rc<RefCell<Vec<String>>>;

fn push(log: &Log, entry: impl Into<String>) {
    log.borrow_mut().push(entry.into());
}

/// An effect over `b` that logs what it sees.
fn logging_reader(b: RwSignal<i32>, log: &Log) {
    let log = log.clone();
    Effect::new(move |_| {
        let v = b.get();
        push(&log, format!("B sees {v}"));
    });
}

/// Where `b`'s reader ran, around a write to `b` made at `write` inside an effect over `a`.
fn order_of_a_write_inside_a_run(write: impl Fn(RwSignal<i32>, i32) + 'static) -> Vec<String> {
    let a = RwSignal::new(0);
    let b = RwSignal::new(0);
    let log: Log = Rc::default();
    logging_reader(b, &log);
    Effect::new({
        let log = log.clone();
        move |_| {
            let v = a.get();
            if v > 0 {
                push(&log, "A before write");
                write(b, v);
                push(&log, "A after write");
            }
        }
    });
    log.borrow_mut().clear();
    a.set(1);
    push(&log, "outer write returned");
    log.take()
}

const AFTER_THE_RUN: [&str; 4] = [
    "A before write",
    "A after write",
    "B sees 1",
    "outer write returned",
];

#[test]
fn a_write_inside_an_effect_runs_the_effects_it_reaches_after_that_run() {
    assert_eq!(
        order_of_a_write_inside_a_run(|b, v| b.set(v)),
        AFTER_THE_RUN,
        "a plain write"
    );
    assert_eq!(
        order_of_a_write_inside_a_run(|b, v| Effect::untrack(|| b.set(v))),
        AFTER_THE_RUN,
        "a write inside untrack"
    );
    assert_eq!(
        order_of_a_write_inside_a_run(|b, v| Effect::batch(|| b.set(v))),
        AFTER_THE_RUN,
        "a batch that ends inside the run"
    );
}

#[test]
fn a_write_inside_a_tracker_closure_runs_the_effects_it_reaches_after_the_closure() {
    let a = RwSignal::new(0);
    let b = RwSignal::new(0);
    let log: Log = Rc::default();
    logging_reader(b, &log);
    log.borrow_mut().clear();
    let tracker = SignalTracker::new(|| {});
    tracker.track({
        let log = log.clone();
        move || {
            a.get();
            push(&log, "before write");
            b.set(5);
            push(&log, "after write");
        }
    });
    push(&log, "track returned");
    assert_eq!(
        log.take(),
        ["before write", "after write", "B sees 5", "track returned"]
    );
}

#[test]
fn a_write_in_an_effects_first_run_runs_the_effects_it_reaches_after_that_run() {
    let b = RwSignal::new(0);
    let log: Log = Rc::default();
    logging_reader(b, &log);
    log.borrow_mut().clear();
    Effect::new({
        let log = log.clone();
        move |_| {
            push(&log, "A before write");
            b.set(1);
            push(&log, "A after write");
        }
    });
    push(&log, "outer write returned");
    assert_eq!(log.take(), AFTER_THE_RUN);
}

#[test]
fn a_write_in_a_memos_first_compute_runs_the_effects_it_reaches_after_that_compute() {
    let b = RwSignal::new(0);
    let log: Log = Rc::default();
    logging_reader(b, &log);
    log.borrow_mut().clear();
    let _memo = Memo::new({
        let log = log.clone();
        move |_| {
            push(&log, "A before write");
            b.set(1);
            push(&log, "A after write");
            0
        }
    });
    push(&log, "outer write returned");
    assert_eq!(log.take(), AFTER_THE_RUN);
}

#[test]
fn a_write_in_an_updaters_first_compute_runs_the_effects_it_reaches_after_that_compute() {
    let b = RwSignal::new(0);
    let log: Log = Rc::default();
    logging_reader(b, &log);
    log.borrow_mut().clear();
    let _value = UpdaterEffect::new(
        {
            let log = log.clone();
            move || {
                push(&log, "A before write");
                b.set(1);
                push(&log, "A after write");
                0
            }
        },
        |_| {},
    );
    push(&log, "outer write returned");
    assert_eq!(log.take(), AFTER_THE_RUN);
}

#[test]
fn an_effect_that_clamps_its_signal_last_sees_the_value_the_signal_holds() {
    let s = RwSignal::new(0);
    let last = Rc::new(Cell::new(-1));
    Effect::new({
        let last = last.clone();
        move |_| {
            let v = s.get();
            if v > 10 {
                s.set(10);
            }
            last.set(v);
        }
    });
    s.set(15);
    assert_eq!(s.get_untracked(), 10);
    assert_eq!(last.get(), 10, "the last run saw what the signal holds");
}

struct Errors(Arc<Mutex<Vec<String>>>);

struct Fields(String);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0, "{}={value:?} ", field.name());
    }
}

impl<S: Subscriber> Layer<S> for Errors {
    fn on_event(&self, event: &Event<'_>, _cx: Context<'_, S>) {
        if *event.metadata().level() == Level::ERROR {
            let mut fields = Fields(String::new());
            event.record(&mut fields);
            self.0.lock().unwrap().push(fields.0);
        }
    }
}

/// The errors logged while `f` runs.
fn errors(f: impl FnOnce()) -> Vec<String> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::registry().with(Errors(seen.clone()));
    keep_idle_dispatchers();
    tracing::subscriber::with_default(subscriber, f);
    seen.lock().unwrap().clone()
}

/// `file:line` of a line in this file, as a creation site prints it.
fn site(line: u32) -> String {
    format!("{}:{line}:", file!())
}

/// Counts a run and writes `write`, as each effect of a cycle does on every run.
fn cycle_step(read: RwSignal<i32>, write: RwSignal<i32>, runs: &Rc<Cell<u32>>) {
    read.get();
    runs.set(runs.get() + 1);
    write.update(|v| *v += 1);
}

#[test]
fn effects_that_write_each_others_sources_stop_at_100_runs_in_a_flush_with_one_report() {
    let a = RwSignal::new(0);
    let b = RwSignal::new(0);
    let (a_runs, b_runs) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let start = RwSignal::new(false);
    let a_line = line!() + 2;
    let runs = a_runs.clone();
    Effect::new(move |_| cycle_step(a, b, &runs));
    let b_line = line!() + 2;
    let runs = b_runs.clone();
    Effect::new(move |_| cycle_step(b, a, &runs));
    Effect::new(move |_| {
        if start.get() {
            a.update(|v| *v += 1);
        }
    });
    a_runs.set(0);
    b_runs.set(0);

    let reported = errors(|| start.set(true));
    assert!(a_runs.get() <= 100, "A ran {} times", a_runs.get());
    assert!(b_runs.get() <= 100, "B ran {} times", b_runs.get());
    assert_eq!(reported.len(), 1, "one report: {reported:?}");
    if cfg!(debug_assertions) {
        let names = |line| reported[0].contains(&site(line));
        assert!(
            names(a_line) != names(b_line),
            "the report names A's line {a_line} or B's line {b_line}: {reported:?}"
        );
    }

    let (a_before, b_before) = (a_runs.get(), b_runs.get());
    a.set(-1);
    assert!(
        a_runs.get() > a_before && b_runs.get() > b_before,
        "a later write runs both again"
    );
}

#[test]
fn an_effect_queued_again_after_it_was_skipped_in_a_flush_is_reported_once() {
    let go = RwSignal::new(false);
    let s = RwSignal::new(0);
    let t = RwSignal::new(0);
    let s_writes_after_skip = Rc::new(Cell::new(0));
    // Writes its own source on every run, and starts the second at its 50th run.
    Effect::new(move |_| {
        if !go.get() {
            return;
        }
        let v = s.get();
        s.set(v + 1);
        if v == 50 {
            t.update(|v| *v += 1);
        }
    });
    // Writes the first one's source on each of its runs, which go on after the first is
    // skipped at its 101st.
    Effect::new({
        let s_writes_after_skip = s_writes_after_skip.clone();
        move |_| {
            if t.get() == 0 {
                return;
            }
            t.update(|v| *v += 1);
            if s.get_untracked() > 100 {
                s_writes_after_skip.set(s_writes_after_skip.get() + 1);
            }
            s.update(|v| *v += 1);
        }
    });
    let reported = errors(|| go.set(true));
    assert!(
        s_writes_after_skip.get() > 1,
        "the first is due again after it was skipped"
    );
    assert_eq!(reported.len(), 2, "one report each: {reported:?}");
}

#[test]
fn an_effect_that_writes_its_own_source_until_it_settles_is_not_reported() {
    let s = RwSignal::new(0);
    let runs = Rc::new(Cell::new(0));
    Effect::new({
        let runs = runs.clone();
        move |_| {
            runs.set(runs.get() + 1);
            if s.get() < 50 {
                s.update(|v| *v += 1);
            }
        }
    });
    let reported = errors(|| s.set(1));
    assert_eq!(s.get_untracked(), 50);
    assert_eq!(reported, Vec::<String>::new());
}

#[test]
fn after_a_caught_panic_in_a_flush_the_other_queued_effect_runs_at_the_next_flush() {
    let s = RwSignal::new(0);
    let other = RwSignal::new(0);
    let runs = Rc::new(Cell::new(0));
    Effect::new(move |_| {
        if s.get() == 1 {
            panic!("the effect fails");
        }
    });
    Effect::new({
        let runs = runs.clone();
        move |_| {
            s.get();
            runs.set(runs.get() + 1);
        }
    });
    runs.set(0);
    assert!(catch_unwind(AssertUnwindSafe(|| s.set(1))).is_err());
    assert_eq!(runs.get(), 0, "it has not run when catch_unwind returns");
    other.set(1);
    assert_eq!(runs.get(), 1, "it runs at the next flush");
    s.set(2);
    s.set(3);
    assert_eq!(runs.get(), 3, "and on every later write");
}

#[test]
fn after_a_caught_panic_in_a_batch_its_effects_run_at_the_next_flush() {
    let s = RwSignal::new(0);
    let other = RwSignal::new(0);
    let runs = Rc::new(Cell::new(0));
    Effect::new({
        let runs = runs.clone();
        move |_| {
            s.get();
            runs.set(runs.get() + 1);
        }
    });
    runs.set(0);
    let caught = catch_unwind(AssertUnwindSafe(|| {
        Effect::batch(|| {
            s.set(1);
            panic!("the batch fails");
        })
    }));
    assert!(caught.is_err());
    assert_eq!(runs.get(), 0, "they have not run when catch_unwind returns");
    other.set(1);
    assert_eq!(runs.get(), 1, "they run at the next flush");
    s.set(2);
    assert_eq!(
        runs.get(),
        2,
        "a later write runs effects before it returns"
    );
}

#[test]
fn an_effect_that_creates_a_signal_and_reads_it_in_the_same_run_keeps_rerunning() {
    let other = RwSignal::new(0);
    let runs = Rc::new(Cell::new(0));
    Effect::new({
        let runs = runs.clone();
        move |_| {
            other.get();
            let local = RwSignal::new(0);
            local.get();
            runs.set(runs.get() + 1);
        }
    });
    runs.set(0);
    for i in 1..=3 {
        other.set(i);
        assert_eq!(runs.get(), i as u32, "runs on write {i}");
    }
}

#[test]
fn an_updater_whose_compute_creates_a_signal_and_reads_it_keeps_rerunning() {
    let other = RwSignal::new(0);
    let changes = Rc::new(Cell::new(0));
    UpdaterEffect::new(
        move || {
            let local = RwSignal::new(other.get());
            local.get()
        },
        {
            let changes = changes.clone();
            move |_| changes.set(changes.get() + 1)
        },
    );
    for i in 1..=3 {
        other.set(i);
        assert_eq!(changes.get(), i as u32, "on_change runs on write {i}");
    }
}

#[test]
fn drain_pending_work_inside_a_run_or_a_batch_runs_nothing_until_it_ends() {
    let s = RwSignal::new(0);
    let runs = Rc::new(Cell::new(0));
    Effect::new({
        let runs = runs.clone();
        move |_| {
            s.get();
            runs.set(runs.get() + 1);
        }
    });
    runs.set(0);
    Effect::batch(|| {
        s.set(1);
        Runtime::drain_pending_work();
        assert_eq!(runs.get(), 0, "not inside the batch");
    });
    assert_eq!(runs.get(), 1, "at its end");

    let go = RwSignal::new(false);
    let inside = Rc::new(Cell::new(None));
    Effect::new({
        let (runs, inside) = (runs.clone(), inside.clone());
        move |_| {
            if go.get() {
                s.set(2);
                Runtime::drain_pending_work();
                inside.set(Some(runs.get()));
            }
        }
    });
    go.set(true);
    assert_eq!(inside.get(), Some(1), "not inside the run");
    assert_eq!(runs.get(), 2, "after it");
}

#[test]
fn a_read_inside_untrack_in_an_effect_does_not_subscribe_it() {
    let s = RwSignal::new(0);
    let t = RwSignal::new(0);
    let runs = Rc::new(Cell::new(0));
    Effect::new({
        let runs = runs.clone();
        move |_| {
            s.get();
            Effect::untrack(|| t.get());
            runs.set(runs.get() + 1);
        }
    });
    runs.set(0);
    t.set(1);
    assert_eq!(runs.get(), 0);
}

/// An effect over `signal` that logs `name` and the value when it is above 0.
fn named_reader(name: &'static str, signal: RwSignal<i32>, log: &Log) {
    let log = log.clone();
    Effect::new(move |_| {
        let v = signal.get();
        if v > 0 {
            push(&log, format!("{name} {v}"));
        }
    });
}

/// What `named_reader`s of `t` (made first) and `c` log when `writes` runs inside an effect run.
fn order_of_writes_inside_a_run(
    writes: impl Fn(RwSignal<i32>, RwSignal<i32>) + 'static,
) -> Vec<String> {
    let c = RwSignal::new(0);
    let t = RwSignal::new(0);
    let go = RwSignal::new(false);
    let log: Log = Rc::default();
    named_reader("t", t, &log);
    named_reader("c", c, &log);
    Effect::new(move |_| {
        if go.get() {
            writes(c, t);
        }
    });
    go.set(true);
    log.take()
}

#[test]
fn separate_writes_inside_a_run_run_their_effects_in_the_order_of_the_writes() {
    assert_eq!(
        order_of_writes_inside_a_run(|c, t| {
            c.set(1);
            t.set(1);
        }),
        ["c 1", "t 1"]
    );
}

#[test]
fn an_effect_reached_by_several_writes_inside_a_run_runs_after_the_last_of_them() {
    let log = order_of_writes_inside_a_run(|c, t| {
        c.set(1);
        t.set(1);
        c.set(2);
    });
    let last = |name: &str| log.iter().rposition(|e| e.starts_with(name));
    assert_eq!(log.last().map(String::as_str), Some("c 2"), "{log:?}");
    assert!(last("t") < last("c"), "c's last run is after t's: {log:?}");
}

#[test]
fn writes_in_a_batch_run_their_effects_in_creation_order() {
    let c = RwSignal::new(0);
    let t = RwSignal::new(0);
    let log: Log = Rc::default();
    named_reader("t", t, &log);
    named_reader("c", c, &log);
    Effect::batch(|| {
        c.set(1);
        t.set(1);
    });
    assert_eq!(log.take(), ["t 1", "c 1"]);
}

#[test]
fn an_effect_queued_again_before_its_turn_in_a_round_runs_once_in_its_place() {
    let w = RwSignal::new(0);
    let s = RwSignal::new(0);
    let log: Log = Rc::default();
    Effect::new({
        let log = log.clone();
        move |_| {
            let v = w.get();
            if v > 0 {
                push(&log, format!("A {v}"));
                s.set(v * 10);
            }
        }
    });
    Effect::new({
        let log = log.clone();
        move |_| {
            let (v, t) = (w.get(), s.get());
            if v > 0 {
                push(&log, format!("X {v} {t}"));
            }
        }
    });
    named_reader("Y", w, &log);
    w.set(1);
    assert_eq!(log.take(), ["A 1", "X 1 10", "Y 1"]);
}

#[test]
fn after_a_batch_ends_writes_inside_a_run_keep_write_order() {
    Effect::batch(|| {});
    assert_eq!(
        order_of_writes_inside_a_run(|c, t| {
            c.set(1);
            t.set(1);
        }),
        ["c 1", "t 1"]
    );
}

#[test]
fn after_a_batch_that_panicked_writes_inside_a_run_keep_write_order() {
    let caught = catch_unwind(AssertUnwindSafe(|| {
        Effect::batch(|| panic!("in the batch"))
    }));
    assert!(caught.is_err(), "the batch panicked");
    assert_eq!(
        order_of_writes_inside_a_run(|c, t| {
            c.set(1);
            t.set(1);
        }),
        ["c 1", "t 1"]
    );
}

/// An effect over `s` counting its runs after its first.
fn counted(s: RwSignal<i32>) -> Rc<Cell<u32>> {
    let runs = Rc::new(Cell::new(0));
    Effect::new({
        let runs = runs.clone();
        move |_| {
            s.get();
            runs.set(runs.get() + 1);
        }
    });
    runs.set(0);
    runs
}

#[test]
fn flush_inside_a_batch_runs_the_effects_queued_so_far() {
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let (a_runs, b_runs) = (counted(a), counted(b));
    Effect::batch(|| {
        a.set(1);
        Effect::flush();
        assert_eq!(
            a_runs.get(),
            1,
            "the effect queued before the flush has run"
        );
        b.set(1);
        assert_eq!(
            b_runs.get(),
            0,
            "an effect queued after it waits for the batch"
        );
    });
    assert_eq!((a_runs.get(), b_runs.get()), (1, 1));
}

#[test]
fn flush_inside_a_run_runs_nothing_until_the_run_ends() {
    let (trigger, s) = (RwSignal::new(0), RwSignal::new(0));
    let runs = counted(s);
    let during = Rc::new(Cell::new(None));
    Effect::new({
        let during = during.clone();
        let runs = runs.clone();
        move |first: Option<()>| {
            trigger.get();
            if first.is_some() {
                s.set(1);
                Effect::batch(Effect::flush);
                during.set(Some(runs.get()));
            }
        }
    });
    trigger.set(1);
    assert_eq!(during.get(), Some(0), "nothing ran inside the run");
    assert_eq!(runs.get(), 1, "the run's end ran it");
}

#[test]
fn flush_outside_any_batch_runs_nothing() {
    let s = RwSignal::new(0);
    let runs = counted(s);
    let caught = catch_unwind(AssertUnwindSafe(|| {
        Effect::batch(|| {
            s.set(1);
            panic!("the batch fails, leaving its effects queued");
        })
    }));
    assert!(caught.is_err());
    Effect::flush();
    assert_eq!(runs.get(), 0, "the queued effect has not run");
}

#[test]
fn each_flush_in_a_batch_has_its_own_100_run_cap() {
    let s = RwSignal::new(0);
    let runs = counted(s);
    let reported = errors(|| {
        Effect::batch(|| {
            for i in 1..=150 {
                s.set(i);
                Effect::flush();
            }
        })
    });
    assert_eq!(runs.get(), 150, "one run per flush");
    assert_eq!(reported, Vec::<String>::new());
}

/// Two effects that write each other's sources, started by `start`; their run counts.
fn cycle(start: RwSignal<bool>) -> (Rc<Cell<u32>>, Rc<Cell<u32>>) {
    let a = RwSignal::new(0);
    let b = RwSignal::new(0);
    let (a_runs, b_runs) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let runs = a_runs.clone();
    Effect::new(move |_| cycle_step(a, b, &runs));
    let runs = b_runs.clone();
    Effect::new(move |_| cycle_step(b, a, &runs));
    Effect::new(move |_| {
        if start.get() {
            a.update(|v| *v += 1);
        }
    });
    a_runs.set(0);
    b_runs.set(0);
    (a_runs, b_runs)
}

#[test]
fn a_cycle_is_stopped_at_100_runs_within_an_explicit_flush() {
    let start = RwSignal::new(false);
    let (a_runs, b_runs) = cycle(start);
    let mut at_flush = (0, 0);
    let reported = errors(|| {
        Effect::batch(|| {
            start.set(true);
            Effect::flush();
            at_flush = (a_runs.get(), b_runs.get());
        })
    });
    assert!(at_flush.0 <= 100 && at_flush.1 <= 100, "{at_flush:?}");
    assert!(at_flush.0 > 0, "the flush ran the cycle");
    assert!(!reported.is_empty(), "the cap is reported");
}

#[test]
fn a_cycle_is_stopped_at_100_runs_at_the_end_of_a_batch() {
    let start = RwSignal::new(false);
    let (a_runs, b_runs) = cycle(start);
    let reported = errors(|| Effect::batch(|| start.set(true)));
    assert!(a_runs.get() <= 100 && b_runs.get() <= 100);
    assert!(a_runs.get() > 0);
    assert_eq!(reported.len(), 1, "one report: {reported:?}");
}

#[test]
fn flush_inside_untrack_in_a_batch_runs_the_queued_effects() {
    let s = RwSignal::new(0);
    let runs = counted(s);
    Effect::batch(|| {
        s.set(1);
        Effect::untrack(Effect::flush);
        assert_eq!(runs.get(), 1, "untrack is not a run");
    });
}

#[test]
fn a_flush_in_a_batch_without_flush_does_nothing() {
    let s = RwSignal::new(0);
    let runs = counted(s);
    Effect::batch(|| {
        Runtime::batch_without_flush(|| {
            s.set(1);
            Effect::batch(Effect::flush);
            assert_eq!(runs.get(), 0, "inside");
        });
        Effect::flush();
        assert_eq!(runs.get(), 1, "in the batch around it");
    });
    Runtime::batch_without_flush(|| s.set(2));
    assert_eq!(runs.get(), 2, "at its end");
}

#[test]
fn after_a_panic_in_a_batch_without_flush_a_flush_runs_what_was_queued() {
    let s = RwSignal::new(0);
    let runs = counted(s);
    Effect::batch(|| {
        let caught = catch_unwind(AssertUnwindSafe(|| {
            Runtime::batch_without_flush(|| {
                s.set(1);
                panic!("in the layout");
            })
        }));
        assert!(caught.is_err());
        assert_eq!(runs.get(), 0, "a panic runs nothing");
        Effect::flush();
        assert_eq!(runs.get(), 1);
    });
    s.set(2);
    assert_eq!(runs.get(), 2, "a write outside of any batch runs at once");
}
