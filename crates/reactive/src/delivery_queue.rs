use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet, VecDeque},
    fmt, mem,
    sync::Arc,
    thread::{self, ThreadId},
};

use parking_lot::Mutex;

use crate::{
    Emitter, RwSignal, Scope, SignalUpdate, SignalWith, id::Id, place, scope::CurrentScope,
};

type Wake = Arc<dyn Fn() + Send + Sync>;

/// The threads that made a trigger or run a host, each removed when it exits.
static THREADS: Mutex<Option<HashMap<ThreadId, Deliveries>>> = Mutex::new(None);

#[derive(Default)]
struct Deliveries {
    queue: VecDeque<ExtSendTrigger>,
    /// The hosts running, with the token of each. The last is woken.
    hosts: Vec<(u64, Wake)>,
    /// Whether the last host has ended and no trigger has been made since, so nothing will run
    /// what is queued.
    ended: bool,
}

/// Forgets its thread when the thread exits, dropping what is still queued.
struct ForgetOnExit(ThreadId);

impl Drop for ForgetOnExit {
    fn drop(&mut self) {
        let forgotten = THREADS.lock().as_mut().and_then(|t| t.remove(&self.0));
        drop(forgotten);
    }
}

thread_local! {
    static FORGET_ON_EXIT: ForgetOnExit = {
        let thread = thread::current().id();
        THREADS.lock().get_or_insert_default().entry(thread).or_default();
        ForgetOnExit(thread)
    };
    /// The scopes of the handlers this thread's triggers have, each of a scope of its own.
    static HANDLERS: RefCell<HashSet<Id>> = RefCell::default();
}

/// Calls `f` with this thread's deliveries, or gives `None` while the thread exits.
fn here<R>(f: impl FnOnce(&mut Deliveries) -> R) -> Option<R> {
    let thread = FORGET_ON_EXIT.try_with(|forget| forget.0).ok()?;
    THREADS.lock().as_mut()?.get_mut(&thread).map(f)
}

/// Says that this thread's event loop runs what is queued for the thread, from now until the
/// returned [`Host`] is dropped.
///
/// `wake` is called on any thread when something is queued. It should make the event loop call
/// [`run`] soon. It is called at once if something was queued before.
///
/// For whoever runs an event loop. floem calls it for an app.
pub fn host(wake: impl Fn() + Send + Sync + 'static) -> Host {
    thread_local!(static NEXT: Cell<u64> = const { Cell::new(0) });
    let token = NEXT.replace(NEXT.get() + 1);
    let wake: Wake = Arc::new(wake);
    let waiting = here(|deliveries| {
        deliveries.hosts.push((token, wake.clone()));
        deliveries.ended = false;
        !deliveries.queue.is_empty()
    });
    if waiting == Some(true) {
        wake();
    }
    Host {
        token,
        _here: std::marker::PhantomData,
    }
}

/// A thread's event loop, as [`host`] was told of it.
///
/// Dropping a thread's last one ends its deliveries: the handlers of the senders and triggers made
/// there are dropped, and so is a value sent to a sender later.
pub struct Host {
    token: u64,
    _here: std::marker::PhantomData<*const ()>,
}

impl fmt::Debug for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Host").finish_non_exhaustive()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let last = here(|deliveries| {
            deliveries.hosts.retain(|(token, _)| *token != self.token);
            deliveries.ended = deliveries.hosts.is_empty();
            deliveries.ended.then(|| mem::take(&mut deliveries.queue))
        });
        if last.flatten().is_none() {
            return;
        }
        let handlers = HANDLERS.try_with(RefCell::take).unwrap_or_default();
        for scope in handlers {
            scope.dispose();
        }
    }
}

/// Runs what was queued for this thread so far, each as a delivery of its own. What is queued
/// while it runs waits for the next call.
///
/// For whoever runs the thread's event loop. floem calls it in an app.
pub fn run() {
    for trigger in here(|deliveries| mem::take(&mut deliveries.queue)).unwrap_or_default() {
        trigger.notify();
    }
}

/// How many deliveries are queued for this thread, which [`run`] would run.
pub fn waiting() -> usize {
    waiting_for(thread::current().id())
}

fn waiting_for(thread: ThreadId) -> usize {
    THREADS
        .lock()
        .as_ref()
        .and_then(|threads| threads.get(&thread))
        .map_or(0, |deliveries| deliveries.queue.len())
}

/// Tells code of the thread that made it that a value has come for it.
///
/// It is how an executor of an app's own, for a channel, stream, future or resource, hands over
/// what it gets. The executor is called on the UI thread with the signals to write and a trigger.
/// It gives [`on_delivery`](Self::on_delivery) a handler that takes a value from where its thread
/// stored it and writes it. Its thread stores each value and then calls
/// [`register_ext_trigger`], after which the handler runs once on the UI thread. Registering
/// again before the handler has started adds no call, so a handler that takes one value and
/// finds more registers the trigger itself.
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

// SAFETY: its signal and emitter are ids. The runtime of another thread holds nothing under
// them, so no other thread reaches what they stand for.
unsafe impl Send for ExtSendTrigger {}
unsafe impl Sync for ExtSendTrigger {}

impl ExtSendTrigger {
    /// A trigger for this thread, owned by the current scope.
    #[allow(clippy::new_without_default)]
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new() -> Self {
        // While the thread exits there is nothing to queue on, and what is sent is dropped.
        here(|deliveries| deliveries.ended = false);
        let delivered = Emitter::new();
        let signal = RwSignal::new(Cell::new(false));
        delivered.on(move |()| signal.with_untracked(|queued| queued.set(false)));
        ExtSendTrigger {
            signal,
            delivered,
            thread: thread::current().id(),
        }
    }

    /// Runs the handlers and reruns what tracks the trigger, on the thread that made it. Other
    /// threads call [`register_ext_trigger`].
    pub fn notify(&self) {
        self.signal.update(|_| {});
        let queued = self
            .signal
            .try_with_untracked(|queued| queued.is_none_or(|queued| queued.replace(true)));
        if !queued {
            self.delivered.emit(());
        }
    }

    /// Calls `handler` as a delivery of its own each time the trigger is notified, until the
    /// current scope is disposed or the thread's last [`Host`] ends. Its reads subscribe nothing.
    /// It belongs to no window, as no window's code sent what it delivers.
    pub fn on_delivery(&self, handler: impl Fn() + 'static) {
        /// Takes the handler off the thread's list when it goes.
        struct Listed(Id);

        impl Drop for Listed {
            fn drop(&mut self) {
                let _ = HANDLERS.try_with(|handlers| handlers.borrow_mut().remove(&self.0));
            }
        }

        let scope = Scope::current().create_child();
        let _ = HANDLERS.try_with(|handlers| handlers.borrow_mut().insert(scope.0));
        let listed = Listed(scope.0);
        let deliver = move |_: &()| {
            let _listed = &listed;
            handler();
        };
        let _current = CurrentScope::set(scope.0);
        place::run_at(place::Place::Outside, || self.delivered.on(deliver));
    }

    /// Reruns the effect running now each time the trigger is notified. On a thread that did not
    /// make the trigger it does nothing.
    pub fn track(&self) {
        if thread::current().id() == self.thread {
            self.signal.with(|_| {});
        }
    }
}

/// Queues `trigger` for the thread that made it, whose event loop then notifies it. It can be
/// called from any thread. Nothing happens if that thread or its last app has ended.
pub fn register_ext_trigger(trigger: ExtSendTrigger) {
    let wake = {
        let mut threads = THREADS.lock();
        let Some(deliveries) = threads.as_mut().and_then(|t| t.get_mut(&trigger.thread)) else {
            return;
        };
        if deliveries.ended {
            return;
        }
        deliveries.queue.push_back(trigger);
        deliveries.hosts.last().map(|(_, wake)| wake.clone())
    };
    if let Some(wake) = wake {
        wake();
    }
}

/// See [`Scope::create_sender`].
#[cfg_attr(debug_assertions, track_caller)]
pub(crate) fn create_sender<T: Send + 'static>(
    scope: Scope,
    handler: impl FnOnce(T) + 'static,
) -> impl FnOnce(T) + Send + 'static {
    /// Queues the delivery when it goes, with the value sent or without one.
    struct Sent<T>(Arc<Mutex<Option<T>>>, ExtSendTrigger);

    impl<T> Drop for Sent<T> {
        fn drop(&mut self) {
            register_ext_trigger(self.1);
        }
    }

    let place = place::place();
    let scope = scope.create_child();
    let trigger = {
        let _current = CurrentScope::set(scope.0);
        ExtSendTrigger::new()
    };
    let sent = Sent(Arc::default(), trigger);
    let handler = Cell::new(Some(handler));
    let taken = sent.0.clone();
    scope.enter(|| {
        trigger.on_delivery(move || {
            let value = taken.lock().take();
            if let (Some(value), Some(handler)) = (value, handler.take()) {
                place::run_at(place, || handler(value));
            }
            scope.dispose();
        });
    });
    move |value| *sent.0.lock() = Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exited_threads_triggers_are_dropped_and_this_threads_still_wait() {
        register_ext_trigger(ExtSendTrigger::new());
        let worker = thread::spawn(|| {
            let trigger = ExtSendTrigger::new();
            register_ext_trigger(trigger);
            (trigger, waiting(), thread::current().id())
        });
        let (trigger, queued, worker) = worker.join().unwrap();
        assert_eq!((queued, waiting_for(worker)), (1, 0));
        register_ext_trigger(trigger);
        assert_eq!((waiting_for(worker), waiting()), (0, 1));
    }

    #[test]
    fn a_sender_leaves_its_threads_list_once_its_value_has_come_or_it_is_dropped() {
        let listed = || HANDLERS.with_borrow(HashSet::len);
        let scope = Scope::new();
        let [first, second, unsent] = [(); 3].map(|()| create_sender(scope, |()| {}));
        assert_eq!(listed(), 3);
        first(());
        run();
        assert_eq!(listed(), 2);
        drop(unsent);
        run();
        assert_eq!(listed(), 1);
        scope.dispose();
        assert_eq!(listed(), 0);
        drop(second);
    }
}
