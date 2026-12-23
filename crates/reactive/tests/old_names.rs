//! The names of floem 0.2.0 that are kept, each next to the one it stands for.
#![allow(deprecated)]

use std::{cell::RefCell, rc::Rc};

use floem_reactive::*;

type Log = Rc<RefCell<Vec<i32>>>;

/// What `run` logs, given a signal it can read, over the writes 1, 2 and 3, the last two in one
/// batch.
fn logged(
    batch: fn(Box<dyn FnOnce()>),
    signal: RwSignal<i32>,
    run: impl FnOnce(Log, RwSignal<i32>),
) -> Vec<i32> {
    let log = Log::default();
    run(log.clone(), signal);
    signal.set(1);
    batch(Box::new(move || {
        signal.set(2);
        signal.set(3);
    }));
    log.take()
}

#[test]
fn effects_updaters_and_batches() {
    let old = logged(batch, create_rw_signal(0), |log, signal| {
        create_effect(move |last: Option<i32>| {
            log.borrow_mut().push(last.unwrap_or(-1));
            signal.get() + untrack(|| signal.get())
        })
    });
    let new = logged(
        |f| Effect::batch(f),
        RwSignal::new(0),
        |log, signal| {
            Effect::new(move |last: Option<i32>| {
                log.borrow_mut().push(last.unwrap_or(-1));
                signal.get() + Effect::untrack(|| signal.get())
            })
        },
    );
    assert_eq!((&old, old.len()), (&new, 3));

    let old = logged(batch, create_rw_signal(0), |log, signal| {
        let first = log.clone();
        let made = create_updater(move || signal.get(), move |n| log.borrow_mut().push(n));
        first.borrow_mut().push(made);
    });
    let new = logged(
        |f| Effect::batch(f),
        RwSignal::new(0),
        |log, signal| {
            let first = log.clone();
            let made = UpdaterEffect::new(move || signal.get(), move |n| log.borrow_mut().push(n));
            first.borrow_mut().push(made);
        },
    );
    assert_eq!((&old, old.len()), (&new, 3));

    let count = |last: Option<i32>, n: i32| (n, last.unwrap_or(0) + 1);
    let old = logged(batch, create_rw_signal(0), |log, signal| {
        create_stateful_updater(
            move |last| count(last, signal.get()),
            move |n, runs| {
                log.borrow_mut().push(n * 10 + runs);
                runs
            },
        );
    });
    let new = logged(
        |f| Effect::batch(f),
        RwSignal::new(0),
        |log, signal| {
            UpdaterEffect::new_stateful(
                move |last| count(last, signal.get()),
                move |n, runs| {
                    log.borrow_mut().push(n * 10 + runs);
                    runs
                },
            );
        },
    );
    assert_eq!(old, new);
}

#[test]
fn signals_memos_and_triggers() {
    let ((old_read, old_write), (read, write)) = (create_signal(1), RwSignal::new_split(1));
    let old_memo = create_memo(move |_| old_read.get() * 2);
    let memo = Memo::new(move |_| read.get() * 2);
    old_write.set(4);
    write.set(4);
    assert_eq!((old_memo.get(), memo.get()), (8, 8));

    let (old_owned, owned) = (create_base_signal(1), RcRwSignal::new(1));
    old_owned.set(2);
    owned.set(2);
    assert_eq!((old_owned.get(), owned.get()), (2, 2));
    let (old_read, read) = (old_owned.read_only(), owned.read_only());
    drop((old_owned, owned));
    assert_eq!((old_read.try_get(), read.try_get()), (None, None));

    let runs = [create_trigger(), Trigger::new()].map(|trigger| {
        let runs = Rc::new(RefCell::new(0));
        let counted = runs.clone();
        Effect::new(move |_| {
            trigger.track();
            *counted.borrow_mut() += 1;
        });
        trigger.notify();
        runs.take()
    });
    assert_eq!(runs, [2, 2]);
}

#[test]
fn scopes_and_context() {
    let scope = Scope::new();
    assert!(with_scope(scope, Scope::current) == scope.enter(Scope::current));
    scope.enter(|| {
        provide_context(1_u8);
        Context::provide(2_u16);
        assert_eq!(
            (use_context::<u8>(), Context::get::<u8>()),
            (Some(1), Some(1))
        );
        assert_eq!(
            (use_context::<u16>(), Context::get::<u16>()),
            (Some(2), Some(2))
        );
        let ((_, old), (_, new)) = (
            as_child_of_current_scope(|()| RwSignal::new(0))(()),
            Scope::current().enter_child(|()| RwSignal::new(0))(()),
        );
        assert!(old.parent() == Some(scope) && new.parent() == Some(scope));
    });
}
