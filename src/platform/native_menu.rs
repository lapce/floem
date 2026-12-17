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

fn submenu_to_muda(submenu: &Submenu) -> muda::Submenu {
    let native =
        muda::Submenu::with_id(submenu.id().as_str(), submenu.text(), submenu.is_enabled());
    native.set_icon(submenu.icon().as_ref().and_then(icon_to_muda));
    native.set_native_icon(submenu.native_icon().map(native_icon_to_muda));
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
            native.set_native_icon(item.native_icon().map(native_icon_to_muda));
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
