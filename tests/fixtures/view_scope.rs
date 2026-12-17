//! A real app for checking by hand that what a window's view function makes ends with the
//! window, on a platform with a display: window A makes a signal, window B closes A after 1 s,
//! then writes `alive` or `disposed` for A's signal to the file `VS_FILE` names and quits.
//!
//! `VS_FILE=/tmp/vs cargo run --example view_scope_fixture`

use std::cell::Cell;
use std::time::Duration;

use floem::reactive::{RwSignal, SignalGet};
use floem::{AppConfig, Application, action::exec_after, views::Empty};
use winit::window::WindowId;

thread_local! {
    static A: Cell<Option<(WindowId, RwSignal<u32>)>> = const { Cell::new(None) };
}

fn main() {
    let file = std::env::var("VS_FILE").expect("VS_FILE names the file to write");
    Application::new_with_config(AppConfig::default().exit_on_close(false))
        .window(
            |window_id| {
                A.set(Some((window_id, RwSignal::new(7))));
                Empty::new()
            },
            None,
        )
        .window(
            move |_| {
                let file = file.clone();
                exec_after(Duration::from_millis(1000), move |_| {
                    let (a, _) = A.get().expect("window A was built");
                    floem::close_window(a);
                    exec_after(Duration::from_millis(1000), move |_| {
                        let (_, signal) = A.get().unwrap();
                        let state = match signal.try_get_untracked() {
                            Some(_) => "alive",
                            None => "disposed",
                        };
                        std::fs::write(&file, format!("{state}\n")).unwrap();
                        floem::quit_app();
                    });
                });
                Empty::new()
            },
            None,
        )
        .run();
}
