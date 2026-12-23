use floem::{imbl, prelude::*};

pub fn dyn_stack_view() -> impl IntoView {
    // With the dyn_stack you can change the stack at runtime by controlling
    // your stack with a signal.

    let long_list: imbl::Vector<i32> = (0..10).collect();
    let long_list = RwSignal::new(long_list);

    let button = Button::new()
        .children("Add an item")
        .on_click(move |_| long_list.update(|list| list.push_back(list.len() as i32 + 1)));

    let stack = Scroll::new(
        Stack::new()
            .keyed_children(
                move || long_list.get(),
                move |item| *item,
                move |item| item.style(|s| s.height(20)),
            )
            .style(|s| s.flex_col()),
    )
    .style(|s| s.flex_grow(1.0_f32).height(200).border(1));

    Stack::vertical()
        .children((button, stack))
        .style(|s| s.row_gap(5).margin_top(10))
}
