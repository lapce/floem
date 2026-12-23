//! Signals, what runs when they change, and values from other threads.
//!
//! A value from another thread comes through [`Scope::create_sender`], the values of a channel
//! or a stream through a [`ChannelSignal`] or a [`StreamSignal`], and what a future gives through
//! a [`FutureSignal`], or a [`Resource`] that asks again when what it was asked with changes. A
//! value any thread reads and writes goes in an [`ArcRwSignal`].

mod channel_signal;
mod common;
mod future_signal;
mod resource;
mod stream_signal;

pub use channel_signal::{ChannelSignal, ChannelSignalBuilder};
#[doc(hidden)]
pub use common::*;
pub use common::{BlockingReceiver, ChannelClosed, PollableReceiver};
#[doc(inline)]
pub use floem_reactive::*;
pub use future_signal::{FutureSignal, FutureSignalBuilder};
#[doc(hidden)]
pub use resource::{CustomKeyFn, DefaultHashKeyFn, NoMemoization, WithMemo};
pub use resource::{Resource, ResourceBuilder};
pub use stream_signal::{StreamSignal, StreamSignalBuilder};

/// What runs an app's event loop uses. A module of its own keeps it out of this module's docs.
#[doc(hidden)]
pub mod deliveries {
    pub use floem_reactive::deliveries::*;
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use floem_reactive::Scope;

    use crate::{
        view::ViewId,
        window::current::{current_root, set_or_unset},
    };
    use floem_reactive::deliveries;

    fn current_view() -> Option<ViewId> {
        current_root()
    }

    fn set_current(view: Option<ViewId>) {
        set_or_unset(view);
    }

    #[test]
    fn a_value_sent_to_a_handler_of_no_window_arrives_once_in_none() {
        let other = ViewId::new_root();
        set_current(None);
        let runs = Rc::new(Cell::new(0));
        let current_in_action = Rc::new(Cell::new(None));
        let send = {
            let runs = runs.clone();
            let current_in_action = current_in_action.clone();
            Scope::new().create_sender(move |value: u32| {
                runs.set(runs.get() + value);
                current_in_action.set(Some(current_view()));
            })
        };

        set_current(Some(other));
        send(1);
        deliveries::run();
        deliveries::run();

        assert_eq!(runs.get(), 1, "the action runs once");
        assert_eq!(
            current_in_action.get(),
            Some(None),
            "the action runs with no current view, though another was current when it fired"
        );
        assert_eq!(current_view(), Some(other), "the previous view is restored");
    }

    #[test]
    fn a_sent_value_arrives_in_the_window_its_sender_was_made_in() {
        let maker = ViewId::new_root();
        let other = ViewId::new_root();
        set_current(Some(maker));
        let current_in_action = Rc::new(Cell::new(None));
        let send = {
            let current_in_action = current_in_action.clone();
            Scope::new().create_sender(move |()| {
                current_in_action.set(current_view());
            })
        };

        set_current(Some(other));
        send(());
        deliveries::run();

        assert_eq!(
            current_in_action.get(),
            Some(maker),
            "the action runs with the maker's root current"
        );
        assert_eq!(current_view(), Some(other), "the previous view is restored");
    }

    #[test]
    fn a_senders_handler_writes_rerun_an_effect_once_with_both() {
        use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};
        use std::cell::RefCell;

        set_current(None);
        let (a, b) = (RwSignal::new(0), RwSignal::new(0));
        let log = Rc::new(RefCell::new(Vec::new()));
        Effect::new({
            let log = log.clone();
            move |_| log.borrow_mut().push((a.get(), b.get()))
        });
        let send = Scope::new().create_sender(move |()| {
            a.set(1);
            b.set(1);
        });
        send(());
        deliveries::run();
        assert_eq!(*log.borrow(), [(0, 0), (1, 1)]);
    }

    #[test]
    fn a_run_delivers_only_what_was_sent_to_its_own_thread() {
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
                Scope::new().create_sender(move |()| {
                    runs.set(runs.get() + 1);
                    maker_current.set(current_view() == Some(maker));
                })
            };
            send(());
            made_tx.send(()).unwrap();
            go_rx.recv().unwrap();
            deliveries::run();
            deliveries::run();
            (runs.get(), maker_current.get())
        });
        made_rx.recv().unwrap();
        deliveries::run();
        go_tx.send(()).unwrap();
        let (runs, maker_current) = maker_thread.join().unwrap();
        assert_eq!(runs, 1, "the action runs once, on the thread that made it");
        assert!(maker_current, "with its maker's root current");
    }

    #[test]
    fn a_delivery_that_writes_nothing_runs_no_effect() {
        use floem_reactive::Runtime;

        set_current(None);
        let runs = Rc::new(Cell::new(0));
        let send = {
            let runs = runs.clone();
            Scope::new().create_sender(move |()| runs.set(runs.get() + 1))
        };
        send(());
        Runtime::take_effect_runs();
        deliveries::run();
        assert_eq!(runs.get(), 1);
        assert_eq!(
            Runtime::take_effect_runs(),
            0,
            "effect runs during the delivery"
        );
    }

    #[test]
    #[allow(deprecated)]
    fn results_from_other_threads_are_delivered_in_order_each_ones_effects_first() {
        use crate::ext_event::update_signal_from_channel;
        use floem_reactive::{ArcRwSignal, Effect, RwSignal, SignalGet, SignalTrack, SignalUpdate};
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
            Scope::new().create_sender(move |()| {
                log();
                action_written.set(1);
            })
        };
        let (tx, rx) = std::sync::mpsc::sync_channel(0);
        update_signal_from_channel(channel_written.write_only(), rx);

        std::thread::spawn(move || send(())).join().unwrap();
        tx.send(1).unwrap();
        let start = std::time::Instant::now();
        while deliveries::waiting() < 2 {
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
            std::thread::yield_now();
        }
        std::thread::spawn(move || shared.set(1)).join().unwrap();
        assert_eq!(deliveries::waiting(), 3);

        deliveries::run();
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
        use floem_reactive::{Effect, ExtSendTrigger};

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
