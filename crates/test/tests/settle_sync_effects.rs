//! In its own test binary: it sets the process's UI thread, so a sync signal written off it
//! queues its effects for the UI thread instead of running them.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use floem::action::exec_after;
use floem::headless::{HeadlessHarness, TestRoot};
use floem::reactive::{Effect, Runtime, SignalGet, SignalUpdate, SyncRwSignal};
use floem::views::Empty;

#[test]
fn effects_a_pass_leaves_queued_for_the_ui_thread_run_in_the_same_settle() {
    Runtime::init_on_ui_thread();
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new(root, Empty::new());
    let remote = SyncRwSignal::new_sync(0);
    let seen = Rc::new(Cell::new(0));
    let shown = seen.clone();
    Effect::new(move |_| shown.set(remote.get()));
    exec_after(Duration::ZERO, move |_| {
        std::thread::spawn(move || remote.set(4)).join().unwrap();
    });
    let result = harness.settle_within(Duration::from_secs(2));
    assert_eq!((result, seen.get()), (Ok(()), 4));
}
