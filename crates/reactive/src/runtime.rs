use std::{
    any::{Any, TypeId},
    cell::{Cell, RefCell},
    cmp::Reverse,
    rc::{Rc, Weak},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, ThreadId},
};

use rustc_hash::{FxHashMap, FxHashSet};

use smallvec::SmallVec;

use crate::{
    effect::{EffectPriority, EffectTrait, run_effect},
    id::Id,
    memo::{MemoNode, Staleness},
    signal::SignalState,
    sync_runtime::SYNC_RUNTIME,
};

/// Type alias for context storage within a scope.
pub(crate) type ScopeContexts = FxHashMap<TypeId, Box<dyn Any>>;

thread_local! {
pub static RUNTIME: Runtime = Runtime::new();
}

static UI_THREAD_ID: OnceLock<ThreadId> = OnceLock::new();
#[cfg(debug_assertions)]
static UI_THREAD_SET_LOCATION: OnceLock<&'static std::panic::Location<'static>> = OnceLock::new();
static ENFORCE_UI_THREAD: AtomicBool = AtomicBool::new(false);

/// The internal reactive Runtime which stores all the reactive system states in a
/// thread local.
pub struct Runtime {
    pub(crate) current_effect: RefCell<Option<Rc<dyn EffectTrait>>>,
    pub(crate) current_scope: RefCell<Id>,
    pub(crate) children: RefCell<FxHashMap<Id, FxHashSet<Id>>>,
    pub(crate) parents: RefCell<FxHashMap<Id, Id>>,
    pub(crate) signals: RefCell<FxHashMap<Id, SignalState>>,
    pub(crate) effects: RefCell<FxHashMap<Id, Rc<dyn EffectTrait>>>,
    pub(crate) scope_contexts: RefCell<FxHashMap<Id, ScopeContexts>>,
    pub(crate) batching: Cell<bool>,
    pub(crate) pending_effects: RefCell<SmallVec<[Id; 10]>>,
    pub(crate) pending_effects_set: RefCell<FxHashSet<Id>>,
    pub(crate) memos: RefCell<FxHashMap<Id, Weak<dyn MemoNode>>>,
    /// A memo's value signal, to the memo.
    pub(crate) memo_of_signal: RefCell<FxHashMap<Id, Id>>,
    pub(crate) flushing: Cell<usize>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self::new()
    }
}

impl Runtime {
    pub(crate) fn new() -> Self {
        Self {
            current_effect: RefCell::new(None),
            current_scope: RefCell::new(Id::next()),
            children: RefCell::new(FxHashMap::default()),
            parents: RefCell::new(FxHashMap::default()),
            signals: Default::default(),
            effects: Default::default(),
            scope_contexts: Default::default(),
            batching: Cell::new(false),
            pending_effects: RefCell::new(SmallVec::new()),
            pending_effects_set: RefCell::new(FxHashSet::default()),
            memos: Default::default(),
            memo_of_signal: Default::default(),
            flushing: Cell::new(0),
        }
    }

    /// Call this once on the UI thread during initialization.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn init_on_ui_thread() {
        let current = thread::current().id();
        match UI_THREAD_ID.set(current) {
            Ok(_) => {}
            Err(_) => {
                assert_eq!(
                    UI_THREAD_ID.get(),
                    Some(&current),
                    "UI thread id already set to a different thread"
                );
            }
        }
        #[cfg(debug_assertions)]
        {
            let caller = std::panic::Location::caller();
            let _ = UI_THREAD_SET_LOCATION.set(caller);
        }
        ENFORCE_UI_THREAD.store(true, Ordering::Relaxed);
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn assert_ui_thread() {
        if !ENFORCE_UI_THREAD.load(Ordering::Relaxed) {
            return;
        }

        let current = thread::current().id();
        match UI_THREAD_ID.get() {
            Some(ui_id) => {
                if *ui_id != current {
                    #[cfg(debug_assertions)]
                    {
                        let caller = std::panic::Location::caller();
                        let set_at = UI_THREAD_SET_LOCATION.get();
                        let set_info = set_at
                            .map(|loc| format!(" (set at {}:{})", loc.file(), loc.line()))
                            .unwrap_or_default();
                        panic!(
                            "Unsync runtime access from non-UI thread\n  expected UI thread: {:?}{}\n  current thread: {:?}\n  caller: {}:{}",
                            ui_id,
                            set_info,
                            current,
                            caller.file(),
                            caller.line(),
                        );
                    }
                    #[cfg(not(debug_assertions))]
                    {
                        assert_eq!(
                            *ui_id, current,
                            "Unsync runtime access from non-UI thread: expected {:?}, got {:?}",
                            ui_id, current
                        );
                    }
                }
            }
            None => {
                // Once enforcement is on, first access defines the UI thread.
                let _ = UI_THREAD_ID.set(current);
            }
        }
    }

    pub fn is_ui_thread() -> bool {
        if !ENFORCE_UI_THREAD.load(Ordering::Relaxed) {
            true
        } else {
            UI_THREAD_ID
                .get()
                .map(|id| *id == thread::current().id())
                .unwrap_or(false)
        }
    }

    pub(crate) fn register_effect(&self, effect: &Rc<dyn EffectTrait>) {
        self.effects
            .borrow_mut()
            .insert(effect.id(), effect.clone());
    }

    pub(crate) fn remove_effect(&self, id: Id) {
        self.effects.borrow_mut().remove(&id);
    }

    pub(crate) fn get_effect(&self, id: Id) -> Option<Rc<dyn EffectTrait>> {
        self.effects.borrow().get(&id).cloned()
    }

    pub(crate) fn add_pending_effect(&self, effect_id: Id) {
        let mut set = self.pending_effects_set.borrow_mut();
        if set.insert(effect_id) {
            self.pending_effects.borrow_mut().push(effect_id);
        }
    }

    pub(crate) fn memo(&self, id: Id) -> Option<Rc<dyn MemoNode>> {
        self.memos.borrow().get(&id).and_then(Weak::upgrade)
    }

    /// The memo whose value `signal` holds.
    pub(crate) fn memo_of_signal(&self, signal: Id) -> Option<Rc<dyn MemoNode>> {
        let memo = self.memo_of_signal.borrow().get(&signal).copied()?;
        self.memo(memo)
    }

    /// Marks the memos among `readers` at `staleness`, and every memo that reads them,
    /// directly or through other memos, as possibly out of date.
    pub(crate) fn mark_stale(&self, readers: impl IntoIterator<Item = Id>, staleness: Staleness) {
        for id in readers {
            if let Some(memo) = self.memo(id)
                && memo.mark(staleness)
            {
                self.mark_stale(memo.readers(), Staleness::Check);
            }
        }
    }

    /// Queues the readers of a signal that was written, marking its memos out of date.
    pub(crate) fn signal_written(&self, readers: &[Id]) {
        self.mark_stale(readers.iter().copied(), Staleness::Dirty);
        for id in readers {
            self.add_pending_effect(*id);
        }
    }

    /// Queues the readers of a memo whose value changed. Inside a flush they run in it,
    /// after what it already holds.
    pub(crate) fn memo_changed(&self, signal: Id) {
        let readers: SmallVec<[Id; 3]> = signal
            .signal()
            .map(|signal| signal.subscriber_ids().into_iter().collect())
            .unwrap_or_default();
        self.signal_written(&readers);
        if !self.batching.get() && self.flushing.get() == 0 {
            self.run_pending_effects();
        }
    }

    pub(crate) fn run_pending_effects(&self) {
        struct Flushing<'a>(&'a Cell<usize>);
        impl Drop for Flushing<'_> {
            fn drop(&mut self) {
                self.0.set(self.0.get() - 1);
            }
        }
        self.flushing.set(self.flushing.get() + 1);
        let _flushing = Flushing(&self.flushing);

        loop {
            let mut pending_effects = self.pending_effects.take();
            if pending_effects.is_empty() {
                break;
            }
            pending_effects.sort_by_key(|id| {
                let priority = self
                    .get_effect(*id)
                    .map(|effect| effect.priority())
                    .unwrap_or(EffectPriority::Normal);
                (Reverse(priority), *id)
            });
            for effect_id in pending_effects {
                self.pending_effects_set.borrow_mut().remove(&effect_id);
                if let Some(memo) = self.memo(effect_id) {
                    memo.update();
                } else if let Some(effect) = self.get_effect(effect_id) {
                    run_effect(effect);
                }
            }
        }
    }

    /// Drain any queued work from the sync runtime and run pending UI effects.
    pub fn drain_pending_work() {
        Runtime::assert_ui_thread();
        let pending_effects = SYNC_RUNTIME.take_pending_effects();
        let pending_disposals = SYNC_RUNTIME.take_pending_disposals();
        RUNTIME.with(|runtime| {
            runtime.signal_written(&pending_effects);
            for id in pending_disposals {
                id.dispose();
            }
            runtime.run_pending_effects();
        });
    }

    /// Returns true if there is queued work for this runtime or the sync runtime.
    pub fn has_pending_work() -> bool {
        RUNTIME.with(|runtime| !runtime.pending_effects.borrow().is_empty())
            || SYNC_RUNTIME.has_pending_effects()
            || SYNC_RUNTIME.has_pending_disposals()
    }

    /// Set a waker that will be called when a sync signal is updated off the UI thread.
    /// The waker should nudge the UI event loop (e.g., by sending a proxy event).
    pub fn set_sync_effect_waker(waker: impl Fn() + Send + Sync + 'static) {
        SYNC_RUNTIME.set_waker(waker);
    }

    pub fn get_current_effect() -> Option<Rc<dyn EffectTrait>> {
        RUNTIME.with(|rt| rt.current_effect.borrow().clone())
    }

    pub fn set_current_effect(effect: Option<Rc<dyn EffectTrait>>) {
        RUNTIME.with(|rt| *rt.current_effect.borrow_mut() = effect);
    }

    pub fn with_effect<T>(effect: Option<Rc<dyn EffectTrait>>, f: impl FnOnce() -> T) -> T {
        struct EffectRestoreGuard(Option<Rc<dyn EffectTrait>>);

        impl Drop for EffectRestoreGuard {
            fn drop(&mut self) {
                Runtime::set_current_effect(self.0.clone());
            }
        }

        let saved_effect = Runtime::get_current_effect();
        let _restore = EffectRestoreGuard(saved_effect);
        Runtime::set_current_effect(effect);
        f()
    }
}
