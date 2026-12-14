//! A window for screen readers: a button, a checkbox, a slider and a text input, placed at a
//! known position. `check.py` reads it over AT-SPI on Linux.
//!
//! A second window gives the checks somewhere to move focus to.

use floem::accesskit::Role;
use floem::kurbo::Point;
use floem::prelude::*;
use floem::unit::Pct;
use floem::views::slider::Slider;
use floem::views::{Button, Checkbox, TextInput};
use floem::window::WindowConfig;
use floem::Application;

/// Focusable, with no focus styling, so focus moving between two of these repaints nothing.
fn plain(name: &'static str) -> impl IntoView {
    Empty::new()
        .accessible_role(Role::Group)
        .accessible_label(name)
        .style(|s| s.size(20.0, 20.0).keyboard_navigable())
}

fn main_view() -> impl IntoView {
    let presses = RwSignal::new(0);
    let agreed = RwSignal::new(true);
    let volume = RwSignal::new(Pct(40.0));
    let text = RwSignal::new(String::new());
    let button = Button::new("Press")
        .action(move || presses.update(|n| *n += 1))
        .style(|s| s.size(160.0, 60.0));
    button.id().request_focus();
    (
        button,
        Label::derived(move || format!("presses {}", presses.get())),
        Checkbox::labeled_rw(agreed, || "Agree"),
        Slider::new_rw(volume)
            .accessible_label("Volume")
            .style(|s| s.width(200.0)),
        TextInput::new(text).style(|s| s.width(200.0)),
        plain("First plain"),
        plain("Second plain"),
    )
        .style(|s| s.flex_col().gap(16.0).padding(24.0))
}

fn main() {
    Application::new()
        .window(
            |_| main_view(),
            Some(
                WindowConfig::default()
                    .title("Accessibility check")
                    .size((400.0, 400.0))
                    .position(Point::new(120.0, 90.0)),
            ),
        )
        .window(
            |_| Label::new("elsewhere"),
            Some(
                WindowConfig::default()
                    .title("Elsewhere")
                    .size((200.0, 100.0))
                    .position(Point::new(600.0, 90.0)),
            ),
        )
        .run();
}
