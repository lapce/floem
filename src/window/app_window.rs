use std::hash::{Hash, Hasher};
use std::sync::Arc;

use peniko::kurbo::{Point, Rect, Size, Vec2};
use winit::window::{ResizeDirection, Theme, WindowId};

use super::bounds::WindowBounds;
use super::current::{current_root, is_open};
use super::id::WindowUpdate;
use super::tracking::{self, root_view_id, window_id_for_root, with_window_of_root};
use super::{Urgency, WindowConfig, WindowCreation};
use crate::app::{AppUpdateEvent, Application, add_app_update_event};
use crate::layout::screen_layout_for_window;
use crate::message::{UpdateMessage, tell_window};
#[cfg(not(target_arch = "wasm32"))]
use crate::platform::menu::Menu;
use crate::view::IntoView;
use crate::{ScreenLayout, ViewId};

/// A handle to one of the app's windows, small enough to copy, keep and use as a key.
///
/// ```
/// use floem::prelude::*;
/// # use floem::window::WindowConfig;
///
/// fn note() -> impl IntoView {
///     Button::new()
///         .children("Close")
///         .action(|| Window::current().close())
/// }
///
/// fn open_note() {
///     Window::open(|_| note(), WindowConfig::default().title("Note"));
/// }
/// ```
///
/// A handle names one window for good. Once that window has closed the handle does nothing and is
/// equal to no other window's, also when the platform gives a later window the same
/// [`WindowId`].
///
/// What a window is told is done at its next update, in the order it was told. So what it is
/// asked in the same handler does not show it yet.
///
/// A handle whose window has closed, or that names none, ignores what it is told. Asked, it
/// answers `None`, `false`, or 1.0 for a scale.
///
/// Bounds and positions are in logical pixels, from the top left of the primary monitor. A window
/// has an outer area, with its title bar and borders, and an inner one, without them. Wayland and
/// Android do not say where a window is and do not let an app move it. On the web a window is its
/// canvas, and the page's viewport stands for the screen.
#[derive(Clone, Copy)]
pub struct Window {
    /// The window's root view, whose id no other view ever has. The null id for no window.
    root: ViewId,
    id: Option<WindowId>,
}

impl Window {
    /// Opens a window that shows the view `view` makes, a moment from now. The view's function is
    /// given the window.
    ///
    /// `config` takes a [`WindowConfig`], or `None` for the default one.
    ///
    /// Without an [`Application`] nothing opens.
    pub fn open<V: IntoView + 'static>(
        view: impl FnOnce(Window) -> V + 'static,
        config: impl Into<Option<WindowConfig>>,
    ) {
        add_app_update_event(AppUpdateEvent::NewWindow {
            window_creation: WindowCreation::new(view, config.into()),
        });
    }

    /// The window the calling code belongs to, or a handle to no window if it belongs to none.
    ///
    /// - In an event handler, a view's function, a timer or an ext action it is the window that
    ///   belongs to.
    /// - In an effect, a memo or an updater it is the window it was made in. One made outside any
    ///   window has the window whose code wrote the signal, or the last window floem handled if no
    ///   window's code did.
    /// - In a handler of an [`Emitter`](floem_reactive::Emitter) it is the window it was
    ///   registered in, or that of the code that emits.
    /// - In the listener of [`Application::on_event`], and in what a window left to run once it
    ///   has closed, it is none.
    pub fn current() -> Self {
        current_root().map_or(Self::none(), Self::of_root)
    }

    fn none() -> Self {
        Self {
            root: ViewId::default(),
            id: None,
        }
    }

    /// The window with the root view `root`.
    pub(crate) fn of_root(root: ViewId) -> Self {
        Self {
            root,
            id: window_id_for_root(root),
        }
    }

    /// The window's [`WindowId`], also once it has closed. `None` if this names no window.
    pub fn id(&self) -> Option<WindowId> {
        self.id.or_else(|| window_id_for_root(self.root))
    }

    /// The root of the window's views.
    pub fn root_view(&self) -> Option<ViewId> {
        is_open(self.root).then_some(self.root)
    }

    fn tell(&self, msg: UpdateMessage) {
        if is_open(self.root) {
            tell_window(self.root, msg);
        }
    }

    fn update(&self, update: WindowUpdate) {
        self.tell(UpdateMessage::Window(update));
    }

    fn ask<T>(&self, f: impl FnOnce(&Arc<dyn winit::window::Window>) -> T) -> Option<T> {
        with_window_of_root(self.root, f)
    }

    /// Closes the window, whatever its views say to it. [`request_close`](Self::request_close)
    /// lets them keep it open.
    pub fn close(&self) {
        if !is_open(self.root) {
            return;
        }
        let window_id = self.id();
        let app_asked = window_id.is_some();
        self.tell(UpdateMessage::Close { app_asked });
        if let Some(window_id) = window_id {
            add_app_update_event(AppUpdateEvent::CloseWindow { window_id });
        }
    }

    /// Asks the window to close, as its close button does: its views get a
    /// [`WindowCloseRequested`](crate::event::listener::WindowCloseRequested) event first, and one
    /// that calls `cx.prevent_default()` keeps it open.
    pub fn request_close(&self) {
        if is_open(self.root) {
            self.tell(UpdateMessage::RequestClose);
            Application::request_update();
        }
    }

    /// Brings the window to the front and gives it the keyboard.
    ///
    /// Does nothing in an application configured with
    /// [`AppConfig::activate(false)`](crate::AppConfig::activate).
    pub fn focus(&self) {
        self.tell(UpdateMessage::FocusWindow);
    }

    /// Moves the window with the pointer, while a button pressed in it is held.
    pub fn drag(&self) {
        self.tell(UpdateMessage::DragWindow);
    }

    /// Resizes the window with the pointer, while a button pressed in it is held.
    pub fn drag_resize(&self, direction: ResizeDirection) {
        self.tell(UpdateMessage::DragResizeWindow(direction));
    }

    /// Moves the window by `delta` logical pixels from where it is.
    pub fn move_by(&self, delta: Vec2) {
        self.update(WindowUpdate::MoveBy(delta));
    }

    /// Opens the inspector on the window.
    pub fn open_inspector(&self) {
        self.tell(UpdateMessage::Inspect);
    }

    /// Sets the title in the window's title bar.
    pub fn set_title(&self, title: impl Into<String>) {
        self.tell(UpdateMessage::SetWindowTitle {
            title: title.into(),
        });
    }

    /// Sets the window's menu, on Windows and macOS. Linux has none.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_menu(&self, menu: Menu) {
        self.tell(UpdateMessage::WindowMenu { menu });
    }

    /// Maximizes the window, or puts it back as it was before.
    pub fn set_maximized(&self, maximized: bool) {
        self.update(WindowUpdate::Maximize(maximized));
    }

    /// Maximizes the window if it is not maximized, and puts it back if it is.
    pub fn toggle_maximized(&self) {
        self.tell(UpdateMessage::ToggleWindowMaximized);
    }

    /// Whether the window is maximized.
    pub fn is_maximized(&self) -> bool {
        self.ask(|window| window.is_maximized()).unwrap_or(false)
    }

    /// Minimizes the window, or shows it again.
    pub fn set_minimized(&self, minimized: bool) {
        self.update(WindowUpdate::Minimize(minimized));
    }

    /// Whether the window is minimized. `false` where the platform does not say.
    pub fn is_minimized(&self) -> bool {
        self.ask(|window| window.is_minimized().unwrap_or(false))
            .unwrap_or(false)
    }

    /// The theme floem shows the window in.
    pub fn theme(&self) -> Option<Theme> {
        tracking::shown_theme(&self.root)
    }

    /// Shows the window in `theme`, or with `None` in the platform's.
    pub fn set_theme(&self, theme: Option<Theme>) {
        self.tell(UpdateMessage::SetTheme(theme));
    }

    /// Shows the window in the theme it does not show now.
    pub fn toggle_theme(&self) {
        self.set_theme(Some(self.other_theme()));
    }

    /// The theme the window does not show, or light with no window.
    pub(crate) fn other_theme(&self) -> Theme {
        match self.theme() {
            Some(Theme::Light) => Theme::Dark,
            Some(Theme::Dark) | None => Theme::Light,
        }
    }

    /// The scale the app draws the window's content at, on top of the platform's
    /// [`scale_factor`](Self::scale_factor). It is 1.0 until [`set_scale`](Self::set_scale).
    pub fn scale(&self) -> f64 {
        tracking::app_scale(self.root).unwrap_or(1.0)
    }

    /// Draws the window's content larger or smaller: at 2.0 everything has twice its size, and the
    /// views get half as many logical pixels.
    pub fn set_scale(&self, scale: f64) {
        self.tell(UpdateMessage::WindowScale(scale));
    }

    /// How many physical pixels the platform gives a logical one in this window.
    /// [`scale`](Self::scale) is the app's own.
    pub fn scale_factor(&self) -> f64 {
        self.ask(|window| window.scale_factor()).unwrap_or(1.0)
    }

    fn bounds(&self) -> Option<WindowBounds> {
        self.ask(|window| {
            WindowBounds::on_screen(&**window)
                .map(|bounds| bounds.to_logical(window.scale_factor()))
        })
        .flatten()
    }

    /// Where the window is on the screen, with its title bar and borders.
    pub fn outer_bounds(&self) -> Option<Rect> {
        self.bounds().map(|bounds| bounds.frame)
    }

    /// Where the window's content is on the screen, without the title bar and borders.
    pub fn inner_bounds(&self) -> Option<Rect> {
        self.bounds().map(|bounds| bounds.content)
    }

    /// The top left of the window on the screen, with its title bar and borders.
    pub fn outer_position(&self) -> Option<Point> {
        self.outer_bounds().map(|bounds| bounds.origin())
    }

    /// The top left of the window's content on the screen, without the title bar and borders.
    pub fn inner_position(&self) -> Option<Point> {
        self.inner_bounds().map(|bounds| bounds.origin())
    }

    /// Moves and resizes the window so that it has these bounds on the screen with its title bar
    /// and borders.
    pub fn set_outer_bounds(&self, bounds: Rect) {
        self.update(WindowUpdate::OuterBounds(bounds));
    }

    /// Moves and resizes the window so that its content has these bounds on the screen.
    pub fn set_inner_bounds(&self, bounds: Rect) {
        self.update(WindowUpdate::InnerBounds(bounds));
    }

    /// Moves the window so that its top left, with the title bar and borders, is there on the
    /// screen.
    pub fn set_outer_position(&self, position: Point) {
        self.update(WindowUpdate::OuterLocation(position));
    }

    /// Resizes the window so that its content, without the title bar and borders, has this size.
    pub fn set_inner_size(&self, size: impl Into<Size>) {
        self.update(WindowUpdate::InnerSize(size.into()));
    }

    /// Whether the window is shown. `false` where the platform does not say.
    pub fn is_visible(&self) -> bool {
        self.ask(|window| window.is_visible().unwrap_or(false))
            .unwrap_or(false)
    }

    /// Shows or hides the window.
    pub fn set_visible(&self, visible: bool) {
        self.update(WindowUpdate::Visibility(visible));
    }

    /// Whether the window's decorations say its document has unsaved edits. Always `false` but on
    /// macOS.
    pub fn is_document_edited(&self) -> bool {
        #[cfg(target_os = "macos")]
        {
            use winit::platform::macos::WindowExtMacOS;
            self.ask(|window| window.is_document_edited())
                .unwrap_or(false)
        }
        #[cfg(not(target_os = "macos"))]
        false
    }

    /// Has the window's decorations say whether its document has unsaved edits. Only macOS shows
    /// it.
    pub fn set_document_edited(&self, edited: bool) {
        self.update(WindowUpdate::DocumentEdited(edited));
    }

    /// Asks the desktop to draw the user to this window, as with a bouncing icon in macOS's dock.
    ///
    /// X11 goes on until this is called again with [`Urgency::Default`].
    pub fn request_attention(&self, urgency: Urgency) {
        self.update(WindowUpdate::RequestAttention(urgency.into()));
    }

    /// Asks the platform itself to draw the window again, past floem's own scheduling. Returns
    /// whether there was a window to ask.
    ///
    /// It is for a platform that holds a change back until the window draws.
    pub fn force_repaint(&self) -> bool {
        self.ask(|window| window.request_redraw()).is_some()
    }

    /// The bounds of the monitor the window is on.
    pub fn monitor_bounds(&self) -> Option<Rect> {
        tracking::monitor_bounds(&self.open_id()?)
    }

    /// Where the window is on its monitor, and the monitor on the screen.
    pub fn screen_layout(&self) -> Option<ScreenLayout> {
        let id = self.open_id()?;
        self.ask(|window| screen_layout_for_window(id, window))
            .flatten()
    }

    /// The window's id while it is open.
    fn open_id(&self) -> Option<WindowId> {
        window_id_for_root(self.root)
    }

    /// Runs `f` with the platform's own handle to the window, which is good only while `f` runs,
    /// and returns what `f` does. `None` if there is no platform window.
    ///
    /// It is for putting a native child in the window, such as a web view.
    pub fn with_window_handle<T>(
        &self,
        f: impl FnOnce(raw_window_handle::WindowHandle<'_>) -> T,
    ) -> Option<T> {
        use raw_window_handle::HasWindowHandle;
        self.ask(|window| window.window_handle().ok().map(f))
            .flatten()
    }

    /// What tells this handle from another: the root, or for no known window the id asked for.
    fn key(&self) -> (ViewId, Option<WindowId>) {
        let no_window = self.root == ViewId::default();
        (self.root, self.id.filter(|_| no_window))
    }
}

/// The window open now with this id. The handle stays that window's when the id is given to a
/// later one.
impl From<WindowId> for Window {
    fn from(id: WindowId) -> Self {
        Self {
            root: root_view_id(&id).unwrap_or_default(),
            id: Some(id),
        }
    }
}

impl PartialEq for Window {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for Window {}

impl Hash for Window {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key().hash(state);
    }
}

impl std::fmt::Debug for Window {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Window").field(&self.id()).finish()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::rc::Rc;

    use super::*;
    #[allow(deprecated)]
    use crate::action::*;
    use crate::app::APP_UPDATE_EVENTS;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::views::Empty;
    use crate::window::MockWindow;
    use crate::window::current::outside_windows;
    use crate::window::current::tests::{Two, open, with_root};
    use crate::window::handle::WindowHandle;
    #[allow(deprecated)]
    use crate::window::{WindowIdExt, close_window, new_window};

    const PLACE: Rect = Rect::new(30.0, 40.0, 230.0, 190.0);

    type Tell = fn(Window);

    fn menu() -> Menu {
        Menu::new().item("Told", |item| item)
    }

    /// What an app can tell a window, and what then shows in [`state`].
    const TELLS: &[(&str, Tell, &str)] = &[
        ("focus", |w| w.focus(), "focus"),
        ("drag", |w| w.drag(), "\"drag\""),
        (
            "drag_resize",
            |w| w.drag_resize(ResizeDirection::East),
            "drag resize East",
        ),
        ("move_by", |w| w.move_by(Vec2::new(3.0, 4.0)), "at 3 4"),
        ("set_title", |w| w.set_title("Told"), "title Told"),
        ("set_menu", |w| w.set_menu(menu()), "menu 1"),
        ("set_maximized", |w| w.set_maximized(true), "maximized true"),
        (
            "toggle_maximized",
            |w| w.toggle_maximized(),
            "maximized true",
        ),
        ("set_minimized", |w| w.set_minimized(true), "minimized true"),
        (
            "set_theme",
            |w| w.set_theme(Some(Theme::Dark)),
            "shown Dark",
        ),
        ("toggle_theme", |w| w.toggle_theme(), "shown Dark"),
        ("set_scale", |w| w.set_scale(1.5), "scale 1.5"),
        (
            "set_outer_bounds",
            |w| w.set_outer_bounds(PLACE),
            "size 184 112, at 30 40",
        ),
        (
            "set_inner_bounds",
            |w| w.set_inner_bounds(PLACE),
            "size 200 150, at 22 10",
        ),
        (
            "set_outer_position",
            |w| w.set_outer_position(PLACE.origin()),
            "at 30 40",
        ),
        (
            "set_inner_size",
            |w| w.set_inner_size((200.0, 150.0)),
            "size 200 150",
        ),
        ("set_visible", |w| w.set_visible(false), "visible false"),
        (
            "request_attention",
            |w| w.request_attention(Urgency::Critical),
            "attention Some(Critical)",
        ),
    ];

    /// What a window is after what it was told, and what it heard since the last call.
    fn state(handle: &WindowHandle) -> String {
        let mock = handle.window.cast_ref::<MockWindow>().unwrap();
        let state = &handle.window_state;
        let mut said = format!("{:?}", mock.take_told());
        let size = winit::window::Window::surface_size(mock);
        said += &format!(", size {} {}", size.width, size.height);
        for at in mock.take_asked_positions() {
            let at = at.to_logical::<f64>(1.0);
            said += &format!(", at {} {}", at.x, at.y);
        }
        let menu = handle.window_menu.as_ref();
        said += &format!(", menu {}", menu.map_or(0, |menu| menu.items().len()));
        said += &format!(", shown {:?}", state.light_dark_theme.get());
        said + &format!(", scale {}", state.user_scale)
    }

    fn state_of(two: &mut Two, window: WindowId) -> String {
        state(two.app.window_mut(window).unwrap())
    }

    fn add_frame(handle: &WindowHandle) {
        let mock = handle.window.cast_ref::<MockWindow>().unwrap();
        mock.add_frame();
    }

    /// Two windows with frames that have been told nothing.
    fn two() -> Two {
        let mut two = Two::open(|_, _, _| {});
        for window in [two.a, two.b] {
            add_frame(two.app.window_mut(window).unwrap());
            state_of(&mut two, window);
        }
        two
    }

    #[test]
    fn telling_a_window_does_it_to_that_one_alone() {
        for (name, tell, shows) in TELLS {
            let mut two = two();
            let (a, b) = (two.a, two.b);
            let (window, tell) = (Window::from(a), *tell);
            let (before_a, before_b) = (state_of(&mut two, a), state_of(&mut two, b));
            assert!(!before_a.contains(shows), "{name}: {before_a}");
            two.in_window(b, move || tell(window));
            let after = state_of(&mut two, a);
            assert!(after.contains(shows), "{name}: {after}");
            assert_eq!(state_of(&mut two, b), before_b, "{name}: the other window");

            let mock = two.app.window_mut(a).unwrap().window.clone();
            let mock = mock.cast_ref::<MockWindow>().unwrap();
            two.in_window(b, move || {
                window.close();
                tell(window);
            });
            assert_eq!(two.app.windows(), [b], "{name}");
            two.in_window(b, move || tell(window));
            assert_eq!(mock.take_told(), [""; 0], "{name}, once closed");
            assert_eq!(state_of(&mut two, b), before_b, "{name}, once closed");
        }
    }

    #[test]
    fn a_window_told_to_close_or_to_open_its_inspector_leaves_the_other_alone() {
        for close in [Window::close, Window::request_close] {
            let mut two = two();
            let (a, b) = (two.a, two.b);
            let window = Window::from(a);
            two.in_window(b, move || close(&window));
            assert_eq!(two.app.windows(), [b]);
            two.in_window(b, move || {
                close(&window);
                window.open_inspector();
            });
            assert_eq!(two.app.windows(), [b], "once closed");
        }
        let mut two = two();
        let (a, b) = (two.a, two.b);
        two.in_window(b, move || Window::from(a).open_inspector());
        assert_eq!(two.app.windows().len(), 3);
    }

    /// All a window can be asked but its id and root, as one line.
    fn answers(window: Window) -> String {
        format!(
            "{:?}",
            (
                window.is_maximized(),
                window.is_minimized(),
                window.is_visible(),
                window.theme(),
                (window.scale(), window.scale_factor()),
                (window.outer_bounds(), window.inner_bounds()),
                (window.outer_position(), window.inner_position()),
                window.with_window_handle(|_| "a handle"),
                (window.monitor_bounds(), window.screen_layout().is_some()),
            )
        )
    }

    const NO_ANSWERS: &str =
        "(false, false, false, None, (1.0, 1.0), (None, None), (None, None), None, (None, false))";

    #[test]
    fn a_window_answers_for_itself_and_once_closed_for_none() {
        let mut one = open(MockWindow::maximized_minimized_and_hidden());
        let two = open({
            let mut mock = MockWindow::with_size(300, 200);
            mock.set_scale_factor(2.0);
            mock
        });
        let [first, second] = [&one, &two].map(|handle| Window::from(handle.window_id()));
        first.set_scale(1.5);
        first.set_theme(Some(Theme::Dark));
        one.process_update_messages();
        add_frame(&one);
        add_frame(&two);
        for (window, handle, asks) in [
            (first, &one, (true, true, false, Theme::Dark, 1.5, 1.0)),
            (second, &two, (false, false, true, Theme::Light, 1.0, 2.0)),
        ] {
            let (maximized, minimized, visible, theme, scale, factor) = asks;
            assert_eq!(window.is_maximized(), maximized);
            assert_eq!(window.is_minimized(), minimized);
            assert_eq!(window.is_visible(), visible);
            assert_eq!(window.theme(), Some(theme));
            assert_eq!((window.scale(), window.scale_factor()), (scale, factor));
            let (frame, content) = match maximized {
                true => ((816.0, 638.0), Rect::new(8.0, 30.0, 808.0, 630.0)),
                false => ((158.0, 119.0), Rect::new(4.0, 15.0, 154.0, 115.0)),
            };
            assert_eq!(window.outer_bounds(), Some(Size::from(frame).to_rect()));
            assert_eq!(window.inner_bounds(), Some(content));
            assert_eq!(window.outer_position(), Some(Point::ZERO));
            assert_eq!(window.inner_position(), Some(content.origin()));
            assert_eq!(window.with_window_handle(|_| 7), Some(7));
            assert_eq!(window.id(), Some(handle.window_id()));
            assert_eq!(window.root_view(), Some(handle.id));
        }
        let redraws = |handle: &WindowHandle| {
            let mock = handle.window.cast_ref::<MockWindow>().unwrap();
            mock.redraws()
        };
        let before = (redraws(&one), redraws(&two));
        assert!(second.force_repaint());
        assert_eq!((redraws(&one), redraws(&two)), (before.0, before.1 + 1));

        let (id, others) = (one.window_id(), answers(second));
        one.destroy();
        assert_eq!(answers(first), NO_ANSWERS);
        assert!(!first.force_repaint());
        assert_eq!((first.id(), first.root_view()), (Some(id), None));
        assert_eq!(answers(second), others);
    }

    #[test]
    fn with_no_window_there_is_nothing_to_tell_or_ask() {
        let mut two = two();
        let (a, b) = (two.a, two.b);
        let before = (state_of(&mut two, a), state_of(&mut two, b));
        outside_windows(|| {
            let none = Window::current();
            assert_eq!((none.id(), none.root_view()), (None, None));
            assert_eq!(answers(none), NO_ANSWERS);
            assert!(!none.force_repaint());
            assert!(!none.is_document_edited());
            for (_, tell, _) in TELLS {
                tell(none);
            }
            none.set_document_edited(true);
            none.open_inspector();
            none.close();
            none.request_close();
        });
        two.settle();
        assert_eq!(two.app.windows(), [a, b]);
        assert_eq!((state_of(&mut two, a), state_of(&mut two, b)), before);
    }

    #[test]
    fn a_handle_is_never_a_later_window_with_the_same_id() {
        let mut first = open(MockWindow::new());
        let id = first.window_id();
        let kept = Window::from(id);
        assert_eq!(kept, Window::of_root(first.id));
        let names = HashMap::from([(kept, "first")]);
        first.destroy();

        let mut second = open(MockWindow::with_id_of(id));
        let later = Window::from(id);
        assert_ne!(kept, later);
        assert_eq!((kept.id(), later.id()), (Some(id), Some(id)));
        assert_eq!(
            (names.get(&kept), names.get(&later)),
            (Some(&"first"), None)
        );
        let before = state(&second);
        for (_, tell, _) in TELLS {
            tell(kept);
        }
        let asked = || APP_UPDATE_EVENTS.with_borrow(Vec::len);
        let before_closing = asked();
        kept.close();
        assert_eq!(asked(), before_closing, "the app is asked to close none");
        kept.request_close();
        assert!(!kept.force_repaint());
        second.process_update_messages();
        assert_eq!(state(&second), before);
        assert_eq!(answers(kept), NO_ANSWERS);
        later.set_title("Told");
        second.process_update_messages();
        assert!(state(&second).contains("title Told"));
    }

    #[test]
    fn the_current_windows_handle_is_the_windows_own() {
        let root = TestRoot::new();
        let early = Window::current();
        assert_eq!(early.id(), None);
        let mut harness = HeadlessHarness::new(root, Empty::new());
        let id = window_id_for_root(harness.root_id()).unwrap();
        assert_eq!((early.id(), early), (Some(id), Window::from(id)));
        let later = with_root(harness.root_id(), Window::current);
        assert_eq!(later, early);
        later.close();
        harness.settle().unwrap();
        assert_eq!(later.id(), Some(id), "still known once closed");
        assert_ne!(
            Window::from(WindowId::from_raw(usize::MAX)),
            Window::from(WindowId::from_raw(usize::MAX - 1)),
            "ids of no window"
        );
    }

    #[test]
    fn a_views_window_is_its_own_whichever_is_current() {
        let two = &mut two();
        let views = [two.a, two.b].map(|id| two.app.window_mut(id).unwrap().id.children()[0]);
        for (view, id) in views.into_iter().zip([two.a, two.b]) {
            for current in views {
                let window = with_root(current.root(), || view.window());
                assert_eq!(window, Window::from(id));
            }
        }
    }

    #[test]
    fn with_no_current_window_the_global_theme_goes_to_light() {
        let mut two = two();
        let windows = [two.a, two.b].map(Window::from);
        Application::set_global_theme(Theme::Dark);
        two.settle();
        for theme in [Theme::Light, Theme::Light] {
            outside_windows(Application::toggle_global_theme);
            two.settle();
            assert_eq!(windows.map(|window| window.theme()), [Some(theme); 2]);
        }
    }

    #[test]
    #[allow(deprecated)]
    fn an_old_name_does_what_the_new_one_does() {
        type OnId = fn(WindowId);
        let acts: [(OnId, Tell); 22] = [
            (|_| toggle_window_maximized(), |w| w.toggle_maximized()),
            (|_| set_window_maximized(true), |w| w.set_maximized(true)),
            (|_| minimize_window(), |w| w.set_minimized(true)),
            (|_| drag_window(), |w| w.drag()),
            (
                |_| drag_resize_window(ResizeDirection::East),
                |w| w.drag_resize(ResizeDirection::East),
            ),
            (
                |_| set_window_delta(Vec2::new(3.0, 4.0)),
                |w| w.move_by(Vec2::new(3.0, 4.0)),
            ),
            (|_| set_window_scale(1.5), |w| w.set_scale(1.5)),
            (|_| focus_window(), |w| w.focus()),
            (|_| set_window_title("t".into()), |w| w.set_title("t")),
            (|_| set_window_menu(menu()), |w| w.set_menu(menu())),
            (|id| id.set_visible(false), |w| w.set_visible(false)),
            (
                |id| id.set_window_inner_bounds(PLACE),
                |w| w.set_inner_bounds(PLACE),
            ),
            (
                |id| id.set_window_outer_bounds(PLACE),
                |w| w.set_outer_bounds(PLACE),
            ),
            (|id| id.maximized(true), |w| w.set_maximized(true)),
            (|id| id.minimized(true), |w| w.set_minimized(true)),
            (
                |id| id.set_outer_location(PLACE.origin()),
                |w| w.set_outer_position(PLACE.origin()),
            ),
            (
                |id| id.set_content_size(PLACE.size()),
                |w| w.set_inner_size(PLACE.size()),
            ),
            (
                |id| id.request_attention(Urgency::Critical),
                |w| w.request_attention(Urgency::Critical),
            ),
            (close_window, |w| w.close()),
            (
                |_| new_window(|_: WindowId| Empty::new(), None),
                |_| Window::open(|_| Empty::new(), None),
            ),
            (
                |id| assert!(id.force_repaint()),
                |w| assert!(w.force_repaint()),
            ),
            (|_| crate::quit_app(), |_| Application::quit()),
        ];
        let after = |act: Box<dyn FnOnce(WindowId)>| {
            let mut two = two();
            let (a, b) = (two.a, two.b);
            let mock = two.app.window_mut(a).unwrap().window.clone();
            let redraws = move || mock.cast_ref::<MockWindow>().unwrap().redraws();
            let before = redraws();
            two.in_window(a, move || act(a));
            let open = two.app.windows();
            let states = [a, b].map(|w| open.contains(&w).then(|| state_of(&mut two, w)));
            (states, open.len(), two.app.exited(), redraws() - before)
        };
        let nothing = after(Box::new(|_| {}));
        for (n, (old, new)) in acts.into_iter().enumerate() {
            let new = after(Box::new(move |id| new(id.into())));
            assert_ne!(new, nothing, "number {n}");
            assert_eq!(after(Box::new(old)), new, "number {n}");
        }
    }

    #[test]
    #[allow(deprecated)]
    fn the_old_inspect_opens_the_inspector() {
        let mut two = two();
        let a = two.a;
        two.in_window(a, inspect);
        assert_eq!(two.app.windows().len(), 3);
    }

    #[test]
    #[allow(deprecated)]
    fn an_old_question_gets_the_new_ones_answer() {
        let odd = open(MockWindow::maximized_minimized_and_hidden());
        let scaled = open({
            let mut mock = MockWindow::with_size(300, 200);
            mock.set_scale_factor(2.0);
            mock
        });
        add_frame(&odd);
        add_frame(&scaled);
        for id in [&odd, &scaled].map(|handle| handle.window_id()) {
            let w = Window::from(id);
            assert_eq!(id.bounds_on_screen_including_frame(), w.outer_bounds());
            assert_eq!(id.bounds_of_content_on_screen(), w.inner_bounds());
            assert_eq!(id.position_on_screen_including_frame(), w.outer_position());
            assert_eq!(id.position_of_content_on_screen(), w.inner_position());
            assert_eq!(id.monitor_bounds(), w.monitor_bounds());
            assert_eq!(id.is_visible(), w.is_visible());
            assert_eq!(id.is_minimized(), w.is_minimized());
            assert_eq!(id.is_maximized(), w.is_maximized());
            assert_eq!(id.root_view(), w.root_view());
            assert_eq!(id.scale(), w.scale_factor());
            assert_eq!(id.screen_layout().is_some(), w.screen_layout().is_some());
            #[cfg(not(target_os = "macos"))]
            assert_eq!(id.is_document_edited(), w.is_document_edited());
        }
    }

    #[test]
    #[allow(deprecated)]
    fn the_old_ways_to_open_a_window_give_its_view_the_id() {
        let seen = Rc::new(Cell::new(None));
        let opened = seen.clone();
        let mut app = Application::new_headless(crate::AppConfig::default())
            .window(
                move |id| {
                    opened.set(Some(id));
                    Empty::new()
                },
                Some(WindowConfig::default().title("first")),
            )
            .run_headless();
        app.settle().unwrap();
        let first = seen.get().unwrap();
        assert_eq!(app.windows(), [first]);
        let root = app.window_mut(first).unwrap().id;
        assert_eq!(root.window(), Window::from(first));
        assert_eq!(root.window_id(), Some(first));
        let opened = seen.clone();
        new_window(
            move |id| {
                opened.set(Some(id));
                Empty::new()
            },
            Some(WindowConfig::default().title("second")),
        );
        app.settle().unwrap();
        assert_eq!(app.windows().last(), seen.get().as_ref());
        let titles = app.windows().into_iter().map(|window| {
            let mock = app.window_mut(window).unwrap().window.clone();
            winit::window::Window::title(mock.cast_ref::<MockWindow>().unwrap())
        });
        assert_eq!(titles.collect::<Vec<_>>(), ["first", "second"]);
    }
}
