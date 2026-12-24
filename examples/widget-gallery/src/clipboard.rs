use floem::{Clipboard, prelude::*};

use crate::form::{form, form_item};

pub fn clipboard_view() -> impl IntoView {
    let text1 = RwSignal::new(String::new());
    let text2 = RwSignal::new("-".to_string());

    form([
        form_item(
            "Simple copy",
            Button::new()
                .children("Copy the answer")
                .on_click(move |_| {
                    let _ = Clipboard::set_contents("42".to_string());
                }),
        ),
        form_item(
            "Copy from input",
            Stack::horizontal()
                .children((
                    TextInput::new(text1).style(|s| s.width_full().min_width(150)),
                    Button::new()
                        .children("Copy")
                        .style(|s| s.flex_shrink(0.0_f32))
                        .on_click(move |_| {
                            let _ = Clipboard::set_contents(text1.get());
                        }),
                ))
                .style(|s| s.gap(5)),
        ),
        form_item(
            "Get clipboard",
            Stack::vertical().children((
                Button::new().children("Get clipboard").on_click(move |_| {
                    if let Ok(content) = Clipboard::get_contents() {
                        text2.set(content);
                    }
                }),
                Label::new(move || text2.get()),
            )),
        ),
    ])
}
