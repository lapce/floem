//! The menu item types: muda's on Windows and macOS, floem's own where floem draws its menus.

#[cfg(any(target_os = "windows", target_os = "macos"))]
pub use muda::{
    CheckMenuItem, Icon, IconMenuItem, IsMenuItem, Menu, MenuId, MenuItem, NativeIcon,
    PredefinedMenuItem, Submenu, accelerator::Accelerator,
};

#[cfg(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32"))]
pub use crate::platform::builtin_menu_types::{
    Accelerator, CheckMenuItem, Icon, IconMenuItem, IsMenuItem, Menu, MenuId, MenuItem,
    MenuItemKind, NativeIcon, PredefinedMenuItem, Submenu,
};
