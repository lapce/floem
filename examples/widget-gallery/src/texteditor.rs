use floem::{
    prelude::*,
    views::editor::{
        command::{Command, CommandExecuted},
        core::{
            command::EditCommand, cursor::CursorAffinity, editor::EditType, selection::Selection,
        },
        text::{SimpleStyling, default_dark_color},
    },
};

pub fn editor_view() -> impl IntoView {
    let text = std::env::args()
        .nth(1)
        .map(|s| std::fs::read_to_string(s).unwrap());
    let text = text.as_deref().unwrap_or("Hello world");

    let hide_gutter_a = RwSignal::new(false);

    let editor_a = TextEditor::new(text)
        .styling(SimpleStyling::new())
        .style(|s| s.size_full().flex_basis(0.0).flex_grow(1.0_f32))
        .editor_style(default_dark_color)
        .editor_style(move |s| s.hide_gutter(hide_gutter_a.get()));
    let editor_b = editor_a
        .shared_editor()
        .editor_style(default_dark_color)
        .editor_style(move |s| s.hide_gutter(!hide_gutter_a.get()))
        .style(|s| s.size_full().flex_basis(0.0).flex_grow(1.0_f32))
        .pre_command(|ev| {
            if matches!(ev.cmd, Command::Edit(EditCommand::Undo)) {
                println!("Undo command executed on editor B, ignoring!");
                return CommandExecuted::Yes;
            }
            CommandExecuted::No
        })
        .update(|_| {
            // This hooks up to both editors!
            println!("Editor changed");
        })
        .placeholder("Some placeholder text");
    let doc = editor_a.doc();

    Stack::new()
        .children((
            editor_a,
            editor_b,
            Stack::new()
                .children((
                    Button::new().children("Clear").on_click(move |_| {
                        doc.edit_single(
                            Selection::region(0, doc.text().len(), CursorAffinity::Backward),
                            "",
                            EditType::DeleteSelection,
                        );
                    }),
                    Button::new().children("Flip Gutter").on_click(move |_| {
                        hide_gutter_a.update(|hide| *hide = !*hide);
                    }),
                ))
                .style(|s| {
                    s.width_full()
                        .flex_row()
                        .items_center()
                        .justify_center()
                        .gap(10)
                }),
        ))
        .style(|s| {
            s.size(100.pct(), 50.pct())
                .min_size(300, 800)
                .flex_col()
                .gap(10)
                .items_center()
                .justify_center()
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
