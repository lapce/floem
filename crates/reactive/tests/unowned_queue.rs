//! In its own test binary: it needs a process where no thread has a sync effect waker.

use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use floem_reactive::{Effect, Runtime, Scope, SignalGet, SyncRwSignal};

#[test]
fn a_scope_disposed_from_a_worker_while_no_thread_has_a_waker_is_disposed_at_the_ui_threads_drain()
{
    struct OnDrop(Arc<Mutex<Vec<ThreadId>>>);
    impl Drop for OnDrop {
        fn drop(&mut self) {
            self.0.lock().unwrap().push(std::thread::current().id());
        }
    }

    Runtime::init_on_ui_thread();
    let dropped_on: Arc<Mutex<Vec<ThreadId>>> = Default::default();
    let scope = Scope::new();
    scope.enter(|| {
        let signal = SyncRwSignal::new_sync(0);
        let on_drop = OnDrop(dropped_on.clone());
        Effect::new(move |_| {
            let _ = &on_drop;
            signal.get();
        });
    });

    std::thread::spawn(move || scope.dispose())
        .join()
        .expect("the disposing thread");
    assert_eq!(
        dropped_on.lock().unwrap().clone(),
        Vec::<ThreadId>::new(),
        "dropped before the UI thread's drain"
    );
    Runtime::drain_pending_work();
    assert_eq!(
        dropped_on.lock().unwrap().clone(),
        vec![std::thread::current().id()],
        "the threads the effect was dropped on after the UI thread's drain"
    );
}
