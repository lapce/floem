use floem::ParentView;
use floem::{
    views::{Decorators, Stack},
    IntoView,
};

pub fn stack_from_iter_view() -> impl IntoView {
    // Stack::vertical() and Stack::horizontal() set a flex direction of their own.

    let collection: Vec<usize> = (0..10).collect();

    Stack::new()
        .children(collection.into_iter().map(|val| format!("Item {val}")))
        .style(|s| s.flex_col().row_gap(5).margin_top(10))
}
