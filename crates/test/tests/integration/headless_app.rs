//! A headless app built from floem_test's prelude alone.

use std::cell::Cell;
use std::rc::Rc;

use floem_test::prelude::*;

#[test]
fn an_app_from_the_prelude_opens_its_window_and_runs_its_timer() {
    let fired = Rc::new(Cell::new(false));
    let mut app = Application::new_headless(AppConfig::default())
        .open_window(
            {
                let fired = fired.clone();
                move |_| {
                    floem::action::exec_after(std::time::Duration::ZERO, move |_| fired.set(true));
                    Empty::new()
                }
            },
            None,
        )
        .run_headless();
    app.settle().unwrap();
    assert_eq!(app.windows().len(), 1);
    assert!(fired.get(), "the window's timer ran within settle");
}
