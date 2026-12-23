use floem::prelude::{palette::css, *};

fn app_view() -> impl IntoView {
    Stack::new()
        .children(
            Scroll::new(
                VirtualStack::new(move || 1..=1000000)
                    .style(|s| {
                        s.flex_col().items_center().class(LabelClass, |s| {
                            s.padding_vert(2.5).width_full().justify_center()
                        })
                    })
                    .style(|s| s.border(1.0).border_color(css::BLUE)),
            )
            .style(|s| {
                s.size(50.pct(), 75.pct())
                    .border(1.0)
                    .border_color(css::RED)
            }),
        )
        .style(|s| {
            s.size(100.pct(), 100.pct())
                .padding_vert(20.0)
                .flex_col()
                .items_center()
                .justify_center()
        })
        .style(|s| s.border(1.0).border_color(css::PINK))
}

fn main() {
    Application::launch(app_view);
}
