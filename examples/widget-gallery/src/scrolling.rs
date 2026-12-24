use floem::{prelude::*, views::editor::text::WrapMethod};

/// A list in a list, and a text with long lines, to try a wheel and a touchpad on.
pub fn scrolling_view() -> impl IntoView {
    let hint = "Swipe past the end of the inner list, over it from the outer one, and sideways in \
                the text. Hold Shift for a wheel.";
    let parts = Stack::horizontal()
        .children((list_in_a_list(), long_lines()))
        .style(|s| s.gap(20));
    Stack::vertical()
        .children((Label::new(hint), parts))
        .style(|s| s.gap(10).padding(10))
}

fn rows(name: &'static str, count: usize) -> impl IntoView {
    let rows = (1..=count).map(move |row| {
        Label::new(format!("{name} {row}")).style(|s| s.height(24).padding_left(8).items_center())
    });
    Stack::vertical().children(rows.collect::<Vec<_>>())
}

fn list_in_a_list() -> impl IntoView {
    let inner = Scroll::new(rows("Inner", 40)).style(|s| {
        s.size(220, 200)
            .margin(10)
            .flex_shrink(0.0)
            .border(1)
            .border_color(palette::css::GRAY)
    });
    let content = Stack::vertical().children((rows("Before", 12), inner, rows("After", 60)));
    Scroll::new(content).style(|s| s.size(270, 500).border(1).border_color(palette::css::GRAY))
}

fn long_lines() -> impl IntoView {
    let line = |line| {
        format!(
            "{line:>3} {}\n",
            "a line longer than the view is wide ".repeat(8)
        )
    };
    TextEditor::new((1..=200).map(line).collect::<String>())
        .editor_style(|s| s.wrap_method(WrapMethod::None))
        .style(|s| s.size(500, 500))
}
