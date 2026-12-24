//! When a window paints: at the points of a grid a frame apart, and only when something asks.

use winit::monitor::MonitorHandle;
use winit::window::Window;

use crate::platform::{Duration, Instant};

/// The length of a frame where the system does not say.
const DEFAULT_FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60);

/// How long `monitor` shows a frame.
pub(crate) fn frame_of(monitor: Option<&MonitorHandle>) -> Duration {
    monitor
        .and_then(|monitor| monitor.current_video_mode())
        .and_then(|mode| mode.refresh_rate_millihertz())
        .map_or(DEFAULT_FRAME, |rate| {
            Duration::from_nanos(1_000_000_000_000 / u64::from(rate.get()))
        })
}

/// Whether winit's redraw event is the window system's own word that it takes a frame, and not an
/// echo of the request for it.
pub(crate) fn follows_redraw(window: &dyn Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = window.window_handle().map(|handle| handle.as_raw());
    cfg!(target_arch = "wasm32") || matches!(handle, Ok(RawWindowHandle::Wayland(_)))
}

/// What a window's next tick waits for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Next {
    /// The time to come.
    At(Instant),
    /// The window system's word that it wants a frame.
    Redraw,
}

#[derive(Debug)]
pub(crate) struct FrameClock {
    frame: Duration,
    /// The first point of the grid the last tick left free. None before the first tick.
    free: Option<Instant>,
    next: Option<Next>,
    /// Whether the window system says when it takes a frame, once it has been given one.
    follows_redraw: bool,
    /// Whether the last tick gave the window system a frame.
    presented: bool,
}

impl FrameClock {
    pub(crate) fn new(frame: Duration, follows_redraw: bool) -> Self {
        Self {
            frame,
            free: None,
            next: None,
            follows_redraw,
            presented: false,
        }
    }

    pub(crate) fn set_frame(&mut self, frame: Duration) {
        self.frame = frame;
    }

    pub(crate) fn frame(&self) -> Duration {
        self.frame
    }

    /// What the tick asked for waits for, if one is.
    pub(crate) fn next(&self) -> Option<Next> {
        self.next
    }

    /// Asks for a tick, at once if the grid has been free for a while. Returns whether it is the
    /// first to ask since the last tick.
    pub(crate) fn ask(&mut self, now: Instant) -> bool {
        if self.next.is_some() {
            return false;
        }
        self.next = Some(if self.follows_redraw && self.presented {
            Next::Redraw
        } else {
            Next::At(self.free.map_or(now, |free| free.max(now)))
        });
        true
    }

    /// Whether the tick asked for is due by its time.
    pub(crate) fn is_due(&self, now: Instant) -> bool {
        matches!(self.next, Some(Next::At(at)) if at <= now)
    }

    /// Starts the tick that was asked for and returns its time: its point of the grid, or the
    /// last one not after `now` if it is late by whole frames.
    pub(crate) fn begin(&mut self, now: Instant) -> Instant {
        match self.next.take() {
            Some(Next::At(at)) => self.last_point(at, now),
            Some(Next::Redraw) | None => now,
        }
    }

    /// Ends the tick of the time `at`. What asked during it asks after this.
    pub(crate) fn end(&mut self, at: Instant, now: Instant, presented: bool) {
        let last = self.last_point(at, now);
        // A tick that ends on a point has left it free, unless it is its own.
        self.free = Some(if last == now && last > at {
            last
        } else {
            last + self.frame
        });
        self.presented = presented;
    }

    fn last_point(&self, from: Instant, now: Instant) -> Instant {
        let late = now.saturating_duration_since(from).as_nanos();
        let late = late - late % self.frame.as_nanos().max(1);
        from + Duration::from_nanos(late as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Duration = Duration::from_millis(10);

    /// A clock with a frame of 10 ms, driven by times in ms.
    struct Driven {
        clock: FrameClock,
        start: Instant,
    }

    impl Driven {
        fn new(follows_redraw: bool) -> Self {
            Self {
                clock: FrameClock::new(FRAME, follows_redraw),
                start: Instant::now(),
            }
        }

        fn at(&self, ms: f64) -> Instant {
            self.start + Duration::from_nanos((ms * 1e6) as u64)
        }

        fn ask(&mut self, ms: f64) -> bool {
            self.clock.ask(self.at(ms))
        }

        /// When the tick asked for is due.
        fn due(&self) -> f64 {
            let Some(Next::At(at)) = self.clock.next() else {
                panic!("no time: {:?}", self.clock);
            };
            (at - self.start).as_secs_f64() * 1e3
        }

        /// A tick that runs from `from` to `to`, and its time.
        fn tick(&mut self, from: f64, to: f64, presented: bool) -> f64 {
            let at = self.clock.begin(self.at(from));
            self.clock.end(at, self.at(to), presented);
            (at - self.start).as_secs_f64() * 1e3
        }
    }

    #[test]
    fn a_loop_of_ticks_stays_on_the_grid_however_long_each_works() {
        for (work, gap) in [
            (0.0, 10.0),
            (3.0, 10.0),
            (9.9, 10.0),
            (12.0, 20.0),
            (25.0, 30.0),
        ] {
            let mut driven = Driven::new(false);
            driven.ask(0.0);
            assert_eq!(driven.tick(0.0, work, true), 0.0);
            for turn in 1..20 {
                driven.ask(work);
                let point = gap * turn as f64;
                assert_eq!(driven.due(), point, "{work}");
                // The app wakes a little after the time it asked for.
                assert_eq!(driven.tick(point + 0.1, point + 0.05 + work, true), point);
            }
        }
    }

    #[test]
    fn after_a_pause_a_tick_comes_at_once_and_starts_the_grid_anew() {
        let mut driven = Driven::new(false);
        driven.ask(0.0);
        driven.tick(0.0, 1.0, true);
        driven.ask(10.0);
        assert_eq!(driven.due(), 10.0);
        driven.tick(10.0, 11.0, true);
        driven.ask(57.0);
        assert_eq!(driven.due(), 57.0);
        driven.tick(57.0, 58.0, true);
        driven.ask(60.0);
        assert_eq!(driven.due(), 67.0);
    }

    #[test]
    fn a_tick_late_by_whole_frames_skips_them_and_stays_on_the_grid() {
        let mut driven = Driven::new(false);
        driven.ask(0.0);
        driven.tick(0.0, 1.0, true);
        driven.ask(2.0);
        assert_eq!(driven.tick(34.0, 35.0, true), 30.0);
        driven.ask(35.0);
        assert_eq!(driven.due(), 40.0);
    }

    #[test]
    fn a_tick_that_ends_on_a_point_leaves_it_to_the_next() {
        for (to, due) in [(10.0, 10.0), (20.0, 20.0), (20.1, 30.0)] {
            let mut driven = Driven::new(false);
            driven.ask(0.0);
            driven.tick(0.0, to, true);
            driven.ask(to);
            assert_eq!(driven.due(), due, "it ended at {to}");
        }
    }

    #[test]
    fn two_who_ask_get_one_tick() {
        let mut driven = Driven::new(false);
        assert_eq!(driven.clock.next(), None, "nobody asked");
        assert!(driven.ask(0.0));
        assert!(!driven.ask(3.0));
        assert_eq!(driven.tick(3.0, 4.0, true), 0.0);
        assert_eq!(driven.clock.next(), None);
        assert!(!driven.clock.is_due(driven.at(1000.0)));
    }

    #[test]
    fn a_window_system_that_asks_for_frames_is_waited_for_once_it_has_one() {
        let mut driven = Driven::new(true);
        driven.ask(0.0);
        assert_eq!(driven.due(), 0.0, "it has had none yet");
        driven.tick(0.0, 1.0, true);
        driven.ask(50.0);
        assert_eq!(driven.clock.next(), Some(Next::Redraw));
        assert!(!driven.clock.is_due(driven.at(1000.0)));
        assert_eq!(driven.tick(53.0, 54.0, false), 53.0);
        // It was given none this time, and would ask at once for ever.
        driven.ask(54.0);
        assert_eq!(driven.due(), 63.0);
    }

    // What a window does with its clock.

    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::ViewId;
    use crate::headless::HeadlessHarness;
    use crate::kurbo::Size;
    use crate::prelude::*;
    use crate::style::{Background, Transition};
    use crate::window::handle::WindowHandle;

    type Log = Rc<RefCell<Vec<(&'static str, f64)>>>;

    /// A harness whose root view is empty, and what logs a name with the window's time in ms.
    fn harness() -> (HeadlessHarness, ViewId, Log) {
        let mut harness = HeadlessHarness::open(|_| Empty::new(), (100.0, 100.0));
        harness.settle().unwrap();
        let root = harness.root_id();
        (harness, root, Log::default())
    }

    fn log(log: &Log, root: ViewId, start: Instant, name: &'static str) -> impl Fn() + use<> {
        let log = log.clone();
        move || {
            let at = (root.now() - start).as_secs_f64() * 1e3;
            log.borrow_mut().push((name, (at * 10.0).round() / 10.0));
        }
    }

    /// Asks for a frame in each frame, and calls `each` in all of them.
    fn in_each_frame(each: impl Fn() + 'static) {
        fn next(each: Rc<dyn Fn()>) {
            Timer::next_frame(move || {
                each();
                next(each);
            });
        }
        next(Rc::new(each));
    }

    #[test]
    fn a_second_of_a_loop_of_frames_has_sixty() {
        let (mut harness, root, seen) = harness();
        in_each_frame(log(&seen, root, root.now(), "frame"));
        harness.advance_clock(Duration::from_millis(999));
        let at: Vec<_> = seen.borrow().iter().map(|(_, at)| *at).collect();
        assert_eq!(at.len(), 60);
        assert_eq!(at[..4], [0.0, 16.7, 33.3, 50.0]);
    }

    #[test]
    fn a_frame_first_asked_for_in_a_layout_comes_as_the_clock_moves() {
        let width = RwSignal::new(10.0);
        let laid_out = Rc::new(RefCell::new(None::<Box<dyn Fn()>>));
        let call = laid_out.clone();
        let mut harness = HeadlessHarness::open(
            move |_| {
                Empty::new()
                    .style(move |s| s.width(width.get()).height(10.0))
                    .on_event_cont(crate::event::listener::LayoutChanged, move |_, _| {
                        if let Some(call) = &*call.borrow() {
                            call();
                        }
                    })
            },
            (100.0, 100.0),
        );
        harness.settle().unwrap();
        let (root, seen) = (harness.root_id(), Log::default());
        let (start, frames) = (root.now(), seen.clone());
        *laid_out.borrow_mut() = Some(Box::new(move || {
            Timer::next_frame(log(&frames, root, start, "frame"));
        }));
        width.set(20.0);
        harness.advance_clock(Duration::from_secs(1));
        assert_eq!(*seen.borrow(), [("frame", 0.0)]);
    }

    #[test]
    fn all_who_wait_for_a_frame_get_the_same_one_and_who_asks_in_it_the_next() {
        let (mut harness, root, seen) = harness();
        let start = root.now();
        let (first, second, inner) = (
            log(&seen, root, start, "first"),
            log(&seen, root, start, "second"),
            log(&seen, root, start, "inner"),
        );
        Timer::next_frame(move || {
            first();
            Timer::next_frame(inner);
        });
        Timer::next_frame(second);
        harness.advance_clock(Duration::from_millis(100));
        assert_eq!(
            *seen.borrow(),
            [("first", 0.0), ("second", 0.0), ("inner", 16.7)]
        );
    }

    #[test]
    fn a_timer_due_between_two_frames_runs_between_them() {
        let (mut harness, root, seen) = harness();
        let start = root.now();
        in_each_frame(log(&seen, root, start, "frame"));
        Timer::after(Duration::from_millis(20), log(&seen, root, start, "timer"));
        harness.advance_clock(Duration::from_millis(40));
        assert_eq!(
            *seen.borrow(),
            [
                ("frame", 0.0),
                ("frame", 16.7),
                ("timer", 20.0),
                ("frame", 33.3)
            ]
        );
    }

    #[test]
    fn no_frame_comes_while_the_clock_stands() {
        let (mut harness, root, seen) = harness();
        Timer::next_frame(log(&seen, root, root.now(), "asked at rest"));
        harness.settle().unwrap();
        harness.advance_clock(Duration::ZERO);
        harness.settle().unwrap();
        assert_eq!(*seen.borrow(), []);
        let start = root.now();
        harness.advance_clock(Duration::from_nanos(1));
        assert_eq!(*seen.borrow(), [("asked at rest", 0.0)]);
        Timer::next_frame(log(&seen, root, start, "asked after one"));
        harness.settle().unwrap();
        harness.advance_clock(Duration::from_millis(16));
        assert_eq!(seen.borrow().len(), 1, "its frame is not over");
        harness.advance_clock(Duration::from_millis(1));
        assert_eq!(seen.borrow()[1], ("asked after one", 16.7));
    }

    #[test]
    fn a_cancelled_action_does_not_run_even_if_the_same_frame_cancels_it() {
        let (mut harness, root, seen) = harness();
        let start = root.now();
        let later = Rc::new(std::cell::Cell::new(None::<Timer>));
        let cancel = later.clone();
        Timer::next_frame(move || cancel.get().unwrap().cancel());
        later.set(Some(Timer::next_frame(log(
            &seen,
            root,
            start,
            "cancelled in it",
        ))));
        Timer::next_frame(log(&seen, root, start, "cancelled before")).cancel();
        harness.advance_clock(Duration::from_millis(100));
        assert_eq!(*seen.borrow(), []);
    }

    #[test]
    fn a_hidden_or_covered_window_has_its_frame_once_it_shows() {
        type Show = fn(&mut HeadlessHarness, bool);
        let ways: [(&str, Show); 2] = [
            ("hidden", |_, shows| {
                crate::Window::current().set_visible(shows)
            }),
            ("covered", |harness, shows| {
                harness.send(winit::event::WindowEvent::Occluded(!shows));
            }),
        ];
        for (way, show) in ways {
            let (mut harness, root, seen) = harness();
            let start = root.now();
            Timer::next_frame(log(&seen, root, start, "asked before"));
            show(&mut harness, false);
            harness.settle().unwrap();
            Timer::next_frame(log(&seen, root, start, "asked while it does not show"));
            harness.advance_clock(Duration::from_secs(1));
            assert_eq!(*seen.borrow(), [], "{way}");
            show(&mut harness, true);
            harness.settle().unwrap();
            harness.advance_clock(Duration::from_millis(1));
            assert_eq!(
                *seen.borrow(),
                [
                    ("asked before", 1000.0),
                    ("asked while it does not show", 1000.0)
                ],
                "{way}"
            );
        }
    }

    #[test]
    fn a_transition_moves_once_a_frame_and_an_idle_window_has_none() {
        let blue = RwSignal::new(false);
        let mut harness = HeadlessHarness::open(
            move |_| {
                Empty::new().style(move |s| {
                    s.size(10.0, 10.0)
                        .transition(Background, Transition::linear(Duration::from_millis(100)))
                        .background(if blue.get() { css::BLUE } else { css::RED })
                })
            },
            (100.0, 100.0),
        );
        harness.settle().unwrap();
        let paints = |harness: &mut HeadlessHarness, time| {
            let before = harness.with_window(|window| window.window_state.work.paints);
            harness.advance_clock(time);
            harness.with_window(|window| window.window_state.work.paints) - before
        };
        let second = Duration::from_secs(1);
        assert_eq!(paints(&mut harness, second), 0);
        blue.set(true);
        harness.settle().unwrap();
        let moving = paints(&mut harness, second);
        assert!((6..=8).contains(&moving), "{moving} in 100 ms");
        assert_eq!(paints(&mut harness, second), 0);
        let next = harness.with_window(|window| window.next_tick());
        assert_eq!(next, None, "at rest");
    }

    /// A tick's point can be before an event that came after it.
    #[test]
    fn the_time_of_a_window_never_goes_back() {
        let root = ViewId::new_root();
        crate::window::current::set_current_root(root);
        let mut window = WindowHandle::new_headless(root, Empty::new(), Size::new(9.0, 9.0), 1.0);
        root.keep_told_time();
        let start = Instant::now();
        let seen = Rc::new(std::cell::Cell::new(start));
        let see = seen.clone();
        window.frame_actions.push(crate::timer::FrameAction {
            timer: Timer::after(Duration::ZERO, || {}),
            action: Box::new(move || see.set(root.now())),
        });
        window.ask_for_frame(start);
        std::thread::sleep(Duration::from_millis(3));
        let told = root.now();
        assert!(told > start);
        assert!(window.tick_if_due(told));
        assert_eq!(seen.get(), told, "the point of the tick is its start");
        assert!(root.now() > told);
        window.close_dropped();
    }
}
