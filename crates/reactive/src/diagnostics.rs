//! Reports about disposed signals: the panic when one is accessed, and, in debug builds, a
//! warning when disposing one disposes an effect from outside the scopes being disposed.

#[cfg(debug_assertions)]
use std::{cell::RefCell, panic::Location};

#[cfg(debug_assertions)]
use rustc_hash::FxHashSet;

#[cfg(debug_assertions)]
use crate::{effect::TrackingEffect, runtime::RUNTIME};
use crate::{id::Id, signal::SignalState};

#[cfg(debug_assertions)]
type Site = &'static Location<'static>;

#[cfg(debug_assertions)]
thread_local! {
    /// The ids whose dispose, or whose children's dispose on a rerun, is in progress.
    static DISPOSING: RefCell<FxHashSet<Id>> = RefCell::default();
    /// The pairs of signal and effect creation sites already warned about.
    static WARNED: RefCell<FxHashSet<(Site, Site)>> = RefCell::default();
}

/// Panics for an access to the disposed signal `id`.
#[cfg_attr(debug_assertions, track_caller)]
pub(crate) fn disposed(id: Id) -> ! {
    #[cfg(debug_assertions)]
    panic!(
        "signal {id:?} was disposed: created at {}, accessed at {}",
        id.created_at(),
        Location::caller()
    );
    #[cfg(not(debug_assertions))]
    panic!("signal {id:?} was disposed")
}

/// Runs the dispose of `id`, or of its children when it reruns, marking it in progress for
/// [`disposing_reader`].
pub(crate) fn disposing<T>(id: Id, f: impl FnOnce() -> T) -> T {
    #[cfg(debug_assertions)]
    {
        struct Done(Option<Id>);
        impl Drop for Done {
            fn drop(&mut self) {
                if let Some(id) = self.0 {
                    let _ = DISPOSING.try_with(|ids| ids.borrow_mut().remove(&id));
                }
            }
        }
        // A dispose nested inside one already in progress for the same id leaves the mark to
        // the outer one.
        let first = DISPOSING
            .try_with(|ids| ids.borrow_mut().insert(id))
            .unwrap_or(false);
        let _done = Done(first.then_some(id));
        f()
    }
    #[cfg(not(debug_assertions))]
    {
        let _ = id;
        f()
    }
}

/// Called when disposing `signal` is about to dispose its subscriber `effect`: warns once per
/// pair of creation sites when the effect is outside every scope whose dispose is in progress.
pub(crate) fn disposing_reader(signal: &SignalState, effect: Id) {
    #[cfg(debug_assertions)]
    {
        if signal.binds_scope || !is_effect_updater_or_memo(effect) || inside_a_dispose(effect) {
            return;
        }
        let sites = (signal.id.created_at(), effect.created_at());
        let first = WARNED
            .try_with(|warned| warned.borrow_mut().insert(sites))
            .unwrap_or(false);
        if first {
            tracing::warn!(
                signal_created_at = %sites.0,
                effect_created_at = %sites.1,
                "an effect stops updating because a signal it read was disposed; the signal \
                 belongs to a scope the effect is outside of"
            );
        }
    }
    #[cfg(not(debug_assertions))]
    let _ = (signal, effect);
}

/// Whether `id` is a live effect, updater or memo, not a tracker.
#[cfg(debug_assertions)]
fn is_effect_updater_or_memo(id: Id) -> bool {
    RUNTIME
        .try_with(|runtime| {
            runtime
                .effects
                .borrow()
                .get(&id)
                .is_some_and(|effect| !effect.as_any().is::<TrackingEffect>())
        })
        .unwrap_or(false)
}

/// Whether `id` or one of its ancestor scopes is being disposed.
#[cfg(debug_assertions)]
fn inside_a_dispose(id: Id) -> bool {
    DISPOSING
        .try_with(|disposing| {
            let disposing = disposing.borrow();
            RUNTIME.with(|runtime| {
                let parents = runtime.parents.borrow();
                let mut current = Some(id);
                while let Some(id) = current {
                    if disposing.contains(&id) {
                        return true;
                    }
                    current = parents.get(&id).copied();
                }
                false
            })
        })
        .unwrap_or(false)
}
