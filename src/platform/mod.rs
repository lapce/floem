//! Platform abstractions for OS-level functionality.
//!
//! This module provides cross-platform abstractions for native operating system
//! features like clipboard access, native menus, and file dialogs.

#[cfg(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32"))]
pub(crate) mod builtin_menu_types;
pub(crate) mod clipboard;
// The built-in context menu draws menus where muda cannot show native ones. Elsewhere a no-op
// type with the same methods stands in, so windows call it with no cfg.
#[cfg(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32"))]
pub(crate) mod context_menu;
#[cfg(not(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32")))]
pub(crate) mod context_menu {
    use floem_reactive::{RwSignal, Scope};
    use peniko::kurbo::{Point, Size};

    use crate::{event::Event, platform::menu::MudaMenu, view::View};

    pub(crate) struct BuiltinMenu;

    impl BuiltinMenu {
        pub(crate) fn new(_scope: Scope) -> Self {
            Self
        }

        pub(crate) fn mount(
            &self,
            _scope: Scope,
            main: Box<dyn View>,
            _window_size: RwSignal<Size>,
        ) -> Box<dyn View> {
            main
        }

        pub(crate) fn around_event(&self, event: Event, route: impl FnOnce(Event)) {
            route(event);
        }

        pub(crate) fn request(
            &mut self,
            menu: MudaMenu,
            pos: Option<Point>,
        ) -> Option<(MudaMenu, Option<Point>)> {
            Some((menu, pos))
        }

        pub(crate) fn headless(scope: Scope, _shows_itself: bool) -> Self {
            Self::new(scope)
        }

        #[cfg(test)]
        pub(crate) fn take_pending(&mut self) -> Option<(MudaMenu, Option<Point>)> {
            None
        }
    }
}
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
