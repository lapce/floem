use std::path::PathBuf;

#[cfg(not(target_arch = "wasm32"))]
use floem_reactive::Scope;

/// A type of file a [`FileDialog`] offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileSpec {
    /// A human readable name, describing this file type.
    ///
    /// This is used in the Windows file dialog, where the user can select
    /// from a dropdown the type of file they would like to choose.
    ///
    /// This should not include the file extensions; they will be added automatically.
    /// For instance, if we are describing Word documents, the name would be "Word Document",
    /// and the displayed string would be "Word Document (*.doc)".
    pub name: &'static str,
    /// The file extensions used by this file type.
    ///
    /// This should not include the leading '.'.
    pub extensions: &'static [&'static str],
}

/// What the user chose in a [`FileDialog`].
#[derive(Debug, Clone)]
pub struct FileInfo {
    /// The files the user chose.
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `FileInfo::paths`")]
    pub path: Vec<PathBuf>,
    /// The selected file format.
    ///
    /// If there are multiple different formats available
    /// this allows understanding the kind of format that the user expects the file
    /// to be written in. Examples could be Blender 2.4 vs Blender 2.6 vs Blender 2.8.
    /// [`paths`](Self::paths) already has the extension that goes with it.
    pub format: Option<FileSpec>,
}

#[allow(deprecated)]
impl FileInfo {
    #[cfg(not(target_arch = "wasm32"))]
    fn new(paths: Vec<PathBuf>) -> Self {
        Self {
            path: paths,
            format: None,
        }
    }

    /// The files or directories the user chose, one unless the dialog allows
    /// [several](FileDialog::multi_selection).
    pub fn paths(&self) -> &[PathBuf] {
        &self.path
    }

    /// [`Self::paths`].
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `FileInfo::paths`")]
    pub fn path(&self) -> &Vec<PathBuf> {
        &self.path
    }
}

/// The platform's dialog to choose files to open, or a file to save to.
///
/// ```no_run
/// use floem::prelude::*;
/// use floem::{FileDialog, FileSpec};
///
/// fn open_button(name: RwSignal<String>) -> Button {
///     Button::new().children("Open").on_click(move |_| {
///         FileDialog::new()
///             .title("Open a note")
///             .allowed_types(vec![FileSpec {
///                 name: "text",
///                 extensions: &["txt", "md"],
///             }])
///             .open(move |chosen| {
///                 if let Some(files) = chosen {
///                     name.set(files.paths()[0].display().to_string());
///                 }
///             });
///     })
/// }
/// ```
///
/// There is no such dialog on the web.
#[derive(Debug, Clone, Default)]
pub struct FileDialog {
    pub(crate) title: Option<String>,
    pub(crate) default_name: Option<String>,
    pub(crate) allowed_types: Option<Vec<FileSpec>>,
    pub(crate) select_directories: bool,
    pub(crate) multi_selection: bool,
    pub(crate) starting_directory: Option<PathBuf>,
}

impl FileDialog {
    /// A dialog with the platform's own title and no filter, to choose one file.
    pub fn new() -> FileDialog {
        FileDialog::default()
    }

    /// Lets the user choose a directory instead of a file. Only for [`open`](Self::open).
    pub fn select_directories(mut self) -> Self {
        self.select_directories = true;
        self
    }

    /// Lets the user choose several files or directories. Only for [`open`](Self::open).
    pub fn multi_selection(mut self) -> Self {
        self.multi_selection = true;
        self
    }

    /// Set the file types the user is allowed to select, or to save as.
    ///
    /// This filter is only applied to files and [packages], but not to directories.
    ///
    /// An empty collection is treated as no filter.
    ///
    /// # macOS
    ///
    /// These file types also apply to directories to define [packages].
    /// Which means the directories that match the filter are no longer considered directories.
    /// The packages are defined by this collection even in *directories mode*.
    ///
    /// [packages]: #packages
    pub fn allowed_types(mut self, types: Vec<FileSpec>) -> Self {
        // An empty vector can cause platform issues, so treat it as no filter
        if types.is_empty() {
            self.allowed_types = None;
        } else {
            self.allowed_types = Some(types);
        }
        self
    }

    /// Sets the file name the dialog suggests. Only for [`save`](Self::save).
    pub fn default_name(mut self, default_name: impl Into<String>) -> Self {
        self.default_name = Some(default_name.into());
        self
    }

    /// Set the title text of the dialog.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Force the starting directory to the specified `path`.
    ///
    /// # User experience
    ///
    /// This should almost never be used because it overrides the OS choice,
    /// which will usually be a directory that the user recently visited.
    pub fn force_starting_directory(mut self, path: impl Into<PathBuf>) -> Self {
        self.starting_directory = Some(path.into());
        self
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl FileDialog {
    /// Asks the user for files to open.
    ///
    /// `chosen` runs once, in the window this is called from: with the files, or with `None` if
    /// the user chose none.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn open(self, chosen: impl FnOnce(Option<FileInfo>) + 'static) {
        self.show(chosen, |dialog| {
            let native = dialog.to_native();
            match (dialog.select_directories, dialog.multi_selection) {
                (true, true) => native.pick_folders(),
                (true, false) => native.pick_folder().map(|path| vec![path]),
                (false, true) => native.pick_files(),
                (false, false) => native.pick_file().map(|path| vec![path]),
            }
        });
    }

    /// Asks the user for a file to save to.
    ///
    /// `chosen` runs once, in the window this is called from: with the file, or with `None` if the
    /// user chose none.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn save(self, chosen: impl FnOnce(Option<FileInfo>) + 'static) {
        self.show(chosen, |dialog| {
            let native = dialog.to_native_for_saving();
            native.save_file().map(|path| vec![path])
        });
    }

    /// Runs `ask` on a thread of its own, since the dialog blocks the thread it is shown from.
    #[cfg_attr(debug_assertions, track_caller)]
    fn show(
        self,
        chosen: impl FnOnce(Option<FileInfo>) + 'static,
        ask: impl FnOnce(&Self) -> Option<Vec<PathBuf>> + Send + 'static,
    ) {
        let send = Scope::new().create_sender(move |paths: Option<Vec<PathBuf>>| {
            chosen(paths.map(FileInfo::new));
        });
        #[cfg(target_os = "macos")]
        let ask = |dialog: &Self| super::edit_keys::with_edit_keys(|| ask(dialog));
        std::thread::spawn(move || send(ask(&self)));
    }

    /// The platform's dialog with the settings that hold for opening and for saving.
    fn to_native(&self) -> rfd::FileDialog {
        let mut native = rfd::FileDialog::new();
        if let Some(path) = &self.starting_directory {
            native = native.set_directory(path);
        }
        if let Some(title) = &self.title {
            native = native.set_title(title);
        }
        for types in self.allowed_types.iter().flatten() {
            native = native.add_filter(types.name, types.extensions);
        }
        native
    }

    fn to_native_for_saving(&self) -> rfd::FileDialog {
        let native = self.to_native();
        match &self.default_name {
            Some(name) => native.set_file_name(name),
            None => native,
        }
    }
}

/// [`FileDialog`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `FileDialog`")]
pub type FileDialogOptions = FileDialog;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn the_platforms_dialog_gets_the_settings() {
        let dialog = FileDialog::new()
            .title("Notes")
            .default_name("note.md")
            .force_starting_directory("/notes")
            .allowed_types(vec![FileSpec {
                name: "text",
                extensions: &["txt", "md"],
            }]);
        let native = rfd::FileDialog::new()
            .set_title("Notes")
            .set_directory("/notes")
            .add_filter("text", &["txt", "md"]);
        // rfd's dialog shows what it holds only so.
        let shown = |dialog: rfd::FileDialog| format!("{dialog:?}");
        assert_eq!(shown(dialog.to_native()), shown(native.clone()));
        assert_eq!(
            shown(dialog.to_native_for_saving()),
            shown(native.set_file_name("note.md"))
        );
    }

    #[test]
    #[allow(deprecated)]
    fn the_old_names_give_the_paths() {
        let _: FileDialog = FileDialogOptions::new();
        let paths = vec![PathBuf::from("a"), PathBuf::from("b")];
        let info = FileInfo::new(paths.clone());
        assert_eq!(info.paths(), paths);
        assert_eq!((info.path(), &info.path), (&paths, &paths));
    }
}
