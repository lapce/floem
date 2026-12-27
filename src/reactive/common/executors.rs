use super::traits::{BlockingReceiver, PollableReceiver};
use floem_reactive::{ExtSendTrigger, register_ext_trigger};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};

pub use std_thread_receiver as std_thread_channel;
pub use std_thread_receiver_option as std_thread_channel_option;

#[cfg(feature = "tokio")]
pub use tokio_spawn_blocking_receiver as tokio_spawn_blocking_channel;
#[cfg(feature = "tokio")]
pub use tokio_spawn_blocking_receiver_option as tokio_spawn_blocking_channel_option;

/// Execute a future on the main event loop by polling, for `Option<T>` signals.
/// The future does not need to be `Send`.
#[cfg_attr(debug_assertions, track_caller)]
pub fn event_loop_future_option<T: 'static>(
    future: impl std::future::Future<Output = T> + 'static,
    write: floem_reactive::WriteSignal<Option<T>>,
    write_finished: floem_reactive::WriteSignal<bool>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::*;
    use futures::task::{ArcWake, waker};
    use std::{
        cell::RefCell,
        task::{Context, Poll},
    };

    struct TriggerWake(ExtSendTrigger);
    impl ArcWake for TriggerWake {
        fn wake_by_ref(arc_self: &Arc<Self>) {
            register_ext_trigger(arc_self.0);
        }
    }

    let future = RefCell::new(Box::pin(future));
    let arc_trigger = Arc::new(TriggerWake(trigger));
    deliver_now_and_on(trigger, move || {
        let Ok(mut future) = future.try_borrow_mut() else {
            unreachable!("The waker registers events to be run only at idle")
        };

        let waker = waker(arc_trigger.clone());
        let mut context = Context::from_waker(&waker);

        match future.as_mut().poll(&mut context) {
            Poll::Pending => {}
            Poll::Ready(v) => {
                write.set(Some(v));
                write_finished.set(true);
            }
        }
    });
}

/// Execute a future on the main event loop by polling.
/// The future does not need to be `Send`.
#[cfg_attr(debug_assertions, track_caller)]
pub fn event_loop_future<T: 'static>(
    future: impl std::future::Future<Output = T> + 'static,
    write: floem_reactive::WriteSignal<T>,
    write_finished: floem_reactive::WriteSignal<bool>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::*;
    use futures::task::{ArcWake, waker};
    use std::{
        cell::RefCell,
        task::{Context, Poll},
    };

    struct TriggerWake(ExtSendTrigger);
    impl ArcWake for TriggerWake {
        fn wake_by_ref(arc_self: &Arc<Self>) {
            register_ext_trigger(arc_self.0);
        }
    }

    let future = RefCell::new(Box::pin(future));
    let arc_trigger = Arc::new(TriggerWake(trigger));
    deliver_now_and_on(trigger, move || {
        let Ok(mut future) = future.try_borrow_mut() else {
            unreachable!("The waker registers events to be run only at idle")
        };

        let waker = waker(arc_trigger.clone());
        let mut context = Context::from_waker(&waker);

        match future.as_mut().poll(&mut context) {
            Poll::Pending => {}
            Poll::Ready(v) => {
                write.set(v);
                write_finished.set(true);
            }
        }
    });
}

/// Execute a stream on the main event loop by polling, for `Option<T>` signals.
/// The stream does not need to be `Send`.
/// Each poll writes only the newest value ready; values that arrive between two polls are not
/// each delivered.
#[cfg_attr(debug_assertions, track_caller)]
pub fn event_loop_stream_option<T: 'static>(
    stream: impl futures::Stream<Item = T> + 'static,
    write: floem_reactive::WriteSignal<Option<T>>,
    write_finished: floem_reactive::WriteSignal<bool>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::*;
    use futures::task::{ArcWake, waker};
    use std::{
        cell::RefCell,
        task::{Context, Poll},
    };

    struct TriggerWake(ExtSendTrigger);
    impl ArcWake for TriggerWake {
        fn wake_by_ref(arc_self: &Arc<Self>) {
            register_ext_trigger(arc_self.0);
        }
    }

    let stream = RefCell::new(Box::pin(stream));
    let arc_trigger = Arc::new(TriggerWake(trigger));
    deliver_now_and_on(trigger, move || {
        let Ok(mut stream) = stream.try_borrow_mut() else {
            unreachable!("The waker registers events to be run only at idle")
        };

        let waker = waker(arc_trigger.clone());
        let mut context = Context::from_waker(&waker);
        let mut last_value = None;

        loop {
            let poll = stream.as_mut().poll_next(&mut context);
            match poll {
                Poll::Pending => break,
                Poll::Ready(Some(v)) => last_value = Some(v),
                Poll::Ready(None) => {
                    write_finished.set(true);
                    break;
                }
            }
        }

        if let Some(v) = last_value {
            write.set(Some(v));
        }
    });
}

/// Execute a stream on the main event loop by polling.
/// The stream does not need to be `Send`.
/// Each poll writes only the newest value ready; values that arrive between two polls are not
/// each delivered.
#[cfg_attr(debug_assertions, track_caller)]
pub fn event_loop_stream<T: 'static>(
    stream: impl futures::Stream<Item = T> + 'static,
    write: floem_reactive::WriteSignal<T>,
    write_finished: floem_reactive::WriteSignal<bool>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::*;
    use futures::task::{ArcWake, waker};
    use std::{
        cell::RefCell,
        task::{Context, Poll},
    };

    struct TriggerWake(ExtSendTrigger);
    impl ArcWake for TriggerWake {
        fn wake_by_ref(arc_self: &Arc<Self>) {
            register_ext_trigger(arc_self.0);
        }
    }

    let stream = RefCell::new(Box::pin(stream));
    let arc_trigger = Arc::new(TriggerWake(trigger));
    deliver_now_and_on(trigger, move || {
        let Ok(mut stream) = stream.try_borrow_mut() else {
            unreachable!("The waker registers events to be run only at idle")
        };

        let waker = waker(arc_trigger.clone());
        let mut context = Context::from_waker(&waker);
        let mut last_value = None;

        loop {
            let poll = stream.as_mut().poll_next(&mut context);
            match poll {
                Poll::Pending => break,
                Poll::Ready(Some(v)) => last_value = Some(v),
                Poll::Ready(None) => {
                    write_finished.set(true);
                    break;
                }
            }
        }

        if let Some(v) = last_value {
            write.set(v);
        }
    });
}

/// Execute a pollable receiver on the main event loop, for `Option<T>` signals.
/// The receiver does not need to be `Send`.
/// Each poll writes only the newest value ready; values that arrive between two polls are not
/// each delivered.
#[cfg_attr(debug_assertions, track_caller)]
pub fn event_loop_receiver_option<T: 'static, E: 'static>(
    receiver: impl PollableReceiver<Item = T, Error = E> + 'static,
    write: floem_reactive::WriteSignal<Option<T>>,
    write_error: floem_reactive::WriteSignal<Option<E>>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::*;
    use futures::task::{ArcWake, waker};
    use std::{
        cell::RefCell,
        task::{Context, Poll},
    };

    struct TriggerWake(ExtSendTrigger);
    impl ArcWake for TriggerWake {
        fn wake_by_ref(arc_self: &Arc<Self>) {
            register_ext_trigger(arc_self.0);
        }
    }

    let receiver = RefCell::new(receiver);
    let arc_trigger = Arc::new(TriggerWake(trigger));
    deliver_now_and_on(trigger, move || {
        let Ok(mut receiver) = receiver.try_borrow_mut() else {
            unreachable!("The waker registers events to be run only at idle")
        };

        let waker = waker(arc_trigger.clone());
        let mut context = Context::from_waker(&waker);
        let mut last_value = None;

        loop {
            match receiver.poll_recv(&mut context) {
                Poll::Pending => break,
                Poll::Ready(Ok(Some(v))) => last_value = Some(v),
                Poll::Ready(Ok(None)) => {
                    break;
                }
                Poll::Ready(Err(e)) => {
                    write_error.set(Some(e));
                    break;
                }
            }
        }

        if let Some(v) = last_value {
            write.set(Some(v));
        }
    });
}

/// Execute a pollable receiver on the main event loop.
/// The receiver does not need to be `Send`.
/// Each poll writes only the newest value ready; values that arrive between two polls are not
/// each delivered.
#[cfg_attr(debug_assertions, track_caller)]
pub fn event_loop_receiver<T: 'static, E: 'static>(
    receiver: impl PollableReceiver<Item = T, Error = E> + 'static,
    write: floem_reactive::WriteSignal<T>,
    write_error: floem_reactive::WriteSignal<Option<E>>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::*;
    use futures::task::{ArcWake, waker};
    use std::{
        cell::RefCell,
        task::{Context, Poll},
    };

    struct TriggerWake(ExtSendTrigger);
    impl ArcWake for TriggerWake {
        fn wake_by_ref(arc_self: &Arc<Self>) {
            register_ext_trigger(arc_self.0);
        }
    }

    let receiver = RefCell::new(receiver);
    let arc_trigger = Arc::new(TriggerWake(trigger));
    deliver_now_and_on(trigger, move || {
        let Ok(mut receiver) = receiver.try_borrow_mut() else {
            unreachable!("The waker registers events to be run only at idle")
        };

        let waker = waker(arc_trigger.clone());
        let mut context = Context::from_waker(&waker);
        let mut last_value = None;

        loop {
            match receiver.poll_recv(&mut context) {
                Poll::Pending => break,
                Poll::Ready(Ok(Some(v))) => last_value = Some(v),
                Poll::Ready(Ok(None)) => {
                    break;
                }
                Poll::Ready(Err(e)) => {
                    write_error.set(Some(e));
                    break;
                }
            }
        }

        if let Some(v) = last_value {
            write.set(v);
        }
    });
}

/// Execute a blocking channel receiver on a dedicated std::thread, for `Option<T>` signals.
/// Each value, and the error that ends the receiver, is written in its own delivery, in arrival
/// order, after the signal's readers have run for the one before.
#[cfg_attr(debug_assertions, track_caller)]
pub fn std_thread_receiver_option<T: Send + 'static, E: Send + 'static>(
    rx: impl BlockingReceiver<Item = T, Error = E> + Send + 'static,
    write: floem_reactive::WriteSignal<Option<T>>,
    write_error: floem_reactive::WriteSignal<Option<E>>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::SignalUpdate;
    let (sender, queue) = Queue::new(trigger);
    deliver_now_and_on(trigger, move || {
        if let Some(result) = queue.take_one() {
            match result {
                Ok(v) => write.set(Some(v)),
                Err(e) => write_error.set(Some(e)),
            }
        }
    });

    std::thread::spawn(move || {
        let mut rx = rx;
        loop {
            match rx.recv() {
                Ok(event) => {
                    if !sender.send(Ok(event)) {
                        break;
                    }
                }
                Err(e) => {
                    sender.send(Err(e));
                    break;
                }
            }
        }
    });
}

/// Execute a blocking channel receiver on a dedicated std::thread.
/// Each value, and the error that ends the receiver, is written in its own delivery, in arrival
/// order, after the signal's readers have run for the one before.
#[cfg_attr(debug_assertions, track_caller)]
pub fn std_thread_receiver<T: Send + 'static, E: Send + 'static>(
    rx: impl BlockingReceiver<Item = T, Error = E> + Send + 'static,
    write: floem_reactive::WriteSignal<T>,
    write_error: floem_reactive::WriteSignal<Option<E>>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::SignalUpdate;
    let (sender, queue) = Queue::new(trigger);
    deliver_now_and_on(trigger, move || {
        if let Some(result) = queue.take_one() {
            match result {
                Ok(v) => write.set(v),
                Err(e) => write_error.set(Some(e)),
            }
        }
    });

    std::thread::spawn(move || {
        let mut rx = rx;
        loop {
            match rx.recv() {
                Ok(event) => {
                    if !sender.send(Ok(event)) {
                        break;
                    }
                }
                Err(e) => {
                    sender.send(Err(e));
                    break;
                }
            }
        }
    });
}

/// The values that wait to be written, held by the handler that writes them.
pub(crate) struct Queue<T> {
    values: Arc<Mutex<VecDeque<T>>>,
    trigger: ExtSendTrigger,
}

impl<T> Queue<T> {
    pub(crate) fn new(trigger: ExtSendTrigger) -> (QueueSender<T>, Self) {
        let values = Arc::default();
        let sender = QueueSender {
            values: Arc::downgrade(&values),
            trigger,
        };
        (sender, Queue { values, trigger })
    }

    /// Takes the next value. If more are queued, registers the trigger again, so the next one is
    /// written in a later delivery pass, after the signal's readers have run for this one.
    pub(crate) fn take_one(&self) -> Option<T> {
        let mut values = self.values.lock().unwrap();
        let next = values.pop_front();
        if !values.is_empty() {
            register_ext_trigger(self.trigger);
        }
        next
    }
}

/// Adds to a [`Queue`] for as long as its handler is there.
pub(crate) struct QueueSender<T> {
    values: Weak<Mutex<VecDeque<T>>>,
    trigger: ExtSendTrigger,
}

impl<T> QueueSender<T> {
    /// Queues `value`, or drops it and returns false if nothing will write it.
    pub(crate) fn send(&self, value: T) -> bool {
        let Some(values) = self.values.upgrade() else {
            return false;
        };
        values.lock().unwrap().push_back(value);
        register_ext_trigger(self.trigger);
        true
    }
}

/// Runs `deliver` once now, untracked and with its writes held until it returns, then at each
/// delivery of `trigger` until the current scope is disposed.
fn deliver_now_and_on(trigger: ExtSendTrigger, deliver: impl Fn() + 'static) {
    let deliver = std::rc::Rc::new(deliver);
    {
        let deliver = deliver.clone();
        trigger.on_delivery(move || deliver());
    }
    floem_reactive::Effect::batch(|| floem_reactive::Effect::untrack(|| deliver()));
}

// Tokio executors

#[cfg(feature = "tokio")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn tokio_spawn_future_option<T: Send + 'static>(
    future: impl std::future::Future<Output = T> + Send + 'static,
    write: floem_reactive::WriteSignal<Option<T>>,
    write_finished: floem_reactive::WriteSignal<bool>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::SignalUpdate;

    let data = Arc::new(Mutex::new(None));
    let finished = Arc::new(Mutex::new(false));

    {
        let data = data.clone();
        let finished = finished.clone();
        deliver_now_and_on(trigger, move || {
            if let Some(value) = data.lock().unwrap().take() {
                write.set(Some(value));
            }

            if *finished.lock().unwrap() {
                write_finished.set(true);
            }
        });
    }

    tokio::spawn(async move {
        let value = future.await;
        *data.lock().unwrap() = Some(value);
        *finished.lock().unwrap() = true;
        register_ext_trigger(trigger);
    });
}

#[cfg(feature = "tokio")]
/// Each value, and then the end of the stream, is written in its own delivery, in arrival order,
/// after the signal's readers have run for the one before.
#[cfg_attr(debug_assertions, track_caller)]
pub fn tokio_spawn_stream_option<T: Send + 'static>(
    stream: impl futures::Stream<Item = T> + Send + 'static,
    write: floem_reactive::WriteSignal<Option<T>>,
    write_finished: floem_reactive::WriteSignal<bool>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::SignalUpdate;
    use futures::StreamExt;

    let (sender, queue) = Queue::new(trigger);
    deliver_now_and_on(trigger, move || match queue.take_one() {
        Some(Some(value)) => write.set(Some(value)),
        Some(None) => write_finished.set(true),
        None => {}
    });

    tokio::spawn(async move {
        let mut stream = Box::pin(stream);

        while let Some(value) = stream.next().await {
            if !sender.send(Some(value)) {
                break;
            }
        }

        sender.send(None);
    });
}

#[cfg(feature = "tokio")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn tokio_spawn_future<T: Send + 'static>(
    future: impl std::future::Future<Output = T> + Send + 'static,
    write: floem_reactive::WriteSignal<T>,
    write_finished: floem_reactive::WriteSignal<bool>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::SignalUpdate;

    let data = Arc::new(Mutex::new(None));
    let finished = Arc::new(Mutex::new(false));

    {
        let data = data.clone();
        let finished = finished.clone();
        deliver_now_and_on(trigger, move || {
            if let Some(value) = data.lock().unwrap().take() {
                write.set(value);
            }

            if *finished.lock().unwrap() {
                write_finished.set(true);
            }
        });
    }

    tokio::spawn(async move {
        let value = future.await;
        *data.lock().unwrap() = Some(value);
        *finished.lock().unwrap() = true;
        register_ext_trigger(trigger);
    });
}

#[cfg(feature = "tokio")]
/// Each value, and then the end of the stream, is written in its own delivery, in arrival order,
/// after the signal's readers have run for the one before.
#[cfg_attr(debug_assertions, track_caller)]
pub fn tokio_spawn_stream<T: Send + 'static>(
    stream: impl futures::Stream<Item = T> + Send + 'static,
    write: floem_reactive::WriteSignal<T>,
    write_finished: floem_reactive::WriteSignal<bool>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::SignalUpdate;
    use futures::StreamExt;

    let (sender, queue) = Queue::new(trigger);
    deliver_now_and_on(trigger, move || match queue.take_one() {
        Some(Some(value)) => write.set(value),
        Some(None) => write_finished.set(true),
        None => {}
    });

    tokio::spawn(async move {
        let mut stream = Box::pin(stream);

        while let Some(value) = stream.next().await {
            if !sender.send(Some(value)) {
                break;
            }
        }

        sender.send(None);
    });
}

#[cfg(feature = "tokio")]
/// Each value, and the error that ends the receiver, is written in its own delivery, in arrival
/// order, after the signal's readers have run for the one before.
#[cfg_attr(debug_assertions, track_caller)]
pub fn tokio_spawn_blocking_receiver_option<T: Send + 'static, E: Send + 'static>(
    rx: impl BlockingReceiver<Item = T, Error = E> + Send + 'static,
    write: floem_reactive::WriteSignal<Option<T>>,
    write_error: floem_reactive::WriteSignal<Option<E>>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::SignalUpdate;

    let (sender, queue) = Queue::new(trigger);
    deliver_now_and_on(trigger, move || {
        if let Some(result) = queue.take_one() {
            match result {
                Ok(v) => write.set(Some(v)),
                Err(e) => write_error.set(Some(e)),
            }
        }
    });

    tokio::task::spawn_blocking(move || {
        let mut rx = rx;
        loop {
            match rx.recv() {
                Ok(event) => {
                    if !sender.send(Ok(event)) {
                        break;
                    }
                }
                Err(e) => {
                    sender.send(Err(e));
                    break;
                }
            }
        }
    });
}

#[cfg(feature = "tokio")]
/// Each value, and the error that ends the receiver, is written in its own delivery, in arrival
/// order, after the signal's readers have run for the one before.
#[cfg_attr(debug_assertions, track_caller)]
pub fn tokio_spawn_blocking_receiver<T: Send + 'static, E: Send + 'static>(
    rx: impl BlockingReceiver<Item = T, Error = E> + Send + 'static,
    write: floem_reactive::WriteSignal<T>,
    write_error: floem_reactive::WriteSignal<Option<E>>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::SignalUpdate;

    let (sender, queue) = Queue::new(trigger);
    deliver_now_and_on(trigger, move || {
        if let Some(result) = queue.take_one() {
            match result {
                Ok(v) => write.set(v),
                Err(e) => write_error.set(Some(e)),
            }
        }
    });

    tokio::task::spawn_blocking(move || {
        let mut rx = rx;
        loop {
            match rx.recv() {
                Ok(event) => {
                    if !sender.send(Ok(event)) {
                        break;
                    }
                }
                Err(e) => {
                    sender.send(Err(e));
                    break;
                }
            }
        }
    });
}

#[cfg(feature = "tokio")]
/// Each value, and the error that ends the receiver, is written in its own delivery, in arrival
/// order, after the signal's readers have run for the one before.
#[cfg_attr(debug_assertions, track_caller)]
pub fn tokio_spawn_poll_receiver_option<T: Send + 'static, E: Send + 'static>(
    receiver: impl PollableReceiver<Item = T, Error = E> + Send + 'static,
    write: floem_reactive::WriteSignal<Option<T>>,
    write_error: floem_reactive::WriteSignal<Option<E>>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::SignalUpdate;

    let (sender, queue) = Queue::new(trigger);
    deliver_now_and_on(trigger, move || {
        if let Some(result) = queue.take_one() {
            match result {
                Ok(v) => write.set(Some(v)),
                Err(e) => write_error.set(Some(e)),
            }
        }
    });

    tokio::spawn(async move {
        let mut receiver = receiver;
        loop {
            use std::future::poll_fn;

            match poll_fn(|cx| receiver.poll_recv(cx)).await {
                Ok(Some(event)) => {
                    if !sender.send(Ok(event)) {
                        break;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    sender.send(Err(e));
                    break;
                }
            }
        }
    });
}

#[cfg(feature = "tokio")]
/// Each value, and the error that ends the receiver, is written in its own delivery, in arrival
/// order, after the signal's readers have run for the one before.
#[cfg_attr(debug_assertions, track_caller)]
pub fn tokio_spawn_poll_receiver<T: Send + 'static, E: Send + 'static>(
    receiver: impl PollableReceiver<Item = T, Error = E> + Send + 'static,
    write: floem_reactive::WriteSignal<T>,
    write_error: floem_reactive::WriteSignal<Option<E>>,
    trigger: ExtSendTrigger,
) {
    use floem_reactive::SignalUpdate;

    let (sender, queue) = Queue::new(trigger);
    deliver_now_and_on(trigger, move || {
        if let Some(result) = queue.take_one() {
            match result {
                Ok(v) => write.set(v),
                Err(e) => write_error.set(Some(e)),
            }
        }
    });

    tokio::spawn(async move {
        let mut receiver = receiver;
        loop {
            use std::future::poll_fn;

            match poll_fn(|cx| receiver.poll_recv(cx)).await {
                Ok(Some(event)) => {
                    if !sender.send(Ok(event)) {
                        break;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    sender.send(Err(e));
                    break;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reactive::ChannelSignal;
    use floem_reactive::deliveries;
    use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};
    use std::{
        cell::RefCell,
        rc::Rc,
        task::{Context, Poll},
        time::{Duration, Instant},
    };

    /// What one run of the reader saw: the value and the error.
    type Seen<T, E> = Rc<RefCell<Vec<(T, Option<E>)>>>;

    fn wait_until(what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "timed out waiting: {what}"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Waits until `n` deliveries made on this thread are queued.
    fn wait_for_deliveries(n: usize) {
        wait_until(&format!("{n} queued ext deliveries"), || {
            deliveries::waiting() >= n
        });
    }

    /// Runs the app's ext event delivery, each pass in a batch if `batched`, until none is queued.
    fn deliver_all(batched: bool) {
        for _ in 0..100 {
            if deliveries::waiting() == 0 {
                return;
            }
            if batched {
                Effect::batch(deliveries::run);
            } else {
                deliveries::run();
            }
        }
        panic!("ext deliveries still queued after 100 passes");
    }

    /// An effect that records every value and error it reads, one entry per run.
    fn reader<T: Clone + 'static, E: Clone + 'static>(
        value: impl SignalGet<T> + 'static,
        error: impl SignalGet<Option<E>> + 'static,
    ) -> Seen<T, E> {
        let seen: Seen<T, E> = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        Effect::new(move |_| log.borrow_mut().push((value.get(), error.get())));
        seen
    }

    /// A blocking receiver that returns the given results, then blocks for ever.
    struct Scripted<T, E>(std::collections::VecDeque<Result<T, E>>);

    impl<T, E> BlockingReceiver for Scripted<T, E> {
        type Item = T;
        type Error = E;

        fn recv(&mut self) -> Result<T, E> {
            match self.0.pop_front() {
                Some(result) => result,
                None => loop {
                    std::thread::park();
                },
            }
        }
    }

    /// A pollable receiver that returns the given results, then stays pending.
    struct ScriptedPoll<T, E>(std::collections::VecDeque<Result<Option<T>, E>>);

    impl<T, E> PollableReceiver for ScriptedPoll<T, E> {
        type Item = T;
        type Error = E;

        fn poll_recv(&mut self, _cx: &mut Context<'_>) -> Poll<Result<Option<T>, E>> {
            match self.0.pop_front() {
                Some(result) => Poll::Ready(result),
                None => Poll::Pending,
            }
        }
    }

    fn values_then_error() -> std::collections::VecDeque<Result<i32, &'static str>> {
        [Ok(1), Ok(2), Ok(3), Err("closed")].into()
    }

    #[test]
    fn a_channel_signal_reader_sees_every_value_sent_before_delivery_in_order() {
        let (tx, rx) = std::sync::mpsc::channel();
        let signal = ChannelSignal::new(rx);
        let seen = Rc::new(RefCell::new(Vec::new()));
        {
            let seen = seen.clone();
            Effect::new(move |_| seen.borrow_mut().push(signal.get()));
        }
        for v in [1, 2, 3] {
            tx.send(v).unwrap();
        }
        wait_for_deliveries(3);
        deliver_all(false);
        assert_eq!(*seen.borrow(), vec![None, Some(1), Some(2), Some(3)]);
    }

    fn std_thread_option_case(batched: bool) {
        let value = RwSignal::new(None);
        let error = RwSignal::new(None);
        let seen = reader(value, error);
        std_thread_receiver_option(
            Scripted(values_then_error()),
            value.write_only(),
            error.write_only(),
            ExtSendTrigger::new(),
        );
        wait_for_deliveries(4);
        deliver_all(batched);
        assert_eq!(
            *seen.borrow(),
            vec![
                (None, None),
                (Some(1), None),
                (Some(2), None),
                (Some(3), None),
                (Some(3), Some("closed")),
            ],
            "batched delivery: {batched}"
        );
    }

    #[test]
    fn a_std_thread_option_receiver_delivers_each_value_then_the_error() {
        std_thread_option_case(false);
    }

    #[test]
    fn a_std_thread_option_receiver_delivers_each_value_in_its_own_run_when_a_pass_is_batched() {
        std_thread_option_case(true);
    }

    #[test]
    fn a_std_thread_receiver_delivers_each_value_then_the_error() {
        let value = RwSignal::new(0);
        let error = RwSignal::new(None);
        let seen = reader(value, error);
        std_thread_receiver(
            Scripted(values_then_error()),
            value.write_only(),
            error.write_only(),
            ExtSendTrigger::new(),
        );
        wait_for_deliveries(4);
        deliver_all(true);
        assert_eq!(
            *seen.borrow(),
            vec![
                (0, None),
                (1, None),
                (2, None),
                (3, None),
                (3, Some("closed"))
            ]
        );
    }

    #[test]
    fn an_event_loop_receiver_keeps_only_the_newest_value_of_a_delivery() {
        let value = RwSignal::new(0);
        let error: RwSignal<Option<&'static str>> = RwSignal::new(None);
        let seen = reader(value, error);
        let trigger = ExtSendTrigger::new();
        event_loop_receiver(
            ScriptedPoll([Ok(Some(1)), Ok(Some(2)), Ok(Some(3))].into()),
            value.write_only(),
            error.write_only(),
            trigger,
        );
        assert_eq!(*seen.borrow(), vec![(0, None), (3, None)]);
    }

    fn update_signal_from_channel_case(batched: bool) {
        let value = RwSignal::new(None);
        let seen = Rc::new(RefCell::new(Vec::new()));
        {
            let seen = seen.clone();
            Effect::new(move |_| seen.borrow_mut().push(value.get()));
        }
        let (tx, rx) = crate::ext_event::channel();
        #[allow(deprecated)]
        crate::ext_event::update_signal_from_channel(value.write_only(), rx);
        for v in [1, 2, 3] {
            tx.send(v).unwrap();
        }
        drop(tx);
        // Three values and the closing action.
        wait_for_deliveries(4);
        deliver_all(batched);
        assert_eq!(
            *seen.borrow(),
            vec![None, Some(1), Some(2), Some(3)],
            "batched delivery: {batched}"
        );
    }

    #[test]
    fn update_signal_from_channel_delivers_each_value_before_it_closes() {
        update_signal_from_channel_case(false);
    }

    #[test]
    fn update_signal_from_channel_delivers_each_value_in_its_own_run_when_a_pass_is_batched() {
        update_signal_from_channel_case(true);
    }

    /// A future or stream that counts its polls.
    struct Counted<F> {
        inner: std::pin::Pin<Box<F>>,
        polls: Rc<std::cell::Cell<usize>>,
    }

    impl<F> Counted<F> {
        fn new(inner: F) -> (Self, Rc<std::cell::Cell<usize>>) {
            let polls = Rc::new(std::cell::Cell::new(0));
            let counted = Counted {
                inner: Box::pin(inner),
                polls: polls.clone(),
            };
            (counted, polls)
        }
    }

    impl<F: std::future::Future> std::future::Future for Counted<F> {
        type Output = F::Output;

        fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
            self.polls.set(self.polls.get() + 1);
            self.inner.as_mut().poll(cx)
        }
    }

    impl<S: futures::Stream> futures::Stream for Counted<S> {
        type Item = S::Item;

        fn poll_next(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut Context<'_>,
        ) -> Poll<Option<S::Item>> {
            self.polls.set(self.polls.get() + 1);
            self.inner.as_mut().poll_next(cx)
        }
    }

    /// A future that reads `signal` each time it is polled and never completes.
    fn reading_future(signal: RwSignal<u32>) -> impl std::future::Future<Output = u32> {
        std::future::poll_fn(move |_| {
            signal.get();
            Poll::Pending
        })
    }

    #[test]
    fn an_event_loop_future_writes_its_result_once_at_the_delivery_after_its_waker_fires() {
        let value = RwSignal::new(None);
        let finished = RwSignal::new(false);
        let seen = Rc::new(RefCell::new(Vec::new()));
        {
            let seen = seen.clone();
            Effect::new(move |_| seen.borrow_mut().push((value.get(), finished.get())));
        }
        let (tx, rx) = futures::channel::oneshot::channel::<u32>();
        let (future, polls) = Counted::new(async move { rx.await.unwrap() });
        event_loop_future_option(
            future,
            value.write_only(),
            finished.write_only(),
            ExtSendTrigger::new(),
        );
        assert_eq!(polls.get(), 1, "polled once when created");
        deliver_all(false);
        assert_eq!(polls.get(), 1, "not polled again before its waker fires");

        tx.send(7).unwrap();
        assert_eq!(deliveries::waiting(), 1, "the waker queues one delivery");
        deliver_all(false);
        assert_eq!(polls.get(), 2);
        assert_eq!(*seen.borrow(), vec![(None, false), (Some(7), true)]);
    }

    #[test]
    fn a_future_ready_at_its_first_poll_writes_its_value_and_finished_in_one_reader_run() {
        let value = RwSignal::new(None);
        let finished = RwSignal::new(false);
        let seen = Rc::new(RefCell::new(Vec::new()));
        {
            let seen = seen.clone();
            Effect::new(move |_| seen.borrow_mut().push((value.get(), finished.get())));
        }
        event_loop_future_option(
            std::future::ready(5),
            value.write_only(),
            finished.write_only(),
            ExtSendTrigger::new(),
        );
        assert_eq!(*seen.borrow(), vec![(None, false), (Some(5), true)]);
    }

    #[test]
    fn an_event_loop_stream_writes_the_newest_value_of_each_delivery_then_finishes() {
        let value = RwSignal::new(None);
        let finished = RwSignal::new(false);
        let seen = Rc::new(RefCell::new(Vec::new()));
        {
            let seen = seen.clone();
            Effect::new(move |_| seen.borrow_mut().push((value.get(), finished.get())));
        }
        let (tx, rx) = futures::channel::mpsc::unbounded::<u32>();
        event_loop_stream_option(
            rx,
            value.write_only(),
            finished.write_only(),
            ExtSendTrigger::new(),
        );
        tx.unbounded_send(1).unwrap();
        deliver_all(false);
        tx.unbounded_send(2).unwrap();
        tx.unbounded_send(3).unwrap();
        deliver_all(false);
        drop(tx);
        deliver_all(false);
        assert_eq!(
            *seen.borrow(),
            vec![
                (None, false),
                (Some(1), false),
                (Some(3), false),
                (Some(3), true)
            ]
        );
    }

    #[test]
    fn a_resource_fetches_when_made_on_a_new_key_and_on_refetch_and_keeps_the_newest_result() {
        use crate::reactive::Resource;

        type Fetch = (
            u32,
            futures::channel::oneshot::Sender<String>,
            Rc<std::cell::Cell<usize>>,
        );
        let fetches: Rc<RefCell<Vec<Fetch>>> = Rc::default();
        let key = RwSignal::new(1);
        let resource = Resource::new(move || key.get(), {
            let fetches = fetches.clone();
            move |key: u32| {
                let (tx, rx) = futures::channel::oneshot::channel();
                let (future, polls) = Counted::new(async move { rx.await.unwrap() });
                fetches.borrow_mut().push((key, tx, polls));
                future
            }
        });
        let seen = Rc::new(RefCell::new(Vec::new()));
        {
            let seen = seen.clone();
            Effect::new(move |_| seen.borrow_mut().push(resource.get()));
        }
        key.set(2);
        resource.refetch();
        let keys: Vec<u32> = fetches.borrow().iter().map(|fetch| fetch.0).collect();
        assert_eq!(keys, [1, 2, 2], "made, a new key, a refetch");

        let mut fetches = std::mem::take(&mut *fetches.borrow_mut());
        let (_, newest, newest_polls) = fetches.pop().unwrap();
        for (key, earlier, _) in fetches.drain(..).rev().collect::<Vec<_>>() {
            let _ = earlier.send(format!("from key {key}"));
        }
        deliver_all(false);
        newest.send("newest".to_string()).unwrap();
        deliver_all(false);

        assert!(
            newest_polls.get() >= 2,
            "the newest fetch is polled after its waker fires"
        );
        assert_eq!(*seen.borrow(), vec![None, Some("newest".to_string())]);
    }

    #[test]
    fn a_resource_does_not_poll_or_deliver_a_fetch_it_has_replaced() {
        use crate::reactive::Resource;

        let senders = Rc::new(RefCell::new(Vec::new()));
        let polls = Rc::new(RefCell::new(Vec::new()));
        let key = RwSignal::new(1);
        let resource = Resource::new(move || key.get(), {
            let (senders, polls) = (senders.clone(), polls.clone());
            move |_key: u32| {
                let (tx, rx) = futures::channel::oneshot::channel::<u32>();
                let (future, count) = Counted::new(async move { rx.await.unwrap() });
                senders.borrow_mut().push(tx);
                polls.borrow_mut().push(count);
                future
            }
        });
        key.set(2);
        let replaced = senders.borrow_mut().remove(0);
        let _ = replaced.send(1);
        deliver_all(false);

        assert_eq!(polls.borrow()[0].get(), 1, "polled only when it was made");
        assert_eq!(resource.get_untracked(), None, "its result is not written");
    }

    #[test]
    fn a_resource_keeps_the_fetch_it_waits_for_when_its_source_changes_and_its_key_does_not() {
        use crate::reactive::Resource;

        let senders = Rc::new(RefCell::new(Vec::new()));
        let source = RwSignal::new(10);
        let resource = Resource::new(move || source.get() / 10, {
            let senders = senders.clone();
            move |_key: u32| {
                let (tx, rx) = futures::channel::oneshot::channel::<u32>();
                senders.borrow_mut().push(tx);
                async move { rx.await.unwrap() }
            }
        });
        source.set(11);
        assert_eq!(senders.borrow().len(), 1, "one fetch for the one key");
        let _ = senders.borrow_mut().remove(0).send(1);
        deliver_all(false);
        assert_eq!(resource.get_untracked(), Some(1));
    }

    #[test]
    fn an_executor_whose_scope_is_disposed_writes_no_later_value() {
        use floem_reactive::Scope;

        let value = RwSignal::new(None);
        let error: RwSignal<Option<std::sync::mpsc::RecvError>> = RwSignal::new(None);
        let (tx, rx) = std::sync::mpsc::channel::<u32>();
        let scope = Scope::new();
        scope.enter(|| {
            std_thread_receiver_option(
                rx,
                value.write_only(),
                error.write_only(),
                ExtSendTrigger::new(),
            )
        });
        tx.send(1).unwrap();
        wait_for_deliveries(1);
        deliver_all(false);
        assert_eq!(value.get_untracked(), Some(1));

        scope.dispose();
        wait_until("the receiver is dropped", || tx.send(2).is_err());
        deliver_all(false);
        assert_eq!(
            value.get_untracked(),
            Some(1),
            "the value sent after disposal is not written"
        );
    }

    /// Sends `value` on a channel until its signal has let go of the receiver, and checks that no
    /// copy of it is kept.
    fn assert_lets_go(sender: std::sync::mpsc::Sender<Arc<()>>, value: Arc<()>) {
        wait_until("the receiver is dropped", || {
            sender.send(value.clone()).is_err()
        });
        wait_until("every value is dropped", || Arc::strong_count(&value) == 1);
    }

    #[test]
    fn a_disposed_channel_signal_drops_the_values_it_still_gets_and_its_receiver() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let scope = floem_reactive::Scope::new();
        scope.enter(|| ChannelSignal::new(receiver));
        let value = Arc::new(());
        sender.send(value.clone()).unwrap();
        wait_for_deliveries(1);
        scope.dispose();
        assert_lets_go(sender, value);
    }

    #[test]
    fn a_channel_signal_goes_on_while_an_app_of_its_thread_is_left() {
        let [first, _last] = [(); 2].map(|()| deliveries::host(|| {}));
        let (sender, receiver) = std::sync::mpsc::channel();
        let signal = ChannelSignal::new(receiver);
        let seen = reader(signal, signal.error());
        sender.send(1).unwrap();
        wait_for_deliveries(1);
        drop(first);
        deliver_all(false);
        sender.send(2).unwrap();
        wait_for_deliveries(1);
        deliver_all(false);
        assert_eq!(
            *seen.borrow(),
            [(None, None), (Some(1), None), (Some(2), None)]
        );
    }

    #[test]
    fn a_channel_signal_ends_with_the_last_app_of_its_thread() {
        let app = deliveries::host(|| {});
        let (sender, receiver) = std::sync::mpsc::channel();
        let signal = ChannelSignal::new(receiver);
        let value = Arc::new(());
        sender.send(value.clone()).unwrap();
        wait_for_deliveries(1);
        drop(app);
        assert_lets_go(sender, value);
        let _next = deliveries::host(|| {});
        let (sender, receiver) = std::sync::mpsc::channel();
        let next = ChannelSignal::new(receiver);
        sender.send(1).unwrap();
        wait_for_deliveries(1);
        deliver_all(false);
        assert!(signal.get_untracked().is_none());
        assert_eq!(next.get_untracked(), Some(1));
    }

    #[test]
    fn an_event_loop_future_whose_scope_is_disposed_is_not_polled_on_its_wake() {
        use floem_reactive::Scope;

        let value = RwSignal::new(None);
        let finished = RwSignal::new(false);
        let (tx, rx) = futures::channel::oneshot::channel::<u32>();
        let (future, polls) = Counted::new(async move { rx.await.unwrap() });
        let scope = Scope::new();
        scope.enter(|| {
            event_loop_future_option(
                future,
                value.write_only(),
                finished.write_only(),
                ExtSendTrigger::new(),
            )
        });
        scope.dispose();
        let _ = tx.send(1);
        deliver_all(false);
        assert_eq!(polls.get(), 1, "polled only when it was made");
        assert_eq!(
            (value.get_untracked(), finished.get_untracked()),
            (None, false)
        );
    }

    #[test]
    fn a_signal_read_while_an_event_loop_future_polls_does_not_poll_it_again() {
        let read = RwSignal::new(0);
        let (future, polls) = Counted::new(reading_future(read));
        let value = RwSignal::new(None);
        let finished = RwSignal::new(false);
        event_loop_future_option(
            future,
            value.write_only(),
            finished.write_only(),
            ExtSendTrigger::new(),
        );
        read.set(1);
        deliver_all(false);
        assert_eq!(polls.get(), 1, "polled only when it was made");
    }

    #[test]
    fn a_signal_read_while_an_executor_made_in_an_effect_polls_subscribes_neither() {
        let read = RwSignal::new(0);
        let polls = Rc::new(RefCell::new(Vec::new()));
        let effect_runs = Rc::new(std::cell::Cell::new(0));
        {
            let (polls, effect_runs) = (polls.clone(), effect_runs.clone());
            Effect::new(move |_| {
                effect_runs.set(effect_runs.get() + 1);
                let (future, count) = Counted::new(reading_future(read));
                polls.borrow_mut().push(count);
                event_loop_future_option(
                    future,
                    RwSignal::new(None).write_only(),
                    RwSignal::new(false).write_only(),
                    ExtSendTrigger::new(),
                );
            });
        }
        read.set(1);
        deliver_all(false);
        let polls: Vec<usize> = polls.borrow().iter().map(|count| count.get()).collect();
        assert_eq!(
            (effect_runs.get(), polls),
            (1, vec![1]),
            "the enclosing effect does not rerun and the executor is not polled again"
        );
    }

    #[cfg(feature = "tokio")]
    mod tokio_executors {
        use super::*;

        fn runtime() -> tokio::runtime::Runtime {
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap()
        }

        /// Drives the runtime until `n` deliveries are queued.
        fn drive_until_queued(rt: &tokio::runtime::Runtime, n: usize) {
            let start = Instant::now();
            rt.block_on(async {
                while deliveries::waiting() < n {
                    assert!(
                        start.elapsed() < Duration::from_secs(10),
                        "timed out waiting for {n} queued ext deliveries"
                    );
                    tokio::task::yield_now().await;
                }
            });
        }

        #[test]
        fn a_tokio_stream_delivers_each_value_then_finishes() {
            let rt = runtime();
            let _guard = rt.enter();
            let value = RwSignal::new(None);
            let finished = RwSignal::new(false);
            let seen = Rc::new(RefCell::new(Vec::new()));
            {
                let seen = seen.clone();
                Effect::new(move |_| seen.borrow_mut().push((value.get(), finished.get())));
            }
            tokio_spawn_stream_option(
                futures::stream::iter([1, 2, 3]),
                value.write_only(),
                finished.write_only(),
                ExtSendTrigger::new(),
            );
            // Three values and the end of the stream.
            drive_until_queued(&rt, 4);
            deliver_all(true);
            assert_eq!(
                *seen.borrow(),
                vec![
                    (None, false),
                    (Some(1), false),
                    (Some(2), false),
                    (Some(3), false),
                    (Some(3), true)
                ]
            );
        }

        #[test]
        fn a_tokio_blocking_receiver_delivers_each_value_then_the_error() {
            let rt = runtime();
            let _guard = rt.enter();
            let value = RwSignal::new(None);
            let error = RwSignal::new(None);
            let seen = reader(value, error);
            tokio_spawn_blocking_receiver_option(
                Scripted(values_then_error()),
                value.write_only(),
                error.write_only(),
                ExtSendTrigger::new(),
            );
            drive_until_queued(&rt, 4);
            deliver_all(true);
            assert_eq!(
                *seen.borrow(),
                vec![
                    (None, None),
                    (Some(1), None),
                    (Some(2), None),
                    (Some(3), None),
                    (Some(3), Some("closed"))
                ]
            );
        }

        #[test]
        fn a_tokio_poll_receiver_delivers_each_value_then_the_error() {
            let rt = runtime();
            let _guard = rt.enter();
            let value = RwSignal::new(None);
            let error = RwSignal::new(None);
            let seen = reader(value, error);
            tokio_spawn_poll_receiver_option(
                ScriptedPoll([Ok(Some(1)), Ok(Some(2)), Ok(Some(3)), Err("closed")].into()),
                value.write_only(),
                error.write_only(),
                ExtSendTrigger::new(),
            );
            drive_until_queued(&rt, 4);
            deliver_all(true);
            assert_eq!(
                *seen.borrow(),
                vec![
                    (None, None),
                    (Some(1), None),
                    (Some(2), None),
                    (Some(3), None),
                    (Some(3), Some("closed"))
                ]
            );
        }

        #[test]
        fn a_tokio_stream_with_a_value_signal_delivers_each_value_then_finishes() {
            let rt = runtime();
            let _guard = rt.enter();
            let value = RwSignal::new(0);
            let finished = RwSignal::new(false);
            let seen = Rc::new(RefCell::new(Vec::new()));
            {
                let seen = seen.clone();
                Effect::new(move |_| seen.borrow_mut().push((value.get(), finished.get())));
            }
            tokio_spawn_stream(
                futures::stream::iter([1, 2, 3]),
                value.write_only(),
                finished.write_only(),
                ExtSendTrigger::new(),
            );
            drive_until_queued(&rt, 4);
            deliver_all(true);
            assert_eq!(
                *seen.borrow(),
                vec![(0, false), (1, false), (2, false), (3, false), (3, true)]
            );
        }

        #[test]
        fn a_tokio_blocking_receiver_with_a_value_signal_delivers_each_value_then_the_error() {
            let rt = runtime();
            let _guard = rt.enter();
            let value = RwSignal::new(0);
            let error = RwSignal::new(None);
            let seen = reader(value, error);
            tokio_spawn_blocking_receiver(
                Scripted(values_then_error()),
                value.write_only(),
                error.write_only(),
                ExtSendTrigger::new(),
            );
            drive_until_queued(&rt, 4);
            deliver_all(true);
            assert_eq!(
                *seen.borrow(),
                vec![
                    (0, None),
                    (1, None),
                    (2, None),
                    (3, None),
                    (3, Some("closed"))
                ]
            );
        }

        #[test]
        fn a_tokio_poll_receiver_with_a_value_signal_delivers_each_value_then_the_error() {
            let rt = runtime();
            let _guard = rt.enter();
            let value = RwSignal::new(0);
            let error = RwSignal::new(None);
            let seen = reader(value, error);
            tokio_spawn_poll_receiver(
                ScriptedPoll([Ok(Some(1)), Ok(Some(2)), Ok(Some(3)), Err("closed")].into()),
                value.write_only(),
                error.write_only(),
                ExtSendTrigger::new(),
            );
            drive_until_queued(&rt, 4);
            deliver_all(true);
            assert_eq!(
                *seen.borrow(),
                vec![
                    (0, None),
                    (1, None),
                    (2, None),
                    (3, None),
                    (3, Some("closed"))
                ]
            );
        }
    }
}
