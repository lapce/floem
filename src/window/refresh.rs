//! What a system tells of the frames of the screen a window is on.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::fmt::Debug;

use crate::platform::{Duration, Instant};

/// A time at which a screen begins to show a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Refresh {
    /// Before now or after.
    pub(crate) at: Instant,
    /// How long that screen shows each frame.
    pub(crate) frame: Duration,
}

pub(crate) trait Refreshes: Debug {
    /// How long the window's own screen shows a frame.
    fn frame(&self) -> Option<Duration>;
    /// A refresh the system tells of, about now. It can be another screen's.
    fn near(&self) -> Option<Refresh>;
}

/// How long a frame is at `numerator / denominator` frames a second.
pub(crate) fn frame_at_rate(numerator: u32, denominator: u32) -> Option<Duration> {
    let nanos = (u64::from(denominator) * 1_000_000_000).checked_div(numerator.into())?;
    (nanos > 0).then(|| Duration::from_nanos(nanos))
}

/// When a counter of `per_second` ticks, which stands at `count` at `now`, stood or will stand at
/// `then`.
pub(crate) fn time_of_count(
    then: u64,
    (count, now): (u64, Instant),
    per_second: u64,
) -> Option<Instant> {
    let nanos = u128::from(count.abs_diff(then)) * 1_000_000_000;
    let nanos = nanos.checked_div(per_second.into())?;
    let away = Duration::from_nanos(nanos.try_into().ok()?);
    if then <= count {
        now.checked_sub(away)
    } else {
        now.checked_add(away)
    }
}

/// `name` up to its closing 0. What stands after it is left over.
pub(crate) fn before_nul(name: &[u16]) -> &[u16] {
    let end = name.iter().position(|unit| *unit == 0);
    &name[..end.unwrap_or(name.len())]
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
    fn a_counter_says_when_it_stood_or_will_stand_somewhere() {
        let now = Instant::now() + Duration::from_secs(10);
        let time = |then, count, per_second| time_of_count(then, (count, now), per_second);
        assert_eq!(time(100, 150, 10_000), Some(now - Duration::from_millis(5)));
        assert_eq!(time(100, 100, 10_000), Some(now));
        assert_eq!(time(130, 100, 10_000), Some(now + Duration::from_millis(3)));
        assert_eq!(time(0, 100, 0), None, "a counter that stands");
        // A counter of 10 MHz a hundred years on.
        let late = 10_000_000 * 3_155_760_000;
        let micro = Duration::from_micros(1);
        assert_eq!(time(late - 10, late, 10_000_000), Some(now - micro));
        assert_eq!(time(0, u64::MAX, 1), None, "longer than a time can be");
    }

    #[test]
    fn a_name_ends_at_its_first_nul() {
        for (name, read) in [
            (&[7, 8, 0, 9][..], &[7, 8][..]),
            (&[7, 8], &[7, 8]),
            (&[0, 9], &[]),
        ] {
            assert_eq!(before_nul(name), read);
        }
    }
}
