use crate::platform::{Duration, Instant};

/// Where a window reads the time for its animations and style transitions.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Clock {
    #[default]
    System,
    /// Stands still at this instant until [`Clock::advance`] moves it.
    Held(Instant),
}

impl Clock {
    pub(crate) fn now(self) -> Instant {
        match self {
            Self::System => Instant::now(),
            Self::Held(at) => at,
        }
    }

    pub(crate) fn advance(&mut self, by: Duration) {
        if let Self::Held(at) = self {
            *at += by;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Clock;
    use crate::ViewId;
    use crate::headless::TestRoot;

    #[test]
    fn a_window_reads_the_system_clock_unless_the_harness_holds_it() {
        assert_eq!(ViewId::new_root().clock(), Clock::System);
        assert!(matches!(TestRoot::new().id().clock(), Clock::Held(_)));
    }
}
