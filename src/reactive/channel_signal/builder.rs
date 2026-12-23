use floem_reactive::ExtSendTrigger;

use super::{
    super::common::{
        BlockingReceiver, CustomExecutor, EventLoopExecutor, NoInitial, PollableReceiver,
        StdThreadExecutor, WithInitialValue, executors::*,
    },
    ChannelSignal,
};

#[cfg(feature = "tokio")]
use super::super::common::{TokioBlockingExecutor, TokioExecutor};

/// A builder for creating customized `ChannelSignal` instances.
///
/// Created via `ChannelSignal::builder()`. Allows fine-grained control over:
/// - Executor type (event loop, tokio, std::thread, custom)
/// - Initial value
pub struct ChannelSignalBuilder<R, T, E, Ex, I> {
    receiver: R,
    executor: Ex,
    initial: I,
    _phantom: std::marker::PhantomData<(T, E)>,
}

impl<R, T, E> ChannelSignalBuilder<R, T, E, StdThreadExecutor, NoInitial>
where
    T: Send + 'static,
    E: Send + 'static,
{
    pub(super) fn new(receiver: R) -> Self {
        Self {
            receiver,
            executor: StdThreadExecutor,
            initial: NoInitial,
            _phantom: std::marker::PhantomData,
        }
    }
}

// Builder methods for customization
impl<R, T, E, Ex, I> ChannelSignalBuilder<R, T, E, Ex, I>
where
    T: Send + 'static,
    E: Send + 'static,
{
    /// Use the main event loop as the executor.
    ///
    /// The receiver must implement `PollableReceiver`. The receiver does not need to be `Send`.
    pub fn event_loop(self) -> ChannelSignalBuilder<R, T, E, EventLoopExecutor, I>
    where
        R: PollableReceiver<Item = T, Error = E> + 'static,
    {
        ChannelSignalBuilder {
            receiver: self.receiver,
            executor: EventLoopExecutor,
            initial: self.initial,
            _phantom: std::marker::PhantomData,
        }
    }

    /// Use std::thread::spawn as the executor.
    ///
    /// This is the default for blocking receivers.
    pub fn std_thread(self) -> ChannelSignalBuilder<R, T, E, StdThreadExecutor, I> {
        ChannelSignalBuilder {
            receiver: self.receiver,
            executor: StdThreadExecutor,
            initial: self.initial,
            _phantom: std::marker::PhantomData,
        }
    }

    /// Use tokio::spawn_blocking as the executor.
    #[cfg(feature = "tokio")]
    pub fn tokio_spawn_blocking(self) -> ChannelSignalBuilder<R, T, E, TokioBlockingExecutor, I> {
        ChannelSignalBuilder {
            receiver: self.receiver,
            executor: TokioBlockingExecutor,
            initial: self.initial,
            _phantom: std::marker::PhantomData,
        }
    }

    /// Use an executor of the app's own, such as a thread pool.
    ///
    /// `executor` is called on the UI thread with the receiver, the signal of the values, the
    /// signal of the error that ends the channel, and a trigger. It sees to it that each value is
    /// written on the UI thread: its thread stores a value and registers the trigger, and the
    /// handler it gave the trigger takes the value and writes it. Without an
    /// [initial value](Self::initial) the signal of the values holds an `Option`.
    ///
    /// The receiver can be of any kind, and `executor` gets it as it is. What `executor` writes to
    /// the two signals says what they hold. One that never writes an error has to name its type:
    /// `ended: WriteSignal<Option<RecvError>>`.
    ///
    /// This one gives every value to what reads the signal, by writing one each time it is called:
    ///
    /// ```
    /// use std::collections::VecDeque;
    /// use std::sync::{Arc, Mutex, mpsc};
    /// use floem::prelude::*;
    /// use floem::reactive::{ChannelSignal, Effect, register_ext_trigger};
    /// # use std::{cell::RefCell, rc::Rc};
    /// # mod my_pool {
    /// #     pub fn spawn(job: impl FnOnce() + Send + 'static) {
    /// #         std::thread::spawn(job).join().unwrap();
    /// #     }
    /// # }
    ///
    /// let (send, receiver) = mpsc::channel();
    /// # for step in 1..=3 { send.send(step).unwrap(); }
    /// # drop(send);
    /// let progress = ChannelSignal::builder(receiver)
    ///     .executor(|receiver, value, ended, trigger| {
    ///         let arrived = Arc::new(Mutex::new(VecDeque::new()));
    ///         let waiting = arrived.clone();
    ///         trigger.on_delivery(move || {
    ///             let mut waiting = waiting.lock().unwrap();
    ///             match waiting.pop_front() {
    ///                 Some(Ok(next)) => value.set(Some(next)),
    ///                 Some(Err(error)) => ended.set(Some(error)),
    ///                 None => {}
    ///             }
    ///             if !waiting.is_empty() {
    ///                 register_ext_trigger(trigger);
    ///             }
    ///         });
    ///         my_pool::spawn(move || loop {
    ///             let next = receiver.recv();
    ///             let ended = next.is_err();
    ///             arrived.lock().unwrap().push_back(next);
    ///             register_ext_trigger(trigger);
    ///             if ended {
    ///                 break;
    ///             }
    ///         });
    ///     })
    ///     .build();
    /// # let seen = Rc::new(RefCell::new(Vec::new()));
    /// # let log = seen.clone();
    /// Effect::new(move |_| println!("{:?}", progress.get()));
    /// # Effect::new(move |_| log.borrow_mut().push(progress.get()));
    /// # while floem::reactive::deliveries::waiting() > 0 { floem::reactive::deliveries::run(); }
    /// # assert_eq!(*seen.borrow(), [None, Some(1), Some(2), Some(3)]);
    /// # assert!(progress.error().get().is_some());
    /// ```
    pub fn executor<F, W>(self, executor: F) -> ChannelSignalBuilder<R, T, E, CustomExecutor<F>, I>
    where
        F: FnOnce(
                R,
                floem_reactive::WriteSignal<W>,
                floem_reactive::WriteSignal<Option<E>>,
                ExtSendTrigger,
            ) + 'static,
    {
        ChannelSignalBuilder {
            receiver: self.receiver,
            executor: CustomExecutor(executor),
            initial: self.initial,
            _phantom: std::marker::PhantomData,
        }
    }

    /// Set an initial value for the signal.
    ///
    /// Without this, the signal returns `Option<T>` and starts as `None`.
    /// With this, the signal returns `T` and starts with your initial value.
    pub fn initial(self, initial: T) -> ChannelSignalBuilder<R, T, E, Ex, WithInitialValue<T>> {
        ChannelSignalBuilder {
            receiver: self.receiver,
            executor: self.executor,
            initial: WithInitialValue(initial),
            _phantom: std::marker::PhantomData,
        }
    }
}

impl<R, T, E, Ex, I> ChannelSignalBuilder<R, T, E, Ex, I>
where
    R: PollableReceiver<Item = T, Error = E>,
    T: Send + 'static,
    E: Send + 'static,
{
    /// Use tokio::spawn as the executor.
    ///
    /// The receiver must be `Send + 'static`. Requires the `tokio` feature.
    #[cfg(feature = "tokio")]
    pub fn tokio_spawn(self) -> ChannelSignalBuilder<R, T, E, TokioExecutor, I>
    where
        R: Send,
    {
        ChannelSignalBuilder {
            receiver: self.receiver,
            executor: TokioExecutor,
            initial: self.initial,
            _phantom: std::marker::PhantomData,
        }
    }
}

// Build with std::thread, no initial -> ChannelSignal<Option<T>, E>
impl<R, T, E> ChannelSignalBuilder<R, T, E, StdThreadExecutor, NoInitial>
where
    T: Send + 'static,
    E: Send + 'static,
    R: BlockingReceiver<Item = T, Error = E> + Send + 'static,
{
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn build(self) -> ChannelSignal<Option<T>, E> {
        build_channel_signal_option(self.receiver, std_thread_channel_option)
    }
}

// Build with std::thread, with initial -> ChannelSignal<T, E>
impl<R, T, E> ChannelSignalBuilder<R, T, E, StdThreadExecutor, WithInitialValue<T>>
where
    T: Send + 'static,
    E: Send + 'static,
    R: BlockingReceiver<Item = T, Error = E> + Send + 'static,
{
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn build(self) -> ChannelSignal<T, E> {
        build_channel_signal_with_initial(self.receiver, self.initial.0, std_thread_channel)
    }
}

// Build with event loop, no initial -> ChannelSignal<Option<T>, E>
impl<R, T, E> ChannelSignalBuilder<R, T, E, EventLoopExecutor, NoInitial>
where
    T: 'static,
    E: 'static,
    R: PollableReceiver<Item = T, Error = E> + 'static,
{
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn build(self) -> ChannelSignal<Option<T>, E> {
        build_channel_signal_option(self.receiver, event_loop_receiver_option)
    }
}

// Build with event loop, with initial -> ChannelSignal<T, E>
impl<R, T, E> ChannelSignalBuilder<R, T, E, EventLoopExecutor, WithInitialValue<T>>
where
    T: 'static,
    E: 'static,
    R: PollableReceiver<Item = T, Error = E> + 'static,
{
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn build(self) -> ChannelSignal<T, E> {
        build_channel_signal_with_initial(self.receiver, self.initial.0, event_loop_receiver)
    }
}

// Build with tokio::spawn_blocking, no initial -> ChannelSignal<Option<T>, E>
#[cfg(feature = "tokio")]
impl<R, T, E> ChannelSignalBuilder<R, T, E, TokioBlockingExecutor, NoInitial>
where
    T: Send + 'static,
    E: Send + 'static,
    R: BlockingReceiver<Item = T, Error = E> + Send + 'static,
{
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn build(self) -> ChannelSignal<Option<T>, E> {
        build_channel_signal_option(self.receiver, tokio_spawn_blocking_channel_option)
    }
}

// Build with tokio::spawn_blocking, no initial -> ChannelSignal<Option<T>, E>
#[cfg(feature = "tokio")]
impl<R, T, E> ChannelSignalBuilder<R, T, E, TokioBlockingExecutor, WithInitialValue<T>>
where
    T: Send + 'static,
    E: Send + 'static,
    R: BlockingReceiver<Item = T, Error = E> + Send + 'static,
{
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn build(self) -> ChannelSignal<T, E> {
        build_channel_signal_with_initial(
            self.receiver,
            self.initial.0,
            tokio_spawn_blocking_channel,
        )
    }
}

// Build with tokio, no initial -> ChannelSignal<Option<T>, E>
#[cfg(feature = "tokio")]
impl<R, T, E> ChannelSignalBuilder<R, T, E, TokioExecutor, NoInitial>
where
    T: Send + 'static,
    E: Send + 'static,
    R: PollableReceiver<Item = T, Error = E> + Send + 'static,
{
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn build(self) -> ChannelSignal<Option<T>, E> {
        build_channel_signal_option(self.receiver, tokio_spawn_poll_receiver_option)
    }
}

// Build with tokio, with initial -> ChannelSignal<T, E>
#[cfg(feature = "tokio")]
impl<R, T, E> ChannelSignalBuilder<R, T, E, TokioExecutor, WithInitialValue<T>>
where
    T: Send + 'static,
    E: Send + 'static,
    R: PollableReceiver<Item = T, Error = E> + Send + 'static,
{
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn build(self) -> ChannelSignal<T, E> {
        build_channel_signal_with_initial(self.receiver, self.initial.0, tokio_spawn_poll_receiver)
    }
}

// Build with custom executor, no initial -> ChannelSignal<Option<T>, E>
impl<R, T, E, F> ChannelSignalBuilder<R, T, E, CustomExecutor<F>, NoInitial>
where
    T: 'static,
    E: 'static,
    R: 'static,
    F: FnOnce(
            R,
            floem_reactive::WriteSignal<Option<T>>,
            floem_reactive::WriteSignal<Option<E>>,
            ExtSendTrigger,
        ) + 'static,
{
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn build(self) -> ChannelSignal<Option<T>, E> {
        build_channel_signal_option(self.receiver, self.executor.0)
    }
}

// Build with custom executor, with initial -> ChannelSignal<T, E>
impl<R, T, E, F> ChannelSignalBuilder<R, T, E, CustomExecutor<F>, WithInitialValue<T>>
where
    T: 'static,
    E: 'static,
    R: 'static,
    F: FnOnce(
            R,
            floem_reactive::WriteSignal<T>,
            floem_reactive::WriteSignal<Option<E>>,
            ExtSendTrigger,
        ) + 'static,
{
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn build(self) -> ChannelSignal<T, E> {
        build_channel_signal_with_initial(self.receiver, self.initial.0, self.executor.0)
    }
}

#[cfg_attr(debug_assertions, track_caller)]
fn build_channel_signal_with_initial<R, T, E, F>(
    receiver: R,
    initial: T,
    executor: F,
) -> ChannelSignal<T, E>
where
    T: 'static,
    E: 'static,
    R: 'static,
    F: FnOnce(
        R,
        floem_reactive::WriteSignal<T>,
        floem_reactive::WriteSignal<Option<E>>,
        ExtSendTrigger,
    ),
{
    use floem_reactive::*;

    let cx = Scope::current();
    let trigger = cx.enter(|| ExtSendTrigger::new());
    let (read, write) = cx.create_signal(initial);
    let (read_error, write_error) = cx.create_signal(None);

    executor(receiver, write, write_error, trigger);

    ChannelSignal {
        value: read,
        error: read_error,
    }
}

#[cfg_attr(debug_assertions, track_caller)]
fn build_channel_signal_option<R, T, E, F>(receiver: R, executor: F) -> ChannelSignal<Option<T>, E>
where
    T: 'static,
    E: 'static,
    R: 'static,
    F: FnOnce(
        R,
        floem_reactive::WriteSignal<Option<T>>,
        floem_reactive::WriteSignal<Option<E>>,
        ExtSendTrigger,
    ),
{
    use floem_reactive::*;

    let cx = Scope::current();
    let trigger = cx.enter(|| ExtSendTrigger::new());
    let (read, write) = cx.create_signal(None);
    let (read_error, write_error) = cx.create_signal(None);

    executor(receiver, write, write_error, trigger);

    ChannelSignal {
        value: read,
        error: read_error,
    }
}
