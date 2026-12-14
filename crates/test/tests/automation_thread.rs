//! In its own test binary: it sets the process's UI thread.

use floem::automation::AutomationHandle;
use floem::reactive::Runtime;

#[test]
fn a_handle_made_off_the_known_ui_thread_panics() {
    Runtime::init_on_ui_thread();
    AutomationHandle::new();

    let made = std::thread::spawn(AutomationHandle::new).join();
    let message = made
        .err()
        .and_then(|panic| panic.downcast::<String>().ok())
        .expect("making a handle off the UI thread panics with a message");
    assert!(message.contains("AutomationHandle::new"), "{message}");
}
