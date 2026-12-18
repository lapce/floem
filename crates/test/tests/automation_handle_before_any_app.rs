//! In its own test binary: no app may have run in the process before it.

use floem::automation::AutomationHandle;
use floem::prelude::*;
use floem::views::Empty;
use floem::{AppConfig, Application};

#[test]
fn an_app_starts_while_a_handle_made_on_a_worker_before_any_app_is_alive() {
    let handle = std::thread::spawn(AutomationHandle::new)
        .join()
        .expect("a handle can be made before any app runs");

    let mut app = Application::new_headless(AppConfig::default())
        .window(|_| Empty::new(), None)
        .run_headless();
    app.settle().unwrap();
    drop(handle);
}
