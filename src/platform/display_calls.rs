//! What a window's clock and its display ask of each other.
//!
//! In a file of its own, since `tests/display_link.rs` builds the display link without the clock.

use std::fmt::Debug;
use std::time::Duration;
#[cfg(target_os = "macos")]
use std::time::Instant;

/// The calls a display makes at each of its frames.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) trait DisplayCalls: Debug {
    /// Calls from the display's next frame on, which can come at once or a whole frame later.
    fn start(&self);
    fn pause(&self);
    /// The time between two calls. Until the first one it is that of the screen's highest rate,
    /// and `None` while the window is on no screen.
    fn frame_length(&self) -> Option<Duration>;
}

/// Who is told of a display's ticks.
#[cfg(target_os = "macos")]
pub(crate) trait DisplayTicks {
    /// The display showed a frame at `timestamp`, a little before now.
    fn tick(&self, timestamp: Instant);
}
