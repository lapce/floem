use std::{any::Any, cell::RefCell, collections::HashSet, marker::PhantomData, mem, rc::Rc};

use crate::{
    id::Id,
    runtime::{RUNTIME, Runtime},
    scope::Scope,
};

#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Default)]
pub enum EffectPriority {
    #[default]
    Normal,
    High,
}

pub trait EffectTrait: Any {
    fn id(&self) -> Id;
    fn run(&self) -> bool;
    fn add_observer(&self, id: Id);
    fn clear_observers(&self) -> HashSet<Id>;
    fn priority(&self) -> EffectPriority {
        EffectPriority::Normal
    }
    fn as_any(&self) -> &dyn Any;
}

/// Handle for a running effect. Prefer `Effect::new` over `create_effect`.
///
/// An effect is for side effects: building views, I/O, logging. State derived from other state
/// is a [`Memo`](crate::Memo), and a sequence of values every handler must see is an
/// [`Emitter`](crate::Emitter).
///
/// When an effect runs: a write of a signal it read marks it, and so does a write that may
/// change a memo it read. Marked effects, updaters and signal trackers run in the order of the
/// write that last marked them, then of their creation, once the outermost batch or run ends.
/// One marked only through memos first brings the memos it read up to date, in the order they
/// were created, and runs only if one of them changed value; one whose signal was written runs.
///
/// A write inside an effect is allowed. It is queued, and the effects it reaches run after this
/// one. In debug builds, with `FLOEM_EFFECT_WRITES_DIR` naming a directory, such writes are
/// counted by call site; see [`effect_write_counts`](crate::effect_write_counts).
pub struct Effect<T, F>
where
    T: 'static,
    F: Fn(Option<T>) -> T,
{
    id: Id,
    f: F,
    value: RefCell<Option<T>>,
    observers: RefCell<HashSet<Id>>,
    ts: PhantomData<()>,
}

impl<T, F> Drop for Effect<T, F>
where
    T: 'static,
    F: Fn(Option<T>) -> T,
{
    fn drop(&mut self) {
        if RUNTIME
            .try_with(|runtime| runtime.remove_effect(self.id))
            .is_ok()
        {
            self.id.dispose();
        }
    }
}

/// Create an Effect that runs the given function whenever the subscribed Signals in that
/// function are updated.
///
/// The given function will be run immediately once and will track all signals that are
/// subscribed in that run. On each subsequent run the list is cleared and then
/// reconstructed based on the Signals that are subscribed during that run.
#[deprecated(
    since = "0.2.0",
    note = "Use Effect::new instead; this will be removed in a future release"
)]
#[cfg_attr(debug_assertions, track_caller)]
pub fn create_effect<T>(f: impl Fn(Option<T>) -> T + 'static)
where
    T: Any + 'static,
{
    Effect::new(f);
}

impl<T, F> Effect<T, F>
where
    T: Any + 'static,
    F: Fn(Option<T>) -> T + 'static,
{
    #[allow(clippy::new_ret_no_self)]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(f: F) {
        Runtime::assert_ui_thread();
        Self::with_id(Id::next(), f);
    }

    /// [`Effect::new`], named in diagnostics by `site` rather than by where this is called.
    #[doc(hidden)]
    #[allow(clippy::new_ret_no_self)]
    pub fn new_at(site: &'static std::panic::Location<'static>, f: F) {
        Runtime::assert_ui_thread();
        Self::with_id(Id::next_at(site), f);
    }

    fn with_id(id: Id, f: F) {
        let effect: Rc<dyn EffectTrait> = Rc::new(Self {
            id,
            f,
            value: RefCell::new(None),
            observers: RefCell::new(HashSet::default()),
            ts: PhantomData,
        });
        id.set_scope();
        RUNTIME.with(|runtime| {
            runtime.register_effect(&effect);
            #[cfg(debug_assertions)]
            runtime
                .run_traces
                .observer(id, crate::run_traces::ObserverKind::Effect);
        });

        run_initial_effect(effect);
    }
}

/// Internal updater effect handle. Prefer the associated constructors over the free functions.
pub struct UpdaterEffect<T, I, C, U> {
    id: Id,
    compute: C,
    on_change: U,
    value: RefCell<Option<T>>,
    observers: RefCell<HashSet<Id>>,
    _phantom: PhantomData<I>,
}

impl<T, I, C, U> Drop for UpdaterEffect<T, I, C, U> {
    fn drop(&mut self) {
        if RUNTIME
            .try_with(|runtime| runtime.remove_effect(self.id))
            .is_ok()
        {
            self.id.dispose();
        }
    }
}

/// Create an effect updater that runs `on_change` when any signals that subscribe during the
/// run of `compute` are updated. `compute` is immediately run only once, and its value is returned
/// from the call to `create_updater`.
impl UpdaterEffect<(), (), (), ()> {
    /// Create an effect updater that runs `on_change` when any signals that subscribe during the
    /// run of `compute` are updated. `compute` is immediately run only once, and its value is returned
    /// from the call to `create_updater`.
    #[allow(clippy::new_ret_no_self)]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<R>(compute: impl Fn() -> R + 'static, on_change: impl Fn(R) + 'static) -> R
    where
        R: 'static,
    {
        UpdaterEffect::new_stateful(move |_| (compute(), ()), move |r, _| on_change(r))
    }

    /// [`UpdaterEffect::new`], named in diagnostics by `site` rather than by where this is called.
    #[doc(hidden)]
    #[allow(clippy::new_ret_no_self)]
    pub fn new_at<R>(
        site: &'static std::panic::Location<'static>,
        compute: impl Fn() -> R + 'static,
        on_change: impl Fn(R) + 'static,
    ) -> R
    where
        R: 'static,
    {
        Runtime::assert_ui_thread();
        UpdaterEffect::stateful_with_id(
            Id::next_at(site),
            move |_| (compute(), ()),
            move |r, _| on_change(r),
        )
    }

    /// Create an effect updater that runs `on_change` when any signals within `compute` subscribe to
    /// changes. `compute` is immediately run and its return value is returned.
    #[allow(clippy::new_ret_no_self)]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_stateful<T, R>(
        compute: impl Fn(Option<T>) -> (R, T) + 'static,
        on_change: impl Fn(R, T) -> T + 'static,
    ) -> R
    where
        T: Any + 'static,
        R: 'static,
    {
        Runtime::assert_ui_thread();
        UpdaterEffect::stateful_with_id(Id::next(), compute, on_change)
    }

    fn stateful_with_id<T, R>(
        id: Id,
        compute: impl Fn(Option<T>) -> (R, T) + 'static,
        on_change: impl Fn(R, T) -> T + 'static,
    ) -> R
    where
        T: Any + 'static,
        R: 'static,
    {
        let effect = Rc::new(UpdaterEffect {
            id,
            compute,
            on_change,
            value: RefCell::new(None),
            observers: RefCell::new(HashSet::default()),
            _phantom: PhantomData,
        });
        id.set_scope();
        let effect_dyn: Rc<dyn EffectTrait> = effect.clone();
        RUNTIME.with(|runtime| {
            runtime.register_effect(&effect_dyn);
            #[cfg(debug_assertions)]
            runtime
                .run_traces
                .observer(id, crate::run_traces::ObserverKind::Updater);
        });

        run_initial_updater_effect(effect)
    }
}

#[deprecated(
    since = "0.2.0",
    note = "Use UpdaterEffect::new instead; this will be removed in a future release"
)]
#[cfg_attr(debug_assertions, track_caller)]
pub fn create_updater<R>(compute: impl Fn() -> R + 'static, on_change: impl Fn(R) + 'static) -> R
where
    R: 'static,
{
    UpdaterEffect::new(compute, on_change)
}

/// Create an effect updater that runs `on_change` when any signals within `compute` subscribe to
/// changes. `compute` is immediately run and its return value is returned from `create_updater`.
#[deprecated(
    since = "0.2.0",
    note = "Use UpdaterEffect::new_stateful instead; this will be removed in a future release"
)]
#[cfg_attr(debug_assertions, track_caller)]
pub fn create_stateful_updater<T, R>(
    compute: impl Fn(Option<T>) -> (R, T) + 'static,
    on_change: impl Fn(R, T) -> T + 'static,
) -> R
where
    T: Any + 'static,
    R: 'static,
{
    UpdaterEffect::new_stateful(compute, on_change)
}

/// Signals that are wrapped with `untrack` will not subscribe to any effect.
impl Effect<(), fn(Option<()>) -> ()> {
    #[allow(clippy::new_ret_no_self)]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn untrack<T>(f: impl FnOnce() -> T) -> T {
        Runtime::assert_ui_thread();
        Runtime::with_effect(None, f)
    }

    /// Runs `f` with its writes held: the effects they reach run once, when the outermost batch
    /// ends, with every write applied. floem runs each callback it makes into app code, an event
    /// handler, ext action, timer, animation callback, menu action or the app event listener, as
    /// one batch. An effect that reads a signal holding the last value sent sees only the last of
    /// the values written in one batch.
    #[allow(clippy::new_ret_no_self)]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn batch<T>(f: impl FnOnce() -> T) -> T {
        Runtime::batch(f)
    }

    /// Inside a batch, runs the effects its writes have queued so far and delivers its queued
    /// emits, in the queue's order, so code can read their results before the batch ends. Each
    /// flush, and the batch's end, has its own limit of 100 runs per effect. Inside an effect,
    /// memo or tracker run, or an [`Emitter`](crate::Emitter) delivery, it does nothing: the
    /// run's end runs them. An ext action runs inside its effect's run, so there too. Outside
    /// any batch it does nothing, since a write there has already run its effects.
    pub fn flush() {
        Runtime::assert_ui_thread();
        Runtime::flush();
    }
}

#[deprecated(
    since = "0.2.0",
    note = "Use Effect::untrack instead; this will be removed in a future release"
)]
pub fn untrack<T>(f: impl FnOnce() -> T) -> T {
    Effect::untrack(f)
}

#[deprecated(
    since = "0.2.0",
    note = "Use Effect::batch instead; this will be removed in a future release"
)]
pub fn batch<T>(f: impl FnOnce() -> T) -> T {
    Effect::batch(f)
}

pub(crate) fn run_initial_effect(effect: Rc<dyn EffectTrait>) {
    Runtime::assert_ui_thread();
    let effect_id = effect.id();

    let effect_scope = Scope(effect_id, PhantomData);
    Runtime::run(effect.clone(), || effect_scope.enter(|| effect.run()));
}

pub(crate) fn run_effect(effect: Rc<dyn EffectTrait>) {
    Runtime::assert_ui_thread();
    let effect_id = effect.id();
    // Unsubscribe first: disposing a signal disposes the effects still subscribed to it, and
    // the last run may have read a signal it created.
    observer_clean_up(&effect);
    effect_id.dispose_children();

    let effect_scope = Scope(effect_id, PhantomData);
    Runtime::run(effect.clone(), || effect_scope.enter(|| effect.run()));
}

fn run_initial_updater_effect<T, I, C, U>(effect: Rc<UpdaterEffect<T, I, C, U>>) -> I
where
    T: 'static,
    I: 'static,
    C: Fn(Option<T>) -> (I, T) + 'static,
    U: Fn(I, T) -> T + 'static,
{
    Runtime::assert_ui_thread();
    let effect_id = effect.id();

    let effect_scope = Scope(effect_id, PhantomData);
    let (result, new_value) = Runtime::run(effect.clone(), || {
        effect_scope.enter(|| (effect.compute)(None))
    });
    *effect.value.borrow_mut() = Some(new_value);
    result
}

/// Do a observer clean up at the beginning of each effect run. It clears the effect
/// from all the Signals that this effect subscribes to, and clears all the signals
/// that's stored in this effect, so that the next effect run can re-track signals.
pub(crate) fn observer_clean_up(effect: &Rc<dyn EffectTrait>) {
    let effect_id = effect.id();
    let observers = effect.clear_observers();
    for observer in observers {
        if let Some(signal) = observer.signal() {
            let mut subscribers = signal.subscribers.lock();
            if subscribers.remove(&effect_id) && subscribers.is_empty() {
                drop(subscribers);
                RUNTIME.with(|runtime| runtime.lost_last_subscriber(observer));
            }
        }
    }
}

impl<T, F> EffectTrait for Effect<T, F>
where
    T: 'static,
    F: Fn(Option<T>) -> T + 'static,
{
    fn id(&self) -> Id {
        self.id
    }

    fn run(&self) -> bool {
        let curr_value = self.value.borrow_mut().take();

        // run the effect
        let new_value = (self.f)(curr_value);

        *self.value.borrow_mut() = Some(new_value);

        true
    }

    fn add_observer(&self, id: Id) {
        self.observers.borrow_mut().insert(id);
    }

    fn clear_observers(&self) -> HashSet<Id> {
        mem::take(&mut *self.observers.borrow_mut())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl<T, I, C, U> EffectTrait for UpdaterEffect<T, I, C, U>
where
    T: 'static,
    I: 'static,
    C: Fn(Option<T>) -> (I, T) + 'static,
    U: Fn(I, T) -> T + 'static,
{
    fn id(&self) -> Id {
        self.id
    }

    fn run(&self) -> bool {
        let curr_value = self.value.borrow_mut().take();

        // run the effect
        let (i, t) = (self.compute)(curr_value);
        let new_value = (self.on_change)(i, t);

        *self.value.borrow_mut() = Some(new_value);
        true
    }

    fn add_observer(&self, id: Id) {
        self.observers.borrow_mut().insert(id);
    }

    fn clear_observers(&self) -> HashSet<Id> {
        mem::take(&mut *self.observers.borrow_mut())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub struct SignalTracker {
    id: Id,
    on_change: Rc<dyn Fn()>,
}

impl Drop for SignalTracker {
    fn drop(&mut self) {
        self.id.dispose();
    }
}

#[deprecated(
    since = "0.2.0",
    note = "Use SignalTracker::new instead; this will be removed in a future release"
)]
#[cfg_attr(debug_assertions, track_caller)]
pub fn create_tracker(on_change: impl Fn() + 'static) -> SignalTracker {
    SignalTracker::new(on_change)
}

impl SignalTracker {
    /// Creates a [SignalTracker] that subscribes to any changes in signals used within `on_change`.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(on_change: impl Fn() + 'static) -> Self {
        let id = Id::next();

        SignalTracker {
            id,
            on_change: Rc::new(on_change),
        }
    }

    /// Updates the tracking function used for [SignalTracker].
    pub fn track<T: 'static>(&self, f: impl FnOnce() -> T) -> T {
        Runtime::assert_ui_thread();
        // Clear any previous tracking by disposing the old effect
        self.id.dispose();

        let tracking_effect: Rc<dyn EffectTrait> = Rc::new(TrackingEffect {
            id: self.id,
            observers: RefCell::new(HashSet::default()),
            on_change: self.on_change.clone(),
        });

        RUNTIME.with(|runtime| {
            runtime.register_effect(&tracking_effect);
            #[cfg(debug_assertions)]
            runtime
                .run_traces
                .observer(self.id, crate::run_traces::ObserverKind::Tracker);
        });

        let effect_scope = Scope(self.id, PhantomData);
        Runtime::run(tracking_effect, || {
            effect_scope.enter(|| {
                effect_scope.track();
                f()
            })
        })
    }
}

pub(crate) struct TrackingEffect {
    id: Id,
    observers: RefCell<HashSet<Id>>,
    on_change: Rc<dyn Fn()>,
}

impl EffectTrait for TrackingEffect {
    fn id(&self) -> Id {
        self.id
    }

    fn run(&self) -> bool {
        (self.on_change)();
        true
    }

    fn add_observer(&self, id: Id) {
        self.observers.borrow_mut().insert(id);
    }

    fn clear_observers(&self) -> HashSet<Id> {
        mem::take(&mut *self.observers.borrow_mut())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
