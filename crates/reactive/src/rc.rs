use std::{fmt, marker::PhantomData, rc::Rc};

use crate::{
    ReadSignal, RwSignal, SignalGet, SignalRead, SignalTrack, SignalUpdate, SignalWith,
    SignalWrite, Trigger, WriteSignal,
    id::Id,
    read::{LocalReadRef, ReadRef},
    runtime::{RUNTIME, Runtime},
    signal::SignalState,
    write::{LocalWriteRef, WriteRef},
};

/// A read-write signal owned by its clones rather than by a scope.
///
/// It is disposed when its last clone drops, and not before: disposing the scope or rerunning
/// the effect that was current when it was made leaves it alive. Its disposal is any signal's:
/// the effects that read it are disposed, and its `Copy` views then act on a disposed signal.
///
/// [`rw`](Self::rw), [`read_only`](Self::read_only) and [`write_only`](Self::write_only) give
/// `Copy` handles to it. They are valid while any clone lives and do not keep it alive.
///
/// An effect that holds a clone keeps the signal alive as long as the effect lives, so an
/// effect that should end with the signal reads it through a `Copy` view.
///
/// Clones are equal; two signals made by separate calls to [`new`](Self::new) are not. Like
/// [`RwSignal`], it is used on the UI thread only: a value that any thread reads and writes goes
/// in an [`ArcRwSignal`](crate::ArcRwSignal).
pub struct RcRwSignal<T: 'static> {
    owner: Rc<Owner>,
    ty: PhantomData<T>,
}

/// Disposes the signal when the last clone drops it.
struct Owner(Id);

impl Drop for Owner {
    fn drop(&mut self) {
        self.0.dispose();
    }
}

impl<T: 'static> RcRwSignal<T> {
    /// Makes a signal owned by no scope, holding `value`.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(value: T) -> Self {
        RcRwSignal {
            owner: Rc::new(Owner(SignalState::new(value))),
            ty: PhantomData,
        }
    }

    /// A `Copy` read-write handle, valid while any clone lives. It does not keep the signal alive.
    pub fn rw(&self) -> RwSignal<T> {
        RwSignal {
            id: self.owner.0,
            ty: PhantomData,
            st: PhantomData,
        }
    }

    /// A `Copy` read handle, valid while any clone lives. It does not keep the signal alive.
    pub fn read_only(&self) -> ReadSignal<T> {
        self.rw().read_only()
    }

    /// A `Copy` write handle, valid while any clone lives. It does not keep the signal alive.
    pub fn write_only(&self) -> WriteSignal<T> {
        self.rw().write_only()
    }
}

impl<T: 'static> Clone for RcRwSignal<T> {
    fn clone(&self) -> Self {
        RcRwSignal {
            owner: self.owner.clone(),
            ty: PhantomData,
        }
    }
}

impl<T: 'static> Eq for RcRwSignal<T> {}

impl<T: 'static> PartialEq for RcRwSignal<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.owner, &other.owner)
    }
}

impl<T: 'static> fmt::Debug for RcRwSignal<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RcRwSignal")
            .field("id", &self.owner.0)
            .finish()
    }
}

impl<T: Clone + 'static> SignalGet<T> for RcRwSignal<T> {
    fn id(&self) -> Id {
        self.owner.0
    }
}

impl<T: 'static> SignalWith<T> for RcRwSignal<T> {
    fn id(&self) -> Id {
        self.owner.0
    }
}

impl<T: 'static> SignalTrack<T> for RcRwSignal<T> {
    fn id(&self) -> Id {
        self.owner.0
    }
}

impl<T: 'static> SignalRead<T> for RcRwSignal<T> {
    fn id(&self) -> Id {
        self.owner.0
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_read(&self) -> Option<ReadRef<'_, T>> {
        Runtime::assert_ui_thread();
        self.owner.0.signal().map(|signal| {
            signal.subscribe();
            ReadRef::Local(LocalReadRef::new(signal.as_local::<T>()))
        })
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_read_untracked(&self) -> Option<ReadRef<'_, T>> {
        Runtime::assert_ui_thread();
        self.owner
            .0
            .signal()
            .map(|signal| ReadRef::Local(LocalReadRef::new(signal.as_local::<T>())))
    }
}

impl<T: 'static> SignalUpdate<T> for RcRwSignal<T> {
    fn id(&self) -> Id {
        self.owner.0
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn set(&self, new_value: T) {
        self.rw().set(new_value)
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn update(&self, f: impl FnOnce(&mut T)) {
        self.rw().update(f)
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_update<O>(&self, f: impl FnOnce(&mut T) -> O) -> Option<O> {
        self.rw().try_update(f)
    }
}

impl<T: 'static> SignalWrite<T> for RcRwSignal<T> {
    fn id(&self) -> Id {
        self.owner.0
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_write(&self) -> Option<WriteRef<'_, T>> {
        Runtime::assert_ui_thread();
        let signal = self.owner.0.signal()?;
        Some(WriteRef::Local(LocalWriteRef::new(
            signal.id,
            signal.as_local::<T>(),
        )))
    }
}

/// A [`Trigger`] owned by its clones rather than by a scope, under the same lifetime rule as
/// [`RcRwSignal`]: it is disposed when its last clone drops, and the effects that track it are
/// disposed with it. An effect that should end with it tracks it through
/// [`trigger`](Self::trigger), since an effect holding a clone keeps it alive.
#[derive(Clone, PartialEq, Eq)]
pub struct RcTrigger {
    signal: RcRwSignal<()>,
}

impl fmt::Debug for RcTrigger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RcTrigger")
            .field("id", &self.signal.owner.0)
            .finish()
    }
}

impl RcTrigger {
    /// Makes a trigger owned by no scope.
    #[allow(clippy::new_without_default)]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new() -> Self {
        RcTrigger {
            signal: RcRwSignal::new(()),
        }
    }

    /// Reruns the effects that track it.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn notify(&self) {
        self.signal.set(());
    }

    /// A `Copy` view, valid while any clone lives. It does not keep the trigger alive.
    ///
    /// After the last clone drops, the view's `notify` does nothing and its `track` panics, as a
    /// disposed [`Trigger`]'s do.
    pub fn trigger(&self) -> Trigger {
        Trigger {
            signal: self.signal.rw(),
        }
    }

    /// Subscribes the running effect to it.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn track(&self) {
        self.signal.with(|_| {});
    }

    /// Runs `f` after the trigger loses its last subscriber: an effect, memo, updater or tracker
    /// that reran without tracking it, or was disposed. `f` runs once no run, batch or disposal
    /// is in progress on this thread and the effects they queued have run, and only if nothing
    /// tracks the trigger by then; once for each such loss. `f` may read and write signals.
    /// Replaces any earlier callback; dropping the trigger drops `f`.
    pub fn on_unobserved(&self, f: impl Fn() + 'static) {
        let id = self.signal.owner.0;
        let old = RUNTIME.with(|runtime| {
            runtime
                .unobserved_callbacks
                .borrow_mut()
                .insert(id, Rc::new(f))
        });
        drop(old);
    }

    /// Whether a live effect tracked it in its latest run. An effect that is running has
    /// dropped what it tracked until it tracks it again.
    pub fn is_tracked(&self) -> bool {
        self.signal
            .owner
            .0
            .signal()
            .is_some_and(|signal| !signal.subscribers.lock().is_empty())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::{RcRwSignal, RcTrigger};
    use crate::{
        Effect, RwSignal, Scope, SignalGet, SignalRead, SignalTrack, SignalUpdate, SignalWrite,
    };

    /// Sets its flag when dropped, so an effect that captures it shows when it is disposed.
    struct DropFlag(Rc<Cell<bool>>);

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }

    /// An effect that counts its runs and tracks `track`, and the flag its disposal sets.
    fn counting_effect(track: impl Fn() + 'static) -> (Rc<Cell<u32>>, Rc<Cell<bool>>) {
        let (runs, disposed) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
        let (r, flag) = (runs.clone(), DropFlag(disposed.clone()));
        Effect::new(move |_| {
            let _ = &flag;
            track();
            r.set(r.get() + 1);
        });
        (runs, disposed)
    }

    #[test]
    fn clones_share_the_value_and_a_write_through_one_reruns_a_reader_of_another() {
        let a = RcRwSignal::new(1);
        let b = a.clone();
        assert_eq!(a, b, "clones are equal");
        assert_ne!(a, RcRwSignal::new(1), "two signals are not");
        let reader = b.clone();
        let (runs, _) = counting_effect(move || reader.track());
        a.set(2);
        assert_eq!(b.get_untracked(), 2, "the clone sees the write");
        assert_eq!(runs.get(), 2, "the effect reading the clone reran");
    }

    #[test]
    fn disposing_the_scope_current_at_creation_leaves_it_readable() {
        let scope = Scope::new();
        let s = scope.enter(|| RcRwSignal::new(1));
        scope.dispose();
        assert_eq!(s.try_get_untracked(), Some(1));
    }

    #[test]
    fn made_in_an_effects_run_it_outlives_the_reruns_while_a_clone_is_held() {
        let held: Rc<RefCell<Option<RcRwSignal<u32>>>> = Rc::default();
        let rerun = RwSignal::new(0);
        let h = held.clone();
        Effect::new(move |_| {
            rerun.track();
            if h.borrow().is_none() {
                *h.borrow_mut() = Some(RcRwSignal::new(1));
            }
        });
        let s = held.borrow().clone().expect("made in the first run");
        let reader = s.clone();
        let (runs, _) = counting_effect(move || reader.track());
        rerun.set(1);
        rerun.set(2);
        assert_eq!(s.try_get_untracked(), Some(1), "alive after two reruns");
        s.set(5);
        assert_eq!(runs.get(), 2, "the effect reading it still reruns");
    }

    #[test]
    fn after_the_last_clone_drops_its_views_act_on_a_disposed_signal() {
        let s = RcRwSignal::new(1);
        let (read, write) = (s.read_only(), s.write_only());
        let (runs, disposed) = counting_effect(move || read.track());
        let clone = s.clone();
        drop(s);
        assert_eq!(read.try_get_untracked(), Some(1), "a clone still holds it");
        drop(clone);
        assert_eq!(read.try_get_untracked(), None, "the read view reads None");
        write.set(3);
        assert_eq!(runs.get(), 1, "the write through the view reran nothing");
        assert!(disposed.get(), "the effect that read it was disposed");
    }

    #[test]
    fn a_trigger_notifies_through_its_view_until_its_last_clone_drops() {
        let t = RcTrigger::new();
        let clone = t.clone();
        let view = t.trigger();
        let (runs, disposed) = counting_effect(move || view.track());
        t.notify();
        assert_eq!(runs.get(), 2, "notify reran the effect tracking the view");
        drop(t);
        view.notify();
        assert_eq!(runs.get(), 3, "the view notifies while a clone lives");
        drop(clone);
        assert!(disposed.get(), "the effect that tracked it was disposed");
        view.notify();
        assert_eq!(runs.get(), 3, "the view's notify reran nothing");
    }

    #[test]
    fn reads_and_writes_on_the_signal_itself_reach_its_value() {
        let s = RcRwSignal::new(1);
        assert_eq!(*s.read(), 1);
        assert_eq!(s.try_read().map(|r| *r), Some(1));
        assert_eq!(s.try_read_untracked().map(|r| *r), Some(1));
        *s.write() = 2;
        assert_eq!(s.get_untracked(), 2, "write");
        *s.try_write().expect("alive") = 3;
        assert_eq!(s.get_untracked(), 3, "try_write");
        s.update(|v| *v += 1);
        assert_eq!(s.get_untracked(), 4, "update");
        assert_eq!(s.try_update(|v| std::mem::replace(v, 5)), Some(4));
        assert_eq!(s.get_untracked(), 5, "try_update");
    }

    #[test]
    fn an_effect_reruns_after_try_read_and_not_after_try_read_untracked() {
        let s = RcRwSignal::new(1);
        let tracked = s.clone();
        let (runs, _) = counting_effect(move || {
            tracked.try_read();
        });
        let untracked = s.clone();
        let (untracked_runs, _) = counting_effect(move || {
            untracked.try_read_untracked();
        });
        *s.try_write().expect("alive") = 2;
        assert_eq!(runs.get(), 2, "the try_write reran the try_read effect");
        s.update(|v| *v += 1);
        assert_eq!(runs.get(), 3, "the update reran it");
        assert_eq!(
            untracked_runs.get(),
            1,
            "the try_read_untracked effect never reran"
        );
    }

    #[test]
    fn an_effect_holding_a_clone_keeps_the_trigger_alive_and_tracks_it() {
        let t = RcTrigger::new();
        let view = t.trigger();
        let held = t.clone();
        let (runs, disposed) = counting_effect(move || held.track());
        drop(t);
        view.notify();
        assert_eq!(
            runs.get(),
            2,
            "the view's notify reran the effect tracking the clone"
        );
        assert!(!disposed.get(), "the effect, and so the trigger, is alive");
    }

    #[test]
    fn debug_names_the_type_and_its_id() {
        let s = RcRwSignal::new(1);
        let t = RcTrigger::new();
        assert_eq!(
            format!("{s:?}"),
            format!("RcRwSignal {{ id: {:?} }}", s.owner.0)
        );
        assert_eq!(
            format!("{t:?}"),
            format!("RcTrigger {{ id: {:?} }}", t.signal.owner.0)
        );
    }

    #[test]
    fn is_tracked_follows_the_latest_run_of_live_effects() {
        let t = RcTrigger::new();
        assert!(!t.is_tracked(), "nothing tracked it");
        let on = RwSignal::new(true);
        let view = t.trigger();
        let scope = Scope::new();
        scope.enter(|| {
            Effect::new(move |_| {
                if on.get() {
                    view.track();
                }
            })
        });
        assert!(t.is_tracked(), "the effect's run tracked it");
        on.set(false);
        assert!(!t.is_tracked(), "the rerun did not");
        on.set(true);
        assert!(t.is_tracked(), "the next rerun did");
        scope.dispose();
        assert!(!t.is_tracked(), "the effect is disposed");
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_disposed_signal_panic_names_the_line_that_made_it() {
        let line = line!() + 1;
        let s = RcRwSignal::new(1);
        let view = s.rw();
        drop(s);
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| view.get_untracked()))
            .expect_err("reading through the view panics");
        let message = panic.downcast_ref::<String>().cloned().unwrap_or_default();
        let site = format!("created at {}:{line}:", file!());
        assert!(message.contains(&site), "{message:?} names {site}");
    }
}
