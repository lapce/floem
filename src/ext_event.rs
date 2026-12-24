//! The old names of what is now in [`floem::reactive`](crate::reactive).

use std::{collections::VecDeque, sync::Arc};

use floem_reactive::{ExtSendTrigger, Scope, SignalUpdate, WriteSignal};
use parking_lot::Mutex;

#[cfg(feature = "crossbeam")]
use crossbeam::channel::Receiver;
#[cfg(not(feature = "crossbeam"))]
use std::sync::mpsc::Receiver;

/// [`floem::reactive::register_ext_trigger`](floem_reactive::register_ext_trigger).
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `floem::reactive::register_ext_trigger`")]
pub fn register_ext_trigger(trigger: ExtSendTrigger) {
    floem_reactive::register_ext_trigger(trigger);
}

/// [`Scope::create_sender`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Scope::create_sender`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn create_ext_action<T: Send + 'static>(
    cx: Scope,
    action: impl FnOnce(T) + 'static,
) -> impl FnOnce(T) {
    cx.create_sender(action)
}

/// Writes each value received on `rx` to `writer`, each in its own delivery, in arrival order,
/// after the signal's readers have run for the one before, until the channel ends.
#[doc(hidden)]
#[deprecated(
    since = "0.3.0",
    note = "use `ChannelSignal::new`, which makes its signal and ends with the scope that is current when it is made"
)]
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
                        floem_reactive::register_ext_trigger(trigger);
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
            floem_reactive::register_ext_trigger(trigger);
        }
        data.lock().push_back(None);
        floem_reactive::register_ext_trigger(trigger);
    });
}

#[cfg(test)]
#[allow(deprecated)]
mod tests {
    use std::{cell::RefCell, rc::Rc, sync::Arc};

    use floem_reactive::{Effect, RwSignal, SignalGet, deliveries};

    use super::*;
    use crate::{reactive::ChannelSignal, view::ViewId, window::current::current_root};

    #[test]
    fn an_ext_action_does_what_a_sender_does() {
        let window = ViewId::new_root();
        crate::window::current::set_or_unset(Some(window));
        let log = Rc::new(RefCell::new(Vec::new()));
        let note = || {
            let log = log.clone();
            move |value: Arc<i32>| log.borrow_mut().push((*value, current_root()))
        };
        let (old_scope, new_scope) = (Scope::new(), Scope::new());
        let (old, new) = (
            create_ext_action(old_scope, note()),
            new_scope.create_sender(note()),
        );
        let (late_old, late_new) = (
            create_ext_action(old_scope, note()),
            new_scope.create_sender(note()),
        );
        crate::window::current::set_or_unset(None);

        std::thread::spawn(move || {
            old(Arc::new(1));
            new(Arc::new(1));
        })
        .join()
        .unwrap();
        deliveries::run();
        assert_eq!(*log.borrow(), [(1, Some(window)); 2]);

        let value = Arc::new(2);
        old_scope.dispose();
        new_scope.dispose();
        late_old(value.clone());
        late_new(value.clone());
        deliveries::run();
        assert_eq!(log.borrow().len(), 2, "their scopes have gone");
        assert_eq!(Arc::strong_count(&value), 1);
    }

    #[test]
    fn a_signal_written_from_a_channel_reads_as_a_channel_signal_does() {
        #[cfg(not(feature = "crossbeam"))]
        let channel = std::sync::mpsc::channel;
        #[cfg(feature = "crossbeam")]
        let channel = crossbeam::channel::unbounded;
        let ((to_old, old), (to_new, new)) = (channel(), channel());
        for value in 1..=3 {
            to_old.send(value).unwrap();
            to_new.send(value).unwrap();
        }
        drop((to_old, to_new));
        let written = RwSignal::new(None);
        update_signal_from_channel(written.write_only(), old);
        let made = ChannelSignal::new(new);
        let seen = [(); 2].map(|()| Rc::new(RefCell::new(Vec::new())));
        let [old_seen, new_seen] = seen.clone();
        Effect::new(move |_| old_seen.borrow_mut().push(written.get()));
        Effect::new(move |_| new_seen.borrow_mut().push(made.get()));
        while seen
            .iter()
            .any(|seen| seen.borrow().last() != Some(&Some(3)))
        {
            deliveries::run();
            std::thread::yield_now();
        }
        for seen in seen {
            assert_eq!(*seen.borrow(), [None, Some(1), Some(2), Some(3)]);
        }
    }
}
