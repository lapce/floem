//! Platform abstractions for OS-level functionality.
//!
//! This module provides cross-platform abstractions for native operating system
//! features like clipboard access, native menus, and file dialogs.

#[cfg(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32"))]
pub(crate) mod builtin_menu_types;
pub(crate) mod clipboard;
#[cfg(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32"))]
pub(crate) mod context_menu;
pub mod file;
#[cfg(not(target_arch = "wasm32"))]
pub mod file_action;
pub mod menu;
pub(crate) mod menu_types;
pub(crate) mod time;
/// The menu item types on wasm32, by their earlier path.
#[cfg(target_arch = "wasm32")]
pub mod wasm_stubs {
    pub use super::builtin_menu_types::*;
}

pub use clipboard::{Clipboard, ClipboardError};
pub use file::{FileDialogOptions, FileInfo, FileSpec};
#[cfg(not(target_arch = "wasm32"))]
pub use file_action::{open_file, save_as};
pub use menu::{Menu, SubMenu};
pub(crate) use time::{Duration, Instant};
