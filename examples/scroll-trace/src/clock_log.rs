//! What floem's frame clock logs: how long a frame is, who says so, and whether frames come at the
//! screen's refreshes.

use std::fmt::Debug;
use std::sync::Mutex;

use tracing::field::{Field, Visit};
use tracing::{Event, Metadata, Subscriber};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Keeps what is logged from here on.
pub fn keep() {
    let subscriber = tracing_subscriber::registry().with(ClockLog);
    tracing::subscriber::set_global_default(subscriber).expect("the first subscriber");
}

pub fn lines() -> Vec<String> {
    LINES.lock().unwrap().clone()
}

struct ClockLog;

impl<S: Subscriber> Layer<S> for ClockLog {
    fn enabled(&self, metadata: &Metadata<'_>, _: Context<'_, S>) -> bool {
        metadata.target() == "floem::window::frame_clock"
    }

    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        event.record(&mut Line);
    }
}

struct Line;

impl Visit for Line {
    fn record_debug(&mut self, _: &Field, value: &dyn Debug) {
        LINES.lock().unwrap().push(format!("{value:?}"));
    }
}

#[cfg(test)]
mod tests {
    use floem::Timer;
    use floem::headless::HeadlessHarness;
    use floem::prelude::*;

    use super::*;

    #[test]
    fn a_line_is_kept_once_a_window_has_a_frame() {
        keep();
        tracing::debug!("not the clock's");
        let mut harness = HeadlessHarness::open(|_| Empty::new(), (100.0, 100.0));
        Timer::next_frame(|| {});
        harness.advance_clock(std::time::Duration::from_millis(1));
        let lines = lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("a frame of 16.666666ms from winit"));
    }
}
