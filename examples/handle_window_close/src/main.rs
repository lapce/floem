// examples/handle_window_close/src/main.rs
//
// Demonstrates how to intercept an attempt to close a window.
// Also, demonstrates how to launch a second window.

use floem::{
    close_window,
    event::listener,
    kurbo::Size,
    new_window,
    prelude::{palette::css, *},
    reactive::{RwSignal, SignalGet},
    ui_events::keyboard::{Key, KeyboardEvent, Modifiers},
    views::{Button, Empty, Label, Overlay, Stack},
    window::{WindowConfig, WindowId},
};

const OS_MOD: Modifiers = if cfg!(target_os = "macos") {
    Modifiers::META
} else {
    Modifiers::CONTROL
};

fn confirm_overlay(window_id: WindowId, show_confirm: RwSignal<bool>) -> Overlay {
    let backdrop = Empty::new()
        .style(|s| {
            s.absolute()
                .inset(0.0)
                .background(css::BLACK)
                .opacity(0.25_f32)
                .z_index(1)
        })
        .on_event_cont(listener::Click, move |_, _| {
            show_confirm.set(false);
        });

    let buttons = Stack::horizontal()
        .children((
            Button::new()
                .children("Yes")
                .action(move || close_window(window_id)),
            Button::new()
                .children("No")
                .action(move || show_confirm.set(false)),
        ))
        .style(|s| s.col_gap(8.0));

    let dialog = Stack::vertical()
        .children((
            Label::new("Close this window?").style(|s| s.font_size(18.0)),
            Label::new("Unsaved work in this window would be lost.")
                .style(|s| s.color(css::DIM_GRAY)),
            buttons,
        ))
        .style(|s| {
            s.absolute()
                .inset_left(40.0)
                .inset_top(40.0)
                .width(320.0)
                .padding(16.0)
                .row_gap(12.0)
                .border(1.0)
                .border_radius(12.0)
                .border_color(css::LIGHT_GRAY)
                .background(css::WHITE)
                .z_index(10)
        });

    Overlay::new().children(Stack::new().children((backdrop, dialog)).style(move |s| {
        s.fixed()
            .inset(0.0)
            .width_full()
            .height_full()
            .apply_if(!show_confirm.get(), |s| s.hide())
    }))
}

fn closable_window<V: IntoView + 'static>(window_id: WindowId, content: V) -> impl IntoView {
    let show_confirm = RwSignal::new(false);

    Stack::new()
        .children((content, confirm_overlay(window_id, show_confirm)))
        .style(|s| s.size_full())
        .on_event_cont(listener::WindowCloseRequested, move |cx, _| {
            cx.prevent_default();
            show_confirm.set(true);
        })
        .on_event_stop(
            listener::KeyUp,
            move |_cx,
                  KeyEvent {
                      event: KeyboardEvent { modifiers, key, .. },
                      ..
                  }| {
                if *key == Key::Character("w".into()) && modifiers.contains(OS_MOD) {
                    floem::request_close_window(window_id);
                }
            },
        )
}

fn second_window_view(window_id: WindowId) -> impl IntoView {
    let body = Stack::vertical()
        .children((
            Label::new("Second window").style(|s| s.font_size(24.0)),
            Label::new("Try closing with the title bar or Cmd+W / Ctrl+W."),
        ))
        .style(|s| s.size_full().padding(24.0).row_gap(12.0));

    closable_window(window_id, body)
}

fn main_window_view(window_id: WindowId) -> impl IntoView {
    let body = Stack::vertical()
        .children((
            Label::new("Main window").style(|s| s.font_size(24.0)),
            Label::new("Use the button below to open a second window."),
            Button::new().children("Open second window").action(|| {
                new_window(
                    second_window_view,
                    Some(
                        WindowConfig::default()
                            .size(Size::new(420.0, 240.0))
                            .title("Second Window"),
                    ),
                );
            }),
        ))
        .style(|s| s.size_full().padding(24.0).row_gap(12.0));

    closable_window(window_id, body)
}

fn main() {
    floem::Application::new()
        .window(
            main_window_view,
            Some(
                WindowConfig::default()
                    .size(Size::new(520.0, 320.0))
                    .title("Main Window"),
            ),
        )
        .run();
}
