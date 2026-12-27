//! The one menu bar of macOS, and the app's own menu.

use std::collections::HashMap;

use winit::window::WindowId;

#[cfg(target_os = "macos")]
use crate::platform::menu_types::PredefinedMenuItem;
use crate::platform::menu_types::{Menu, MenuId};

/// Whose menu stands in the menu bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bar {
    /// What the platform put there at the start.
    Platform,
    Window(WindowId),
    App,
    /// Hide and Quit, for an app with no menu whose last window has closed.
    Bare,
}

/// An open window, and whether it has a menu of its own.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OpenWindow {
    pub(crate) id: WindowId,
    pub(crate) has_menu: bool,
}

pub(crate) struct AppMenu {
    pub(crate) menu: Menu,
    pub(crate) actions: HashMap<MenuId, Box<dyn Fn()>>,
}

pub(crate) struct MenuBar {
    pub(crate) app: Option<AppMenu>,
    /// The window that had the focus last. It stays while a dialog or another app has it.
    pub(crate) front: Option<WindowId>,
    pub(crate) shown: Bar,
    /// The native menu of the app that stands in the bar.
    #[cfg(target_os = "macos")]
    native: Option<muda::Menu>,
    #[cfg(target_os = "macos")]
    app_menu_changed: bool,
}

impl MenuBar {
    pub(crate) fn new() -> Self {
        Self {
            app: None,
            front: None,
            shown: Bar::Platform,
            #[cfg(target_os = "macos")]
            native: None,
            #[cfg(target_os = "macos")]
            app_menu_changed: false,
        }
    }

    /// Decides what the bar shows with `open`, the open windows in the order they were opened,
    /// and says whether that is another menu than before.
    pub(crate) fn update(&mut self, open: &[OpenWindow]) -> bool {
        let bar = bar_for(open, self.front, self.app.is_some(), self.shown);
        std::mem::replace(&mut self.shown, bar) != bar
    }

    pub(crate) fn set_app_menu(&mut self, menu: AppMenu) {
        #[cfg(target_os = "macos")]
        {
            self.app_menu_changed = true;
        }
        self.app = Some(menu);
    }

    /// Puts the app's menu in the bar, or the bare one, if the bar showed `another` until now or
    /// the menu has changed.
    #[cfg(target_os = "macos")]
    pub(crate) fn install_own(&mut self, another: bool) {
        let changed = self.shown == Bar::App && std::mem::take(&mut self.app_menu_changed);
        if !another && !changed {
            return;
        }
        let native = match (self.shown, &self.app) {
            (Bar::App, Some(app)) => crate::platform::native_menu::to_muda(&app.menu),
            (Bar::Bare, _) => crate::platform::native_menu::to_muda(&bare_menu()),
            _ => return,
        };
        native.init_for_nsapp();
        self.native = Some(native);
    }
}

fn bar_for(open: &[OpenWindow], front: Option<WindowId>, app_has_menu: bool, shown: Bar) -> Bar {
    // A window that has opened and not had the focus yet counts as the one in front.
    let front = open
        .iter()
        .find(|window| Some(window.id) == front)
        .or(open.last());
    if let Some(front) = front.filter(|front| front.has_menu) {
        return Bar::Window(front.id);
    }
    if app_has_menu {
        return Bar::App;
    }
    match shown {
        // The actions of a closed window's menu are gone.
        Bar::Window(id) if !open.iter().any(|window| window.id == id) => Bar::Bare,
        shown => shown,
    }
}

#[cfg(target_os = "macos")]
fn bare_menu() -> Menu {
    // macOS shows the app's name for the title of the first one.
    let (menu, _) = crate::Menu::new()
        .submenu("", |menu| {
            menu.predefined(&PredefinedMenuItem::hide(None))
                .predefined(&PredefinedMenuItem::hide_others(None))
                .predefined(&PredefinedMenuItem::show_all(None))
                .separator()
                .predefined(&PredefinedMenuItem::quit(None))
        })
        .build();
    menu
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: WindowId = WindowId::from_raw(1);
    const B: WindowId = WindowId::from_raw(2);

    fn with_menu(id: WindowId) -> OpenWindow {
        OpenWindow { id, has_menu: true }
    }

    fn without(id: WindowId) -> OpenWindow {
        OpenWindow {
            id,
            has_menu: false,
        }
    }

    #[test]
    fn the_window_in_front_has_its_own_menu_in_the_bar() {
        let open = [with_menu(A), with_menu(B)];
        for app_has_menu in [false, true] {
            for shown in [Bar::Platform, Bar::Window(B), Bar::App, Bar::Bare] {
                assert_eq!(
                    bar_for(&open, Some(A), app_has_menu, shown),
                    Bar::Window(A),
                    "{app_has_menu} {shown:?}"
                );
            }
        }
    }

    #[test]
    fn a_window_without_a_menu_shows_the_apps() {
        let open = [with_menu(A), without(B)];
        assert_eq!(bar_for(&open, Some(B), true, Bar::Window(A)), Bar::App);
    }

    #[test]
    fn a_window_without_a_menu_leaves_the_bar_when_the_app_has_none() {
        let open = [with_menu(A), without(B)];
        for shown in [Bar::Platform, Bar::Window(A), Bar::Bare] {
            assert_eq!(bar_for(&open, Some(B), false, shown), shown);
        }
    }

    #[test]
    fn with_no_window_the_apps_menu_shows() {
        for shown in [Bar::Platform, Bar::Window(A), Bar::App, Bar::Bare] {
            assert_eq!(bar_for(&[], Some(A), true, shown), Bar::App, "{shown:?}");
        }
    }

    #[test]
    fn the_menu_of_a_closed_window_never_stays() {
        assert_eq!(bar_for(&[], Some(A), false, Bar::Window(A)), Bar::Bare);
        assert_eq!(
            bar_for(&[without(B)], Some(B), false, Bar::Window(A)),
            Bar::Bare
        );
    }

    #[test]
    fn the_platforms_own_bar_stays_while_no_menu_was_ever_set() {
        assert_eq!(bar_for(&[], None, false, Bar::Platform), Bar::Platform);
    }

    #[test]
    fn with_none_in_front_the_last_opened_window_counts() {
        let open = [with_menu(A), with_menu(B)];
        assert_eq!(bar_for(&open, None, true, Bar::App), Bar::Window(B));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_bare_menu_has_what_works_with_no_window() {
        use crate::platform::menu_types::{MenuItemKind, PredefinedKind};
        let items = bare_menu().items();
        let [MenuItemKind::Submenu(app)] = &items[..] else {
            panic!("{items:?}");
        };
        let kinds: Vec<_> = app
            .items()
            .iter()
            .map(|item| match item {
                MenuItemKind::Predefined(item) => item.kind(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                PredefinedKind::Hide,
                PredefinedKind::HideOthers,
                PredefinedKind::ShowAll,
                PredefinedKind::Separator,
                PredefinedKind::Quit,
            ]
        );
    }
}
