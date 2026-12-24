use floem::{
    AnyView,
    prelude::*,
    taffy::prelude::{auto, fr},
    text::FontWeight,
};

/// The items of a form, each from [`form_item`].
pub fn form(items: impl IntoIterator<Item = Vec<AnyView>>) -> impl IntoView {
    Stack::new()
        .children(items.into_iter().flatten().collect::<Vec<_>>())
        .style(|s| {
            s.grid()
                .grid_template_columns([auto(), fr(1.)])
                // .justify_center()
                // .items_center()
                .row_gap(20)
                .column_gap(10)
                .padding(30)
        })
        .debug_name("Form")
}

pub fn form_item<V: IntoView + 'static>(
    item_label: impl IntoView + 'static,
    view: V,
) -> Vec<AnyView> {
    let label_view = item_label.style(|s| s.font_weight(FontWeight::BOLD));

    (label_view, view).into_views()
}
