pub(crate) mod activation_click;
pub(crate) mod app_window;
pub(crate) mod bounds;
pub(crate) mod clock;
pub(crate) mod current;
pub(crate) mod file_drag;
pub(crate) mod frame_clock;
pub(crate) mod gesture;
pub(crate) mod handle;
pub(crate) mod id;
pub mod mock;
pub(crate) mod refresh;
pub(crate) mod state;
pub(crate) mod sticky;
pub(crate) mod tracking;

pub use app_window::Window;
pub use id::Urgency;
#[allow(deprecated)]
#[doc(hidden)]
pub use id::WindowIdExt;
#[doc(hidden)]
pub use mock::MockWindow;
pub use state::WindowState;

use crate::text::FontEmbolden;
use peniko::Color;
use peniko::kurbo::{Point, Size};
pub use winit::icon::{Icon, RgbaIcon};
pub use winit::monitor::Fullscreen;
pub use winit::window::ResizeDirection;
pub use winit::window::Theme;
pub use winit::window::WindowButtons;
pub use winit::window::WindowId;
pub use winit::window::WindowLevel;

use crate::AnyView;
use crate::view::IntoView;

pub(crate) struct WindowCreation {
    pub(crate) view_fn: Box<dyn FnOnce(WindowId) -> AnyView>,
    pub(crate) config: Option<WindowConfig>,
}

impl WindowCreation {
    pub(crate) fn new<V: IntoView + 'static>(
        view: impl FnOnce(Window) -> V + 'static,
        config: Option<WindowConfig>,
    ) -> Self {
        Self {
            view_fn: Box::new(move |id| view(Window::from(id)).into_any()),
            config,
        }
    }
}

/// Configures various attributes (e.g. size, position, transparency, etc.) of a window.
pub struct WindowConfig {
    pub(crate) size: Option<Size>,
    pub(crate) min_size: Option<Size>,
    pub(crate) max_size: Option<Size>,
    pub(crate) position: Option<Point>,
    pub(crate) show_titlebar: bool,
    pub(crate) transparent: bool,
    pub(crate) fullscreen: Option<Fullscreen>,
    pub(crate) window_icon: Option<Icon>,
    pub(crate) title: String,
    pub(crate) enabled_buttons: WindowButtons,
    pub(crate) resizable: bool,
    pub(crate) undecorated: bool,
    pub(crate) undecorated_shadow: bool,
    pub(crate) window_level: WindowLevel,
    /// Applies chosen theme or os theme, when `None` is provided.
    pub(crate) theme_override: Option<Theme>,
    pub(crate) apply_default_theme: bool,
    pub(crate) font_embolden: crate::text::FontEmbolden,
    #[allow(dead_code)]
    pub(crate) mac_os_config: Option<MacOsWindowConfig>,
    pub(crate) windows_config: Option<WindowsWindowConfig>,
    pub(crate) web_config: Option<WebWindowConfig>,
    pub(crate) app_id: Option<String>,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            size: None,
            min_size: None,
            max_size: None,
            position: None,
            show_titlebar: true,
            transparent: false,
            fullscreen: None,
            window_icon: None,
            title: std::env::current_exe()
                .ok()
                .and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()))
                .unwrap_or("Floem Window".to_string()),
            enabled_buttons: WindowButtons::all(),
            resizable: true,
            undecorated: false,
            undecorated_shadow: false,
            window_level: WindowLevel::Normal,
            theme_override: None,
            apply_default_theme: true,
            font_embolden: FontEmbolden::Platform,
            mac_os_config: None,
            windows_config: None,
            web_config: None,
            app_id: None,
        }
    }
}

impl WindowConfig {
    /// Requests the window to be of specific dimensions.
    ///
    /// If this is not set, some platform-specific dimensions will be used.
    #[inline]
    pub fn size(mut self, size: impl Into<Size>) -> Self {
        self.size = Some(size.into());
        self
    }

    /// Requests the window to be of specific min dimensions.
    #[inline]
    pub fn min_size(mut self, size: impl Into<Size>) -> Self {
        self.min_size = Some(size.into());
        self
    }

    /// Requests the window to be of specific max dimensions.
    #[inline]
    pub fn max_size(mut self, size: impl Into<Size>) -> Self {
        self.max_size = Some(size.into());
        self
    }

    /// Sets a desired initial position for the window.
    ///
    /// If this is not set, some platform-specific position will be chosen.
    #[inline]
    pub fn position(mut self, position: Point) -> Self {
        self.position = Some(position);
        self
    }

    /// Sets whether the window should have a title bar.
    ///
    /// The default is `true`.
    #[inline]
    pub fn show_titlebar(mut self, show_titlebar: bool) -> Self {
        self.show_titlebar = show_titlebar;
        self
    }

    /// Sets whether the window should have a border, a title bar, etc.
    ///
    /// The default is `false`.
    #[inline]
    pub fn undecorated(mut self, undecorated: bool) -> Self {
        self.undecorated = undecorated;
        self
    }

    /// Sets whether the window should have background drop shadow when undecorated.
    ///
    /// The default is `false`.
    #[inline]
    pub fn undecorated_shadow(mut self, undecorated_shadow: bool) -> Self {
        self.undecorated_shadow = undecorated_shadow;
        self
    }

    /// Sets whether the background of the window should be transparent: what no view paints shows
    /// what is behind the window.
    ///
    /// It depends on the system and the renderer. vger and vello can do it on macOS, and elsewhere
    /// where the graphics driver offers a surface with premultiplied alpha. With skia and with the
    /// CPU renderer the window on macOS is opaque, white or black where nothing is painted.
    ///
    /// The default is `false`.
    #[inline]
    pub fn transparent(mut self, transparent: bool) -> Self {
        self.transparent = transparent;
        self
    }

    /// The old name of [`transparent`](Self::transparent).
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `transparent`")]
    pub fn with_transparent(self, transparent: bool) -> Self {
        self.transparent(transparent)
    }

    /// Sets whether the window should be put into fullscreen upon creation.
    ///
    /// The default is `None`.
    #[inline]
    pub fn fullscreen(mut self, fullscreen: Fullscreen) -> Self {
        self.fullscreen = Some(fullscreen);
        self
    }

    /// Sets the window icon, which on Windows the taskbar shows too.
    ///
    /// On Wayland a window has no icon of its own: the desktop finds one by
    /// [`app_id`](Self::app_id).
    ///
    /// The default is `None`.
    #[inline]
    pub fn window_icon(mut self, window_icon: Icon) -> Self {
        self.window_icon = Some(window_icon);
        self
    }

    /// Names the app this window belongs to for the desktop, in place of
    /// [`AppConfig::app_id`](crate::AppConfig::app_id), which says what the name does.
    #[inline]
    pub fn app_id(mut self, app_id: impl Into<String>) -> Self {
        self.app_id = Some(app_id.into());
        self
    }

    /// Sets the initial title of the window in the title bar.
    ///
    /// The default is `"Floem window"`.
    #[inline]
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Sets the enabled window buttons.
    ///
    /// The default is `WindowButtons::all()`.
    #[inline]
    pub fn enabled_buttons(mut self, enabled_buttons: WindowButtons) -> Self {
        self.enabled_buttons = enabled_buttons;
        self
    }

    /// Sets whether the window is resizable or not.
    ///
    /// The default is `true`.
    #[inline]
    pub fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Sets the window level.
    ///
    /// This is just a hint to the OS, and the system could ignore it.
    ///
    /// The default is `WindowLevel::Normal`.
    #[inline]
    pub fn window_level(mut self, window_level: WindowLevel) -> Self {
        self.window_level = window_level;
        self
    }

    /// Sets the theme the window opens in and keeps, whatever the platform's theme is.
    ///
    /// If not provided, the window opens in the theme of
    /// [`AppConfig::global_theme`](crate::AppConfig::global_theme). Without that either,
    /// it opens in the platform's theme and follows it, or is light if the platform reports none.
    #[inline]
    pub fn theme_override(mut self, theme_override: Theme) -> Self {
        self.theme_override = Some(theme_override);
        self
    }

    /// Sets whether the window's views have the look of floem's default theme.
    ///
    /// The default is `true`. With `false` no colour, font size, line height, size, padding,
    /// border, focus ring, cursor or other look of the theme reaches a view, by a class or by
    /// inheritance, whichever theme the window shows. The window's background is white, or none
    /// [`transparent`](Self::transparent).
    ///
    /// What stays is behaviour: which views take focus and are in the Tab order, the keys that
    /// work a widget, and selecting and copying a label's text.
    /// [`with_theme`](crate::theme::StyleThemeExt::with_theme) still gives the light or dark
    /// [`DesignSystem`](crate::theme::DesignSystem) of the theme the window shows, and
    /// [`dark_mode`](crate::style::Style::dark_mode) styles apply in the dark one.
    ///
    /// The app then sizes the widgets that get their size from the theme: a toggle button and a
    /// radio button have no height of their own, and a checkbox and a dropdown's arrow fill the
    /// space they are given.
    #[inline]
    pub fn apply_default_theme(mut self, apply: bool) -> Self {
        self.apply_default_theme = apply;
        self
    }

    /// Sets how much thicker than its font the window draws text: a number is the amount on each
    /// side of a stroke in logical pixels, for all text, and 0.0 is none.
    ///
    /// The default is [`FontEmbolden::Platform`]: on macOS text is as thick as the system draws
    /// its own, which goes by its size and color, and elsewhere as the font has it. Set
    /// `AppleFontSmoothing` to 0 in the settings of macOS, and this default thickens nothing.
    ///
    /// Vello draws text as the font has it. Skia takes no amount: on macOS any but 0.0 is the
    /// system's own.
    ///
    /// ```
    /// # use floem::window::WindowConfig;
    /// WindowConfig::default().font_embolden(0.0);
    /// ```
    #[inline]
    pub fn font_embolden(mut self, font_embolden: impl Into<FontEmbolden>) -> Self {
        self.font_embolden = font_embolden.into();
        self
    }

    /// Sets what only macOS has. `f` is called on macOS alone.
    #[allow(unused_variables, unused_mut)] // build will complain on non-macOS's otherwise
    pub fn mac_os_config(mut self, f: impl FnOnce(MacOsWindowConfig) -> MacOsWindowConfig) -> Self {
        #[cfg(target_os = "macos")]
        {
            self.mac_os_config = Some(f(self.mac_os_config.unwrap_or_default()));
        }
        self
    }

    /// The old name of [`mac_os_config`](Self::mac_os_config).
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `mac_os_config`")]
    pub fn with_mac_os_config(self, f: impl FnMut(MacOsWindowConfig) -> MacOsWindowConfig) -> Self {
        self.mac_os_config(f)
    }

    /// Sets what only Windows has. `f` is called on Windows alone.
    #[allow(unused_variables, unused_mut)] // build will complain on non-Windows platforms otherwise
    pub fn windows_config(
        mut self,
        f: impl FnOnce(WindowsWindowConfig) -> WindowsWindowConfig,
    ) -> Self {
        #[cfg(target_os = "windows")]
        {
            self.windows_config = Some(f(self.windows_config.unwrap_or_default()));
        }
        self
    }

    /// Sets what only the web has. `f` is called on the web alone.
    #[allow(unused_variables, unused_mut)] // build will complain on non-web platforms otherwise
    pub fn web_config(mut self, f: impl FnOnce(WebWindowConfig) -> WebWindowConfig) -> Self {
        #[cfg(target_arch = "wasm32")]
        {
            self.web_config = Some(f(self.web_config.unwrap_or_default()));
        }
        self
    }

    /// The old name of [`web_config`](Self::web_config).
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `web_config`")]
    pub fn with_web_config(self, f: impl FnOnce(WebWindowConfig) -> WebWindowConfig) -> Self {
        self.web_config(f)
    }
}

/// Mac-OS specific window configuration properties, set with [`WindowConfig::mac_os_config`]
///
/// See [the winit docs](https://docs.rs/winit/latest/winit/platform/macos/trait.WindowExtMacOS.html) for further
/// information.
#[derive(Default, Debug, Clone)]
pub struct MacOsWindowConfig {
    pub(crate) movable_by_window_background: Option<bool>,
    pub(crate) titlebar_transparent: Option<bool>,
    pub(crate) titlebar_hidden: Option<bool>,
    pub(crate) title_hidden: Option<bool>,
    pub(crate) titlebar_buttons_hidden: Option<bool>,
    pub(crate) full_size_content_view: Option<bool>,
    pub(crate) unified_titlebar: Option<bool>,
    pub(crate) movable: Option<bool>,
    pub(crate) traffic_lights_offset: Option<(f64, f64)>,
    pub(crate) accepts_first_mouse: Option<bool>,
    pub(crate) tabbing_identifier: Option<String>,
    pub(crate) option_as_alt: Option<MacOsOptionAsAlt>,
    pub(crate) has_shadow: Option<bool>,
    pub(crate) disallow_high_dpi: Option<bool>,
    pub(crate) panel: Option<bool>,
}

/// The old name of [`MacOsWindowConfig`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `MacOsWindowConfig`")]
pub type MacOSWindowConfig = MacOsWindowConfig;

impl MacOsWindowConfig {
    /// Allow the window to be
    /// [moved by dragging its background](https://developer.apple.com/documentation/appkit/nswindow/1419072-movablebywindowbackground).
    pub fn movable_by_window_background(mut self, val: bool) -> Self {
        self.movable_by_window_background = Some(val);
        self
    }

    /// Make the titlebar's transparency (does nothing on some versions of macOS).
    pub fn transparent_title_bar(mut self, val: bool) -> Self {
        self.titlebar_transparent = Some(val);
        self
    }

    /// Hides the title bar.
    pub fn hide_titlebar(mut self, val: bool) -> Self {
        self.titlebar_hidden = Some(val);
        self
    }

    /// Hides the title.
    pub fn hide_title(mut self, val: bool) -> Self {
        self.title_hidden = Some(val);
        self
    }

    /// Hides the title bar buttons.
    pub fn hide_titlebar_buttons(mut self, val: bool) -> Self {
        self.titlebar_buttons_hidden = Some(val);
        self
    }

    /// Make the window content [use the full size of the window, including the title bar area](https://developer.apple.com/documentation/appkit/nswindow/stylemask/1644646-fullsizecontentview).
    pub fn full_size_content_view(mut self, val: bool) -> Self {
        self.full_size_content_view = Some(val);
        self
    }

    /// unify the titlebar
    pub fn unified_titlebar(mut self, val: bool) -> Self {
        self.unified_titlebar = Some(val);
        self
    }

    /// Whether the user can move the window by its title bar, or by its background if
    /// [`movable_by_window_background`](Self::movable_by_window_background) is set. The default is
    /// `true`, or `false` for a window with
    /// [`show_titlebar(false)`](WindowConfig::show_titlebar).
    pub fn movable(mut self, val: bool) -> Self {
        self.movable = Some(val);
        self
    }

    /// Specify the position of the close / minimize / full screen buttons
    /// on macOS
    pub fn traffic_lights_offset(mut self, x_y_offset: (f64, f64)) -> Self {
        self.traffic_lights_offset = Some(x_y_offset);
        self
    }

    /// Specify that this window should be sent an event for the initial
    /// click in it when it was previously inactive, rather than treating
    /// that click is only activating the window and not forwarding it to
    /// application code.
    pub fn accept_first_mouse(mut self, val: bool) -> Self {
        self.accepts_first_mouse = Some(val);
        self
    }

    /// Give this window an identifier when tabbing between windows.
    pub fn tabbing_identifier(mut self, val: impl Into<String>) -> Self {
        self.tabbing_identifier = Some(val.into());
        self
    }

    /// Specify how the window will treat `Option` keys on the Mac keyboard -
    /// as a compose key for additional characters, or as a modifier key.
    pub fn interpret_option_as_alt(mut self, val: MacOsOptionAsAlt) -> Self {
        self.option_as_alt = Some(val);
        self
    }

    /// Set whether the window should have a shadow.
    pub fn enable_shadow(mut self, val: bool) -> Self {
        self.has_shadow = Some(val);
        self
    }

    /// Set whether the window's coordinate space and painting should
    /// be scaled for the display or pixel-accurate.
    pub fn disallow_high_dpi(mut self, val: bool) -> Self {
        self.disallow_high_dpi = Some(val);
        self
    }

    /// Makes the window an [`NSPanel`](https://developer.apple.com/documentation/appkit/nspanel)
    /// that can take the keyboard without making the app the active one.
    pub fn panel(mut self, val: bool) -> Self {
        self.panel = Some(val);
        self
    }
}

/// macOS specific configuration for how the Option key is treated
///
/// macOS allows altering the way Option and Alt keys so Alt is treated
/// as a modifier key rather than in character compose key.  This is a proxy
/// for winit's [OptionAsAlt](https://docs.rs/winit/latest/winit/platform/macos/enum.OptionAsAlt.html).
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacOsOptionAsAlt {
    OnlyLeft,
    OnlyRight,
    Both,
    #[default]
    None,
}

#[cfg(target_os = "macos")]
impl From<MacOsOptionAsAlt> for winit::platform::macos::OptionAsAlt {
    fn from(opts: MacOsOptionAsAlt) -> winit::platform::macos::OptionAsAlt {
        match opts {
            MacOsOptionAsAlt::OnlyLeft => winit::platform::macos::OptionAsAlt::OnlyLeft,
            MacOsOptionAsAlt::OnlyRight => winit::platform::macos::OptionAsAlt::OnlyRight,
            MacOsOptionAsAlt::Both => winit::platform::macos::OptionAsAlt::Both,
            MacOsOptionAsAlt::None => winit::platform::macos::OptionAsAlt::None,
        }
    }
}

/// Windows specific window configuration properties, set with [`WindowConfig::windows_config`].
#[derive(Debug, Clone)]
pub struct WindowsWindowConfig {
    // pub(crate) top_resize_border: bool,
    pub(crate) corner_preference: WindowsCornerPreference,
    pub(crate) skip_taskbar: bool,
    // /// Shows or hides the background drop shadow for undecorated windows.
    // ///
    // /// Enabling the shadow causes a thin 1px line to appear on the top of the window.
    // pub(crate) set_undecorated_shadow: bool,
    pub(crate) system_backdrop: WindowsBackdropType,
    pub(crate) border_color: Option<Color>,
    pub(crate) title_background_color: Option<Color>,
    pub(crate) title_text_color: Option<Color>,
}

impl Default for WindowsWindowConfig {
    fn default() -> Self {
        Self {
            // top_resize_border: true,
            corner_preference: WindowsCornerPreference::Default,
            skip_taskbar: false,
            system_backdrop: WindowsBackdropType::Auto,
            border_color: None,
            title_background_color: None,
            title_text_color: None,
        }
    }
}

impl WindowsWindowConfig {
    // TODO: need to patch winit first
    // /// Turn window top resize border on or off (for windows without a title bar).
    // /// By default this is enabled.
    // pub fn top_resize_border(mut self, top_resize_border: bool) -> Self {
    //     self.top_resize_border = top_resize_border;
    //     self
    // }

    /// Sets the preferred style of the window corners.
    ///
    /// Supported starting with Windows 11 Build 22000.
    pub fn corner_preference(mut self, corner_preference: WindowsCornerPreference) -> Self {
        self.corner_preference = corner_preference;
        self
    }

    /// Whether to leave the window out of the taskbar.
    pub fn skip_taskbar(mut self, skip_taskbar: bool) -> Self {
        self.skip_taskbar = skip_taskbar;
        self
    }

    /// Sets system-drawn backdrop type.
    ///
    /// Requires Windows 11 build 22523+.
    pub fn system_backdrop(mut self, system_backdrop: WindowsBackdropType) -> Self {
        self.system_backdrop = system_backdrop;
        self
    }

    /// Sets the color of the window border.
    ///
    /// Supported starting with Windows 11 Build 22000.
    pub fn border_color(mut self, border_color: Color) -> Self {
        self.border_color = Some(border_color);
        self
    }

    /// Sets the background color of the title bar.
    ///
    /// Supported starting with Windows 11 Build 22000.
    pub fn title_background_color(mut self, title_background_color: Color) -> Self {
        self.title_background_color = Some(title_background_color);
        self
    }

    /// Sets the color of the window title.
    ///
    /// Supported starting with Windows 11 Build 22000.
    pub fn title_text_color(mut self, title_text_color: Color) -> Self {
        self.title_text_color = Some(title_text_color);
        self
    }
}

/// Describes how the corners of a window should look like.
///
/// For a detailed explanation, see [`DWM_WINDOW_CORNER_PREFERENCE docs`].
///
/// [`DWM_WINDOW_CORNER_PREFERENCE docs`]: https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwm_window_corner_preference
#[derive(Debug, Clone)]
pub enum WindowsCornerPreference {
    /// Corresponds to `DWMWCP_DEFAULT`.
    ///
    /// Let the system decide when to round window corners.
    Default,

    /// Corresponds to `DWMWCP_DONOTROUND`.
    ///
    /// Never round window corners.
    DoNotRound,

    /// Corresponds to `DWMWCP_ROUND`.
    ///
    /// Round the corners, if appropriate.
    Round,

    /// Corresponds to `DWMWCP_ROUNDSMALL`.
    ///
    /// Round the corners if appropriate, with a small radius.
    RoundSmall,
}

#[cfg(target_os = "windows")]
impl From<WindowsCornerPreference> for winit::platform::windows::CornerPreference {
    fn from(value: WindowsCornerPreference) -> Self {
        use winit::platform::windows::CornerPreference;
        match value {
            WindowsCornerPreference::Default => CornerPreference::Default,
            WindowsCornerPreference::DoNotRound => CornerPreference::DoNotRound,
            WindowsCornerPreference::Round => CornerPreference::Round,
            WindowsCornerPreference::RoundSmall => CornerPreference::RoundSmall,
        }
    }
}

/// Describes a system-drawn backdrop material of a window.
///
/// For a detailed explanation, see [`DWM_SYSTEMBACKDROP_TYPE docs`].
///
/// [`DWM_SYSTEMBACKDROP_TYPE docs`]: https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwm_systembackdrop_type
#[derive(Debug, Clone)]
pub enum WindowsBackdropType {
    /// Corresponds to `DWMSBT_AUTO`.
    ///
    /// Usually draws a default backdrop effect on the title bar.
    Auto,

    /// Corresponds to `DWMSBT_NONE`.
    None,

    /// Corresponds to `DWMSBT_MAINWINDOW`.
    ///
    /// Draws the Mica backdrop material.
    MainWindow,

    /// Corresponds to `DWMSBT_TRANSIENTWINDOW`.
    ///
    /// Draws the Background Acrylic backdrop material.
    TransientWindow,

    /// Corresponds to `DWMSBT_TABBEDWINDOW`.
    ///
    /// Draws the Alt Mica backdrop material.
    TabbedWindow,
}

#[cfg(target_os = "windows")]
impl From<WindowsBackdropType> for winit::platform::windows::BackdropType {
    fn from(value: WindowsBackdropType) -> Self {
        use winit::platform::windows::BackdropType;
        match value {
            WindowsBackdropType::Auto => BackdropType::Auto,
            WindowsBackdropType::None => BackdropType::None,
            WindowsBackdropType::MainWindow => BackdropType::MainWindow,
            WindowsBackdropType::TransientWindow => BackdropType::TransientWindow,
            WindowsBackdropType::TabbedWindow => BackdropType::TabbedWindow,
        }
    }
}

#[cfg(target_os = "windows")]
pub(super) fn convert_to_win(c: Option<peniko::Color>) -> Option<winit::platform::windows::Color> {
    c.map(|c| {
        let c = c.to_rgba8();
        winit::platform::windows::Color::from_rgb(c.r, c.g, c.b)
    })
}

/// Web specific window (canvas) configuration properties, set with
/// [`WindowConfig::web_config`].
#[derive(Default, Debug, Clone)]
pub struct WebWindowConfig {
    /// The id of the HTML canvas element that floem should render to.
    pub(crate) canvas_id: String,
}

impl WebWindowConfig {
    /// Specify the id of the HTML canvas element that floem should render to.
    pub fn canvas_id(mut self, val: impl Into<String>) -> Self {
        self.canvas_id = val.into();
        self
    }
}

/// Opens a window. The view's function gets winit's id for it.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Window::open`")]
pub fn new_window<V: IntoView + 'static>(
    app_view: impl FnOnce(WindowId) -> V + 'static,
    config: Option<WindowConfig>,
) {
    Window::open(with_id(app_view), config);
}

/// `view`, given the id of the window it is for.
pub(crate) fn with_id<V>(view: impl FnOnce(WindowId) -> V) -> impl FnOnce(Window) -> V {
    move |window| view(window.id().expect("a window being built has its id"))
}

/// Closes the window.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Window::close`")]
pub fn close_window(window_id: WindowId) {
    Window::from(window_id).close();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(deprecated)]
    fn an_old_setting_sets_what_the_new_one_does() {
        fn web(web: WebWindowConfig) -> WebWindowConfig {
            web.canvas_id("canvas")
        }
        fn mac(mac: MacOSWindowConfig) -> MacOsWindowConfig {
            mac.panel(true)
        }
        let config = WindowConfig::default;
        let shown = |c: WindowConfig| {
            let own = (c.mac_os_config, c.web_config);
            format!("{} {own:?}", c.transparent)
        };
        assert_ne!(shown(config().transparent(true)), shown(config()));
        for (old, new) in [
            (config().with_transparent(true), config().transparent(true)),
            (
                config().with_mac_os_config(mac),
                config().mac_os_config(mac),
            ),
            (config().with_web_config(web), config().web_config(web)),
        ] {
            assert_eq!(shown(old), shown(new));
        }
    }
}
