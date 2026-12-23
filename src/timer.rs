use std::hash::{DefaultHasher, Hash, Hasher};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use floem_reactive::{SignalWith, UpdaterEffect};

use crate::app::{AppUpdateEvent, add_app_update_event};
use crate::platform::{Duration, Instant};
use crate::window::current::{current_root, in_this_window};

/// A function that is to run later, on the app's thread, in the window it was started from.
///
/// ```
/// use std::time::Duration;
/// use floem::prelude::*;
///
/// fn saved_note(shown: RwSignal<bool>) {
///     shown.set(true);
///     Timer::after(Duration::from_secs(2), move || shown.set(false));
/// }
/// ```
///
/// The handle is small enough to copy and keep. Dropping it does not stop the timer:
/// [`cancel`](Self::cancel) does. To start again each time something happens, keep the last one:
///
/// ```
/// # use std::time::Duration;
/// # use floem::prelude::*;
/// fn hide_when_idle(timer: RwSignal<Option<Timer>>, shown: RwSignal<bool>) {
///     if let Some(timer) = timer.get_untracked() {
///         timer.cancel();
///     }
///     let next = Timer::after(Duration::from_secs(2), move || shown.set(false));
///     timer.set(Some(next));
/// }
/// ```
///
/// Timers due at the same time run in the order they were started.
///
/// It stays on the thread it was started on, whose app runs it:
///
/// ```compile_fail,E0277
/// # use floem::prelude::*;
/// fn cancel_elsewhere(timer: Timer) {
///     std::thread::spawn(move || timer.cancel());
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Timer(u64, PhantomData<*const ()>);

/// A timer the app has yet to run.
pub(crate) struct PendingTimer {
    pub(crate) timer: Timer,
    pub(crate) action: Box<dyn FnOnce()>,
    pub(crate) deadline: Instant,
}

/// What a window is to do in its next frame.
pub(crate) struct FrameAction {
    pub(crate) timer: Timer,
    pub(crate) action: Box<dyn FnOnce()>,
}

impl PendingTimer {
    /// Where the timer comes among those that are due.
    pub(crate) fn order(&self) -> (Instant, u64) {
        (self.deadline, self.timer.0)
    }
}

impl Timer {
    /// Runs `action` once, when `duration` has passed on the window's clock.
    pub fn after(duration: Duration, action: impl FnOnce() + 'static) -> Self {
        Self::after_with_itself(duration, move |_| action())
    }

    /// [`Self::after`] for an action that is given its own timer.
    pub(crate) fn after_with_itself(
        duration: Duration,
        action: impl FnOnce(Timer) + 'static,
    ) -> Self {
        let timer = Self::new();
        let action = in_this_window(action);
        let deadline = current_root().map_or_else(Instant::now, |view| view.now()) + duration;
        add_app_update_event(AppUpdateEvent::RequestTimer {
            timer: PendingTimer {
                timer,
                action: Box::new(move || action(timer)),
                deadline,
            },
        });
        timer
    }

    /// Runs `action` once, at the window's next frame.
    ///
    /// It runs at the start of the frame, before the style, the layout and the paint. All actions of
    /// a frame read the same time from [`ViewId::now`](crate::ViewId::now), and an action that asks
    /// for the next frame gets it a frame later, however long the work took. A window that is
    /// hidden or covered has no frames: the action waits until it shows again.
    ///
    /// Called from code of no window, it never runs. Nor does it if the window closes first.
    ///
    /// In a test it runs when the test moves the clock, with
    /// [`advance_clock`](crate::headless::HeadlessHarness::advance_clock).
    pub fn next_frame(action: impl FnOnce() + 'static) -> Self {
        let timer = Self::new();
        if let Some(window_id) = current_root().and_then(|view| view.window().id()) {
            let action = in_this_window(move |()| action());
            add_app_update_event(AppUpdateEvent::RequestFrame {
                action: FrameAction {
                    timer,
                    action: Box::new(move || action(())),
                },
                window_id,
            });
        }
        timer
    }

    /// Runs `action` each time the value of `signal` has changed and then stayed the same for
    /// `duration`. For the value it has now it does not run.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn debounce<T: Hash + 'static>(
        signal: impl SignalWith<T> + 'static,
        duration: Duration,
        action: impl Fn() + 'static,
    ) {
        let action = Rc::new(action);
        UpdaterEffect::new_stateful(
            move |previous: Option<(u64, Option<Timer>)>| {
                let mut hasher = DefaultHasher::new();
                signal.with(|value| value.hash(&mut hasher));
                let hash = hasher.finish();
                let changed = previous.is_none_or(|(previous, _)| previous != hash);
                (changed, (hash, previous.and_then(|(_, timer)| timer)))
            },
            move |changed, (hash, timer): (u64, Option<Timer>)| {
                if !changed {
                    return (hash, timer);
                }
                if let Some(timer) = timer {
                    timer.cancel();
                }
                let action = action.clone();
                let timer = Timer::after(duration, move || action());
                (hash, Some(timer))
            },
        );
    }

    /// Stops the timer: from here on its action does not run. Nothing happens if it has run.
    pub fn cancel(self) {
        add_app_update_event(AppUpdateEvent::CancelTimer { timer: self });
    }

    pub(crate) fn new() -> Self {
        static STARTED: AtomicU64 = AtomicU64::new(0);
        Self(STARTED.fetch_add(1, Ordering::Relaxed), PhantomData)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;
    use crate::app::APP_UPDATE_EVENTS;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::prelude::*;
    use crate::view::ViewId;
    use crate::window::current::set_or_unset;

    const MS: Duration = Duration::from_millis(1);

    type Log = Rc<RefCell<Vec<&'static str>>>;

    fn harness() -> HeadlessHarness {
        let mut harness = HeadlessHarness::new(TestRoot::new(), Empty::new());
        harness.settle().unwrap();
        harness
    }

    /// Moves the clock on and does what falls due.
    fn pass(harness: &mut HeadlessHarness, time: Duration) {
        harness.advance_clock(time);
        harness.settle().unwrap();
    }

    fn logs(log: &Log, what: &'static str) -> impl Fn() + use<> {
        let log = log.clone();
        move || log.borrow_mut().push(what)
    }

    /// Runs the actions of the timers asked for, and returns how many there were.
    fn run_asked_for() -> usize {
        let mut ran = 0;
        for event in APP_UPDATE_EVENTS.take() {
            let action = match event {
                AppUpdateEvent::RequestTimer { timer } => timer.action,
                AppUpdateEvent::RequestFrame { action, .. } => action.action,
                _ => continue,
            };
            action();
            ran += 1;
        }
        ran
    }

    #[test]
    fn an_action_runs_in_the_window_its_timer_was_started_from() {
        let (maker, other) = (ViewId::new_root(), ViewId::new_root());
        for from in [Some(maker), None] {
            set_or_unset(from);
            let seen = Rc::new(Cell::new(None));
            let see = seen.clone();
            Timer::after(MS, move || see.set(Some(current_root())));
            set_or_unset(Some(other));
            assert_eq!(run_asked_for(), 1);
            assert_eq!(seen.get(), Some(from));
            assert_eq!(current_root(), Some(other), "what was current is again");
        }
    }

    #[test]
    fn the_next_frames_action_runs_in_the_window_whose_frame_it_is() {
        let (first, second) = (harness(), harness());
        let seen = Rc::new(Cell::new(None));
        let see = seen.clone();
        set_or_unset(Some(first.root_id()));
        Timer::next_frame(move || see.set(current_root()));
        set_or_unset(Some(second.root_id()));
        assert_eq!(run_asked_for(), 1);
        assert_eq!(seen.get(), Some(first.root_id()));
        assert_eq!(current_root(), Some(second.root_id()));
    }

    #[test]
    fn with_no_window_there_is_no_next_frame() {
        set_or_unset(None);
        Timer::next_frame(|| panic!("no window draws a frame"));
        assert_eq!(run_asked_for(), 0);
    }

    #[test]
    fn a_timer_runs_once_when_its_time_has_passed() {
        let mut harness = harness();
        let log = Log::default();
        Timer::after(500 * MS, logs(&log, "ran"));
        pass(&mut harness, 499 * MS);
        assert_eq!(*log.borrow(), [""; 0]);
        pass(&mut harness, MS);
        assert_eq!(*log.borrow(), ["ran"]);
        pass(&mut harness, 500 * MS);
        assert_eq!(*log.borrow(), ["ran"]);
    }

    #[test]
    #[allow(deprecated)]
    fn the_old_function_gives_its_action_the_timer_it_returned() {
        use crate::action::{TimerToken, exec_after};
        let mut harness = harness();
        let given = Rc::new(Cell::new(None::<TimerToken>));
        let see = given.clone();
        let timer = exec_after(5 * MS, move |token| see.set(Some(token)));
        exec_after(5 * MS, |_| panic!("cancelled")).cancel();
        pass(&mut harness, 4 * MS);
        assert_eq!(given.get(), None);
        pass(&mut harness, MS);
        assert_eq!(given.get(), Some(timer));
    }

    #[test]
    fn timers_due_together_run_in_the_order_of_their_times_and_then_of_their_making() {
        let mut harness = harness();
        let ran = Rc::new(RefCell::new(Vec::new()));
        // Many, so that no order they are kept in is this one by chance.
        let times = [7, 3, 7, 1, 9, 3, 1, 5, 7, 2, 2, 9, 4, 6, 8, 1];
        for (made, time) in times.into_iter().enumerate() {
            let ran = ran.clone();
            Timer::after(time * MS, move || ran.borrow_mut().push((time, made)));
        }
        pass(&mut harness, 10 * MS);
        let mut expected: Vec<_> = times.into_iter().zip(0..).collect();
        expected.sort();
        assert_eq!(*ran.borrow(), expected);
    }

    #[test]
    fn a_cancelled_timer_never_runs() {
        let mut harness = harness();
        let log = Log::default();
        let before = Timer::after(5 * MS, logs(&log, "cancelled at once"));
        before.cancel();
        let waiting = Timer::after(5 * MS, logs(&log, "cancelled while it waited"));
        harness.settle().unwrap();
        waiting.cancel();
        let due = Rc::new(Cell::new(None::<Timer>));
        let cancels = {
            let (due, log) = (due.clone(), log.clone());
            move || {
                log.borrow_mut().push("cancels");
                if let Some(due) = due.take() {
                    due.cancel();
                }
            }
        };
        Timer::after(5 * MS, cancels);
        due.set(Some(Timer::after(5 * MS, logs(&log, "cancelled once due"))));
        Timer::after(5 * MS, logs(&log, "another"));
        pass(&mut harness, 5 * MS);
        pass(&mut harness, 5 * MS);
        assert_eq!(*log.borrow(), ["cancels", "another"]);
    }

    #[test]
    fn cancelling_a_timer_that_has_run_or_runs_does_nothing() {
        let mut harness = harness();
        let log = Log::default();
        let itself = Rc::new(Cell::new(None::<Timer>));
        let action = {
            let (itself, log) = (itself.clone(), logs(&log, "ran"));
            move || {
                if let Some(itself) = itself.get() {
                    itself.cancel();
                }
                log();
            }
        };
        let timer = Timer::after(MS, action);
        itself.set(Some(timer));
        pass(&mut harness, MS);
        timer.cancel();
        Timer::after(MS, logs(&log, "a later one"));
        pass(&mut harness, MS);
        assert_eq!(*log.borrow(), ["ran", "a later one"]);
    }

    #[test]
    #[allow(deprecated)]
    fn a_debounce_runs_once_the_value_has_stayed_the_same() {
        type Debounce = fn(RwSignal<i32>, Box<dyn Fn()>);
        let new: Debounce = |value, action| Timer::debounce(value, 100 * MS, action);
        let old: Debounce = |value, action| {
            let action = Rc::new(action);
            crate::action::debounce_action(value, 100 * MS, move || action());
        };
        for debounce in [new, old] {
            let mut harness = harness();
            let (value, ran) = (RwSignal::new(0), Rc::new(Cell::new(0)));
            let runs = ran.clone();
            debounce(value, Box::new(move || runs.set(runs.get() + 1)));
            harness.settle().unwrap();
            let mut after = |time: u32| {
                pass(&mut harness, time * MS);
                ran.get()
            };
            assert_eq!(after(200), 0, "the value it starts with");
            value.set(1);
            assert_eq!(after(60), 0);
            value.set(2);
            assert_eq!((after(99), after(1)), (0, 1), "from the last change");
            value.set(3);
            assert_eq!(after(60), 1);
            value.set(3);
            assert_eq!((after(39), after(1)), (1, 2), "the same value is no change");
            value.set(3);
            assert_eq!(after(200), 2);
        }
    }
}
