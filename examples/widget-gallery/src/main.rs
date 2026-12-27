pub mod animation;
pub mod buttons;
pub mod canvas;
pub mod checkbox;
pub mod clipboard;
pub mod context_menu;
pub mod draggable;
pub mod dropdown;
pub mod dropped_file;
pub mod form;
pub mod images;
pub mod inputs;
pub mod labels;
pub mod lists;
pub mod radio_buttons;
pub mod rich_text;
pub mod scrolling;
pub mod select;
pub mod slider;
pub mod tabs;
pub mod text_area;
pub mod texteditor;

use floem::{
    kurbo::Size,
    menu::*,
    prelude::{palette::css, *},
    style::{Background, CursorStyle, CustomStylable, Transition},
    ui_events::keyboard::{Key, KeyboardEvent, Modifiers, NamedKey},
    window::{Theme, WindowConfig},
};

pub const OS_MOD: Modifiers = if cfg!(target_os = "macos") {
    Modifiers::META
} else {
    Modifiers::CONTROL
};

fn app_view(window: Window) -> impl IntoView {
    let tabs: Vec<&'static str> = vec![
        "Label",
        "Button",
        "Input",
        "Text Area",
        "Text Editor",
        "Lists",
        "Scrolling",
        "Image",
        "Dropdown",
        "Checkbox",
        "Radio",
        "Tabs",
        "Slider",
        "Canvas",
        "Menu",
        "Rich Text",
        "Clipboard",
        "Animation",
        "Draggable",
        "Dropped File",
        "Files",
    ];

    let create_view = |it: &str| {
        match it {
            "Label" => labels::label_view().into_any(),
            "Button" => buttons::button_view().into_any(),
            "Checkbox" => checkbox::checkbox_view().into_any(),
            "Radio" => radio_buttons::radio_buttons_view().into_any(),
            "Input" => inputs::text_input_view().into_any(),
            "Text Area" => text_area::text_area_view().into_any(),
            "Canvas" => canvas::canvas_view().into_any(),
            "Lists" => lists::list_view().into_any(),
            "Scrolling" => scrolling::scrolling_view().into_any(),
            "Tabs" => tabs::tab_view().into_any(),
            "Menu" => context_menu::menu_view().into_any(),
            "Rich Text" => rich_text::rich_text_view().into_any(),
            "Image" => images::img_view().into_any(),
            "Clipboard" => clipboard::clipboard_view().into_any(),
            "Slider" => slider::slider_view().into_any(),
            "Dropdown" => dropdown::dropdown_view().into_any(),
            "Animation" => animation::animation_view().into_any(),
            "Draggable" => draggable::draggable_view().into_any(),
            "Dropped File" => dropped_file::dropped_file_view().into_any(),
            #[cfg(feature = "full")]
            "Files" => files::files_view().into_any(),
            "Text Editor" => texteditor::editor_view().into_any(),
            _ => Label::new("Not implemented").into_any(),
        }
        .debug_name(it.to_string())
    };

    let tabs = RwSignal::new(tabs);

    let active_tab = RwSignal::new(Some(0));
    let rows = tabs.get().into_iter().map(move |item| {
        item.style(move |s| {
            s.font_size(18.)
                .height(36.0)
                .width_full()
                .items_center()
                .transition(Background, Transition::ease_in_out(100.millis()))
                .active(|s| {
                    s.with_theme(|s, t| {
                        s.background(t.primary())
                            .hover(|s| s.background(t.primary_muted()))
                            .border_radius(t.border_radius())
                    })
                })
                .hover(|s| s.cursor(CursorStyle::Pointer))
        })
    });
    let side_bar_list = select::select_list(rows, active_tab).style(|s| {
        s.flex_col()
            .width(140.0)
            .flex_grow(1.0)
            .even(|s| s.background(css::PINK))
    });

    let side_tab_bar = Scroll::new(side_bar_list)
        .debug_name("Side Tab Bar")
        .custom_style(|s| s.shrink_to_fit())
        .style(|s| {
            s.border(1.)
                .flex_col()
                .padding(3.)
                .border_color(palette::css::GRAY)
                .class(LabelClass, |s| s.selectable(false))
        });

    let inspector = Button::new()
        .children("Open Inspector")
        .on_click(|_| Window::current().open_inspector());

    let new_window_button = Button::new().children("Open In Window").on_click(move |_| {
        let name = tabs.with(|tabs| tabs.get(active_tab.get().unwrap_or(0)).copied());
        Window::open(
            move |_| Scroll::new(create_view(name.unwrap_or_default())).style(|s| s.size_full()),
            WindowConfig::default()
                .size(Size::new(700.0, 400.0))
                .title(name.unwrap_or_default()),
        );
    });

    let left_side_bar = Stack::vertical()
        .children((side_tab_bar, new_window_button, inspector))
        .debug_name("Left Side Bar")
        .style(|s| s.height_full().row_gap(5.0));

    let tab = Tab::new(
        move || Some(active_tab.get().unwrap_or(0)),
        move || tabs.get(),
        |it| *it,
        create_view,
    )
    .debug_name("Active Tab")
    .style(|s| s.flex_col().flex_grow(1.0).items_start());

    let tab = Scroll::new(tab).style(|s| s.size_full());

    let floem_logo = Overlay::new()
        .children(
            Svg::new(include_str!("../assets/floem.svg"))
                .style(|s| s.unset_color().size_full().size(50, 50)),
        )
        .style(|s| {
            s.absolute()
                .z_index(1)
                .size(50, 50)
                .inset_bottom(20.)
                .inset_right(15.)
        });

    let view = Stack::horizontal()
        .children((left_side_bar, tab, floem_logo))
        .style(|s| s.padding(5.0).width_full().height_full().column_gap(5.0))
        .window_title(|| "Widget Gallery".to_owned());

    let file_submenu = |m: Submenu| {
        m.item("New Window", |i| {
            i.action(move || {
                Window::open(app_view, None);
            })
        })
        .separator()
        .item("Close Window", |i| {
            i.action(move || {
                window.close();
            })
        })
        .item("Quit Widget Gallery", |i| {
            i.action(|| {
                Application::quit();
            })
        })
    };

    let widget_submenu = |m: Submenu| {
        tabs.with(|tabs| {
            tabs.iter().enumerate().fold(m, |menu, (idx, &tab)| {
                menu.item(tab, move |i| i.action(move || active_tab.set(Some(idx))))
            })
        })
    };

    let view_submenu = |m: Submenu| {
        m.item("Inspector", |i| {
            i.action(|| {
                Window::current().open_inspector();
            })
        })
        .separator()
        .submenu("Navigate to Widget", widget_submenu)
        .separator()
        .item("Next Tab", |i| {
            i.action(move || {
                let current = active_tab.get().unwrap_or(0);
                let tab_count = tabs.get().len();
                active_tab.set(Some((current + 1) % tab_count));
            })
        })
        .item("Previous Tab", |i| {
            i.action(move || {
                let current = active_tab.get().unwrap_or(0);
                let tab_count = tabs.get().len();
                active_tab.set(if current == 0 {
                    Some(tab_count - 1)
                } else {
                    Some(current - 1)
                });
            })
        })
    };

    let theme_submenu = |m: Submenu| {
        m.item("Toggle Global Theme", |i| {
            i.action(Application::toggle_global_theme)
        })
        .item("Toggle Window Theme", |i| {
            i.action(|| Window::current().toggle_theme())
        })
        .separator()
        .item("Set Light Theme", |i| {
            i.action(|| Window::current().set_theme(Some(Theme::Light)))
        })
        .item("Set Dark Theme", |i| {
            i.action(|| Window::current().set_theme(Some(Theme::Dark)))
        })
        .item("Follow OS Theme", |i| {
            i.action(|| Window::current().set_theme(None))
        })
    };

    let window_submenu = |m: Submenu| {
        m.item("Open Current Tab in New Window", |i| {
            i.action(move || {
                let name = tabs.with(|tabs| tabs.get(active_tab.get().unwrap_or(0)).copied());
                Window::open(
                    move |_| {
                        Scroll::new(create_view(name.unwrap_or_default())).style(|s| s.size_full())
                    },
                    WindowConfig::default()
                        .size(Size::new(700.0, 400.0))
                        .title(name.unwrap_or_default()),
                );
            })
        })
        .separator()
        .item("Show Side Panel", |i| {
            i.checked(true).action(|| {
                println!("Toggle sidebar");
            })
        })
    };

    let help_submenu = |m: Submenu| {
        m.item("About Widget Gallery", |i| {
            i.action(|| {
                println!("Floem Widget Gallery - A showcase of UI components built with Floem");
            })
        })
        .separator()
        .item("Floem Documentation", |i| {
            i.action(|| {
                println!("Opening Floem documentation...");
            })
        })
        .item("GitHub Repository", |i| {
            i.action(|| {
                println!("Opening GitHub repository...");
            })
        })
    };
    let window_menu = Menu::new()
        .submenu("File", file_submenu)
        .submenu("View", view_submenu)
        .submenu("Window", window_submenu)
        .submenu("Theme", theme_submenu)
        .submenu("Help", help_submenu);
    // Only native menus show an About item; floem's drawn menus show it as a separator.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let window_menu = window_menu.submenu("About", |s| {
        use floem::menu::AboutMetadataBuilder;
        s.predefined(&PredefinedMenuItem::about(
            Some("widget-gallery"),
            Some(
                AboutMetadataBuilder::new()
                    .name(Some("widget-gallery"))
                    .license(Some("MIT"))
                    .version(Some("0.1.0"))
                    .copyright(Some("Floem Authors"))
                    .build(),
            ),
        ))
    });
    Window::current().set_menu(window_menu);

    let mut window_scale = RwSignal::new(1.);

    view.on_event_stop(
        listener::KeyUp,
        move |_cx,
              KeyEvent {
                  event: KeyboardEvent { modifiers, key, .. },
                  ..
              }| {
            if *key == Key::Named(NamedKey::F11) {
                Window::current().open_inspector();
            } else if *key == Key::Character("q".into()) && modifiers.contains(OS_MOD) {
                Application::quit();
            } else if *key == Key::Character("w".into()) && modifiers.contains(OS_MOD) {
                window.close();
            }
        },
    )
    .on_event_stop(
        listener::KeyDown,
        move |_,
              KeyEvent {
                  event: KeyboardEvent { key, modifiers, .. },
                  ..
              }| match key {
            Key::Character(ch) if (ch == "=" || ch == "+") && modifiers.contains(OS_MOD) => {
                window_scale *= 1.1;
                Window::current().set_scale(window_scale.get());
            }

            Key::Character(ch) if ch == "-" && *modifiers == OS_MOD => {
                window_scale /= 1.1;
                Window::current().set_scale(window_scale.get());
            }

            Key::Character(ch) if ch == "0" && *modifiers == OS_MOD => {
                window_scale.set(1.);
                Window::current().set_scale(window_scale.get());
            }
            _ => {}
        },
    )
}

fn main() {
    floem::Application::new()
        .open_window(app_view, WindowConfig::default().size((1200., 800.)))
        .on_event(|ae| match ae {
            floem::AppEvent::WillTerminate => {
                println!("terminating");
            }
            floem::AppEvent::Reopen {
                has_visible_windows,
            } => {
                if !has_visible_windows {
                    Window::open(app_view, None);
                }
            }
        })
        .run();
}
