use std::{
    any::{Any, TypeId},
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::{Rc, Weak},
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

use rustc_hash::{FxHashMap, FxHashSet};

use smallvec::SmallVec;

use crate::{
    effect::{EffectTrait, run_effect},
    id::Id,
    memo::{MemoNode, Staleness},
    place::{self, Place},
    signal::SignalState,
    sync_runtime::SYNC_RUNTIME,
};

/// Type alias for context storage within a scope.
pub(crate) type ScopeContexts = FxHashMap<TypeId, Box<dyn Any>>;

thread_local! {
pub static RUNTIME: Runtime = Runtime::new();
static UI_THREAD: Cell<bool> = const { Cell::new(false) };
}

#[cfg(debug_assertions)]
static UI_THREAD_SET_LOCATION: std::sync::OnceLock<&'static std::panic::Location<'static>> =
    std::sync::OnceLock::new();
static ENFORCE_UI_THREAD: AtomicBool = AtomicBool::new(false);

/// How many times one effect may run in one flush; past it, the flush skips the effect.
const MAX_RUNS_PER_FLUSH: u32 = 100;

/// An emitted value queued for its handlers.
pub(crate) struct Delivery {
    pub(crate) deliver: Box<dyn FnOnce()>,
    /// Where the emitter was created.
    #[cfg(debug_assertions)]
    pub(crate) emitter: &'static std::panic::Location<'static>,
}

/// An effect, updater, signal tracker or memo, and where it runs.
pub(crate) struct Observer {
    pub(crate) effect: Rc<dyn EffectTrait>,
    /// Where it was made, or for one made outside any window where the last write that reached it
    /// was made.
    place: Cell<Place>,
    made_outside: bool,
}

/// The internal reactive Runtime which stores all the reactive system states in a
/// thread local.
pub struct Runtime {
    pub(crate) current_effect: RefCell<Option<Rc<dyn EffectTrait>>>,
    pub(crate) current_scope: RefCell<Id>,
    pub(crate) children: RefCell<FxHashMap<Id, BTreeSet<Id>>>,
    pub(crate) parents: RefCell<FxHashMap<Id, Id>>,
    pub(crate) signals: RefCell<FxHashMap<Id, SignalState>>,
    pub(crate) effects: RefCell<FxHashMap<Id, Observer>>,
    /// Whether any observer was made outside any window.
    made_outside: Cell<bool>,
    pub(crate) scope_contexts: RefCell<FxHashMap<Id, ScopeContexts>>,
    /// How many runs, batches and flushes are in progress. A write while any is queues its
    /// effects; the outermost runs the queue when it ends.
    pub(crate) busy: Cell<usize>,
    /// Runs of each effect in the flush in progress.
    flush_runs: RefCell<FxHashMap<Id, u32>>,
    pub(crate) pending_effects: RefCell<SmallVec<[Id; 10]>>,
    pub(crate) pending_effects_set: RefCell<FxHashSet<Id>>,
    /// The queued effects, updaters and signal trackers that only a memo they read may have
    /// moved. One queued and not here is dirty.
    checks: RefCell<FxHashSet<Id>>,
    /// The observer whose memo sources are being brought up to date, and whether a memo it
    /// reads has changed.
    checking: Cell<Option<(Id, bool)>>,
    /// For each queued effect not yet in a round, the latest write that queued it.
    queued_by: RefCell<FxHashMap<Id, u64>>,
    /// The last write's number. A batch's writes share the number it took when it began.
    last_write: Cell<u64>,
    /// The number of the outermost batch in progress.
    batch_write: Cell<Option<u64>>,
    /// Each trigger's `on_unobserved` callback, by its signal.
    pub(crate) unobserved_callbacks: RefCell<FxHashMap<Id, Rc<dyn Fn()>>>,
    /// Signals with a callback that lost their last subscriber, to check once the runtime is
    /// idle, in the order they lost it.
    unobserved: RefCell<Vec<Id>>,
    unobserved_set: RefCell<FxHashSet<Id>>,
    /// How many disposals are in progress.
    pub(crate) disposing: Cell<u32>,
    delivering: Cell<bool>,
    /// How many effect, memo and tracker runs are in progress.
    runs: Cell<usize>,
    /// Effect, memo and tracker runs since [`Self::take_effect_runs`] last read them.
    effect_runs: Cell<u64>,
    pub(crate) memos: RefCell<FxHashMap<Id, Weak<dyn MemoNode>>>,
    /// A memo's value signal, to the memo.
    pub(crate) memo_of_signal: RefCell<FxHashMap<Id, Id>>,
    /// Emitted values queued for delivery, by the id each takes in the queue.
    deliveries: RefCell<FxHashMap<Id, Delivery>>,
    #[cfg(debug_assertions)]
    pub(crate) effect_writes: crate::effect_writes::EffectWrites,
    #[cfg(debug_assertions)]
    pub(crate) memo_counts: crate::memo_counts::MemoCounts,
    #[cfg(debug_assertions)]
    pub(crate) run_traces: crate::run_traces::RunTraces,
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
            made_outside: Cell::new(false),
            scope_contexts: Default::default(),
            busy: Cell::new(0),
            flush_runs: Default::default(),
            pending_effects: RefCell::new(SmallVec::new()),
            pending_effects_set: RefCell::new(FxHashSet::default()),
            checks: Default::default(),
            checking: Cell::new(None),
            queued_by: Default::default(),
            last_write: Cell::new(0),
            batch_write: Cell::new(None),
            unobserved_callbacks: Default::default(),
            unobserved: Default::default(),
            unobserved_set: Default::default(),
            disposing: Cell::new(0),
            delivering: Cell::new(false),
            runs: Cell::new(0),
            effect_runs: Cell::new(0),
            memos: Default::default(),
            memo_of_signal: Default::default(),
            deliveries: Default::default(),
            #[cfg(debug_assertions)]
            effect_writes: crate::effect_writes::EffectWrites::new(),
            #[cfg(debug_assertions)]
            memo_counts: crate::memo_counts::MemoCounts::new(),
            #[cfg(debug_assertions)]
            run_traces: crate::run_traces::RunTraces::new(),
        }
    }

    /// Registers this thread as a UI thread, one that runs an app, and turns on the check that
    /// only UI threads use the unsync runtime. Call it on each app's thread during
    /// initialization; several threads may each run an app.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn init_on_ui_thread() {
        UI_THREAD.with(|ui| ui.set(true));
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

        if UI_THREAD.with(Cell::get) {
            return;
        }
        let current = thread::current().id();
        #[cfg(debug_assertions)]
        {
            let caller = std::panic::Location::caller();
            let set_info = UI_THREAD_SET_LOCATION
                .get()
                .map(|loc| format!(" (first set at {}:{})", loc.file(), loc.line()))
                .unwrap_or_default();
            panic!(
                "Unsync runtime access from non-UI thread{}\n  current thread: {:?}\n  caller: {}:{}",
                set_info,
                current,
                caller.file(),
                caller.line(),
            );
        }
        #[cfg(not(debug_assertions))]
        panic!("Unsync runtime access from non-UI thread {current:?}");
    }

    pub fn is_ui_thread() -> bool {
        if !ENFORCE_UI_THREAD.load(Ordering::Relaxed) {
            true
        } else {
            UI_THREAD.with(Cell::get)
        }
    }

    pub(crate) fn register_effect(&self, effect: &Rc<dyn EffectTrait>) {
        let place = place::place();
        let made_outside = !matches!(place, Place::In(_));
        if made_outside {
            self.made_outside.set(true);
        }
        let observer = Observer {
            effect: effect.clone(),
            place: Cell::new(place),
            made_outside,
        };
        self.effects.borrow_mut().insert(effect.id(), observer);
    }

    pub(crate) fn remove_effect(&self, id: Id) {
        self.effects.borrow_mut().remove(&id);
    }

    pub(crate) fn get_effect(&self, id: Id) -> Option<Rc<dyn EffectTrait>> {
        let effects = self.effects.borrow();
        effects.get(&id).map(|observer| observer.effect.clone())
    }

    /// Runs `f`, a run of observer `id`, in the window it was made in. One made outside any window
    /// runs in the window whose code last wrote what it reads, or if none did in the last window
    /// the host handled.
    pub(crate) fn run_in_place<T>(&self, id: Id, f: impl FnOnce() -> T) -> T {
        let place = self.effects.borrow().get(&id).map(|o| o.place.get());
        let place = match place {
            Some(place @ Place::In(_)) => place,
            _ => place::last_place(),
        };
        place::run_at(place, f)
    }

    /// Notes that code running now wrote what `id` reads.
    fn reached_by_write(&self, id: Id) {
        if self.made_outside.get()
            && let Some(observer) = self.effects.borrow().get(&id)
            && observer.made_outside
        {
            observer.place.set(place::place());
        }
    }

    /// Queues `effect_id` for `write`, and says whether it was not queued yet. Queued again
    /// before its round, it takes the later write's place; queued again in its round, before
    /// its turn, it keeps its place.
    pub(crate) fn add_pending_effect(&self, effect_id: Id, write: u64) -> bool {
        let mut set = self.pending_effects_set.borrow_mut();
        if set.insert(effect_id) {
            self.pending_effects.borrow_mut().push(effect_id);
            self.queued_by.borrow_mut().insert(effect_id, write);
            true
        } else {
            if let Some(queued) = self.queued_by.borrow_mut().get_mut(&effect_id) {
                *queued = write;
            }
            false
        }
    }

    /// The number of a write made now: the batch's, inside one.
    fn write_number(&self) -> u64 {
        self.batch_write.get().unwrap_or_else(|| {
            self.last_write.set(self.last_write.get() + 1);
            self.last_write.get()
        })
    }

    /// Queues `deliver` in the effect queue with a write number of its own, so effects queued by
    /// earlier writes run before it and those queued by later ones, in a batch too, after it.
    pub(crate) fn queue_delivery(&self, deliver: Delivery) {
        let id = Id::next();
        let write = self.last_write.get() + 1;
        self.last_write.set(write + 1);
        if self.batch_write.get().is_some() {
            self.batch_write.set(Some(write + 1));
        }
        self.deliveries.borrow_mut().insert(id, deliver);
        self.add_pending_effect(id, write);
    }

    pub(crate) fn memo(&self, id: Id) -> Option<Rc<dyn MemoNode>> {
        self.memos.borrow().get(&id).and_then(Weak::upgrade)
    }

    /// The memo whose value `signal` holds.
    pub(crate) fn memo_of_signal(&self, signal: Id) -> Option<Rc<dyn MemoNode>> {
        let memo = self.memo_of_signal.borrow().get(&signal).copied()?;
        self.memo(memo)
    }

    /// Raises `id` to `staleness`, and everything downstream of it, if it is a memo, to check.
    /// Each effect, updater or signal tracker reached is queued: at `write`, or, with none, if
    /// it is not queued yet, at a write number taken once, when first needed.
    fn mark(
        &self,
        id: Id,
        staleness: Staleness,
        write: Option<u64>,
        lazy: &mut Option<u64>,
        seen: &mut FxHashSet<Id>,
    ) {
        if write.is_some() {
            self.reached_by_write(id);
        }
        if let Some(memo) = self.memo(id) {
            let was_clean = memo.mark(staleness);
            // A memo already stale has its downstream marked; only a write requeues it.
            if (was_clean || write.is_some()) && seen.insert(id) {
                for reader in memo.readers() {
                    self.mark(reader, Staleness::Check, write, lazy, seen);
                }
            }
            return;
        }
        // A dirty mark on the observer being walked makes it run now. A check on it comes from
        // a write during the walk to a source already brought up to date, so it is queued to be
        // checked again.
        if let Some((checking, _)) = self.checking.get()
            && checking == id
            && staleness == Staleness::Dirty
        {
            self.checking.set(Some((id, true)));
            return;
        }
        let dirty = staleness == Staleness::Dirty;
        if dirty {
            let mut checks = self.checks.borrow_mut();
            if !checks.is_empty() {
                checks.remove(&id);
            }
        }
        let queued_now = match write {
            Some(write) => self.add_pending_effect(id, write),
            None if !self.pending_effects_set.borrow().contains(&id) => {
                let write = *lazy.get_or_insert_with(|| self.write_number());
                self.add_pending_effect(id, write)
            }
            None => false,
        };
        if queued_now && !dirty && self.effects.borrow().contains_key(&id) {
            self.checks.borrow_mut().insert(id);
        }
    }

    /// Forgets the mark of observer `id`, disposed.
    pub(crate) fn forget_observer(&self, id: Id) {
        self.checks.borrow_mut().remove(&id);
    }

    /// Whether `observer`, queued, has to run: it is dirty, or it is check and bringing its memo
    /// sources up to date, in creation order, changes one. Clears its mark.
    fn needs_run(&self, observer: &Rc<dyn EffectTrait>) -> bool {
        struct Checking<'a>(&'a Runtime, Option<(Id, bool)>);
        impl Drop for Checking<'_> {
            fn drop(&mut self) {
                self.0.checking.set(self.1);
            }
        }
        let id = observer.id();
        {
            let mut checks = self.checks.borrow_mut();
            if checks.is_empty() || !checks.remove(&id) {
                return true;
            }
        }
        let _checking = Checking(self, self.checking.replace(Some((id, false))));
        let changed = || matches!(self.checking.get(), Some((_, true)));
        // `EffectTrait` gives its sources only by taking them, so they are put back.
        let mut sources: Vec<Id> = observer.clear_observers().into_iter().collect();
        sources.sort();
        for source in &sources {
            observer.add_observer(*source);
        }
        for source in sources {
            if let Some(memo) = self.memo_of_signal(source) {
                memo.update();
            }
            if changed() {
                break;
            }
        }
        changed()
    }

    /// Removes the children links of `root`'s subtree and returns its ids, `root` among them
    /// when `with_root`.
    pub(crate) fn take_subtree(&self, root: Id, with_root: bool) -> Vec<Id> {
        let mut subtree = Vec::new();
        if with_root {
            subtree.push(root);
        }
        let mut pending = vec![root];
        let mut children = self.children.borrow_mut();
        while let Some(id) = pending.pop() {
            if let Some(ids) = children.remove(&id) {
                subtree.extend(ids.iter().copied());
                pending.extend(ids);
            }
        }
        subtree
    }

    /// Marks the readers of a signal that was written dirty and everything downstream of them
    /// check, queueing each observer reached at the write's number.
    pub(crate) fn signal_written(&self, readers: &[Id]) {
        let write = self.write_number();
        let mut seen = FxHashSet::default();
        for id in readers {
            self.mark(*id, Staleness::Dirty, Some(write), &mut None, &mut seen);
        }
    }

    /// Marks the readers of a memo whose value changed dirty. Its observers were queued by the
    /// write that made it stale; one that is not is queued now.
    pub(crate) fn memo_changed(&self, signal: Id) {
        let readers: SmallVec<[Id; 3]> = signal
            .signal()
            .map(|signal| signal.subscriber_ids().into_iter().collect())
            .unwrap_or_default();
        let mut lazy = None;
        let mut seen = FxHashSet::default();
        for id in readers {
            self.mark(id, Staleness::Dirty, None, &mut lazy, &mut seen);
        }
    }

    /// Runs `f` as a run, batch or flush: writes inside it queue the effects they reach, and
    /// the queue runs when the outermost of these ends, before it returns. A panic that unwinds
    /// out of `f` runs nothing; what is queued runs at the next flush.
    pub(crate) fn hold<T>(f: impl FnOnce() -> T) -> T {
        struct Unwinding;
        impl Drop for Unwinding {
            fn drop(&mut self) {
                let _ = RUNTIME.try_with(|runtime| runtime.busy.set(runtime.busy.get() - 1));
            }
        }
        RUNTIME.with(|runtime| runtime.busy.set(runtime.busy.get() + 1));
        let unwinding = Unwinding;
        let result = f();
        std::mem::forget(unwinding);
        RUNTIME.with(|runtime| {
            runtime.busy.set(runtime.busy.get() - 1);
            if runtime.busy.get() == 0 {
                runtime.run_pending_effects();
                runtime.deliver_unobserved();
            }
        });
        result
    }

    /// Records that `signal` lost its last subscriber, if it has an `on_unobserved` callback.
    pub(crate) fn lost_last_subscriber(&self, signal: Id) {
        if self.unobserved_callbacks.borrow().contains_key(&signal)
            && self.unobserved_set.borrow_mut().insert(signal)
        {
            self.unobserved.borrow_mut().push(signal);
        }
    }

    /// Runs the `on_unobserved` callbacks of the signals that lost their last subscriber and
    /// are still untracked, once no run, batch, flush or disposal is in progress. A callback's
    /// own writes flush as they happen; the losses they cause are delivered in the same loop.
    pub(crate) fn deliver_unobserved(&self) {
        if self.busy.get() > 0 || self.disposing.get() > 0 || self.delivering.get() {
            return;
        }
        struct Delivering<'a>(&'a Runtime);
        impl Drop for Delivering<'_> {
            fn drop(&mut self) {
                self.0.delivering.set(false);
            }
        }
        self.delivering.set(true);
        let _delivering = Delivering(self);
        loop {
            let lost = std::mem::take(&mut *self.unobserved.borrow_mut());
            if lost.is_empty() {
                break;
            }
            for signal in lost {
                self.unobserved_set.borrow_mut().remove(&signal);
                let untracked = signal
                    .signal()
                    .is_some_and(|s| s.subscribers.lock().is_empty());
                if !untracked {
                    continue;
                }
                let callback = self.unobserved_callbacks.borrow().get(&signal).cloned();
                if let Some(callback) = callback {
                    callback();
                }
            }
        }
    }

    /// Runs `f` as a batch: its writes count as one, and the queue runs when it ends, as
    /// [`Self::hold`] runs it.
    pub(crate) fn batch<T>(f: impl FnOnce() -> T) -> T {
        struct Outer(Option<u64>);
        impl Drop for Outer {
            fn drop(&mut self) {
                if self.0.is_none() {
                    let _ = RUNTIME.try_with(|runtime| runtime.batch_write.set(None));
                }
            }
        }
        let outer = RUNTIME.with(|runtime| {
            let outer = runtime.batch_write.get();
            if outer.is_none() {
                let write = runtime.write_number();
                runtime.batch_write.set(Some(write));
            }
            outer
        });
        Self::hold(move || {
            let _outer = Outer(outer);
            f()
        })
    }

    /// Inside a batch and outside any run, runs the queue; elsewhere does nothing.
    pub(crate) fn flush() {
        RUNTIME.with(|runtime| {
            if runtime.runs.get() == 0 && runtime.batch_write.get().is_some() {
                runtime.run_pending_effects();
                runtime.flush_runs.borrow_mut().clear();
            }
        });
    }

    /// Runs the queue in rounds until it is empty. Each round runs what was queued before it,
    /// by priority, then by the write that queued it, then creation order.
    pub(crate) fn run_pending_effects(&self) {
        /// Puts a round's effects not yet run back at the front of the queue if a run panics.
        struct Round<'a> {
            runtime: &'a Runtime,
            rest: std::vec::IntoIter<(Id, u64)>,
        }
        impl Drop for Round<'_> {
            fn drop(&mut self) {
                let rest: SmallVec<[(Id, u64); 10]> = self.rest.by_ref().collect();
                if !rest.is_empty() {
                    self.runtime
                        .queued_by
                        .borrow_mut()
                        .extend(rest.iter().copied());
                    let mut pending = self.runtime.pending_effects.borrow_mut();
                    pending.insert_many(0, rest.into_iter().map(|(id, _)| id));
                }
            }
        }
        struct Flushing<'a>(&'a Runtime);
        impl Drop for Flushing<'_> {
            fn drop(&mut self) {
                self.0.busy.set(self.0.busy.get() - 1);
                if self.0.busy.get() == 0 {
                    self.0.flush_runs.borrow_mut().clear();
                }
            }
        }
        self.busy.set(self.busy.get() + 1);
        let _flushing = Flushing(self);

        loop {
            let pending_effects = self.pending_effects.take();
            if pending_effects.is_empty() {
                break;
            }
            let mut queued: Vec<(Id, u64)> = {
                let mut queued_by = self.queued_by.borrow_mut();
                pending_effects
                    .into_iter()
                    .map(|id| (id, queued_by.remove(&id).unwrap_or(0)))
                    .collect()
            };
            queued.sort_unstable_by_key(|&(id, write)| (write, id));
            let mut round = Round {
                runtime: self,
                rest: queued.into_iter(),
            };
            for (effect_id, _) in round.rest.by_ref() {
                self.pending_effects_set.borrow_mut().remove(&effect_id);
                if let Some(effect) = self.get_effect(effect_id) {
                    if self.needs_run(&effect) && self.count_run(effect_id) {
                        self.run_in_place(effect_id, || run_effect(effect));
                    }
                } else if self.count_run(effect_id) {
                    let delivery = self.deliveries.borrow_mut().remove(&effect_id);
                    if let Some(deliver) = delivery {
                        self.deliver(deliver);
                    }
                }
            }
        }
    }

    /// Runs a delivery untracked and counted as a run, so its handlers' writes and emits queue
    /// and a flush inside it does nothing.
    fn deliver(&self, deliver: Delivery) {
        struct Delivering<'a>(&'a Runtime);
        impl Drop for Delivering<'_> {
            fn drop(&mut self) {
                self.0.runs.set(self.0.runs.get() - 1);
            }
        }
        self.runs.set(self.runs.get() + 1);
        let _delivering = Delivering(self);
        #[cfg(debug_assertions)]
        self.run_traces.delivered(deliver.emitter);
        Self::with_effect(None, deliver.deliver);
    }

    /// Counts a run of `id` in this flush. False, and a report the first time, once it has run
    /// [`MAX_RUNS_PER_FLUSH`] times.
    fn count_run(&self, id: Id) -> bool {
        let mut runs = self.flush_runs.borrow_mut();
        let count = runs.entry(id).or_default();
        if *count < MAX_RUNS_PER_FLUSH {
            *count += 1;
            return true;
        }
        if *count == MAX_RUNS_PER_FLUSH {
            *count += 1;
            crate::diagnostics::raise(|| crate::diagnostics::Diagnostic {
                kind: crate::diagnostics::DiagnosticKind::RunLimit,
                message: format!(
                    "an effect ran {MAX_RUNS_PER_FLUSH} times in one flush; it is skipped until \
                     the next flush"
                ),
                #[cfg(debug_assertions)]
                sites: vec![id.created_at()],
                #[cfg(not(debug_assertions))]
                sites: Vec::new(),
            });
            #[cfg(debug_assertions)]
            tracing::error!(
                effect = %id.created_at(),
                "an effect ran {} times in one flush; it is skipped until the next flush",
                MAX_RUNS_PER_FLUSH
            );
            #[cfg(not(debug_assertions))]
            tracing::error!(
                "an effect ran {} times in one flush; it is skipped until the next flush",
                MAX_RUNS_PER_FLUSH
            );
        }
        false
    }

    /// Drain any queued work from the sync runtime and run pending UI effects.
    pub fn drain_pending_work() {
        Runtime::assert_ui_thread();
        let (pending_effects, pending_disposals) =
            SYNC_RUNTIME.take_pending(thread::current().id());
        RUNTIME.with(|runtime| {
            runtime.signal_written(&pending_effects);
            for disposal in pending_disposals {
                if let Some(reader_of) = disposal.reader_of {
                    crate::diagnostics::disposing_reader_of(
                        reader_of.signal,
                        reader_of.binds_scope,
                        disposal.id,
                    );
                }
                disposal.id.dispose_here();
            }
            if runtime.busy.get() == 0 {
                runtime.run_pending_effects();
                runtime.deliver_unobserved();
            }
        });
    }

    /// Returns true if there is queued work for this thread's runtime, including sync work
    /// queued for this thread.
    pub fn has_pending_work() -> bool {
        RUNTIME.with(|runtime| !runtime.pending_effects.borrow().is_empty())
            || SYNC_RUNTIME.has_pending(thread::current().id())
    }

    /// Sets this thread's waker, called from any thread when sync work is queued for this
    /// thread: an effect of this thread reads a sync signal written elsewhere. The waker should
    /// nudge this thread's event loop (e.g., by sending a proxy event). It is dropped when the
    /// thread ends.
    pub fn set_sync_effect_waker(waker: impl Fn() + Send + Sync + 'static) {
        SYNC_RUNTIME.set_waker(thread::current().id(), waker);
    }

    /// Runs `f` as `effect`'s run: held as [`Self::hold`] holds, with `effect` current.
    pub(crate) fn run<T>(effect: Rc<dyn EffectTrait>, f: impl FnOnce() -> T) -> T {
        let id = effect.id();
        Self::run_held(Some(id), effect, f)
    }

    /// [`Self::run`] for a memo, whose writes are not counted as an effect's.
    pub(crate) fn run_memo<T>(memo: Rc<dyn EffectTrait>, f: impl FnOnce() -> T) -> T {
        Self::run_held(None, memo, f)
    }

    /// The run is marked as `counted` until `f` returns, before the queue the hold ends with runs.
    fn run_held<T>(counted: Option<Id>, effect: Rc<dyn EffectTrait>, f: impl FnOnce() -> T) -> T {
        RUNTIME.with(|runtime| {
            runtime.effect_runs.set(runtime.effect_runs.get() + 1);
            #[cfg(debug_assertions)]
            runtime.run_traces.ran(effect.id());
        });
        Self::hold(|| {
            let _running = crate::effect_writes::running(counted);
            Self::with_effect(Some(effect), f)
        })
    }

    /// Whether this thread's runtime can still be used. It cannot while the thread ends, which
    /// drops what its signals hold.
    #[doc(hidden)]
    pub fn is_alive() -> bool {
        RUNTIME.try_with(|_| ()).is_ok()
    }

    /// How many effect, memo and signal tracker runs this thread has made since the previous
    /// call, counting first runs. Each call starts the next count at zero.
    #[doc(hidden)]
    pub fn take_effect_runs() -> u64 {
        RUNTIME.with(|runtime| runtime.effect_runs.replace(0))
    }

    #[doc(hidden)]
    pub fn get_current_effect() -> Option<Rc<dyn EffectTrait>> {
        RUNTIME.with(|rt| rt.current_effect.borrow().clone())
    }

    #[doc(hidden)]
    pub fn set_current_effect(effect: Option<Rc<dyn EffectTrait>>) {
        RUNTIME.with(|rt| *rt.current_effect.borrow_mut() = effect);
    }

    #[doc(hidden)]
    pub fn with_effect<T>(effect: Option<Rc<dyn EffectTrait>>, f: impl FnOnce() -> T) -> T {
        struct EffectRestoreGuard(Option<Rc<dyn EffectTrait>>);

        impl Drop for EffectRestoreGuard {
            fn drop(&mut self) {
                Runtime::set_current_effect(self.0.clone());
            }
        }

        struct RunGuard;

        impl Drop for RunGuard {
            fn drop(&mut self) {
                let _ = RUNTIME.try_with(|runtime| runtime.runs.set(runtime.runs.get() - 1));
            }
        }

        let _run = effect.is_some().then(|| {
            RUNTIME.with(|runtime| runtime.runs.set(runtime.runs.get() + 1));
            RunGuard
        });
        let saved_effect = Runtime::get_current_effect();
        let _restore = EffectRestoreGuard(saved_effect);
        Runtime::set_current_effect(effect);
        f()
    }
}
