//! Waiting until a window has no work left.
//!
//! [`HeadlessHarness::settle`](crate::headless::HeadlessHarness::settle) and
//! [`AutomationHandle::settle`](crate::automation::AutomationHandle::settle) return once nothing
//! is pending on a window's UI thread: queued effects, update messages and the passes they need,
//! values sent to that thread and not yet handed over, timers due on the window's clock, and
//! the work an app registers with a [`PendingWork`] guard.
//!
//! ```
//! use floem::settle::PendingWork;
//!
//! let pending = PendingWork::current();
//! let worker = pending.clone();
//! std::thread::spawn(move || {
//!     let _loading = worker.guard("loading the file list");
//!     // ... the work; `settle` waits until the guard is dropped.
//! });
//! ```

use std::collections::BTreeMap;
use std::fmt;
use std::panic::Location;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::{self, ThreadId};

use parking_lot::{Condvar, Mutex};

use crate::automation::AutomationError;
use crate::platform::{Duration, Instant};

/// How long a settle waits when the call names no bound.
pub const DEFAULT_SETTLE_BOUND: Duration = Duration::from_secs(10);

/// Work an app has started and not finished, which a settle of the thread that made this handle
/// waits for.
///
/// Get it on the UI thread with [`PendingWork::current`], clone it and send it to any thread,
/// and make a [`PendingGuard`] when work starts. A settle of another thread ignores it.
#[derive(Clone)]
pub struct PendingWork {
    inner: Arc<Guards>,
}

struct Guards {
    thread: ThreadId,
    next: AtomicU64,
    live: Mutex<BTreeMap<u64, (String, &'static Location<'static>)>>,
}

thread_local! {
    static CURRENT: Arc<Guards> = Arc::new(Guards {
        thread: thread::current().id(),
        next: AtomicU64::new(0),
        live: Mutex::new(BTreeMap::new()),
    });
}

impl PendingWork {
    /// The handle a settle of this thread waits on.
    pub fn current() -> Self {
        Self {
            inner: CURRENT.with(Arc::clone),
        }
    }

    /// Marks work as pending until the guard is dropped. `label` names it in a
    /// [`SettleError`], with where the guard was made.
    #[track_caller]
    pub fn guard(&self, label: impl Into<String>) -> PendingGuard {
        let id = self.inner.next.fetch_add(1, Ordering::Relaxed);
        self.inner
            .live
            .lock()
            .insert(id, (label.into(), Location::caller()));
        PendingGuard {
            inner: self.inner.clone(),
            id,
        }
    }
}

impl fmt::Debug for PendingWork {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingWork")
            .field("thread", &self.inner.thread)
            .finish_non_exhaustive()
    }
}

/// Pending work, from [`PendingWork::guard`]. Dropping it marks the work done.
#[must_use = "the work is done when the guard is dropped"]
pub struct PendingGuard {
    inner: Arc<Guards>,
    id: u64,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        self.inner.live.lock().remove(&self.id);
        wake();
        crate::app::Application::send_proxy_event_to(
            self.inner.thread,
            crate::app::UserEvent::Idle,
        );
    }
}

impl fmt::Debug for PendingGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let live = self.inner.live.lock();
        let (label, site) = &live[&self.id];
        f.debug_struct("PendingGuard")
            .field("label", label)
            .field("site", site)
            .finish()
    }
}

/// What kind of work a settle found pending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingKind {
    /// Effects queued to run.
    Effects,
    /// Values sent from another thread, as through a
    /// [`Scope::create_sender`](crate::reactive::Scope::create_sender), and not yet handed over.
    SentValues,
    /// Update messages, the style, layout and box-tree passes they need, or something asked of the
    /// app, such as to quit.
    Updates,
    /// Timers due on the window's clock.
    Timers,
    /// A live [`PendingGuard`].
    Guard,
}

/// One item a settle found pending.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingItem {
    pub kind: PendingKind,
    /// The guard's label, for [`PendingKind::Guard`].
    pub label: Option<String>,
    /// Where the guard was made, for [`PendingKind::Guard`].
    pub site: Option<&'static Location<'static>>,
}

impl PendingItem {
    pub(crate) fn of(kind: PendingKind) -> Self {
        Self {
            kind,
            label: None,
            site: None,
        }
    }
}

impl fmt::Display for PendingItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            PendingKind::Effects => f.write_str("effects queued to run"),
            PendingKind::SentValues => f.write_str("values sent from another thread"),
            PendingKind::Updates => f.write_str("update messages or passes"),
            PendingKind::Timers => f.write_str("timers due"),
            PendingKind::Guard => write!(
                f,
                "guard {:?} made at {}",
                self.label.as_deref().unwrap_or_default(),
                self.site.map_or_else(String::new, ToString::to_string)
            ),
        }
    }
}

/// Why a settle failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettleError {
    /// Work was still pending when the bound ran out.
    Pending(Vec<PendingItem>),
    /// An [`AutomationHandle`](crate::automation::AutomationHandle) call failed. A harness's own
    /// settle never returns this.
    Automation(AutomationError),
}

impl fmt::Display for SettleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SettleError::Pending(items) => {
                f.write_str("still pending when the settle bound ran out:")?;
                for item in items {
                    write!(f, "\n  {item}")?;
                }
                Ok(())
            }
            SettleError::Automation(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for SettleError {}

impl From<AutomationError> for SettleError {
    fn from(error: AutomationError) -> Self {
        SettleError::Automation(error)
    }
}

/// The live guards a settle of this thread waits for.
pub(crate) fn guards_here() -> Vec<PendingItem> {
    CURRENT.with(|guards| {
        guards
            .live
            .lock()
            .values()
            .map(|(label, site)| PendingItem {
                kind: PendingKind::Guard,
                label: Some(label.clone()),
                site: Some(site),
            })
            .collect()
    })
}

/// Counts the events that can end a settle's wait: a guard dropped, a value sent.
static WAKES: Mutex<u64> = Mutex::new(0);
static WOKEN: Condvar = Condvar::new();

/// Wakes every settle waiting for a guard or a sent value, on any thread.
pub(crate) fn wake() {
    *WAKES.lock() += 1;
    WOKEN.notify_all();
}

fn wakes() -> u64 {
    *WAKES.lock()
}

/// Waits until [`wake`] runs after `seen` was read, or until `deadline`.
fn wait_for_wake(seen: u64, deadline: Instant) {
    let mut wakes = WAKES.lock();
    while *wakes == seen {
        let left = deadline.saturating_duration_since(Instant::now());
        if WOKEN.wait_for(&mut wakes, left).timed_out() {
            return;
        }
    }
}

/// Runs `pass` until `pending` finds nothing left, waiting while only guards are pending, and
/// fails with what is left once `bound` has passed.
pub(crate) fn settle_with(
    bound: Duration,
    mut pass: impl FnMut(),
    mut pending: impl FnMut() -> Vec<PendingItem>,
) -> Result<(), SettleError> {
    let deadline = Instant::now() + bound;
    loop {
        let seen = wakes();
        pass();
        let left = pending();
        if left.is_empty() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(SettleError::Pending(left));
        }
        if left.iter().all(|item| item.kind == PendingKind::Guard) {
            wait_for_wake(seen, deadline);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};

    use floem_reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate};

    use super::{PendingItem, PendingKind, PendingWork, SettleError};
    use crate::Timer;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::views::Empty;

    fn harness() -> HeadlessHarness {
        let root = TestRoot::new();
        HeadlessHarness::new(root, Empty::new())
    }

    #[test]
    fn a_value_sent_from_a_worker_through_an_ext_action_shows_after_settle() {
        let mut harness = harness();
        let value = RwSignal::new(0);
        let send = Scope::new().create_sender(move |v| value.set(v));
        thread::spawn(move || send(7)).join().unwrap();
        harness.process_update_messages();
        assert_eq!(value.get_untracked(), 0, "seen without a settle");
        harness.settle().unwrap();
        assert_eq!(value.get_untracked(), 7);
    }

    #[test]
    fn another_threads_ext_action_stays_queued_for_that_threads_settle() {
        let (send_tx, send_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let other = thread::spawn(move || {
            let mut harness = harness();
            let value = RwSignal::new(0);
            send_tx
                .send(Scope::new().create_sender(move |v| value.set(v)))
                .unwrap();
            go_rx.recv().unwrap();
            harness.process_update_messages();
            let before = value.get_untracked();
            harness.settle().unwrap();
            (before, value.get_untracked())
        });
        let send_other = send_rx.recv().unwrap();
        let mut harness = harness();
        let guard = PendingWork::current().guard("firing the other thread's action");
        let worker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            send_other(5);
            drop(guard);
        });
        harness.settle().unwrap();
        worker.join().unwrap();
        go_tx.send(()).unwrap();
        assert_eq!(other.join().unwrap(), (0, 5));
    }

    #[test]
    fn a_guard_holds_settle_until_it_is_dropped() {
        let mut harness = harness();
        let guard = PendingWork::current().guard("loading");
        let start = Instant::now();
        let worker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            drop(guard);
        });
        harness.settle().unwrap();
        let waited = start.elapsed();
        assert!(
            waited >= Duration::from_millis(100) && waited < Duration::from_secs(5),
            "{waited:?}"
        );
        worker.join().unwrap();
    }

    #[test]
    fn a_timer_left_due_by_a_pass_is_run_by_the_same_settle() {
        let mut harness = harness();
        let fired = Rc::new(Cell::new(0));
        let first = fired.clone();
        Timer::after(Duration::ZERO, move || {
            first.set(1);
            let second = first.clone();
            Timer::after(Duration::ZERO, move || second.set(2));
        });
        let result = harness.settle_within(Duration::from_secs(2));
        assert_eq!((result, fired.get()), (Ok(()), 2));
    }

    #[test]
    fn an_ext_action_left_fired_by_a_pass_is_run_by_the_same_settle() {
        let mut harness = harness();
        let value = RwSignal::new(0);
        let send = Scope::new().create_sender(move |v| value.set(v));
        Timer::after(Duration::ZERO, move || send(9));
        let result = harness.settle_within(Duration::from_secs(2));
        assert_eq!((result, value.get_untracked()), (Ok(()), 9));
    }

    #[test]
    fn updates_left_by_a_pass_are_run_by_the_same_settle() {
        use crate::event::listener;
        use crate::views::Decorators;

        let root = TestRoot::new();
        let width = RwSignal::new(10.0);
        let view = Empty::new()
            .style(move |s| s.width(width.get()).height(10.0))
            .on_event_stop(listener::UpdatePhaseComplete, move |_, _| {
                if width.get_untracked() != 200.0 {
                    width.set(200.0);
                }
            });
        let id = crate::view::View::id(&view);
        let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 100.0);
        let result = harness.settle_within(Duration::from_secs(2));
        let laid_out = id.layout().map(|layout| layout.size.width);
        assert_eq!((result, laid_out), (Ok(()), Some(200.0)));
    }

    #[test]
    fn a_running_transition_does_not_hold_settle() {
        use crate::peniko::color::palette;
        use crate::style::{Background, Transition};
        use crate::views::Decorators;

        let root = TestRoot::new();
        let view = Empty::new().style(|s| {
            s.size(100.0, 100.0)
                .background(palette::css::WHITE)
                .hover(|s| s.background(palette::css::BLUE))
                .transition(Background, Transition::linear(Duration::from_secs(1)))
        });
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.pointer_move(50.0, 50.0);
        harness.pointer_move(150.0, 150.0);
        harness.pointer_move(50.0, 50.0);
        let start = Instant::now();
        let result = harness.settle_within(Duration::from_secs(2));
        assert_eq!(result, Ok(()), "after {:?}", start.elapsed());
    }

    /// What every one of some settles leaves pending. A settle can also leave what another test has
    /// just handed to all threads, as a scope that it disposed of on a thread of its own.
    #[track_caller]
    fn left_by_each(mut settle: impl FnMut() -> Result<(), SettleError>) -> Vec<PendingItem> {
        let mut left: Option<Vec<PendingItem>> = None;
        for _ in 0..20 {
            let Err(SettleError::Pending(items)) = settle() else {
                panic!("the settle did not fail on the guard");
            };
            let in_all = match left.take() {
                Some(before) => before.into_iter().filter(|i| items.contains(i)).collect(),
                None => items,
            };
            if in_all.len() == 1 {
                return in_all;
            }
            left = Some(in_all);
        }
        left.unwrap()
    }

    #[test]
    fn a_guard_never_dropped_fails_the_settle_naming_its_label_and_site() {
        let mut harness = harness();
        let _guard = PendingWork::current().guard("never done");
        let made_at = (file!(), line!() - 1);
        let items = left_by_each(|| harness.settle_within(Duration::from_millis(50)));
        let [
            PendingItem {
                kind: PendingKind::Guard,
                label: Some(label),
                site: Some(site),
            },
        ] = items.as_slice()
        else {
            panic!("{items:?}");
        };
        assert_eq!(label, "never done");
        assert_eq!((site.file(), site.line()), made_at);
    }

    #[test]
    fn another_harnesss_guard_does_not_hold_this_settle() {
        let (held_tx, held_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel::<()>();
        let other = thread::spawn(move || {
            let _harness = harness();
            let _guard = PendingWork::current().guard("the other harness's work");
            held_tx.send(()).unwrap();
            done_rx.recv().unwrap();
        });
        held_rx.recv().unwrap();
        let mut harness = harness();
        let result = harness.settle_within(Duration::from_secs(5));
        done_tx.send(()).unwrap();
        other.join().unwrap();
        assert_eq!(result, Ok(()));
    }

    #[test]
    fn a_due_timer_runs_in_settle_and_one_not_due_neither_runs_nor_holds_it() {
        let mut harness = harness();
        let fired = Rc::new(Cell::new((false, false)));
        let now = fired.clone();
        Timer::after(Duration::ZERO, move || now.set((true, now.get().1)));
        let later = fired.clone();
        Timer::after(Duration::from_secs(1), move || {
            later.set((later.get().0, true))
        });
        harness.settle_within(Duration::from_secs(5)).unwrap();
        assert_eq!(fired.get(), (true, false));
        harness.advance_clock(Duration::from_secs(1));
        harness.settle().unwrap();
        assert_eq!(fired.get(), (true, true));
    }

    #[test]
    fn a_chain_of_effects_across_ext_actions_and_timers_is_applied_in_one_settle() {
        let mut harness = harness();
        let (a, b, c) = (RwSignal::new(0), RwSignal::new(0), RwSignal::new(0));
        let to_b = Scope::new();
        Effect::new(move |_| {
            let value = a.get();
            if value > 0 {
                to_b.create_sender(move |v| b.set(v))(value + 1);
            }
        });
        Effect::new(move |_| {
            let value = b.get();
            if value > 0 {
                Timer::after(Duration::ZERO, move || c.set(value + 1));
            }
        });
        a.set(1);
        harness.settle().unwrap();
        assert_eq!((a.get(), b.get(), c.get()), (1, 2, 3));
    }

    /// Serves `harness`'s automation requests until `call` returns.
    fn serve_until<T: Send + 'static>(
        harness: &mut HeadlessHarness,
        call: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        let caller = thread::spawn(call);
        while !caller.is_finished() {
            harness.serve_automation();
            thread::sleep(Duration::from_millis(5));
        }
        caller.join().unwrap()
    }

    #[test]
    fn an_automation_settle_on_a_harness_replies_once_idle() {
        let mut harness = harness();
        let (handle, window) = (harness.automation_handle(), harness.window_id());
        let value = RwSignal::new(0);
        let send = Scope::new().create_sender(move |v| value.set(v));
        let guard = PendingWork::current().guard("sending");
        let start = Instant::now();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            send(3);
            drop(guard);
        });
        let result = serve_until(&mut harness, move || {
            futures::executor::block_on(handle.settle(window))
        });
        assert_eq!(result, Ok(()));
        assert!(
            start.elapsed() >= Duration::from_millis(100),
            "{:?}",
            start.elapsed()
        );
        assert_eq!(value.get_untracked(), 3);
    }

    #[test]
    fn an_automation_settle_on_a_harness_fails_after_its_bound_naming_the_guard() {
        let mut harness = harness();
        let (handle, window) = (harness.automation_handle(), harness.window_id());
        let _guard = PendingWork::current().guard("never done");
        let items = left_by_each(|| {
            let handle = handle.clone();
            serve_until(&mut harness, move || {
                futures::executor::block_on(handle.settle_within(window, Duration::from_millis(50)))
            })
        });
        let labels: Vec<_> = items.iter().map(|item| item.label.as_deref()).collect();
        assert_eq!(labels, [Some("never done")]);
    }

    #[test]
    fn an_automation_settle_on_the_ui_thread_fails() {
        let harness = harness();
        let handle = harness.automation_handle();
        let result = futures::executor::block_on(handle.settle(harness.window_id()));
        assert_eq!(
            result,
            Err(SettleError::Automation(
                crate::automation::AutomationError::OnUiThread
            ))
        );
    }
}
