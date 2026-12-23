use floem::{
    peniko::{color::palette, Color},
    prelude::*,
    style::{
        Background, BorderBottom, BorderBottomColor, BorderLeft, BorderLeftColor, BorderRight,
        BorderRightColor, BorderTop, BorderTopColor, Outline, OutlineColor, Style, TextColor,
        Transition,
    },
    style_class,
    unit::DurationUnitExt,
    views,
};

style_class!(pub Button);
style_class!(pub Label);
style_class!(pub Frame);

fn app_view() -> impl IntoView {
    let blue_button = Style::new()
        .background(Color::from_rgb8(137, 145, 160))
        .color(palette::css::WHITE)
        .border(1.0)
        .border_color(Color::from_rgb8(109, 121, 135))
        .hover(|s| s.background(Color::from_rgb8(170, 175, 187)))
        .transition(TextColor, Transition::ease_in_out(60.millis()))
        .transition(BorderLeft, Transition::ease_in_out(60.millis()))
        .transition(BorderTop, Transition::ease_in_out(60.millis()))
        .transition(BorderRight, Transition::ease_in_out(60.millis()))
        .transition(BorderBottom, Transition::ease_in_out(60.millis()))
        .transition(Background, Transition::ease_in_out(60.millis()))
        .transition(Outline, Transition::ease_in_out(100.millis()))
        .focus_visible(|s| {
            s.outline(2.0)
                .outline_color(palette::css::WHITE.with_alpha(0.7))
        })
        .disabled(|s| {
            s.background(palette::css::DARK_GRAY.with_alpha(0.1))
                .border_color(palette::css::BLACK.with_alpha(0.2))
        })
        .active(|s| s.background(palette::css::BLACK.with_alpha(0.4)))
        .padding(5.0)
        .margin(3.0)
        .border_radius(5.0);
    let blue_theme = Style::new()
        .background(Color::from_rgb8(95, 102, 118))
        .transition(Background, Transition::ease_in_out(500.millis()))
        .transition(TextColor, Transition::ease_in_out(500.millis()))
        .color(palette::css::WHITE)
        .class(Button, move |_| blue_button)
        .class(Label, |s| {
            s.margin(4.0)
                .transition(TextColor, Transition::ease_in_out(100.millis()))
        })
        .font_size(12.0);

    let green_button = Style::new()
        .background(Color::from_rgb8(180, 188, 175))
        .disabled(|s| {
            s.background(Color::from_rgb8(180, 188, 175).with_alpha(0.3))
                .border_color(Color::from_rgb8(131, 145, 123).with_alpha(0.3))
                .color(palette::css::GRAY)
        })
        .active(|s| {
            s.background(Color::from_rgb8(95, 105, 88))
                .color(palette::css::WHITE)
        })
        .color(palette::css::BLACK.with_alpha(0.7))
        .border(2.0)
        .transition(TextColor, Transition::ease_in_out(300.millis()))
        .transition(BorderLeftColor, Transition::ease_in_out(300.millis()))
        .transition(BorderTopColor, Transition::ease_in_out(300.millis()))
        .transition(BorderRightColor, Transition::ease_in_out(300.millis()))
        .transition(BorderBottomColor, Transition::ease_in_out(300.millis()))
        .transition(Background, Transition::ease_in_out(300.millis()))
        .transition(Outline, Transition::ease_in_out(200.millis()))
        .transition(OutlineColor, Transition::ease_in_out(200.millis()))
        .outline_color(Color::from_rgba8(131, 145, 123, 0))
        .focus_visible(|s| {
            s.outline(10.0)
                .outline_color(Color::from_rgb8(131, 145, 123).with_alpha(0.3))
        })
        .border_color(Color::from_rgb8(131, 145, 123))
        .hover(|s| s.background(Color::from_rgb8(204, 209, 201)))
        .padding(8.0)
        .border_radius(8.0)
        .margin(6.0);
    let green_theme = Style::new()
        .background(Color::from_rgb8(227, 231, 226))
        .transition(Background, Transition::ease_in_out(500.millis()))
        .class(Button, move |_| green_button)
        .class(Label, |s| {
            s.margin(4.0)
                .transition(TextColor, Transition::ease_in_out(500.millis()))
        })
        .class(Frame, |s| {
            s.border(2.0)
                .border_color(Color::from_rgb8(131, 145, 123).with_alpha(0.2))
                .border_radius(8.0)
                .background(palette::css::WHITE.with_alpha(0.1))
                .padding(12.0)
        })
        .color(palette::css::BLACK.with_alpha(0.5))
        .font_size(16.0);

    let counter = RwSignal::new(0);
    let theme = RwSignal::new(false);

    Stack::new()
        .children(
            Stack::new()
                .children((
                    "Toggle Theme".class(Button).on_click(move |_| {
                        theme.update(|theme| *theme = !*theme);
                    }),
                    Stack::new()
                        .children((
                            views::Label::new(move || format!("Value: {}", counter.get()))
                                .class(Label),
                            "Increment".class(Button).on_click(move |_| {
                                counter.update(|value| *value += 1);
                            }),
                            "Decrement".class(Button).on_click(move |_| {
                                counter.update(|value| *value -= 1);
                            }),
                            "Reset to 0"
                                .class(Button)
                                .on_click(move |_| {
                                    println!("Reset counter pressed"); // will not fire if button is disabled
                                    counter.update(|value| *value = 0);
                                })
                                .style(move |s| s.set_disabled(counter.get() == 0)),
                        ))
                        .class(Frame)
                        .style(|s| s.items_center()),
                ))
                .style(|s| s.items_center()),
        )
        .style(move |_| {
            if theme.get() {
                blue_theme.clone()
            } else {
                green_theme.clone()
            }
            .width_full()
            .height_full()
            .flex_col()
            .items_center()
            .justify_center()
        })
        .window_title(|| "Themes Example".to_string())
        .on_event_stop(
            listener::KeyUp,
            move |_cx,
                  KeyEvent {
                      event: KeyboardEvent { key, .. },
                      ..
                  }| {
                if let Key::Named(NamedKey::F11) = key {
                    Window::current().open_inspector();
                }
            },
        )
}

fn main() {
    Application::launch(app_view);
}
