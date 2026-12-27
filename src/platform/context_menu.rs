//! Linux/FreeBSD context menu view implementation.
//!
//! This module provides a fallback context menu UI for platforms where
//! native context menus aren't fully supported by the muda crate.

use crate::view::ParentView;
use floem_reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate, SignalWith};
use peniko::Color;
use peniko::color::palette;
use peniko::kurbo::{Point, Size};
use ui_events::keyboard::{Key, NamedKey};
use ui_events::pointer::PointerEvent;

use crate::event::{Event, listener};
use crate::platform::menu_types::Menu;
use crate::style::{CursorStyle, FocusScope};

use crate::platform::menu_types;
use crate::unit::UnitExt;
use crate::view::{IntoView, View};
use crate::views::{Decorators, Empty, Label, Stack, Svg};

#[derive(Clone, PartialEq, Eq, Hash)]
enum MenuDisplay {
    Separator(usize),
    Item {
        id: Option<String>,
        enabled: bool,
        title: String,
        children: Option<Vec<MenuDisplay>>,
    },
}

fn format_menu(menu: &Menu) -> Vec<MenuDisplay> {
    menu.items()
        .iter()
        .enumerate()
        .map(|(s, item)| match item {
            menu_types::MenuItemKind::MenuItem(menu_item) => MenuDisplay::Item {
                id: Some(menu_item.id().as_ref().to_string()),
                enabled: menu_item.is_enabled(),
                title: menu_item.text().to_string(),
                children: None,
            },
            menu_types::MenuItemKind::Submenu(submenu) => MenuDisplay::Item {
                id: None,
                enabled: submenu.is_enabled(),
                title: submenu.text().to_string(),
                children: Some(format_submenu(submenu)),
            },
            menu_types::MenuItemKind::Predefined(_) => MenuDisplay::Separator(s),
            menu_types::MenuItemKind::Check(check_item) => MenuDisplay::Item {
                id: Some(check_item.id().as_ref().to_string()),
                enabled: check_item.is_enabled(),
                title: check_item.text().to_string(),
                children: None,
            },
            menu_types::MenuItemKind::Icon(icon_item) => MenuDisplay::Item {
                id: Some(icon_item.id().as_ref().to_string()),
                enabled: icon_item.is_enabled(),
                title: icon_item.text().to_string(),
                children: None,
            },
        })
        .collect()
}

fn format_submenu(submenu: &menu_types::Submenu) -> Vec<MenuDisplay> {
    submenu
        .items()
        .iter()
        .enumerate()
        .map(|(s, item)| match item {
            menu_types::MenuItemKind::MenuItem(menu_item) => MenuDisplay::Item {
                id: Some(menu_item.id().as_ref().to_string()),
                enabled: menu_item.is_enabled(),
                title: menu_item.text().to_string(),
                children: None,
            },
            menu_types::MenuItemKind::Submenu(nested_submenu) => MenuDisplay::Item {
                id: None,
                enabled: nested_submenu.is_enabled(),
                title: nested_submenu.text().to_string(),
                children: Some(format_submenu(nested_submenu)),
            },
            menu_types::MenuItemKind::Predefined(_) => MenuDisplay::Separator(s),
            menu_types::MenuItemKind::Check(check_item) => MenuDisplay::Item {
                id: Some(check_item.id().as_ref().to_string()),
                enabled: check_item.is_enabled(),
                title: check_item.text().to_string(),
                children: None,
            },
            menu_types::MenuItemKind::Icon(icon_item) => MenuDisplay::Item {
                id: Some(icon_item.id().as_ref().to_string()),
                enabled: icon_item.is_enabled(),
                title: icon_item.text().to_string(),
                children: None,
            },
        })
        .collect()
}

/// A menu requested while [`BuiltinMenu::shows_itself`] holds, waiting for its event to end.
#[cfg(test)]
type PendingMenu = Option<(Menu, Option<Point>)>;

/// A window's built-in context menu: what it shows, where, and whether a press began inside it.
pub(crate) struct BuiltinMenu {
    shown: RwSignal<Option<(Menu, Point, bool)>>,
    /// Shows menus in this window instead of sending them to the app, for tests of the built-in
    /// menu, which have no app.
    #[cfg(test)]
    shows_itself: bool,
    #[cfg(test)]
    pending: PendingMenu,
}

impl BuiltinMenu {
    pub(crate) fn new(scope: Scope) -> Self {
        Self {
            shown: scope.create_rw_signal(None),
            #[cfg(test)]
            shows_itself: false,
            #[cfg(test)]
            pending: None,
        }
    }

    /// The menu of a headless window. In tests, `shows_itself` keeps requested menus for
    /// [`BuiltinMenu::take_pending`] instead of handing them to the app.
    pub(crate) fn headless(scope: Scope, shows_itself: bool) -> Self {
        #[cfg(not(test))]
        let _ = shows_itself;
        Self {
            #[cfg(test)]
            shows_itself,
            ..Self::new(scope)
        }
    }

    /// Puts the menu over `main`, which fills the window.
    pub(crate) fn mount(
        &self,
        scope: Scope,
        main: Box<dyn View>,
        window_size: RwSignal<Size>,
    ) -> Box<dyn View> {
        Stack::new()
            .children((
                Stack::new()
                    .children(main)
                    .style(|s| s.size(100.pct(), 100.pct())),
                context_menu_view(scope, self.shown, window_size),
            ))
            .style(|s| s.size(100.pct(), 100.pct()))
            .into_any()
    }

    /// Shows `menu` at `pos`, in logical window coordinates.
    pub(crate) fn show(&self, menu: Menu, pos: Point) {
        self.shown.set(Some((menu, pos, false)));
    }

    /// Routes `event` with `route`, closing the menu on a press outside it.
    pub(crate) fn around_event(&self, event: Event, route: impl FnOnce(Event)) {
        let is_pointer_down = matches!(&event, Event::Pointer(PointerEvent::Down { .. }));
        let is_pointer_up = matches!(&event, Event::Pointer(PointerEvent::Up { .. }));

        route(event);

        if is_pointer_down
            && self.shown.with_untracked(|c| {
                c.as_ref()
                    .map(|(_, _, had_pointer_down)| !*had_pointer_down)
                    .unwrap_or(false)
            })
        {
            self.shown.set(None);
        }
        // A release ends any press that began inside the menu, so the next press outside it
        // closes the menu. It does not close the menu: menus opened from a press handler would
        // close on that press's own release.
        if is_pointer_up
            && self
                .shown
                .with_untracked(|c| matches!(c, Some((_, _, true))))
        {
            self.shown.update(|c| {
                if let Some((_, _, had_pointer_down)) = c {
                    *had_pointer_down = false;
                }
            });
        }
    }

    /// Hands back a menu for the app to show, or keeps it to show itself in a test window.
    pub(crate) fn request(
        &mut self,
        menu: Menu,
        pos: Option<Point>,
    ) -> Option<(Menu, Option<Point>)> {
        #[cfg(test)]
        if self.shows_itself {
            self.pending = Some((menu, pos));
            return None;
        }
        Some((menu, pos))
    }

    #[cfg(test)]
    pub(crate) fn take_pending(&mut self) -> PendingMenu {
        self.pending.take()
    }

    #[cfg(test)]
    pub(crate) fn shown(&self) -> Option<(Menu, Point)> {
        self.shown
            .with_untracked(|menu| menu.as_ref().map(|(menu, pos, _)| (menu.clone(), *pos)))
    }
}

fn context_menu_view(
    cx: Scope,
    context_menu: RwSignal<Option<(menu_types::Menu, Point, bool)>>,
    window_size: RwSignal<Size>,
) -> impl IntoView {
    use crate::app::{AppUpdateEvent, add_app_update_event};

    let context_menu_items = cx.create_memo(move |_| {
        context_menu.with(|menu| {
            menu.as_ref()
                .map(|(menu, _, _): &(Menu, Point, bool)| format_menu(menu))
        })
    });
    let context_menu_size = cx.create_rw_signal(Size::ZERO);

    fn view_fn(
        menu: MenuDisplay,
        context_menu: RwSignal<Option<(Menu, Point, bool)>>,
        on_child_submenu_for_parent: RwSignal<bool>,
    ) -> impl IntoView {
        match menu {
            MenuDisplay::Item {
                id,
                enabled,
                title,
                children,
            } => {
                let menu_width = RwSignal::new(0.0);
                let show_submenu = RwSignal::new(false);
                let on_submenu = RwSignal::new(false);
                let on_child_submenu = RwSignal::new(false);
                let has_submenu = children.is_some();
                let submenu_svg = r#"<svg width="16" height="16" viewBox="0 0 16 16" xmlns="http://www.w3.org/2000/svg" fill="currentColor"><path fill-rule="evenodd" clip-rule="evenodd" d="M10.072 8.024L5.715 3.667l.618-.62L11 7.716v.618L6.333 13l-.618-.619 4.357-4.357z"/></svg>"#;
                Stack::new()
                    .children(
                        Stack::new()
                            .children((
                                Stack::new()
                                    .children((
                                        Label::new(title).style(|s| s.selectable(false)),
                                        Svg::new(submenu_svg).style(move |s| {
                                            s.size(20.0, 20.0)
                                                .color(Color::from_rgb8(201, 201, 201))
                                                .margin_right(10.0)
                                                .margin_left(20.0)
                                                .apply_if(!has_submenu, |s| s.hide())
                                        }),
                                    ))
                                    .on_event_stop(listener::PointerEnter, move |_, _| {
                                        if has_submenu {
                                            show_submenu.set(true);
                                        }
                                    })
                                    .on_event_stop(listener::PointerLeave, move |_, _| {
                                        if has_submenu {
                                            show_submenu.set(false);
                                        }
                                    })
                                    .on_event_stop(listener::VisualChanged, move |_, visual| {
                                        let width = visual.new_visual_aabb.width();
                                        if menu_width.get_untracked() != width {
                                            menu_width.set(width);
                                        }
                                    })
                                    .on_event_stop(listener::PointerDown, move |_, _| {
                                        context_menu.update(|context_menu| {
                                            if let Some((_, _, had_pointer_down)) =
                                                context_menu.as_mut()
                                            {
                                                *had_pointer_down = true;
                                            }
                                        });
                                    })
                                    .on_event_stop(listener::PointerUp, move |_, _| {
                                        if has_submenu {
                                            // don't handle the click if there's submenu
                                            return;
                                        }
                                        // The release may be of the press that opened the menu.
                                        if !context_menu.with_untracked(|menu| {
                                            matches!(menu, Some((_, _, true)))
                                        }) {
                                            return;
                                        }
                                        context_menu.set(None);
                                        if let Some(id) = id.clone() {
                                            add_app_update_event(AppUpdateEvent::MenuAction {
                                                action_id: id.into(),
                                            });
                                        }
                                    })
                                    .style(move |s| {
                                        s.width(100.pct())
                                            .min_width(100.pct())
                                            .padding_horiz(20.0)
                                            .justify_between()
                                            .items_center()
                                            .hover(|s| {
                                                s.border_radius(10.0)
                                                    .background(Color::from_rgb8(65, 65, 65))
                                            })
                                            .active(|s| {
                                                s.border_radius(10.0)
                                                    .background(Color::from_rgb8(92, 92, 92))
                                            })
                                            .set_disabled(!enabled)
                                            .disabled(|s| s.color(Color::from_rgb8(92, 92, 92)))
                                    }),
                                Stack::new()
                                    .keyed_children(
                                        move || children.clone().unwrap_or_default(),
                                        move |s| s.clone(),
                                        move |menu| view_fn(menu, context_menu, on_child_submenu),
                                    )
                                    .on_event_stop(listener::KeyDown, move |_, event| {
                                        if event.key == Key::Named(NamedKey::Escape) {
                                            context_menu.set(None);
                                        }
                                    })
                                    .on_event_stop(listener::PointerEnter, move |_, _| {
                                        if has_submenu {
                                            on_submenu.set(true);
                                            on_child_submenu_for_parent.set(true);
                                        }
                                    })
                                    .on_event_stop(listener::PointerLeave, move |_, _| {
                                        if has_submenu {
                                            on_submenu.set(false);
                                            on_child_submenu_for_parent.set(false);
                                        }
                                    })
                                    .style(move |s| {
                                        s.absolute()
                                            .focusable()
                                            .min_width(200.0)
                                            .margin_top(-5.0)
                                            .margin_left(menu_width.get() as f32)
                                            .flex_col()
                                            .border_radius(10.0)
                                            .background(Color::from_rgb8(44, 44, 44))
                                            .padding(5.0)
                                            .cursor(CursorStyle::Default)
                                            .box_shadow_blur(5.0)
                                            .box_shadow_color(palette::css::BLACK)
                                            .apply_if(
                                                !show_submenu.get()
                                                    && !on_submenu.get()
                                                    && !on_child_submenu.get(),
                                                |s| s.hide(),
                                            )
                                    }),
                            ))
                            .style(|s| s.min_width(100.pct())),
                    )
                    .style(|s| s.min_width(100.pct()))
                    .into_any()
            }

            MenuDisplay::Separator(_) => Stack::new()
                .children(Empty::new().style(|s| {
                    s.width(100.pct())
                        .height(1.0)
                        .margin_vert(5.0)
                        .background(Color::from_rgb8(92, 92, 92))
                }))
                .style(|s| s.min_width(100.pct()).padding_horiz(20.0))
                .into_any(),
        }
    }

    let on_child_submenu = RwSignal::new(false);
    let view = Stack::new()
        .keyed_children(
            move || context_menu_items.get().unwrap_or_default(),
            move |s| s.clone(),
            move |menu| view_fn(menu, context_menu, on_child_submenu),
        )
        .on_event_stop(listener::VisualChanged, move |_, visual| {
            context_menu_size.set(visual.new_visual_aabb.size());
        })
        .on_event_stop(listener::PointerDown, move |_, _| {
            context_menu.update(|context_menu| {
                if let Some((_, _, had_pointer_down)) = context_menu.as_mut() {
                    *had_pointer_down = true;
                }
            });
        })
        .on_event_stop(listener::PointerUp, move |_, _| {
            context_menu.update(|context_menu| {
                if let Some((_, _, had_pointer_down)) = context_menu.as_mut() {
                    *had_pointer_down = false;
                }
            });
        })
        .on_event_stop(listener::PointerMove, move |_, _| {})
        .on_event_stop(listener::KeyDown, move |_, event| {
            if event.key == Key::Named(NamedKey::Escape) {
                context_menu.set(None);
            }
        })
        .style(move |s| {
            let window_size = window_size.get();
            let menu_size = context_menu_size.get();
            let is_active = context_menu.with(|m| m.is_some());
            let mut pos =
                context_menu.with(|m| m.as_ref().map(|(_, pos, _)| *pos).unwrap_or_default());
            if pos.x + menu_size.width > window_size.width {
                pos.x = window_size.width - menu_size.width;
            }
            if pos.y + menu_size.height > window_size.height {
                pos.y = window_size.height - menu_size.height;
            }
            s.absolute()
                .min_width(200.0)
                .flex_col()
                .text_clip()
                .border_radius(10.0)
                .focusable()
                .background(Color::from_rgb8(44, 44, 44))
                .color(Color::from_rgb8(201, 201, 201))
                .focus_scope(FocusScope::new().restore_focus(true))
                .z_index(999)
                .line_height(2.0)
                .padding(5.0)
                .margin_left(pos.x as f32)
                .margin_top(pos.y as f32)
                .cursor(CursorStyle::Default)
                .apply_if(!is_active, |s| s.hide())
                .box_shadow_blur(5.0)
                .box_shadow_color(palette::css::BLACK)
        });

    let id = view.id();

    Effect::new(move |_| {
        if context_menu.with(|m| m.is_some()) {
            id.request_focus();
        }
    });

    view
}

#[cfg(test)]
impl crate::headless::HeadlessHarness {
    /// A harness whose window has the built-in context menu mounted. A menu requested
    /// during an event is shown after that event is delivered and before the next, as the
    /// app shows it.
    pub(crate) fn new_with_context_menu(
        root: crate::headless::TestRoot,
        view: impl IntoView,
        width: f64,
        height: f64,
    ) -> Self {
        let root = root.id();
        Self::from_window(root, || {
            crate::window::handle::WindowHandle::new_headless_inner(
                root,
                view,
                Size::new(width, height),
                1.0,
                true,
            )
        })
    }

    /// Runs the menu actions chosen since the last call, as the app does for a real window.
    pub(crate) fn run_menu_actions(&mut self) {
        let events =
            crate::app::APP_UPDATE_EVENTS.with(|events| std::mem::take(&mut *events.borrow_mut()));
        for event in events {
            if let crate::app::AppUpdateEvent::MenuAction { action_id } = event {
                self.with_window(|window| window.menu_action(&action_id));
            }
        }
        self.process_update_no_paint();
    }

    /// Whether the built-in context menu is showing.
    pub(crate) fn context_menu_is_open(&self) -> bool {
        self.with_window(|window| window.context_menu.shown().is_some())
    }

    /// The menu the built-in context menu is showing.
    pub(crate) fn shown_context_menu(&self) -> Option<Menu> {
        self.with_window(|window| window.context_menu.shown().map(|(menu, _)| menu))
    }

    /// Where the built-in context menu is showing, in logical window coordinates.
    pub(crate) fn shown_context_menu_position(&self) -> Option<Point> {
        self.with_window(|window| window.context_menu.shown().map(|(_, pos)| pos))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use floem_reactive::{RwSignal, SignalGet};
    use peniko::kurbo::Point;
    use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

    use crate::event::listener;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::platform::Menu;
    use crate::view::{ParentView, View, ViewId};
    use crate::views::{Decorators, Empty, Stack, TextInput};

    /// Where the menu opens, away from the view that opens it.
    const MENU: Point = Point::new(300., 300.);
    /// Inside the menu's first item.
    const FIRST_ITEM: Point = Point::new(320., 315.);
    /// Inside the view that opens the menu on a press.
    const OPENER: Point = Point::new(50., 50.);
    /// Outside both.
    const OUTSIDE: Point = Point::new(700., 100.);

    /// A window whose 200 x 200 view opens a one-item menu from its pointer-press handler, and
    /// the number of times the item's action has run.
    fn scene() -> (HeadlessHarness, Rc<Cell<u32>>) {
        let root = TestRoot::new();
        let ran = Rc::new(Cell::new(0));
        let counter = ran.clone();
        let opener = Empty::new().style(|s| s.size(200., 200.)).on_event_stop(
            listener::PointerDown,
            move |_, _| {
                let counter = counter.clone();
                let menu = Menu::new().item("First", move |i| {
                    i.action(move || counter.set(counter.get() + 1))
                });
                crate::Window::current().show_context_menu(menu, Some(MENU));
            },
        );
        let mut harness = HeadlessHarness::new_with_context_menu(root, opener, 800., 600.);
        harness.rebuild();
        (harness, ran)
    }

    fn open(harness: &mut HeadlessHarness) {
        harness.pointer_down(OPENER.x, OPENER.y);
        harness.rebuild();
        assert!(
            harness.context_menu_is_open(),
            "the press on the opener shows the menu"
        );
    }

    /// What the built-in menu shows of an entry, without its generated id.
    #[derive(Debug, PartialEq)]
    enum Shown {
        Separator,
        Item {
            title: String,
            enabled: bool,
            runs_an_action: bool,
            children: Option<Vec<Shown>>,
        },
    }

    fn shown(display: &[super::MenuDisplay]) -> Vec<Shown> {
        display
            .iter()
            .map(|entry| match entry {
                super::MenuDisplay::Separator(_) => Shown::Separator,
                super::MenuDisplay::Item {
                    id,
                    enabled,
                    title,
                    children,
                } => Shown::Item {
                    title: title.clone(),
                    enabled: *enabled,
                    runs_an_action: id.is_some(),
                    children: children.as_deref().map(shown),
                },
            })
            .collect()
    }

    fn item(title: &str, enabled: bool) -> Shown {
        Shown::Item {
            title: title.into(),
            enabled,
            runs_an_action: true,
            children: None,
        }
    }

    /// Inside the menu's second item, a row below `FIRST_ITEM`.
    const SECOND_ITEM: Point = Point::new(320., 343.);

    /// A window whose opener shows a menu with every kind of entry, and how many times the
    /// enabled and the disabled item's actions have run.
    fn full_scene() -> (HeadlessHarness, Rc<Cell<u32>>, Rc<Cell<u32>>) {
        use crate::platform::menu_types::PredefinedMenuItem;

        let root = TestRoot::new();
        let (open_ran, gone_ran) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (open_counter, gone_counter) = (open_ran.clone(), gone_ran.clone());
        let opener = Empty::new().style(|s| s.size(200., 200.)).on_event_stop(
            listener::PointerDown,
            move |_, _| {
                let open_counter = open_counter.clone();
                let gone_counter = gone_counter.clone();
                let menu = Menu::new()
                    .item("Open", move |i| {
                        i.action(move || open_counter.set(open_counter.get() + 1))
                    })
                    .item("Gone", move |i| {
                        i.enabled(false)
                            .action(move || gone_counter.set(gone_counter.get() + 1))
                    })
                    .item("Wrap", |i| i.checked(true))
                    .submenu("More", |m| m.item("Inner", |i| i))
                    .separator()
                    .predefined(&PredefinedMenuItem::copy(None));
                crate::Window::current().show_context_menu(menu, Some(MENU));
            },
        );
        let mut harness = HeadlessHarness::new_with_context_menu(root, opener, 800., 600.);
        harness.rebuild();
        (harness, open_ran, gone_ran)
    }

    #[test]
    fn the_built_in_menu_shows_each_kind_of_entry() {
        let (mut harness, _, _) = full_scene();
        open(&mut harness);
        let menu = harness.shown_context_menu().expect("the menu is open");
        assert_eq!(
            shown(&super::format_menu(&menu)),
            [
                item("Open", true),
                item("Gone", false),
                item("Wrap", true),
                Shown::Item {
                    title: "More".into(),
                    enabled: true,
                    runs_an_action: false,
                    children: Some(vec![item("Inner", true)]),
                },
                Shown::Separator,
                Shown::Separator,
            ]
        );
    }

    #[test]
    fn an_items_action_runs_on_release() {
        let (mut harness, open_ran, gone_ran) = full_scene();
        open(&mut harness);
        harness.pointer_down(FIRST_ITEM.x, FIRST_ITEM.y);
        harness.pointer_up(FIRST_ITEM.x, FIRST_ITEM.y);
        harness.run_menu_actions();
        assert_eq!((open_ran.get(), gone_ran.get()), (1, 0));
    }

    #[test]
    fn a_disabled_items_action_does_not_run() {
        let (mut harness, open_ran, gone_ran) = full_scene();
        open(&mut harness);
        harness.pointer_down(SECOND_ITEM.x, SECOND_ITEM.y);
        harness.pointer_up(SECOND_ITEM.x, SECOND_ITEM.y);
        harness.run_menu_actions();
        assert_eq!((open_ran.get(), gone_ran.get()), (0, 0));
    }

    #[test]
    fn a_menu_opened_on_a_press_stays_open_after_that_press_is_released() {
        let (mut harness, _) = scene();
        open(&mut harness);
        harness.pointer_up(OPENER.x, OPENER.y);
        harness.rebuild();
        assert!(harness.context_menu_is_open());
    }

    #[test]
    fn a_press_inside_the_menu_released_outside_lets_the_next_outside_press_close_it() {
        let (mut harness, _) = scene();
        open(&mut harness);
        harness.pointer_down(FIRST_ITEM.x, FIRST_ITEM.y);
        harness.pointer_up(OUTSIDE.x, OUTSIDE.y);
        harness.rebuild();
        assert!(
            harness.context_menu_is_open(),
            "a release after a press inside the menu leaves it open"
        );
        harness.pointer_down(OUTSIDE.x, OUTSIDE.y);
        harness.rebuild();
        assert!(!harness.context_menu_is_open());
    }

    #[test]
    fn an_item_longer_than_the_menu_its_submenu_is_in_stays_in_one_line() {
        fn labels(id: ViewId, found: &mut Vec<ViewId>) {
            if id.debug_name().contains("Label") {
                found.push(id);
            }
            for child in id.children() {
                labels(child, found);
            }
        }
        let root = TestRoot::new();
        let opener = Empty::new().style(|s| s.size(800., 600.)).on_event_stop(
            listener::PointerDown,
            move |_, _| {
                let menu = Menu::new().submenu("More", |m| {
                    m.item("Go to the definition of the name under the pointer", |i| i)
                });
                crate::Window::current().show_context_menu(menu, Some(MENU));
            },
        );
        let mut harness = HeadlessHarness::new_with_context_menu(root, opener, 800., 600.);
        harness.rebuild();
        open(&mut harness);
        harness.pointer_move(FIRST_ITEM.x, FIRST_ITEM.y);
        harness.rebuild();
        let mut found = Vec::new();
        labels(harness.root_id(), &mut found);
        let [more, long] = found[..] else {
            panic!("two items: {found:?}");
        };
        // An item's label is in its row, the row in two stacks, and these in the menu.
        let menu_height = |label: ViewId| {
            let menu = std::iter::successors(Some(label), ViewId::parent).nth(4);
            menu.expect("the menu").visual_rect().height()
        };
        assert_eq!(menu_height(long), menu_height(more));
    }

    #[test]
    fn a_press_outside_an_open_menu_closes_it() {
        let (mut harness, _) = scene();
        open(&mut harness);
        harness.pointer_down(OUTSIDE.x, OUTSIDE.y);
        harness.rebuild();
        assert!(!harness.context_menu_is_open());
    }

    #[test]
    fn a_release_on_an_item_runs_its_action_once_and_closes_the_menu() {
        let (mut harness, ran) = scene();
        open(&mut harness);
        harness.pointer_down(FIRST_ITEM.x, FIRST_ITEM.y);
        harness.pointer_up(FIRST_ITEM.x, FIRST_ITEM.y);
        harness.run_menu_actions();
        assert_eq!(ran.get(), 1, "the item's action runs once");
        assert!(!harness.context_menu_is_open());
    }

    #[test]
    fn a_release_of_the_press_that_opened_the_menu_chooses_nothing() {
        use winit::event::{ElementState::*, MouseButton::*};
        // The corner is where the menu moves to be inside of the window, and so under the pointer.
        for (from, to) in [((790., 590.), (790., 590.)), ((100., 100.), (107., 107.))] {
            for (captures, button, queued) in
                [(true, Right), (false, Right), (true, Left), (false, Left)]
                    .into_iter()
                    .flat_map(|(captures, button)| {
                        [(captures, button, false), (captures, button, true)]
                    })
            {
                let root = TestRoot::new();
                let ran = Rc::new(Cell::new(0));
                let counter = ran.clone();
                let opener = Empty::new().style(|s| s.size(800., 600.)).on_event_stop(
                    listener::PointerDown,
                    move |cx, event| {
                        if captures {
                            cx.request_pointer_capture(event.pointer.pointer_id.unwrap());
                        }
                        let mut menu = Menu::new();
                        for name in ["Cut", "Copy", "Paste"] {
                            let counter = counter.clone();
                            menu = menu.item(name, move |i| {
                                i.action(move || counter.set(counter.get() + 1))
                            });
                        }
                        crate::Window::current().show_context_menu(menu, None);
                    },
                );
                let mut harness = HeadlessHarness::new_with_context_menu(root, opener, 800., 600.);
                harness.rebuild();
                harness.queue_events(queued);
                harness.mouse_button(from.0, from.1, Pressed, button);
                if !queued {
                    harness.rebuild();
                }
                harness.mouse_button(to.0, to.1, Released, button);
                harness.queue_events(false);
                harness.pointer_move(to.0, to.1);
                harness.run_menu_actions();
                let context = format!("{to:?}, {button:?}, captures: {captures}, queued: {queued}");
                assert_eq!(ran.get(), 0, "{context}");
                assert!(harness.context_menu_is_open(), "{context}");

                // A menu that comes after the release is at the pointer as it is by then.
                let moved = if queued { to.0 - from.0 } else { 0.0 };
                harness.click(to.0 + moved, to.1 + moved);
                harness.run_menu_actions();
                assert_eq!(ran.get(), 1, "a click on the item, {context}");
                assert!(!harness.context_menu_is_open(), "{context}");
            }
        }
    }

    /// Two inputs, one below the other, of which the first has a menu, opened by a click on it.
    struct Fields {
        harness: HeadlessHarness,
        texts: [RwSignal<String>; 2],
        _clipboard: crate::platform::clipboard::InMemoryClipboard,
    }

    impl Fields {
        fn with_an_open_menu() -> Self {
            let _clipboard = crate::platform::clipboard::InMemoryClipboard::install();
            let root = TestRoot::new();
            let texts = [RwSignal::new(String::new()), RwSignal::new(String::new())];
            let inputs =
                texts.map(|text| TextInput::new_rw(text).style(|s| s.width(200.).height(30.)));
            let ids = [inputs[0].id(), inputs[1].id()];
            let handle = inputs[0].handle();
            let [first, second] = inputs;
            let first = first.context_menu(move || {
                Menu::new()
                    .item("Paste", |i| i.action(move || handle.paste()))
                    .item("To the other", |i| i.action(move || ids[1].request_focus()))
            });
            let view = Stack::vertical().children((first, second));
            let mut harness = HeadlessHarness::new_with_context_menu(root, view, 800., 600.);
            harness.rebuild();
            harness.click(5., 15.);
            harness.type_text("a");
            crate::Clipboard::set_contents("pasted".into()).unwrap();
            harness.secondary_click(100., 15.);
            harness.rebuild();
            assert!(harness.context_menu_is_open());
            assert!(!harness.is_focused(ids[0]), "the menu has the keys");
            Self {
                harness,
                texts,
                _clipboard,
            }
        }

        fn choose(&mut self, y: f64) {
            self.harness.click(120., y);
            self.harness.rebuild();
            self.harness.run_menu_actions();
            self.harness.rebuild();
        }

        /// Types where the focus is, and gives both texts.
        fn type_b(&mut self) -> [String; 2] {
            assert!(!self.harness.context_menu_is_open());
            self.harness.type_text("b");
            self.harness.rebuild();
            self.texts.map(|text| text.get_untracked())
        }
    }

    #[test]
    fn typing_goes_on_after_an_item_of_a_fields_menu() {
        let mut fields = Fields::with_an_open_menu();
        fields.choose(30.);
        assert_eq!(fields.type_b(), ["apastedb", ""]);
    }

    #[test]
    fn typing_goes_on_after_escape_closes_a_fields_menu() {
        let mut fields = Fields::with_an_open_menu();
        let escape = Key::Named(NamedKey::Escape);
        fields
            .harness
            .key_press(escape, Code::Escape, Modifiers::empty());
        fields.harness.rebuild();
        assert_eq!(fields.type_b(), ["ab", ""]);
    }

    #[test]
    fn a_press_beside_all_that_closes_a_menu_takes_the_focus_as_without_one() {
        let mut fields = Fields::with_an_open_menu();
        fields.harness.click(700., 500.);
        fields.harness.rebuild();
        assert_eq!(fields.type_b(), ["a", ""]);
        fields.harness.click(5., 15.);
        fields.harness.click(700., 500.);
        assert_eq!(fields.type_b(), ["a", ""]);
    }

    #[test]
    fn a_press_on_another_field_that_closes_a_menu_gives_that_the_focus() {
        let mut fields = Fields::with_an_open_menu();
        fields.harness.click(20., 45.);
        fields.harness.rebuild();
        assert_eq!(fields.type_b(), ["a", "b"]);
    }

    #[test]
    fn an_item_that_asks_for_the_focus_of_another_view_has_it() {
        let mut fields = Fields::with_an_open_menu();
        fields.choose(58.);
        assert_eq!(fields.type_b(), ["a", "b"]);
    }

    /// While one tracing dispatcher exists, tracing-core takes a log site's interest from the first
    /// thread to reach it, so a test thread with no subscriber could turn the site off for a capture
    /// running alongside. Two idle dispatchers make it ask every live dispatcher under a lock that
    /// waits for a capture's registration; with one, it skips the lock whenever no capture is alive.
    fn keep_idle_dispatchers() {
        static IDLE: std::sync::OnceLock<[tracing::Dispatch; 2]> = std::sync::OnceLock::new();
        IDLE.get_or_init(|| {
            [(), ()].map(|()| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()))
        });
    }

    /// The warning lines logged while `f` runs.
    fn warnings(f: impl FnOnce()) -> Vec<String> {
        use std::sync::{Arc, Mutex};
        use tracing::field::{Field, Visit};
        use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

        struct Warnings(Arc<Mutex<Vec<String>>>);
        struct Fields(String);
        impl Visit for Fields {
            fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                self.0.push_str(&format!("{}={:?} ", field.name(), value));
            }
        }
        impl<S: tracing::Subscriber> Layer<S> for Warnings {
            fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
                if *event.metadata().level() == tracing::Level::WARN {
                    let mut fields = Fields(String::new());
                    event.record(&mut fields);
                    self.0.lock().unwrap().push(fields.0);
                }
            }
        }
        let seen = Arc::new(Mutex::new(Vec::new()));
        let subscriber = tracing_subscriber::registry().with(Warnings(seen.clone()));
        keep_idle_dispatchers();
        tracing::subscriber::with_default(subscriber, f);
        seen.lock().unwrap().clone()
    }

    #[test]
    fn the_menus_own_effects_are_named_by_floems_lines() {
        let _root = TestRoot::new();
        let owner = floem_reactive::Scope::new();
        let shown = owner.create_rw_signal(None);
        let size = owner.create_rw_signal(peniko::kurbo::Size::ZERO);
        let line = line!() + 1;
        let _view = super::context_menu_view(floem_reactive::Scope::new(), shown, size);
        let logged = warnings(|| owner.dispose());
        if cfg!(debug_assertions) {
            assert!(!logged.is_empty(), "the menu's effects read `shown`");
            let call = format!("effect_created_at={}:{line}:", file!());
            for warning in &logged {
                assert!(
                    warning.contains(&format!("effect_created_at={}:", file!()))
                        && !warning.contains(&call),
                    "named by a line in this file other than the call's: {warning}"
                );
            }
        }
    }

    #[test]
    fn a_capture_sees_a_warning_whose_site_another_thread_reached_first() {
        fn warn() {
            tracing::warn!(site = "only this test's");
        }
        let (capturing_tx, capturing_rx) = std::sync::mpsc::channel();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let capture = std::thread::spawn(move || {
            warnings(|| {
                capturing_tx.send(()).unwrap();
                go_rx.recv().unwrap();
                warn();
            })
        });
        capturing_rx.recv().unwrap();
        std::thread::spawn(warn).join().unwrap();
        go_tx.send(()).unwrap();
        assert_eq!(capture.join().unwrap().len(), 1);
    }
}
