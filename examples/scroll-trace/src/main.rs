use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use floem::event::{PointerWheelEvent, ScrollDelta, listener};
use floem::kurbo::Point;
use floem::prelude::*;
use floem::taffy::FlexDirection;
use floem::views::scroll::ScrollChanged;
use floem::{Timer, Window};

mod clock_log;
mod trace;
use trace::{Delta, Entry, Frame, summarize};

/// A scroll is over once nothing came and nothing moved for this long.
const QUIET: Duration = Duration::from_millis(500);
const MOTION: Duration = Duration::from_secs(3);
/// In logical pixels a second.
const SPEED: f64 = 800.0;
const ROWS: usize = 2000;
const FILE: &str = "scroll-trace.txt";

const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2 3h5l2 2h5v8H2z" fill="#2b7bb9"/></svg>"##;
const LONG: &str = "This row has more text than fits on one line, so it wraps, and the letters \
                    show whether they keep their shape while the list moves.";

struct Recorder {
    window: Window,
    path: PathBuf,
    start: Instant,
    entries: Vec<Entry>,
    /// Where the scroll that goes on now began in the entries.
    from: Option<usize>,
    scrolls: usize,
    quiet: Option<Timer>,
    /// When the motion of the button began. It has none before its first frame.
    motion: Option<Option<Instant>>,
    motion_from: f64,
}

/// Records the window it is made for.
#[derive(Clone)]
struct Trace {
    recorder: Rc<RefCell<Recorder>>,
    offset: Rc<Cell<f64>>,
    target: RwSignal<Option<Point>>,
    summary: RwSignal<String>,
    /// Spent in each frame of the motion.
    work: Duration,
}

impl Trace {
    fn new(window: Window, path: PathBuf, work: Duration) -> Self {
        Self {
            recorder: Rc::new(RefCell::new(Recorder {
                window,
                path,
                start: Instant::now(),
                entries: Vec::new(),
                from: None,
                scrolls: 0,
                quiet: None,
                motion: None,
                motion_from: 0.0,
            })),
            offset: Rc::default(),
            target: RwSignal::new(None),
            summary: RwSignal::new("Scroll the list, or press the button.".to_string()),
            work,
        }
    }

    fn wheel(&self, event: &PointerWheelEvent) {
        let mut recorder = self.recorder.borrow_mut();
        if recorder.motion.take().is_some() {
            recorder.from = None;
        }
        let delta = match event.delta {
            ScrollDelta::PixelDelta(delta) => Delta::Pixels(delta.x, delta.y),
            ScrollDelta::LineDelta(x, y) => Delta::Lines(x.into(), y.into()),
            ScrollDelta::PageDelta(x, y) => Delta::Pages(x.into(), y.into()),
        };
        let at = recorder.now();
        let from = recorder.entries.len();
        recorder.from.get_or_insert(from);
        let kind = (event.phase, event.source);
        recorder.entries.push(Entry::Wheel { at, delta, kind });
        drop(recorder);
        self.wait_for_quiet();
    }

    fn moved(&self, offset: f64) {
        self.offset.set(offset);
        if self.recorder.borrow().from.is_some() {
            self.wait_for_quiet();
        }
    }

    fn painted(&self) {
        let mut recorder = self.recorder.borrow_mut();
        let (at, offset) = (recorder.now(), self.offset.get());
        recorder.entries.push(Entry::Frame(Frame { at, offset }));
    }

    fn wait_for_quiet(&self) {
        let trace = self.clone();
        let timer = Timer::after(QUIET, move || trace.finish());
        if let Some(before) = self.recorder.borrow_mut().quiet.replace(timer) {
            before.cancel();
        }
    }

    fn finish(&self) {
        let mut recorder = self.recorder.borrow_mut();
        let Some(from) = recorder.from.take() else {
            return;
        };
        recorder.scrolls += 1;
        let frame = |entry: &Entry| match entry {
            Entry::Frame(frame) => Some(*frame),
            _ => None,
        };
        let (before, scroll) = recorder.entries.split_at(from);
        let before = before.iter().rev().find_map(frame);
        let frames: Vec<_> = scroll.iter().filter_map(frame).collect();
        let events = scroll.iter().filter_map(|entry| match entry {
            Entry::Wheel { at, .. } => Some(*at),
            _ => None,
        });
        let summary = summarize(&events.collect::<Vec<_>>(), before, &frames);
        let line = format!("Scroll {}: {summary}", recorder.scrolls);
        println!("{line}");
        recorder.entries.push(Entry::Summary(line.clone()));
        let shown = match recorder.write() {
            Ok(()) => line,
            Err(error) => format!("{line} The file could not be written: {error}"),
        };
        drop(recorder);
        self.summary.set(shown);
    }

    /// Moves the list at one speed, a step in each frame.
    fn start_motion(&self) {
        self.finish();
        let mut recorder = self.recorder.borrow_mut();
        if recorder.motion.is_none() {
            recorder.motion = Some(None);
            recorder.motion_from = self.offset.get();
            // The button's own transition paints frames too.
            let trace = self.clone();
            Timer::after(QUIET, move || trace.next_step());
        }
    }

    fn next_step(&self) {
        let trace = self.clone();
        Timer::next_frame(move || trace.step(Instant::now()));
    }

    fn step(&self, now: Instant) {
        let mut recorder = self.recorder.borrow_mut();
        let Some(began) = recorder.motion else {
            return;
        };
        let began = began.unwrap_or_else(|| {
            recorder.from = Some(recorder.entries.len());
            now
        });
        recorder.motion = Some(Some(began));
        let passed = now - began;
        // From the lower half it goes up, so that it does not meet the end.
        let down = if recorder.motion_from < ROWS as f64 * 16.0 {
            1.0
        } else {
            -1.0
        };
        let y = recorder.motion_from + down * SPEED * passed.as_secs_f64();
        if passed >= MOTION {
            recorder.motion = None;
        }
        drop(recorder);
        let work = Instant::now();
        while work.elapsed() < self.work {}
        self.target.set(Some(Point::new(0.0, y)));
        if passed < MOTION {
            self.next_step();
        }
    }
}

impl Recorder {
    /// In milliseconds since the start.
    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64() * 1000.0
    }

    fn write(&self) -> std::io::Result<()> {
        let build = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        };
        let mut text = format!(
            "# floem scroll-trace, {} {}, {build} build, window scale {}\n\
             # time in ms, then: wheel, x, y, unit (its pixels are physical ones), phase and source, or frame and offset \
             in logical px\n",
            std::env::consts::OS,
            std::env::consts::ARCH,
            self.window.scale_factor(),
        );
        for line in clock_log::lines() {
            text.push_str(&format!("# {line}\n"));
        }
        for entry in &self.entries {
            text.push_str(&format!("{entry}\n"));
        }
        std::fs::write(&self.path, text)
    }
}

fn row(row: usize) -> impl IntoView {
    let text = match row % 4 {
        3 => format!("Row {row}. {LONG}"),
        _ => format!("Row {row}"),
    };
    let mut parts = Vec::new();
    if row % 4 == 1 {
        parts.push(Svg::new(ICON).style(|s| s.size(16.0, 16.0)).into_any());
    }
    let label = Label::new(text).style(|s| s.min_width(0.0).flex_grow(1.0).text_wrap());
    parts.push(label.into_any());
    Stack::horizontal().children(parts).style(move |s| {
        s.height(row_height(row))
            .width_full()
            .padding_horiz(12.0)
            .column_gap(8.0)
            .items_center()
    })
}

fn row_height(row: usize) -> f64 {
    if row % 4 == 3 { 44.0 } else { 28.0 }
}

fn app_view(trace: Trace) -> impl IntoView {
    let list = VirtualStack::with_view(|| 0..ROWS, row)
        .item_size_fn(|row| row_height(*row))
        .style(|s| s.flex_direction(FlexDirection::Column).width_full());
    let (wheel, moved, target) = (trace.clone(), trace.clone(), trace.target);
    let scroll = Scroll::new(list)
        .scroll_to(move || target.get())
        .on_event_cont(listener::PointerWheel, move |_, event| wheel.wheel(event))
        .on_event_cont(ScrollChanged::listener(), move |_, event| {
            moved.moved(event.offset.y)
        })
        .style(|s| s.flex_grow(1.0).min_height(0.0).width_full());
    let (painted, button, summary) = (trace.clone(), trace.clone(), trace.summary);
    // The window paints as a whole, so this paints in each of its frames.
    let frames = Canvas::new(move |_, _| painted.painted()).style(|s| s.size(1.0, 1.0));
    let bar = Stack::horizontal()
        .children((
            Button::new()
                .children("Move for 3 seconds")
                .on_click(move |_| button.start_motion()),
            Label::new(move || summary.get())
                .style(|s| s.min_width(0.0).flex_grow(1.0).text_wrap()),
            frames,
        ))
        .style(|s| {
            s.padding(12.0)
                .column_gap(12.0)
                .items_center()
                .height(96.0)
                .flex_shrink(0.0)
        });
    Stack::vertical()
        .children((bar, scroll))
        .style(|s| s.size_full())
}

fn main() {
    let path = std::env::current_dir().unwrap_or_default().join(FILE);
    println!("Writes to {}", path.display());
    clock_log::keep();
    // Milliseconds of work in each step of the button's motion.
    let work = std::env::var("SCROLL_TRACE_WORK").ok();
    let work = work.and_then(|work| work.parse().ok()).unwrap_or(0);
    let work = Duration::from_millis(work);
    Application::launch(move || app_view(Trace::new(Window::current(), path, work)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use floem::headless::HeadlessHarness;

    #[test]
    fn a_scroll_is_written_down_with_each_of_its_events() {
        let dir = std::env::temp_dir().join(format!("scroll-trace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(FILE);
        let file = path.clone();
        let mut harness = HeadlessHarness::open(
            |window| app_view(Trace::new(window, file, Duration::ZERO)),
            (400.0, 400.0),
        );
        harness.settle().unwrap();
        for scroll in 1..=2 {
            for _ in 0..3 {
                harness.scroll_down(200.0, 200.0, 25.0);
            }
            harness.scroll_lines(200.0, 200.0, 0.0, 1.0);
            assert_eq!(path.exists(), scroll > 1, "it is not over yet");
            harness.advance_clock(QUIET);
            harness.settle().unwrap();
            if scroll == 1 {
                std::fs::metadata(&path).expect("written after the first scroll");
            }
        }
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        let count = |part: &str| text.lines().filter(|line| line.contains(part)).count();
        assert_eq!(count("wheel 0 -25 pixels moved wheel"), 6, "{text}");
        assert_eq!(count("wheel 0 1 lines moved wheel"), 2, "{text}");
        assert_eq!(count("# Scroll"), 2, "{text}");
        assert_eq!(count(" 4 events, "), 2, "{text}");
        assert!(text.contains("frame 75\n"), "{text}");
        assert!(!text.contains(dir.to_str().unwrap()), "{text}");
    }

    #[test]
    fn the_button_moves_the_list_for_three_seconds() {
        let path = std::env::temp_dir().join(format!("scroll-trace-{}.txt", std::process::id()));
        let trace = RefCell::new(None);
        let mut harness = HeadlessHarness::open(
            |window| {
                let made = Trace::new(window, path.clone(), Duration::ZERO);
                app_view(trace.borrow_mut().insert(made).clone())
            },
            (400.0, 400.0),
        );
        harness.settle().unwrap();
        let trace = trace.into_inner().unwrap();
        harness.click(40.0, 55.0);
        // A headless window has no frames of its own for the motion.
        let start = Instant::now();
        for step in 0.. {
            if trace.recorder.borrow().motion.is_none() {
                break;
            }
            trace.step(start + step * Duration::from_millis(8));
            harness.settle().unwrap();
        }
        harness.advance_clock(QUIET);
        harness.settle().unwrap();
        std::fs::remove_file(&path).unwrap();
        let moved = trace.offset.get();
        assert!(
            (moved - SPEED * MOTION.as_secs_f64()).abs() < 200.0,
            "{moved}"
        );
        assert!(trace.summary.get_untracked().contains(" 0 events"));
    }
}
