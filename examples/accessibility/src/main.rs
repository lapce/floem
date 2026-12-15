//! A window for screen readers: a button, a checkbox, a slider and a text input, placed at a
//! known position. `check.py` reads it over AT-SPI on Linux.
//!
//! A node named "tick N" counts seconds through a signal a background thread sets and nothing
//! draws, so its change reaches a screen reader with no repaint. It starts at the first press of
//! the button, so until then nothing wakes the app. Each tick prints "tick N" and each painted
//! frame prints "frame N". The app holds an update stream of its own for the window from its
//! first frame and reads it on each frame, beside the one the platform adapter holds. A second
//! window gives the checks somewhere to move focus to.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use floem::accessibility::TreeUpdates;
use floem::accesskit::Role;
use floem::event::listener;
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
    static TICKING: AtomicBool = AtomicBool::new(false);
    let button = Button::new()
        .children("Press")
        .action(move || {
            presses.update(|n| *n += 1);
            TICKING.store(true, Ordering::Relaxed);
        })
        .style(|s| s.size(160.0, 60.0));
    button.id().request_focus();
    let ticks = RwSignal::new_sync(0u64);
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        if !TICKING.load(Ordering::Relaxed) {
            continue;
        }
        ticks.update(|n| *n += 1);
        println!("tick {}", ticks.get_untracked());
    });
    let ticker = Empty::new()
        .semantics(move |node| {
            node.set_role(Role::Label);
            node.set_value(format!("tick {}", ticks.get()));
        })
        .style(|s| {
            s.absolute()
                .inset_left(220.0)
                .inset_top(110.0)
                .size(20.0, 20.0)
        });
    let scrolled = Scroll::new(
        Stack::new()
            .children((
                Empty::new().style(|s| s.size(120.0, 100.0)),
                Button::new()
                    .children("Scrolled")
                    .style(|s| s.size(120.0, 30.0)),
            ))
            .style(|s| s.flex_col()),
    )
    .scroll_to(|| Some(Point::new(0.0, 60.0)))
    .style(|s| {
        s.absolute()
            .inset_left(220.0)
            .inset_top(24.0)
            .size(160.0, 60.0)
    });
    static FRAMES: AtomicU64 = AtomicU64::new(0);
    let button_id = button.id();
    let own_stream: RefCell<Option<TreeUpdates>> = RefCell::new(None);
    Stack::new()
        .children((
            button,
            Label::derived(move || format!("presses {}", presses.get())),
            Checkbox::labeled_rw(agreed, || "Agree"),
            Slider::new_rw(volume)
                .accessible_label("Volume")
                .style(|s| s.width(200.0)),
            TextInput::new(text).style(|s| s.width(200.0)),
            plain("First plain"),
            plain("Second plain"),
            ticker,
            scrolled,
        ))
        .style(|s| s.flex_col().gap(16.0).padding(24.0))
        .on_event_cont(listener::UpdatePhasePaintPresent, move |_, _| {
            println!("frame {}", FRAMES.fetch_add(1, Ordering::Relaxed) + 1);
            own_stream
                .borrow_mut()
                .get_or_insert_with(|| TreeUpdates::new(button_id))
                .next_update();
        })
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
