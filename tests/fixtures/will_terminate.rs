//! A real app for checking `AppEvent::WillTerminate` by hand, on a platform with a display: it
//! writes the file `WT_FILE` names when the event arrives, then ends 1.5 s after it starts, by
//! `quit_app`, or with `WT_MODE=close` by closing its only window.
//!
//! `WT_FILE=/tmp/wt WT_MODE=quit cargo run --example will_terminate_fixture`

use std::time::Duration;

use floem::{AppConfig, AppEvent, Application, action::exec_after, views::Empty};

fn main() {
    let file = std::env::var("WT_FILE").expect("WT_FILE names the file to write");
    let close = std::env::var("WT_MODE").as_deref() == Ok("close");
    Application::new_with_config(AppConfig::default().exit_on_close(true))
        .on_event(move |event| {
            if let AppEvent::WillTerminate = event {
                std::fs::write(&file, "will terminate\n").unwrap();
            }
        })
        .window(
            move |window_id| {
                exec_after(Duration::from_millis(1500), move |_| {
                    if close {
                        floem::close_window(window_id);
                    } else {
                        floem::quit_app();
                    }
                });
                Empty::new()
            },
            None,
        )
        .run();
}
