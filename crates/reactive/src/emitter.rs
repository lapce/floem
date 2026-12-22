use std::{cell::RefCell, fmt, marker::PhantomData, rc::Rc};

use crate::{
    place::{self, Place},
    read::SignalGet,
    runtime::{Delivery, RUNTIME, Runtime},
    signal::RwSignal,
};

type Handler<T> = Rc<Registered<T>>;

struct Registered<T> {
    handle: Box<dyn Fn(&T)>,
    place: Place,
}

/// The handlers registered, each a signal owned by the scope it registered in.
type Handlers<T> = Rc<RefCell<Vec<RwSignal<Handler<T>>>>>;

/// Delivers each value emitted to each live handler once, in emit order.
///
/// Unlike a signal, an emitter keeps no value and coalesces nothing: 100 emits in one batch
/// reach a handler as 100 calls, where 100 writes to a signal reach an effect reading it once.
/// Handlers are callbacks, not effects, so a signal read inside one subscribes nothing.
///
/// An emit outside any batch or effect run delivers before it returns. Inside one, it is queued
/// with the effects that writes queue, in the order they were caused, and delivered when the
/// outermost batch or run ends, or at [`Effect::flush`](crate::Effect::flush). A value emitted
/// by a handler is delivered after the value being delivered, to every handler. Delivering a
/// value holds the runtime as an effect run does: its handlers' writes and emits queue, the
/// effects they reach run after all of that value's handlers, and
/// [`Effect::flush`](crate::Effect::flush) inside a handler does nothing.
///
/// An emitter belongs to the scope current when it is made, and an emit after that scope is
/// disposed does nothing. A handler belongs to the scope current when it registers and stops
/// when that scope is disposed.
pub struct Emitter<T: 'static> {
    handlers: RwSignal<Handlers<T>>,
    ts: PhantomData<T>,
}

impl<T: 'static> Copy for Emitter<T> {}

impl<T: 'static> Clone for Emitter<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static> fmt::Debug for Emitter<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Emitter").finish_non_exhaustive()
    }
}

impl<T: 'static> Default for Emitter<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: 'static> Emitter<T> {
    /// An emitter owned by the current scope.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new() -> Self {
        Runtime::assert_ui_thread();
        Emitter {
            handlers: RwSignal::new(Rc::new(RefCell::new(Vec::new()))),
            ts: PhantomData,
        }
    }

    /// Registers `handler`, owned by the current scope, for the values emitted from now on.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn on(&self, handler: impl Fn(&T) + 'static) {
        Runtime::assert_ui_thread();
        let Some(handlers) = self.handlers.try_get_untracked() else {
            return;
        };
        let handler: Handler<T> = Rc::new(Registered {
            handle: Box::new(handler),
            place: place::place(),
        });
        handlers.borrow_mut().push(RwSignal::new(handler));
    }

    /// Delivers `value` to the handlers registered now, before returning outside any batch or
    /// run, and at the end of the outermost one or the next flush inside one.
    pub fn emit(&self, value: T) {
        Runtime::assert_ui_thread();
        let Some(handlers) = self.handlers.try_get_untracked() else {
            return;
        };
        let current: Vec<RwSignal<Handler<T>>> = {
            let mut handlers = handlers.borrow_mut();
            handlers.retain(|handler| handler.try_get_untracked().is_some());
            handlers.clone()
        };
        let emitted_in = place::place();
        let deliver = move || {
            for handler in &current {
                if let Some(handler) = handler.try_get_untracked() {
                    let place = match handler.place {
                        place @ Place::In(_) => place,
                        _ => emitted_in,
                    };
                    place::run_at(place, || (handler.handle)(&value));
                }
            }
        };
        let delivery = Delivery {
            deliver: Box::new(deliver),
            #[cfg(debug_assertions)]
            emitter: self.handlers.id().created_at(),
        };
        Runtime::hold(|| RUNTIME.with(|runtime| runtime.queue_delivery(delivery)));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::Emitter;
    use crate::{Effect, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate};

    type Log = Rc<RefCell<Vec<u32>>>;

    fn logging(emitter: Emitter<u32>) -> Log {
        let log = Log::default();
        emitter.on({
            let log = log.clone();
            move |v| log.borrow_mut().push(*v)
        });
        log
    }

    #[derive(Clone)]
    enum Op {
        Emit,
        Register { reemit: bool },
        Dispose(usize),
        Batch(Vec<Op>),
        InEffect(Vec<Op>),
        Flush,
    }

    /// What a program did, in the order it happened: each value emitted, and for each handler
    /// how many values had been emitted when it registered and when it was disposed.
    struct Program {
        emitter: Emitter<u32>,
        emitted: RefCell<Vec<u32>>,
        handlers: RefCell<Vec<Registered>>,
    }

    /// A handler's scope, what it saw, and how many values had been emitted when it registered
    /// and when it was disposed.
    struct Registered {
        scope: Scope,
        log: Log,
        from: usize,
        to: Option<usize>,
    }

    /// Values a handler emits again are offset by this, and not emitted a third time.
    const REEMITTED: u32 = 1_000_000;

    impl Program {
        fn emit(&self, value: u32) {
            self.emitted.borrow_mut().push(value);
            self.emitter.emit(value);
        }

        fn run(self: &Rc<Self>, ops: &[Op]) {
            for op in ops {
                match op {
                    Op::Emit => {
                        let value = self.emitted.borrow().len() as u32;
                        self.emit(value);
                    }
                    Op::Register { reemit } => {
                        let scope = Scope::new();
                        let log = Log::default();
                        let at = self.emitted.borrow().len();
                        self.handlers.borrow_mut().push(Registered {
                            scope,
                            log: log.clone(),
                            from: at,
                            to: None,
                        });
                        let program = Rc::downgrade(self);
                        let reemit = *reemit;
                        scope.enter(|| {
                            self.emitter.on(move |v| {
                                log.borrow_mut().push(*v);
                                if reemit
                                    && *v < REEMITTED
                                    && let Some(program) = program.upgrade()
                                {
                                    program.emit(*v + REEMITTED);
                                    Effect::flush();
                                }
                            })
                        });
                    }
                    Op::Dispose(i) => {
                        let mut handlers = self.handlers.borrow_mut();
                        if !handlers.is_empty() {
                            let n = handlers.len();
                            let handler = &mut handlers[i % n];
                            if handler.to.is_none() {
                                handler.to = Some(self.emitted.borrow().len());
                                let scope = handler.scope;
                                drop(handlers);
                                scope.dispose();
                            }
                        }
                    }
                    Op::Flush => Effect::flush(),
                    Op::Batch(ops) => Effect::batch(|| self.run(ops)),
                    Op::InEffect(ops) => {
                        let program = self.clone();
                        let ops = ops.clone();
                        Scope::new().enter(|| {
                            Effect::new(move |ran: Option<()>| {
                                if ran.is_none() {
                                    program.run(&ops);
                                }
                            })
                        });
                    }
                }
            }
        }
    }

    struct XorShift(u64);
    impl XorShift {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }

    /// A random program. Disposals happen only at the top level, where every earlier emit has
    /// been delivered, so what a handler should see is the values emitted between its
    /// registration and its disposal.
    fn generate(rng: &mut XorShift, depth: u32, top: bool) -> Vec<Op> {
        (0..rng.below(8))
            .map(|_| match rng.below(if depth < 3 { 7 } else { 4 }) {
                0 | 1 => Op::Emit,
                6 => Op::Flush,
                2 => Op::Register {
                    reemit: rng.below(3) == 0,
                },
                3 if top => Op::Dispose(rng.below(16) as usize),
                3 => Op::Emit,
                4 => Op::Batch(generate(rng, depth + 1, false)),
                _ => Op::InEffect(generate(rng, depth + 1, false)),
            })
            .collect()
    }

    #[test]
    fn each_handler_sees_every_value_emitted_while_it_is_registered_in_emit_order() {
        for seed in 1..=1000u64 {
            let mut rng = XorShift(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let ops = generate(&mut rng, 0, true);
            let program = Rc::new(Program {
                emitter: Emitter::new(),
                emitted: RefCell::default(),
                handlers: RefCell::default(),
            });
            program.run(&ops);
            let emitted = program.emitted.borrow();
            for (i, handler) in program.handlers.borrow().iter().enumerate() {
                let expected = &emitted[handler.from..handler.to.unwrap_or(emitted.len())];
                assert_eq!(*handler.log.borrow(), expected, "seed {seed}, handler {i}");
            }
        }
    }

    #[test]
    fn a_hundred_emits_in_one_batch_reach_a_handler_as_a_hundred_values() {
        let emitter = Emitter::new();
        let log = logging(emitter);
        let signal = RwSignal::new(0);
        let runs = Rc::new(Cell::new(0));
        Effect::new({
            let runs = runs.clone();
            move |_| {
                signal.track();
                runs.set(runs.get() + 1);
            }
        });
        Effect::batch(|| {
            for v in 0..100 {
                emitter.emit(v);
                signal.set(v);
            }
        });
        assert_eq!(*log.borrow(), (0..100).collect::<Vec<_>>());
        assert_eq!(
            runs.get(),
            2,
            "the effect ran first, then once for the batch's writes"
        );
    }

    #[test]
    fn a_handler_that_reads_a_signal_is_not_called_when_it_changes() {
        let emitter = Emitter::new();
        let signal = RwSignal::new(0);
        let calls = Rc::new(Cell::new(0));
        emitter.on({
            let calls = calls.clone();
            move |_: &u32| {
                signal.get();
                calls.set(calls.get() + 1);
            }
        });
        emitter.emit(1);
        signal.set(5);
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn outside_a_batch_an_emit_delivers_before_it_returns() {
        let emitter = Emitter::new();
        let log = logging(emitter);
        emitter.emit(1);
        assert_eq!(*log.borrow(), [1]);
    }

    #[test]
    fn in_an_effect_run_an_emit_delivers_after_the_run_ends() {
        let emitter = Emitter::new();
        let log = logging(emitter);
        let seen_in_run = Rc::new(Cell::new(None));
        Effect::new({
            let log = log.clone();
            let seen_in_run = seen_in_run.clone();
            move |_| {
                emitter.emit(1);
                seen_in_run.set(Some(log.borrow().len()));
            }
        });
        assert_eq!(
            seen_in_run.get(),
            Some(0),
            "nothing delivered inside the run"
        );
        assert_eq!(*log.borrow(), [1]);
    }

    #[test]
    fn in_nested_batches_an_emit_delivers_at_the_end_of_the_outermost() {
        let emitter = Emitter::new();
        let log = logging(emitter);
        Effect::batch(|| {
            Effect::batch(|| emitter.emit(1));
            assert!(log.borrow().is_empty(), "after the inner batch");
        });
        assert_eq!(*log.borrow(), [1]);
    }

    #[test]
    fn a_flush_inside_a_batch_delivers_queued_emits() {
        let emitter = Emitter::new();
        let log = logging(emitter);
        Effect::batch(|| {
            emitter.emit(1);
            Effect::flush();
            assert_eq!(*log.borrow(), [1], "after the flush");
        });
    }

    #[test]
    fn in_a_batch_effects_and_handlers_run_in_the_order_their_writes_and_emits_were_made() {
        let emitter = Emitter::new();
        let order = Rc::new(RefCell::new(Vec::new()));
        let before = RwSignal::new(0);
        let after = RwSignal::new(0);
        for (name, signal) in [("before", before), ("after", after)] {
            let order = order.clone();
            Effect::new(move |ran: Option<()>| {
                signal.track();
                if ran.is_some() {
                    order.borrow_mut().push(name);
                }
            });
        }
        emitter.on({
            let order = order.clone();
            move |_: &u32| order.borrow_mut().push("handler")
        });
        Effect::batch(|| {
            before.set(1);
            emitter.emit(1);
            after.set(1);
        });
        assert_eq!(*order.borrow(), ["before", "handler", "after"]);
    }

    #[test]
    fn a_write_after_an_inner_batchs_emit_runs_its_effect_after_the_handler() {
        let emitter = Emitter::new();
        let order = Rc::new(RefCell::new(Vec::new()));
        let after = RwSignal::new(0);
        Effect::new({
            let order = order.clone();
            move |ran: Option<()>| {
                after.track();
                if ran.is_some() {
                    order.borrow_mut().push("effect");
                }
            }
        });
        emitter.on({
            let order = order.clone();
            move |_: &u32| order.borrow_mut().push("handler")
        });
        Effect::batch(|| {
            Effect::batch(|| emitter.emit(1));
            after.set(1);
        });
        assert_eq!(*order.borrow(), ["handler", "effect"]);
    }

    #[test]
    fn an_effect_reading_two_signals_a_handler_writes_runs_once_after_it() {
        let emitter = Emitter::new();
        let a = RwSignal::new(0);
        let b = RwSignal::new(0);
        let seen = Rc::new(RefCell::new(Vec::new()));
        Effect::new({
            let seen = seen.clone();
            move |_| seen.borrow_mut().push((a.get(), b.get()))
        });
        emitter.on(move |v: &u32| {
            a.set(*v);
            b.set(*v);
        });
        seen.borrow_mut().clear();
        emitter.emit(1);
        assert_eq!(*seen.borrow(), [(1, 1)]);
    }

    #[test]
    fn a_flush_called_by_a_handler_delivers_nothing() {
        let emitter = Emitter::new();
        let first = Log::default();
        emitter.on({
            let first = first.clone();
            move |v: &u32| {
                first.borrow_mut().push(*v);
                if *v == 1 {
                    emitter.emit(2);
                    Effect::flush();
                }
            }
        });
        let second = logging(emitter);
        Effect::batch(|| {
            emitter.emit(1);
            Effect::flush();
        });
        assert_eq!(*first.borrow(), [1, 2], "first handler");
        assert_eq!(*second.borrow(), [1, 2], "second handler");
    }

    #[test]
    fn a_handlers_write_runs_its_effect_in_the_same_flush() {
        let emitter = Emitter::new();
        let signal = RwSignal::new(0);
        let seen = Rc::new(Cell::new(0));
        Effect::new({
            let seen = seen.clone();
            move |_| seen.set(signal.get())
        });
        emitter.on(move |v: &i32| signal.set(*v));
        Effect::batch(|| {
            emitter.emit(7);
            Effect::flush();
            assert_eq!(seen.get(), 7, "after the flush");
        });
    }

    #[test]
    fn an_effects_emit_reaches_handlers_in_the_same_flush() {
        let emitter = Emitter::new();
        let log = logging(emitter);
        let signal = RwSignal::new(0);
        Effect::new(move |ran: Option<()>| {
            let v = signal.get();
            if ran.is_some() {
                emitter.emit(v);
            }
        });
        Effect::batch(|| {
            signal.set(3);
            Effect::flush();
            assert_eq!(*log.borrow(), [3], "after the flush");
        });
    }

    #[test]
    fn disposing_a_handlers_scope_stops_it() {
        let emitter = Emitter::new();
        let scope = Scope::new();
        let log = scope.enter(|| logging(emitter));
        emitter.emit(1);
        scope.dispose();
        emitter.emit(2);
        assert_eq!(*log.borrow(), [1]);
    }

    #[test]
    fn an_emit_on_a_disposed_emitter_does_nothing() {
        let scope = Scope::new();
        let emitter = scope.enter(Emitter::new);
        let log = logging(emitter);
        scope.dispose();
        emitter.emit(1);
        emitter.on(|_: &u32| {});
        assert!(log.borrow().is_empty());
    }
}
