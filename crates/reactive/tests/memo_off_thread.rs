//! Sets the UI thread for the whole binary, so it holds this one test.

use std::{cell::RefCell, rc::Rc};

use floem_reactive::{Effect, Memo, Runtime, RwSignal, SignalGet, SignalUpdate, SyncRwSignal};

#[test]
fn an_effect_reading_two_memos_of_a_sync_signal_written_off_thread_runs_once_after_the_drain() {
    Runtime::init_on_ui_thread();
    let source: SyncRwSignal<i32> = RwSignal::new_sync(1);
    let plus_one = Memo::new(move |_| source.get() + 1);
    let doubled = Memo::new(move |_| source.get() * 2);
    let seen = Rc::new(RefCell::new(Vec::new()));
    Effect::new({
        let seen = seen.clone();
        move |_| seen.borrow_mut().push((plus_one.get(), doubled.get()))
    });
    seen.borrow_mut().clear();

    std::thread::spawn(move || source.set(5))
        .join()
        .expect("the writer thread");
    assert!(seen.borrow().is_empty(), "nothing runs before the drain");
    Runtime::drain_pending_work();
    assert_eq!(*seen.borrow(), vec![(6, 10)]);
}
