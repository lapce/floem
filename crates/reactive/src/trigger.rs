use crate::{SignalUpdate, SignalWith, signal::RwSignal};

#[derive(Debug)]
pub struct Trigger {
    pub(crate) signal: RwSignal<()>,
}

impl Copy for Trigger {}

impl Clone for Trigger {
    fn clone(&self) -> Self {
        *self
    }
}

impl Trigger {
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn notify(&self) {
        self.signal.set(());
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn track(&self) {
        self.signal.with(|_| {});
    }

    #[allow(clippy::new_without_default)]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new() -> Self {
        Trigger {
            signal: RwSignal::new(()),
        }
    }
}

#[deprecated(
    since = "0.2.0",
    note = "Use Trigger::new instead; this will be removed in a future release"
)]
#[cfg_attr(debug_assertions, track_caller)]
pub fn create_trigger() -> Trigger {
    Trigger {
        signal: RwSignal::new(()),
    }
}
