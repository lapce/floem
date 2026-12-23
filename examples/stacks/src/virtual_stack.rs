use floem::{imbl, prelude::*};

pub fn virtual_stack_view() -> impl IntoView {
    // A virtual list is optimized to only render the views that are visible
    // making it ideal for large lists with a lot of views.

    let long_list: imbl::Vector<i32> = (0..1000000).collect();
    let long_list = RwSignal::new(long_list);

    let button = Button::new()
        .children("Add an item")
        .on_click(move |_| long_list.update(|list| list.push_back(list.len() as i32 + 1)));

    let virtual_stack =
        Scroll::new(VirtualStack::new(move || long_list.get()).style(|s| s.flex_col()))
            .style(|s| s.flex_grow(1.0_f32).height(200).border(1));

    Stack::horizontal()
        .children((button, virtual_stack))
        .style(|s| s.flex_col().row_gap(5).margin_top(10))
}
