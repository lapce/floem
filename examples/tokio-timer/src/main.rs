use std::time::Duration;

use floem::{
    prelude::*,
    reactive::{DerivedRwSignal, Memo},
    receiver_signal::StreamSignal,
    theme::StyleThemeExt,
    unit::Pct,
    views::slider::SliderCustomExprStyle,
};
use tokio::{runtime::Runtime, time::Instant};
use tokio_stream::wrappers::IntervalStream;

fn main() {
    // Multi threaded runtime is required because the main thread is not a real tokio task
    let runtime = Runtime::new().expect("Could not start tokio runtime");

    // We must make it so that the main task is under the tokio runtime so that APIs like
    // tokio::spawn work
    runtime.block_on(async { tokio::task::block_in_place(|| Application::launch(app_view)) })
}

fn app_view() -> impl IntoView {
    // We take maximum duration as 100s for convenience so that
    // one percent represents one second.
    let target_pct = RwSignal::new(100.pct());

    let stream = IntervalStream::new(tokio::time::interval(Duration::from_millis(4)));
    let now = Instant::now();
    let started_at = RwSignal::new(now);
    let current_instant = StreamSignal::with_initial(stream, now);
    let elapsed_time = Memo::<f64>::new(move |_| {
        current_instant
            .get()
            .duration_since(started_at.get())
            .as_secs_f64()
            .min(target_pct.get().0)
    });
    let is_active = move || elapsed_time.get() < target_pct.get().0;

    let progress = DerivedRwSignal::new(
        target_pct,
        move |val| Pct(elapsed_time.get() / val.0 * 100.),
        |val| *val,
    );

    let elapsed_time_label = Label::new(move || {
        format!(
            "{:.1}s",
            if is_active() {
                elapsed_time.get()
            } else {
                target_pct.get().0
            }
        )
    });

    let el_label_bar = Stack::horizontal()
        .children(("Elapsed Time: ", gauge(progress)))
        .style(|s| s.justify_between());

    let dur_label_slider = Stack::horizontal()
        .children(("Duration: ", thin_slider(target_pct)))
        .style(|s| s.justify_between());

    let reset_button = Button::new()
        .children("Reset")
        .action(move || started_at.set(Instant::now()));

    Stack::new()
        .children(
            Stack::vertical()
                .children((
                    el_label_bar,
                    elapsed_time_label,
                    dur_label_slider,
                    reset_button,
                ))
                .style(|s| s.gap(5)),
        )
        .style(|s| {
            s.size(100.pct(), 100.pct())
                .flex_col()
                .items_center()
                .justify_center()
        })
        .on_event_stop(
            el::KeyUp,
            |_,
             KeyEvent {
                 event: KeyboardEvent { key, .. },
                 ..
             }| {
                if *key == Key::Named(NamedKey::F11) {
                    Window::current().open_inspector();
                }
            },
        )
}

/// A slider with a thin bar instead of the default thick bar.
fn thin_slider(
    fill_percent: impl SignalGet<Pct> + SignalUpdate<Pct> + Copy + 'static,
) -> slider::Slider {
    slider::Slider::new_rw(fill_percent)
        .slider_style(|s| s.accent_bar_height(30.pct()).bar_height(30.pct()))
        .style(|s| s.width(200))
}

/// A non-interactive slider that has been repurposed into a progress bar.
fn gauge(fill_percent: impl SignalGet<Pct> + 'static + Copy) -> slider::Slider {
    slider::Slider::new(move || fill_percent.get())
        .slider_style(|s| {
            s.handle_radius(0)
                .bar_radius(25.pct())
                .accent_bar_radius(25.pct())
        })
        .style(move |s| {
            let fill_percent = fill_percent.get().0;
            s.width(200).set_disabled(true).with_theme(move |s, t| {
                s.apply_if(fill_percent == 100., |s| {
                    s.custom(|s: SliderCustomExprStyle| s.accent_bar_color(t.def(|t| t.success())))
                })
            })
        })
}
