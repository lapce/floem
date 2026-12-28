//! Platform abstractions for OS-level functionality.
//!
//! This module provides cross-platform abstractions for native operating system
//! features like clipboard access, native menus, and file dialogs.

pub(crate) mod clipboard;
#[cfg(target_os = "macos")]
mod edit_keys;
// The built-in context menu draws menus where muda cannot show native ones. Elsewhere a no-op
// type with the same methods stands in, so windows call it with no cfg.
#[cfg(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32"))]
pub(crate) mod context_menu;
#[cfg(not(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32")))]
pub(crate) mod context_menu {
    use floem_reactive::{RwSignal, Scope};
    use peniko::kurbo::{Point, Size};

    use crate::{event::Event, platform::menu_types::Menu, view::View};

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
            menu: Menu,
            pos: Option<Point>,
        ) -> Option<(Menu, Option<Point>)> {
            Some((menu, pos))
        }

        pub(crate) fn headless(scope: Scope, _shows_itself: bool) -> Self {
            Self::new(scope)
        }

        #[cfg(test)]
        pub(crate) fn take_pending(&mut self) -> Option<(Menu, Option<Point>)> {
            None
        }
    }
}
#[cfg(target_os = "windows")]
pub(crate) mod compositor;
pub(crate) mod display_calls;
#[cfg(target_os = "macos")]
pub(crate) mod display_link;
pub mod file;
pub(crate) mod font_smoothing;
pub(crate) mod maximized;
pub mod menu;
pub(crate) mod menu_types;
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) mod native_menu;
pub(crate) mod time;
#[cfg(target_os = "windows")]
pub(crate) mod wake_timer;
/// The menu item types on wasm32, by their earlier path.
#[cfg(target_arch = "wasm32")]
pub mod wasm_stubs {
    pub use super::menu_types::*;
}

pub use clipboard::{Clipboard, ClipboardError};
pub use file::{FileDialog, FileInfo, FileSpec};
pub use menu::{Menu, Submenu};
pub(crate) use time::{Duration, Instant};
