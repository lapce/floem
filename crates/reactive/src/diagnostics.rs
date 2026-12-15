//! Reports about disposed signals: the panic when one is accessed, and, in debug builds, a
//! warning when disposing one disposes an effect from outside the scopes being disposed.

#[cfg(debug_assertions)]
use std::{cell::RefCell, panic::Location, sync::LazyLock};

#[cfg(debug_assertions)]
use parking_lot::Mutex;
#[cfg(debug_assertions)]
use rustc_hash::{FxHashMap, FxHashSet};

use crate::id::Id;
#[cfg(debug_assertions)]
use crate::runtime::RUNTIME;

#[cfg(debug_assertions)]
type Site = &'static Location<'static>;

/// Where each signal was created. Kept after disposal, which is when it is read, so it grows
/// with every signal a debug build creates.
#[cfg(debug_assertions)]
static SIGNAL_SITES: LazyLock<Mutex<FxHashMap<Id, Site>>> = LazyLock::new(Default::default);

#[cfg(debug_assertions)]
thread_local! {
    /// Where each live effect, updater and memo was created. Trackers have no entry.
    static EFFECT_SITES: RefCell<FxHashMap<Id, Site>> = RefCell::default();
    /// The ids whose dispose is in progress on this thread.
    static DISPOSING: RefCell<FxHashSet<Id>> = RefCell::default();
    /// The pairs of signal and effect sites already warned about.
    static WARNED: RefCell<FxHashSet<(Site, Site)>> = RefCell::default();
}

#[cfg(debug_assertions)]
pub(crate) fn record_signal_site(id: Id, site: Site) {
    SIGNAL_SITES.lock().insert(id, site);
}

#[cfg(debug_assertions)]
pub(crate) fn record_effect_site(id: Id, site: Site) {
    EFFECT_SITES.with(|sites| sites.borrow_mut().insert(id, site));
}

/// Drops the site of the effect `id`, which has been disposed.
pub(crate) fn forget_effect(id: Id) {
    #[cfg(debug_assertions)]
    let _ = EFFECT_SITES.try_with(|sites| sites.borrow_mut().remove(&id));
    #[cfg(not(debug_assertions))]
    let _ = id;
}

/// Panics for an access to the disposed signal `id`.
#[cfg_attr(debug_assertions, track_caller)]
pub(crate) fn disposed(id: Id) -> ! {
    #[cfg(debug_assertions)]
    {
        let accessed = Location::caller();
        let created = SIGNAL_SITES.lock().get(&id).copied();
        match created {
            Some(created) => {
                panic!("signal {id:?} was disposed: created at {created}, accessed at {accessed}")
            }
            None => panic!("signal {id:?} was disposed: accessed at {accessed}"),
        }
    }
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
/// pair of sites when the effect is outside every scope whose dispose is in progress.
pub(crate) fn disposing_reader(signal: Id, effect: Id) {
    #[cfg(debug_assertions)]
    {
        let Some(effect_site) = EFFECT_SITES
            .try_with(|sites| sites.borrow().get(&effect).copied())
            .ok()
            .flatten()
        else {
            return;
        };
        let Some(signal_site) = SIGNAL_SITES.lock().get(&signal).copied() else {
            return;
        };
        if inside_a_dispose(effect) {
            return;
        }
        let first = WARNED
            .try_with(|warned| warned.borrow_mut().insert((signal_site, effect_site)))
            .unwrap_or(false);
        if first {
            tracing::warn!(
                signal_created_at = %signal_site,
                effect_created_at = %effect_site,
                "an effect stops updating because a signal it read was disposed; the signal \
                 belongs to a scope the effect is outside of"
            );
        }
    }
    #[cfg(not(debug_assertions))]
    let _ = (signal, effect);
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
