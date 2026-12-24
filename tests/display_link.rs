//! The tests of a window's display link, each in a process of its own under nextest. They have
//! their own `main` because AppKit needs the main thread, where libtest runs no test.
//!
//! No test here shows a window. The link of a view that is not shown never ticks, so what ticks is
//! the link of the screen. The tests of ticks need a display, and run only when asked for one:
//!
//! ```text
//! FLOEM_TEST_BACKEND=window cargo nextest run -p floem --test display_link
//! ```

#[cfg(target_os = "macos")]
#[path = "../src/platform/display_calls.rs"]
mod display_calls;
#[cfg(target_os = "macos")]
#[path = "../src/platform/display_link.rs"]
mod display_link;

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    macos::main();
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use objc2::rc::{Retained, Weak, autoreleasepool};
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSBackingStoreType, NSEventTrackingRunLoopMode, NSScreen, NSView, NSWindow,
        NSWindowStyleMask,
    };
    use objc2_foundation::{
        NSDate, NSDefaultRunLoopMode, NSPoint, NSRect, NSRunLoop, NSRunLoopMode, NSSize,
    };

    use crate::display_calls::{DisplayCalls, DisplayTicks};
    use crate::display_link::{DisplayLink, instant_of};

    struct Test {
        name: &'static str,
        run: fn(MainThreadMarker),
        needs_ticks: bool,
    }

    macro_rules! tests {
        ($needs_ticks:literal: $($name:ident)*) => {
            &[$(Test { name: stringify!($name), run: $name, needs_ticks: $needs_ticks }),*]
        };
    }

    const OF_TICKS: &[Test] = tests! { true:
        ticks_only_between_a_start_and_a_pause
        a_ticks_time_is_its_frames
        a_late_tick_still_has_its_frames_time
        ticks_while_the_run_loop_tracks_events
        a_dropped_link_ticks_no_more_and_frees_its_target
        a_link_can_be_dropped_in_its_own_tick
    };

    const OTHERS: &[Test] = tests! { false:
        a_link_is_paused_until_its_start_and_after_a_pause
        a_views_link_keeps_neither_the_view_nor_its_window
        before_its_first_tick_a_frame_is_as_long_as_the_screens
        a_timestamp_is_as_long_ago_on_both_clocks
    };

    /// The variable and values of `crates/test/tests/window`.
    fn has_display() -> bool {
        match std::env::var("FLOEM_TEST_BACKEND").as_deref() {
            Ok("window") => true,
            Ok("headless") | Err(std::env::VarError::NotPresent) => false,
            other => panic!("FLOEM_TEST_BACKEND is headless or window, not {other:?}"),
        }
    }

    /// Takes what `cargo test` and nextest give a test binary: `--list`, `--ignored`, `--exact` and
    /// names.
    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let has = |flag: &str| args.iter().any(|arg| arg == flag);
        let names: Vec<&String> = args.iter().filter(|arg| !arg.starts_with('-')).collect();
        let asked = |test: &str| {
            // `--list` comes with a format's name, which looks like a filter.
            has("--list")
                || names.is_empty()
                || names.iter().any(|name| {
                    if has("--exact") {
                        test == name.as_str()
                    } else {
                        test.contains(name.as_str())
                    }
                })
        };
        let has_display = has_display();
        let mtm = MainThreadMarker::new().expect("the main thread");
        for Test {
            name,
            run,
            needs_ticks,
        } in OF_TICKS.iter().chain(OTHERS)
        {
            let ignored = *needs_ticks && !has_display;
            if !asked(name) || (has("--ignored") && !ignored) {
                continue;
            }
            if has("--list") {
                println!("{name}: test");
            } else if ignored {
                println!("test {name} ... ignored, needs FLOEM_TEST_BACKEND=window");
            } else {
                autoreleasepool(|_| run(mtm));
                println!("test {name} ... ok");
            }
        }
    }

    #[derive(Default)]
    struct Seen {
        /// The timestamp of each tick and when it came.
        ticks: RefCell<Vec<(Instant, Instant)>>,
        /// Dropped by the next tick.
        link: RefCell<Option<DisplayLink>>,
    }

    impl DisplayTicks for Seen {
        fn tick(&self, timestamp: Instant) {
            self.ticks.borrow_mut().push((timestamp, Instant::now()));
            drop(self.link.take());
        }
    }

    impl Seen {
        fn take(&self) -> Vec<(Instant, Instant)> {
            self.ticks.take()
        }
    }

    fn run_loop(mode: &NSRunLoopMode, time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            let until = NSDate::dateWithTimeIntervalSinceNow(0.005);
            NSRunLoop::currentRunLoop().runMode_beforeDate(mode, &until);
        }
    }

    fn wait(time: Duration) {
        run_loop(unsafe { NSDefaultRunLoopMode }, time);
    }

    const A_WHILE: Duration = Duration::from_millis(300);

    fn a_view(mtm: MainThreadMarker) -> Retained<NSView> {
        NSApplication::sharedApplication(mtm);
        NSView::new(mtm)
    }

    /// A link of the main screen.
    fn a_link(mtm: MainThreadMarker, seen: &Rc<Seen>) -> DisplayLink {
        let screen = NSScreen::mainScreen(mtm).expect("a screen");
        DisplayLink::from_link(&a_view(mtm), seen.clone(), |target, selector| unsafe {
            screen.displayLinkWithTarget_selector(target, selector)
        })
    }

    fn ticks_only_between_a_start_and_a_pause(mtm: MainThreadMarker) {
        let seen = Rc::new(Seen::default());
        let link = a_link(mtm, &seen);
        wait(A_WHILE);
        assert_eq!(seen.take().len(), 0, "ticks before the start");
        link.start();
        wait(A_WHILE);
        assert!(seen.take().len() > 5, "ticks once started");
        link.pause();
        wait(A_WHILE);
        assert_eq!(seen.take().len(), 0, "ticks once paused");
        link.start();
        wait(A_WHILE);
        assert!(seen.take().len() > 5, "ticks once started again");
    }

    fn a_ticks_time_is_its_frames(mtm: MainThreadMarker) {
        let seen = Rc::new(Seen::default());
        let link = a_link(mtm, &seen);
        let started = Instant::now();
        link.start();
        wait(A_WHILE);
        let frame = link.frame_length().expect("a length once ticked");
        let ticks = seen.take();
        assert!(ticks.len() > 5);
        for (timestamp, came) in &ticks {
            assert!(timestamp <= came && *timestamp + frame * 2 > started);
        }
        // A call that comes more than a whole frame late has its own time and not a frame's.
        let ticks: Vec<_> = ticks.windows(2).collect();
        let on_time = ticks
            .iter()
            .filter(|pair| pair[1].1 - pair[0].1 < frame * 3 / 2);
        for pair in on_time.skip(1) {
            let frames = (pair[1].0 - pair[0].0).as_secs_f64() / frame.as_secs_f64();
            assert!(
                frames > 0.5 && (frames - frames.round()).abs() < 0.05,
                "{frames} frames between two ticks"
            );
        }
    }

    fn a_late_tick_still_has_its_frames_time(mtm: MainThreadMarker) {
        let seen = Rc::new(Seen::default());
        let link = a_link(mtm, &seen);
        link.start();
        wait(A_WHILE);
        seen.take();
        let frame = link.frame_length().expect("a length once ticked");
        let next = || {
            let end = Instant::now() + A_WHILE;
            loop {
                assert!(Instant::now() < end, "no tick");
                wait(Duration::from_millis(1));
                if let Some(tick) = seen.take().last() {
                    return *tick;
                }
            }
        };
        // The next frame passes in the sleep. The longer the sleep goes on after it, the more often
        // the link leaves that frame out and calls for the one after.
        for late in [10, 20, 30, 40].iter().cycle().take(200) {
            let (before, _) = next();
            let until = before + frame * (100 + late) / 100;
            std::thread::sleep(until.saturating_duration_since(Instant::now()));
            let (timestamp, came) = next();
            let frames = (timestamp - before).as_secs_f64() / frame.as_secs_f64();
            // One that is on time comes within a hundredth of a frame.
            if came - timestamp > frame / 20 && (frames - 1.0).abs() < 0.02 {
                return;
            }
        }
        panic!("no tick that came late had the time of its frame");
    }

    /// AppKit runs the loop in this mode during a live resize and while a menu is open.
    fn ticks_while_the_run_loop_tracks_events(mtm: MainThreadMarker) {
        let seen = Rc::new(Seen::default());
        let link = a_link(mtm, &seen);
        link.start();
        run_loop(unsafe { NSEventTrackingRunLoopMode }, A_WHILE);
        assert!(seen.take().len() > 5);
    }

    fn a_dropped_link_ticks_no_more_and_frees_its_target(mtm: MainThreadMarker) {
        let seen = Rc::new(Seen::default());
        let link = a_link(mtm, &seen);
        link.start();
        wait(A_WHILE);
        assert!(seen.take().len() > 5);
        drop(link);
        wait(A_WHILE);
        assert_eq!(seen.take().len(), 0);
        assert_eq!(Rc::strong_count(&seen), 1, "the target is still there");
    }

    fn a_link_can_be_dropped_in_its_own_tick(mtm: MainThreadMarker) {
        let seen = Rc::new(Seen::default());
        let link = a_link(mtm, &seen);
        link.start();
        *seen.link.borrow_mut() = Some(link);
        wait(A_WHILE);
        assert_eq!(seen.take().len(), 1);
        assert_eq!(Rc::strong_count(&seen), 1, "the target is still there");
    }

    /// A window around `view`, not shown.
    fn a_window(mtm: MainThreadMarker, view: &NSView) -> Retained<NSWindow> {
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(200.0, 200.0));
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Titled,
                NSBackingStoreType::Buffered,
                true,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setContentView(Some(view));
        window
    }

    fn before_its_first_tick_a_frame_is_as_long_as_the_screens(mtm: MainThreadMarker) {
        let view = a_view(mtm);
        let link = DisplayLink::new(&view, Rc::new(Seen::default())).expect("macOS 14 or later");
        assert_eq!(link.frame_length(), None, "a view in no window");
        let window = a_window(mtm, &view);
        let Some(screen) = window.screen() else {
            assert!(!has_display(), "no screen");
            assert_eq!(link.frame_length(), None, "a window on no screen");
            return;
        };
        let rate = screen.maximumFramesPerSecond() as f64;
        let length = link.frame_length().expect("a length").as_secs_f64();
        assert!(
            (length * rate - 1.0).abs() < 0.001,
            "{length} s at {rate} Hz"
        );
    }

    fn a_link_is_paused_until_its_start_and_after_a_pause(mtm: MainThreadMarker) {
        let view = a_view(mtm);
        let mut inner = None;
        let link = DisplayLink::from_link(&view, Rc::new(Seen::default()), |target, selector| {
            let made = unsafe { view.displayLinkWithTarget_selector(target, selector) };
            inner.insert(made).clone()
        });
        let inner = inner.expect("the link");
        assert!(inner.isPaused(), "when made");
        link.start();
        assert!(!inner.isPaused(), "once started");
        link.pause();
        assert!(inner.isPaused(), "once paused");
    }

    fn a_views_link_keeps_neither_the_view_nor_its_window(mtm: MainThreadMarker) {
        let seen = Rc::new(Seen::default());
        let (link, view, window) = autoreleasepool(|_| {
            let view = a_view(mtm);
            let window = a_window(mtm, &view);
            let link = DisplayLink::new(&view, seen.clone()).expect("macOS 14 or later");
            link.start();
            let views = (Weak::from_retained(&view), Weak::from_retained(&window));
            window.close();
            (link, views.0, views.1)
        });
        wait(A_WHILE);
        assert!(view.load().is_none(), "the view is still there");
        assert!(window.load().is_none(), "the window is still there");
        assert_eq!(link.frame_length(), None);
        drop(link);
        wait(Duration::from_millis(50));
        assert_eq!(Rc::strong_count(&seen), 1, "the target is still there");
    }

    fn a_timestamp_is_as_long_ago_on_both_clocks(_: MainThreadMarker) {
        let now = Instant::now();
        let ago = instant_of(99.75, 100.0, now);
        assert_eq!(now - ago, Duration::from_millis(250));
        assert_eq!(instant_of(100.5, 100.0, now), now, "never after now");
    }
}
