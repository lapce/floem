//! Reports about disposed signals: the panic when one is accessed, and, in debug builds, a
//! warning when disposing one disposes an effect from outside the scopes being disposed. Each
//! warning or error also reaches the hooks [`on_diagnostic`] registers on its thread.

use std::fmt;
use std::panic::Location as SiteLocation;
use std::rc::Rc;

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

/// What a [`Diagnostic`] reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DiagnosticKind {
    /// An effect, updater or memo stops updating because a signal it read was disposed with a
    /// scope the reader is outside of. Raised only in builds with debug assertions.
    DisposedReader,
    /// An effect ran its limit of times in one flush and is skipped until the next.
    RunLimit,
}

/// A problem floem_reactive detected, as [`on_diagnostic`]'s hooks receive it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub kind: DiagnosticKind,
    pub message: String,
    /// The creation sites it names. For [`DiagnosticKind::DisposedReader`], the signal's then
    /// the reader's; for [`DiagnosticKind::RunLimit`], the effect's, in builds with debug
    /// assertions.
    pub sites: Vec<&'static SiteLocation<'static>>,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)?;
        for site in &self.sites {
            write!(f, "; {site}")?;
        }
        Ok(())
    }
}

type Hook = Rc<dyn Fn(&Diagnostic)>;

thread_local! {
    static HOOKS: std::cell::RefCell<Vec<(u64, Hook)>> = const { std::cell::RefCell::new(Vec::new()) };
    static NEXT_HOOK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Reports every diagnostic raised on this thread to `hook`, each occurrence, until the
/// returned handle is dropped. The `tracing` output is the same with or without hooks.
pub fn on_diagnostic(hook: impl Fn(&Diagnostic) + 'static) -> DiagnosticHook {
    let id = NEXT_HOOK.with(|next| {
        let id = next.get();
        next.set(id + 1);
        id
    });
    HOOKS.with(|hooks| hooks.borrow_mut().push((id, Rc::new(hook))));
    DiagnosticHook {
        id,
        _not_send: std::marker::PhantomData,
    }
}

/// A hook from [`on_diagnostic`]; dropping it unregisters the hook.
#[must_use = "the hook is unregistered when this is dropped"]
pub struct DiagnosticHook {
    id: u64,
    _not_send: std::marker::PhantomData<Rc<()>>,
}

impl Drop for DiagnosticHook {
    fn drop(&mut self) {
        let _ = HOOKS.try_with(|hooks| hooks.borrow_mut().retain(|(id, _)| *id != self.id));
    }
}

impl fmt::Debug for DiagnosticHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DiagnosticHook").finish_non_exhaustive()
    }
}

/// Hands the diagnostic `make` builds to this thread's hooks. `make` runs only when a hook is
/// registered.
pub(crate) fn raise(make: impl FnOnce() -> Diagnostic) {
    let hooks: Vec<Hook> = HOOKS
        .try_with(|hooks| {
            hooks
                .borrow()
                .iter()
                .map(|(_, hook)| hook.clone())
                .collect()
        })
        .unwrap_or_default();
    if hooks.is_empty() {
        return;
    }
    let diagnostic = make();
    for hook in hooks {
        hook(&diagnostic);
    }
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
    disposing_reader_of(signal.id, signal.binds_scope, effect);
    #[cfg(not(debug_assertions))]
    let _ = (signal, effect);
}

/// [`disposing_reader`] for a signal disposed on another thread, raised on `effect`'s.
pub(crate) fn disposing_reader_of(signal: Id, binds_scope: bool, effect: Id) {
    #[cfg(debug_assertions)]
    {
        if binds_scope || !is_effect_updater_or_memo(effect) || inside_a_dispose(effect) {
            return;
        }
        let sites = (signal.created_at(), effect.created_at());
        raise(|| Diagnostic {
            kind: DiagnosticKind::DisposedReader,
            message: DISPOSED_READER.to_string(),
            sites: vec![sites.0, sites.1],
        });
        let first = WARNED
            .try_with(|warned| warned.borrow_mut().insert(sites))
            .unwrap_or(false);
        if first {
            tracing::warn!(
                signal_created_at = %sites.0,
                effect_created_at = %sites.1,
                "{DISPOSED_READER}"
            );
        }
    }
    #[cfg(not(debug_assertions))]
    let _ = (signal, binds_scope, effect);
}

#[cfg(debug_assertions)]
const DISPOSED_READER: &str = "an effect stops updating because a signal it read was disposed; \
                               the signal belongs to a scope the effect is outside of";

/// Whether `id` is a live effect, updater or memo, not a tracker.
#[cfg(debug_assertions)]
fn is_effect_updater_or_memo(id: Id) -> bool {
    RUNTIME
        .try_with(|runtime| {
            runtime
                .effects
                .borrow()
                .get(&id)
                .is_some_and(|observer| !observer.effect.as_any().is::<TrackingEffect>())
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
