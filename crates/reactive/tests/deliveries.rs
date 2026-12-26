//! What another thread hands to a thread's runtime, with a host that floem would be and with none.

use std::{
    cell::{Cell, RefCell},
    panic,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use floem_reactive::{
    ArcRwSignal, Effect, ExtSendTrigger, RwSignal, Scope, SignalGet, SignalUpdate, deliveries,
    register_ext_trigger,
};

fn on_another_thread<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> R {
    thread::spawn(f).join().unwrap()
}

/// Runs what is queued until nothing is.
fn run_all() {
    while deliveries::waiting() > 0 {
        deliveries::run();
    }
}

type Log<T> = Rc<RefCell<Vec<T>>>;

fn sender_to<T: Send + 'static>(scope: Scope, log: &Log<T>) -> impl FnOnce(T) + Send + 'static {
    let log = log.clone();
    scope.create_sender(move |value| log.borrow_mut().push(value))
}

#[test]
fn a_value_sent_from_another_thread_reaches_the_handler_when_the_queue_is_run() {
    let log = Log::default();
    let here = thread::current().id();
    let send = Scope::new().create_sender({
        let log = log.clone();
        move |value| log.borrow_mut().push((value, thread::current().id()))
    });
    on_another_thread(move || send(7));
    assert!(log.borrow().is_empty(), "nothing runs before the queue is");
    assert_eq!(deliveries::waiting(), 1);
    deliveries::run();
    deliveries::run();
    assert_eq!(*log.borrow(), [(7, here)]);
    assert_eq!(deliveries::waiting(), 0);
}

#[test]
fn a_host_is_woken_for_what_is_queued_and_for_what_was_before_it() {
    let log = Log::default();
    let wakes = Arc::new(AtomicUsize::new(0));
    let wake = {
        let wakes = wakes.clone();
        move || {
            wakes.fetch_add(1, Ordering::SeqCst);
        }
    };
    let (before, after) = (sender_to(Scope::new(), &log), sender_to(Scope::new(), &log));
    on_another_thread(move || before("before"));
    let _host = deliveries::host(wake);
    assert_eq!(wakes.load(Ordering::SeqCst), 1, "for the one before");
    run_all();
    on_another_thread(move || after("after"));
    assert_eq!(wakes.load(Ordering::SeqCst), 2);
    run_all();
    assert_eq!(*log.borrow(), ["before", "after"]);
}

#[test]
fn once_the_last_host_has_ended_the_handler_goes_and_so_does_a_value_sent_later() {
    let handler_holds = Rc::new(());
    let value = Arc::new(());
    let sender = || {
        let held = handler_holds.clone();
        Scope::new().create_sender(move |_: Arc<()>| panic!("it ran, with {held:?}"))
    };
    let first = deliveries::host(|| {});
    let second = deliveries::host(|| {});
    let (queued, late) = (sender(), sender());
    drop(first);
    assert_eq!(Rc::strong_count(&handler_holds), 3, "one host is left");
    let sent = value.clone();
    on_another_thread(move || queued(sent));
    drop(second);
    assert_eq!(Rc::strong_count(&handler_holds), 1, "the handlers");
    let sent = value.clone();
    on_another_thread(move || late(sent));
    assert_eq!(Arc::strong_count(&value), 1, "the values");
    assert_eq!(deliveries::waiting(), 0);
}

#[test]
fn a_sender_made_after_a_host_has_ended_waits_for_the_next() {
    drop(deliveries::host(|| {}));
    let log = Log::default();
    let send = sender_to(Scope::new(), &log);
    on_another_thread(move || send(1));
    let _next = deliveries::host(|| {});
    run_all();
    assert_eq!(*log.borrow(), [1]);
}

#[test]
fn a_value_sent_after_the_scope_or_the_thread_has_gone_is_dropped() {
    let value = Arc::new(());
    let scope = Scope::new();
    let send = scope.create_sender(|_: Arc<()>| panic!("its scope has gone"));
    scope.dispose();
    let sent = value.clone();
    on_another_thread(move || send(sent));
    run_all();

    let send = on_another_thread(|| Scope::new().create_sender(|_: Arc<()>| panic!("it ran")));
    send(value.clone());
    run_all();
    assert_eq!(Arc::strong_count(&value), 1);
}

#[test]
fn a_sender_that_goes_unsent_takes_its_handler_with_it() {
    let _host = deliveries::host(|| {});
    let handler_holds = Rc::new(());
    let scope = Scope::new();
    let sender = || {
        let held = handler_holds.clone();
        scope.create_sender(move |_: Arc<()>| panic!("it ran, with {held:?}"))
    };
    let (here, there, in_a_panic) = (sender(), sender(), sender());
    drop(here);
    on_another_thread(move || drop(there));
    assert_eq!(
        Rc::strong_count(&handler_holds),
        4,
        "nothing goes before the queue is run"
    );
    run_all();
    assert_eq!(Rc::strong_count(&handler_holds), 2);
    let panicked = thread::spawn(move || {
        let _held = in_a_panic;
        panic::resume_unwind(Box::new(()))
    });
    assert!(panicked.join().is_err());
    run_all();
    assert_eq!(Rc::strong_count(&handler_holds), 1);

    let late = sender();
    scope.dispose();
    drop(late);
    run_all();
    assert_eq!(Rc::strong_count(&handler_holds), 1, "after its scope");
}

/// The first sender's handler holds the second's, whose handler holds the third's.
#[test]
fn senders_held_by_an_unsent_ones_handler_go_too() {
    let handler_holds = Rc::new(());
    let mut send: Box<dyn FnOnce(()) + Send> = Box::new({
        let held = handler_holds.clone();
        Scope::new().create_sender(move |()| panic!("it ran, with {held:?}"))
    });
    for _ in 0..2 {
        let next = send;
        send = Box::new(Scope::new().create_sender(move |()| next(())));
    }
    drop(send);
    run_all();
    assert_eq!(Rc::strong_count(&handler_holds), 1);
    assert_eq!(deliveries::waiting(), 0);
}

#[test]
fn a_shared_signal_written_from_another_thread_reruns_what_read_it() {
    let shared = ArcRwSignal::new(vec![1]);
    let seen = Log::default();
    Effect::new({
        let (shared, seen) = (shared.clone(), seen.clone());
        move |_| seen.borrow_mut().push(shared.get())
    });
    let lengths = Log::default();
    Effect::new({
        let (shared, lengths) = (shared.clone(), lengths.clone());
        move |_| lengths.borrow_mut().push(shared.with(Vec::len))
    });
    let writer = shared.clone();
    on_another_thread(move || writer.write().push(2));
    run_all();
    let writer = shared.clone();
    on_another_thread(move || writer.set(vec![3]));
    run_all();
    let writer = shared.clone();
    on_another_thread(move || writer.update(|values| values.extend([4, 5])));
    run_all();
    assert_eq!(
        *seen.borrow(),
        [vec![1], vec![1, 2], vec![3], vec![3, 4, 5]]
    );
    assert_eq!(*lengths.borrow(), [1, 2, 1, 3]);
}

#[test]
fn a_triggers_handlers_are_dropped_with_the_last_host_and_not_before() {
    let [first, last] = [(); 2].map(|()| deliveries::host(|| {}));
    let held = Rc::new(());
    let trigger = ExtSendTrigger::new();
    trigger.on_delivery({
        let held = held.clone();
        move || drop(held.clone())
    });
    drop(first);
    assert_eq!(Rc::strong_count(&held), 2, "an app still runs");
    drop(last);
    assert_eq!(Rc::strong_count(&held), 1);
}

#[test]
fn a_value_sent_as_the_last_host_ends_is_dropped() {
    struct SendOnDrop(Option<Box<dyn FnOnce()>>);
    impl Drop for SendOnDrop {
        fn drop(&mut self) {
            self.0.take().unwrap()();
        }
    }
    let host = deliveries::host(|| {});
    let (value, log) = (Arc::new(()), Rc::new(Cell::new(0)));
    let senders = [(); 2].map(|()| {
        let log = log.clone();
        Scope::new().create_sender(move |_: Arc<()>| log.set(log.get() + 1))
    });
    for send in senders {
        let value = value.clone();
        let sends = SendOnDrop(Some(Box::new(move || send(value))));
        ExtSendTrigger::new().on_delivery(move || {
            let _ = &sends;
        });
    }
    drop(host);
    let _next = deliveries::host(|| {});
    run_all();
    assert_eq!((Arc::strong_count(&value), log.get()), (1, 0));
}

#[test]
fn a_shared_signal_made_before_the_last_host_ended_is_heard_under_the_next() {
    let first = deliveries::host(|| {});
    let shared = ArcRwSignal::new(1);
    let seen = Log::default();
    Effect::new({
        let (shared, seen) = (shared.clone(), seen.clone());
        move |_| seen.borrow_mut().push(shared.get())
    });
    drop(first);
    let _next = deliveries::host(|| {});
    on_another_thread(move || shared.set(2));
    run_all();
    assert_eq!(*seen.borrow(), [1, 2]);
}

#[test]
fn a_shared_signal_is_read_on_any_thread() {
    let shared = ArcRwSignal::new(vec![1]);
    let other = shared.clone();
    let read = on_another_thread(move || {
        other.track();
        other.update(|values| values.push(2));
        (other.get(), other.with(Vec::len))
    });
    assert_eq!(read, (vec![1, 2], 2));
}

#[test]
fn a_shared_signal_outlives_the_scope_it_was_made_in() {
    let scope = Scope::new();
    let shared = scope.enter(|| ArcRwSignal::new(1));
    scope.dispose();
    let seen = Log::default();
    Effect::new({
        let (shared, seen) = (shared.clone(), seen.clone());
        move |_| seen.borrow_mut().push(shared.get())
    });
    let writer = shared.clone();
    on_another_thread(move || writer.set(2));
    run_all();
    assert_eq!(*seen.borrow(), [1, 2]);
}

#[test]
fn a_trigger_registered_again_while_values_wait_hands_over_each_one() {
    let queue = Arc::new(parking_lot::Mutex::new(vec![3, 2, 1]));
    let trigger = ExtSendTrigger::new();
    let (value, seen) = (RwSignal::new(0), Log::default());
    Effect::new({
        let seen = seen.clone();
        move |_| seen.borrow_mut().push(value.get())
    });
    let taken = queue.clone();
    trigger.on_delivery(move || {
        let mut queue = taken.lock();
        if let Some(next) = queue.pop() {
            value.set(next);
        }
        if !queue.is_empty() {
            register_ext_trigger(trigger);
        }
    });
    on_another_thread(move || register_ext_trigger(trigger));
    run_all();
    assert_eq!(*seen.borrow(), [0, 1, 2, 3]);
}

#[test]
fn a_sender_used_inside_its_own_handler_waits_for_the_next_run() {
    let log = Log::default();
    let ran_with = Rc::new(Cell::new(0));
    let second = sender_to(Scope::new(), &log);
    let first = Scope::new().create_sender({
        let ran_with = ran_with.clone();
        move |value: i32| {
            ran_with.set(value);
            second(value + 1);
        }
    });
    first(1);
    deliveries::run();
    assert_eq!((ran_with.get(), log.borrow().len()), (1, 0));
    deliveries::run();
    assert_eq!(*log.borrow(), [2]);
}
