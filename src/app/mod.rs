#[cfg(target_os = "macos")]
pub(crate) mod delegate;
pub(crate) mod handle;
pub(crate) mod headless;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod menu_bar;
mod waker;

pub use headless::HeadlessApp;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::ThreadId,
};

use crate::platform::menu_types::MenuId;
#[cfg(feature = "crossbeam")]
use crossbeam::channel::{Receiver, Sender, unbounded as channel};
use peniko::kurbo::Point;
#[cfg(not(feature = "crossbeam"))]
use std::sync::mpsc::{Receiver, Sender, channel};

use floem_reactive::{Effect, Runtime, WriteSignal};
use parking_lot::Mutex;
use raw_window_handle::HasDisplayHandle;
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, EventLoop, EventLoopBuilder},
    window::{Theme, WindowId},
};

use crate::{
    inspector::{Capture, profiler::Profile},
    message::{UpdateMessage, tell_window},
    platform::clipboard::Clipboard,
    timer::{FrameAction, PendingTimer, Timer},
    view::IntoView,
    view::ViewId,
    window::{
        Window, WindowConfig, WindowCreation, current::current_root, tracking::window_roots,
        with_id,
    },
};
use handle::ApplicationHandle;
use waker::Waker;

pub(crate) type AppEventCallback = dyn Fn(AppEvent);

static EVENT_LOOP_WAKER: Mutex<Option<(Waker, Sender<UserEvent>)>> = Mutex::new(None);
static APP_UPDATE_POSTED: AtomicBool = AtomicBool::new(false);
static APP_QUIT_ASKED: AtomicBool = AtomicBool::new(false);
static APP_EVENTS_QUEUED: AtomicUsize = AtomicUsize::new(0);

/// The request queue of a headless app, which runs on one thread with no event loop.
pub(crate) struct AppSink {
    sender: Sender<UserEvent>,
    update_posted: AtomicBool,
    /// How many events that are [`UserEvent::is_work`] were sent and are not handled.
    events_queued: AtomicUsize,
    quit_asked: AtomicBool,
}

impl AppSink {
    pub(crate) fn new(sender: Sender<UserEvent>) -> Self {
        Self {
            sender,
            update_posted: AtomicBool::new(false),
            events_queued: AtomicUsize::new(0),
            quit_asked: AtomicBool::new(false),
        }
    }
}

/// The headless apps running, by the thread each runs on. A request made on, or for, one of
/// these threads goes to its app; any other goes to the event loop.
static HEADLESS_SINKS: Mutex<Vec<(ThreadId, Arc<AppSink>)>> = Mutex::new(Vec::new());

/// Makes `sink` the app of this thread until the returned registration is dropped.
pub(crate) fn register_headless_sink(sink: Arc<AppSink>) -> SinkRegistration {
    let thread = std::thread::current().id();
    let mut sinks = HEADLESS_SINKS.lock();
    assert!(
        sinks.iter().all(|(t, _)| *t != thread),
        "one headless app per thread"
    );
    sinks.push((thread, sink));
    SinkRegistration(thread)
}

pub(crate) struct SinkRegistration(ThreadId);

impl Drop for SinkRegistration {
    fn drop(&mut self) {
        HEADLESS_SINKS.lock().retain(|(t, _)| *t != self.0);
    }
}

/// Makes this thread's app run what other threads queue for the thread, until it ends.
pub(crate) fn host_deliveries() -> floem_reactive::deliveries::Host {
    let thread = std::thread::current().id();
    floem_reactive::deliveries::host(move || {
        crate::settle::wake();
        Application::send_proxy_event_to(thread, UserEvent::Idle);
    })
}

/// Whether a headless app runs on this thread.
pub(crate) fn headless_app_runs_here() -> bool {
    headless_sink(std::thread::current().id()).is_some()
}

fn headless_sink(thread: ThreadId) -> Option<Arc<AppSink>> {
    HEADLESS_SINKS
        .lock()
        .iter()
        .find(|(t, _)| *t == thread)
        .map(|(_, sink)| sink.clone())
}

thread_local! {
    pub(crate) static APP_UPDATE_EVENTS: RefCell<Vec<AppUpdateEvent>> = Default::default();
    /// The listener of the app that runs here, for macOS, which ends the app without its handler.
    /// What it holds goes with the app: a panic in a thread local's drop aborts the process.
    #[cfg(any(target_os = "macos", test))]
    static RUNNING_LISTENER: RefCell<std::rc::Weak<AppListener>> = Default::default();
}

/// What the app hears its events with.
#[derive(Default)]
pub(crate) struct AppListener {
    action: Option<Box<AppEventCallback>>,
    will_terminate_sent: Cell<bool>,
}

impl AppListener {
    pub(crate) fn new(action: impl Fn(AppEvent) + 'static) -> Rc<Self> {
        Rc::new(Self {
            action: Some(Box::new(action)),
            ..Default::default()
        })
    }

    pub(crate) fn tell(&self, event: AppEvent) {
        if let Some(action) = &self.action {
            crate::window::current::outside_windows(|| Effect::batch(|| action(event)));
        }
    }

    /// Has [`ended_by_system`] tell this one.
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn hear_the_system(self: &Rc<Self>) {
        RUNNING_LISTENER.set(Rc::downgrade(self));
    }

    /// Sends [`AppEvent::WillTerminate`] the first time the app is about to end.
    pub(crate) fn will_terminate(&self) {
        if !self.will_terminate_sent.replace(true) {
            self.tell(AppEvent::WillTerminate);
        }
    }
}

/// Tells the app that macOS ends it. The windows close after this, one by one, and nothing else
/// runs.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn ended_by_system() {
    let listener = RUNNING_LISTENER.with_borrow(std::rc::Weak::upgrade);
    if let Some(listener) = listener {
        listener.will_terminate();
    }
}

#[derive(Debug)]
pub struct AppConfig {
    pub(crate) exit_on_close: bool,
    pub(crate) wgpu_features: wgpu::Features,
    pub(crate) wgpu_backends: Option<wgpu::Backends>,
    pub(crate) global_theme_override: Option<Theme>,
    pub(crate) activate: bool,
    pub(crate) app_id: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            exit_on_close: !cfg!(target_os = "macos"),
            wgpu_features: wgpu::Features::default(),
            wgpu_backends: None,
            global_theme_override: None,
            activate: true,
            app_id: None,
        }
    }
}

impl AppConfig {
    /// Sets whether the application should exit when the last window is closed.
    #[inline]
    pub fn exit_on_close(mut self, exit_on_close: bool) -> Self {
        self.exit_on_close = exit_on_close;
        self
    }

    /// Sets the WGPU features to be used by the application.
    #[inline]
    pub fn wgpu_features(mut self, features: wgpu::Features) -> Self {
        self.wgpu_features = features;
        self
    }

    /// Sets the global theme: the one a window opens in and keeps, whatever the platform's theme
    /// is, unless its [`WindowConfig::theme_override`] gives another.
    ///
    /// Without either, a window opens in the platform's theme and follows it, or is light if the
    /// platform reports none.
    #[inline]
    pub fn global_theme(mut self, theme: Theme) -> Self {
        self.global_theme_override = Some(theme);
        self
    }

    /// Sets whether the application and its windows take focus when they open. True by default.
    ///
    /// With false, on macOS the application is not activated at launch while another
    /// application is active, and its windows open without activating it; on Windows, windows
    /// open without being activated; on every platform [`Window::focus`]
    /// does nothing. On X11 and Wayland windows open as they do with true: winit has no control
    /// for it there. They then leave the token of the launcher that started the app unused, so
    /// the launcher can show the app as starting until it gives up waiting.
    ///
    /// With true, the first window takes that token, from `XDG_ACTIVATION_TOKEN` on Wayland and
    /// `DESKTOP_STARTUP_ID` on X11. The variable stays set, so a process the app starts inherits
    /// it unless the app removes it from that process's environment.
    #[inline]
    pub fn activate(mut self, activate: bool) -> Self {
        self.activate = activate;
        self
    }

    /// Names the app for the desktop, which uses the name to find the app's icon and to group
    /// its windows.
    ///
    /// Give the name of the app's `.desktop` file without the ending, such as
    /// `org.example.Editor`. On Linux and FreeBSD it is each window's `app_id` on Wayland and
    /// both parts of its `WM_CLASS` on X11, unless [`WindowConfig::app_id`] gives the window
    /// another. Elsewhere it does nothing.
    ///
    /// Without it a window has no name on Wayland, and the name of the executable on X11.
    #[inline]
    pub fn app_id(mut self, app_id: impl Into<String>) -> Self {
        self.app_id = Some(app_id.into());
        self
    }
}

/// Runs an application with one window.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Application::launch`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn launch<V: IntoView + 'static>(app_view: impl FnOnce() -> V + 'static) {
    Application::launch(app_view)
}

/// An event about the application as a whole, sent to the listener set with
/// [`Application::on_event`].
pub enum AppEvent {
    /// The app is about to end, while its windows and state still exist. Sent before floem ends
    /// its event loop, once per run: on [`Application::quit`], or when the last window closes with
    /// [`AppConfig::exit_on_close`] set, before that window's `Closed` event. On macOS also when
    /// the system asks the app to quit, as from the Dock, its menu or at a logout. On Android it is
    /// also sent each time winit destroys the app's surfaces. Another exit that floem does not
    /// start, such as the platform ending the process, sends nothing.
    WillTerminate,
    Reopen {
        has_visible_windows: bool,
    },
}

/// Queues the action of the menu item a native menu event names, by the item's id.
#[cfg(any(target_os = "windows", target_os = "macos"))]
pub(crate) fn on_native_menu_event(event: muda::MenuEvent) {
    add_app_update_event(AppUpdateEvent::MenuAction {
        action_id: crate::platform::menu_types::MenuId(event.id.0),
    });
}

pub(crate) struct MenuWrapper(pub(crate) crate::platform::menu_types::Menu);
// SAFETY: the menu is not thread-safe: it holds `Rc`s and `RefCell`s. `WindowHandle` builds it during its update pass and
// the app receives it from the event loop proxy's channel; both run on the event-loop thread, so
// the menu never leaves the thread that made it. `Send` is only to pass that channel's bound.
unsafe impl Send for MenuWrapper {}
unsafe impl Sync for MenuWrapper {}

pub(crate) enum UserEvent {
    AppUpdate,
    Idle,
    QuitApp,
    Automation,
    #[cfg(feature = "accessibility")]
    Accessibility {
        window_id: WindowId,
        request: crate::platform_accessibility::Request,
    },
    #[allow(dead_code)]
    Reopen {
        has_visible_windows: bool,
    },
    OpenFiles {
        paths: Vec<std::path::PathBuf>,
    },
    #[cfg(not(feature = "skia"))]
    GpuResourcesUpdate {
        window_id: WindowId,
    },
    ShowContextMenu {
        window_id: WindowId,
        menu: MenuWrapper,
        pos: Option<Point>,
    },
}

impl UserEvent {
    /// Whether the event is something to do, and not only a wake for work that is queued
    /// elsewhere, where a settle finds it.
    fn is_work(&self) -> bool {
        !matches!(
            self,
            UserEvent::AppUpdate | UserEvent::Idle | UserEvent::Automation
        )
    }
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum AppUpdateEvent {
    NewWindow {
        window_creation: WindowCreation,
    },
    CloseWindow {
        window_id: WindowId,
    },
    CaptureWindow {
        window_id: WindowId,
        capture: WriteSignal<Option<Rc<Capture>>>,
    },
    ProfileWindow {
        window_id: WindowId,
        end_profile: Option<WriteSignal<Option<Rc<Profile>>>>,
    },
    RequestTimer {
        timer: PendingTimer,
    },
    RequestFrame {
        action: FrameAction,
        window_id: WindowId,
    },
    CancelTimer {
        timer: Timer,
    },
    MenuAction {
        action_id: MenuId,
    },
    #[cfg(not(target_arch = "wasm32"))]
    SetMenu {
        menu: crate::Menu,
    },
    ThemeChanged {
        theme: Theme,
        /// The roots of the windows that have it queued among what else they are told.
        told: Vec<ViewId>,
    },
}

/// Whether something asked of the app on this thread, such as a window or a timer, is not done.
/// Frames do not count: a view that animates asks for the next one in each.
pub(crate) fn app_requests_queued() -> bool {
    APP_UPDATE_EVENTS.with_borrow(|events| {
        let frame = |event: &_| matches!(event, AppUpdateEvent::RequestFrame { .. });
        events.iter().any(|event| !frame(event))
    })
}

pub(crate) fn add_app_update_event(event: AppUpdateEvent) {
    let event = match current_root() {
        Some(root) => headless::hold_request(root, event),
        None => Some(event),
    };
    let Some(event) = event else {
        return;
    };
    APP_UPDATE_EVENTS.with(|events| {
        events.borrow_mut().push(event);
    });
    Application::request_update();
}

/// Floem top level application
/// This is the entry point of the application.
pub struct Application {
    receiver: Receiver<UserEvent>,
    handle: ApplicationHandle,
    event_loop: Option<EventLoop>,
    initial_windows: Vec<WindowCreation>,
    /// Dropped last, so that what the windows send as they close has somewhere to go.
    running: Option<Running>,
}

/// What an app has while its event loop runs. In a browser `run` returns with the app started, so
/// only the app itself knows when that ends.
struct Running {
    _deliveries: floem_reactive::deliveries::Host,
}

impl Drop for Running {
    fn drop(&mut self) {
        crate::automation::close_app();
    }
}

impl Default for Application {
    fn default() -> Self {
        Self::new()
    }
}

impl ApplicationHandler for Application {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        for window_creation in std::mem::take(&mut self.initial_windows) {
            self.handle.new_window(
                event_loop,
                window_creation.view_fn,
                self.handle.config.global_theme_override,
                window_creation.config.unwrap_or_default(),
            );
        }
    }

    fn window_event(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        #[cfg(target_os = "macos")]
        if Waker::comes_before(&event) && Waker::was_woken() {
            self.proxy_wake_up(event_loop);
        }
        self.handle.handle_timer(event_loop);
        self.handle
            .handle_window_event(window_id, event, event_loop);
        self.handle.update_control_flow(event_loop);
    }

    #[cfg(target_os = "macos")]
    fn new_events(&mut self, event_loop: &dyn ActiveEventLoop, cause: winit::event::StartCause) {
        if cause != winit::event::StartCause::Init && Waker::was_woken() {
            self.proxy_wake_up(event_loop);
        }
    }

    fn proxy_wake_up(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.handle.handle_timer(event_loop);
        // Not what comes of them: a window that never comes to rest asks for the next update in each.
        let events: Vec<UserEvent> = self.receiver.try_iter().collect();
        for event in events {
            self.handle.handle_user_event(event_loop, event);
        }
        if Runtime::has_pending_work() {
            self.handle.request_update();
        }
        self.handle.update_control_flow(event_loop);
    }

    fn destroy_surfaces(&mut self, _event_loop: &dyn ActiveEventLoop) {
        self.handle.listener.tell(AppEvent::WillTerminate);
    }

    fn about_to_wait(&mut self, event_loop: &dyn ActiveEventLoop) {
        self.handle.serve_automation(event_loop);
        self.handle.flush_deferred_context_menus();
        self.handle.handle_timer(event_loop);
        if Runtime::has_pending_work() {
            self.handle.request_update();
        }
        self.handle.answer_settles_with(app_requests_queued());
        self.handle.end_turn();
        #[cfg(target_os = "macos")]
        self.handle.show_menu_bar();
        #[cfg(target_os = "macos")]
        Waker::wake_again_if_woken();
    }
}

impl Application {
    pub fn new() -> Self {
        Self::new_with_config(AppConfig::default())
    }
    pub fn new_with_config(config: AppConfig) -> Self {
        let event_loop = event_loop_builder(&config)
            .build()
            .expect("can't start the event loop");

        #[cfg(target_os = "macos")]
        delegate::set_app_delegate();

        #[cfg(not(target_os = "macos"))]
        let waker = event_loop.create_proxy();
        #[cfg(target_os = "macos")]
        let waker = Waker;
        let (sender, receiver) = channel();

        *EVENT_LOOP_WAKER.lock() = Some((waker, sender));
        unsafe {
            Clipboard::init(event_loop.display_handle().unwrap().as_raw());
        }
        #[cfg_attr(not(target_os = "windows"), allow(unused_mut))]
        let mut handle = ApplicationHandle::new(config);
        #[cfg(target_os = "windows")]
        {
            handle.wake_timer = crate::platform::wake_timer::WakeTimer::new(|| {
                if let Some((waker, _)) = EVENT_LOOP_WAKER.lock().as_ref() {
                    waker.wake_up();
                }
            });
        }

        #[cfg(any(target_os = "windows", target_os = "macos"))]
        muda::MenuEvent::set_event_handler(Some(on_native_menu_event));

        Self {
            receiver,
            handle,
            event_loop: Some(event_loop),
            initial_windows: Vec::new(),
            running: None,
        }
    }

    /// An app that runs with no OS event loop, on the calling thread, driven by the
    /// [`HeadlessApp`] that [`Self::run_headless`] returns. Its windows are mock platform windows.
    pub fn new_headless(config: AppConfig) -> Self {
        let (_sender, receiver) = channel();
        Self {
            receiver,
            handle: ApplicationHandle::new(config),
            event_loop: None,
            initial_windows: Vec::new(),
            running: None,
        }
    }

    /// Opens the app's windows and returns the driver. The app runs on this thread.
    ///
    /// A window follows its [`WindowConfig`]'s size, title, `apply_default_theme`,
    /// `transparent`, `font_embolden` and `theme_override`. It ignores what only a platform
    /// acts on, such as the position, decorations, icon and size limits.
    ///
    /// # Panics
    ///
    /// If a [`HeadlessHarness`](crate::headless::HeadlessHarness) is alive on this thread.
    pub fn run_headless(self) -> HeadlessApp {
        assert!(
            !crate::headless::harness_alive_here(),
            "a HeadlessApp cannot start on a thread whose HeadlessHarness is alive"
        );
        HeadlessApp::start(self)
    }

    /// Calls `action` with each [`AppEvent`]. It runs in no window, so there is no
    /// [`Window::current`] in it.
    pub fn on_event(mut self, action: impl Fn(AppEvent) + 'static) -> Self {
        self.handle.listener = AppListener::new(action);
        self
    }

    /// Calls `action` with the files that the system asks the running app to open, as macOS does
    /// for files that are opened with it in the Finder, dropped on its icon in the Dock, or named
    /// after `open -a`. All files of one such request come in one call, folders among them. Those
    /// that the app is started with come once its first windows are open. A file can be gone by
    /// then.
    ///
    /// `action` takes the place of one that was set before. Like that of
    /// [`on_event`](Self::on_event) it runs in no window, so there is no [`Window::current`] in
    /// it.
    ///
    /// macOS offers an app only for the kinds of files that the `CFBundleDocumentTypes` of its
    /// `Info.plist` name. An address that is no file's does not come here. Nor do the arguments
    /// of the command line, on any system: `std::env::args` has them. On Linux and Windows, where
    /// a file is opened by starting the program with it, `action` is never called.
    pub fn on_open_files(mut self, action: impl Fn(Vec<std::path::PathBuf>) + 'static) -> Self {
        #[cfg(target_os = "macos")]
        if self.event_loop.is_some() {
            delegate::set_file_app_delegate();
        }
        self.handle.open_files = Some(Box::new(action));
        self
    }

    /// Opens a window when the application runs. Call it again for more windows. The view's
    /// function is given the window.
    ///
    /// `config` takes a [`WindowConfig`], or `None` for the default one.
    pub fn open_window<V: IntoView + 'static>(
        mut self,
        view: impl FnOnce(Window) -> V + 'static,
        config: impl Into<Option<WindowConfig>>,
    ) -> Self {
        self.initial_windows
            .push(WindowCreation::new(view, config.into()));
        self
    }

    /// The old form of [`open_window`](Self::open_window), whose view's function gets winit's id.
    #[doc(hidden)]
    #[deprecated(since = "0.3.0", note = "use `open_window`")]
    pub fn window<V: IntoView + 'static>(
        self,
        app_view: impl FnOnce(WindowId) -> V + 'static,
        config: Option<WindowConfig>,
    ) -> Self {
        self.open_window(with_id(app_view), config)
    }

    /// Runs an application with one window, which shows the view `view` makes.
    ///
    /// ```no_run
    /// use floem::prelude::*;
    ///
    /// Application::launch(|| "Hello, World!")
    /// ```
    ///
    /// [`Application::new`] has more to set up, with [`open_window`](Self::open_window) and
    /// [`run`](Self::run).
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn launch<V: IntoView + 'static>(view: impl FnOnce() -> V + 'static) {
        Application::new().open_window(move |_| view(), None).run()
    }

    /// Closes the application's windows and ends it, once what runs now has returned.
    ///
    /// [`AppEvent::WillTerminate`] comes first, while the windows and their state are there. Then
    /// each window closes, in the order they were opened: it hears `WindowClosed`, and its views'
    /// `on_cleanup` actions run. No window is asked, so no `WindowCloseRequested` listener runs.
    ///
    /// What waits to be done then is dropped: a timer, a window to open, a request to a window.
    /// So is what is asked for while the windows close. It can be called from any thread. Before
    /// the application is made it does nothing.
    pub fn quit() {
        Application::send_proxy_event(UserEvent::QuitApp);
    }

    /// Sends the application an [`AppEvent::Reopen`], as macOS does when its dock icon is
    /// clicked. It can be called from any thread.
    pub fn reopen() {
        Application::send_proxy_event(UserEvent::Reopen {
            has_visible_windows: false,
        });
    }

    /// Shows `menu` in the menu bar of macOS while no window is open, and while the window in
    /// front has no menu of its own. A window that has one, from
    /// [`Window::set_menu`](crate::window::Window::set_menu), shows its own.
    ///
    /// Call it before the application runs or at any time after, on the application's thread.
    /// `menu` takes the place of the one set before. Its actions run in no window, so there is no
    /// [`Window::current`] in them. They can open one.
    ///
    /// `menu` is shown as it is: if it has no Quit, there is none while it stands in the bar. An
    /// application that sets no menu gets a small one with Hide and Quit once the last window
    /// that had a menu has closed.
    ///
    /// Windows and Linux have no menu bar outside a window, and show nothing.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_menu(menu: crate::Menu) {
        add_app_update_event(AppUpdateEvent::SetMenu { menu });
    }

    /// Shows every window in `theme`, and those opened later that ask for no other.
    pub fn set_global_theme(theme: Theme) {
        // Each window is told now, in the order of what else it is told. One made later, or still
        // being built with no harness, is set by the app.
        let mut told = window_roots();
        if let Some(current) = current_root()
            && !told.contains(&current)
        {
            told.push(current);
        }
        for root in &told {
            tell_window(*root, UpdateMessage::SetTheme(Some(theme)));
        }
        add_app_update_event(AppUpdateEvent::ThemeChanged { theme, told });
    }

    /// Shows every window in the theme that [`Window::current`] does not show now, or in the light
    /// one with no current window.
    pub fn toggle_global_theme() {
        Self::set_global_theme(Window::current().other_theme());
    }

    #[cfg_attr(debug_assertions, track_caller)]
    pub fn run(mut self) {
        Runtime::init_on_ui_thread();
        // Nudge UI when sync signals are updated from other threads.
        let app_thread = std::thread::current().id();
        Runtime::set_sync_effect_waker(move || {
            Application::send_proxy_event_to(app_thread, UserEvent::Idle)
        });
        self.running = Some(Running {
            _deliveries: host_deliveries(),
        });
        Self::request_what_was_queued();
        #[cfg(target_os = "macos")]
        self.handle.listener.hear_the_system();
        let event_loop = self.event_loop.take().unwrap();
        let _ = event_loop.run_app(Box::new(self));
    }

    /// Sends `event` to the app running on this thread.
    pub(crate) fn send_proxy_event(event: UserEvent) {
        Self::send_proxy_event_to(std::thread::current().id(), event);
    }

    /// Sends `event` to the app running on `thread`: its headless app if it runs one, the event
    /// loop otherwise.
    pub(crate) fn send_proxy_event_to(thread: ThreadId, event: UserEvent) {
        // Counted before it is sent, since the app can handle it at once.
        let send = |queued: &AtomicUsize, quit: &AtomicBool, sender: &Sender<UserEvent>| {
            // Known before the event comes, so that nothing else that waits is done first.
            if let UserEvent::QuitApp = event {
                quit.store(true, Ordering::Release);
            }
            let work = usize::from(event.is_work());
            queued.fetch_add(work, Ordering::AcqRel);
            if sender.send(event).is_err() {
                queued.fetch_sub(work, Ordering::AcqRel);
            }
        };
        if let Some(sink) = headless_sink(thread) {
            send(&sink.events_queued, &sink.quit_asked, &sink.sender);
        } else if let Some((waker, sender)) = EVENT_LOOP_WAKER.lock().as_ref() {
            send(&APP_EVENTS_QUEUED, &APP_QUIT_ASKED, sender);
            waker.wake_up();
        }
    }

    /// Whether an event with work of its own was sent to this thread's app and is not handled.
    pub(crate) fn events_queued() -> bool {
        Self::with_events_queued(|queued| queued.load(Ordering::Acquire) > 0)
    }

    /// Takes `event`, which this thread's app is about to handle, off the queued ones.
    pub(crate) fn event_taken(event: &UserEvent) {
        if event.is_work() {
            Self::with_events_queued(|queued| queued.fetch_sub(1, Ordering::AcqRel));
        }
    }

    fn with_events_queued<R>(f: impl FnOnce(&AtomicUsize) -> R) -> R {
        match headless_sink(std::thread::current().id()) {
            Some(sink) => f(&sink.events_queued),
            None => f(&APP_EVENTS_QUEUED),
        }
    }

    /// Requests an update for what was asked before there was an app to wake. The request made then
    /// went nowhere, and would hold back every later one.
    fn request_what_was_queued() {
        Self::clear_update_posted();
        if app_requests_queued() {
            Self::request_update();
        }
    }

    pub(crate) fn request_update() {
        let posted = match headless_sink(std::thread::current().id()) {
            Some(sink) => sink.update_posted.swap(true, Ordering::AcqRel),
            None => APP_UPDATE_POSTED.swap(true, Ordering::AcqRel),
        };
        if !posted {
            Self::send_proxy_event(UserEvent::AppUpdate);
        }
    }

    /// Whether an update was requested on this thread and has not run.
    pub(crate) fn update_posted() -> bool {
        match headless_sink(std::thread::current().id()) {
            Some(sink) => sink.update_posted.load(Ordering::Acquire),
            None => APP_UPDATE_POSTED.load(Ordering::Acquire),
        }
    }

    pub(crate) fn clear_update_posted() {
        match headless_sink(std::thread::current().id()) {
            Some(sink) => sink.update_posted.store(false, Ordering::Release),
            None => APP_UPDATE_POSTED.store(false, Ordering::Release),
        }
    }

    /// Whether `timer` is cancelled and the app has yet to handle it.
    pub(crate) fn will_cancel(timer: Timer) -> bool {
        APP_UPDATE_EVENTS.with_borrow(|events| {
            let cancels =
                |event: &AppUpdateEvent| matches!(event, AppUpdateEvent::CancelTimer { timer: t } if *t == timer);
            events.iter().any(cancels)
        })
    }

    /// Whether this thread's app is asked to quit.
    pub(crate) fn quit_asked() -> bool {
        match headless_sink(std::thread::current().id()) {
            Some(sink) => sink.quit_asked.load(Ordering::Acquire),
            None => APP_QUIT_ASKED.load(Ordering::Acquire),
        }
    }

    pub(crate) fn clear_quit_asked() {
        match headless_sink(std::thread::current().id()) {
            Some(sink) => sink.quit_asked.store(false, Ordering::Release),
            None => APP_QUIT_ASKED.store(false, Ordering::Release),
        }
    }
}

/// Closes the application's windows and ends it.
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `Application::quit`")]
pub fn quit_app() {
    Application::quit();
}

/// The event loop `config` asks for.
fn event_loop_builder(#[allow(unused_variables)] config: &AppConfig) -> EventLoopBuilder {
    #[allow(unused_mut)]
    let mut builder = EventLoop::builder();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::EventLoopBuilderExtMacOS;
        builder.with_activate_ignoring_other_apps(config.activate);
    }
    builder
}

#[cfg(test)]
mod tests {
    use winit::event_loop::EventLoop;

    use super::{AppConfig, event_loop_builder};

    #[test]
    fn the_default_config_builds_the_winit_default_event_loop() {
        assert_eq!(
            event_loop_builder(&AppConfig::default()),
            EventLoop::builder()
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_inactive_app_does_not_activate_at_launch_over_another_app() {
        use winit::platform::macos::EventLoopBuilderExtMacOS;

        let mut expected = EventLoop::builder();
        expected.with_activate_ignoring_other_apps(false);
        assert_eq!(
            event_loop_builder(&AppConfig::default().activate(false)),
            expected
        );
    }
}
