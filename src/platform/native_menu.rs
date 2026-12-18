//! Turns floem's menus into muda's, when a real window installs a window menu or shows a
//! context menu. muda builds menus on the main thread only, on macOS.

use std::str::FromStr;

use parking_lot::Mutex;

use super::menu_types::{
    AboutMetadata, Accelerator, Icon, IconSource, Menu, MenuItemKind, Modifiers, NativeIcon,
    PredefinedKind, PredefinedMenuItem, Submenu,
};

/// `menu` as a muda menu, with the same ids, so a native menu event finds its item's action.
pub(crate) fn to_muda(menu: &Menu) -> muda::Menu {
    let native = muda::Menu::with_id(menu.id().as_str());
    for item in menu.items() {
        let _ = native.append(item_to_muda(&item).as_ref());
    }
    native
}

/// One line per native item: kind, id, text, enabled and checked state; submenus nest in
/// brackets; a predefined item shows its text.
pub(crate) fn describe(items: &[muda::MenuItemKind]) -> Vec<String> {
    let on = |enabled: bool| if enabled { "enabled" } else { "disabled" };
    items
        .iter()
        .map(|item| match item {
            muda::MenuItemKind::MenuItem(i) => {
                format!("item {} {} {}", i.id().0, i.text(), on(i.is_enabled()))
            }
            muda::MenuItemKind::Check(i) => format!(
                "check {} {} {} checked={}",
                i.id().0,
                i.text(),
                on(i.is_enabled()),
                i.is_checked()
            ),
            muda::MenuItemKind::Icon(i) => {
                format!("icon {} {} {}", i.id().0, i.text(), on(i.is_enabled()))
            }
            muda::MenuItemKind::Predefined(i) => format!("predefined {}", i.text()),
            muda::MenuItemKind::Submenu(i) => format!(
                "submenu {} {} {} [{}]",
                i.id().0,
                i.text(),
                on(i.is_enabled()),
                describe(&i.items()).join(", ")
            ),
        })
        .collect()
}

/// One line per item of `menu`'s NSMenu: what AppKit shows, which muda has no getter for. Key
/// equivalent with its modifiers, whether the item has an image, and its action; submenus nest
/// in brackets.
#[cfg(target_os = "macos")]
pub(crate) fn describe_appkit(menu: &muda::Menu) -> Vec<String> {
    use muda::ContextMenu;
    // SAFETY: the pointer is the NSMenu `menu` retains, valid while `menu` lives; muda built it
    // on this thread, the main thread.
    let ns_menu = unsafe { &*menu.ns_menu().cast::<objc2_app_kit::NSMenu>() };
    describe_ns_menu(ns_menu)
}

#[cfg(target_os = "macos")]
fn describe_ns_menu(menu: &objc2_app_kit::NSMenu) -> Vec<String> {
    use objc2_app_kit::NSEventModifierFlags as Flags;
    (0..menu.numberOfItems())
        .filter_map(|index| menu.itemAtIndex(index))
        .map(|item| {
            let mask = item.keyEquivalentModifierMask();
            let mut key: String = [
                (Flags::Control, "ctrl+"),
                (Flags::Option, "alt+"),
                (Flags::Shift, "shift+"),
                (Flags::Command, "cmd+"),
            ]
            .into_iter()
            .filter(|(flag, _)| mask.contains(*flag))
            .map(|(_, name)| name)
            .collect();
            key.push_str(&item.keyEquivalent().to_string());
            let action = item.action().map_or_else(
                || "none".to_string(),
                |sel| sel.name().to_string_lossy().into(),
            );
            let mut line = format!("key={key} image={} action={action}", item.image().is_some());
            if let Some(submenu) = item.submenu() {
                line.push_str(&format!(" [{}]", describe_ns_menu(&submenu).join(", ")));
            }
            line
        })
        .collect()
}

fn submenu_to_muda(submenu: &Submenu) -> muda::Submenu {
    let native =
        muda::Submenu::with_id(submenu.id().as_str(), submenu.text(), submenu.is_enabled());
    // muda's icon setters each clear the other icon, so only the one in use is set.
    match submenu.native_icon() {
        Some(icon) => native.set_native_icon(Some(native_icon_to_muda(icon))),
        None => native.set_icon(submenu.icon().as_ref().and_then(icon_to_muda)),
    }
    for item in submenu.items() {
        let _ = native.append(item_to_muda(&item).as_ref());
    }
    native
}

fn item_to_muda(item: &MenuItemKind) -> Box<dyn muda::IsMenuItem> {
    match item {
        MenuItemKind::MenuItem(item) => Box::new(muda::MenuItem::with_id(
            item.id().as_str(),
            item.text(),
            item.is_enabled(),
            item.accelerator().and_then(accelerator_to_muda),
        )),
        MenuItemKind::Check(item) => Box::new(muda::CheckMenuItem::with_id(
            item.id().as_str(),
            item.text(),
            item.is_enabled(),
            item.is_checked(),
            item.accelerator().and_then(accelerator_to_muda),
        )),
        MenuItemKind::Icon(item) => {
            let native = muda::IconMenuItem::with_id(
                item.id().as_str(),
                item.text(),
                item.is_enabled(),
                item.icon().as_ref().and_then(icon_to_muda),
                item.accelerator().and_then(accelerator_to_muda),
            );
            // muda's set_native_icon clears the icon given above, even when given none.
            if let Some(icon) = item.native_icon() {
                native.set_native_icon(Some(native_icon_to_muda(icon)));
            }
            Box::new(native)
        }
        MenuItemKind::Submenu(submenu) => Box::new(submenu_to_muda(submenu)),
        MenuItemKind::Predefined(item) => Box::new(predefined_to_muda(item)),
    }
}

fn predefined_to_muda(item: &PredefinedMenuItem) -> muda::PredefinedMenuItem {
    use muda::PredefinedMenuItem as P;
    let text = item.text();
    let text = text.as_deref();
    match item.kind() {
        PredefinedKind::Separator => P::separator(),
        PredefinedKind::Copy => P::copy(text),
        PredefinedKind::Cut => P::cut(text),
        PredefinedKind::Paste => P::paste(text),
        PredefinedKind::SelectAll => P::select_all(text),
        PredefinedKind::Undo => P::undo(text),
        PredefinedKind::Redo => P::redo(text),
        PredefinedKind::Minimize => P::minimize(text),
        PredefinedKind::Maximize => P::maximize(text),
        PredefinedKind::Fullscreen => P::fullscreen(text),
        PredefinedKind::Hide => P::hide(text),
        PredefinedKind::HideOthers => P::hide_others(text),
        PredefinedKind::ShowAll => P::show_all(text),
        PredefinedKind::CloseWindow => P::close_window(text),
        PredefinedKind::Quit => P::quit(text),
        PredefinedKind::About => P::about(text, item.about_metadata().map(about_to_muda)),
        PredefinedKind::Services => P::services(text),
        PredefinedKind::BringAllToFront => P::bring_all_to_front(text),
    }
}

fn about_to_muda(about: AboutMetadata) -> muda::AboutMetadata {
    muda::AboutMetadata {
        name: about.name,
        version: about.version,
        short_version: about.short_version,
        authors: about.authors,
        comments: about.comments,
        copyright: about.copyright,
        license: about.license,
        website: about.website,
        website_label: about.website_label,
        credits: about.credits,
        icon: about.icon.as_ref().and_then(icon_to_muda),
    }
}

fn icon_to_muda(icon: &Icon) -> Option<muda::Icon> {
    match icon.source() {
        IconSource::Rgba {
            rgba,
            width,
            height,
        } => muda::Icon::from_rgba(rgba.clone(), *width, *height).ok(),
        #[cfg(windows)]
        IconSource::Path { path, size } => muda::Icon::from_path(path, *size).ok(),
        #[cfg(windows)]
        IconSource::Resource { ordinal, size } => muda::Icon::from_resource(*ordinal, *size).ok(),
    }
}

/// The keys already warned about, so each is logged once.
static UNNAMED_KEYS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// `accelerator` in muda's keyboard types, which name keys by the same names as floem's, or
/// `None` for a key muda's cannot name.
pub(crate) fn accelerator_to_muda(
    accelerator: Accelerator,
) -> Option<muda::accelerator::Accelerator> {
    use muda::accelerator::{Code as MudaCode, Modifiers as MudaModifiers};
    let name = accelerator.key().to_string();
    let Ok(key) = MudaCode::from_str(&name) else {
        let mut warned = UNNAMED_KEYS.lock();
        if !warned.contains(&name) {
            tracing::warn!(
                key = %name,
                "a menu accelerator's key has no name in the native menu's keyboard types; the \
                 native item shows no accelerator"
            );
            warned.push(name);
        }
        return None;
    };
    let mods = accelerator.modifiers();
    let mut native = MudaModifiers::empty();
    for (floem, muda) in [
        (Modifiers::SHIFT, MudaModifiers::SHIFT),
        (Modifiers::CONTROL, MudaModifiers::CONTROL),
        (Modifiers::ALT, MudaModifiers::ALT),
        (Modifiers::META, MudaModifiers::META),
    ] {
        if mods.contains(floem) {
            native |= muda;
        }
    }
    Some(muda::accelerator::Accelerator::new(Some(native), key))
}

macro_rules! native_icons {
    ($($name:ident),* $(,)?) => {
        fn native_icon_to_muda(icon: NativeIcon) -> muda::NativeIcon {
            match icon {
                $(NativeIcon::$name => muda::NativeIcon::$name,)*
            }
        }
    };
}

native_icons!(
    Add,
    Advanced,
    Bluetooth,
    Bookmarks,
    Caution,
    ColorPanel,
    ColumnView,
    Computer,
    EnterFullScreen,
    Everyone,
    ExitFullScreen,
    FlowView,
    Folder,
    FolderBurnable,
    FolderSmart,
    FollowLinkFreestanding,
    FontPanel,
    GoLeft,
    GoRight,
    Home,
    IChatTheater,
    IconView,
    Info,
    InvalidDataFreestanding,
    LeftFacingTriangle,
    ListView,
    LockLocked,
    LockUnlocked,
    MenuMixedState,
    MenuOnState,
    MobileMe,
    MultipleDocuments,
    Network,
    Path,
    PreferencesGeneral,
    QuickLook,
    RefreshFreestanding,
    Refresh,
    Remove,
    RevealFreestanding,
    RightFacingTriangle,
    Share,
    Slideshow,
    SmartBadge,
    StatusAvailable,
    StatusNone,
    StatusPartiallyAvailable,
    StatusUnavailable,
    StopProgressFreestanding,
    StopProgress,
    TrashEmpty,
    TrashFull,
    User,
    UserAccounts,
    UserGroup,
    UserGuest,
);

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use muda::accelerator::{Code as MudaCode, Modifiers as MudaModifiers};

    use super::{about_to_muda, accelerator_to_muda, icon_to_muda, native_icon_to_muda};
    use crate::platform::menu_types::{
        AboutMetadataBuilder, Accelerator, Code, Icon, Modifiers, NativeIcon,
    };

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

    /// The warnings logged while `f` runs.
    fn warnings(f: impl FnOnce()) -> usize {
        use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

        struct Warnings(Arc<Mutex<usize>>);
        impl<S: tracing::Subscriber> Layer<S> for Warnings {
            fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
                if *event.metadata().level() == tracing::Level::WARN {
                    *self.0.lock().unwrap() += 1;
                }
            }
        }
        let seen = Arc::new(Mutex::new(0));
        let subscriber = tracing_subscriber::registry().with(Warnings(seen.clone()));
        keep_idle_dispatchers();
        tracing::subscriber::with_default(subscriber, f);
        *seen.lock().unwrap()
    }

    #[test]
    fn an_accelerator_converts_its_modifiers_and_key_by_name() {
        let cases = [
            (
                Modifiers::META | Modifiers::SHIFT,
                Code::KeyO,
                MudaModifiers::META | MudaModifiers::SHIFT,
                MudaCode::KeyO,
            ),
            (
                Modifiers::CONTROL | Modifiers::ALT,
                Code::F12,
                MudaModifiers::CONTROL | MudaModifiers::ALT,
                MudaCode::F12,
            ),
            (
                Modifiers::empty(),
                Code::NumpadEnter,
                MudaModifiers::empty(),
                MudaCode::NumpadEnter,
            ),
            (
                Modifiers::SHIFT,
                Code::Backquote,
                MudaModifiers::SHIFT,
                MudaCode::Backquote,
            ),
        ];
        for (mods, key, muda_mods, muda_key) in cases {
            assert_eq!(
                accelerator_to_muda(Accelerator::new(Some(mods), key)),
                Some(muda::accelerator::Accelerator::new(
                    Some(muda_mods),
                    muda_key
                )),
                "{mods:?}+{key}"
            );
        }
    }

    #[test]
    fn a_key_muda_cannot_name_converts_to_no_accelerator_and_warns_once() {
        let accelerator = Accelerator::new(Some(Modifiers::META), Code::KeyboardBacklightToggle);
        let warned = warnings(|| {
            assert_eq!(accelerator_to_muda(accelerator), None);
            assert_eq!(accelerator_to_muda(accelerator), None);
        });
        assert_eq!(warned, 1, "warnings over two conversions");
    }

    #[test]
    fn an_icon_and_about_metadata_convert_field_by_field() {
        let rgba = vec![255, 0, 0, 255, 0, 255, 0, 255];
        assert!(icon_to_muda(&Icon::from_rgba(rgba.clone(), 2, 1).unwrap()).is_some());
        let about = AboutMetadataBuilder::new()
            .name(Some("Demo"))
            .version(Some("1.2"))
            .short_version(Some("1"))
            .authors(Some(vec!["A".to_string(), "B".to_string()]))
            .comments(Some("comments"))
            .copyright(Some("copyright"))
            .license(Some("MIT"))
            .website(Some("https://example.com"))
            .website_label(Some("site"))
            .credits(Some("credits"))
            .icon(Some(Icon::from_rgba(rgba, 2, 1).unwrap()))
            .build();
        let native = about_to_muda(about);
        assert_eq!(
            (
                native.name.as_deref(),
                native.version.as_deref(),
                native.short_version.as_deref(),
                native.authors.clone(),
                native.comments.as_deref(),
                native.copyright.as_deref(),
                native.license.as_deref(),
                native.website.as_deref(),
                native.website_label.as_deref(),
                native.credits.as_deref(),
                native.icon.is_some(),
            ),
            (
                Some("Demo"),
                Some("1.2"),
                Some("1"),
                Some(vec!["A".to_string(), "B".to_string()]),
                Some("comments"),
                Some("copyright"),
                Some("MIT"),
                Some("https://example.com"),
                Some("site"),
                Some("credits"),
                true,
            )
        );
    }

    #[test]
    fn a_native_icon_converts_by_name() {
        for icon in [NativeIcon::Add, NativeIcon::Folder, NativeIcon::UserGuest] {
            assert_eq!(
                format!("{:?}", native_icon_to_muda(icon)),
                format!("{icon:?}")
            );
        }
    }
}
