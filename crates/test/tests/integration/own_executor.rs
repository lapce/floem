//! `builder(..).executor(..)` with an executor of the app's own, on a pool of threads.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant};

use floem::prelude::*;
use floem::reactive::{
    ChannelSignal, Effect, ExtSendTrigger, Resource, StreamSignal, WriteSignal,
    register_ext_trigger,
};
use floem_test::prelude::*;
use futures::StreamExt;
use futures::executor::block_on;

type Job = Box<dyn FnOnce() + Send>;

/// Runs `job` on one of the pool's threads.
fn on_the_pool(job: impl FnOnce() + Send + 'static) {
    static POOL: LazyLock<Mutex<mpsc::Sender<Job>>> = LazyLock::new(|| {
        let (jobs, taken) = mpsc::channel::<Job>();
        let taken = Arc::new(Mutex::new(taken));
        for _ in 0..3 {
            let taken = taken.clone();
            std::thread::spawn(move || {
                loop {
                    let Ok(job) = taken.lock().unwrap().recv() else {
                        break;
                    };
                    job();
                }
            });
        }
        Mutex::new(jobs)
    });
    POOL.lock().unwrap().send(Box::new(job)).unwrap();
}

/// Gives `write` each value handed to the function this returns, one a delivery.
fn hand_over<V: Send + 'static>(
    trigger: ExtSendTrigger,
    write: impl Fn(V) + 'static,
) -> impl Fn(V) + Send + 'static {
    let arrived = Arc::new(Mutex::new(VecDeque::new()));
    let waiting = arrived.clone();
    trigger.on_delivery(move || {
        let mut waiting = waiting.lock().unwrap();
        let next = waiting.pop_front();
        if !waiting.is_empty() {
            register_ext_trigger(trigger);
        }
        drop(waiting);
        next.map(&write);
    });
    move |value| {
        arrived.lock().unwrap().push_back(value);
        register_ext_trigger(trigger);
    }
}

/// `run` for a signal of `T`, or of an `Option` where there is no initial value.
fn receive<T: Send + 'static, W: 'static>(
    wrap: fn(T) -> W,
) -> impl FnOnce(mpsc::Receiver<T>, WriteSignal<W>, WriteSignal<Option<mpsc::RecvError>>, ExtSendTrigger)
+ 'static {
    move |receiver, value, ended, trigger| {
        let send = hand_over(trigger, move |next| match next {
            Ok(next) => value.set(wrap(next)),
            Err(error) => ended.set(Some(error)),
        });
        on_the_pool(move || {
            loop {
                let next = receiver.recv();
                let over = next.is_err();
                send(next);
                if over {
                    break;
                }
            }
        });
    }
}

/// What an effect reading `read` sees, in order.
fn seen_by_an_effect<V: 'static>(read: impl Fn() -> V + 'static) -> Rc<RefCell<Vec<V>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    Effect::new(move |_| log.borrow_mut().push(read()));
    seen
}

#[track_caller]
fn settle_until(harness: &mut HeadlessHarness, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "it never came");
        harness.settle().unwrap();
        std::thread::yield_now();
    }
}

fn window() -> HeadlessHarness {
    HeadlessHarness::new(TestRoot::new(), Empty::new())
}

const BURST: std::ops::RangeInclusive<i32> = 1..=100;

fn sent() -> mpsc::Receiver<i32> {
    let (send, receiver) = mpsc::channel();
    BURST.for_each(|value| send.send(value).unwrap());
    receiver
}

#[test]
fn a_channel_on_the_apps_executor_gives_every_value_in_order() {
    let mut harness = window();
    let with_none = ChannelSignal::builder(sent())
        .executor(receive(Some))
        .build();
    let with_first = ChannelSignal::builder(sent())
        .executor(receive(|value| value))
        .initial(0)
        .build();
    let (options, values) = (
        seen_by_an_effect(move || with_none.get()),
        seen_by_an_effect(move || with_first.get()),
    );
    settle_until(&mut harness, || {
        with_none.error().get_untracked().is_some() && with_first.error().get_untracked().is_some()
    });
    assert_eq!(
        *options.borrow(),
        std::iter::once(None)
            .chain(BURST.map(Some))
            .collect::<Vec<_>>()
    );
    assert_eq!(*values.borrow(), (0..=100).collect::<Vec<_>>());
}

#[test]
fn an_async_channel_works_on_the_apps_executor() {
    use futures::channel::mpsc::{UnboundedReceiver, unbounded};
    fn sent() -> UnboundedReceiver<i32> {
        let (send, receiver) = unbounded();
        BURST.for_each(|value| send.unbounded_send(value).unwrap());
        receiver
    }

    #[derive(Clone, Debug, PartialEq)]
    struct Ended;

    let mut harness = window();
    let with_none = ChannelSignal::builder(sent())
        .executor(|mut receiver, value, ended, trigger| {
            let send = hand_over(trigger, move |next| match next {
                Some(next) => value.set(Some(next)),
                None => ended.set(Some(Ended)),
            });
            on_the_pool(move || {
                while let Some(next) = block_on(receiver.next()) {
                    send(Some(next));
                }
                send(None);
            });
        })
        .build();
    let with_first = ChannelSignal::builder(sent())
        .initial(0)
        .executor(
            |mut receiver, value, _ended: WriteSignal<Option<Ended>>, trigger| {
                let send = hand_over(trigger, move |next| value.set(next));
                on_the_pool(move || {
                    while let Some(next) = block_on(receiver.next()) {
                        send(next);
                    }
                });
            },
        )
        .build();
    let (options, values) = (
        seen_by_an_effect(move || with_none.get()),
        seen_by_an_effect(move || with_first.get()),
    );
    settle_until(&mut harness, || {
        with_none.error().get_untracked() == Some(Ended) && with_first.get_untracked() == 100
    });
    let expected: Vec<_> = std::iter::once(None).chain(BURST.map(Some)).collect();
    assert_eq!(*options.borrow(), expected);
    assert_eq!(*values.borrow(), (0..=100).collect::<Vec<_>>());
}

#[test]
fn a_stream_on_the_apps_executor_gives_every_value_in_order() {
    let mut harness = window();
    let with_none = StreamSignal::builder(futures::stream::iter(BURST))
        .executor(|mut stream, value, finished, trigger| {
            let send = hand_over(trigger, move |next: Option<i32>| match next {
                Some(next) => value.set(Some(next)),
                None => finished.set(true),
            });
            on_the_pool(move || {
                while let Some(next) = block_on(stream.next()) {
                    send(Some(next));
                }
                send(None);
            });
        })
        .build();
    let with_first = StreamSignal::builder(futures::stream::iter(BURST))
        .initial(0)
        .executor(|mut stream, value, finished, trigger| {
            let send = hand_over(trigger, move |next: Option<i32>| match next {
                Some(next) => value.set(next),
                None => finished.set(true),
            });
            on_the_pool(move || {
                while let Some(next) = block_on(stream.next()) {
                    send(Some(next));
                }
                send(None);
            });
        })
        .build();
    let (options, values) = (
        seen_by_an_effect(move || with_none.get()),
        seen_by_an_effect(move || with_first.get()),
    );
    settle_until(&mut harness, || {
        with_none.is_finished() && with_first.is_finished()
    });
    assert_eq!(
        *options.borrow(),
        std::iter::once(None)
            .chain(BURST.map(Some))
            .collect::<Vec<_>>()
    );
    assert_eq!(*values.borrow(), (0..=100).collect::<Vec<_>>());
}

/// Each fetch gives one value, so its burst is several fetches in a row.
#[test]
fn a_resource_on_the_apps_executor_shows_the_newest_fetch_of_a_row() {
    fn fetch<W: 'static>(
        wrap: fn(i32) -> W,
    ) -> impl Fn(futures::future::Ready<i32>, WriteSignal<W>, WriteSignal<bool>, ExtSendTrigger) + 'static
    {
        move |future, value, finished, trigger| {
            let send = hand_over(trigger, move |got| {
                value.set(wrap(got));
                finished.set(true);
            });
            on_the_pool(move || send(block_on(future)));
        }
    }

    let mut harness = window();
    let asked = RwSignal::new(1);
    let ask = move || asked.get();
    let answer = |asked: i32| futures::future::ready(asked * 10);
    let with_none = Resource::builder(ask, answer).executor(fetch(Some)).build();
    let with_first = Resource::builder(ask, answer)
        .executor(fetch(|got| got))
        .initial(0)
        .build();
    let by_key = Resource::builder(ask, answer)
        .key_fn(|asked| asked / 2)
        .executor(fetch(Some))
        .build();
    let by_key_with_first = Resource::builder(ask, answer)
        .initial(0)
        .key_fn(|asked| asked / 2)
        .executor(fetch(|got| got))
        .build();
    let read = move || {
        (
            with_none.get_untracked(),
            with_first.get_untracked(),
            by_key.get_untracked(),
            by_key_with_first.get_untracked(),
        )
    };
    assert_eq!(read(), (None, 0, None, 0));
    settle_until(&mut harness, || read() == (Some(10), 10, Some(10), 10));

    let seen = seen_by_an_effect(move || with_none.get());
    for next in 2..=5 {
        asked.set(next);
    }
    // 5 has the key of 4, which was fetched for it.
    settle_until(&mut harness, || read() == (Some(50), 50, Some(40), 40));
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(50) {
        harness.settle().unwrap();
    }
    assert_eq!(read(), (Some(50), 50, Some(40), 40), "it stays");
    assert_eq!(*seen.borrow(), [Some(10), Some(50)]);
}
