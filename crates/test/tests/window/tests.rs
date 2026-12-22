use std::time::Duration;

use floem::automation::CloseOutcome;
#[cfg(debug_assertions)]
use floem::diagnostics::DiagnosticKind;
use floem::event::{EventPropagation, listener};
use floem::peniko::Color;
use floem::prelude::*;
use floem::window::WindowConfig;
use floem::{Application, reactive::RwSignal};
use floem_test::accesskit::Role;
use ui_events::keyboard::Code;

use crate::Test;
use crate::driver::{App, Backend};
use crate::runner::{Outcome, run_alone, run_with_backend};

pub const ALL: &[Test] = &[
    Test::new(
        "a_key_with_nothing_focused_reaches_the_apps_view_once",
        key_counter,
        a_key_with_nothing_focused_reaches_the_apps_view_once,
    ),
    Test::new(
        "a_click_on_a_button_runs_its_action",
        button_and_input,
        a_click_on_a_button_runs_its_action,
    ),
    Test::new(
        "text_typed_after_a_click_on_an_input_is_its_value",
        button_and_input,
        text_typed_after_a_click_on_an_input_is_its_value,
    ),
    Test::new(
        "a_colour_a_signal_changes_is_painted",
        coloured_box,
        a_colour_a_signal_changes_is_painted,
    ),
    Test::new(
        "a_prevented_close_keeps_the_window_and_the_next_closes_it",
        keeps_its_window_once,
        a_prevented_close_keeps_the_window_and_the_next_closes_it,
    ),
    // A headless window drops its configured title.
    Test::new("a_window_has_its_configured_title", key_counter, |app| {
        assert_eq!(app.windows()[0].title, TITLE);
    })
    .only_in(Backend::Window),
    Test::of_the_runner("a_panic_in_the_body_fails_the_test", || {
        assert_fails_with("inner_body_panics", "the body's own panic");
    }),
    Test::new("inner_body_panics", key_counter, |_| {
        panic!("the body's own panic")
    })
    .inner(),
    Test::of_the_runner("a_panic_in_the_app_fails_the_test", || {
        assert_fails_with("inner_app_panics", "the app's own panic");
    }),
    Test::new("inner_app_panics", panics_on_a_click, |app| {
        app.click(Role::Image, "box");
    })
    .inner(),
    #[cfg(debug_assertions)]
    Test::of_the_runner("a_diagnostic_the_test_did_not_expect_fails_it", || {
        assert_fails_with("inner_raises_a_diagnostic", "unexpected diagnostic");
    }),
    #[cfg(debug_assertions)]
    Test::new("inner_raises_a_diagnostic", raises_a_diagnostic, |_| {}).inner(),
    #[cfg(debug_assertions)]
    Test::new(
        "a_diagnostic_the_test_expects_passes",
        raises_a_diagnostic,
        |app| app.expect_diagnostic(DiagnosticKind::DisposedReader),
    ),
    Test::of_the_runner("a_test_that_never_ends_is_killed_at_its_bound", || {
        let outcome = run_alone("inner_never_ends", Duration::from_secs(3));
        assert_failed_with(&outcome, "killed at its bound, 3s");
    }),
    Test::new("inner_never_ends", key_counter, |_| {
        loop {
            std::thread::park();
        }
    })
    .inner(),
    Test::of_the_runner("a_test_for_the_other_backend_is_ignored", || {
        let name = "a_window_has_its_configured_title";
        let outcome = run_with_backend("headless", &["--exact", name]);
        assert!(outcome.passed(), "{}", outcome.report());
        for expected in [&format!("test {name} ... ignored"), "0 passed", "1 ignored"] {
            assert!(outcome.output.contains(expected), "{}", outcome.report());
        }
    }),
    Test::of_the_runner("an_unknown_backend_is_an_error", || {
        assert_failed_with(
            &run_with_backend("windows", &["--list"]),
            "FLOEM_TEST_BACKEND is headless or window, not windows",
        );
    }),
];

const TITLE: &str = "floem test";

fn window<V: IntoView + 'static>(app: Application, view: fn() -> V) -> Application {
    app.window(
        move |_| view(),
        Some(WindowConfig::default().size((400.0, 300.0)).title(TITLE)),
    )
}

/// Counts the keys its app view gets.
fn key_counter(app: Application) -> Application {
    window(app, || {
        let keys = RwSignal::new(0);
        Stack::vertical()
            .children((Label::new(move || format!("keys {}", keys.get())),))
            .style(|s| s.size_full())
            .on_event(listener::KeyDown, move |_, _| {
                keys.update(|keys| *keys += 1);
                EventPropagation::Stop
            })
    })
}

fn a_key_with_nothing_focused_reaches_the_apps_view_once(app: &App) {
    app.press_key("a", Code::KeyA);
    app.node(Role::Label, "keys 1");
}

fn button_and_input(app: Application) -> Application {
    window(app, || {
        let clicks = RwSignal::new(0);
        let text = RwSignal::new(String::new());
        Stack::vertical().children((
            Button::new()
                .children("Add")
                .accessible_label("Add")
                .action(move || clicks.update(|clicks| *clicks += 1)),
            Label::new(move || format!("clicks {}", clicks.get())),
            TextInput::new(text)
                .accessible_label("Name")
                .style(|s| s.width(200.0)),
        ))
    })
}

fn a_click_on_a_button_runs_its_action(app: &App) {
    app.click(Role::Button, "Add");
    app.node(Role::Label, "clicks 1");
}

fn text_typed_after_a_click_on_an_input_is_its_value(app: &App) {
    app.click(Role::TextInput, "Name");
    app.type_text("ada");
    assert_eq!(app.node(Role::TextInput, "Name").value(), Some("ada"));
}

const RED: Color = Color::from_rgb8(200, 0, 0);
const BLUE: Color = Color::from_rgb8(0, 0, 200);

/// A box that a click turns from red to blue and back.
fn coloured_box(app: Application) -> Application {
    window(app, || {
        let blue = RwSignal::new(false);
        Empty::new()
            .accessible_role(Role::Image)
            .accessible_label("box")
            .style(move |s| {
                s.size(100.0, 100.0)
                    .background(if blue.get() { BLUE } else { RED })
            })
            .on_event_stop(listener::Click, move |_, _| {
                blue.update(|blue| *blue = !*blue)
            })
    })
}

fn a_colour_a_signal_changes_is_painted(app: &App) {
    assert_eq!(app.colour_of(Role::Image, "box"), [200, 0, 0, 255]);
    app.click(Role::Image, "box");
    assert_eq!(app.colour_of(Role::Image, "box"), [0, 0, 200, 255]);
    app.settle();
    app.counts();
    // The pointer is on the box already, so only the colour asks for this paint.
    app.click(Role::Image, "box");
    let counts = app.counts();
    assert!(counts.paints > 0, "the new colour is painted: {counts:?}");
    assert_eq!(app.colour_of(Role::Image, "box"), [200, 0, 0, 255]);
}

/// Prevents the first request to close its window.
fn keeps_its_window_once(app: Application) -> Application {
    window(app, || {
        let asked = RwSignal::new(0);
        Label::new(move || format!("asked {}", asked.get())).on_event(
            listener::WindowCloseRequested,
            move |cx, _| {
                if asked.get_untracked() == 0 {
                    cx.prevent_default();
                }
                asked.update(|asked| *asked += 1);
                EventPropagation::Continue
            },
        )
    })
}

fn a_prevented_close_keeps_the_window_and_the_next_closes_it(app: &App) {
    assert_eq!(app.request_close(), CloseOutcome::KeptOpen);
    app.settle();
    app.node(Role::Label, "asked 1");
    assert_eq!(app.windows().len(), 1);
    assert_eq!(app.request_close(), CloseOutcome::Closed);
    assert_eq!(app.windows(), []);
}

fn panics_on_a_click(app: Application) -> Application {
    window(app, || {
        Empty::new()
            .accessible_role(Role::Image)
            .accessible_label("box")
            .style(|s| s.size(100.0, 100.0))
            .on_event_stop(listener::Click, |_, _| panic!("the app's own panic"))
    })
}

/// Disposes a signal that an effect outside its scope reads.
#[cfg(debug_assertions)]
fn raises_a_diagnostic(app: Application) -> Application {
    use floem::reactive::{Effect, Scope};

    window(app, || {
        let owner = Scope::new();
        let signal = owner.create_rw_signal(0);
        Effect::new(move |_| {
            signal.get();
        });
        owner.dispose();
        Empty::new()
    })
}

#[track_caller]
fn assert_fails_with(inner: &str, message: &str) {
    assert_failed_with(&run_alone(inner, crate::BOUND), message);
}

#[track_caller]
fn assert_failed_with(outcome: &Outcome, message: &str) {
    let report = outcome.report();
    assert!(!outcome.passed(), "it passed:\n{report}");
    assert!(report.contains(message), "no {message:?} in:\n{report}");
}
