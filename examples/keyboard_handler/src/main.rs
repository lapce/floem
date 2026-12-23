use floem::{prelude::*, unit::UnitExt, views::Decorators, IntoView};

fn app_view() -> impl IntoView {
    Stack::new()
        .children("Example: Keyboard event handler".style(|s| s.padding(10.0)))
        .style(|s| {
            s.size(100.pct(), 100.pct())
                .flex_col()
                .items_center()
                .justify_center()
                .keyboard_navigable()
        })
        .on_event_stop(
            listener::KeyDown,
            move |_cx,
                  KeyEvent {
                      event: KeyboardEvent { code, key, .. },
                      ..
                  }| {
                if *key == Key::Character("q".into()) {
                    println!("Goodbye :)");
                    std::process::exit(0)
                }
                println!("Key pressed in KeyCode: {:?}", code);
            },
        )
}

fn main() {
    Application::launch(app_view);
}
