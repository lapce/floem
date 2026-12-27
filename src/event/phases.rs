use crate::event::Phase;

bitflags::bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub struct Phases: u8 {
        const CAPTURE = 0b1;
        const TARGET = 0b10;
        const BUBBLE = 0b100;
        const BROADCAST = 0b1000;
    }
}
impl Phases {
    /// Target and Bubble phases
    pub const TARGET_AND_BUBBLE: Phases =
        Phases::from_bits_truncate(Phases::TARGET.bits() | Phases::BUBBLE.bits());

    /// Capture and Target phases
    pub const CAPTURE_AND_TARGET: Phases =
        Phases::from_bits_truncate(Phases::CAPTURE.bits() | Phases::TARGET.bits());

    /// Capture and Bubble phases
    pub const CAPTURE_AND_BUBBLE: Phases =
        Phases::from_bits_truncate(Phases::CAPTURE.bits() | Phases::BUBBLE.bits());

    /// Broadcast phase only (for an event that is sent to many views)
    pub const BROADCAST_ONLY: Phases = Phases::BROADCAST;
    /// All standard phases (capture/target/bubble) - common for pointer events
    pub const STANDARD: Phases = Phases::from_bits_truncate(
        Phases::CAPTURE.bits() | Phases::TARGET.bits() | Phases::BUBBLE.bits(),
    );

    /// Check if this phase set includes the given phase.
    pub fn matches(&self, phase: &Phase) -> bool {
        match phase {
            Phase::Capture => self.contains(Phases::CAPTURE),
            Phase::Target => self.contains(Phases::TARGET),
            Phase::Bubble => self.contains(Phases::BUBBLE),
            Phase::Broadcast => self.contains(Phases::BROADCAST), // <- Add this
        }
    }
}

/// Configuration for event callbacks that determines when they should be invoked during event propagation.
///
/// Event listeners in Floem are called during different phases of the event propagation pipeline,
/// similar to the DOM event model. This config allows you to specify which phases your callback
/// should respond to.
///
/// The default is the target and bubble phases. Listen in the capture phase to act before the views
/// under this one:
///
/// ```
/// use floem::event::{EventCallbackConfig, EventPropagation, Phases, listener};
/// use floem::prelude::*;
///
/// let view = Empty::new().on_event_with_config(
///     listener::KeyDown,
///     EventCallbackConfig {
///         phases: Phases::CAPTURE,
///     },
///     |_, _| EventPropagation::Continue,
/// );
/// ```
#[derive(Clone, Copy, PartialEq)]
pub struct EventCallbackConfig {
    /// Determines which event propagation phases should trigger this callback.
    pub phases: Phases,
}
impl Default for EventCallbackConfig {
    fn default() -> Self {
        Self {
            phases: Phases::TARGET | Phases::BUBBLE,
        }
    }
}
