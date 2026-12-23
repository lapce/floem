use floem_reactive::{Effect, UpdaterEffect};
use std::any::Any;
#[cfg(debug_assertions)]
use std::panic::Location;

/// The line of a call into floem's API, kept in debug builds to name what floem makes for that
/// call after it returns.
#[derive(Clone, Copy)]
pub(crate) struct CallSite {
    #[cfg(debug_assertions)]
    location: &'static Location<'static>,
}

impl CallSite {
    #[cfg_attr(debug_assertions, track_caller)]
    pub(crate) fn caller() -> Self {
        CallSite {
            #[cfg(debug_assertions)]
            location: Location::caller(),
        }
    }

    pub(crate) fn effect<T: Any + 'static>(self, f: impl Fn(Option<T>) -> T + 'static) {
        #[cfg(debug_assertions)]
        Effect::new_at(self.location, f);
        #[cfg(not(debug_assertions))]
        Effect::new(f);
    }

    /// [`CallSite::effect`] owned by `scope`.
    #[cfg(feature = "editor")]
    pub(crate) fn effect_in<T: Any + 'static>(
        self,
        scope: floem_reactive::Scope,
        f: impl Fn(Option<T>) -> T + 'static,
    ) {
        scope.enter(|| self.effect(f));
    }

    pub(crate) fn updater<R: 'static>(
        self,
        compute: impl Fn() -> R + 'static,
        on_change: impl Fn(R) + 'static,
    ) -> R {
        #[cfg(debug_assertions)]
        return UpdaterEffect::new_at(self.location, compute, on_change);
        #[cfg(not(debug_assertions))]
        UpdaterEffect::new(compute, on_change)
    }
}
