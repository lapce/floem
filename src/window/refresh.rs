//! What a system tells of the frames of the screen a window is on.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::fmt::Debug;

use crate::platform::{Duration, Instant};

/// A frame a screen has begun to show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Refresh {
    pub(crate) at: Instant,
    /// How long that screen shows each frame.
    pub(crate) frame: Duration,
}

pub(crate) trait Refreshes: Debug {
    /// How long the window's own screen shows a frame.
    fn frame(&self) -> Option<Duration>;
    /// The last refresh the system tells of. It can be another screen's.
    fn last(&self) -> Option<Refresh>;
}

/// How long a frame is at `numerator / denominator` frames a second.
pub(crate) fn frame_at_rate(numerator: u32, denominator: u32) -> Option<Duration> {
    let nanos = (u64::from(denominator) * 1_000_000_000).checked_div(numerator.into())?;
    (nanos > 0).then(|| Duration::from_nanos(nanos))
}

/// How long before `now` a counter of `per_second` ticks stood at `then`. `None` if it has yet to.
pub(crate) fn ticks_ago(then: u64, now: u64, per_second: u64) -> Option<Duration> {
    let nanos = u128::from(now.checked_sub(then)?) * 1_000_000_000;
    let nanos = nanos.checked_div(per_second.into())?;
    Some(Duration::from_nanos(nanos.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rate_that_is_not_whole_keeps_its_fraction() {
        for (numerator, denominator, nanos) in [
            (60_000, 1001, Some(16_683_333)),
            (60, 1, Some(16_666_666)),
            (143_981, 1000, Some(6_945_360)),
            (0, 1, None),
            (60, 0, None),
            (0, 0, None),
        ] {
            let frame = frame_at_rate(numerator, denominator);
            assert_eq!(frame, nanos.map(Duration::from_nanos));
        }
    }

    #[test]
    fn a_counter_says_how_long_ago_it_stood_somewhere() {
        let ago = |then, now, per_second| ticks_ago(then, now, per_second);
        assert_eq!(ago(100, 150, 10_000), Some(Duration::from_millis(5)));
        assert_eq!(ago(100, 100, 10_000), Some(Duration::ZERO));
        assert_eq!(ago(101, 100, 10_000), None, "ahead of now");
        assert_eq!(ago(0, 100, 0), None, "a counter that stands");
        // A counter of 10 MHz a hundred years on.
        let now = 10_000_000 * 3_155_760_000;
        assert_eq!(
            ago(now - 10, now, 10_000_000),
            Some(Duration::from_micros(1))
        );
        assert_eq!(ago(0, u64::MAX, 1), None, "longer than a time can be");
    }
}
