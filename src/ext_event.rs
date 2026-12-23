use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
    sync::Arc,
    thread::{self, ThreadId},
};

use floem_reactive::{Emitter, ReadSignal, RwSignal, Scope, SignalUpdate, SignalWith, WriteSignal};
use parking_lot::{Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::{
    Application,
    app::UserEvent,
    window::current::{in_this_window, outside_windows},
};

#[cfg(feature = "crossbeam")]
use crossbeam::channel::Receiver;
#[cfg(not(feature = "crossbeam"))]
use std::sync::mpsc::Receiver;

/// # SAFETY
///
/// **DO NOT USE THIS** trigger except for when using with `create_ext_action` or when you guarantee that
/// the signal is never used from a different thread than it was created on.
#[derive(Debug)]
pub struct ExtSendTrigger {
    /// What [`Self::track`] subscribes to. It holds whether a delivery is queued and has not
    /// started: notifying again until it starts adds none, as writes to a signal inside one batch
    /// rerun its readers once.
    signal: RwSignal<Cell<bool>>,
    delivered: Emitter<()>,
    thread: ThreadId,
}

impl Copy for ExtSendTrigger {}

impl Clone for ExtSendTrigger {
    fn clone(&self) -> Self {
        *self
    }
}

impl ExtSendTrigger {
    pub fn notify(&self) {
        self.signal.update(|_| {});
        let queued = self
            .signal
            .try_with_untracked(|queued| queued.is_none_or(|queued| queued.replace(true)));
        if !queued {
            self.delivered.emit(());
        }
    }

    /// Calls `handler` as a delivery each time this trigger is notified, until the current scope
    /// is disposed. Its reads subscribe nothing. It runs in the last window floem handled, as no
    /// window's code sent what it delivers.
    pub(crate) fn on_delivery(&self, handler: impl Fn() + 'static) {
        outside_windows(|| self.delivered.on(move |()| handler()));
    }

    pub fn track(&self) {
        self.signal.with(|_| {});
    }

    #[allow(clippy::new_without_default)]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new() -> Self {
        create_trigger()
    }
}

#[cfg_attr(debug_assertions, track_caller)]
pub fn create_trigger() -> ExtSendTrigger {
    // During this thread's exit the registration may be gone; a trigger made then is dropped
    // when fired, as its thread can no longer run it.
    let _ = QUEUE_REGISTRATION.try_with(|_| ());
    let delivered = Emitter::new();
    let signal = RwSignal::new(Cell::new(false));
    delivered.on(move |()| signal.with_untracked(|queued| queued.set(false)));
    ExtSendTrigger {
        signal,
        delivered,
        thread: thread::current().id(),
    }
}

unsafe impl Send for ExtSendTrigger {}
unsafe impl Sync for ExtSendTrigger {}

pub(crate) static EXT_EVENT_HANDLER: ExtEventHandler = ExtEventHandler::new();

/// The ext trigger queues of the threads that made triggers, each removed when its thread exits.
pub(crate) struct ExtEventHandler {
    queues: Mutex<Option<HashMap<ThreadId, VecDeque<ExtSendTrigger>>>>,
}

impl Default for ExtEventHandler {
    fn default() -> Self {
        Self::new()
    }
}

/// Removes its thread's queue when the thread exits, dropping the triggers still in it.
struct QueueRegistration(ThreadId);

impl Drop for QueueRegistration {
    fn drop(&mut self) {
        if let Some(queues) = EXT_EVENT_HANDLER.queues.lock().as_mut() {
            queues.remove(&self.0);
        }
    }
}

thread_local! {
    static QUEUE_REGISTRATION: QueueRegistration = {
        let thread = thread::current().id();
        EXT_EVENT_HANDLER
            .queues
            .lock()
            .get_or_insert_with(HashMap::new)
            .entry(thread)
            .or_default();
        QueueRegistration(thread)
    };
}

impl ExtEventHandler {
    pub const fn new() -> Self {
        Self {
            queues: Mutex::new(None),
        }
    }

    /// Queues `trigger` for the thread that made it, or drops it if that thread has exited.
    pub fn add_trigger(&self, trigger: ExtSendTrigger) {
        {
            // Run this in a short block to prevent any deadlock if running the trigger effects
            // causes another trigger to be registered
            let mut queues = EXT_EVENT_HANDLER.queues.lock();
            match queues.as_mut().and_then(|q| q.get_mut(&trigger.thread)) {
                Some(queue) => queue.push_back(trigger),
                None => return,
            }
        }
        crate::settle::wake();
        Application::send_proxy_event_to(trigger.thread, UserEvent::Idle);
    }

    /// Takes the triggers queued for `thread`.
    fn take(&self, thread: ThreadId) -> VecDeque<ExtSendTrigger> {
        self.queues
            .lock()
            .as_mut()
            .and_then(|queues| queues.get_mut(&thread))
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// The number of triggers queued for `thread`.
    fn queued(&self, thread: ThreadId) -> usize {
        self.queues
            .lock()
            .as_ref()
            .and_then(|queues| queues.get(&thread))
            .map_or(0, VecDeque::len)
    }
}

pub fn register_ext_trigger(trigger: ExtSendTrigger) {
    EXT_EVENT_HANDLER.add_trigger(trigger);
}

/// Runs the triggers made on this thread queued so far, as the app does when it is idle. A
/// trigger registered while they run waits for the next call. Another thread's triggers stay in
/// its queue: a trigger's signal lives in its maker thread's runtime.
pub(crate) fn run_ext_triggers() {
    for trigger in EXT_EVENT_HANDLER.take(thread::current().id()) {
        trigger.notify();
    }
}

/// Whether a trigger made on this thread is queued.
pub(crate) fn ext_triggers_queued_here() -> bool {
    EXT_EVENT_HANDLER.queued(thread::current().id()) > 0
}

#[cfg_attr(debug_assertions, track_caller)]
pub fn create_ext_action<T: Send + 'static>(
    cx: Scope,
    action: impl FnOnce(T) + 'static,
) -> impl FnOnce(T) {
    let action = in_this_window(action);
    let cx = cx.create_child();
    let trigger = cx.enter(|| ExtSendTrigger::new());
    let data = Arc::new(Mutex::new(None));

    {
        let data = data.clone();
        let action = Cell::new(Some(action));
        cx.enter(move || {
            trigger.on_delivery(move || {
                let Some(event) = data.lock().take() else {
                    return;
                };
                if let Some(action) = action.take() {
                    action(event);
                }
                cx.dispose();
            });
        });
    }

    move |event| {
        *data.lock() = Some(event);
        EXT_EVENT_HANDLER.add_trigger(trigger);
    }
}

// Deprecated functions removed due to type incompatibility with new API
// Use StreamSignal::on_executor_with_default or ChannelSignal::on_executor_with_default instead

/// Writes each value received on `rx` to `writer`, each in its own delivery, in arrival order,
/// after the signal's readers have run for the one before.
#[cfg_attr(debug_assertions, track_caller)]
pub fn update_signal_from_channel<T: Send + 'static>(
    writer: WriteSignal<Option<T>>,
    rx: Receiver<T>,
) {
    let cx = Scope::new();
    let trigger = cx.enter(|| ExtSendTrigger::new());

    let data = Arc::new(Mutex::new(VecDeque::new()));

    {
        let data = data.clone();
        cx.enter(|| {
            trigger.on_delivery(move || {
                let next = {
                    let mut data = data.lock();
                    let next = data.pop_front();
                    if !data.is_empty() {
                        EXT_EVENT_HANDLER.add_trigger(trigger);
                    }
                    next
                };
                match next {
                    Some(Some(value)) => writer.set(Some(value)),
                    Some(None) => cx.dispose(),
                    None => {}
                }
            });
        });
    }

    std::thread::spawn(move || {
        while let Ok(event) = rx.recv() {
            data.lock().push_back(Some(event));
            EXT_EVENT_HANDLER.add_trigger(trigger);
        }
        data.lock().push_back(None);
        EXT_EVENT_HANDLER.add_trigger(trigger);
    });
}

#[derive(Clone)]
pub struct ArcRwSignal<T> {
    inner: Arc<ArcRwSignalInner<T>>,
}

struct ArcRwSignalInner<T> {
    // The actual data, protected by a RwLock for thread safety
    data: RwLock<T>,
    // Trigger for notifying the reactive system of changes
    trigger: ExtSendTrigger,
    // Main-thread signal for reactive integration (created lazily)
    main_signal: parking_lot::Mutex<Option<RwSignal<()>>>,
    owner: Owner,
}

/// Disposes what the signal has in the runtime when the last clone drops it, on any thread.
struct Owner(Scope);

impl Drop for Owner {
    fn drop(&mut self) {
        self.0.dispose();
    }
}

impl<T> ArcRwSignal<T> {
    /// Create a new ArcRwSignal with the given initial value
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(value: T) -> Self {
        let owner = Scope::new();
        Self {
            inner: Arc::new(ArcRwSignalInner {
                data: RwLock::new(value),
                trigger: owner.enter(|| ExtSendTrigger::new()),
                main_signal: parking_lot::Mutex::new(None),
                owner: Owner(owner),
            }),
        }
    }

    /// Get a read guard to the data (like `Arc<RwLock<T>>::read()`)
    /// This does NOT subscribe to reactive effects.
    pub fn read(&self) -> RwLockReadGuard<'_, T> {
        self.inner.data.read()
    }

    /// Get a write guard to the data (like `Arc<RwLock<T>>::write()`)
    /// This will notify reactive effects when the guard is dropped.
    pub fn write(&self) -> ArcRwSignalWriteGuard<'_, T> {
        let guard = self.inner.data.write();
        ArcRwSignalWriteGuard {
            guard,
            trigger: self.inner.trigger,
        }
    }

    /// Try to get a read guard without blocking
    pub fn try_read(&self) -> Option<RwLockReadGuard<'_, T>> {
        self.inner.data.try_read()
    }

    /// Try to get a write guard without blocking
    pub fn try_write(&self) -> Option<ArcRwSignalWriteGuard<'_, T>> {
        self.inner
            .data
            .try_write()
            .map(|guard| ArcRwSignalWriteGuard {
                guard,
                trigger: self.inner.trigger,
            })
    }
}

impl<T: Clone> ArcRwSignal<T> {
    /// Get a clone of the current value and subscribe to changes in reactive contexts
    pub fn get(&self) -> T {
        self.track();
        self.inner.data.read().clone()
    }

    /// Get a clone of the current value without subscribing to changes
    pub fn get_untracked(&self) -> T {
        self.inner.data.read().clone()
    }

    /// Set the value, notifying all reactive subscribers
    pub fn set(&self, value: T) {
        *self.inner.data.write() = value;
        self.notify();
    }

    /// Update the value using a closure, notifying all reactive subscribers
    pub fn update<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let result = f(&mut *self.inner.data.write());
        self.notify();
        result
    }

    /// Apply a closure to the current value, subscribing to changes in reactive contexts
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        self.track();
        f(&*self.inner.data.read())
    }

    /// Apply a closure to the current value without subscribing to changes
    pub fn with_untracked<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        f(&*self.inner.data.read())
    }
}

impl<T> ArcRwSignal<T> {
    /// Subscribe to changes in reactive contexts (like signal.track())
    pub fn track(&self) {
        self.ensure_main_signal();
        self.inner.trigger.track();
    }

    /// Manually notify reactive subscribers of changes
    pub fn notify(&self) {
        EXT_EVENT_HANDLER.add_trigger(self.inner.trigger);
    }

    /// Ensure the main-thread signal exists for reactive integration
    fn ensure_main_signal(&self) {
        let mut main_signal = self.inner.main_signal.lock();
        if main_signal.is_none() {
            *main_signal = Some(self.inner.owner.0.create_rw_signal(()));
        }
    }

    /// Get a regular ReadSignal that updates when this ArcRwSignal changes.
    /// The returned signal's value is always `()` - it's just for tracking changes.
    pub fn to_read_signal(&self) -> ReadSignal<()> {
        self.ensure_main_signal();
        let main_signal = self.inner.main_signal.lock();
        main_signal.as_ref().unwrap().read_only()
    }

    /// Get a regular WriteSignal that can trigger updates.
    /// Writing to this signal will notify subscribers but won't change the actual data.
    pub fn to_write_signal(&self) -> WriteSignal<()> {
        self.ensure_main_signal();
        let main_signal = self.inner.main_signal.lock();
        main_signal.as_ref().unwrap().write_only()
    }
}

/// A write guard that notifies reactive subscribers when dropped
pub struct ArcRwSignalWriteGuard<'a, T> {
    guard: RwLockWriteGuard<'a, T>,
    trigger: ExtSendTrigger,
}

impl<T> Drop for ArcRwSignalWriteGuard<'_, T> {
    fn drop(&mut self) {
        EXT_EVENT_HANDLER.add_trigger(self.trigger);
    }
}

impl<T> std::ops::Deref for ArcRwSignalWriteGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}

impl<T> std::ops::DerefMut for ArcRwSignalWriteGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.guard
    }
}

// Make ArcRwSignal thread-safe
unsafe impl<T: Send> Send for ArcRwSignal<T> {}
unsafe impl<T: Send + Sync> Sync for ArcRwSignal<T> {}

/// Convenience function to create an ArcRwSignal
#[cfg_attr(debug_assertions, track_caller)]
pub fn create_arc_rw_signal<T>(value: T) -> ArcRwSignal<T> {
    ArcRwSignal::new(value)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::{cell::Cell, rc::Rc};

    use floem_reactive::{Effect, Scope};

    use super::{ArcRwSignal, EXT_EVENT_HANDLER, create_ext_action};
    use crate::{
        view::ViewId,
        window::current::{current_root, set_or_unset},
    };

    fn current_view() -> Option<ViewId> {
        current_root()
    }

    fn set_current(view: Option<ViewId>) {
        set_or_unset(view);
    }

    /// The number of queued ext actions made on this thread. See [`deliver_ext_events`].
    pub(crate) fn queued_ext_events() -> usize {
        queued_for(std::thread::current().id())
    }

    /// The number of queued triggers made on `thread`.
    fn queued_for(thread: std::thread::ThreadId) -> usize {
        EXT_EVENT_HANDLER.queued(thread)
    }

    /// Runs the queued ext actions made on this thread, as the app does when it is idle.
    pub(crate) fn deliver_ext_events() {
        super::run_ext_triggers();
    }

    #[test]
    fn a_shared_signal_outlives_the_scope_it_was_made_in() {
        let scope = Scope::new();
        let shared = scope.enter(|| ArcRwSignal::new(1));
        scope.dispose();
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let (read, s) = (shared.clone(), seen.clone());
        Effect::new(move |_| s.borrow_mut().push(read.get()));
        shared.set(2);
        deliver_ext_events();
        assert_eq!(*seen.borrow(), [1, 2]);
    }

    #[test]
    fn an_ext_action_made_with_no_current_view_runs_once_with_none_current() {
        let other = ViewId::new_root();
        set_current(None);
        let runs = Rc::new(Cell::new(0));
        let current_in_action = Rc::new(Cell::new(None));
        let send = {
            let runs = runs.clone();
            let current_in_action = current_in_action.clone();
            create_ext_action(Scope::new(), move |value: u32| {
                runs.set(runs.get() + value);
                current_in_action.set(Some(current_view()));
            })
        };

        set_current(Some(other));
        send(1);
        deliver_ext_events();
        deliver_ext_events();

        assert_eq!(runs.get(), 1, "the action runs once");
        assert_eq!(
            current_in_action.get(),
            Some(None),
            "the action runs with no current view, though another was current when it fired"
        );
        assert_eq!(current_view(), Some(other), "the previous view is restored");
    }

    #[test]
    fn an_ext_action_runs_with_its_makers_root_current_and_restores_the_previous_one() {
        let maker = ViewId::new_root();
        let other = ViewId::new_root();
        set_current(Some(maker));
        let current_in_action = Rc::new(Cell::new(None));
        let send = {
            let current_in_action = current_in_action.clone();
            create_ext_action(Scope::new(), move |()| {
                current_in_action.set(current_view());
            })
        };

        set_current(Some(other));
        send(());
        deliver_ext_events();

        assert_eq!(
            current_in_action.get(),
            Some(maker),
            "the action runs with the maker's root current"
        );
        assert_eq!(current_view(), Some(other), "the previous view is restored");
    }

    #[test]
    fn an_ext_actions_writes_rerun_an_effect_once_with_both() {
        use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};
        use std::cell::RefCell;

        set_current(None);
        let (a, b) = (RwSignal::new(0), RwSignal::new(0));
        let log = Rc::new(RefCell::new(Vec::new()));
        Effect::new({
            let log = log.clone();
            move |_| log.borrow_mut().push((a.get(), b.get()))
        });
        let send = create_ext_action(Scope::new(), move |()| {
            a.set(1);
            b.set(1);
        });
        send(());
        deliver_ext_events();
        assert_eq!(*log.borrow(), [(0, 0), (1, 1)]);
    }

    #[test]
    fn an_exited_threads_triggers_are_dropped_and_this_threads_still_run() {
        use super::{create_trigger, register_ext_trigger};

        set_current(None);
        let runs = Rc::new(Cell::new(0));
        let send = {
            let runs = runs.clone();
            create_ext_action(Scope::new(), move |()| runs.set(runs.get() + 1))
        };
        send(());
        let worker = std::thread::spawn(|| {
            let trigger = create_trigger();
            register_ext_trigger(trigger);
            (trigger, std::thread::current().id())
        });
        let (trigger, worker_id) = worker.join().unwrap();
        let queued_after_exit = queued_for(worker_id);
        register_ext_trigger(trigger);
        let queued_after_a_late_fire = queued_for(worker_id);
        assert_eq!(
            (queued_after_exit, queued_after_a_late_fire),
            (0, 0),
            "the exited thread's triggers left queued"
        );
        assert_eq!(queued_ext_events(), 1, "this thread's own trigger");
        deliver_ext_events();
        assert_eq!(runs.get(), 1, "this thread's action runs");
    }

    #[test]
    fn delivering_runs_only_the_ext_actions_made_on_the_calling_thread() {
        let (made_tx, made_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let maker_thread = std::thread::spawn(move || {
            let maker = ViewId::new_root();
            set_current(Some(maker));
            let runs = Rc::new(Cell::new(0));
            let maker_current = Rc::new(Cell::new(false));
            let send = {
                let runs = runs.clone();
                let maker_current = maker_current.clone();
                create_ext_action(Scope::new(), move |()| {
                    runs.set(runs.get() + 1);
                    maker_current.set(current_view() == Some(maker));
                })
            };
            send(());
            made_tx.send(()).unwrap();
            go_rx.recv().unwrap();
            deliver_ext_events();
            deliver_ext_events();
            (runs.get(), maker_current.get())
        });
        made_rx.recv().unwrap();
        deliver_ext_events();
        go_tx.send(()).unwrap();
        let (runs, maker_current) = maker_thread.join().unwrap();
        assert_eq!(runs, 1, "the action runs once, on the thread that made it");
        assert!(maker_current, "with its maker's root current");
    }

    #[test]
    fn delivering_an_ext_action_that_writes_nothing_runs_no_effect() {
        use floem_reactive::Runtime;

        set_current(None);
        let runs = Rc::new(Cell::new(0));
        let send = {
            let runs = runs.clone();
            create_ext_action(Scope::new(), move |()| runs.set(runs.get() + 1))
        };
        send(());
        Runtime::take_effect_runs();
        deliver_ext_events();
        assert_eq!(runs.get(), 1);
        assert_eq!(
            Runtime::take_effect_runs(),
            0,
            "effect runs during the delivery"
        );
    }

    #[test]
    fn results_from_other_threads_are_delivered_in_order_each_ones_effects_first() {
        use super::{ArcRwSignal, update_signal_from_channel};
        use floem_reactive::{Effect, RwSignal, SignalGet, SignalTrack, SignalUpdate};
        use std::cell::RefCell;

        set_current(None);
        let log = Rc::new(RefCell::new(Vec::new()));
        let logged = |name: &'static str| {
            let log = log.clone();
            move || log.borrow_mut().push(name)
        };

        let action_written = RwSignal::new(0);
        let channel_written = RwSignal::new(None);
        let shared = ArcRwSignal::new(0);
        {
            let log = logged("action's effect");
            Effect::new(move |first| {
                action_written.track();
                if first.is_some() {
                    log();
                }
            });
        }
        {
            let log = logged("channel's effect");
            Effect::new(move |first| {
                channel_written.track();
                if first.is_some() {
                    log();
                }
            });
        }
        {
            let log = logged("shared signal's effect");
            let shared = shared.clone();
            Effect::new(move |first| {
                shared.track();
                if first.is_some() {
                    log();
                }
            });
        }
        let send = {
            let log = logged("action");
            create_ext_action(Scope::new(), move |()| {
                log();
                action_written.set(1);
            })
        };
        let (tx, rx) = std::sync::mpsc::sync_channel(0);
        update_signal_from_channel(channel_written.write_only(), rx);

        std::thread::spawn(move || send(())).join().unwrap();
        tx.send(1).unwrap();
        let start = std::time::Instant::now();
        while queued_ext_events() < 2 {
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
            std::thread::yield_now();
        }
        std::thread::spawn(move || shared.set(1)).join().unwrap();
        assert_eq!(queued_ext_events(), 3);

        deliver_ext_events();
        assert_eq!(
            *log.borrow(),
            [
                "action",
                "action's effect",
                "channel's effect",
                "shared signal's effect"
            ]
        );
        assert_eq!(channel_written.get_untracked(), Some(1));
    }

    #[test]
    fn a_trigger_whose_queued_delivery_reached_no_handler_delivers_its_next_notify() {
        use super::ExtSendTrigger;
        use floem_reactive::Effect;

        let trigger = ExtSendTrigger::new();
        let counter = |calls: &Rc<Cell<u32>>| {
            let calls = calls.clone();
            move || calls.set(calls.get() + 1)
        };
        let (first_calls, second_calls) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let first = Scope::new();
        first.enter(|| trigger.on_delivery(counter(&first_calls)));
        Effect::batch(|| {
            trigger.notify();
            first.dispose();
        });
        Scope::new().enter(|| trigger.on_delivery(counter(&second_calls)));
        trigger.notify();
        assert_eq!((first_calls.get(), second_calls.get()), (0, 1));
    }
}
