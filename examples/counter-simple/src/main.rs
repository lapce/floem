use floem::prelude::*;

fn main() {
    Application::launch(counter_view);
}

fn counter_view() -> impl IntoView {
    let mut counter = RwSignal::new(0);

    Stack::horizontal()
        .children((
            Button::new()
                .children(("Increment", Label::new("+1").style(|s| s.color(css::GRAY))))
                .style(|s| s.gap(6))
                .on_click(move |_| counter += 1),
            Label::new(move || format!("Value: {counter}")),
            Button::new()
                .children("Decrement")
                .on_click(move |_| counter -= 1),
        ))
        .style(|s| s.size_full().items_center().justify_center().gap(10))
}
