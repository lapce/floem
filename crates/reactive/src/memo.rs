use std::{
    any::Any,
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashSet},
    marker::PhantomData,
    rc::Rc,
};

use crate::{
    SignalGet, SignalWith,
    effect::{EffectPriority, EffectTrait, observer_clean_up},
    id::Id,
    read::SignalTrack,
    runtime::{RUNTIME, Runtime},
    scope::Scope,
    signal::{ReadSignal, RwSignal},
};

/// How far a memo's value may be behind its sources.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Staleness {
    Clean,
    /// A memo it reads may have changed.
    Check,
    /// A signal it reads changed.
    Dirty,
}

/// The runtime's view of a memo, whatever its value type.
pub(crate) trait MemoNode {
    /// Raises the memo to `staleness`. True if it was clean, so the memos reading it
    /// have yet to be marked.
    fn mark(&self, staleness: Staleness) -> bool;
    /// Brings the memo up to date, recomputing only if a source changed.
    fn update(&self);
    /// What reads the memo's value.
    fn readers(&self) -> Vec<Id>;
}

/// A memoized derived value that only recomputes when one of its tracked
/// dependencies changes, and only notifies dependents when its value changes.
///
/// Unlike the previous implementation, this is driven by dependency invalidation
/// rather than an `Effect` that eagerly recomputes.
///
/// State derived from other state is a memo, not an effect that writes a signal: a memo computes
/// when it is read stale, and a recompute that gives an equal value reruns none of its readers.
///
/// In debug builds, with `FLOEM_MEMO_COUNTS_DIR` naming a directory, computes are counted by the
/// memo's creation site, with those nothing read; see [`memo_counts`](crate::memo_counts).
pub struct Memo<T: PartialEq + 'static> {
    getter: ReadSignal<T>,
    memo_id: Id,
}

impl<T: PartialEq + 'static> Copy for Memo<T> {}

impl<T: PartialEq + 'static> Clone for Memo<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Clone + PartialEq + 'static> SignalGet<T> for Memo<T>
where
    ReadSignal<T>: SignalGet<T>,
{
    fn id(&self) -> crate::id::Id {
        self.getter.id
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn get_untracked(&self) -> T
    where
        T: 'static,
    {
        self.ensure_fresh();
        self.getter.get_untracked()
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn get(&self) -> T
    where
        T: 'static,
    {
        self.ensure_fresh();
        self.getter.get()
    }

    fn try_get(&self) -> Option<T>
    where
        T: 'static,
    {
        self.ensure_fresh();
        self.getter.try_get()
    }

    fn try_get_untracked(&self) -> Option<T>
    where
        T: 'static,
    {
        self.ensure_fresh();
        self.getter.try_get_untracked()
    }
}

impl<T: PartialEq + 'static> SignalTrack<T> for Memo<T> {
    fn id(&self) -> crate::id::Id {
        self.getter.id
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn track(&self) {
        self.ensure_fresh();
        self.getter.track();
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn try_track(&self) {
        self.ensure_fresh();
        self.getter.try_track();
    }
}

impl<T: PartialEq + 'static> SignalWith<T> for Memo<T>
where
    ReadSignal<T>: SignalWith<T>,
{
    fn id(&self) -> crate::id::Id {
        self.getter.id
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn with<O>(&self, f: impl FnOnce(&T) -> O) -> O
    where
        T: 'static,
    {
        self.ensure_fresh();
        self.getter.with(f)
    }

    #[cfg_attr(debug_assertions, track_caller)]
    fn with_untracked<O>(&self, f: impl FnOnce(&T) -> O) -> O
    where
        T: 'static,
    {
        self.ensure_fresh();
        self.getter.with_untracked(f)
    }

    fn try_with<O>(&self, f: impl FnOnce(Option<&T>) -> O) -> O
    where
        T: 'static,
    {
        self.ensure_fresh();
        self.getter.try_with(f)
    }

    fn try_with_untracked<O>(&self, f: impl FnOnce(Option<&T>) -> O) -> O
    where
        T: 'static,
    {
        self.ensure_fresh();
        self.getter.try_with_untracked(f)
    }
}

/// Create a Memo which takes the computed value of the given function, and triggers
/// the reactive system when the computed value is different from the last computed value.
#[deprecated(
    since = "0.2.0",
    note = "Use Memo::new instead; this will be removed in a future release"
)]
#[cfg_attr(debug_assertions, track_caller)]
pub fn create_memo<T>(f: impl Fn(Option<&T>) -> T + 'static) -> Memo<T>
where
    T: PartialEq + 'static,
{
    Memo::new(f)
}

impl<T: PartialEq + 'static> Memo<T> {
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(f: impl Fn(Option<&T>) -> T + 'static) -> Self {
        Runtime::assert_ui_thread();

        let memo_id = Id::next();
        let state = Rc::new(MemoState::new(memo_id, f));

        memo_id.set_scope();
        let effect: Rc<dyn EffectTrait> = state.clone();
        RUNTIME.with(|runtime| runtime.register_effect(&effect));

        let initial = state.compute_initial();
        let getter = RwSignal::new(initial).read_only();
        state.set_signal(getter);
        let node: Rc<dyn MemoNode> = state;
        RUNTIME.with(|runtime| {
            runtime
                .memos
                .borrow_mut()
                .insert(memo_id, Rc::downgrade(&node));
            runtime
                .memo_of_signal
                .borrow_mut()
                .insert(getter.id, memo_id);
        });

        Memo { getter, memo_id }
    }

    fn ensure_fresh(&self) {
        self.with_state(|state| {
            state.ensure_fresh();
            state.count_read();
        });
    }

    fn with_state<O>(&self, f: impl FnOnce(&MemoState<T>) -> O) -> Option<O> {
        RUNTIME.with(|runtime| {
            runtime
                .get_effect(self.memo_id)
                .and_then(|effect| effect.as_any().downcast_ref::<MemoState<T>>().map(f))
        })
    }
}

type ComputeFn<T> = Box<dyn Fn(Option<&T>) -> T>;

#[cfg(not(debug_assertions))]
struct NotCounting;

#[cfg(not(debug_assertions))]
impl Drop for NotCounting {
    #[inline(always)]
    fn drop(&mut self) {}
}

struct MemoState<T: PartialEq + 'static> {
    id: Id,
    compute: ComputeFn<T>,
    getter: RefCell<Option<ReadSignal<T>>>,
    staleness: Cell<Staleness>,
    observers: RefCell<BTreeSet<Id>>,
    /// Whether the last compute counted by `memo_counts` is still unread.
    #[cfg(debug_assertions)]
    unread: Cell<bool>,
    /// Whether the last compute was a flush compute with no observer downstream, not yet read.
    #[cfg(debug_assertions)]
    flush_unread: Cell<bool>,
    _phantom: PhantomData<T>,
}

impl<T: PartialEq + 'static> MemoState<T> {
    fn new(id: Id, compute: impl Fn(Option<&T>) -> T + 'static) -> Self {
        Self {
            id,
            compute: Box::new(compute),
            getter: RefCell::new(None),
            staleness: Cell::new(Staleness::Clean),
            observers: RefCell::new(BTreeSet::new()),
            #[cfg(debug_assertions)]
            unread: Cell::new(false),
            #[cfg(debug_assertions)]
            flush_unread: Cell::new(false),
            _phantom: PhantomData,
        }
    }

    fn compute_initial(&self) -> T {
        let effect = RUNTIME
            .with(|runtime| runtime.get_effect(self.id))
            .expect("memo registered before initial compute");

        let scope = Scope(self.id, PhantomData);
        let value = Runtime::run_memo(effect, || {
            let _computing = self.computing();
            scope.enter(|| (self.compute)(None))
        });
        self.count_compute(false, false);
        value
    }

    /// Counts the signal writes made until the guard drops for this memo.
    #[inline(always)]
    fn computing(&self) -> impl Drop {
        #[cfg(debug_assertions)]
        {
            RUNTIME.with(|runtime| runtime.memo_counts.computing(self.id.created_at(), self.id))
        }
        #[cfg(not(debug_assertions))]
        {
            NotCounting
        }
    }

    /// Counts a compute. `recompute` is false for the first compute, which the flush never makes.
    #[cfg_attr(not(debug_assertions), allow(unused_variables))]
    #[inline(always)]
    fn count_compute(&self, recompute: bool, equal: bool) {
        #[cfg(debug_assertions)]
        RUNTIME.with(|runtime| {
            if runtime.memo_counts.is_on() {
                let unread = self.unread.replace(true);
                // A memo another memo's compute reads is needed if that memo is. The reading
                // memo has dropped its sources for the compute, but keeps its readers.
                let flush_unneeded = recompute
                    && runtime.memo_counts.in_flush()
                    && !runtime.has_observer_downstream(MemoNode::readers(self))
                    && !runtime.memo_counts.computing_memos().into_iter().any(|id| {
                        runtime
                            .memo(id)
                            .is_some_and(|memo| runtime.has_observer_downstream(memo.readers()))
                    });
                if self.flush_unread.replace(flush_unneeded) {
                    runtime.memo_counts.flush_unread(self.id.created_at());
                }
                runtime
                    .memo_counts
                    .computed(self.id.created_at(), unread, equal, flush_unneeded);
            }
        });
    }

    #[inline(always)]
    fn count_read(&self) {
        #[cfg(debug_assertions)]
        self.flush_unread.set(false);
        #[cfg(debug_assertions)]
        if self.unread.replace(false) {
            RUNTIME.with(|runtime| runtime.memo_counts.read(self.id.created_at()));
        }
    }

    /// Counts the last compute in `flush_unread` if it was a flush compute nothing read.
    #[cfg(debug_assertions)]
    fn count_flush_unread(&self) {
        if self.flush_unread.replace(false) {
            let site = self.id.created_at();
            let _ = RUNTIME.try_with(|runtime| runtime.memo_counts.flush_unread(site));
        }
    }

    fn set_signal(&self, getter: ReadSignal<T>) {
        self.getter.replace(Some(getter));
    }

    fn ensure_fresh(&self) {
        if self.staleness.get() == Staleness::Check {
            let sources: Vec<Id> = self.observers.borrow().iter().copied().collect();
            for source in sources {
                if let Some(memo) = RUNTIME.with(|runtime| runtime.memo_of_signal(source)) {
                    memo.update();
                }
                if self.staleness.get() == Staleness::Dirty {
                    break;
                }
            }
            if self.staleness.get() == Staleness::Check {
                self.staleness.set(Staleness::Clean);
            }
        }
        if self.staleness.get() == Staleness::Dirty {
            self.recompute();
        }
    }

    fn recompute(&self) {
        let getter = self
            .getter
            .borrow()
            .as_ref()
            .copied()
            .expect("memo getter set");
        Runtime::assert_ui_thread();
        let effect = RUNTIME
            .with(|runtime| runtime.get_effect(self.id))
            .expect("memo registered");

        struct DirtyOnUnwind<'a>(&'a Cell<Staleness>);
        impl Drop for DirtyOnUnwind<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    self.0.set(Staleness::Dirty);
                }
            }
        }
        self.staleness.set(Staleness::Clean);
        let _dirty_on_unwind = DirtyOnUnwind(&self.staleness);
        observer_clean_up(&effect);
        self.id.dispose_children();

        let scope = Scope(self.id, PhantomData);
        Runtime::hold(|| {
            let (changed, new_value) = Runtime::run_memo(effect, || {
                let _computing = self.computing();
                scope.enter(|| {
                    getter.try_with_untracked(|prev| {
                        let new_value = (self.compute)(prev);
                        let changed = match prev {
                            Some(previous) => new_value != *previous,
                            None => true,
                        };
                        (changed, new_value)
                    })
                })
            });
            self.count_compute(true, !changed);
            if changed && let Some(signal) = getter.id.signal() {
                *signal.as_local::<T>().borrow_mut() = new_value;
                RUNTIME.with(|runtime| runtime.memo_changed(getter.id));
            }
        });
    }
}

impl<T: PartialEq + 'static> Drop for MemoState<T> {
    fn drop(&mut self) {
        #[cfg(debug_assertions)]
        self.count_flush_unread();
        #[cfg(debug_assertions)]
        if self.unread.get() {
            let site = self.id.created_at();
            let _ = RUNTIME.try_with(|runtime| runtime.memo_counts.disposed_unread(site));
        }
        let getter = self.getter.get_mut().as_ref().map(|getter| getter.id);
        if RUNTIME
            .try_with(|runtime| {
                runtime.remove_effect(self.id);
                runtime.memos.borrow_mut().remove(&self.id);
                if let Some(getter) = getter {
                    runtime.memo_of_signal.borrow_mut().remove(&getter);
                }
            })
            .is_ok()
        {
            self.id.dispose();
        }
    }
}

impl<T> EffectTrait for MemoState<T>
where
    T: PartialEq + 'static,
{
    fn id(&self) -> Id {
        self.id
    }

    fn run(&self) -> bool {
        self.ensure_fresh();
        true
    }

    fn add_observer(&self, id: Id) {
        self.observers.borrow_mut().insert(id);
    }

    fn clear_observers(&self) -> HashSet<Id> {
        std::mem::take(&mut *self.observers.borrow_mut())
            .into_iter()
            .collect()
    }

    fn priority(&self) -> EffectPriority {
        EffectPriority::High
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl<T: PartialEq + 'static> MemoNode for MemoState<T> {
    fn mark(&self, staleness: Staleness) -> bool {
        let was = self.staleness.get();
        if staleness > was {
            self.staleness.set(staleness);
        }
        was == Staleness::Clean
    }

    fn update(&self) {
        self.ensure_fresh();
    }

    fn readers(&self) -> Vec<Id> {
        self.getter
            .borrow()
            .and_then(|getter| getter.id.signal())
            .map(|signal| signal.subscriber_ids().into_iter().collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disposing_a_memo_removes_it_from_the_runtime() {
        let scope = Scope::new();
        let (memo_id, signal_id) = scope.enter(|| {
            let memo = Memo::new(|_| 1);
            (memo.memo_id, memo.getter.id)
        });
        let registered = || {
            RUNTIME.with(|runtime| {
                (
                    runtime.memos.borrow().contains_key(&memo_id),
                    runtime.memo_of_signal.borrow().contains_key(&signal_id),
                )
            })
        };
        assert_eq!(registered(), (true, true), "registered while it lives");
        scope.dispose();
        assert_eq!(registered(), (false, false), "removed once disposed");
    }

    #[test]
    fn a_memo_freshens_its_sources_in_creation_order_on_every_runtime() {
        use crate::SignalUpdate;
        for run in 0..50 {
            let order = std::thread::spawn(|| {
                let ran = Rc::new(RefCell::new(Vec::new()));
                let source = RwSignal::new(0);
                let first = {
                    let ran = ran.clone();
                    Memo::new(move |_| {
                        ran.borrow_mut().push("first");
                        source.track();
                        1
                    })
                };
                let second = {
                    let ran = ran.clone();
                    Memo::new(move |_| {
                        ran.borrow_mut().push("second");
                        source.track();
                        2
                    })
                };
                let sum = Memo::new(move |_| first.get() + second.get());
                sum.get();
                ran.borrow_mut().clear();
                // Read inside the batch, before its flush runs the queued memos in id order.
                crate::Effect::batch(|| {
                    source.set(10);
                    sum.get();
                });
                ran.take()
            })
            .join()
            .unwrap();
            assert_eq!(order, ["first", "second"], "run {run}");
        }
    }
}
