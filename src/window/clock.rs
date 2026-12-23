use crate::platform::Instant;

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
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::Clock;
    use crate::ViewId;
    use crate::headless::TestRoot;
    use crate::platform::time::Instant;
    use crate::view::VIEW_STORAGE;

    #[test]
    fn a_window_reads_the_system_clock_unless_the_harness_holds_it() {
        assert_eq!(ViewId::new_root().clock(), Clock::System);
        assert!(matches!(TestRoot::new().id().clock(), Clock::Held(_)));
    }

    #[test]
    fn a_view_reads_the_time_of_its_own_window() {
        let start = Instant::now();
        let views = [1, 2].map(|at| {
            let root = TestRoot::new();
            root.id()
                .set_clock(Clock::Held(start + Duration::from_secs(at)));
            ViewId::new()
        });
        assert_eq!(views.map(|view| (view.now() - start).as_secs()), [1, 2]);
    }

    #[test]
    fn removing_a_window_root_drops_its_clock() {
        let clocks = || VIEW_STORAGE.with_borrow(|s| s.clocks.len());
        let before = clocks();
        let root = TestRoot::new().id();
        assert_eq!(clocks(), before + 1, "a held clock is stored for the root");
        root.remove();
        assert_eq!(clocks(), before, "removing the root drops its clock");
    }
}
