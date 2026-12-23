use floem::prelude::*;

mod dyn_stack;
mod stack;
mod stack_from_iter;
mod virtual_stack;

pub fn stacks_view() -> impl IntoView {
    let basic_stack = Stack::vertical()
        .children((
            "stack".style(|s| s.font_size(16.0)),
            "From signal: false",
            "From iter: false",
            "Renders off-screen: true",
            stack::stack_view(),
        ))
        .style(|s| s.gap(5).width(25.pct()));

    let stack_from_iter = Stack::vertical()
        .children((
            "stack_from_iter".style(|s| s.font_size(16.0)),
            "From signal: false",
            "From iter: true",
            "Renders off-screen: true",
            stack_from_iter::stack_from_iter_view(),
        ))
        .style(|s| s.gap(5).width(25.pct()));

    let dyn_stack = Stack::vertical()
        .children((
            "dyn_stack".style(|s| s.font_size(16.0)),
            "From signal: true",
            "From iter: true",
            "Renders off-screen: true",
            dyn_stack::dyn_stack_view(),
        ))
        .style(|s| s.gap(5).width(25.pct()));

    let virtual_stack = Stack::vertical()
        .children((
            "virtual_stack".style(|s| s.font_size(16.0)),
            "From signal: true",
            "From iter: true",
            "Renders off-screen: false",
            virtual_stack::virtual_stack_view(),
        ))
        .style(|s| s.flex_col().row_gap(5).width(25.pct()));

    Stack::horizontal()
        .children((basic_stack, stack_from_iter, dyn_stack, virtual_stack))
        .style(|s| {
            s.flex()
                .margin(20)
                .width_full()
                .height_full()
                .column_gap(10)
        })
        .on_event_stop(
            listener::KeyUp,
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
