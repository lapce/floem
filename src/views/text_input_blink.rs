#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};
#[cfg(target_arch = "wasm32")]
use web_time::{Duration, Instant};

pub(crate) const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(500);

pub(crate) struct CursorBlinkTick;

/// Tracks text input caret blink phase and ensures at most one blink timer
/// is pending at a time while focused with no active selection.
pub(crate) struct CursorBlink {
    last_action_at: Instant,
    timer_pending: bool,
}

impl CursorBlink {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            last_action_at: now,
            timer_pending: false,
        }
    }

    pub(crate) fn reset(&mut self, now: Instant) {
        self.last_action_at = now;
    }

    pub(crate) fn is_visible(&self, now: Instant) -> bool {
        let elapsed_ms = now
            .saturating_duration_since(self.last_action_at)
            .as_millis();
        (elapsed_ms / CURSOR_BLINK_INTERVAL.as_millis()) % 2 == 0
    }

    pub(crate) fn schedule(&mut self, active: bool, now: Instant) -> Option<Duration> {
        if !active || self.timer_pending {
            return None;
        }
        self.timer_pending = true;
        Some(self.next_toggle_delay(now))
    }

    pub(crate) fn fired(&mut self, active: bool) -> bool {
        self.timer_pending = false;
        active
    }

    fn next_toggle_delay(&self, now: Instant) -> Duration {
        let interval_nanos = CURSOR_BLINK_INTERVAL.as_nanos();
        let elapsed_nanos = now
            .saturating_duration_since(self.last_action_at)
            .as_nanos();
        let remainder = elapsed_nanos % interval_nanos;
        Duration::from_nanos((interval_nanos - remainder) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_toggles_on_half_second_boundaries() {
        let t0 = Instant::now();
        let blink = CursorBlink::new(t0);

        assert!(blink.is_visible(t0));
        assert!(blink.is_visible(t0 + Duration::from_millis(499)));
        assert!(!blink.is_visible(t0 + Duration::from_millis(500)));
        assert!(!blink.is_visible(t0 + Duration::from_millis(999)));
        assert!(blink.is_visible(t0 + Duration::from_millis(1000)));
    }

    #[test]
    fn schedule_deduplicates_in_flight_timers() {
        let t0 = Instant::now();
        let mut blink = CursorBlink::new(t0);

        assert_eq!(blink.schedule(true, t0), Some(CURSOR_BLINK_INTERVAL));
        assert_eq!(blink.schedule(true, t0 + Duration::from_millis(50)), None);
        assert_eq!(blink.schedule(true, t0 + Duration::from_millis(250)), None);

        assert!(blink.fired(true));
        assert_eq!(
            blink.schedule(true, t0 + CURSOR_BLINK_INTERVAL),
            Some(CURSOR_BLINK_INTERVAL)
        );
    }

    #[test]
    fn reset_delays_next_blink_and_keeps_cursor_visible() {
        let t0 = Instant::now();
        let mut blink = CursorBlink::new(t0);
        assert_eq!(blink.schedule(true, t0), Some(CURSOR_BLINK_INTERVAL));

        let reset_at = t0 + Duration::from_millis(400);
        blink.reset(reset_at);

        let stale_fire_at = t0 + CURSOR_BLINK_INTERVAL;
        assert!(blink.is_visible(stale_fire_at));
        assert!(blink.fired(true));
        assert_eq!(
            blink.schedule(true, stale_fire_at),
            Some(Duration::from_millis(400))
        );
    }

    #[test]
    fn inactive_state_stops_rescheduling_after_pending_tick() {
        let t0 = Instant::now();
        let mut blink = CursorBlink::new(t0);

        assert_eq!(blink.schedule(false, t0), None);
        assert_eq!(blink.schedule(true, t0), Some(CURSOR_BLINK_INTERVAL));
        assert_eq!(blink.schedule(false, t0 + Duration::from_millis(100)), None);

        assert!(!blink.fired(false));
        assert_eq!(blink.schedule(false, t0 + Duration::from_millis(600)), None);
        assert_eq!(
            blink.schedule(true, t0 + Duration::from_millis(600)),
            Some(Duration::from_millis(400))
        );
    }
}
