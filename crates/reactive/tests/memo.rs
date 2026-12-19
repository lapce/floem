use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use floem_reactive::{
    Effect, Memo, Runtime, RwSignal, SignalGet, SignalTrack, SignalUpdate, SyncRwSignal, Trigger,
};

#[test]
fn a_memo_nothing_observes_recomputes_at_the_read_after_a_change() {
    let source = RwSignal::new(0);
    let calls = Rc::new(Cell::new(0));

    let memo = Memo::new({
        let calls = calls.clone();
        move |_| {
            calls.set(calls.get() + 1);
            source.get() * 2
        }
    });

    assert_eq!(calls.get(), 1, "initial compute runs once");

    source.set(1);
    Runtime::drain_pending_work();
    assert_eq!(calls.get(), 1, "no observer, so the write leaves it stale");
    assert_eq!(memo.get(), 2);
    assert_eq!(calls.get(), 2, "the read recomputes it");
    assert_eq!(memo.get(), 2);
    assert_eq!(calls.get(), 2, "get does not recompute when fresh");

    source.set(2);
    Runtime::drain_pending_work();
    assert_eq!(calls.get(), 2, "stale again");
    assert_eq!(memo.get(), 4);
    assert_eq!(calls.get(), 3, "recomputed at the read");
}

#[test]
fn memo_notifies_dependents_on_change_when_recomputed() {
    let source = RwSignal::new(0);
    let memo = Memo::new(move |_| source.get());
    let runs = Rc::new(Cell::new(0));

    Effect::new({
        let runs = runs.clone();
        move |_| {
            memo.track();
            memo.get();
            runs.set(runs.get() + 1);
        }
    });

    assert_eq!(runs.get(), 1, "effect runs once initially");

    source.set(1);
    Runtime::drain_pending_work();
    assert_eq!(runs.get(), 2, "effect reruns after memo recompute");

    source.set(2);
    Runtime::drain_pending_work();
    assert_eq!(runs.get(), 3, "effect reruns on each source change");
}

#[test]
fn memo_skips_notifications_when_value_unchanged() {
    let source = RwSignal::new(0);
    let memo = Memo::new(move |_| source.get());
    let runs = Rc::new(Cell::new(0));

    Effect::new({
        let runs = runs.clone();
        move |_| {
            memo.track();
            memo.get();
            runs.set(runs.get() + 1);
        }
    });

    assert_eq!(runs.get(), 1);

    source.set(0);
    Runtime::drain_pending_work();
    assert_eq!(runs.get(), 1, "unchanged value does not notify dependents");
}

#[test]
fn memo_skips_when_derived_value_equal_after_signal_update() {
    let source = RwSignal::new(0);
    let memo = Memo::new(move |_| source.get() % 2 == 0);
    let runs = Rc::new(Cell::new(0));

    Effect::new({
        let runs = runs.clone();
        move |_| {
            memo.track();
            memo.get();
            runs.set(runs.get() + 1);
        }
    });

    assert_eq!(runs.get(), 1);

    source.set(2); // signal changed, derived parity is still even
    Runtime::drain_pending_work();
    assert_eq!(
        runs.get(),
        1,
        "memo should not notify when derived value stays equal"
    );
}

#[test]
fn memo_notifies_when_derived_value_changes_after_signal_update() {
    let source = RwSignal::new(0);
    let memo = Memo::new(move |_| source.get() % 2 == 0);
    let runs = Rc::new(Cell::new(0));

    Effect::new({
        let runs = runs.clone();
        move |_| {
            memo.track();
            memo.get();
            runs.set(runs.get() + 1);
        }
    });

    assert_eq!(runs.get(), 1);

    source.set(1); // parity flips to odd
    Runtime::drain_pending_work();
    assert_eq!(
        runs.get(),
        2,
        "memo should notify dependents when derived value changes"
    );
}

#[test]
fn memo_recomputes_before_dependents_use_value() {
    let source = RwSignal::new(0);
    let memo = Memo::new(move |_| source.get());
    let seen = Rc::new(RefCell::new(Vec::new()));

    Effect::new({
        let seen = seen.clone();
        move |_| {
            let value = source.get();
            let memo_value = memo.get();
            seen.borrow_mut().push((value, memo_value));
        }
    });

    assert_eq!(*seen.borrow(), vec![(0, 0)]);

    source.set(1);
    Runtime::drain_pending_work();
    assert_eq!(seen.borrow().last(), Some(&(1, 1)));

    source.set(2);
    Runtime::drain_pending_work();
    assert_eq!(seen.borrow().last(), Some(&(2, 2)));
    assert_eq!(seen.borrow().len(), 3);
}

#[test]
fn memo_stays_in_lockstep_with_signal_for_add_assign_updates() {
    let mut counter = RwSignal::new(0);
    let memo_runs = Rc::new(RefCell::new(Vec::new()));

    let memo = Memo::new({
        let memo_runs = memo_runs.clone();
        move |_| {
            let value = counter.get();
            memo_runs.borrow_mut().push(value);
            value
        }
    });

    let view_runs = Rc::new(RefCell::new(Vec::new()));
    Effect::new({
        let view_runs = view_runs.clone();
        move |_| {
            let value = counter.get();
            let memo_value = memo.get();
            view_runs.borrow_mut().push((value, memo_value));
        }
    });

    assert_eq!(*memo_runs.borrow(), vec![0]);
    assert_eq!(*view_runs.borrow(), vec![(0, 0)]);

    counter += 1;
    Runtime::drain_pending_work();
    counter += 1;
    Runtime::drain_pending_work();
    counter += 1;
    Runtime::drain_pending_work();

    assert_eq!(*memo_runs.borrow(), vec![0, 1, 2, 3]);
    assert_eq!(*view_runs.borrow(), vec![(0, 0), (1, 1), (2, 2), (3, 3)]);
}

#[test]
fn memo_high_priority_runs_before_normal_dependents() {
    let source = RwSignal::new(0);
    let log = Rc::new(RefCell::new(Vec::new()));

    let memo = Memo::new({
        let log = log.clone();
        move |_| {
            log.borrow_mut().push("memo");
            source.get()
        }
    });

    log.borrow_mut().clear();

    Effect::new({
        let log = log.clone();
        move |_| {
            let _ = source.get();
            let _ = memo.get();
            log.borrow_mut().push("effect");
        }
    });

    log.borrow_mut().clear();

    source.set(1);
    Runtime::drain_pending_work();

    assert_eq!(*log.borrow(), vec!["memo", "effect"]);
}

/// Counts each call of a memo's compute function.
fn counted(calls: &Rc<Cell<u32>>) -> impl Fn() + 'static {
    let calls = calls.clone();
    move || calls.set(calls.get() + 1)
}

#[test]
fn a_memo_read_in_a_batch_after_its_source_is_written_has_the_new_value() {
    let source = RwSignal::new(1);
    let memo = Memo::new(move |_| source.get() * 10);
    let read = Effect::batch(|| {
        source.set(2);
        memo.get()
    });
    assert_eq!(read, 20);
}

/// An effect that reads two memos of `source`, recording the pair on each run.
fn effect_reading_two_memos_of<S>(source: S) -> Rc<RefCell<Vec<(i32, i32)>>>
where
    S: SignalGet<i32> + Copy + 'static,
{
    let plus_one = Memo::new(move |_| source.get() + 1);
    let doubled = Memo::new(move |_| source.get() * 2);
    let seen = Rc::new(RefCell::new(Vec::new()));
    Effect::new({
        let seen = seen.clone();
        move |_| seen.borrow_mut().push((plus_one.get(), doubled.get()))
    });
    seen.borrow_mut().clear();
    seen
}

#[test]
fn an_effect_reading_two_memos_of_one_signal_runs_once_per_write_and_sees_both_new() {
    let source = RwSignal::new(1);
    let seen = effect_reading_two_memos_of(source);
    source.set(5);
    assert_eq!(*seen.borrow(), vec![(6, 10)]);
}

#[test]
fn an_effect_reading_two_memos_of_one_sync_signal_written_on_the_ui_thread_runs_once() {
    let source: SyncRwSignal<i32> = RwSignal::new_sync(1);
    let seen = effect_reading_two_memos_of(source);
    source.set(5);
    Runtime::drain_pending_work();
    assert_eq!(*seen.borrow(), vec![(6, 10)]);
}

#[test]
fn a_chain_of_memos_read_in_a_batch_after_a_write_is_new_and_each_computes_once() {
    let source = RwSignal::new(1);
    let (a_calls, b_calls, c_calls) = (
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
    );
    let (a_count, b_count, c_count) = (counted(&a_calls), counted(&b_calls), counted(&c_calls));
    let a = Memo::new(move |_| {
        a_count();
        source.get() + 1
    });
    let b = Memo::new(move |_| {
        b_count();
        a.get() + 1
    });
    let c = Memo::new(move |_| {
        c_count();
        b.get() + 1
    });
    for calls in [&a_calls, &b_calls, &c_calls] {
        calls.set(0);
    }
    let read = Effect::batch(|| {
        source.set(10);
        c.get()
    });
    assert_eq!(read, 13, "the last memo of the chain is new");
    assert_eq!(
        (a_calls.get(), b_calls.get(), c_calls.get()),
        (1, 1, 1),
        "each memo computes once for the write"
    );
}

#[test]
fn a_memo_read_in_a_batch_after_an_untracked_write_has_the_new_value() {
    let source = RwSignal::new(1);
    let memo = Memo::new(move |_| source.get() * 10);
    let read = Effect::batch(|| {
        Effect::untrack(|| source.set(3));
        memo.get()
    });
    assert_eq!(read, 30);
}

#[test]
fn a_memo_tracking_a_trigger_recomputes_when_read_in_a_batch_after_notify() {
    let trigger = Trigger::new();
    let calls = Rc::new(Cell::new(0));
    let count = counted(&calls);
    let memo = Memo::new(move |_| {
        trigger.track();
        count();
    });
    calls.set(0);
    Effect::batch(|| {
        trigger.notify();
        memo.get();
        assert_eq!(calls.get(), 1, "recomputed when read in the batch");
    });
}

#[test]
fn a_memo_recomputing_to_an_equal_value_leaves_the_memos_and_effects_after_it() {
    let source = RwSignal::new(1);
    let parity = Memo::new(move |_| source.get() % 2);
    let calls = Rc::new(Cell::new(0));
    let count = counted(&calls);
    let label = Memo::new(move |_| {
        count();
        if parity.get() == 0 { "even" } else { "odd" }
    });
    let runs = Rc::new(Cell::new(0));
    Effect::new({
        let runs = runs.clone();
        move |_| {
            label.get();
            runs.set(runs.get() + 1);
        }
    });
    calls.set(0);
    runs.set(0);
    source.set(3);
    assert_eq!(calls.get(), 0, "the second memo does not recompute");
    assert_eq!(runs.get(), 0, "the effect reading it does not run");
    assert_eq!(label.get(), "odd");
    assert_eq!(calls.get(), 0, "a read does not recompute it either");
}

#[test]
fn a_memo_read_in_an_effect_after_that_effect_wrote_its_source_has_the_new_value() {
    let source = RwSignal::new(1);
    let go = RwSignal::new(0);
    let memo = Memo::new(move |_| source.get() * 10);
    let seen = Rc::new(RefCell::new(Vec::new()));
    Effect::new({
        let seen = seen.clone();
        move |_| {
            if go.get() > 0 {
                source.set(go.get_untracked() + 100);
                seen.borrow_mut().push(memo.get_untracked());
            }
        }
    });
    go.set(1);
    assert_eq!(*seen.borrow(), vec![1010]);
}

#[test]
fn a_memo_nobody_reads_computes_on_no_write_to_its_source() {
    let source = RwSignal::new(1);
    let calls = Rc::new(Cell::new(0));
    let count = counted(&calls);
    let _memo = Memo::new(move |_| {
        count();
        source.get() * 10
    });
    calls.set(0);
    source.set(2);
    assert_eq!(calls.get(), 0, "one write");
    Effect::batch(|| {
        source.set(3);
        source.set(4);
    });
    assert_eq!(calls.get(), 0, "one batch");
}

#[test]
fn a_memo_reading_a_signal_and_a_memo_of_it_recomputes_when_only_the_signal_changes() {
    let source = RwSignal::new(1);
    let parity = Memo::new(move |_| source.get() % 2);
    let both = Memo::new(move |_| (source.get(), parity.get()));
    source.set(3);
    assert_eq!(both.get(), (3, 1), "outside a batch");
    let read = Effect::batch(|| {
        source.set(5);
        both.get()
    });
    assert_eq!(read, (5, 1), "inside a batch");
}

#[test]
fn tracking_a_memo_in_a_batch_after_its_source_is_written_brings_it_up_to_date() {
    for try_track in [false, true] {
        let source = RwSignal::new(1);
        let calls = Rc::new(Cell::new(0));
        let count = counted(&calls);
        let memo = Memo::new(move |_| {
            count();
            source.get() * 10
        });
        calls.set(0);
        Effect::batch(|| {
            source.set(2);
            if try_track {
                memo.try_track();
            } else {
                memo.track();
            }
            assert_eq!(
                calls.get(),
                1,
                "try_track {try_track}: computed at the track"
            );
        });
        assert_eq!(calls.get(), 1, "try_track {try_track}: and not again after");
    }
}

#[test]
fn an_effect_over_a_memo_and_a_memo_of_it_runs_once_for_a_batch_that_changes_both_sources() {
    let a = RwSignal::new(1);
    let b = RwSignal::new(10);
    let of_a = Memo::new(move |_| a.get());
    let of_b = Memo::new(move |_| b.get());
    let sum = Memo::new(move |_| of_b.get() + of_a.get());
    let seen = Rc::new(RefCell::new(Vec::new()));
    Effect::new({
        let seen = seen.clone();
        move |_| seen.borrow_mut().push((of_b.get(), sum.get()))
    });
    seen.borrow_mut().clear();
    Effect::batch(|| {
        a.set(2);
        b.set(20);
    });
    assert_eq!(*seen.borrow(), vec![(20, 22)]);
}

#[test]
fn a_memo_read_in_a_batch_leaves_the_effects_reading_it_for_the_end_of_the_batch() {
    let source = RwSignal::new(1);
    let memo = Memo::new(move |_| source.get() * 10);
    let runs = Rc::new(Cell::new(0));
    Effect::new({
        let runs = runs.clone();
        move |_| {
            memo.get();
            runs.set(runs.get() + 1);
        }
    });
    runs.set(0);
    let in_batch = Effect::batch(|| {
        source.set(2);
        memo.get();
        runs.get()
    });
    assert_eq!(in_batch, 0, "not inside the batch");
    assert_eq!(runs.get(), 1, "once at its end");
}

#[test]
fn a_memo_over_several_memos_read_in_a_batch_sees_the_one_that_changed() {
    // The memo's sources are checked in hash-set order, so build it afresh many times to put
    // the changed source after unchanged ones.
    for attempt in 0..20 {
        let u = RwSignal::new(1);
        let s = RwSignal::new(1);
        let unchanged: Vec<Memo<i32>> = (0..4).map(|i| Memo::new(move |_| u.get() + i)).collect();
        let changing = Memo::new(move |_| s.get() * 100);
        let sum =
            Memo::new(move |_| unchanged.iter().map(|m| m.get()).sum::<i32>() + changing.get());

        let read = Effect::batch(|| {
            s.set(2);
            sum.get()
        });

        assert_eq!(read, 1 + 2 + 3 + 4 + 200, "attempt {attempt}");
    }
}
