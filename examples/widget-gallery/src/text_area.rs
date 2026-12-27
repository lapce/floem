use floem::prelude::*;

use crate::form::{form, form_item};

pub fn text_area_view() -> impl IntoView {
    let text = RwSignal::new("One line,\nand another.".to_string());
    let message = RwSignal::new(String::new());
    let digits = RwSignal::new("123".to_string());
    let sent = RwSignal::new(Vec::<String>::new());

    form([
        form_item(
            "Text area:",
            TextArea::new_rw(text).style(|s| s.width(300.0)),
        ),
        form_item(
            "One row, then up to 120 high:",
            TextArea::new_rw(text)
                .rows(1)
                .style(|s| s.width(300.0).max_height(120.0)),
        ),
        form_item(
            "Enter sends:",
            Stack::vertical()
                .children((
                    TextArea::new_rw(message)
                        .rows(1)
                        .placeholder("Message")
                        .on_enter(move |text| {
                            if !text.trim().is_empty() {
                                sent.update(|sent| sent.push(text));
                                message.set(String::new());
                            }
                        })
                        .style(|s| s.max_height(120.0)),
                    Label::new(move || sent.get().join("\n")),
                ))
                .style(|s| s.width(300.0).gap(10.0)),
        ),
        form_item(
            "Digits alone:",
            TextArea::new(move || digits.get())
                .on_change(move |text| {
                    // Setting the value, though it is the same, puts the area's text back.
                    let is_number = text.chars().all(|c| c.is_ascii_digit() || c == '\n');
                    digits.set(if is_number {
                        text
                    } else {
                        digits.get_untracked()
                    });
                })
                .style(|s| s.width(300.0)),
        ),
        form_item(
            "Disabled:",
            TextArea::new_rw(text).style(|s| s.width(300.0).set_disabled(true)),
        ),
    ])
}
