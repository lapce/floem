use floem::{
    event::TextOverflowChanged,
    prelude::*,
    reactive::{SignalGet, SignalUpdate},
    responsive::ScreenSize,
    unit::UnitExt,
};

fn app_view() -> impl IntoView {
    let is_text_overflown = RwSignal::new(false);

    Stack::new()
        .children({
            (
            Label::new("Resize the window to see the magic").style(|s| {
                s.border(1.0)
                    .border_radius(10.0)
                    .padding(10)
                    .responsive(ScreenSize::XS, |s| s.background(palette::css::CYAN))
                    .responsive(ScreenSize::SM, |s| s.background(palette::css::PURPLE))
                    .responsive(ScreenSize::MD, |s| s.background(palette::css::ORANGE))
                    .responsive(ScreenSize::LG, |s| s.background(palette::css::GREEN))
                    .responsive(ScreenSize::XL, |s| s.background(palette::css::PINK))
                    .responsive(ScreenSize::XXL, |s| s.background(palette::css::RED))
                    .responsive(ScreenSize::range(ScreenSize::XS..ScreenSize::LG), |s| {
                        s.width(90.0.pct()).max_width(500.0)
                    })
                    .responsive(
                        // equivalent to: ScreenSize::range(ScreenSize::LG..)
                        ScreenSize::LG | ScreenSize::XL | ScreenSize::XXL,
                        |s| s.width(300.0),
                    )
            }),
            Label::new(
                "Long text that will overflow on smaller screens since the available width is less",
            )
            .on_event_stop(
                TextOverflowChanged::listener(),
                move |_cx, TextOverflowChanged {is_overflowing, .. }| {
                    is_text_overflown.set(*is_overflowing);
                },
            )
            .style(move |s| {
                s.background(palette::css::DIM_GRAY)
                    .color(palette::css::WHITE_SMOKE)
                    .width(70.pct())
                    .padding(10)
                    .font_size(20.0)
                    .max_width(800.)
                    .text_ellipsis()
            }),
            Stack::horizontal().children((
                Label::new("The text fits in the available width?:"),
                Label::new(move || {
                    if is_text_overflown.get() {"No" } else {"Yes" }.to_string()
                })
                .style(move |s| {
                    s.color(if is_text_overflown.get() {
                        palette::css::RED
                    } else {
                        palette::css::GREEN
                    })
                    .font_bold()
                }),
            ))
            .style(|s| s.padding(10)),
        )
        })
        .style(|s| {
            s.size(100.pct(), 100.pct())
                .flex_col()
                .gap(10)
                .justify_center()
                .items_center()
                .padding(20)
        })
        .on_event_stop(
            listener::KeyUp,
            move |_cx,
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

fn main() {
    Application::launch(app_view);
}
