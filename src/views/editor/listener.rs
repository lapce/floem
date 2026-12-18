use std::cell::RefCell;
use std::rc::Rc;

use floem_reactive::{Effect, Emitter, RwSignal, Scope, SignalGet};

/// A listener that receives 'events' from the outside and runs its handlers on each.
///
/// Every value sent reaches every handler that exists when it is sent, once and in send order,
/// including values sent in one `Effect::batch` or one effect run. It is an [`Emitter`]: its
/// handlers are callbacks, so a signal read in one subscribes nothing. Inside a run they run
/// after it ends; inside a batch and outside any run, `send` flushes, so they run before it
/// returns, along with the effects queued so far; outside both, before `send` returns. A handler
/// added later runs once with the last value sent before it, before `listen` returns and held as
/// an effect run is, then gets every later value.
///
/// A plain signal holding the last value is not a listener: sends that share a batch or a run
/// reach its readers as the last one alone.
///
/// Copied/Cloned listeners refer to the same listener.
#[derive(Debug)]
pub struct Listener<T: 'static> {
    cx: Scope,
    emitter: Emitter<Rc<T>>,
    last: RwSignal<Rc<RefCell<Option<Rc<T>>>>>,
}

impl<T: Clone + 'static> Listener<T> {
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(cx: Scope, on_val: impl Fn(T) + 'static) -> Listener<T> {
        let listener = Self::new_empty(cx);
        listener.listen(on_val);
        listener
    }

    /// Construct a listener when you can't yet give it a callback.
    ///
    /// Call `listen` to set a callback.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_empty(cx: Scope) -> Listener<T> {
        cx.enter(|| Listener {
            cx,
            emitter: Emitter::new(),
            last: RwSignal::new(Rc::new(RefCell::new(None))),
        })
    }

    pub fn scope(&self) -> Scope {
        self.cx
    }

    /// Listen for values sent to this listener.
    pub fn listen(self, on_val: impl Fn(T) + 'static) {
        self.listen_with(self.cx, on_val)
    }

    /// Listen for values sent to this listener.
    ///
    /// The handler belongs to `cx` and stops when it is disposed.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn listen_with(self, cx: Scope, on_val: impl Fn(T) + 'static) {
        let last = self
            .last
            .try_get_untracked()
            .and_then(|last| last.borrow().clone());
        let on_val = Rc::new(on_val);
        cx.enter(|| {
            let on_val = on_val.clone();
            self.emitter.on(move |v: &Rc<T>| on_val(T::clone(v)));
        });
        if let Some(last) = last {
            let replay_scope = cx.create_child();
            replay_scope.enter(|| {
                Effect::new(move |_| Effect::untrack(|| on_val(T::clone(&last))));
            });
            replay_scope.dispose();
        }
    }

    /// Send a value to the listener.
    pub fn send(&self, v: T) {
        let Some(last) = self.last.try_get_untracked() else {
            return;
        };
        let v = Rc::new(v);
        *last.borrow_mut() = Some(v.clone());
        self.emitter.emit(v);
        Effect::flush();
    }
}

impl<T: 'static> Copy for Listener<T> {}

impl<T: 'static> Clone for Listener<T> {
    fn clone(&self) -> Self {
        *self
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use floem_reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate};

    use super::Listener;

    type Log = Rc<RefCell<Vec<u32>>>;

    /// A listener with two handlers, each logging what it gets.
    fn two_handlers() -> (Listener<u32>, Log, Log) {
        let (first, second) = (Log::default(), Log::default());
        let listener = Listener::new(Scope::new(), {
            let first = first.clone();
            move |v| first.borrow_mut().push(v)
        });
        listener.listen({
            let second = second.clone();
            move |v| second.borrow_mut().push(v)
        });
        (listener, first, second)
    }

    #[test]
    fn values_sent_in_one_batch_reach_every_handler_in_order() {
        let (listener, first, second) = two_handlers();
        Effect::batch(|| {
            for v in 0..150 {
                listener.send(v);
            }
        });
        let all: Vec<u32> = (0..150).collect();
        assert_eq!(*first.borrow(), all, "first handler");
        assert_eq!(*second.borrow(), all, "second handler");
    }

    #[test]
    fn values_sent_in_one_effect_run_reach_every_handler_in_order() {
        let (listener, first, second) = two_handlers();
        let go = RwSignal::new(false);
        Effect::new(move |_| {
            if go.get() {
                for v in 1..=3 {
                    listener.send(v);
                }
            }
        });
        go.set(true);
        assert_eq!(*first.borrow(), [1, 2, 3], "first handler");
        assert_eq!(*second.borrow(), [1, 2, 3], "second handler");
    }

    #[test]
    fn a_value_sent_outside_a_batch_reaches_every_handler_before_send_returns() {
        let (listener, first, second) = two_handlers();
        for v in 1..=3 {
            listener.send(v);
            assert_eq!(first.borrow().last(), Some(&v), "first handler");
            assert_eq!(second.borrow().last(), Some(&v), "second handler");
        }
        assert_eq!(*first.borrow(), [1, 2, 3]);
        assert_eq!(*second.borrow(), [1, 2, 3]);
    }

    #[test]
    fn a_value_sent_in_a_batch_reaches_every_handler_before_send_returns() {
        let (listener, first, second) = two_handlers();
        Effect::batch(|| {
            for v in 1..=3 {
                listener.send(v);
                assert_eq!(first.borrow().last(), Some(&v), "first handler");
                assert_eq!(second.borrow().last(), Some(&v), "second handler");
            }
        });
        assert_eq!(*first.borrow(), [1, 2, 3]);
        assert_eq!(*second.borrow(), [1, 2, 3]);
    }

    #[test]
    fn in_a_batch_a_write_after_a_send_lands_after_the_handlers_write() {
        let focus = RwSignal::new("none");
        let listener = Listener::new(Scope::new(), move |_: u32| focus.set("handler"));
        Effect::batch(|| {
            listener.send(1);
            focus.set("callback");
        });
        assert_eq!(focus.get_untracked(), "callback");
    }

    #[test]
    fn a_send_after_the_listeners_scope_is_disposed_does_nothing() {
        let cx = Scope::new();
        let got = Log::default();
        let listener = Listener::new(cx, {
            let got = got.clone();
            move |v| got.borrow_mut().push(v)
        });
        listener.send(1);
        cx.dispose();
        listener.send(2);
        assert_eq!(*got.borrow(), [1]);
    }

    #[test]
    fn a_handler_added_later_runs_once_with_the_last_value_then_gets_the_next() {
        let listener = Listener::new_empty(Scope::new());
        listener.send(1);
        listener.send(2);
        let got = Log::default();
        listener.listen({
            let got = got.clone();
            move |v| got.borrow_mut().push(v)
        });
        assert_eq!(*got.borrow(), [2], "added after two sends");
        listener.send(3);
        assert_eq!(*got.borrow(), [2, 3]);
    }

    /// A value that counts its drops.
    #[derive(Clone)]
    struct Counted(Rc<Cell<u32>>);

    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn with_no_handler_only_the_last_value_is_kept() {
        let listener = Listener::new_empty(Scope::new());
        let drops = Rc::new(Cell::new(0));
        for _ in 0..1000 {
            listener.send(Counted(drops.clone()));
        }
        assert_eq!(drops.get(), 999);
    }

    #[test]
    fn once_a_handlers_scope_is_disposed_it_runs_nothing_and_only_the_last_value_is_kept() {
        let listener = Listener::new_empty(Scope::new());
        let handler_scope = Scope::new();
        let runs = Rc::new(Cell::new(0));
        listener.listen_with(handler_scope, {
            let runs = runs.clone();
            move |_: Counted| runs.set(runs.get() + 1)
        });
        handler_scope.dispose();
        let drops = Rc::new(Cell::new(0));
        for _ in 0..1000 {
            listener.send(Counted(drops.clone()));
        }
        assert_eq!(runs.get(), 0, "a disposed handler runs nothing");
        assert_eq!(drops.get(), 999);
    }

    #[test]
    fn a_handler_whose_scope_is_disposed_stops_holding_values_for_the_others() {
        let listener = Listener::new_empty(Scope::new());
        let handler_scope = Scope::new();
        listener.listen_with(handler_scope, |_: Counted| {});
        let drops = Rc::new(Cell::new(0));
        let go = RwSignal::new(false);
        Effect::new({
            let drops = drops.clone();
            move |_| {
                if go.get() {
                    for _ in 0..10 {
                        listener.send(Counted(drops.clone()));
                    }
                    handler_scope.dispose();
                }
            }
        });
        go.set(true);
        listener.send(Counted(Rc::new(Cell::new(0))));
        assert_eq!(
            drops.get(),
            10,
            "the values the disposed handler never ran are dropped"
        );
    }

    #[test]
    fn a_value_sent_from_a_handler_reaches_it_after_the_current_one() {
        let got = Log::default();
        let listener = Listener::new_empty(Scope::new());
        listener.listen({
            let got = got.clone();
            move |v: u32| {
                got.borrow_mut().push(v);
                if v == 1 {
                    listener.send(2);
                }
            }
        });
        listener.send(1);
        assert_eq!(*got.borrow(), [1, 2]);
    }

    #[test]
    fn a_handler_added_while_another_has_values_queued_starts_at_the_last_one_sent() {
        let first = Log::default();
        let listener = Listener::new(Scope::new(), {
            let first = first.clone();
            move |v| first.borrow_mut().push(v)
        });
        let second = Log::default();
        Effect::batch(|| {
            listener.send(1);
            listener.send(2);
            listener.listen({
                let second = second.clone();
                move |v| second.borrow_mut().push(v)
            });
            listener.send(3);
        });
        assert_eq!(*first.borrow(), [1, 2, 3], "first handler");
        assert_eq!(*second.borrow(), [2, 3], "second handler");
    }

    #[test]
    fn a_handler_runs_once_per_value_whatever_signals_it_reads() {
        let other = RwSignal::new(0);
        let got = Rc::new(RefCell::new(Vec::new()));
        let listener = Listener::new(Scope::new(), {
            let got = got.clone();
            move |v: u32| got.borrow_mut().push((v, other.get()))
        });
        listener.send(1);
        other.set(5);
        other.set(6);
        assert_eq!(*got.borrow(), [(1, 0)]);
    }

    #[test]
    fn a_handler_that_disposes_its_scope_runs_none_of_the_values_queued_behind() {
        let listener = Listener::new_empty(Scope::new());
        let handler_scope = Scope::new();
        let got = Log::default();
        listener.listen_with(handler_scope, {
            let got = got.clone();
            move |v: u32| {
                got.borrow_mut().push(v);
                if v == 1 {
                    handler_scope.dispose();
                }
            }
        });
        Effect::batch(|| {
            listener.send(1);
            listener.send(2);
        });
        listener.send(3);
        assert_eq!(*got.borrow(), [1]);
    }

    /// A value that counts how many copies of it are alive.
    struct Live(Rc<Cell<i32>>);

    impl Live {
        fn new(count: &Rc<Cell<i32>>) -> Live {
            count.set(count.get() + 1);
            Live(count.clone())
        }
    }

    impl Clone for Live {
        fn clone(&self) -> Live {
            Live::new(&self.0)
        }
    }

    impl Drop for Live {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }

    #[test]
    fn after_a_batch_its_live_handler_has_run_the_listener_holds_one_value() {
        let listener = Listener::new(Scope::new(), |_: Live| {});
        let live = Rc::new(Cell::new(0));
        Effect::batch(|| {
            for _ in 0..1000 {
                listener.send(Live::new(&live));
            }
        });
        assert_eq!(live.get(), 1);
    }

    /// A listener whose first handler sends 2 on receiving 1, and whose second logs.
    fn one_handler_sending_from_another() -> (Listener<u32>, Log, Log) {
        let (first, second) = (Log::default(), Log::default());
        let listener = Listener::new_empty(Scope::new());
        listener.listen({
            let first = first.clone();
            move |v: u32| {
                first.borrow_mut().push(v);
                if v == 1 {
                    listener.send(2);
                }
            }
        });
        listener.listen({
            let second = second.clone();
            move |v: u32| second.borrow_mut().push(v)
        });
        (listener, first, second)
    }

    #[test]
    fn a_send_from_one_handler_reaches_the_other_after_the_current_value() {
        let (listener, first, second) = one_handler_sending_from_another();
        listener.send(1);
        assert_eq!(*first.borrow(), [1, 2], "first handler");
        assert_eq!(*second.borrow(), [1, 2], "second handler");
    }

    #[test]
    fn in_a_batch_a_send_from_one_handler_reaches_the_other_after_the_current_value() {
        let (listener, first, second) = one_handler_sending_from_another();
        Effect::batch(|| listener.send(1));
        assert_eq!(*first.borrow(), [1, 2], "first handler");
        assert_eq!(*second.borrow(), [1, 2], "second handler");
    }

    #[test]
    fn a_late_handlers_replay_writes_reach_an_effect_once_after_it() {
        let a = RwSignal::new(0u32);
        let b = RwSignal::new(0u32);
        let seen = Rc::new(RefCell::new(Vec::new()));
        Effect::new({
            let seen = seen.clone();
            move |_| seen.borrow_mut().push((a.get(), b.get()))
        });
        let listener = Listener::new_empty(Scope::new());
        listener.send(1);
        seen.borrow_mut().clear();
        listener.listen(move |v: u32| {
            a.set(v);
            b.set(v);
        });
        assert_eq!(*seen.borrow(), [(1, 1)]);
    }

    #[test]
    fn a_late_handler_sending_from_its_replay_gets_the_new_value_after_it() {
        let got = Rc::new(RefCell::new(Vec::new()));
        let listener = Listener::new_empty(Scope::new());
        listener.send(1);
        listener.listen({
            let got = got.clone();
            move |v: u32| {
                got.borrow_mut().push(format!("start {v}"));
                if v == 1 {
                    listener.send(2);
                }
                got.borrow_mut().push(format!("end {v}"));
            }
        });
        assert_eq!(*got.borrow(), ["start 1", "end 1", "start 2", "end 2"]);
    }

    #[test]
    fn a_late_handler_added_in_an_effect_subscribes_the_effect_to_nothing_it_reads() {
        let listener = Listener::new_empty(Scope::new());
        listener.send(1);
        let other = RwSignal::new(0);
        let got = Rc::new(RefCell::new(Vec::new()));
        let runs = Rc::new(Cell::new(0));
        Effect::new({
            let got = got.clone();
            let runs = runs.clone();
            move |_| {
                runs.set(runs.get() + 1);
                if runs.get() == 1 {
                    let got = got.clone();
                    listener.listen(move |v: u32| got.borrow_mut().push((v, other.get())));
                }
            }
        });
        assert_eq!(*got.borrow(), [(1, 0)], "the replay ran once");
        other.set(5);
        assert_eq!(runs.get(), 1, "the effect read nothing through the replay");
        assert_eq!(*got.borrow(), [(1, 0)]);
    }

    #[test]
    fn in_a_batch_a_late_handler_gets_the_last_value_before_listen_returns() {
        let listener = Listener::new_empty(Scope::new());
        listener.send(1);
        let got = Log::default();
        Effect::batch(|| {
            listener.listen({
                let got = got.clone();
                move |v| got.borrow_mut().push(v)
            });
            assert_eq!(*got.borrow(), [1]);
        });
        assert_eq!(*got.borrow(), [1]);
    }

    #[test]
    fn in_an_effect_run_a_late_handler_gets_the_last_value_before_listen_returns() {
        let listener = Listener::new_empty(Scope::new());
        listener.send(1);
        let got = Log::default();
        let at_return = Rc::new(RefCell::new(None));
        Effect::new({
            let got = got.clone();
            let at_return = at_return.clone();
            move |ran: Option<()>| {
                if ran.is_none() {
                    listener.listen({
                        let got = got.clone();
                        move |v: u32| got.borrow_mut().push(v)
                    });
                    *at_return.borrow_mut() = Some(got.borrow().clone());
                }
            }
        });
        assert_eq!(*got.borrow(), [1], "after the run");
        assert_eq!(*at_return.borrow(), Some(vec![1]), "when listen returned");
    }

    #[test]
    fn in_a_batch_listen_runs_no_other_queued_effect() {
        let listener = Listener::new_empty(Scope::new());
        listener.send(1);
        let signal = RwSignal::new(0u32);
        let runs = Rc::new(Cell::new(0));
        Effect::new({
            let runs = runs.clone();
            move |_| {
                signal.get();
                runs.set(runs.get() + 1);
            }
        });
        let at_return = Rc::new(Cell::new(0));
        Effect::batch(|| {
            signal.set(1);
            listener.listen(|_: u32| {});
            at_return.set(runs.get());
        });
        assert_eq!(
            at_return.get(),
            1,
            "the effect's runs when listen returned, inside the batch"
        );
        assert_eq!(runs.get(), 2, "after the batch");
    }

    #[test]
    fn a_late_handler_that_reads_and_writes_a_signal_runs_once() {
        let listener = Listener::new_empty(Scope::new());
        listener.send(1);
        let counter = RwSignal::new(0u32);
        let calls = Rc::new(Cell::new(0));
        listener.listen({
            let calls = calls.clone();
            move |v: u32| {
                calls.set(calls.get() + 1);
                let n = counter.get();
                counter.set(n + v);
            }
        });
        assert_eq!((calls.get(), counter.get_untracked()), (1, 1));
    }
}
