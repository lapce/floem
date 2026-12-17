use std::{
    any::Any,
    sync::{Arc, LazyLock, RwLock, RwLockReadGuard, RwLockWriteGuard},
    thread::ThreadId,
};

use parking_lot::Mutex;
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use crate::id::Id;

pub(crate) static SYNC_RUNTIME: LazyLock<SyncRuntime> = LazyLock::new(SyncRuntime::new);

/// Sync-only signal representation for the global runtime.
#[allow(dead_code)]
#[derive(Clone)]
pub(crate) struct SyncSignal {
    pub(crate) id: Id,
    pub(crate) value: Arc<dyn Any + Send + Sync>,
    pub(crate) subscribers: Arc<Mutex<FxHashSet<Id>>>,
}

impl From<SyncSignal> for crate::signal::SignalState {
    fn from(sync: SyncSignal) -> Self {
        crate::signal::SignalState {
            id: sync.id,
            value: crate::signal::SignalValue::Sync(sync.value),
            subscribers: sync.subscribers,
            #[cfg(debug_assertions)]
            binds_scope: false,
        }
    }
}

/// Global runtime for sync signals (shared across threads).
#[allow(dead_code)]
pub(crate) struct SyncRuntime {
    signals: RwLock<FxHashMap<Id, SyncSignal>>,
    /// The thread each effect reading a sync signal runs on, and the UI thread each sync signal
    /// made on one is scoped to: a sync write or disposal elsewhere is queued for that thread.
    owners: Mutex<FxHashMap<Id, ThreadId>>,
    /// Work queued per owning thread; `None` holds work for ids with no owner, which any UI
    /// thread takes.
    queues: Mutex<FxHashMap<Option<ThreadId>, Queue>>,
    wakers: Mutex<FxHashMap<ThreadId, Waker>>,
}

type Waker = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct Queue {
    effects: Vec<Id>,
    disposals: Vec<Id>,
}

thread_local! {
    static FORGET_ON_EXIT: ForgetOnExit = const { ForgetOnExit };
}

/// Drops the sync runtime's entries for a thread when the thread ends.
struct ForgetOnExit;

impl Drop for ForgetOnExit {
    fn drop(&mut self) {
        SYNC_RUNTIME.forget_thread(std::thread::current().id());
    }
}

impl SyncRuntime {
    #[allow(dead_code)]
    pub(crate) fn new() -> Self {
        Self {
            signals: RwLock::new(FxHashMap::default()),
            owners: Mutex::new(FxHashMap::default()),
            queues: Mutex::new(FxHashMap::default()),
            wakers: Mutex::new(FxHashMap::default()),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn get_signal(&self, id: &Id) -> Option<SyncSignal> {
        self.signals.read().ok()?.get(id).cloned()
    }

    #[allow(dead_code)]
    pub(crate) fn insert_signal(&self, id: Id, signal: SyncSignal) {
        if let Ok(mut signals) = self.signals.write() {
            signals.insert(id, signal);
        }
    }

    #[allow(dead_code)]
    pub(crate) fn remove_signal(&self, id: &Id) -> Option<SyncSignal> {
        let signal = self.signals.write().ok()?.remove(id);
        if signal.is_some() {
            self.owners.lock().remove(id);
        }
        signal
    }

    #[allow(dead_code)]
    pub(crate) fn read_guard(&self) -> Option<RwLockReadGuard<'_, FxHashMap<Id, SyncSignal>>> {
        self.signals.read().ok()
    }

    #[allow(dead_code)]
    pub(crate) fn write_guard(&self) -> Option<RwLockWriteGuard<'_, FxHashMap<Id, SyncSignal>>> {
        self.signals.write().ok()
    }

    /// Records that `id` belongs to this thread.
    pub(crate) fn set_owner(&self, id: Id) {
        FORGET_ON_EXIT.with(|_| {});
        self.owners.lock().insert(id, std::thread::current().id());
    }

    pub(crate) fn owner(&self, id: Id) -> Option<ThreadId> {
        self.owners.lock().get(&id).copied()
    }

    pub(crate) fn remove_owner(&self, id: Id) {
        self.owners.lock().remove(&id);
    }

    pub(crate) fn enqueue_effects(&self, ids: impl IntoIterator<Item = Id>) {
        self.enqueue(ids, |queue| &mut queue.effects);
    }

    pub(crate) fn enqueue_disposals(&self, ids: impl IntoIterator<Item = Id>) {
        self.enqueue(ids, |queue| &mut queue.disposals);
    }

    /// Queues each id for its owner and wakes the owners: every UI thread for an id with none.
    fn enqueue(&self, ids: impl IntoIterator<Item = Id>, list: fn(&mut Queue) -> &mut Vec<Id>) {
        let mut woken: SmallVec<[Option<ThreadId>; 2]> = SmallVec::new();
        {
            let owners = self.owners.lock();
            let mut queues = self.queues.lock();
            for id in ids {
                let owner = owners.get(&id).copied();
                list(queues.entry(owner).or_default()).push(id);
                if !woken.contains(&owner) {
                    woken.push(owner);
                }
            }
        }
        let wakers: SmallVec<[Waker; 2]> = {
            let wakers = self.wakers.lock();
            if woken.contains(&None) {
                wakers.values().cloned().collect()
            } else {
                woken
                    .iter()
                    .flatten()
                    .filter_map(|thread| wakers.get(thread).cloned())
                    .collect()
            }
        };
        for waker in wakers {
            waker();
        }
    }

    /// Takes the effects and disposals queued for `thread`, and those with no owner.
    pub(crate) fn take_pending(&self, thread: ThreadId) -> (Vec<Id>, Vec<Id>) {
        let mut queues = self.queues.lock();
        let mut effects = Vec::new();
        let mut disposals = Vec::new();
        for key in [None, Some(thread)] {
            if let Some(queue) = queues.remove(&key) {
                effects.extend(queue.effects);
                disposals.extend(queue.disposals);
            }
        }
        (effects, disposals)
    }

    pub(crate) fn has_pending(&self, thread: ThreadId) -> bool {
        let queues = self.queues.lock();
        [None, Some(thread)].iter().any(|key| {
            queues
                .get(key)
                .is_some_and(|queue| !queue.effects.is_empty() || !queue.disposals.is_empty())
        })
    }

    pub(crate) fn set_waker(&self, thread: ThreadId, waker: impl Fn() + Send + Sync + 'static) {
        FORGET_ON_EXIT.with(|_| {});
        self.wakers.lock().insert(thread, Arc::new(waker));
    }

    fn forget_thread(&self, thread: ThreadId) {
        self.wakers.lock().remove(&thread);
        self.queues.lock().remove(&Some(thread));
        self.owners.lock().retain(|_, owner| *owner != thread);
    }
}
