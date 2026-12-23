//! In its own test binary: no timer may have been made in the process before it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use floem::action::{TimerToken, exec_after};
use floem::views::Empty;
use floem::{AppConfig, Application};

#[test]
fn the_first_timer_has_a_token_and_can_be_cancelled() {
    let mut app = Application::new_headless(AppConfig::default())
        .open_window(|_| Empty::new(), None)
        .run_headless();
    app.settle().unwrap();

    let ran = Rc::new(Cell::new(false));
    let token = {
        let ran = ran.clone();
        exec_after(Duration::ZERO, move |_| ran.set(true))
    };
    assert_ne!(token, TimerToken::INVALID);
    token.cancel();
    app.advance_clock(Duration::from_secs(60));
    app.settle().unwrap();
    assert!(!ran.get(), "the cancelled timer ran");
}
