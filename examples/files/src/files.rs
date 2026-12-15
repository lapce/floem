use floem::ParentView;
use floem::{
    action::{open_file, save_as},
    file::{FileDialogOptions, FileInfo, FileSpec},
    reactive::{RwSignal, SignalGet, SignalUpdate},
    text::FontWeight,
    views::{Button, Decorators, Label, Stack},
    IntoView,
};

pub fn files_view() -> impl IntoView {
    let files = RwSignal::new(String::new());
    let view = Stack::horizontal()
        .children((
            Button::new().children("Select file").action(move || {
                open_file(
                    FileDialogOptions::new()
                        .force_starting_directory("/")
                        .title("Select file")
                        .allowed_types(vec![FileSpec {
                            name: "text",
                            extensions: &["txt", "rs", "md"],
                        }]),
                    move |file_info| {
                        if let Some(file) = file_info {
                            println!("Selected file: {:?}", file.path);
                            files.set(display_files(file));
                        }
                    },
                );
            }),
            Button::new()
                .children("Select multiple files")
                .action(move || {
                    open_file(
                        FileDialogOptions::new()
                            .multi_selection()
                            .title("Select file")
                            .allowed_types(vec![FileSpec {
                                name: "text",
                                extensions: &["txt", "rs", "md"],
                            }]),
                        move |file_info| {
                            if let Some(file) = file_info {
                                println!("Selected file: {:?}", file.path);
                                files.set(display_files(file));
                            }
                        },
                    );
                }),
            Button::new().children("Select folder").action(move || {
                open_file(
                    FileDialogOptions::new()
                        .select_directories()
                        .title("Select Folder"),
                    move |file_info| {
                        if let Some(file) = file_info {
                            println!("Selected folder: {:?}", file.path);
                            files.set(display_files(file));
                        }
                    },
                );
            }),
            Button::new()
                .children("Select multiple folder")
                .action(move || {
                    open_file(
                        FileDialogOptions::new()
                            .select_directories()
                            .multi_selection()
                            .title("Select multiple Folder"),
                        move |file_info| {
                            if let Some(file) = file_info {
                                println!("Selected folder: {:?}", file.path);
                                files.set(display_files(file));
                            }
                        },
                    );
                }),
            Button::new().children("Save file").action(move || {
                save_as(
                    FileDialogOptions::new()
                        .default_name("floem.file")
                        .title("Save file"),
                    move |file_info| {
                        if let Some(file) = file_info {
                            println!("Save file to: {:?}", file.path);
                            files.set(display_files(file));
                        }
                    },
                );
            }),
        ))
        .style(|s| s.justify_center().gap(10));

    Stack::vertical()
        .children((
            view,
            Stack::horizontal().children((
                "Path(s): ".style(|s| s.font_weight(FontWeight::BOLD)),
                Label::derived(move || files.get()),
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
    let paths: Vec<&str> = file.path.iter().filter_map(|p| p.to_str()).collect();
    paths.join("\n")
}
