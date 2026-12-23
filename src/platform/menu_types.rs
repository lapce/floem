//! floem's menu item types, on every platform. They follow muda's names, constructors and
//! methods. A real window turns them into native menus on macOS and Windows when it installs a
//! window menu or shows a context menu; Linux, FreeBSD and wasm32 draw them; a headless app
//! records them.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;
use std::str::FromStr;

pub use ui_events::keyboard::{Code, Modifiers};

/// The modifier that `CmdOrCtrl` names: Cmd on macOS, Ctrl elsewhere.
#[cfg(target_os = "macos")]
pub const CMD_OR_CTRL: Modifiers = Modifiers::META;
/// The modifier that `CmdOrCtrl` names: Cmd on macOS, Ctrl elsewhere.
#[cfg(not(target_os = "macos"))]
pub const CMD_OR_CTRL: Modifiers = Modifiers::CONTROL;

/// The id a menu event carries for the item it came from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MenuId(pub String);

impl MenuId {
    pub fn new<S: AsRef<str>>(id: S) -> Self {
        Self(id.as_ref().to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for MenuId {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl From<&str> for MenuId {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}

impl AsRef<str> for MenuId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl PartialEq<&str> for MenuId {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl fmt::Display for MenuId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn next_id() -> MenuId {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    MenuId(format!(
        "floem-menu-{}",
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

/// An error from appending an item to a menu.
#[derive(Debug)]
pub struct MenuError;

impl fmt::Display for MenuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("menu error")
    }
}

impl std::error::Error for MenuError {}

/// The result of a menu operation.
pub type Result<T> = std::result::Result<T, MenuError>;

/// A menu or submenu entry.
#[derive(Clone, Debug)]
pub enum MenuItemKind {
    MenuItem(MenuItem),
    Submenu(Submenu),
    Predefined(PredefinedMenuItem),
    Check(CheckMenuItem),
    Icon(IconMenuItem),
}

impl MenuItemKind {
    pub fn id(&self) -> &MenuId {
        match self {
            Self::MenuItem(item) => item.id(),
            Self::Submenu(item) => item.id(),
            Self::Predefined(item) => item.id(),
            Self::Check(item) => item.id(),
            Self::Icon(item) => item.id(),
        }
    }
}

/// An item a menu or submenu can hold.
pub trait IsMenuItem {
    fn kind(&self) -> MenuItemKind;
    fn id(&self) -> &MenuId;
}

macro_rules! is_menu_item {
    ($ty:ident, $variant:ident) => {
        impl IsMenuItem for $ty {
            fn kind(&self) -> MenuItemKind {
                MenuItemKind::$variant(self.clone())
            }

            fn id(&self) -> &MenuId {
                &self.id
            }
        }
    };
}

is_menu_item!(MenuItem, MenuItem);
is_menu_item!(Submenu, Submenu);
is_menu_item!(PredefinedMenuItem, Predefined);
is_menu_item!(CheckMenuItem, Check);
is_menu_item!(IconMenuItem, Icon);

/// A window's menu bar or a context menu. Clones share their items, as muda's do.
#[derive(Clone, Debug)]
pub struct Menu {
    id: MenuId,
    items: Rc<RefCell<Vec<MenuItemKind>>>,
}

impl Default for Menu {
    fn default() -> Self {
        Self::new()
    }
}

impl Menu {
    pub fn new() -> Self {
        Self::with_id(next_id())
    }

    pub fn with_id<I: Into<MenuId>>(id: I) -> Self {
        Self {
            id: id.into(),
            items: Default::default(),
        }
    }

    pub fn with_items(items: &[&dyn IsMenuItem]) -> Result<Self> {
        let menu = Self::new();
        menu.append_items(items)?;
        Ok(menu)
    }

    pub fn id(&self) -> &MenuId {
        &self.id
    }

    pub fn append(&self, item: &dyn IsMenuItem) -> Result<()> {
        self.items.borrow_mut().push(item.kind());
        Ok(())
    }

    pub fn append_items(&self, items: &[&dyn IsMenuItem]) -> Result<()> {
        for item in items {
            self.append(*item)?;
        }
        Ok(())
    }

    pub fn prepend(&self, item: &dyn IsMenuItem) -> Result<()> {
        self.insert(item, 0)
    }

    pub fn insert(&self, item: &dyn IsMenuItem, position: usize) -> Result<()> {
        let mut items = self.items.borrow_mut();
        if position > items.len() {
            return Err(MenuError);
        }
        items.insert(position, item.kind());
        Ok(())
    }

    pub fn remove(&self, item: &dyn IsMenuItem) -> Result<()> {
        let mut items = self.items.borrow_mut();
        let index = items
            .iter()
            .position(|kind| kind.id() == item.id())
            .ok_or(MenuError)?;
        items.remove(index);
        Ok(())
    }

    pub fn remove_at(&self, position: usize) -> Option<MenuItemKind> {
        let mut items = self.items.borrow_mut();
        (position < items.len()).then(|| items.remove(position))
    }

    pub fn items(&self) -> Vec<MenuItemKind> {
        self.items.borrow().clone()
    }
}

#[derive(Debug)]
struct SubmenuState {
    text: String,
    enabled: bool,
    icon: Option<Icon>,
    native_icon: Option<NativeIcon>,
}

/// A menu entry that opens a nested menu. Clones share their state, as muda's do.
///
/// An app builds one with [`menu::Submenu`](crate::menu::Submenu).
#[derive(Clone, Debug)]
pub struct Submenu {
    id: MenuId,
    state: Rc<RefCell<SubmenuState>>,
    menu: Menu,
}

impl Submenu {
    pub fn new<S: AsRef<str>>(text: S, enabled: bool) -> Self {
        Self::with_id(next_id(), text, enabled)
    }

    pub fn with_id<I: Into<MenuId>, S: AsRef<str>>(id: I, text: S, enabled: bool) -> Self {
        let id = id.into();
        Self {
            menu: Menu::with_id(id.clone()),
            id,
            state: Rc::new(RefCell::new(SubmenuState {
                text: text.as_ref().to_string(),
                enabled,
                icon: None,
                native_icon: None,
            })),
        }
    }

    pub fn with_items<S: AsRef<str>>(
        text: S,
        enabled: bool,
        items: &[&dyn IsMenuItem],
    ) -> Result<Self> {
        let submenu = Self::new(text, enabled);
        submenu.append_items(items)?;
        Ok(submenu)
    }

    pub fn id(&self) -> &MenuId {
        &self.id
    }

    pub fn append(&self, item: &dyn IsMenuItem) -> Result<()> {
        self.menu.append(item)
    }

    pub fn append_items(&self, items: &[&dyn IsMenuItem]) -> Result<()> {
        self.menu.append_items(items)
    }

    pub fn prepend(&self, item: &dyn IsMenuItem) -> Result<()> {
        self.menu.prepend(item)
    }

    pub fn insert(&self, item: &dyn IsMenuItem, position: usize) -> Result<()> {
        self.menu.insert(item, position)
    }

    pub fn remove(&self, item: &dyn IsMenuItem) -> Result<()> {
        self.menu.remove(item)
    }

    pub fn remove_at(&self, position: usize) -> Option<MenuItemKind> {
        self.menu.remove_at(position)
    }

    pub fn items(&self) -> Vec<MenuItemKind> {
        self.menu.items()
    }

    pub fn text(&self) -> String {
        self.state.borrow().text.clone()
    }

    pub fn set_text<S: AsRef<str>>(&self, text: S) {
        self.state.borrow_mut().text = text.as_ref().to_string();
    }

    pub fn is_enabled(&self) -> bool {
        self.state.borrow().enabled
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.state.borrow_mut().enabled = enabled;
    }

    pub fn icon(&self) -> Option<Icon> {
        self.state.borrow().icon.clone()
    }

    pub fn set_icon(&self, icon: Option<Icon>) {
        self.state.borrow_mut().icon = icon;
    }

    pub fn native_icon(&self) -> Option<NativeIcon> {
        self.state.borrow().native_icon
    }

    pub fn set_native_icon(&self, icon: Option<NativeIcon>) {
        self.state.borrow_mut().native_icon = icon;
    }
}

#[derive(Debug)]
struct ItemState {
    text: String,
    enabled: bool,
    accelerator: Option<Accelerator>,
}

macro_rules! item_state_methods {
    () => {
        pub fn id(&self) -> &MenuId {
            &self.id
        }

        pub fn text(&self) -> String {
            self.state.borrow().item.text.clone()
        }

        pub fn set_text<S: AsRef<str>>(&self, text: S) {
            self.state.borrow_mut().item.text = text.as_ref().to_string();
        }

        pub fn is_enabled(&self) -> bool {
            self.state.borrow().item.enabled
        }

        pub fn set_enabled(&self, enabled: bool) {
            self.state.borrow_mut().item.enabled = enabled;
        }

        pub fn accelerator(&self) -> Option<Accelerator> {
            self.state.borrow().item.accelerator
        }

        pub fn set_accelerator(&self, accelerator: Option<Accelerator>) -> Result<()> {
            self.state.borrow_mut().item.accelerator = accelerator;
            Ok(())
        }
    };
}

#[derive(Debug)]
struct PlainState {
    item: ItemState,
}

/// A menu entry with text. Clones share their state, as muda's do.
#[derive(Clone, Debug)]
pub struct MenuItem {
    id: MenuId,
    state: Rc<RefCell<PlainState>>,
}

impl MenuItem {
    pub fn new<S: AsRef<str>>(text: S, enabled: bool, accelerator: Option<Accelerator>) -> Self {
        Self::with_id(next_id(), text, enabled, accelerator)
    }

    pub fn with_id<I: Into<MenuId>, S: AsRef<str>>(
        id: I,
        text: S,
        enabled: bool,
        accelerator: Option<Accelerator>,
    ) -> Self {
        Self {
            id: id.into(),
            state: Rc::new(RefCell::new(PlainState {
                item: ItemState {
                    text: text.as_ref().to_string(),
                    enabled,
                    accelerator,
                },
            })),
        }
    }

    item_state_methods!();
}

#[derive(Debug)]
struct CheckState {
    item: ItemState,
    checked: bool,
}

/// A menu entry with a check mark. Clones share their state, as muda's do.
#[derive(Clone, Debug)]
pub struct CheckMenuItem {
    id: MenuId,
    state: Rc<RefCell<CheckState>>,
}

impl CheckMenuItem {
    pub fn new<S: AsRef<str>>(
        text: S,
        enabled: bool,
        checked: bool,
        accelerator: Option<Accelerator>,
    ) -> Self {
        Self::with_id(next_id(), text, enabled, checked, accelerator)
    }

    pub fn with_id<I: Into<MenuId>, S: AsRef<str>>(
        id: I,
        text: S,
        enabled: bool,
        checked: bool,
        accelerator: Option<Accelerator>,
    ) -> Self {
        Self {
            id: id.into(),
            state: Rc::new(RefCell::new(CheckState {
                item: ItemState {
                    text: text.as_ref().to_string(),
                    enabled,
                    accelerator,
                },
                checked,
            })),
        }
    }

    item_state_methods!();

    pub fn is_checked(&self) -> bool {
        self.state.borrow().checked
    }

    pub fn set_checked(&self, checked: bool) {
        self.state.borrow_mut().checked = checked;
    }
}

#[derive(Debug)]
struct IconState {
    item: ItemState,
    icon: Option<Icon>,
    native_icon: Option<NativeIcon>,
}

/// A menu entry with an icon. Clones share their state, as muda's do.
#[derive(Clone, Debug)]
pub struct IconMenuItem {
    id: MenuId,
    state: Rc<RefCell<IconState>>,
}

impl IconMenuItem {
    pub fn new<S: AsRef<str>>(
        text: S,
        enabled: bool,
        icon: Option<Icon>,
        accelerator: Option<Accelerator>,
    ) -> Self {
        Self::with_id(next_id(), text, enabled, icon, accelerator)
    }

    pub fn with_id<I: Into<MenuId>, S: AsRef<str>>(
        id: I,
        text: S,
        enabled: bool,
        icon: Option<Icon>,
        accelerator: Option<Accelerator>,
    ) -> Self {
        Self::build(id.into(), text, enabled, icon, None, accelerator)
    }

    pub fn with_native_icon<S: AsRef<str>>(
        text: S,
        enabled: bool,
        native_icon: Option<NativeIcon>,
        accelerator: Option<Accelerator>,
    ) -> Self {
        Self::build(next_id(), text, enabled, None, native_icon, accelerator)
    }

    pub fn with_id_and_native_icon<I: Into<MenuId>, S: AsRef<str>>(
        id: I,
        text: S,
        enabled: bool,
        native_icon: Option<NativeIcon>,
        accelerator: Option<Accelerator>,
    ) -> Self {
        Self::build(id.into(), text, enabled, None, native_icon, accelerator)
    }

    fn build<S: AsRef<str>>(
        id: MenuId,
        text: S,
        enabled: bool,
        icon: Option<Icon>,
        native_icon: Option<NativeIcon>,
        accelerator: Option<Accelerator>,
    ) -> Self {
        Self {
            id,
            state: Rc::new(RefCell::new(IconState {
                item: ItemState {
                    text: text.as_ref().to_string(),
                    enabled,
                    accelerator,
                },
                icon,
                native_icon,
            })),
        }
    }

    item_state_methods!();

    pub fn icon(&self) -> Option<Icon> {
        self.state.borrow().icon.clone()
    }

    pub fn set_icon(&self, icon: Option<Icon>) {
        self.state.borrow_mut().icon = icon;
    }

    pub fn native_icon(&self) -> Option<NativeIcon> {
        self.state.borrow().native_icon
    }

    pub fn set_native_icon(&self, icon: Option<NativeIcon>) {
        self.state.borrow_mut().native_icon = icon;
    }
}

/// Which predefined item a [`PredefinedMenuItem`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PredefinedKind {
    Separator,
    Copy,
    Cut,
    Paste,
    SelectAll,
    Undo,
    Redo,
    Minimize,
    Maximize,
    Fullscreen,
    Hide,
    HideOthers,
    ShowAll,
    CloseWindow,
    Quit,
    About,
    Services,
    BringAllToFront,
}

#[derive(Debug)]
struct PredefinedState {
    text: Option<String>,
    about: Option<AboutMetadata>,
}

/// An item whose action the platform provides, such as Copy or Quit. Floem's drawn menus show
/// each as a separator. Clones share their state, as muda's do.
#[derive(Clone, Debug)]
pub struct PredefinedMenuItem {
    id: MenuId,
    kind: PredefinedKind,
    state: Rc<RefCell<PredefinedState>>,
}

macro_rules! predefined {
    ($($name:ident => $kind:ident),* $(,)?) => {
        $(
            pub fn $name(text: Option<&str>) -> Self {
                Self::make(PredefinedKind::$kind, text, None)
            }
        )*
    };
}

impl PredefinedMenuItem {
    pub fn separator() -> Self {
        Self::make(PredefinedKind::Separator, None, None)
    }

    predefined!(
        copy => Copy,
        cut => Cut,
        paste => Paste,
        select_all => SelectAll,
        undo => Undo,
        redo => Redo,
        minimize => Minimize,
        maximize => Maximize,
        fullscreen => Fullscreen,
        hide => Hide,
        hide_others => HideOthers,
        show_all => ShowAll,
        close_window => CloseWindow,
        quit => Quit,
        services => Services,
        bring_all_to_front => BringAllToFront,
    );

    pub fn about(text: Option<&str>, metadata: Option<AboutMetadata>) -> Self {
        Self::make(PredefinedKind::About, text, metadata)
    }

    fn make(kind: PredefinedKind, text: Option<&str>, about: Option<AboutMetadata>) -> Self {
        Self {
            id: next_id(),
            kind,
            state: Rc::new(RefCell::new(PredefinedState {
                text: text.map(str::to_string),
                about,
            })),
        }
    }

    pub fn id(&self) -> &MenuId {
        &self.id
    }

    pub fn kind(&self) -> PredefinedKind {
        self.kind
    }

    /// The text given for the item, or `None` for the platform's own.
    pub fn text(&self) -> Option<String> {
        self.state.borrow().text.clone()
    }

    pub fn set_text<S: AsRef<str>>(&self, text: S) {
        self.state.borrow_mut().text = Some(text.as_ref().to_string());
    }

    /// The About item's metadata.
    pub fn about_metadata(&self) -> Option<AboutMetadata> {
        self.state.borrow().about.clone()
    }
}

/// The application metadata an About item shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AboutMetadata {
    pub name: Option<String>,
    pub version: Option<String>,
    pub short_version: Option<String>,
    pub authors: Option<Vec<String>>,
    pub comments: Option<String>,
    pub copyright: Option<String>,
    pub license: Option<String>,
    pub website: Option<String>,
    pub website_label: Option<String>,
    pub credits: Option<String>,
    pub icon: Option<Icon>,
}

/// Builds an [`AboutMetadata`].
#[derive(Clone, Debug, Default)]
pub struct AboutMetadataBuilder(AboutMetadata);

macro_rules! about_setters {
    ($($field:ident),* $(,)?) => {
        $(
            pub fn $field<S: Into<String>>(mut self, $field: Option<S>) -> Self {
                self.0.$field = $field.map(Into::into);
                self
            }
        )*
    };
}

impl AboutMetadataBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    about_setters!(
        name,
        version,
        short_version,
        comments,
        copyright,
        license,
        website,
        website_label,
        credits,
    );

    pub fn authors(mut self, authors: Option<Vec<String>>) -> Self {
        self.0.authors = authors;
        self
    }

    pub fn icon(mut self, icon: Option<Icon>) -> Self {
        self.0.icon = icon;
        self
    }

    pub fn build(self) -> AboutMetadata {
        self.0
    }
}

/// An error from [`Icon::from_rgba`] and, on Windows, the other icon constructors.
#[derive(Debug)]
pub enum BadIcon {
    /// The `rgba` length isn't divisible by 4, so it can't be 32bpp RGBA pixels.
    ByteCountNotDivisibleBy4 { byte_count: usize },
    /// The number of pixels (`rgba.len() / 4`) isn't `width * height`.
    DimensionsVsPixelCount {
        width: u32,
        height: u32,
        width_x_height: usize,
        pixel_count: usize,
    },
    /// The platform failed to create the icon.
    OsError(std::io::Error),
}

impl fmt::Display for BadIcon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ByteCountNotDivisibleBy4 { byte_count } => write!(
                f,
                "the length of the `rgba` argument ({byte_count}) isn't divisible by 4"
            ),
            Self::DimensionsVsPixelCount {
                width,
                height,
                width_x_height,
                pixel_count,
            } => write!(
                f,
                "the specified dimensions ({width}x{height}) don't match the number of pixels \
                 supplied by the `rgba` argument ({pixel_count}); for those dimensions, the \
                 expected pixel count is {width_x_height}"
            ),
            Self::OsError(e) => write!(f, "OS error when instantiating the icon: {e}"),
        }
    }
}

impl std::error::Error for BadIcon {}

/// Where an [`Icon`]'s pixels come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconSource {
    Rgba {
        rgba: Vec<u8>,
        width: u32,
        height: u32,
    },
    #[cfg(windows)]
    Path {
        path: std::path::PathBuf,
        size: Option<(u32, u32)>,
    },
    #[cfg(windows)]
    Resource {
        ordinal: u16,
        size: Option<(u32, u32)>,
    },
}

/// A menu item's icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Icon(IconSource);

impl Icon {
    pub fn from_rgba(rgba: Vec<u8>, width: u32, height: u32) -> std::result::Result<Self, BadIcon> {
        if !rgba.len().is_multiple_of(4) {
            return Err(BadIcon::ByteCountNotDivisibleBy4 {
                byte_count: rgba.len(),
            });
        }
        let pixel_count = rgba.len() / 4;
        let width_x_height = width as usize * height as usize;
        if pixel_count != width_x_height {
            return Err(BadIcon::DimensionsVsPixelCount {
                width,
                height,
                width_x_height,
                pixel_count,
            });
        }
        Ok(Self(IconSource::Rgba {
            rgba,
            width,
            height,
        }))
    }

    /// An icon read from `path` when a native menu shows it.
    #[cfg(windows)]
    pub fn from_path<P: AsRef<std::path::Path>>(
        path: P,
        size: Option<(u32, u32)>,
    ) -> std::result::Result<Self, BadIcon> {
        Ok(Self(IconSource::Path {
            path: path.as_ref().to_path_buf(),
            size,
        }))
    }

    /// An icon loaded from the executable's resource `ordinal` when a native menu shows it.
    #[cfg(windows)]
    pub fn from_resource(
        ordinal: u16,
        size: Option<(u32, u32)>,
    ) -> std::result::Result<Self, BadIcon> {
        Ok(Self(IconSource::Resource { ordinal, size }))
    }

    pub fn source(&self) -> &IconSource {
        &self.0
    }
}

/// muda's macOS template icons, by the same names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NativeIcon {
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
}

#[cfg(target_arch = "wasm32")]
pub enum MenuTheme {
    Light,
    Dark,
}

/// A keyboard shortcut shown beside a menu item: optional modifiers and one key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Accelerator {
    mods: Modifiers,
    key: Code,
}

/// The modifiers an accelerator keeps.
const ACCELERATOR_MODS: Modifiers = Modifiers::SHIFT
    .union(Modifiers::CONTROL)
    .union(Modifiers::ALT)
    .union(Modifiers::META);

impl Accelerator {
    /// An accelerator on `key` with `mods`, of which it keeps Shift, Ctrl, Alt and Meta.
    #[allow(deprecated)]
    pub fn new(mods: Option<Modifiers>, key: Code) -> Self {
        let mut mods = mods.unwrap_or_else(Modifiers::empty);
        if mods.contains(Modifiers::SUPER) {
            mods.remove(Modifiers::SUPER);
            mods.insert(Modifiers::META);
        }
        Self {
            mods: mods & ACCELERATOR_MODS,
            key,
        }
    }

    /// A number that identifies the modifiers and key.
    pub fn id(&self) -> u32 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.mods.bits().hash(&mut hasher);
        self.key.to_string().hash(&mut hasher);
        hasher.finish() as u32
    }

    pub fn modifiers(&self) -> Modifiers {
        self.mods
    }

    pub fn key(&self) -> Code {
        self.key
    }

    /// Whether `modifiers` (Shift, Ctrl, Alt and Meta only) and `key` are this accelerator's.
    pub fn matches(
        &self,
        modifiers: impl std::borrow::Borrow<Modifiers>,
        key: impl std::borrow::Borrow<Code>,
    ) -> bool {
        self.mods == *modifiers.borrow() & ACCELERATOR_MODS && self.key == *key.borrow()
    }
}

/// An error from parsing an [`Accelerator`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcceleratorParseError {
    /// A token that names no key.
    UnsupportedKey(String),
    /// An empty token, as in `Ctrl++`.
    EmptyToken(String),
    /// Not modifiers followed by exactly one key.
    InvalidFormat(String),
}

impl fmt::Display for AcceleratorParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedKey(key) => {
                write!(
                    f,
                    "couldn't recognize \"{key}\" as a key for an accelerator"
                )
            }
            Self::EmptyToken(s) => write!(f, "found an empty token while parsing accelerator: {s}"),
            Self::InvalidFormat(s) => write!(
                f,
                "invalid accelerator \"{s}\": the modifiers come first, then one key, as in \
                 \"Shift + Alt + K\""
            ),
        }
    }
}

impl std::error::Error for AcceleratorParseError {}

impl FromStr for Accelerator {
    type Err = AcceleratorParseError;

    /// Parses modifiers then one key, joined by `+`: `"CmdOrCtrl+Shift+S"`, `"alt+KeyQ"`.
    /// Modifiers are `Shift`, `Ctrl`/`Control`, `Alt`/`Option`, `Cmd`/`Command`/`Super` and
    /// `CmdOrCtrl` (Cmd on macOS, Ctrl elsewhere). A key is a [`Code`] name, a letter, a digit,
    /// one of `` ` \ [ ] , = - . ' ; / ``, or a short name such as `Up`, `Esc` or `Num1`. Case is
    /// ignored.
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        let tokens: Vec<&str> = s.split('+').collect();
        let mut mods = Modifiers::empty();
        let mut key = None;
        if tokens.len() == 1 {
            key = Some(parse_key(tokens[0])?);
        } else {
            for raw in tokens {
                let token = raw.trim();
                if token.is_empty() {
                    return Err(AcceleratorParseError::EmptyToken(s.to_string()));
                }
                if key.is_some() {
                    return Err(AcceleratorParseError::InvalidFormat(s.to_string()));
                }
                match token.to_uppercase().as_str() {
                    "OPTION" | "ALT" => mods |= Modifiers::ALT,
                    "CONTROL" | "CTRL" => mods |= Modifiers::CONTROL,
                    "COMMAND" | "CMD" | "SUPER" => mods |= Modifiers::META,
                    "SHIFT" => mods |= Modifiers::SHIFT,
                    "COMMANDORCONTROL" | "COMMANDORCTRL" | "CMDORCTRL" | "CMDORCONTROL" => {
                        mods |= CMD_OR_CTRL
                    }
                    _ => key = Some(parse_key(token)?),
                }
            }
        }
        let key = key.ok_or_else(|| AcceleratorParseError::InvalidFormat(s.to_string()))?;
        Ok(Self::new(Some(mods), key))
    }
}

impl TryFrom<&str> for Accelerator {
    type Error = AcceleratorParseError;

    fn try_from(value: &str) -> std::result::Result<Self, Self::Error> {
        value.parse()
    }
}

impl TryFrom<String> for Accelerator {
    type Error = AcceleratorParseError;

    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        value.parse()
    }
}

/// The keys an accelerator string can name by their [`Code`] name, case ignored.
const NAMED_KEYS: &[Code] = &[
    Code::Backquote,
    Code::Backslash,
    Code::BracketLeft,
    Code::BracketRight,
    Code::Comma,
    Code::Equal,
    Code::Minus,
    Code::Period,
    Code::Quote,
    Code::Semicolon,
    Code::Slash,
    Code::Backspace,
    Code::CapsLock,
    Code::Enter,
    Code::Space,
    Code::Tab,
    Code::Delete,
    Code::End,
    Code::Home,
    Code::Insert,
    Code::PageDown,
    Code::PageUp,
    Code::PrintScreen,
    Code::ScrollLock,
    Code::ArrowDown,
    Code::ArrowLeft,
    Code::ArrowRight,
    Code::ArrowUp,
    Code::NumLock,
    Code::NumpadAdd,
    Code::NumpadDecimal,
    Code::NumpadDivide,
    Code::NumpadEnter,
    Code::NumpadEqual,
    Code::NumpadMultiply,
    Code::NumpadSubtract,
    Code::Escape,
    Code::AudioVolumeDown,
    Code::AudioVolumeUp,
    Code::AudioVolumeMute,
    Code::KeyboardBacklightToggle,
];

fn parse_key(token: &str) -> std::result::Result<Code, AcceleratorParseError> {
    let upper = token.to_uppercase();
    let unsupported = || AcceleratorParseError::UnsupportedKey(token.to_string());
    let by_name = |name: &str| Code::from_str(name).map_err(|_| unsupported());
    let mut chars = upper.chars();
    if let (Some(c), None) = (chars.next(), chars.clone().next()) {
        return match c {
            'A'..='Z' => by_name(&format!("Key{c}")),
            '0'..='9' => by_name(&format!("Digit{c}")),
            '`' => Ok(Code::Backquote),
            '\\' => Ok(Code::Backslash),
            '[' => Ok(Code::BracketLeft),
            ']' => Ok(Code::BracketRight),
            ',' => Ok(Code::Comma),
            '=' => Ok(Code::Equal),
            '-' => Ok(Code::Minus),
            '.' => Ok(Code::Period),
            '\'' => Ok(Code::Quote),
            ';' => Ok(Code::Semicolon),
            '/' => Ok(Code::Slash),
            _ => Err(unsupported()),
        };
    }
    let short = match upper.as_str() {
        "UP" => Some(Code::ArrowUp),
        "DOWN" => Some(Code::ArrowDown),
        "LEFT" => Some(Code::ArrowLeft),
        "RIGHT" => Some(Code::ArrowRight),
        "ESC" => Some(Code::Escape),
        "NUMADD" | "NUMPADPLUS" | "NUMPLUS" => Some(Code::NumpadAdd),
        "NUMDECIMAL" => Some(Code::NumpadDecimal),
        "NUMDIVIDE" => Some(Code::NumpadDivide),
        "NUMENTER" => Some(Code::NumpadEnter),
        "NUMEQUAL" => Some(Code::NumpadEqual),
        "NUMMULTIPLY" => Some(Code::NumpadMultiply),
        "NUMSUBTRACT" => Some(Code::NumpadSubtract),
        "VOLUMEDOWN" => Some(Code::AudioVolumeDown),
        "VOLUMEUP" => Some(Code::AudioVolumeUp),
        "VOLUMEMUTE" => Some(Code::AudioVolumeMute),
        _ => None,
    };
    if let Some(code) = short {
        return Ok(code);
    }
    for prefix in ["KEY", "DIGIT", "NUMPAD", "NUM"] {
        if let Some(rest) = upper.strip_prefix(prefix)
            && rest.len() == 1
        {
            let canonical = match prefix {
                "KEY" => "Key",
                "DIGIT" => "Digit",
                _ => "Numpad",
            };
            return by_name(&format!("{canonical}{rest}"));
        }
    }
    if let Some(n) = upper.strip_prefix('F')
        && n.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n))
    {
        return by_name(&format!("F{n}"));
    }
    NAMED_KEYS
        .iter()
        .copied()
        .find(|code| code.to_string().eq_ignore_ascii_case(token))
        .ok_or_else(unsupported)
}

#[cfg(test)]
mod tests {
    use super::{Accelerator, AcceleratorParseError, BadIcon, CMD_OR_CTRL, Code, Icon, Modifiers};

    /// Strings both parsers see: every form the docs name, short names, case changes and
    /// malformed input.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    const STRINGS: &[&str] = &[
        "q",
        "Q",
        "KeyQ",
        "keyq",
        "1",
        "Digit1",
        "`",
        "\\",
        "[",
        "]",
        ",",
        "=",
        "-",
        ".",
        "'",
        ";",
        "/",
        "Backquote",
        "Space",
        "space",
        "Enter",
        "Tab",
        "Delete",
        "End",
        "Home",
        "Insert",
        "PageUp",
        "PageDown",
        "PrintScreen",
        "ScrollLock",
        "CapsLock",
        "Backspace",
        "Up",
        "Down",
        "Left",
        "Right",
        "ArrowUp",
        "Esc",
        "Escape",
        "NumLock",
        "Num1",
        "Numpad1",
        "NumAdd",
        "NumpadPlus",
        "NumPlus",
        "NumpadAdd",
        "NumDecimal",
        "NumDivide",
        "NumEnter",
        "NumEqual",
        "NumMultiply",
        "NumSubtract",
        "VolumeUp",
        "AudioVolumeMute",
        "F1",
        "F12",
        "F24",
        "F25",
        "shift+alt+KeyQ",
        "Shift + Alt + K",
        "CmdOrCtrl+Shift+S",
        "cmd+o",
        "Command+O",
        "Super+O",
        "Option+Q",
        "Control+Q",
        "Ctrl+Q",
        "CommandOrControl+Z",
        "CmdOrControl+Z",
        "CommandOrCtrl+Z",
        "shift+KeyQ+alt",
        "Ctrl+C+A",
        "Ctrl++",
        "Ctrl+",
        "Shift",
        "Hyper+Q",
        "Ctrl+Hyper",
        "",
        "Ü",
        "IntlBackslash",
    ];

    #[test]
    fn parses_accelerators_as_documented() {
        let parse = |s: &str| s.parse::<Accelerator>();
        assert_eq!(parse("q"), Ok(Accelerator::new(None, Code::KeyQ)));
        assert_eq!(
            parse("shift+alt+KeyQ"),
            Ok(Accelerator::new(
                Some(Modifiers::SHIFT | Modifiers::ALT),
                Code::KeyQ
            ))
        );
        assert_eq!(
            parse("CmdOrCtrl+Shift+S"),
            Ok(Accelerator::new(
                Some(CMD_OR_CTRL | Modifiers::SHIFT),
                Code::KeyS
            ))
        );
        assert_eq!(
            parse("cmd+Up"),
            Ok(Accelerator::new(Some(Modifiers::META), Code::ArrowUp))
        );
        assert_eq!(parse("Num1"), Ok(Accelerator::new(None, Code::Numpad1)));
        assert_eq!(parse("F24"), Ok(Accelerator::new(None, Code::F24)));
        assert!(matches!(
            parse("shift+KeyQ+alt"),
            Err(AcceleratorParseError::InvalidFormat(_))
        ));
        assert!(matches!(
            parse("Ctrl++"),
            Err(AcceleratorParseError::EmptyToken(_))
        ));
        assert!(matches!(
            parse("Ctrl+Hyper"),
            Err(AcceleratorParseError::UnsupportedKey(_))
        ));
        assert!(matches!(
            parse("F25"),
            Err(AcceleratorParseError::UnsupportedKey(_))
        ));
    }

    #[test]
    #[allow(deprecated)]
    fn an_accelerator_given_super_keeps_it_as_meta() {
        assert_eq!(
            Accelerator::new(Some(Modifiers::SUPER), Code::KeyO).modifiers(),
            Modifiers::META
        );
        assert_eq!(
            Accelerator::new(Some(Modifiers::SUPER | Modifiers::SHIFT), Code::KeyO).modifiers(),
            Modifiers::META | Modifiers::SHIFT
        );
    }

    /// muda's parser, whose strings floem's must take, as the reference.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    #[test]
    fn parses_every_string_as_muda_does() {
        for s in STRINGS {
            let ours = s.parse::<Accelerator>().map(|a| {
                let mut mods = Vec::new();
                for (flag, name) in [
                    (Modifiers::SHIFT, "shift"),
                    (Modifiers::CONTROL, "control"),
                    (Modifiers::ALT, "alt"),
                    (Modifiers::META, "meta"),
                ] {
                    if a.modifiers().contains(flag) {
                        mods.push(name);
                    }
                }
                (mods, a.key().to_string())
            });
            let theirs = s.parse::<muda::accelerator::Accelerator>().map(|a| {
                use muda::accelerator::Modifiers as M;
                let mut mods = Vec::new();
                for (flag, name) in [
                    (M::SHIFT, "shift"),
                    (M::CONTROL, "control"),
                    (M::ALT, "alt"),
                    (M::SUPER, "meta"),
                ] {
                    if a.modifiers().contains(flag) {
                        mods.push(name);
                    }
                }
                (mods, a.key().to_string())
            });
            match (&ours, &theirs) {
                (Ok(ours), Ok(theirs)) => assert_eq!(ours, theirs, "{s:?}"),
                (Err(ours), Err(theirs)) => assert_eq!(
                    std::mem::discriminant(ours),
                    std::mem::discriminant(&match theirs {
                        muda::accelerator::AcceleratorParseError::UnsupportedKey(k) => {
                            AcceleratorParseError::UnsupportedKey(k.clone())
                        }
                        muda::accelerator::AcceleratorParseError::EmptyToken(k) => {
                            AcceleratorParseError::EmptyToken(k.clone())
                        }
                        muda::accelerator::AcceleratorParseError::InvalidFormat(k) => {
                            AcceleratorParseError::InvalidFormat(k.clone())
                        }
                    }),
                    "{s:?}: {ours:?} vs {theirs:?}"
                ),
                _ => panic!("{s:?}: floem {ours:?}, muda {theirs:?}"),
            }
        }
    }

    #[test]
    fn an_icon_from_rgba_checks_its_size() {
        assert!(matches!(
            Icon::from_rgba(vec![0; 5], 1, 1),
            Err(BadIcon::ByteCountNotDivisibleBy4 { byte_count: 5 })
        ));
        assert!(matches!(
            Icon::from_rgba(vec![0; 8], 1, 1),
            Err(BadIcon::DimensionsVsPixelCount {
                width: 1,
                height: 1,
                width_x_height: 1,
                pixel_count: 2
            })
        ));
        assert!(Icon::from_rgba(vec![0; 8], 2, 1).is_ok());
    }
}
