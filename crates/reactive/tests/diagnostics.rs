//! Diagnostics for disposed signals: an access that panics says the signal was disposed and,
//! in debug builds, where it was created and accessed; and disposing a signal warns when it
//! disposes an effect from outside every scope being disposed.

use std::cell::Cell;
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use floem_reactive::{
    BaseSignal, DerivedRwSignal, Effect, Memo, RwSignal, Scope, SignalGet, SignalRead, SignalTrack,
    SignalTracker, SignalUpdate, SignalWith, SyncBaseSignal, SyncDerivedRwSignal, Trigger,
    UpdaterEffect,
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

/// `file:line` of a line in this file, as a creation or access site prints it.
fn site(line: u32) -> String {
    format!("{}:{line}:", file!())
}

/// The message `f` panics with.
fn panic_message(f: impl FnOnce()) -> String {
    let payload = catch_unwind(AssertUnwindSafe(f)).expect_err("the access panics");
    if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else if let Some(s) = payload.downcast_ref::<&str>() {
        s.to_string()
    } else {
        panic!("unexpected panic payload")
    }
}

/// Checks a disposed-access panic message: it says so, and names both sites in debug builds.
fn assert_disposed(what: &str, message: &str, created: u32, accessed: u32) {
    assert!(
        message.contains("disposed"),
        "{what}: says the signal was disposed: {message}"
    );
    if cfg!(debug_assertions) {
        assert!(
            message.contains(&site(created)),
            "{what}: names the creation site line {created}: {message}"
        );
        assert!(
            message.contains(&site(accessed)),
            "{what}: names the access site line {accessed}: {message}"
        );
    }
}

/// The message `$access` panics with, and its line.
macro_rules! accessed {
    ($access:expr) => {
        (
            panic_message(|| {
                $access;
            }),
            line!(),
        )
    };
}

/// A scope whose signal `make` creates, already disposed.
fn disposed<T: 'static>(make: impl FnOnce() -> T) -> T {
    let scope = Scope::new();
    let made = scope.enter(make);
    scope.dispose();
    made
}

#[test]
fn get_on_a_disposed_signal_names_its_creation_and_access_sites() {
    let (signal, created) = disposed(|| (RwSignal::new(1), line!()));
    let (message, accessed) = accessed!(signal.get());
    assert_disposed("get", &message, created, accessed);
}

#[test]
fn every_panicking_accessor_on_a_disposed_signal_names_its_sites() {
    let (signal, created) = disposed(|| (RwSignal::new(1), line!()));

    let (message, accessed) = accessed!(signal.with(|_| ()));
    assert_disposed("with", &message, created, accessed);
    let (message, accessed) = accessed!(signal.get_untracked());
    assert_disposed("get_untracked", &message, created, accessed);
    let (message, accessed) = accessed!(signal.track());
    assert_disposed("track", &message, created, accessed);
    let (message, accessed) = accessed!(signal.read_untracked());
    assert_disposed("read_untracked", &message, created, accessed);
    let (message, accessed) = accessed!(signal.with_untracked(|_| ()));
    assert_disposed("with_untracked", &message, created, accessed);
    let (message, accessed) = accessed!(signal.read());
    assert_disposed("read", &message, created, accessed);
    let read = signal.read_only();
    let (message, accessed) = accessed!(read.get());
    assert_disposed("ReadSignal::get", &message, created, accessed);
}

#[test]
fn a_disposed_sync_signal_names_its_sites() {
    let (signal, created) = disposed(|| (RwSignal::new_sync(1), line!()));
    let (message, accessed) = accessed!(signal.with(|_| ()));
    assert_disposed("sync with", &message, created, accessed);
}

#[test]
fn a_disposed_memo_names_its_sites() {
    let (memo, created) = disposed(|| (Memo::new(|_| 1), line!()));
    let (message, accessed) = accessed!(memo.get());
    assert_disposed("Memo::get", &message, created, accessed);
}

#[test]
fn a_disposed_derived_signal_names_its_sites() {
    let (derived, created) = disposed(|| {
        let (signal, created) = (RwSignal::new(1), line!());
        (DerivedRwSignal::new(signal, |v| *v, |v| *v), created)
    });
    let (message, accessed) = accessed!(derived.get());
    assert_disposed("DerivedRwSignal::get", &message, created, accessed);
}

#[test]
fn a_disposed_trigger_names_its_sites() {
    let (trigger, created) = disposed(|| (Trigger::new(), line!()));
    let (message, accessed) = accessed!(trigger.track());
    assert_disposed("Trigger::track", &message, created, accessed);
}

#[test]
fn writes_to_a_disposed_signal_do_nothing() {
    let signal = disposed(|| RwSignal::new(1));
    signal.set(2);
    signal.update(|v| *v += 1);
    assert_eq!(signal.try_get_untracked(), None);
    let trigger = disposed(Trigger::new);
    trigger.notify();
}

/// A `tracing` layer that keeps each warning's fields as text.
struct Warnings(Arc<Mutex<Vec<String>>>);

struct Fields(String);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0, "{}={value:?} ", field.name());
    }
}

impl<S: Subscriber> Layer<S> for Warnings {
    fn on_event(&self, event: &Event<'_>, _cx: Context<'_, S>) {
        if *event.metadata().level() == Level::WARN {
            let mut fields = Fields(String::new());
            event.record(&mut fields);
            self.0.lock().unwrap().push(fields.0);
        }
    }
}

/// The warnings logged while `f` runs.
fn warnings(f: impl FnOnce()) -> Vec<String> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::registry().with(Warnings(seen.clone()));
    keep_idle_dispatchers();
    tracing::subscriber::with_default(subscriber, f);
    seen.lock().unwrap().clone()
}

/// `debug` in debug builds; release builds log no warning.
fn in_debug(debug: usize) -> usize {
    if cfg!(debug_assertions) { debug } else { 0 }
}

/// A counter of runs, and a closure that bumps it.
fn runs() -> (Rc<Cell<u32>>, impl Fn() + Clone) {
    let count = Rc::new(Cell::new(0));
    let bump = {
        let count = count.clone();
        move || count.set(count.get() + 1)
    };
    (count, bump)
}

#[test]
fn disposing_a_signal_read_by_an_effect_in_a_sibling_scope_warns_once() {
    let parent = Scope::new();
    let (owner, reader) = (parent.create_child(), parent.create_child());
    let (signal, signal_line) = owner.enter(|| (RwSignal::new(0), line!()));
    let (count, bump) = runs();
    let effect_line = reader.enter(|| {
        let effect = move |_| {
            bump();
            signal.track();
        };
        (Effect::new(effect), line!()).1
    });

    let logged = warnings(|| owner.dispose());
    assert_eq!(logged.len(), in_debug(1), "one warning: {logged:?}");
    if cfg!(debug_assertions) {
        assert!(
            logged[0].contains(&site(signal_line)),
            "names the signal: {logged:?}"
        );
        assert!(
            logged[0].contains(&site(effect_line)),
            "names the effect: {logged:?}"
        );
    }
    assert_eq!(count.get(), 1);
    signal.set(1);
    assert_eq!(count.get(), 1, "the effect no longer runs");
}

#[test]
fn an_effect_under_another_root_scope_warns() {
    let owner = Scope::new();
    let signal = owner.enter(|| RwSignal::new(0));
    Scope::new().enter(|| Effect::new(move |_| signal.track()));

    let logged = warnings(|| owner.dispose());
    assert_eq!(logged.len(), in_debug(1), "one warning: {logged:?}");
}

#[test]
fn an_updater_and_a_memo_outside_the_disposed_scope_warn() {
    let owner = Scope::new();
    let signal = owner.enter(|| RwSignal::new(0));
    Scope::new().enter(|| {
        UpdaterEffect::new(move || signal.get(), |_| {});
        Memo::new(move |_| signal.get());
    });

    let logged = warnings(|| owner.dispose());
    assert_eq!(logged.len(), in_debug(2), "one warning each: {logged:?}");
}

#[test]
fn an_effect_inside_the_disposed_scope_or_under_it_does_not_warn() {
    let scope = Scope::new();
    let inner = scope.create_child();
    scope.enter(|| {
        let signal = RwSignal::new(0);
        Effect::new(move |_| signal.track());
        inner.enter(|| Effect::new(move |_| signal.track()));
    });

    let logged = warnings(|| scope.dispose());
    assert!(logged.is_empty(), "no warning: {logged:?}");
}

#[test]
fn disposing_a_scope_warns_for_an_outside_reader_and_not_for_the_cascade_under_it() {
    let outer_line = Cell::new(0);
    let logged = warnings(|| {
        // Repeated so the cascade visits ids in more than one hash order; the warning for a
        // pair of sites is logged once, so a wrong one shows as a second warning.
        for _ in 0..8 {
            let owner = Scope::new();
            let signal = owner.enter(|| RwSignal::new(0));
            Scope::new().enter(|| {
                let outer = move |_| {
                    signal.track();
                    let own = RwSignal::new(0);
                    Effect::new(move |_| own.track());
                };
                outer_line.set((Effect::new(outer), line!()).1);
            });
            owner.dispose();
        }
    });
    assert_eq!(
        logged.len(),
        in_debug(1),
        "a warning for the outer effect only: {logged:?}"
    );
    if cfg!(debug_assertions) {
        assert!(
            logged[0].contains(&site(outer_line.get())),
            "names the outer effect: {logged:?}"
        );
    }
}

#[test]
fn an_effect_outside_an_inner_scope_but_inside_the_disposed_one_does_not_warn() {
    for _ in 0..8 {
        let outer = Scope::new();
        let inner = outer.create_child();
        let signal = inner.enter(|| RwSignal::new(0));
        outer.enter(|| Effect::new(move |_| signal.track()));

        let logged = warnings(|| outer.dispose());
        assert!(logged.is_empty(), "no warning: {logged:?}");
    }
}

#[test]
fn a_tracker_whose_signal_is_disposed_does_not_warn() {
    let owner = Scope::new();
    let signal = owner.enter(|| RwSignal::new(0));
    let tracker = SignalTracker::new(|| {});
    tracker.track(move || signal.track());

    let logged = warnings(|| owner.dispose());
    assert!(logged.is_empty(), "no warning: {logged:?}");
}

#[test]
fn the_same_signal_and_effect_sites_warn_once() {
    let logged = warnings(|| {
        for _ in 0..3 {
            let owner = Scope::new();
            let signal = owner.enter(|| RwSignal::new(0));
            Scope::new().enter(|| Effect::new(move |_| signal.track()));
            owner.dispose();
        }
    });
    assert_eq!(
        logged.len(),
        in_debug(1),
        "one warning for the pair: {logged:?}"
    );
}

#[test]
fn an_effect_rerun_disposing_its_own_signal_and_reader_does_not_warn() {
    let scope = Scope::new();
    let trigger = scope.enter(|| RwSignal::new(0));
    scope.enter(|| {
        Effect::new(move |_| {
            trigger.track();
            let own = RwSignal::new(0);
            Effect::new(move |_| own.track());
        });
    });

    let logged = warnings(|| {
        for i in 1..=8 {
            trigger.set(i);
        }
    });
    assert!(logged.is_empty(), "no warning: {logged:?}");
}

#[test]
fn a_memo_recompute_disposing_its_own_signal_and_reader_does_not_warn() {
    let scope = Scope::new();
    let trigger = scope.enter(|| RwSignal::new(0));
    let memo = scope.enter(|| {
        Memo::new(move |_| {
            let value = trigger.get();
            let own = RwSignal::new(0);
            Effect::new(move |_| own.track());
            value
        })
    });

    let logged = warnings(|| {
        for i in 1..=8 {
            trigger.set(i);
            memo.get();
        }
    });
    assert!(logged.is_empty(), "no warning: {logged:?}");
}

#[test]
fn an_effect_in_the_disposed_scope_that_reads_its_own_signal_with_its_reader_does_not_warn() {
    let logged = warnings(|| {
        for _ in 0..8 {
            let scope = Scope::new();
            scope.enter(|| {
                Effect::new(move |_| {
                    let own = RwSignal::new(0);
                    own.track();
                    Effect::new(move |_| own.track());
                });
            });
            scope.dispose();
        }
    });
    assert!(logged.is_empty(), "no warning: {logged:?}");
}

#[test]
fn a_derived_signal_made_in_a_disposed_scope_names_its_creation_and_access_sites() {
    let signal = RwSignal::new(1);
    let (derived, created) = disposed(|| (DerivedRwSignal::new(signal, |v| *v, |v| *v), line!()));
    let (message, accessed) = accessed!(derived.get());
    assert_disposed("DerivedRwSignal::get", &message, created, accessed);

    let signal = RwSignal::new_sync(1);
    let (derived, created) =
        disposed(|| (SyncDerivedRwSignal::new(signal, |v| *v, |v| *v), line!()));
    let (message, accessed) = accessed!(derived.get());
    assert_disposed("SyncDerivedRwSignal::get", &message, created, accessed);
}

#[test]
fn a_signal_disposed_long_ago_still_names_its_creation_site() {
    let (signal, created) = disposed(|| (RwSignal::new(1), line!()));
    for _ in 0..10_000 {
        let other = disposed(|| RwSignal::new(0));
        let _ = other.try_get_untracked();
    }
    let (message, accessed) = accessed!(signal.get());
    assert_disposed("get long after", &message, created, accessed);
}

#[test]
fn a_derived_signals_try_forms_return_none_when_its_own_signals_are_disposed() {
    let source = RwSignal::new(1);
    let derived = disposed(|| DerivedRwSignal::new(source, |v| *v, |v| *v));
    assert_eq!(derived.try_get(), None);
    assert_eq!(derived.try_get_untracked(), None);

    let sync_source = RwSignal::new_sync(1);
    let sync_derived = disposed(|| SyncDerivedRwSignal::new(sync_source, |v| *v, |v| *v));
    assert_eq!(sync_derived.try_get(), None);
    assert_eq!(sync_derived.try_get_untracked(), None);
}

#[test]
fn writes_to_a_derived_signal_whose_own_signals_are_disposed_do_nothing() {
    let source = RwSignal::new(1);
    let derived = disposed(|| DerivedRwSignal::new(source, |v| *v, |v| *v));
    derived.set(2);
    derived.update(|v| *v += 1);
    assert_eq!(derived.try_update(|v| *v += 1), None);
    assert_eq!(derived.try_with(|v| v.copied()), None);
    assert_eq!(derived.try_with_untracked(|v| v.copied()), None);
    assert_eq!(source.get_untracked(), 1);

    let sync_source = RwSignal::new_sync(1);
    let sync_derived = disposed(|| SyncDerivedRwSignal::new(sync_source, |v| *v, |v| *v));
    sync_derived.set(2);
    sync_derived.update(|v| *v += 1);
    assert_eq!(sync_derived.try_update(|v| *v += 1), None);
    assert_eq!(sync_derived.try_with(|v| v.copied()), None);
    assert_eq!(sync_source.get_untracked(), 1);
}

#[test]
fn an_effect_bound_to_a_scope_with_track_does_not_warn_when_the_scope_goes() {
    let bound = Scope::new();
    let (count, bump) = runs();
    Scope::new().enter(|| {
        Effect::new(move |_| {
            bump();
            bound.track();
        })
    });

    let logged = warnings(|| bound.dispose());
    assert!(logged.is_empty(), "no warning: {logged:?}");
    assert_eq!(count.get(), 1);
}

#[test]
fn values_made_by_a_scopes_create_methods_name_the_caller() {
    let scope = Scope::new();
    let ((read, _), read_line) = (scope.create_signal(1), line!());
    let (rw, rw_line) = (scope.create_rw_signal(1), line!());
    let ((sync_read, _), sync_read_line) = (scope.create_sync_signal(1), line!());
    let (sync_rw, sync_rw_line) = (scope.create_sync_rw_signal(1), line!());
    let ((local_read, _), local_read_line) = (scope.create_local_signal(1), line!());
    let (local_rw, local_rw_line) = (scope.create_local_rw_signal(1), line!());
    let (memo, memo_line) = (scope.create_memo(|_| 1), line!());
    let (trigger, trigger_line) = (scope.create_trigger(), line!());
    scope.dispose();

    let (message, accessed) = accessed!(read.get());
    assert_disposed("create_signal", &message, read_line, accessed);
    let (message, accessed) = accessed!(rw.get());
    assert_disposed("create_rw_signal", &message, rw_line, accessed);
    let (message, accessed) = accessed!(sync_read.get());
    assert_disposed("create_sync_signal", &message, sync_read_line, accessed);
    let (message, accessed) = accessed!(sync_rw.get());
    assert_disposed("create_sync_rw_signal", &message, sync_rw_line, accessed);
    let (message, accessed) = accessed!(local_read.get());
    assert_disposed("create_local_signal", &message, local_read_line, accessed);
    let (message, accessed) = accessed!(local_rw.get());
    assert_disposed("create_local_rw_signal", &message, local_rw_line, accessed);
    let (message, accessed) = accessed!(memo.get());
    assert_disposed("create_memo", &message, memo_line, accessed);
    let (message, accessed) = accessed!(trigger.track());
    assert_disposed("create_trigger", &message, trigger_line, accessed);
}

#[test]
fn readers_made_by_a_scopes_create_methods_name_the_caller() {
    let owner = Scope::new();
    let signal = owner.enter(|| RwSignal::new(0));
    let reader = Scope::new();
    let effect_line = (reader.create_effect(move |_| signal.track()), line!()).1;
    let updater_line = (reader.create_updater(move || signal.get(), |_| {}), line!()).1;
    let memo_line = (reader.create_memo(move |_| signal.get()), line!()).1;

    let logged = warnings(|| owner.dispose());
    assert_eq!(logged.len(), in_debug(3), "one warning each: {logged:?}");
    if cfg!(debug_assertions) {
        for (what, line) in [
            ("create_effect", effect_line),
            ("create_updater", updater_line),
            ("create_memo", memo_line),
        ] {
            assert!(
                logged.iter().any(|w| w.contains(&site(line))),
                "{what}: a warning names line {line}: {logged:?}"
            );
        }
    }
}

#[test]
fn dropping_a_base_signal_names_the_caller_in_the_warning() {
    let (local, local_line) = (BaseSignal::new(0), line!());
    let (sync, sync_line) = (SyncBaseSignal::new(0), line!());
    let (local_read, sync_read) = (local.read_only(), sync.read_only());
    Scope::new().enter(|| {
        Effect::new(move |_| local_read.track());
        Effect::new(move |_| sync_read.track());
    });

    let logged = warnings(|| drop((local, sync)));
    assert_eq!(logged.len(), in_debug(2), "one warning each: {logged:?}");
    if cfg!(debug_assertions) {
        for (what, line) in [("BaseSignal", local_line), ("SyncBaseSignal", sync_line)] {
            assert!(
                logged.iter().any(|w| w.contains(&site(line))),
                "{what}: a warning names line {line}: {logged:?}"
            );
        }
    }
}

#[test]
fn disposing_a_scope_stops_the_effect_and_updater_its_create_methods_made() {
    let signal = RwSignal::new(0);
    let (effect_runs, bump_effect) = runs();
    let (updater_runs, bump_updater) = runs();
    let scope = Scope::new();
    scope.create_effect(move |_| {
        signal.track();
        bump_effect();
    });
    scope.create_updater(move || signal.get(), move |_| bump_updater());
    signal.set(1);
    assert_eq!((effect_runs.get(), updater_runs.get()), (2, 1));

    scope.dispose();
    signal.set(2);
    assert_eq!(
        (effect_runs.get(), updater_runs.get()),
        (2, 1),
        "neither runs after its scope is disposed"
    );
}

/// The diagnostics a hook receives on this thread while `f` runs.
fn hooked(f: impl FnOnce()) -> Vec<floem_reactive::Diagnostic> {
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let hook = {
        let seen = seen.clone();
        floem_reactive::on_diagnostic(move |diagnostic| seen.borrow_mut().push(diagnostic.clone()))
    };
    f();
    drop(hook);
    seen.take()
}

/// Disposes a signal that an effect outside its scope reads. Returns the signal's and the
/// effect's lines.
fn dispose_an_outside_reader() -> (u32, u32) {
    let owner = Scope::new();
    let (signal, signal_line) = owner.enter(|| (RwSignal::new(0), line!()));
    let effect_line = Scope::new().enter(|| (Effect::new(move |_| signal.track()), line!()).1);
    owner.dispose();
    (signal_line, effect_line)
}

/// Starts two effects that write each other's sources until the run limit skips one, in one
/// flush.
fn run_past_the_limit() {
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let start = RwSignal::new(false);
    Effect::new(move |_| {
        a.get();
        if start.get_untracked() {
            b.update(|v| *v += 1);
        }
    });
    Effect::new(move |_| {
        b.get();
        if start.get_untracked() {
            a.update(|v| *v += 1);
        }
    });
    start.set(true);
    a.update(|v| *v += 1);
}

#[test]
fn an_effect_past_the_run_limit_reaches_the_hook() {
    let raised = hooked(run_past_the_limit);
    let kinds: Vec<_> = raised.iter().map(|d| d.kind).collect();
    assert_eq!(
        kinds,
        [floem_reactive::DiagnosticKind::RunLimit],
        "{raised:?}"
    );
    assert_eq!(raised[0].sites.len(), usize::from(cfg!(debug_assertions)));
}

#[test]
fn a_diagnostic_raised_on_another_thread_does_not_reach_this_threads_hook() {
    let mut there = Vec::new();
    let here = hooked(|| {
        there = std::thread::spawn(|| hooked(run_past_the_limit).len())
            .join()
            .map(|n| vec![n])
            .unwrap();
    });
    assert_eq!(there, [1], "the other thread's own hook got it");
    assert_eq!(here, [], "this thread's hook got none");
}

#[cfg(debug_assertions)]
#[test]
fn a_disposed_reader_reaches_the_hook_each_time_naming_the_signal_and_the_effect() {
    let mut lines = Vec::new();
    let raised = hooked(|| {
        for _ in 0..2 {
            lines.push(dispose_an_outside_reader());
        }
    });
    assert_eq!(raised.len(), 2, "{raised:?}");
    for (diagnostic, (signal, effect)) in raised.iter().zip(lines) {
        assert_eq!(
            diagnostic.kind,
            floem_reactive::DiagnosticKind::DisposedReader
        );
        let sites: Vec<_> = diagnostic
            .sites
            .iter()
            .map(|s| (s.file(), s.line()))
            .collect();
        assert_eq!(sites, [(file!(), signal), (file!(), effect)]);
    }
}

/// Every event logged while `f` runs, with its level and fields.
fn logs(f: impl FnOnce()) -> Vec<String> {
    struct All(Arc<Mutex<Vec<String>>>);
    impl<S: Subscriber> Layer<S> for All {
        fn on_event(&self, event: &Event<'_>, _cx: Context<'_, S>) {
            let mut fields = Fields(format!("{} ", event.metadata().level()));
            event.record(&mut fields);
            self.0.lock().unwrap().push(fields.0);
        }
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::registry().with(All(seen.clone()));
    keep_idle_dispatchers();
    tracing::subscriber::with_default(subscriber, f);
    seen.lock().unwrap().clone()
}

#[test]
fn the_tracing_output_is_the_same_with_and_without_a_hook() {
    // Each on a fresh thread: a thread warns once per pair of sites.
    let both = || {
        for _ in 0..2 {
            dispose_an_outside_reader();
        }
        run_past_the_limit();
    };
    let without = std::thread::spawn(move || logs(both)).join().unwrap();
    let with = std::thread::spawn(move || {
        let _hook = floem_reactive::on_diagnostic(|_| {});
        logs(both)
    })
    .join()
    .unwrap();
    assert_eq!(without.len(), in_debug(1) + 1, "{without:?}");
    assert_eq!(with, without);
}

#[cfg(not(debug_assertions))]
#[test]
fn without_debug_assertions_only_the_run_limit_reaches_the_hook() {
    assert_eq!(
        hooked(|| {
            dispose_an_outside_reader();
        }),
        []
    );
    let kinds: Vec<_> = hooked(run_past_the_limit).iter().map(|d| d.kind).collect();
    assert_eq!(kinds, [floem_reactive::DiagnosticKind::RunLimit]);
}
