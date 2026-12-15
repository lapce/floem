use floem::{
    kurbo::Size,
    prelude::*,
    style::AlignContent,
    window::{new_window, WindowConfig},
};

pub mod draggable_sidebar;
pub mod holy_grail;
pub mod left_sidebar;
pub mod right_sidebar;
pub mod tab_navigation;

fn list_item<V: IntoView + 'static>(name: String, view_fn: impl Fn() -> V) -> impl IntoView {
    Stack::horizontal()
        .children((
            name.style(|s| s.width_full()),
            Stack::new()
                .children(view_fn())
                .style(|s| s.width_full().justify_content(AlignContent::END)),
        ))
        .style(|s| s.width(250))
}

fn app_view() -> impl IntoView {
    Stack::vertical()
        .children((
            Label::derived(move || String::from("Static layouts"))
                .style(|s| s.font_size(30.0).margin_bottom(15.0)),
            list_item(String::from("Left sidebar"), move || {
                Button::new().children("Open").action(|| {
                    new_window(
                        |_| left_sidebar::left_sidebar_view(),
                        Some(
                            WindowConfig::default()
                                .size(Size::new(700.0, 400.0))
                                .title("Left sidebar"),
                        ),
                    );
                })
            }),
            list_item(String::from("Right sidebar"), move || {
                Button::new().children("Open").action(|| {
                    new_window(
                        |_| right_sidebar::right_sidebar_view(),
                        Some(
                            WindowConfig::default()
                                .size(Size::new(700.0, 400.0))
                                .title("Right sidebar"),
                        ),
                    );
                })
            }),
            list_item(String::from("Holy grail"), move || {
                Button::new().children("Open").action(|| {
                    new_window(
                        |_| holy_grail::holy_grail_view(),
                        Some(
                            WindowConfig::default()
                                .size(Size::new(700.0, 400.0))
                                .title("Holy Grail"),
                        ),
                    );
                })
            }),
            Label::derived(move || String::from("Interactive layouts"))
                .style(|s| s.font_size(30.0).margin_top(15.0).margin_bottom(15.0)),
            list_item(String::from("Tab navigation"), move || {
                Button::new().children("Open").action(|| {
                    new_window(
                        |_| tab_navigation::tab_navigation_view(),
                        Some(
                            WindowConfig::default()
                                .size(Size::new(400.0, 250.0))
                                .title("Tab navigation"),
                        ),
                    );
                })
            }),
            list_item(String::from("Draggable sidebar"), move || {
                Button::new().children("Open").action(|| {
                    new_window(
                        |_| draggable_sidebar::draggable_sidebar_view(),
                        Some(
                            WindowConfig::default()
                                .size(Size::new(700.0, 400.0))
                                .title("Draggable sidebar"),
                        ),
                    );
                })
            }),
        ))
        .style(|s| {
            s.flex_col()
                .width_full()
                .height_full()
                .padding(10.0)
                .row_gap(10.0)
        })
        .on_event_stop(
            listener::KeyUp,
            move |_cx,
                  KeyEvent {
                      event: KeyboardEvent { key, .. },
                      ..
                  }| {
                if let Key::Named(NamedKey::F11) = key {
                    floem::action::inspect();
                }
            },
        )
        .window_title(|| String::from("Layout examples"))
}

fn main() {
    floem::launch(app_view);
}
