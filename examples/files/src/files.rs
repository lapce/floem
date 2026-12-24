use floem::ParentView;
use floem::{
    file::{FileDialog, FileInfo, FileSpec},
    reactive::{RwSignal, SignalGet, SignalUpdate},
    text::FontWeight,
    views::{Button, Decorators, Label, Stack},
    IntoView,
};

pub fn files_view() -> impl IntoView {
    let files = RwSignal::new(String::new());
    let view = Stack::horizontal()
        .children((
            Button::new().children("Select file").on_click(move |_| {
                FileDialog::new()
                    .force_starting_directory("/")
                    .title("Select file")
                    .allowed_types(vec![FileSpec {
                        name: "text",
                        extensions: &["txt", "rs", "md"],
                    }])
                    .open(move |file_info| {
                        if let Some(file) = file_info {
                            println!("Selected file: {:?}", file.paths());
                            files.set(display_files(file));
                        }
                    });
            }),
            Button::new()
                .children("Select multiple files")
                .on_click(move |_| {
                    FileDialog::new()
                        .multi_selection()
                        .title("Select file")
                        .allowed_types(vec![FileSpec {
                            name: "text",
                            extensions: &["txt", "rs", "md"],
                        }])
                        .open(move |file_info| {
                            if let Some(file) = file_info {
                                println!("Selected file: {:?}", file.paths());
                                files.set(display_files(file));
                            }
                        });
                }),
            Button::new().children("Select folder").on_click(move |_| {
                FileDialog::new()
                    .select_directories()
                    .title("Select Folder")
                    .open(move |file_info| {
                        if let Some(file) = file_info {
                            println!("Selected folder: {:?}", file.paths());
                            files.set(display_files(file));
                        }
                    });
            }),
            Button::new()
                .children("Select multiple folder")
                .on_click(move |_| {
                    FileDialog::new()
                        .select_directories()
                        .multi_selection()
                        .title("Select multiple Folder")
                        .open(move |file_info| {
                            if let Some(file) = file_info {
                                println!("Selected folder: {:?}", file.paths());
                                files.set(display_files(file));
                            }
                        });
                }),
            Button::new().children("Save file").on_click(move |_| {
                FileDialog::new()
                    .default_name("floem.file")
                    .title("Save file")
                    .save(move |file_info| {
                        if let Some(file) = file_info {
                            println!("Save file to: {:?}", file.paths());
                            files.set(display_files(file));
                        }
                    });
            }),
        ))
        .style(|s| s.justify_center().gap(10));

    Stack::vertical()
        .children((
            view,
            Stack::horizontal().children((
                "Path(s): ".style(|s| s.font_weight(FontWeight::BOLD)),
                Label::new(move || files.get()),
            )),
        ))
        .style(|s| {
            s.row_gap(5)
                .padding(10)
                .width_full()
                .height_full()
                .items_center()
                .justify_center()
        })
}

fn display_files(file: FileInfo) -> String {
    let paths: Vec<&str> = file.paths().iter().filter_map(|p| p.to_str()).collect();
    paths.join("\n")
}
