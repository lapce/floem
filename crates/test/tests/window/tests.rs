use std::path::Path;
use std::process::Child;
#[cfg(unix)]
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use floem::automation::CloseOutcome;
use floem::diagnostics::DiagnosticKind;
use floem::event::{EventPropagation, listener};
use floem::kurbo::Size;
use floem::paint::Renderer;
use floem::peniko::Color;
use floem::prelude::*;
use floem::reactive::{Effect, Scope};
use floem::settle::DEFAULT_SETTLE_BOUND;
use floem::style::{Background, Transition};
use floem::window::{Theme, WindowConfig};
use floem::{AppEvent, Application, ViewId};
use floem_test::accesskit::Role;
use floem_test::kittest::Queryable;
use ui_events::keyboard::Code;

use crate::driver::{App, Backend};
#[cfg(target_os = "windows")]
use crate::held;
use crate::runner::{Lock, Outcome, run_alone, start_runner, wait};
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use crate::x11;
use crate::{BOUND, Run, Test};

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
        "double_clicks_are_heard_whatever_was_clicked_before",
        three_double_click_counters,
        double_clicks_are_heard_whatever_was_clicked_before,
    ),
    Test::new(
        "a_value_from_another_thread_wakes_an_idle_app",
        hears_another_thread,
        a_value_from_another_thread_wakes_an_idle_app,
    ),
    #[cfg(target_os = "macos")]
    Test::new(
        "values_sent_during_a_run_loop_inside_a_handler_come_after_it",
        runs_a_loop_inside_a_handler,
        values_sent_during_a_run_loop_inside_a_handler_come_after_it,
    )
    .only_in(Backend::Window),
    #[cfg(target_os = "macos")]
    Test::new(
        "a_value_comes_while_the_queue_is_never_out_of_events",
        never_out_of_events,
        a_value_comes_while_the_queue_is_never_out_of_events,
    )
    .only_in(Backend::Window),
    #[cfg(target_os = "macos")]
    Test::new(
        "a_window_that_opens_does_not_hold_its_app_up",
        tells_when_its_view_was_made,
        a_window_that_opens_does_not_hold_its_app_up,
    )
    .only_in(Backend::Window),
    Test::new(
        "a_loop_of_frames_that_changes_nothing_runs_at_the_frame_rate",
        loops_of_frames,
        a_loop_of_frames_that_changes_nothing_runs_at_the_frame_rate,
    ),
    #[cfg(target_os = "macos")]
    Test::new(
        "a_macos_window_has_the_frames_of_its_display_and_none_at_rest",
        loops_of_frames,
        a_macos_window_has_the_frames_of_its_display_and_none_at_rest,
    )
    .only_in(Backend::Window),
    #[cfg(target_os = "macos")]
    Test::new(
        "the_frames_of_a_macos_window_are_those_of_its_display",
        loops_of_frames,
        the_frames_of_a_macos_window_are_those_of_its_display,
    )
    .only_in(Backend::Window),
    #[cfg(target_os = "macos")]
    Test::new(
        "a_loop_of_frames_begun_as_the_view_is_made_runs_in_a_window_nobody_touches",
        |app| {
            window(app, || {
                let view = Empty::new().style(|s| s.size(20.0, 20.0));
                *FRAMES.lock().unwrap() = Default::default();
                frame(view.view_id(), Duration::ZERO);
                view
            })
        },
        |_| {
            // Asking the app for anything would wake it.
            let end = Instant::now() + Duration::from_secs(5);
            while !FRAMES.lock().unwrap().1 {
                let frames = FRAMES.lock().unwrap().0.len();
                assert!(Instant::now() < end, "stopped after {frames} frames");
                std::thread::sleep(Duration::from_millis(20));
            }
        },
    )
    .only_in(Backend::Window),
    #[cfg(target_os = "macos")]
    Test::new(
        "a_run_loop_inside_a_handler_only_holds_the_frames_up",
        loops_of_frames,
        a_run_loop_inside_a_handler_only_holds_the_frames_up,
    )
    .only_in(Backend::Window),
    #[cfg(target_os = "windows")]
    Test::new(
        "on_windows_an_animation_has_every_frame_of_its_screen",
        held::moving,
        held::an_animation_has_every_frame_of_its_screen,
    )
    .in_a_window()
    .env(held::ENV),
    #[cfg(target_os = "windows")]
    Test::new(
        "on_windows_frames_and_timers_go_on_while_the_title_bar_is_held",
        held::moving,
        held::frames_and_timers_go_on_while_the_title_bar_is_held,
    )
    .in_a_window()
    .env(held::ENV),
    #[cfg(target_os = "windows")]
    Test::new(
        "on_windows_frames_and_timers_go_on_while_an_edge_is_held",
        held::moving,
        held::frames_and_timers_go_on_while_an_edge_is_held,
    )
    .in_a_window()
    .env(held::ENV),
    #[cfg(target_os = "windows")]
    Test::new(
        "on_windows_frames_and_timers_go_on_while_the_window_menu_is_open",
        held::moving,
        held::frames_and_timers_go_on_while_the_window_menu_is_open,
    )
    .in_a_window()
    .env(held::ENV),
    #[cfg(target_os = "windows")]
    Test::new(
        "on_windows_an_app_at_rest_paints_nothing_and_takes_no_time",
        held::moving,
        held::an_app_at_rest_paints_nothing_and_takes_no_time,
    )
    .in_a_window()
    .env(held::ENV),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    Test::new(
        "the_frames_of_an_x11_window_are_whole_frames_apart_however_long_each_works",
        loops_of_frames,
        the_frames_are_whole_frames_apart_however_long_each_works,
    )
    .only_in(Backend::Window)
    .env(x11::ONLY),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    Test::new(
        "a_transition_and_a_burst_of_changes_paint_an_x11_window_once_a_frame",
        loops_of_frames,
        a_transition_and_a_burst_of_changes_paint_once_a_frame,
    )
    .only_in(Backend::Window)
    .env(x11::ONLY),
    Test::new(
        "a_capture_by_the_inspector_does_not_stop_the_frames",
        loops_behind_the_inspector,
        a_capture_does_not_stop_the_frames,
    ),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    Test::new(
        "a_hundred_turns_of_the_wheel_at_once_paint_an_x11_window_a_few_times",
        counts_wheel_events,
        a_hundred_turns_of_the_wheel_paint_a_few_times,
    )
    .only_in(Backend::Window)
    .env(x11::AT_SCALE_1),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    Test::new(
        "an_x11_window_shows_its_own_content_once_uncovered",
        coloured_box,
        |app| {
            let at = x11::Spot::of(TITLE, app.middle_of(Role::Image, "box"));
            app.until("it shows", || at.colour() == RED[..3]);
            let cover = at.cover();
            app.until("it is covered", || at.colour() == [0, 0, 255]);
            app.let_pass(Duration::from_millis(100));
            drop(cover);
            app.until("it shows again", || at.colour() == RED[..3]);
        },
    )
    .only_in(Backend::Window)
    .env(x11::AT_SCALE_1),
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
    Test::new(
        "a_window_closed_in_the_turn_it_opened_leaves_the_others_running",
        opens_a_window_that_closes_at_once,
        a_window_closed_in_the_turn_it_opened_leaves_the_others_running,
    ),
    Test::new(
        "a_window_resized_on_a_click_is_laid_out_and_painted_at_its_new_size",
        |app| resizes_itself(app, false),
        a_window_its_app_resizes_is_laid_out_and_painted_at_its_new_size,
    ),
    Test::new(
        "a_window_resized_by_a_timer_is_laid_out_and_painted_at_its_new_size",
        |app| resizes_itself(app, true),
        a_window_its_app_resizes_is_laid_out_and_painted_at_its_new_size,
    ),
    Test::new(
        "a_second_window_takes_input_of_its_own",
        opens_a_form_beside_a_form,
        a_second_window_takes_input_of_its_own,
    ),
    Test::new(
        "a_window_is_painted_with_the_gpu",
        shows_its_renderer,
        |app| paints_with(app, "gpu"),
    )
    .only_in(Backend::Window)
    .needs_gpu()
    .env(&[(FORCE_CPU, None)]),
    Test::new(
        "a_window_no_adapter_is_good_enough_for_is_painted_on_the_cpu",
        shows_its_renderer,
        |app| paints_with(app, "cpu"),
    )
    .only_in(Backend::Window)
    .env(&[(FORCE_CPU, None)])
    .config(|config| config.wgpu_features(wgpu::Features::all())),
    Test::new(
        "a_window_is_painted_on_the_cpu_when_told_to_be",
        shows_its_renderer,
        |app| paints_with(app, "cpu"),
    )
    .only_in(Backend::Window)
    .env(&[(FORCE_CPU, Some("1"))]),
    Test::new("a_transition_ends_at_its_final_colour", fades, |app| {
        app.click(Role::Image, "box");
        app.let_pass(FADE * 2);
        assert_eq!(app.colour_of(Role::Image, "box"), BLUE);
    }),
    Test::new("a_transition_paints_frames_of_its_own", fades, |app| {
        until_at_rest(&[app]);
        app.click(Role::Image, "box");
        app.counts();
        app.let_pass(FADE * 2);
        let counts = app.counts();
        assert!(counts.paints > 1, "it paints with no input: {counts:?}");
    })
    .only_in(Backend::Window),
    Test::new(
        "closing_the_last_window_ends_the_app",
        ends_on_a_click,
        |app| app.click_that_ends_the_app(Role::Button, "close"),
    )
    .config(|config| config.exit_on_close(true))
    .ended(told_once_with_its_view_there),
    Test::new(
        "quitting_ends_the_app_with_its_window_open",
        ends_on_a_click,
        |app| app.click_that_ends_the_app(Role::Button, "quit"),
    )
    .ended(told_once_with_its_view_there),
    Test::new(
        "a_value_sent_as_the_app_ends_is_dropped_and_not_handled",
        sends_as_it_ends,
        |app| app.click_that_ends_the_app(Role::Button, "quit"),
    )
    .ended(sent_and_dropped),
    Test::new(
        "quitting_from_a_handler_closes_the_windows_in_order",
        quits_with_two_windows,
        |app| app.click_that_ends_the_app(Role::Button, "quit"),
    )
    .ended(closed_in_order_with_nothing_left),
    Test::new(
        "quitting_from_a_timer_closes_the_windows_in_order",
        quits_with_two_windows,
        |app| app.click_that_ends_the_app(Role::Button, "quit later"),
    )
    .ended(closed_in_order_with_nothing_left),
    Test::new(
        "an_action_updates_and_paints_the_other_window_it_changes",
        two_windows,
        an_action_updates_and_paints_the_other_window_it_changes,
    ),
    Test::new(
        "an_action_that_changes_nothing_paints_no_window",
        two_windows,
        an_action_that_changes_nothing_paints_no_window,
    ),
    Test::new(
        "a_settle_does_what_a_timer_due_in_it_asked_the_app_for",
        asks_from_a_timer,
        a_settle_does_what_a_timer_due_in_it_asked_the_app_for,
    ),
    Test::new(
        "a_window_that_paints_for_ever_settles",
        paints_for_ever,
        |app| {
            app.click(Role::Image, "box");
            app.let_pass(TIMER);
            assert!(app.counts().paints > 1, "it paints with no input");
            for _ in 0..20 {
                app.click(Role::Image, "box");
            }
        },
    )
    .only_in(Backend::Window),
    Test::new(
        "a_timer_fires_once_its_time_has_passed",
        timer,
        a_timer_fires_once_its_time_has_passed,
    ),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    Test::new(
        "an_x11_window_is_named_by_its_own_app_id_or_the_apps",
        x11::opens_a_named_window,
        |_| {
            assert_eq!(x11::class_of(x11::FIRST), x11::named("org.example.App"));
            assert_eq!(x11::class_of(x11::SECOND), x11::named("org.example.Tool"));
            assert_eq!(
                x11::class_of(x11::INSPECTOR),
                x11::named("org.example.App"),
                "floem's own window"
            );
        },
    )
    .only_in(Backend::Window)
    .env(x11::ONLY)
    .config(|config| config.app_id("org.example.App")),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    Test::new(
        "an_x11_window_with_no_app_id_is_named_after_the_executable",
        x11::opens_a_named_window,
        |_| {
            let executable = std::env::current_exe().unwrap();
            let name = executable.file_name().unwrap().to_str().unwrap();
            assert_eq!(x11::class_of(x11::FIRST), x11::named(name));
            assert_eq!(x11::class_of(x11::SECOND), x11::named("org.example.Tool"));
        },
    )
    .only_in(Backend::Window)
    .env(x11::ONLY),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    Test::new(
        "the_first_x11_window_takes_the_launchers_startup_id",
        x11::opens_a_named_window,
        |_| {
            assert_eq!(x11::startup_id_of(x11::FIRST).as_deref(), Some("launch-1"));
            assert_eq!(x11::startup_id_of(x11::SECOND), None);
            assert_eq!(std::env::var("DESKTOP_STARTUP_ID").unwrap(), "launch-1");
        },
    )
    .only_in(Backend::Window)
    .env(x11::LAUNCHED)
    .config(|config| config.activate(true)),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    Test::new(
        "an_app_that_does_not_activate_leaves_the_launchers_startup_id",
        x11::opens_a_named_window,
        |_| {
            assert_eq!(x11::startup_id_of(x11::FIRST), None);
            assert_eq!(x11::startup_id_of(x11::SECOND), None);
        },
    )
    .only_in(Backend::Window)
    .env(x11::LAUNCHED),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    Test::new(
        "an_x11_window_hidden_as_its_view_is_built_comes_up_once_it_is_shown",
        x11::opens_a_hidden_window,
        |app| {
            let up = x11::ComesUp::watch();
            app.act(Role::Button, "open");
            app.until("both are open", || app.windows().len() == 2);
            app.let_pass(Duration::from_millis(100));
            assert!(!up.has(x11::SECOND), "it was shown for a moment");
            app.act(Role::Button, "show");
            app.until("it is shown", || up.has(x11::SECOND));
        },
    )
    .only_in(Backend::Window)
    .env(x11::ONLY),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    Test::new(
        "an_x11_window_is_where_its_app_says_and_puts_it_at_scale_1",
        x11::moves_its_window,
        |app| an_x11_window_is_where_its_app_says_and_puts_it(app, 1.0),
    )
    .only_in(Backend::Window)
    .env(x11::AT_SCALE_1),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    Test::new(
        "an_x11_window_is_where_its_app_says_and_puts_it_at_scale_2",
        x11::moves_its_window,
        |app| an_x11_window_is_where_its_app_says_and_puts_it(app, 2.0),
    )
    .only_in(Backend::Window)
    .env(x11::AT_SCALE_2),
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    Test::new(
        "the_first_x11_window_given_takes_the_launchers_startup_id",
        x11::given_two_windows,
        |_| {
            assert_eq!(x11::startup_id_of(x11::FIRST).as_deref(), Some("launch-1"));
            assert_eq!(x11::startup_id_of(x11::SECOND), None);
        },
    )
    .only_in(Backend::Window)
    .env(x11::LAUNCHED)
    .config(|config| config.activate(true)),
    Test::new(
        "the_windows_an_app_is_given_open_in_the_order_given",
        given_three_windows,
        |_| assert_eq!(*OPENED.lock().unwrap(), ["a", "b", "c"]),
    ),
    Test::new("a_window_has_its_configured_title", key_counter, |app| {
        assert_eq!(app.windows()[0].title, TITLE);
        let tree = app.tree();
        assert_eq!(tree.queryable_node().label().as_deref(), Some(TITLE));
    }),
    Test::new(
        "a_windows_background_is_the_default_themes",
        |app| bare(app, WindowConfig::default()),
        |app| {
            let background = app.colour_of(Role::Image, "bare");
            assert_eq!(background[3], 255, "opaque: {background:?}");
            assert_ne!(background, WHITE);
        },
    ),
    Test::new(
        "a_window_without_the_default_theme_has_a_white_background",
        |app| bare(app, WindowConfig::default().apply_default_theme(false)),
        |app| assert_eq!(app.colour_of(Role::Image, "bare"), WHITE),
    ),
    Test::new(
        "the_default_theme_paints_a_button",
        |app| dark_button(app, WindowConfig::default()),
        |app| {
            let button = app.colour_of(Role::Button, "blank");
            assert_eq!(button[3], 255, "opaque: {button:?}");
            assert_ne!(button, WHITE);
        },
    ),
    Test::new(
        "a_dark_window_without_the_default_theme_paints_a_button_as_its_white_background",
        |app| dark_button(app, WindowConfig::default().apply_default_theme(false)),
        |app| assert_eq!(app.colour_of(Role::Button, "blank"), WHITE),
    ),
    Test::new(
        "a_transparent_window_has_no_background",
        |app| bare(app, WindowConfig::default().transparent(true)),
        |app| assert_eq!(app.colour_of(Role::Image, "bare"), [0; 4]),
    ),
    Test::new(
        "an_undecorated_windows_timers_run",
        |app| counts(app, WindowConfig::default().undecorated(true)),
        its_timers_run,
    ),
    #[cfg(target_os = "macos")]
    Test::new(
        "the_timers_of_a_macos_window_with_a_hidden_titlebar_run",
        |app| {
            counts(
                app,
                WindowConfig::default().mac_os_config(|mac| mac.hide_titlebar(true)),
            )
        },
        its_timers_run,
    ),
    #[cfg(target_os = "macos")]
    Test::new(
        "an_undecorated_macos_window_hears_that_it_is_maximized_and_restored",
        maximizes,
        |app| {
            for (button, heard) in [
                ("maximize", "[true]"),
                ("restore", "[true, false]"),
                ("toggle", "[true, false, true]"),
                ("toggle", "[true, false, true, false]"),
                ("toggle", "[true, false, true, false, true]"),
            ] {
                app.click(Role::Button, button);
                app.until(heard, || app.tree().query_by_label(heard).is_some());
            }
            // So much is still maximized to AppKit, without a title bar. A toggle fills the rest.
            for (button, missing) in [("28 less high", 28), ("toggle", 0)] {
                app.click(Role::Button, button);
                let missing = format!("{missing} missing");
                app.until(&missing, || app.tree().query_by_label(&missing).is_some());
            }
        },
    )
    .only_in(Backend::Window),
    Test::new(
        "a_window_opens_in_its_configs_theme",
        |app| themed(app, WindowConfig::default().theme_override(Theme::Dark)),
        opened_dark,
    ),
    Test::new(
        "a_window_opens_in_the_apps_global_theme",
        |app| themed(app, WindowConfig::default()),
        opened_dark,
    )
    .config(|config| config.global_theme(Theme::Dark)),
    Test::new(
        "a_windows_own_theme_wins_over_the_global_one",
        |app| themed(app, WindowConfig::default().theme_override(Theme::Dark)),
        opened_dark,
    )
    .config(|config| config.global_theme(Theme::Light)),
    Test::new(
        "a_window_opened_after_the_global_theme_is_set_opens_in_it",
        opens_a_window_after_setting_the_theme,
        |app| {
            app.click(Role::Button, "open");
            opened_dark(&app.other());
        },
    ),
    Test::new(
        "the_window_toggle_turns_a_light_window_dark_and_back",
        |app| with_toggle(app, Theme::Light, || Window::current().toggle_theme()),
        turns_dark_and_back,
    ),
    Test::new(
        "the_global_toggle_turns_a_light_window_dark_and_back",
        |app| with_toggle(app, Theme::Light, Application::toggle_global_theme),
        turns_dark_and_back,
    ),
    Test::new(
        "the_global_toggle_in_a_dark_window_turns_every_window_light_then_dark",
        |app| {
            with_toggle(app, Theme::Dark, Application::toggle_global_theme)
                .open_window(|_| themed_box(), Some(beside(Theme::Light)))
        },
        |app| {
            assert_eq!(app.colour_of(Role::Image, "box"), BLUE);
            app.click(Role::Button, "toggle");
            assert_eq!(app.colour_of(Role::Image, "box"), RED);
            assert_eq!(app.other().colour_of(Role::Image, "box"), RED);
            app.click(Role::Button, "toggle");
            assert_eq!(app.colour_of(Role::Image, "box"), BLUE);
            assert_eq!(app.other().colour_of(Role::Image, "box"), BLUE);
        },
    ),
    Test::new(
        "the_global_toggle_in_a_light_window_leaves_every_window_dark",
        |app| {
            with_toggle(app, Theme::Light, Application::toggle_global_theme)
                .open_window(|_| themed_box(), Some(beside(Theme::Dark)))
        },
        |app| {
            app.click(Role::Button, "toggle");
            assert_eq!(app.colour_of(Role::Image, "box"), BLUE);
            assert_eq!(app.other().colour_of(Role::Image, "box"), BLUE);
        },
    ),
    Test::new(
        "a_window_opened_dark_reads_its_theme_and_toggles_to_light",
        |app| with_toggle(app, Theme::Dark, || Window::current().toggle_theme()),
        |app| {
            app.click(Role::Button, "read");
            app.tree().get_by_label("theme Some(Dark)");
            app.click(Role::Button, "toggle");
            assert_eq!(app.colour_of(Role::Image, "box"), RED);
            app.click(Role::Button, "read");
            app.tree().get_by_label("theme Some(Light)");
        },
    ),
    Test::new(
        "a_window_hears_the_theme_it_opens_in",
        hears_its_theme,
        |app| {
            let tree = app.tree();
            assert!(tree.query_by_label("themes [Dark]").is_some());
        },
    )
    .only_in(Backend::Window),
    Test::of(
        "a_panic_in_the_body_fails_the_test",
        Run::Runner(|| assert_fails_with("inner_body_panics", "the body's own panic")),
    ),
    Test::new("inner_body_panics", key_counter, |_| {
        panic!("the body's own panic")
    })
    .inner(),
    Test::of(
        "a_panic_in_the_app_fails_the_test",
        Run::Runner(|| assert_fails_with("inner_app_panics", "the app's own panic")),
    ),
    Test::new("inner_app_panics", panics_on_a_click, |app| {
        app.click(Role::Image, "box");
    })
    .inner(),
    Test::of(
        "a_panic_in_the_app_fails_a_test_whose_body_catches_its_own_error",
        Run::Runner(|| {
            assert_fails_with(
                "inner_app_panics_and_the_body_passes",
                "the app's own panic",
            );
        }),
    ),
    Test::new(
        "inner_app_panics_and_the_body_passes",
        panics_on_a_click,
        |app| {
            let click = std::panic::AssertUnwindSafe(|| app.click(Role::Image, "box"));
            let _ = std::panic::catch_unwind(click);
        },
    )
    .inner(),
    Test::of(
        "a_diagnostic_the_test_did_not_expect_fails_it",
        Run::Runner(|| assert_fails_with("inner_raises_a_diagnostic", "unexpected diagnostic")),
    )
    .needs_diagnostics(),
    Test::new("inner_raises_a_diagnostic", raises_a_diagnostic, |_| {}).inner(),
    Test::of(
        "a_diagnostic_fails_a_test_that_closed_its_last_window",
        Run::Runner(|| {
            assert_fails_with(
                "inner_raises_a_diagnostic_and_closes",
                "unexpected diagnostic",
            );
        }),
    )
    .needs_diagnostics(),
    Test::new(
        "inner_raises_a_diagnostic_and_closes",
        raises_a_diagnostic,
        |app| {
            assert_eq!(app.request_close(), CloseOutcome::Closed);
        },
    )
    .inner(),
    Test::new(
        "a_diagnostic_the_test_expects_passes",
        raises_a_diagnostic,
        |app| app.expect_diagnostic(DiagnosticKind::DisposedReader),
    )
    .needs_diagnostics(),
    Test::of(
        "a_test_that_never_ends_is_killed_at_its_bound",
        Run::Runner(|| {
            let outcome = run_alone("inner_never_ends", Duration::from_secs(3));
            assert_failed_with(&outcome, "killed at its bound, 3s");
        }),
    ),
    Test::new("inner_never_ends", key_counter, |_| {
        loop {
            std::thread::park();
        }
    })
    .inner(),
    Test::of(
        "a_tests_process_ends_with_its_runner",
        Run::Runner(a_tests_process_ends_with_its_runner),
    ),
    Test::new("inner_holds_a_lock_and_never_ends", key_counter, |_| {
        let _held = Lock::take(&Lock::path());
        loop {
            std::thread::park();
        }
    })
    .inner(),
    Test::of(
        "a_test_for_the_other_backend_is_ignored",
        Run::Runner(|| {
            let name = "window_tests_of_two_processes_take_turns";
            let outcome = wait(start_runner("headless", None, &["--exact", name]), BOUND);
            assert!(outcome.passed(), "{}", outcome.report());
            for expected in [&format!("test {name} ... ignored"), "0 passed", "1 ignored"] {
                assert!(outcome.output.contains(expected), "{}", outcome.report());
            }
        }),
    ),
    Test::of(
        "an_unknown_backend_is_an_error",
        Run::Runner(|| {
            assert_failed_with(
                &wait(start_runner("windows", None, &["--list"]), BOUND),
                "FLOEM_TEST_BACKEND is headless or window, not windows",
            );
        }),
    ),
    Test::of(
        "window_tests_of_two_processes_take_turns",
        Run::RunnerAlone(window_tests_of_two_processes_take_turns),
    )
    .only_in(Backend::Window),
    Test::new("inner_says_when_its_window_is_open", key_counter, |app| {
        let opened = since_the_epoch();
        app.let_pass(Duration::from_millis(200));
        println!("open {} {}", opened, since_the_epoch());
    })
    .inner(),
    Test::of(
        "a_process_killed_during_its_turn_does_not_hold_up_the_next",
        Run::RunnerAlone(a_process_killed_during_its_turn_does_not_hold_up_the_next),
    )
    .only_in(Backend::Window),
];

pub const TITLE: &str = "floem test";

fn window<V: IntoView + 'static>(app: Application, view: fn() -> V) -> Application {
    app.open_window(
        move |_| view(),
        Some(WindowConfig::default().size((400.0, 300.0)).title(TITLE)),
    )
}

const WHITE: [u8; 4] = [255; 4];

/// A window of `config` with a view that paints nothing.
fn bare(app: Application, config: WindowConfig) -> Application {
    app.open_window(
        |_| {
            Empty::new()
                .accessible_role(Role::Image)
                .accessible_label("bare")
                .style(|s| s.size(50.0, 50.0))
        },
        Some(config.size((400.0, 300.0))),
    )
}

const TICKS: u32 = 10;

/// Shows how often its timer rang, up to [`TICKS`], and how often its window was resized.
fn counts(app: Application, config: WindowConfig) -> Application {
    fn tick(ticks: RwSignal<u32>) {
        Timer::after(Duration::from_millis(20), move || {
            ticks.update(|ticks| *ticks += 1);
            if ticks.get_untracked() < TICKS {
                tick(ticks);
            }
        });
    }
    app.open_window(
        |_| {
            let (ticks, resizes) = (RwSignal::new(0), RwSignal::new(0));
            tick(ticks);
            Label::new(move || format!("ticks {} resizes {}", ticks.get(), resizes.get()))
                .on_event_cont(listener::WindowResized, move |_, _| {
                    // The question must not resize the window again.
                    Window::current().is_maximized();
                    resizes.update(|resizes| *resizes += 1)
                })
        },
        Some(config.size((400.0, 300.0))),
    )
}

fn its_timers_run(app: &App) {
    app.until(
        "every timer to have rung, with less than 10 resizes",
        || {
            let tree = app.tree();
            (0..10).any(|resizes| {
                let label = format!("ticks {TICKS} resizes {resizes}");
                tree.query_by_label(&label).is_some()
            })
        },
    );
}

/// Maximizes and restores its undecorated window, and shows what it heard of it.
#[cfg(target_os = "macos")]
fn maximizes(app: Application) -> Application {
    app.open_window(
        |_| {
            let heard = RwSignal::new(Vec::new());
            let (height, highest) = (RwSignal::new(0.0), RwSignal::new(0.0));
            let button = |label: &'static str, action: fn(Window)| {
                Button::new()
                    .children(label)
                    .on_click(move |_| action(Window::current()))
            };
            Stack::vertical()
                .children((
                    button("maximize", |window| window.set_maximized(true)),
                    button("restore", |window| window.set_maximized(false)),
                    button("toggle", |window| window.toggle_maximized()),
                    button("28 less high", |window| {
                        let size = window.inner_bounds().unwrap().size();
                        window.set_inner_size((size.width, size.height - 28.0));
                    }),
                    Label::new(move || format!("{} missing", highest.get() - height.get())),
                    Label::new(move || format!("{:?}", heard.get())),
                ))
                .on_event_cont(listener::WindowResized, move |_, size| {
                    height.set(size.height);
                    highest.update(|highest: &mut f64| *highest = highest.max(size.height));
                })
                .on_event_cont(listener::WindowMaximizeChanged, move |_, maximized| {
                    assert_eq!(Window::current().is_maximized(), *maximized);
                    heard.update(|heard| heard.push(*maximized));
                })
        },
        Some(
            WindowConfig::default()
                .size((400.0, 300.0))
                .undecorated(true),
        ),
    )
}

/// A button without text in a dark window.
fn dark_button(app: Application, config: WindowConfig) -> Application {
    app.open_window(
        |_| {
            Button::new()
                .accessible_label("blank")
                .style(|s| s.size(50.0, 50.0))
        },
        Some(config.size((400.0, 300.0)).theme_override(Theme::Dark)),
    )
}

fn themed(app: Application, config: WindowConfig) -> Application {
    app.open_window(|_| themed_box(), Some(config.size((400.0, 300.0))))
}

/// A box that is blue in the dark theme and red in the light one.
fn themed_box() -> impl IntoView {
    let [r, g, b, a] = RED;
    let light = Color::from_rgba8(r, g, b, a);
    let [r, g, b, a] = BLUE;
    let dark = Color::from_rgba8(r, g, b, a);
    Empty::new()
        .accessible_role(Role::Image)
        .accessible_label("box")
        .style(move |s| {
            s.size(50.0, 50.0)
                .background(light)
                .dark_mode(|s| s.background(dark))
        })
}

fn opens_a_window_after_setting_the_theme(app: Application) -> Application {
    window(app, || {
        Button::new().children("open").on_click(|_| {
            Application::set_global_theme(Theme::Dark);
            Window::open(
                |_| themed_box(),
                Some(WindowConfig::default().size((200.0, 100.0))),
            );
        })
    })
}

fn opened_dark(app: &App) {
    assert_eq!(app.colour_of(Role::Image, "box"), BLUE);
}

/// A window opened in `theme` with a themed box, a button that runs `toggle`, and one that shows
/// what `Window::theme` gives.
fn with_toggle(app: Application, theme: Theme, toggle: fn()) -> Application {
    app.open_window(
        move |_| {
            let read = RwSignal::new(None);
            Stack::vertical().children((
                themed_box(),
                Button::new().children("toggle").on_click(move |_| toggle()),
                Button::new()
                    .children("read")
                    .on_click(move |_| read.set(Window::current().theme())),
                Label::new(move || format!("theme {:?}", read.get())),
            ))
        },
        Some(
            WindowConfig::default()
                .size((400.0, 300.0))
                .position((0.0, 0.0).into())
                .title(TITLE)
                .theme_override(theme),
        ),
    )
}

/// A second window's config, to the right of [`with_toggle`]'s.
fn beside(theme: Theme) -> WindowConfig {
    WindowConfig::default()
        .size((400.0, 300.0))
        .position((450.0, 0.0).into())
        .theme_override(theme)
}

fn turns_dark_and_back(app: &App) {
    assert_eq!(app.colour_of(Role::Image, "box"), RED);
    app.click(Role::Button, "toggle");
    assert_eq!(app.colour_of(Role::Image, "box"), BLUE);
    app.click(Role::Button, "toggle");
    assert_eq!(app.colour_of(Role::Image, "box"), RED);
}

/// Shows the themes its window was told of.
fn hears_its_theme(app: Application) -> Application {
    app.open_window(
        |_| {
            let themes = RwSignal::new(Vec::new());
            Label::new(move || format!("themes {:?}", themes.get()))
                .on_event_cont(listener::ThemeChanged, move |_, theme| {
                    themes.update(|themes| themes.push(*theme))
                })
        },
        Some(
            WindowConfig::default()
                .size((400.0, 300.0))
                .theme_override(Theme::Dark),
        ),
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
    app.tree().get_by_label("keys 1");
}

fn button_and_input(app: Application) -> Application {
    window(app, || {
        let clicks = RwSignal::new(0);
        let text = RwSignal::new(String::new());
        Stack::vertical().children((
            Button::new()
                .children("Add")
                .on_click(move |_| clicks.update(|clicks| *clicks += 1)),
            Label::new(move || format!("clicks {}", clicks.get())),
            TextInput::new_rw(text)
                .accessible_label("Name")
                .style(|s| s.width(200.0)),
        ))
    })
}

fn a_click_on_a_button_runs_its_action(app: &App) {
    app.click(Role::Button, "Add");
    app.tree().get_by_label("clicks 1");
}

fn text_typed_after_a_click_on_an_input_is_its_value(app: &App) {
    app.click(Role::TextInput, "Name");
    app.type_text("ada");
    let tree = app.tree();
    let input = tree.get_by_role_and_label(Role::TextInput, "Name");
    assert_eq!(input.value().as_deref(), Some("ada"));
}

/// Three buttons, each with the number of the double clicks it heard beside it.
fn three_double_click_counters(app: Application) -> Application {
    window(app, || {
        Stack::vertical().children(["one", "two", "three"].map(|name| {
            let heard = RwSignal::new(0);
            Stack::horizontal().children((
                Button::new()
                    .children(name)
                    .on_event_cont(listener::DoubleClick, move |_, _| {
                        heard.update(|heard| *heard += 1);
                    }),
                Label::new(move || format!("{name} heard {}", heard.get())),
            ))
        }))
    })
}

fn double_clicks_are_heard_whatever_was_clicked_before(app: &App) {
    let pause = || app.let_pass(Duration::from_millis(700));
    let assert_heard = |name: &str, heard: usize| {
        app.tree().get_by_label(&format!("{name} heard {heard}"));
    };
    app.click(Role::Button, "one");
    app.click(Role::Button, "two");
    pause();
    for heard in [1, 2] {
        app.double_click(Role::Button, "three");
        assert_heard("three", heard);
        pause();
    }
    app.click(Role::Button, "three");
    assert_heard("three", 2);
    assert_heard("one", 0);
    assert_heard("two", 0);
}

/// A box that a click turns from red to blue and back.
fn coloured_box(app: Application) -> Application {
    window(app, colour_box)
}

fn colour_box() -> impl IntoView {
    let blue = RwSignal::new(false);
    Empty::new()
        .accessible_role(Role::Image)
        .accessible_label("box")
        .style(move |s| {
            let [r, g, b, a] = if blue.get() { BLUE } else { RED };
            s.size(100.0, 100.0)
                .background(Color::from_rgba8(r, g, b, a))
        })
        .on_click(move |_| blue.update(|blue| *blue = !*blue))
}

const RED: [u8; 4] = [200, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 200, 255];

fn a_colour_a_signal_changes_is_painted(app: &App) {
    assert_eq!(app.colour_of(Role::Image, "box"), RED);
    app.click(Role::Image, "box");
    assert_eq!(app.colour_of(Role::Image, "box"), BLUE);
    app.counts();
    // The pointer is on the box already, so only the colour asks for this paint.
    app.click(Role::Image, "box");
    app.until("the new colour is painted", || app.counts().paints > 0);
    assert_eq!(app.colour_of(Role::Image, "box"), RED);
}

/// The times of the frames of the last loop, and whether it is over.
static FRAMES: Mutex<(Vec<Instant>, bool)> = Mutex::new((Vec::new(), true));

const FRAMES_IN_A_LOOP: usize = 40;

/// How long the button "nested" runs the loop of the system inside its handler.
const NESTED_FOR: Duration = Duration::from_millis(100);

/// Runs the system's loop inside the caller, as a dialog that blocks does.
#[cfg(target_os = "macos")]
fn run_loop_for(time: Duration) {
    use objc2_foundation::{NSDate, NSRunLoop};
    let end = NSDate::dateWithTimeIntervalSinceNow(time.as_secs_f64());
    NSRunLoop::currentRunLoop().runUntilDate(&end);
}

#[cfg(not(target_os = "macos"))]
fn run_loop_for(_: Duration) {}

/// Goes on with the loop, with `work` in each frame.
fn frame(id: ViewId, work: Duration) {
    Timer::next_frame(move || {
        let mut frames = FRAMES.lock().unwrap();
        frames.0.push(id.now());
        frames.1 = frames.0.len() == FRAMES_IN_A_LOOP;
        if !frames.1 {
            let end = Instant::now() + work;
            while Instant::now() < end {}
            frame(id, work);
        }
    });
}

/// Buttons that run a loop of frames, each with some work, or change a colour in a transition or
/// a hundred times in a row, or run a loop of the system.
fn loops_of_frames(app: Application) -> Application {
    window(app, loops)
}

fn loops() -> impl IntoView {
    fn change(left: u32, blue: RwSignal<bool>) {
        blue.update(|blue| *blue = !*blue);
        if left > 0 {
            Timer::after(Duration::ZERO, move || change(left - 1, blue));
        }
    }
    let (moves, jumps) = (RwSignal::new(false), RwSignal::new(false));
    let colour = |blue| if blue { css::BLUE } else { css::RED };
    let moving = Empty::new().style(move |s| {
        s.size(20.0, 20.0)
            .transition(Background, Transition::linear(Duration::from_millis(300)))
            .background(colour(moves.get()))
    });
    let jumping = Empty::new().style(move |s| {
        let s = s.size(20.0, 20.0);
        s.background(colour(jumps.get()))
    });
    let button = |name: &'static str| {
        Empty::new()
            .accessible_role(Role::Button)
            .accessible_label(name)
            .style(|s| s.size(20.0, 20.0))
    };
    let loops = [
        ("work 0", 0),
        ("work 3", 3),
        ("work 10", 10),
        ("work 20", 20),
    ];
    let loops = loops.map(|(name, work)| {
        let button = button(name);
        let id = button.view_id();
        button.on_click(move |_| {
            *FRAMES.lock().unwrap() = Default::default();
            frame(id, Duration::from_millis(work));
        })
    });
    let start = button("move").on_click(move |_| moves.set(true));
    let burst = button("burst").on_click(move |_| change(100, jumps));
    let nested = button("nested").on_click(|_| run_loop_for(NESTED_FOR));
    #[cfg(target_os = "macos")]
    let nested = Stack::new().children((
        nested,
        button("watch the display").on_click(|_| display::watch()),
    ));
    let inspect = button("inspect").on_click(|_| Window::current().open_inspector());
    let loops = Stack::new().children(loops);
    Stack::horizontal().children((moving, jumping, start, burst, nested, inspect, loops))
}

/// The times between the frames of the loop the button `name` runs, from the shortest.
fn gaps_of(app: &App, name: &str) -> Vec<f64> {
    app.click(Role::Button, name);
    app.until("the loop ends", || FRAMES.lock().unwrap().1);
    let frames = &FRAMES.lock().unwrap().0;
    let gap = |two: &[Instant]| (two[1] - two[0]).as_secs_f64() * 1e3;
    let mut gaps: Vec<_> = frames.windows(2).map(gap).collect();
    gaps.sort_by(f64::total_cmp);
    gaps
}

fn a_loop_of_frames_that_changes_nothing_runs_at_the_frame_rate(app: &App) {
    let gaps = gaps_of(app, "work 0");
    let middle = gaps[gaps.len() / 2];
    // The fastest screens show about 500 frames a second, the slowest 24.
    assert!((1.9..45.0).contains(&middle), "{gaps:?}");
}

/// The times between the frames of the last loop in their order, in ms. Before the first the clock
/// waits for no frame of the display, so that gap is left out.
#[cfg(target_os = "macos")]
fn gaps_in_order() -> Vec<f64> {
    let frames = &FRAMES.lock().unwrap().0;
    let gap = |two: &[Instant]| (two[1] - two[0]).as_secs_f64() * 1e3;
    frames.windows(2).skip(1).map(gap).collect()
}

#[cfg(target_os = "macos")]
fn a_macos_window_has_the_frames_of_its_display_and_none_at_rest(app: &App) {
    let sorted = gaps_of(app, "work 0");
    let frame = sorted[sorted.len() / 2];
    for work in [0.0, 3.0, 10.0, 20.0] {
        let sorted = gaps_of(app, &format!("work {work}"));
        // Once the app is a whole frame behind, the display calls at that very moment, between two
        // of its frames, and with the next call it is back at them.
        let may_be_late = work > frame;
        let mut since_a_frame = 0.0;
        for gap in gaps_in_order() {
            let was_late = since_a_frame > 0.0;
            since_a_frame += gap;
            let frames = since_a_frame / frame;
            if frames > 0.5 && (frames - frames.round()).abs() < 0.02 {
                since_a_frame = 0.0;
            } else {
                let all = gaps_in_order();
                assert!(may_be_late && !was_late, "{work} of {frame}: {all:?}");
            }
        }
        if work < frame * 0.7 {
            let middle = sorted[sorted.len() / 2];
            assert!(
                (middle - frame).abs() < 0.1,
                "{work} of {frame}: {sorted:?}"
            );
        }
    }
    app.let_pass(Duration::from_millis(100));
    app.counts();
    app.let_pass(Duration::from_millis(500));
    assert_eq!(app.counts().paints, 0, "at rest");
}

/// A clock of its own at the display's rate has frames as far apart, but not at the same times.
#[cfg(target_os = "macos")]
fn the_frames_of_a_macos_window_are_those_of_its_display(app: &App) {
    app.click(Role::Button, "watch the display");
    let sorted = gaps_of(app, "work 0");
    let frame = sorted[sorted.len() / 2];
    let shown = display::SHOWN.lock().unwrap();
    // The clock waits for no frame of the display before the first.
    let off: Vec<_> = FRAMES.lock().unwrap().0[1..]
        .iter()
        .map(|painted| {
            let off = |shown: &Instant| {
                let apart = painted.max(shown).duration_since(*painted.min(shown));
                apart.as_secs_f64() * 1e3
            };
            shown.iter().map(off).fold(f64::INFINITY, f64::min)
        })
        .collect();
    let strays = off.iter().filter(|off| **off > frame * 0.02).count();
    assert!(strays <= 2, "from a frame of the display, in ms: {off:?}");
}

/// The frames of the display that shows the window, by a link of the screen's own.
#[cfg(target_os = "macos")]
mod display {
    use std::{cell::RefCell, rc::Rc, sync::Mutex, time::Instant};

    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::NSApplication;

    use crate::display_calls::{DisplayCalls, DisplayTicks};
    use crate::display_link::DisplayLink;

    pub static SHOWN: Mutex<Vec<Instant>> = Mutex::new(Vec::new());

    thread_local! {
        static LINK: RefCell<Option<DisplayLink>> = const { RefCell::new(None) };
    }

    struct Watch;

    impl DisplayTicks for Watch {
        fn tick(&self, timestamp: Instant) {
            SHOWN.lock().unwrap().push(timestamp);
        }
    }

    pub fn watch() {
        let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
        let screen = app.windows().iter().find_map(|window| window.screen());
        let screen = screen.expect("a window on a screen");
        let view = objc2_app_kit::NSView::new(app.mtm());
        let link = DisplayLink::from_link(&view, Rc::new(Watch), |target, selector| unsafe {
            screen.displayLinkWithTarget_selector(target, selector)
        });
        link.start();
        LINK.set(Some(link));
    }
}

/// The app is not called while one of its handlers runs, and its frames go on after that.
#[cfg(target_os = "macos")]
fn a_run_loop_inside_a_handler_only_holds_the_frames_up(app: &App) {
    app.click(Role::Button, "work 3");
    app.until("the loop is on its way", || {
        FRAMES.lock().unwrap().0.len() > 3
    });
    app.click(Role::Button, "nested");
    assert!(!FRAMES.lock().unwrap().1, "the loop is over too soon");
    app.until("the loop ends", || FRAMES.lock().unwrap().1);
    let gaps = gaps_in_order();
    let held = NESTED_FOR.as_secs_f64() * 1e3 * 0.8;
    let late = gaps.iter().filter(|gap| **gap > held).count();
    assert_eq!(late, 1, "one frame waits for the handler: {gaps:?}");
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn the_frames_are_whole_frames_apart_however_long_each_works(app: &App) {
    let frame = gaps_of(app, "work 0")[0];
    for work in [3.0, 10.0, 20.0] {
        let gaps = gaps_of(app, &format!("work {work}"));
        let whole = |gap: &&f64| {
            let frames = *gap / frame;
            (frames - frames.round()).abs() < 0.01
        };
        // On a busy machine a frame can be asked for so late that the grid starts anew.
        let off = gaps.len() - gaps.iter().filter(whole).count();
        assert!(off <= gaps.len() / 10, "{work}: {off} of {gaps:?}");
        let expected = (work / frame).ceil() * frame;
        let middle = gaps[gaps.len() / 2];
        assert!(
            (middle - expected).abs() < 0.1,
            "{work} of {frame}: {gaps:?}"
        );
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn a_transition_and_a_burst_of_changes_paint_once_a_frame(app: &App) {
    // The transition takes 300 ms, and the hundred changes no longer.
    let most = (300.0 / gaps_of(app, "work 0")[0]) as u64 + 6;
    for name in ["move", "burst"] {
        app.counts();
        app.click(Role::Button, name);
        app.let_pass(Duration::from_millis(500));
        let paints = app.counts().paints;
        assert!((2..=most).contains(&paints), "{name}: {paints} of {most}");
    }
}

/// [`loops_of_frames`] in a window larger than the inspector's: a covered one has no frames.
fn loops_behind_the_inspector(app: Application) -> Application {
    let config = WindowConfig::default().size((1400.0, 1000.0)).title(TITLE);
    app.open_window(|_| loops(), Some(config))
}

fn a_capture_does_not_stop_the_frames(app: &App) {
    gaps_of(app, "work 0");
    app.click(Role::Button, "inspect");
    app.until("the inspector is open", || app.windows().len() == 2);
    // The first capture comes with a change of the focus, which can wake the window by itself. A
    // window waits for the system only after a frame that painted.
    app.click(Role::Button, "burst");
    app.let_pass(Duration::from_millis(500));
    app.other().click(Role::Button, "Recapture");
    gaps_of(app, "work 0");
}

/// How many wheel events `counts_wheel_events` had.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
static TURNS: AtomicUsize = AtomicUsize::new(0);

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn counts_wheel_events(app: Application) -> Application {
    window(app, || {
        let turns = RwSignal::new(0);
        Label::new(move || format!("{} turns", turns.get()))
            .accessible_role(Role::Image)
            .accessible_label("wheel")
            .style(|s| s.size(200.0, 100.0))
            .on_event_stop(listener::PointerWheel, move |_, _| {
                turns.update(|turns| *turns += 1);
                TURNS.fetch_add(1, Ordering::Relaxed);
            })
    })
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn a_hundred_turns_of_the_wheel_paint_a_few_times(app: &App) {
    let wheel = x11::Spot::of(TITLE, app.middle_of(Role::Image, "wheel"));
    app.counts();
    wheel.turn_wheel(100);
    app.until("the wheel has turned", || {
        TURNS.load(Ordering::Relaxed) == 100
    });
    app.let_pass(Duration::from_millis(100));
    let paints = app.counts().paints;
    assert!((1..=5).contains(&paints), "{paints}");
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
    app.tree().get_by_label("asked 1");
    assert_eq!(app.windows().len(), 1);
    assert_eq!(app.request_close(), CloseOutcome::Closed);
    assert_eq!(app.windows(), []);
}

/// The size `resizes_itself`'s canvas last painted at.
static PAINTED: Mutex<Size> = Mutex::new(Size::ZERO);

/// Resizes its window on a click, by a timer the click starts if `later`. Shows the size its
/// window was last told of, over a canvas that fills it.
fn resizes_itself(app: Application, later: bool) -> Application {
    app.open_window(
        move |id| {
            let told = RwSignal::new(None);
            let resize = move || id.set_inner_size(Size::new(500.0, 200.0));
            Stack::new()
                .children((
                    Canvas::new(|_, size| *PAINTED.lock().unwrap() = size)
                        .style(|s| s.absolute().size_full()),
                    Label::new(move || format!("told {:?}", told.get())),
                ))
                .accessible_role(Role::Image)
                .accessible_label("fill")
                .style(|s| s.size_full())
                .on_event_cont(listener::WindowResized, move |_, size| {
                    told.set(Some(*size))
                })
                .on_click(move |_| {
                    if later {
                        Timer::after(TIMER, resize);
                    } else {
                        resize();
                    }
                })
        },
        Some(WindowConfig::default().size((400.0, 300.0))),
    )
}

fn a_window_its_app_resizes_is_laid_out_and_painted_at_its_new_size(app: &App) {
    let before = app.window_info().size;
    app.click(Role::Image, "fill");
    app.until("the window has another size and has painted at it", || {
        let size = app.window_info().size;
        size != before && *PAINTED.lock().unwrap() == size
    });
    let info = app.window_info();
    assert_eq!(
        app.bounds_of(Role::Image, "fill").size(),
        info.size * info.scale,
        "the view fills the window"
    );
    let told = format!("told {:?}", Some(info.size));
    assert!(app.tree().query_by_label(&told).is_some(), "{told}");
}

/// Opens a second window while the first has no GPU resources yet. The second closes itself
/// before it is told of its own.
fn opens_a_window_that_closes_at_once(app: Application) -> Application {
    window(app, || {
        Window::open(
            |id| {
                id.close();
                Empty::new()
            },
            Some(WindowConfig::default().size((200.0, 100.0))),
        );
        Stack::vertical().children((
            colour_box(),
            Button::new().children("open").on_click(|_| {
                Window::open(
                    |_| colour_box(),
                    Some(WindowConfig::default().size((200.0, 100.0))),
                );
            }),
        ))
    })
}

fn a_window_closed_in_the_turn_it_opened_leaves_the_others_running(app: &App) {
    app.until("only the first window is open", || app.windows().len() == 1);
    app.counts();
    app.click(Role::Image, "box");
    // A settle does not wait for the paint, which comes with the next frame.
    app.until("the first window paints", || app.counts().paints > 0);
    assert_eq!(app.colour_of(Role::Image, "box"), BLUE);
    app.click(Role::Button, "open");
    let later = app.other();
    app.until("the later window paints", || later.counts().paints > 0);
    assert_eq!(later.colour_of(Role::Image, "box"), RED);
}

/// A button that counts its clicks, a text input, and a button that opens the same beside it.
fn form() -> impl IntoView {
    let clicks = RwSignal::new(0);
    let text = RwSignal::new(String::new());
    Stack::vertical().children((
        Button::new()
            .children("Add")
            .on_click(move |_| clicks.update(|clicks| *clicks += 1)),
        Label::new(move || format!("clicks {}", clicks.get())),
        TextInput::new_rw(text)
            .accessible_label("Name")
            .style(|s| s.width(200.0)),
        Button::new().children("open").on_click(|_| {
            Window::open(
                |_| form(),
                Some(
                    WindowConfig::default()
                        .size((400.0, 300.0))
                        .position((450.0, 0.0).into()),
                ),
            );
        }),
    ))
}

fn opens_a_form_beside_a_form(app: Application) -> Application {
    app.open_window(
        |_| form(),
        Some(
            WindowConfig::default()
                .size((400.0, 300.0))
                .position((0.0, 0.0).into())
                .title(TITLE),
        ),
    )
}

fn a_second_window_takes_input_of_its_own(app: &App) {
    #[track_caller]
    fn assert_shows(app: &App, clicks: usize, name: &str) {
        let tree = app.tree();
        tree.get_by_label(&format!("clicks {clicks}"));
        let input = tree.get_by_role_and_label(Role::TextInput, "Name");
        assert_eq!(input.value().unwrap_or_default(), name);
    }
    app.click(Role::Button, "open");
    let second = app.other();
    second.click(Role::Button, "Add");
    second.click(Role::TextInput, "Name");
    second.type_text("ada");
    assert_shows(&second, 1, "ada");
    assert_shows(app, 0, "");

    app.click(Role::Button, "Add");
    app.click(Role::Button, "Add");
    app.click(Role::TextInput, "Name");
    app.type_text("bob");
    assert_shows(app, 2, "bob");
    assert_shows(&second, 1, "ada");

    assert_eq!(second.request_close(), CloseOutcome::Closed);
    assert_eq!(app.windows().len(), 1);
    app.click(Role::Button, "Add");
    app.click(Role::TextInput, "Name");
    app.type_text("by");
    assert_shows(app, 3, "bobby");
}

/// Makes floem paint on the CPU if it is 1.
const FORCE_CPU: &str = "FLOEM_FORCE_TINY_SKIA";

/// What `shows_its_renderer`'s window was last painted with.
static RENDERER: Mutex<&str> = Mutex::new("nothing");

/// A red box over a canvas that notes the renderer it is painted with.
fn shows_its_renderer(app: Application) -> Application {
    window(app, || {
        Stack::new().children((
            Canvas::new(|cx, _| {
                *RENDERER.lock().unwrap() = match &**cx {
                    Renderer::Active(_) => "gpu",
                    Renderer::TinySkia(_) => "cpu",
                    _ => "neither",
                };
            })
            .style(|s| s.absolute().size_full()),
            colour_box(),
        ))
    })
}

fn paints_with(app: &App, renderer: &str) {
    app.until("the window has painted", || app.counts().paints > 0);
    let used = *RENDERER.lock().unwrap();
    assert_eq!(used, renderer);
    assert_eq!(app.colour_of(Role::Image, "box"), RED);
}

/// How long `fades`'s box takes to change its colour.
const FADE: Duration = Duration::from_millis(200);

/// [`coloured_box`], with a transition from one colour to the other.
fn fades(app: Application) -> Application {
    window(app, || {
        colour_box().style(|s| s.transition(Background, Transition::linear(FADE)))
    })
}

/// For each `WillTerminate` sent, whether the window's view was still there.
static TOLD: Mutex<Vec<bool>> = Mutex::new(Vec::new());
static VIEW_IS_GONE: AtomicBool = AtomicBool::new(false);

/// Two buttons: one closes the window, one quits the app.
fn ends_on_a_click(app: Application) -> Application {
    app.on_event(|event| {
        if let AppEvent::WillTerminate = event {
            let gone = VIEW_IS_GONE.load(Ordering::SeqCst);
            TOLD.lock().unwrap().push(!gone);
        }
    })
    .open_window(
        |id| {
            Stack::vertical()
                .children((
                    Button::new()
                        .children("close")
                        .on_click(move |_| id.close()),
                    Button::new()
                        .children("quit")
                        .on_click(move |_| Application::quit()),
                ))
                .on_cleanup(|| VIEW_IS_GONE.store(true, Ordering::SeqCst))
        },
        Some(WindowConfig::default().size((400.0, 300.0))),
    )
}

fn told_once_with_its_view_there() {
    assert_eq!(*TOLD.lock().unwrap(), [true], "WillTerminate");
}

/// What became of the value the app of [`sends_as_it_ends`] sent, in order.
static SENT: Mutex<Vec<&str>> = Mutex::new(Vec::new());

/// Sends a value from the drop of what the app itself holds, after its windows have closed.
fn sends_as_it_ends(app: Application) -> Application {
    struct Value;
    impl Drop for Value {
        fn drop(&mut self) {
            SENT.lock().unwrap().push("dropped");
        }
    }
    struct SendOnDrop<F: FnOnce(Value)>(Option<F>);
    impl<F: FnOnce(Value)> Drop for SendOnDrop<F> {
        fn drop(&mut self) {
            SENT.lock().unwrap().push("sent");
            self.0.take().unwrap()(Value);
        }
    }
    let send = Scope::new().create_sender(|_| SENT.lock().unwrap().push("handled"));
    let sends = SendOnDrop(Some(send));
    ends_on_a_click(app).on_event(move |_| {
        let _ = &sends;
    })
}

fn sent_and_dropped() {
    assert_eq!(*SENT.lock().unwrap(), ["sent", "dropped"]);
}

/// What the app of [`quits_with_two_windows`] heard and ran, in order.
static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Started by a view of that app, and ended by its cleanup.
static CHILD: Mutex<Option<Child>> = Mutex::new(None);

fn log(what: impl Into<String>) {
    LOG.lock().unwrap().push(what.into());
}

/// Asks for a timer, a window and a title, none of which a quitting app does.
fn ask_in_vain() {
    Timer::after(Duration::ZERO, || log("a timer fired"));
    Window::open(
        |_| {
            log("a window opened");
            Empty::new()
        },
        None,
    );
    Window::current().set_title("too late");
}

fn quit_with_requests_waiting() {
    ask_in_vain();
    Application::quit();
    ask_in_vain();
}

/// Two windows that log their close and their cleanup, the second with a child process that
/// ignores the hangup. Two buttons of the first quit, one from its action and one from a timer.
fn quits_with_two_windows(app: Application) -> Application {
    let of_app = RwSignal::new(0);
    let logs = move |view: Stack, name: &'static str| {
        let own = RwSignal::new(0);
        view.on_event_cont(listener::WindowCloseRequested, move |_, _| {
            log(format!("{name} asked"));
        })
        .on_event_cont(listener::WindowClosed, move |_, _| {
            own.set(1);
            log(format!("{name} closed"));
            ask_in_vain();
        })
        .on_cleanup(move || {
            own.update(|own| *own += 1);
            of_app.update(|of_app| *of_app += 1);
            let (own, of_app) = (own.get_untracked(), of_app.get_untracked());
            log(format!("{name} cleaned {own} {of_app}"));
            quit_with_requests_waiting();
        })
    };
    let at = |x| {
        WindowConfig::default()
            .size((400.0, 300.0))
            .position((x, 0.0).into())
    };
    app.on_event(|event| {
        if let AppEvent::WillTerminate = event {
            log("terminate");
            ask_in_vain();
        }
    })
    .open_window(
        move |_| {
            let buttons = Stack::vertical().children((
                Button::new()
                    .children("quit")
                    .on_click(move |_| quit_with_requests_waiting()),
                Button::new().children("quit later").on_click(|_| {
                    Timer::after(Duration::ZERO, quit_with_requests_waiting);
                }),
            ));
            logs(buttons, "first")
        },
        Some(at(0.0).title(TITLE)),
    )
    .open_window(
        move |_| {
            #[cfg(unix)]
            let child = std::process::Command::new("sh")
                .args(["-c", "trap '' HUP; exec sleep 60"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("the child starts");
            #[cfg(unix)]
            CHILD.lock().unwrap().replace(child);
            logs(Stack::vertical(), "second").on_cleanup(|| {
                if let Some(child) = CHILD.lock().unwrap().as_mut() {
                    child.kill().expect("the child is there to end");
                }
            })
        },
        Some(at(450.0)),
    )
}

fn closed_in_order_with_nothing_left() {
    let child = CHILD.lock().unwrap().take();
    let killed = child.is_none_or(|mut child| {
        // Gone soon if it was killed. One that was not is ended here.
        let gone = (0..500).any(|_| {
            std::thread::sleep(Duration::from_millis(10));
            child.try_wait().unwrap().is_some()
        });
        let _ = child.kill();
        let _ = child.wait();
        gone
    });
    assert_eq!(
        *LOG.lock().unwrap(),
        [
            "terminate",
            "first closed",
            "first cleaned 2 1",
            "second closed",
            "second cleaned 2 2",
        ]
    );
    assert!(killed, "the child outlived the app");
}

static OPENED: Mutex<Vec<&str>> = Mutex::new(Vec::new());

fn given_three_windows(app: Application) -> Application {
    ["a", "b", "c"].into_iter().fold(app, |app, name| {
        app.open_window(
            move |_| {
                OPENED.lock().unwrap().push(name);
                Empty::new()
            },
            None,
        )
    })
}

/// Two windows side by side, since a window another covers holds back its paints. The first has
/// a button that writes what the second shows, and one that does nothing.
fn two_windows(app: Application) -> Application {
    let presses = RwSignal::new(0);
    let at = |x| {
        WindowConfig::default()
            .size((400.0, 300.0))
            .position((x, 0.0).into())
    };
    app.open_window(
        move |_| {
            Stack::vertical().children((
                Button::new()
                    .children("write")
                    .on_click(move |_| presses.update(|presses| *presses += 1)),
                Button::new().children("nothing").on_click(|_| {}),
            ))
        },
        Some(at(0.0).title(TITLE)),
    )
    .open_window(
        move |_| Label::new(move || format!("presses {}", presses.get())),
        Some(at(450.0)),
    )
}

/// How many frames the windows of `apps` paint in a while with no input.
fn paints_at_rest(apps: &[&App]) -> u64 {
    apps[0].let_pass(Duration::from_millis(150));
    apps.iter().map(|app| app.counts().paints).sum()
}

/// Waits until the windows of `apps` are still: a real one goes on painting for a while after it
/// opens.
fn until_at_rest(apps: &[&App]) {
    apps[0].until("the windows are at rest", || paints_at_rest(apps) == 0);
}

fn an_action_updates_and_paints_the_other_window_it_changes(app: &App) {
    let other = app.other();
    until_at_rest(&[app, &other]);
    for round in 1..=20 {
        app.act(Role::Button, "write");
        // A settle does not wait for the paint, which comes with the next frame.
        let what = format!("round {round}: it paints");
        app.until(&what, || other.counts().paints > 0);
        let text = format!("presses {round}");
        assert!(other.tree().query_by_label(&text).is_some(), "{text}");
    }
}

fn an_action_that_changes_nothing_paints_no_window(app: &App) {
    let other = app.other();
    until_at_rest(&[app, &other]);
    app.act(Role::Button, "nothing");
    assert_eq!(paints_at_rest(&[app, &other]), 0);
}

/// How many times the app was asked for a timer or a window, and how many of them it has made.
static ASKED: AtomicUsize = AtomicUsize::new(0);
static MADE: AtomicUsize = AtomicUsize::new(0);

fn made() {
    MADE.fetch_add(1, Ordering::SeqCst);
}

fn asks_from_a_timer(app: Application) -> Application {
    let button = |label: &'static str, ask: fn()| {
        Button::new().children(label).on_click(move |_| {
            Timer::after(Duration::ZERO, move || {
                ASKED.fetch_add(1, Ordering::SeqCst);
                ask();
            });
        })
    };
    app.open_window(
        move |_| {
            Stack::horizontal().children((
                button("timer", || {
                    Timer::after(Duration::ZERO, made);
                }),
                button("window", || {
                    Window::open(
                        move |id| {
                            made();
                            id.close();
                            "made"
                        },
                        None,
                    );
                }),
            ))
        },
        None,
    )
}

fn a_settle_does_what_a_timer_due_in_it_asked_the_app_for(app: &App) {
    for (label, rounds) in [("timer", 20), ("window", 5)] {
        for round in 0..rounds {
            app.click(Role::Button, label);
            let asked = ASKED.load(Ordering::SeqCst);
            let made = MADE.load(Ordering::SeqCst);
            assert_eq!(made, asked, "{label}, round {round}");
        }
    }
    assert_eq!(ASKED.load(Ordering::SeqCst), 25);
}

fn paints_for_ever(app: Application) -> Application {
    fn next_frame(id: floem::ViewId) {
        Timer::next_frame(move || {
            id.request_paint();
            next_frame(id);
        });
    }
    window(app, || {
        let view = colour_box().into_any();
        let id = view.view_id();
        let mut started = false;
        view.on_event_cont(listener::Click, move |_, _| {
            if !std::mem::replace(&mut started, true) {
                next_frame(id);
            }
        })
    })
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn an_x11_window_is_where_its_app_says_and_puts_it(app: &App, scale: f64) {
    x11::is_at(app, scale, x11::PLACED);
    app.act(Role::Button, "by");
    x11::is_at(app, scale, x11::PLACED + x11::DELTA);
    app.act(Role::Button, "twice");
    x11::is_at(app, scale, x11::PLACED + x11::DELTA * 3.0);
    let moved = x11::PLACED + x11::DELTA * 20.0;
    x11::move_as_a_user_does(moved.origin(), scale);
    x11::is_at(app, scale, moved);
    app.act(Role::Button, "by");
    x11::is_at(app, scale, moved + x11::DELTA);
    app.act(Role::Button, "outer");
    x11::is_at(app, scale, x11::OUTER);
    app.act(Role::Button, "inner");
    x11::is_at(app, scale, x11::INNER);
}

/// Counts the times a timer of [`TIMER`], started by a click on its label, has fired.
fn timer(app: Application) -> Application {
    window(app, || {
        let fired = RwSignal::new(0);
        Label::new(move || format!("fired {}", fired.get())).on_click(move |_| {
            Timer::after(TIMER, move || fired.update(|fired| *fired += 1));
        })
    })
}

const TIMER: Duration = Duration::from_millis(50);

fn a_timer_fires_once_its_time_has_passed(app: &App) {
    app.click(Role::Label, "fired 0");
    app.let_pass(TIMER);
    app.tree().get_by_label("fired 1");
    app.let_pass(TIMER);
    app.tree().get_by_label("fired 1");
}

/// Whether the app has the value [`hears_another_thread`] sends.
static ARRIVED: AtomicBool = AtomicBool::new(false);

/// A click has another thread send a value once the app has gone idle.
fn hears_another_thread(app: Application) -> Application {
    window(app, || {
        let heard = RwSignal::new("nothing");
        Label::new(move || heard.get()).on_click(move |_| {
            let send = Scope::current().create_sender(move |value| {
                heard.set(value);
                ARRIVED.store(true, Ordering::SeqCst);
            });
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                send("a value");
            });
        })
    })
}

fn a_value_from_another_thread_wakes_an_idle_app(app: &App) {
    app.click(Role::Label, "nothing");
    // Asking the app anything would wake it, and so does the end of the click's own settle.
    let started = Instant::now();
    while !ARRIVED.load(Ordering::SeqCst) {
        let waited = started.elapsed();
        assert!(waited < DEFAULT_SETTLE_BOUND / 2, "the app sleeps on");
        std::thread::sleep(Duration::from_millis(5));
    }
    app.let_pass(Duration::ZERO);
    app.tree().get_by_label("a value");
}

/// The values another thread sent while a handler ran a loop inside it, in the order they came,
/// and when that handler ended.
#[cfg(target_os = "macos")]
static NESTED: Mutex<(Vec<usize>, Option<Instant>)> = Mutex::new((Vec::new(), None));

/// How many values are sent while the handler runs.
#[cfg(target_os = "macos")]
const SENT_MEANWHILE: usize = 20;

/// Runs the system's loop inside a timer's action, as a dialog that blocks does, while another
/// thread sends the app values.
#[cfg(target_os = "macos")]
fn runs_a_loop_inside_a_handler(app: Application) -> Application {
    use objc2_foundation::{NSDate, NSRunLoop};

    fn run() {
        let value = |value| {
            Scope::new().create_sender(move |()| {
                let mut nested = NESTED.lock().unwrap();
                assert!(nested.1.is_some(), "{value} came into the handler");
                nested.0.push(value);
            })
        };
        let values: Vec<_> = (0..SENT_MEANWHILE).map(value).collect();
        // The app has an update to do already, so that nothing after the loop wakes it for one.
        Timer::after(Duration::from_secs(3600), || {});
        let sends = std::thread::spawn(move || {
            for send in values {
                std::thread::sleep(Duration::from_millis(4));
                send(());
            }
        });
        while !sends.is_finished() {
            let end = NSDate::dateWithTimeIntervalSinceNow(0.05);
            NSRunLoop::currentRunLoop().runUntilDate(&end);
        }
        NESTED.lock().unwrap().1 = Some(Instant::now());
    }
    window(app, || {
        // Winit's own timer leaves a wake behind when it is due, so a second one, due at once, runs
        // the loop.
        Timer::after(Duration::from_millis(300), || {
            Timer::after(Duration::ZERO, run);
        });
        Empty::new().style(|s| s.size(20.0, 20.0))
    })
}

#[cfg(target_os = "macos")]
fn values_sent_during_a_run_loop_inside_a_handler_come_after_it(_: &App) {
    // Asking the app anything would wake it.
    let started = Instant::now();
    loop {
        let (heard, ended) = NESTED.lock().unwrap().clone();
        if heard.len() == SENT_MEANWHILE {
            assert_eq!(heard, (0..SENT_MEANWHILE).collect::<Vec<_>>());
            return;
        }
        let asleep = ended.map_or(Duration::ZERO, |ended| ended.elapsed());
        assert!(asleep < Duration::from_secs(1), "it sleeps on: {heard:?}");
        assert!(started.elapsed() < DEFAULT_SETTLE_BOUND / 2, "no loop ran");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// How long the queue of [`never_out_of_events`] stays full.
#[cfg(target_os = "macos")]
const FLOOD: Duration = Duration::from_millis(1500);

/// How many events the view has had, and how many had come when another thread's value did.
#[cfg(target_os = "macos")]
static MOVES: Mutex<(usize, Option<usize>)> = Mutex::new((0, None));

/// A view that puts another event into the app's queue for each one it hears, so that the queue
/// has one for as long as [`FLOOD`]. Another thread sends a value meanwhile.
#[cfg(target_os = "macos")]
fn never_out_of_events(app: Application) -> Application {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_foundation::NSPoint;

    fn post_a_move() {
        let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
        let Some(window) = app.windows().firstObject() else {
            return;
        };
        let x = 50.0 + (MOVES.lock().unwrap().0 % 100) as f64;
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            NSEventType::MouseMoved,
            NSPoint::new(x, 100.0),
            NSEventModifierFlags::empty(),
            0.0,
            window.windowNumber(),
            None,
            0,
            0,
            0.0,
        );
        app.postEvent_atStart(&event.unwrap(), false);
    }

    window(app, || {
        let until = std::cell::Cell::new(None);
        Timer::after(Duration::from_millis(500), || {
            let send = Scope::new().create_sender(|()| {
                let mut moves = MOVES.lock().unwrap();
                moves.1 = Some(moves.0);
            });
            std::thread::spawn(move || {
                std::thread::sleep(FLOOD / 5);
                send(());
            });
            // Two, so that one waits while the other is handled.
            post_a_move();
            post_a_move();
        });
        Empty::new()
            .style(|s| s.size_full())
            .on_event_cont(listener::PointerMove, move |_, _| {
                let now = Instant::now();
                let end = until.get().unwrap_or(now + FLOOD);
                until.set(Some(end));
                MOVES.lock().unwrap().0 += 1;
                if now < end {
                    post_a_move();
                }
            })
    })
}

#[cfg(target_os = "macos")]
fn a_value_comes_while_the_queue_is_never_out_of_events(_: &App) {
    // Asking the app anything would wake it.
    std::thread::sleep(Duration::from_millis(700) + FLOOD);
    let (moves, at) = *MOVES.lock().unwrap();
    assert!(moves > 100, "the queue ran out: {moves} events");
    let at = at.expect("the value came");
    assert!(at < moves / 2, "it came after {at} of {moves} events");
}

/// When the app made the view of its window.
#[cfg(target_os = "macos")]
static VIEW_MADE: Mutex<Option<Instant>> = Mutex::new(None);

#[cfg(target_os = "macos")]
fn tells_when_its_view_was_made(app: Application) -> Application {
    window(app, || {
        *VIEW_MADE.lock().unwrap() = Some(Instant::now());
        colour_box()
    })
}

/// What a window's renderer needs can come while AppKit is inside a call of its own. A paint there
/// waits a second for the screen, and the app with it.
#[cfg(target_os = "macos")]
fn a_window_that_opens_does_not_hold_its_app_up(app: &App) {
    app.until("the window has painted", || app.counts().paints > 0);
    app.click(Role::Image, "box");
    app.until("it paints again", || app.counts().paints > 0);
    let took = VIEW_MADE.lock().unwrap().unwrap().elapsed();
    assert!(took < Duration::from_millis(700), "{took:?}");
}

fn panics_on_a_click(app: Application) -> Application {
    window(app, || {
        Empty::new()
            .accessible_role(Role::Image)
            .accessible_label("box")
            .style(|s| s.size(100.0, 100.0))
            .on_click(|_| panic!("the app's own panic"))
    })
}

/// Disposes a signal that an effect outside its scope reads.
fn raises_a_diagnostic(app: Application) -> Application {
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

fn since_the_epoch() -> u128 {
    let now = std::time::SystemTime::now();
    now.duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

/// A file for a [`Lock`] of this test's own.
fn own_lock(test: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{test}-{}.lock", std::process::id()))
}

fn window_tests_of_two_processes_take_turns() {
    let lock = own_lock("turns");
    let args = [
        "--nocapture",
        "--exact",
        "inner_says_when_its_window_is_open",
    ];
    let mut open: Vec<(u128, u128)> = [(); 2]
        .map(|()| start_runner("window", Some(&lock), &args))
        .into_iter()
        .map(|runner| {
            let outcome = wait(runner, BOUND);
            assert!(outcome.passed(), "{}", outcome.report());
            let mut times = outcome
                .output
                .lines()
                .find_map(|line| line.strip_prefix("open "))
                .expect("the inner test says when")
                .split(' ')
                .map(|time| time.parse().unwrap());
            (times.next().unwrap(), times.next().unwrap())
        })
        .collect();
    open.sort();
    assert!(open[0].1 <= open[1].0, "open at the same time: {open:?}");
    let _ = std::fs::remove_file(lock);
}

fn a_tests_process_ends_with_its_runner() {
    let lock = own_lock("orphan");
    let args = ["--exact", "inner_holds_a_lock_and_never_ends"];
    let mut runner = start_runner("headless", Some(&lock), &args);
    let started = Instant::now();
    let wait_until = |held: bool, what: &str| {
        while Lock::is_held(&lock) != held {
            assert!(started.elapsed() < BOUND / 2, "not in time: {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait_until(true, "the test's process runs");
    runner.kill().unwrap();
    runner.wait().unwrap();
    wait_until(false, "the test's process ends");
    let _ = std::fs::remove_file(&lock);
}

fn a_process_killed_during_its_turn_does_not_hold_up_the_next() {
    let lock = own_lock("killed");
    let mut stuck = start_runner("window", Some(&lock), &["--exact", "inner_never_ends"]);
    while !Lock::is_held(&lock) {
        std::thread::sleep(Duration::from_millis(5));
    }
    stuck.kill().unwrap();
    stuck.wait().unwrap();
    let next = start_runner(
        "window",
        Some(&lock),
        &["--exact", "inner_says_when_its_window_is_open"],
    );
    let outcome = wait(next, BOUND);
    assert!(outcome.passed(), "{}", outcome.report());
    let _ = std::fs::remove_file(lock);
}

#[track_caller]
fn assert_fails_with(inner: &str, message: &str) {
    assert_failed_with(&run_alone(inner, BOUND), message);
}

#[track_caller]
fn assert_failed_with(outcome: &Outcome, message: &str) {
    let report = outcome.report();
    assert!(!outcome.passed(), "it passed:\n{report}");
    assert!(report.contains(message), "no {message:?} in:\n{report}");
}
