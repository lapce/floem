//! A floem app run with no OS event loop, on any thread, driven by its caller.

use crate::text::FontEmbolden;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use floem_reactive::Runtime;
use floem_renderer::gpu_resources::GpuResources;
use peniko::kurbo::{Point, Size};
use winit::cursor::{CustomCursor, CustomCursorSource};
use winit::data_transfer::{DataTransfer, DataTransferId, TransferType, TypeHint, TypedData};
use winit::error::{CreateWindowError, CustomCursorError, FetchError, UnknownTransfer};
use winit::event::WindowEvent;
use winit::event_loop::{
    ActiveEventLoop, AsyncRequestSerial, ControlFlow, DeviceEvents, DndAction, EventLoopProxy,
    OwnedDisplayHandle,
};
use winit::monitor::MonitorHandle;
use winit::window::{Theme, Window, WindowAttributes, WindowId};

#[cfg(feature = "crossbeam")]
use crossbeam::channel::{Receiver, unbounded as channel};
#[cfg(not(feature = "crossbeam"))]
use std::sync::mpsc::{Receiver, channel};

use super::handle::ApplicationHandle;
use super::{APP_UPDATE_EVENTS, AppSink, AppUpdateEvent, Application, SinkRegistration, UserEvent};
use crate::platform::Instant;
use crate::view::{View, ViewId};
use crate::window::clock::Clock;
use crate::window::current::set_current_root;
use crate::window::file_drag::path_to_file_uri;
use crate::window::handle::MAX_UPDATE_ROUNDS;
use crate::window::handle::{HeadlessConfig, WindowHandle};
use crate::window::mock::{MockWindow, NoHandle};

/// A running headless app: floem's own app code, with mock platform windows and no event
/// loop. Each step runs when the caller asks for it.
///
/// Dropping it closes the windows it still holds, whose
/// [`WindowClosed`](crate::event::listener::WindowClosed) listeners run, unless its thread is
/// panicking.
pub struct HeadlessApp {
    handle: ApplicationHandle,
    event_loop: HeadlessEventLoop,
    receiver: Receiver<UserEvent>,
    now: Instant,
    _deliveries: floem_reactive::deliveries::Host,
    _sink: SinkRegistration,
    _clipboard: crate::platform::clipboard::InMemoryClipboard,
    /// Run by harnesses: an exit does not end the app, which can get windows after it.
    run_by_harnesses: bool,
}

impl HeadlessApp {
    pub(crate) fn start(app: Application) -> Self {
        Self::start_at(app, Instant::now())
    }

    /// [`Self::start`], with the app's clock held at `now`.
    pub(crate) fn start_at(mut app: Application, now: Instant) -> Self {
        let (sender, receiver) = channel();
        let sink = super::register_headless_sink(Arc::new(AppSink::new(sender)));
        let app_thread = std::thread::current().id();
        Runtime::set_sync_effect_waker(move || {
            super::Application::send_proxy_event_to(app_thread, super::UserEvent::Idle)
        });
        app.handle.clock = Clock::Held(now);
        app.handle.new_window_handle = headless_window_handle;
        HELD_NOW.with(|held| held.set(Some(now)));
        let mut headless = Self {
            handle: app.handle,
            event_loop: HeadlessEventLoop::default(),
            receiver,
            now,
            _deliveries: super::host_deliveries(),
            _sink: sink,
            _clipboard: crate::platform::clipboard::InMemoryClipboard::install(),
            run_by_harnesses: false,
        };
        for creation in app.initial_windows {
            let theme = headless.handle.config.global_theme_override;
            headless.handle.open_window(
                &headless.event_loop,
                creation.view_fn,
                theme,
                creation.config.unwrap_or_default(),
                headless_window_handle,
            );
            headless.hold_window_clocks();
        }
        super::Application::request_what_was_queued();
        headless.pump();
        headless
    }

    /// The app the harnesses on this thread share, which ends only when its last harness drops:
    /// an exit, from `Application::quit` or from closing its last window, leaves it with no window.
    ///
    /// What is queued from before it, under no test root, is another test's and is dropped.
    pub(crate) fn start_for_harnesses(now: Instant) -> Self {
        drop(APP_UPDATE_EVENTS.take());
        let mut app = Self::start_at(Application::new_headless(crate::AppConfig::default()), now);
        app.run_by_harnesses = true;
        app
    }

    /// Adds `window`, a headless window built outside the app, to the app's windows.
    pub(crate) fn adopt_window(&mut self, window: WindowHandle) {
        self.handle
            .window_handles
            .insert(window.window_id(), window);
        self.hold_window_clocks();
    }

    /// Takes `window` out of the app without closing it, for its owner to tear down.
    pub(crate) fn remove_window(&mut self, window: WindowId) -> Option<WindowHandle> {
        let removed = self.handle.window_handles.remove(&window);
        self.hold_window_clocks();
        removed
    }

    pub(crate) fn window_mut(&mut self, window: WindowId) -> Option<&mut WindowHandle> {
        self.handle.window_handles.get_mut(&window)
    }

    /// The app's open windows, in the order they were opened.
    pub fn windows(&self) -> Vec<WindowId> {
        self.handle.windows()
    }

    /// `window`'s menu as its view last set it, or `None` if it has none.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn window_menu(&self, window: WindowId) -> Option<&crate::menu::items::Menu> {
        self.handle
            .window_handles
            .get(&window)?
            .window_menu
            .as_ref()
    }

    /// The last context menu `window` was asked to show, or `None` if none.
    pub fn context_menu(&self, window: WindowId) -> Option<&crate::menu::items::Menu> {
        self.handle
            .window_handles
            .get(&window)?
            .recorded_context_menu
            .as_ref()
    }

    /// The app's menu as [`Application::set_menu`] last set it, or `None` if it has none. It is
    /// here also while the menu bar of macOS would show a window's.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn app_menu(&self) -> Option<&crate::menu::items::Menu> {
        Some(&self.handle.menu_bar.app.as_ref()?.menu)
    }

    /// Chooses the item `id` of the app's menu or of a window's, as a click on it does, then runs
    /// the app's work that follows. A disabled item does nothing. Nor does a predefined one, such
    /// as Quit, whose action is the system's.
    ///
    /// # Panics
    ///
    /// If neither the app's menu nor that of an open window has the item.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn choose_menu_item(&mut self, id: &crate::menu::items::MenuId) {
        let windows = self.handle.window_handles.values();
        let enabled = windows
            .filter_map(|window| window.window_menu.as_ref())
            .chain(self.app_menu())
            .find_map(|menu| is_enabled(&menu.items(), id))
            .unwrap_or_else(|| panic!("no menu has the item {id:?}"));
        if enabled {
            super::add_app_update_event(AppUpdateEvent::MenuAction {
                action_id: id.clone(),
            });
            self.pump();
        }
    }

    /// Whether the app has exited: `Application::quit`, or its last window closed with
    /// [`AppConfig::exit_on_close`](crate::AppConfig) set.
    pub fn exited(&self) -> bool {
        self.event_loop.exiting.get()
    }

    /// Sends a platform window event to `window`, as a real window's event loop delivers it,
    /// then runs the app's work that follows, as the event loop does before it waits.
    pub fn send_window_event(&mut self, window: WindowId, event: WindowEvent) {
        self.deliver_window_event(window, event);
        self.pump();
    }

    /// Asks the app to open the files `paths`, as macOS does, then runs the app's work that
    /// follows. The action of [`Application::on_open_files`] gets them, on every system. The
    /// files need not exist. A relative path is taken from the current directory, as macOS gives
    /// whole paths. With no path nothing is asked.
    pub fn open_files(&mut self, paths: impl IntoIterator<Item = impl Into<PathBuf>>) {
        let paths = paths.into_iter().map(Into::into);
        let paths: Vec<PathBuf> = paths
            .map(|path| std::path::absolute(&path).unwrap_or(path))
            .collect();
        if !paths.is_empty() {
            Application::send_proxy_event(UserEvent::OpenFiles { paths });
            self.pump();
        }
    }

    /// Drags the files `paths` from outside the app over `window` and drops them at `position`,
    /// which is from the top left corner of the window's content.
    ///
    /// The window gets what a desktop sends it: the files come in, are moved over `position` and
    /// are dropped, which the views there hear as
    /// [`FileDragEnter`](crate::event::listener::FileDragEnter),
    /// [`FileDragMove`](crate::event::listener::FileDragMove) and
    /// [`FileDragDrop`](crate::event::listener::FileDragDrop). The files need not exist. A
    /// relative path is taken from the current directory, as a desktop gives whole paths. With no
    /// path nothing is dropped.
    pub fn drop_files(
        &mut self,
        window: WindowId,
        position: Point,
        paths: impl IntoIterator<Item = impl Into<PathBuf>>,
    ) {
        let Some(handle) = self.window_mut(window) else {
            return;
        };
        let scale = handle.window_state.effective_scale();
        let position = winit::dpi::PhysicalPosition::new(position.x * scale, position.y * scale);
        let uris = paths.into_iter().map(Into::into).map(|path: PathBuf| {
            let whole = std::path::absolute(&path).unwrap_or(path);
            path_to_file_uri(&whole)
        });
        let id = DataTransferId::from_raw(1);
        self.event_loop.dragged.replace(Some(DraggedFiles {
            id,
            uris: uris.collect(),
            fetched: None,
            accepted: false,
        }));

        let entered = WindowEvent::DragEntered {
            id,
            position: Some(position),
        };
        self.send_window_event(window, entered);
        let fetched = self.event_loop.dragged.borrow().as_ref().and_then(|files| {
            let value = Arc::new(Uris(files.uris.clone()));
            files.fetched.map(|serial| (serial, value))
        });
        if let Some((serial, value)) = fetched {
            let received = WindowEvent::DataTransferReceived { id, serial, value };
            self.send_window_event(window, received);
        }
        let is_accepted = |files: &DraggedFiles| files.accepted;
        let accepted = self
            .event_loop
            .dragged
            .borrow()
            .as_ref()
            .is_some_and(is_accepted);
        let proposed_action = Some(DndAction::Copy);
        if accepted {
            let moved = WindowEvent::DragPosition {
                id,
                position,
                proposed_action,
            };
            self.send_window_event(window, moved);
            self.send_window_event(
                window,
                WindowEvent::DragDropped {
                    id,
                    proposed_action,
                },
            );
        } else {
            self.send_window_event(window, WindowEvent::DragLeft { id });
        }
        self.event_loop.dragged.take();
    }

    /// Delivers `event` to `window` without the app's work that follows, as one event of a
    /// batch the event loop delivers before it runs that work.
    pub(crate) fn deliver_window_event(&mut self, window: WindowId, event: WindowEvent) {
        if let Some(handle) = self.window_mut(window)
            && let Some(mock) = handle.window.cast_ref::<MockWindow>()
        {
            mock.follow(&event);
        }
        self.handle.handle_timer(&self.event_loop);
        self.handle
            .handle_window_event(window, event, &self.event_loop);
    }

    /// Repeats the app's work until none is left in any window, as
    /// [`crate::settle`] describes, waiting at most
    /// [`DEFAULT_SETTLE_BOUND`](crate::settle::DEFAULT_SETTLE_BOUND). It does not move the
    /// clock: a timer or animation not yet due is not pending.
    ///
    /// Each pass paints one frame of every window with a paint requested. A paint a view requests
    /// while painting is not pending.
    pub fn settle(&mut self) -> Result<(), crate::settle::SettleError> {
        self.settle_within(crate::settle::DEFAULT_SETTLE_BOUND)
    }

    /// [`Self::settle`], failing with what is still pending once `bound` has passed.
    pub fn settle_within(&mut self, bound: Duration) -> Result<(), crate::settle::SettleError> {
        let state = std::cell::RefCell::new(self);
        crate::settle::settle_with(
            bound,
            || state.borrow_mut().settle_pass(),
            || state.borrow_mut().pending(),
        )
    }

    /// Moves the app's clock, which its windows, timers and animations read, forward by `by`.
    /// It stands still otherwise.
    ///
    /// On the way it runs the timers that fall due, and the frames of each window that wants one,
    /// a 60th of a second apart, all in the order of their times. A window wants a frame for an
    /// action of [`Timer::next_frame`](crate::Timer::next_frame), or while a transition or an
    /// animation runs. The first comes at the time it was asked for.
    ///
    /// # Panics
    ///
    /// Panics when more timers or frames than an update goes round come due at one moment without
    /// the clock moving, as a timer of zero that starts itself again does.
    pub fn advance_clock(&mut self, by: Duration) {
        if by.is_zero() {
            return;
        }
        let end = self.now + by;
        self.take_requests();
        let mut at_one_moment = 0usize;
        while let Some(at) = self.next_due().filter(|at| *at <= end) {
            if at > self.now {
                at_one_moment = 1;
                self.set_now(at);
            } else {
                at_one_moment += 1;
                assert!(
                    at_one_moment <= MAX_UPDATE_ROUNDS,
                    "advance_clock ran more than {MAX_UPDATE_ROUNDS} timers or frames at one moment \
                     without the clock moving; a timer of zero that starts itself again never lets \
                     the clock move on"
                );
            }
            self.handle.handle_timer(&self.event_loop);
            for window in self.handle.window_handles.values_mut() {
                window.tick_if_due(self.now);
            }
            self.pump();
        }
        self.set_now(end);
    }

    /// Does what was asked before the clock moves, so that it knows the timers and frames.
    fn take_requests(&mut self) {
        self.pump();
        // What the test changed since waits in the windows, and nothing has told the app of it. Its
        // layout can ask for the first frame.
        for window in self.handle.window_handles.values_mut() {
            window.process_update_no_paint();
        }
        self.pump();
        for window in self.handle.window_handles.values_mut() {
            window.ask_for_frame(self.now);
        }
    }

    /// When the next timer or frame is due.
    fn next_due(&self) -> Option<Instant> {
        let timers = self.handle.timers.values().map(|timer| timer.deadline);
        let windows = self.handle.window_handles.values();
        timers.chain(windows.filter_map(|w| w.next_tick())).min()
    }

    fn set_now(&mut self, now: Instant) {
        self.now = now;
        self.handle.clock = Clock::Held(self.now);
        HELD_NOW.with(|held| held.set(Some(self.now)));
        self.hold_window_clocks();
    }

    /// Runs what the event loop runs between events: requests from the app's thread and other
    /// threads, due timers, automation, deferred context menus and parked settles.
    pub(crate) fn pump(&mut self) {
        for window in self.handle.window_handles.values_mut() {
            window.painted_in_pump = false;
        }
        // What asks for more each time goes on in the next one.
        for _ in 0..MAX_UPDATE_ROUNDS {
            self.handle.handle_timer(&self.event_loop);
            let events: Vec<UserEvent> = self.receiver.try_iter().collect();
            let had_events = !events.is_empty();
            for event in events {
                self.handle.handle_user_event(&self.event_loop, event);
                self.hold_window_clocks();
            }
            if Runtime::has_pending_work() {
                if self.handle.quitting {
                    // The app makes no update any more.
                    Runtime::drain_pending_work();
                } else {
                    self.handle.request_update();
                }
            }
            self.handle.serve_automation(&self.event_loop);
            self.handle.flush_deferred_context_menus();
            self.hold_window_clocks();
            if !had_events {
                break;
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.handle.update_menu_bar();
        if self.run_by_harnesses && self.event_loop.exiting.replace(false) {
            self.handle.quitting = false;
            super::Application::clear_quit_asked();
        }
        for window in self.handle.window_handles.values_mut() {
            if window.painted_in_pump {
                window.paint_headless_frame();
            }
        }
        self.handle
            .answer_settles_with(Application::update_posted());
    }

    fn settle_pass(&mut self) {
        floem_reactive::deliveries::run();
        Runtime::drain_pending_work();
        self.pump();
        for window in self.handle.window_handles.values_mut() {
            window.process_scheduled_updates();
            window.process_update_no_paint();
            window.paint_headless_frame();
        }
        self.pump();
    }

    fn pending(&mut self) -> Vec<crate::settle::PendingItem> {
        use crate::settle::{PendingItem, PendingKind};
        let mut items = Vec::new();
        if Runtime::has_pending_work() {
            items.push(PendingItem::of(PendingKind::Effects));
        }
        if floem_reactive::deliveries::waiting() > 0 {
            items.push(PendingItem::of(PendingKind::SentValues));
        }
        let queued_requests = APP_UPDATE_EVENTS.with(|events| !events.borrow().is_empty());
        if queued_requests
            || Application::events_queued()
            || self
                .handle
                .window_handles
                .values_mut()
                .any(|window| window.has_pending_updates())
        {
            items.push(PendingItem::of(PendingKind::Updates));
        }
        let now = self.now;
        if self
            .handle
            .timers
            .values()
            .any(|timer| timer.deadline <= now)
        {
            items.push(PendingItem::of(PendingKind::Timers));
        }
        items.extend(crate::settle::guards_here());
        items
    }

    fn hold_window_clocks(&self) {
        for window in self.handle.window_handles.values() {
            window.id.set_clock(Clock::Held(self.now));
        }
    }
}

impl Drop for HeadlessApp {
    fn drop(&mut self) {
        crate::automation::close_app();
        HELD_NOW.with(|held| held.set(None));
        for (_, mut window) in self.handle.window_handles.drain() {
            crate::diagnostics::harness_teardown(|| window.close_dropped());
        }
        crate::message::clear_queues();
        floem_reactive::debug::write_effect_write_report();
        floem_reactive::debug::write_memo_count_report();
        floem_reactive::debug::write_run_trace();
    }
}

/// The clock of the headless app running on this thread, if one runs.
pub(crate) fn held_now_here() -> Option<Instant> {
    HELD_NOW.with(Cell::get)
}

/// The time on this thread: the held clock of its headless app if one runs, else the real one.
pub(crate) fn now_here() -> Instant {
    held_now_here().unwrap_or_else(Instant::now)
}

/// Whether the item `id` under `items` can be chosen, or `None` if it is not there.
#[cfg(not(target_arch = "wasm32"))]
fn is_enabled(
    items: &[crate::menu::items::MenuItemKind],
    id: &crate::menu::items::MenuId,
) -> Option<bool> {
    use crate::menu::items::MenuItemKind;
    items.iter().find_map(|item| match item {
        MenuItemKind::Submenu(menu) => {
            is_enabled(&menu.items(), id).map(|enabled| enabled && menu.is_enabled())
        }
        item if item.id() != id => None,
        MenuItemKind::MenuItem(item) => Some(item.is_enabled()),
        MenuItemKind::Check(item) => Some(item.is_enabled()),
        MenuItemKind::Icon(item) => Some(item.is_enabled()),
        MenuItemKind::Predefined(_) => Some(true),
    })
}

thread_local! {
    /// What was asked of the app under each test root that has no harness yet, in order.
    static HELD_REQUESTS: RefCell<HashMap<ViewId, Vec<AppUpdateEvent>>> = Default::default();
}

/// Holds what is asked of the app while `root` is the current view, until
/// [`release_requests`].
pub(crate) fn hold_requests(root: ViewId) {
    HELD_REQUESTS.with_borrow_mut(|held| {
        held.entry(root).or_default();
    });
}

/// Holds `event` if requests made under `root` are held, else gives it back.
pub(crate) fn hold_request(root: ViewId, event: AppUpdateEvent) -> Option<AppUpdateEvent> {
    let mut event = Some(event);
    // What drops at thread exit can ask the app for something after this is destroyed.
    let _ = HELD_REQUESTS.try_with(|held| {
        if let Some(held) = held.borrow_mut().get_mut(&root) {
            held.extend(event.take());
        }
    });
    event
}

/// Forgets what was held for `root`.
pub(crate) fn drop_requests(root: ViewId) {
    let held = HELD_REQUESTS.with_borrow_mut(|held| held.remove(&root));
    drop(held);
}

/// Asks the app for what was held for `root`, whose clock stood at `asked_at` until now. Its
/// timers count from now.
pub(crate) fn release_requests(root: ViewId, asked_at: Instant) {
    let held = HELD_REQUESTS.with_borrow_mut(|held| held.remove(&root));
    for mut event in held.into_iter().flatten() {
        if let AppUpdateEvent::RequestTimer { timer } = &mut event {
            // The app's clock can be behind the one the timer was asked for at.
            timer.deadline = root.now() + timer.deadline.saturating_duration_since(asked_at);
        }
        super::add_app_update_event(event);
    }
}

thread_local! {
    /// The clock of the headless app running on this thread, for the windows it opens.
    static HELD_NOW: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// A mock window's handle, for [`ApplicationHandle::open_window`].
#[allow(clippy::too_many_arguments)]
fn headless_window_handle(
    window: Box<dyn Window>,
    _gpu_resources: Option<GpuResources>,
    _required_features: wgpu::Features,
    _backends: Option<wgpu::Backends>,
    view_fn: Box<dyn FnOnce(WindowId) -> Box<dyn View>>,
    transparent: bool,
    apply_default_theme: bool,
    font_embolden: FontEmbolden,
    title: String,
    theme: Option<Theme>,
) -> WindowHandle {
    let root = ViewId::new_root();
    if let Some(now) = HELD_NOW.with(Cell::get) {
        root.set_clock(Clock::Held(now));
    }
    set_current_root(root);
    let window: Arc<dyn Window> = Arc::from(window);
    let scale = window.scale_factor();
    let size = window.surface_size().to_logical::<f64>(scale);
    let window_id = window.id();
    WindowHandle::new_headless_on(
        root,
        move || view_fn(window_id),
        window,
        Size::new(size.width, size.height),
        scale,
        false,
        HeadlessConfig {
            apply_default_theme,
            transparent,
            font_embolden,
            title,
            theme,
        },
    )
}

/// The event loop a headless app's handle runs against: it makes mock windows and records
/// what the app asks of the loop.
#[derive(Debug, Default)]
struct HeadlessEventLoop {
    exiting: Cell<bool>,
    control_flow: Cell<ControlFlow>,
    dragged: RefCell<Option<DraggedFiles>>,
}

/// Files that [`HeadlessApp::drop_files`] drags over a window, and what the app asked of them.
#[derive(Debug)]
struct DraggedFiles {
    id: DataTransferId,
    uris: Vec<String>,
    fetched: Option<AsyncRequestSerial>,
    accepted: bool,
}

impl HeadlessEventLoop {
    /// Runs `f` on the files dragged now, if `id` is theirs.
    fn with_dragged<R>(
        &self,
        id: DataTransferId,
        f: impl FnOnce(&mut DraggedFiles) -> R,
    ) -> Result<R, UnknownTransfer> {
        let mut dragged = self.dragged.borrow_mut();
        let files = dragged.as_mut().filter(|files| files.id == id);
        files.map(f).ok_or(UnknownTransfer(id))
    }
}

/// The URIs of dragged files: what a transfer offers, and what it gives when asked.
#[derive(Debug)]
struct Uris(Vec<String>);

impl DataTransfer for Uris {
    fn for_each_available_type<'this>(
        &'this self,
        func: &mut dyn FnMut(&'this dyn TransferType) -> std::ops::ControlFlow<()>,
    ) {
        let _ = func(&TypeHint::UriList);
    }
}

impl TypedData for Uris {
    fn type_(&self) -> &dyn TransferType {
        &TypeHint::UriList
    }
    fn try_read(&self) -> Option<Box<dyn std::io::BufRead>> {
        None
    }
    fn try_as_uris(&self) -> std::io::Result<Vec<String>> {
        Ok(self.0.clone())
    }
    fn try_as_string(&self) -> std::io::Result<String> {
        Err(std::io::Error::other("these are URIs"))
    }
}

impl ActiveEventLoop for HeadlessEventLoop {
    fn create_window(
        &self,
        attributes: WindowAttributes,
    ) -> Result<Box<dyn Window>, CreateWindowError> {
        let window = match attributes.surface_size {
            Some(size) => {
                let size = size.to_physical::<u32>(1.0);
                MockWindow::with_size(size.width, size.height)
            }
            None => MockWindow::new(),
        };
        Ok(Box::new(window.with_title(attributes.title)))
    }
    fn create_proxy(&self) -> EventLoopProxy {
        panic!("a headless app has no event loop proxy")
    }
    fn create_custom_cursor(
        &self,
        _: CustomCursorSource,
    ) -> Result<CustomCursor, CustomCursorError> {
        Err(CustomCursorError::NotSupported)
    }
    fn available_monitors(&self) -> Box<dyn Iterator<Item = MonitorHandle>> {
        Box::new(std::iter::empty())
    }
    fn primary_monitor(&self) -> Option<MonitorHandle> {
        None
    }
    fn listen_device_events(&self, _: DeviceEvents) {}
    fn system_theme(&self) -> Option<Theme> {
        None
    }
    fn set_control_flow(&self, control_flow: ControlFlow) {
        self.control_flow.set(control_flow);
    }
    fn control_flow(&self) -> ControlFlow {
        self.control_flow.get()
    }
    fn exit(&self) {
        self.exiting.set(true);
    }
    fn exiting(&self) -> bool {
        self.exiting.get()
    }
    fn owned_display_handle(&self) -> OwnedDisplayHandle {
        panic!("a headless app has no display")
    }
    fn rwh_06_handle(&self) -> &dyn raw_window_handle::HasDisplayHandle {
        &NoHandle
    }
    fn data_transfer(&self, id: DataTransferId) -> Result<Box<dyn DataTransfer>, UnknownTransfer> {
        self.with_dragged(id, |files| {
            Box::new(Uris(files.uris.clone())) as Box<dyn DataTransfer>
        })
    }
    fn fetch_data_transfer(
        &self,
        id: DataTransferId,
        _: &dyn TransferType,
    ) -> Result<AsyncRequestSerial, FetchError> {
        let serial = AsyncRequestSerial::get();
        self.with_dragged(id, |files| files.fetched = Some(serial))
            .map(|()| serial)
            .map_err(|UnknownTransfer(id)| FetchError::UnknownTransfer(id))
    }
    fn set_valid_dnd_actions(
        &self,
        id: DataTransferId,
        actions: &[DndAction],
    ) -> Result<(), UnknownTransfer> {
        self.with_dragged(id, |files| files.accepted = !actions.is_empty())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::window::Window;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::Duration;

    use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};

    use super::{HeadlessApp, HeadlessEventLoop, MockWindow, set_current_root};
    use crate::Timer;
    use crate::app::menu_bar::Bar;
    use crate::app::{AppUpdateEvent, UserEvent};
    use crate::event::listener;
    use crate::headless::HeadlessHarness;
    use crate::platform::Instant;
    use crate::style::{Background, Transition};
    use crate::view::{HasViewId, ParentView};
    use crate::views::{Decorators, Empty, Stack};
    use crate::window::WindowConfig;
    use crate::{AppConfig, Application};
    use peniko::color::palette::css;
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, ControlFlow};
    use winit::window::{Theme, WindowId};

    fn app() -> Application {
        Application::new_headless(AppConfig::default())
    }

    #[test]
    fn an_app_built_with_two_windows_lists_both_and_opening_one_makes_a_third() {
        let mut app: HeadlessApp = app()
            .open_window(|_| Empty::new(), None)
            .open_window(|_| Empty::new(), None)
            .run_headless();
        assert_eq!(app.windows().len(), 2, "initial windows");
        Window::open(|_| Empty::new(), None);
        app.settle().unwrap();
        assert_eq!(app.windows().len(), 3, "after Window::open");
    }

    /// In a loop of Windows' own, as while a title bar is held, no `about_to_wait` comes.
    #[test]
    fn a_time_asked_for_in_a_message_is_waited_for_with_no_wait_of_the_loops_own() {
        let mut app = app();
        let (sender, receiver) = super::channel();
        app.receiver = receiver;
        #[cfg(target_os = "windows")]
        {
            app.handle.wake_timer = crate::platform::wake_timer::WakeTimer::new(|| {});
        }
        #[cfg(target_os = "windows")]
        let wake_is_set = |app: &Application| app.handle.wake_timer.as_ref().unwrap().is_set();
        let event_loop = HeadlessEventLoop::default();
        let ran = Rc::new(Cell::new(false));
        let run = ran.clone();
        let asked = Instant::now();
        Timer::after(Duration::from_millis(5), move || run.set(true));
        sender.send(UserEvent::AppUpdate).unwrap();
        app.proxy_wake_up(&event_loop);
        let ControlFlow::WaitUntil(due) = event_loop.control_flow() else {
            panic!("{:?}", event_loop.control_flow());
        };
        assert!(due >= asked + Duration::from_millis(5));
        #[cfg(target_os = "windows")]
        assert!(wake_is_set(&app));
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        app.proxy_wake_up(&event_loop);
        assert!(ran.get());
        assert_eq!(event_loop.control_flow(), ControlFlow::Wait);
        #[cfg(target_os = "windows")]
        assert!(!wake_is_set(&app), "no timer runs in an app at rest");
    }

    #[test]
    fn a_timer_of_zero_that_starts_itself_again_ends_a_settle_with_an_error() {
        fn again() {
            Timer::after(Duration::ZERO, again);
        }
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut app = app().open_window(|_| Empty::new(), None).run_headless();
            again();
            let error = app.settle_within(Duration::from_millis(50)).unwrap_err();
            let _ = done.send(error.to_string());
        });
        let error = wait.recv_timeout(Duration::from_secs(60)).unwrap();
        assert!(error.contains("timers due"), "{error}");
    }

    #[test]
    fn a_timer_of_zero_that_starts_itself_again_ends_advance_clock_with_a_message() {
        fn again() {
            Timer::after(Duration::ZERO, again);
        }
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut app = app().open_window(|_| Empty::new(), None).run_headless();
            again();
            let message = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                app.advance_clock(Duration::from_millis(50));
            }))
            .err()
            .map(|payload| {
                payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_default()
            })
            .unwrap_or_default();
            let _ = done.send(message);
        });
        let message = wait.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(message.contains("without the clock moving"), "{message}");
    }

    /// Its event loop takes the clicks and the close button only between two of its turns.
    #[test]
    fn a_turn_of_the_event_loop_ends_with_a_window_that_does_not_come_to_rest() {
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let turns = Rc::new(Cell::new(0));
            let heard = turns.clone();
            let start = Rc::new(Cell::new(None));
            let first = start.clone();
            let mut headless = app()
                .open_window(
                    move |_| {
                        let field = || Empty::new().style(|s| s.size(20., 20.).focusable());
                        let (a, b) = (field(), field());
                        let (a_id, b_id) = (a.view_id(), b.view_id());
                        let a = a.on_event_cont(listener::FocusGained, move |_, _| {
                            heard.set(heard.get() + 1);
                            b_id.request_focus();
                        });
                        let b = b.on_event_cont(listener::FocusGained, move |_, _| {
                            a_id.request_focus();
                        });
                        first.set(Some(a_id));
                        Stack::new().children((a, b))
                    },
                    None,
                )
                .run_headless();
            let mut app = app();
            std::mem::swap(&mut app.handle, &mut headless.handle);
            std::mem::swap(&mut app.receiver, &mut headless.receiver);
            start.get().unwrap().request_focus();
            Application::request_update();
            for _ in 0..2 {
                let before = turns.get();
                app.proxy_wake_up(&headless.event_loop);
                assert!(turns.get() > before, "it goes on in the next turn");
            }
            std::mem::swap(&mut app.handle, &mut headless.handle);
            std::mem::swap(&mut app.receiver, &mut headless.receiver);
            done.send(()).unwrap();
        });
        assert_eq!(wait.recv_timeout(Duration::from_secs(60)), Ok(()));
    }

    #[test]
    fn close_window_closes_one_and_runs_its_views_cleanup() {
        let cleaned = Rc::new(Cell::new(false));
        let mut app = app()
            .open_window(
                {
                    let cleaned = cleaned.clone();
                    move |_| Empty::new().on_cleanup(move || cleaned.set(true))
                },
                None,
            )
            .open_window(|_| Empty::new(), None)
            .run_headless();
        let first = app.windows()[0];
        Window::from(first).close();
        app.settle().unwrap();
        assert_eq!(
            (app.windows().contains(&first), cleaned.get()),
            (false, true)
        );
    }

    /// An app with two windows, and the count of `WindowClosed` events their views got.
    fn app_counting_closed() -> (HeadlessApp, Rc<Cell<u32>>) {
        let closed = Rc::new(Cell::new(0));
        let view = |closed: Rc<Cell<u32>>| {
            move |_: Window| {
                Empty::new().on_event_cont(crate::event::listener::WindowClosed, move |_, _| {
                    closed.set(closed.get() + 1);
                    Window::open(|_| Empty::new(), None);
                })
            }
        };
        let app = app()
            .open_window(view(closed.clone()), None)
            .open_window(view(closed.clone()), None)
            .run_headless();
        (app, closed)
    }

    #[test]
    fn dropping_an_app_closes_each_window_it_holds_and_leaves_nothing_behind() {
        let (mut app, closed) = app_counting_closed();
        Window::from(app.windows()[0]).close();
        app.pump();
        assert_eq!(closed.get(), 1, "the window closed before the drop");
        drop(app);
        assert_eq!(closed.get(), 2, "with the one the drop closed");
        assert_eq!(
            crate::window::current::current_root(),
            None,
            "the current view"
        );
        assert!(
            super::APP_UPDATE_EVENTS.with_borrow(Vec::is_empty),
            "the windows the listeners asked for are not left for the next app"
        );
    }

    #[test]
    fn an_app_dropped_during_a_panic_runs_no_window_closed_listener() {
        let (app, closed) = app_counting_closed();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _app = app;
            panic!("the test's own panic");
        }));
        assert!(panicked.is_err());
        assert_eq!(closed.get(), 0);
    }

    /// An app with one window, on a canvas whose paint adds to the count.
    fn app_counting_paints() -> (HeadlessApp, Rc<Cell<u32>>) {
        let paints = Rc::new(Cell::new(0));
        let seen = paints.clone();
        let app = app()
            .open_window(
                move |_| {
                    crate::views::Canvas::new(move |_, _| seen.set(seen.get() + 1))
                        .style(|s| s.size_full())
                },
                None,
            )
            .run_headless();
        (app, paints)
    }

    #[test]
    fn settling_an_app_paints_its_window_once() {
        let (mut app, paints) = app_counting_paints();
        app.settle().unwrap();
        let first = paints.get();
        assert!(first > 0, "the first settle painted no frame");
        app.settle().unwrap();
        assert_eq!(paints.get(), first, "nothing changed");
    }

    #[test]
    fn each_event_sent_to_an_apps_window_paints_what_it_changes() {
        let (mut app, paints) = app_counting_paints();
        app.settle().unwrap();
        for width in [300, 400] {
            let before = paints.get();
            app.send_window_event(
                app.windows()[0],
                winit::event::WindowEvent::SurfaceResized(winit::dpi::PhysicalSize::new(
                    width, 200,
                )),
            );
            assert_eq!(paints.get(), before + 1, "a resize to {width}");
        }
    }

    #[test]
    fn a_change_deferred_past_an_events_first_frame_is_painted_by_the_same_call() {
        use crate::event::listener;
        let changed = Rc::new(Cell::new(false));
        let painted = Rc::new(Cell::new(false));
        let mut app = app()
            .open_window(
                {
                    let (changed, painted) = (changed.clone(), painted.clone());
                    move |_| {
                        let seen = changed.clone();
                        let view = crate::views::Canvas::new(move |_, _| painted.set(seen.get()));
                        let id = crate::View::id(&view);
                        view.style(|s| s.size_full()).on_event_cont(
                            listener::WindowResized,
                            move |_, _| {
                                id.request_paint();
                                let changed = changed.clone();
                                Timer::after(Duration::ZERO, move || {
                                    changed.set(true);
                                    id.request_paint();
                                });
                            },
                        )
                    }
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        changed.set(false);
        app.send_window_event(
            app.windows()[0],
            winit::event::WindowEvent::SurfaceResized(winit::dpi::PhysicalSize::new(300, 200)),
        );
        assert!(changed.get(), "the deferred change ran");
        assert!(painted.get(), "the last frame shows it");
    }

    /// A settled app with one window whose paint panics once the window has been resized or
    /// pressed in.
    fn app_whose_paint_panics_after_an_event() -> HeadlessApp {
        use crate::event::listener;
        let mut app = app()
            .open_window(
                |_| {
                    let armed = Rc::new(Cell::new(false));
                    let (by_resize, by_press) = (armed.clone(), armed.clone());
                    let view = crate::views::Canvas::new(move |_, _| {
                        assert!(!armed.get(), "the view's paint ran");
                    });
                    let id = crate::View::id(&view);
                    view.style(|s| s.size_full())
                        .on_event_cont(listener::WindowResized, move |_, _| {
                            by_resize.set(true);
                            id.request_paint();
                        })
                        .on_event_cont(listener::PointerDown, move |_, _| {
                            by_press.set(true);
                            id.request_paint();
                        })
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        app
    }

    #[test]
    #[should_panic(expected = "the view's paint ran")]
    fn a_crash_in_a_views_paint_fails_an_app_that_only_sends_a_window_event() {
        let mut app = app_whose_paint_panics_after_an_event();
        app.send_window_event(
            app.windows()[0],
            winit::event::WindowEvent::SurfaceResized(winit::dpi::PhysicalSize::new(300, 200)),
        );
    }

    #[test]
    #[should_panic(expected = "the view's paint ran")]
    fn a_crash_in_a_views_paint_fails_an_app_that_only_serves_automation_input() {
        use crate::automation::{AutomationHandle, SyntheticButton, SyntheticInput};
        let mut app = app_whose_paint_panics_after_an_event();
        let handle = AutomationHandle::new();
        let (window, sender) = (app.windows()[0], handle.clone());
        std::thread::spawn(move || {
            let input = SyntheticInput::Click {
                point: crate::kurbo::Point::new(5.0, 5.0),
                button: SyntheticButton::Primary,
                modifiers: ui_events::keyboard::Modifiers::empty(),
            };
            drop(sender.input(window, input));
        })
        .join()
        .unwrap();
        app.handle.serve_automation(&app.event_loop);
    }

    #[test]
    #[should_panic(expected = "the view's paint ran")]
    fn a_crash_in_a_views_paint_fails_an_app_that_only_settles() {
        let mut app = app()
            .open_window(
                |_| {
                    crate::views::Canvas::new(|_, _| panic!("the view's paint ran"))
                        .style(|s| s.size_full())
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
    }

    #[test]
    fn a_timer_fires_within_settle_once_the_clock_reaches_it_and_not_before() {
        let fired = Rc::new(Cell::new(false));
        let mut app = app()
            .open_window(
                {
                    let fired = fired.clone();
                    move |_| {
                        Timer::after(Duration::from_secs(1), move || fired.set(true));
                        Empty::new()
                    }
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        app.advance_clock(Duration::from_millis(999));
        app.settle().unwrap();
        assert!(!fired.get(), "fired before its time");
        app.advance_clock(Duration::from_millis(1));
        app.settle().unwrap();
        assert!(fired.get(), "not fired at its time");
    }

    #[test]
    fn a_timer_due_on_the_held_clock_fires_however_far_it_is_from_the_wall_clock() {
        let fired = Rc::new(Cell::new(false));
        let mut app = app()
            .open_window(
                {
                    let fired = fired.clone();
                    move |_| {
                        Timer::after(Duration::from_secs(3600), move || fired.set(true));
                        Empty::new()
                    }
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        app.advance_clock(Duration::from_secs(3600));
        let settled = app.settle_within(Duration::from_secs(1));
        assert!(
            settled.is_ok() && fired.get(),
            "an hour's timer after the clock moved an hour: settle {settled:?}, fired {}",
            fired.get()
        );
    }

    /// One recorded key event: `true` for a key down.
    pub(crate) type Seen = Vec<(bool, crate::event::KeyEvent)>;

    fn key(
        code: winit::keyboard::KeyCode,
        logical_key: winit::keyboard::Key,
        key_without_modifiers: winit::keyboard::Key,
        state: winit::event::ElementState,
        repeat: bool,
    ) -> winit::event::WindowEvent {
        let text = match &logical_key {
            winit::keyboard::Key::Character(c) => Some(c.clone()),
            _ => None,
        };
        winit::event::WindowEvent::KeyboardInput {
            device_id: None,
            event: winit::event::KeyEvent {
                physical_key: winit::keyboard::PhysicalKey::Code(code),
                logical_key,
                text: text.clone(),
                location: winit::keyboard::KeyLocation::Standard,
                state,
                repeat,
                text_with_all_modifiers: text,
                key_without_modifiers,
            },
            is_synthetic: false,
        }
    }

    fn mods(state: winit::keyboard::ModifiersState) -> winit::event::WindowEvent {
        winit::event::WindowEvent::ModifiersChanged(winit::event::Modifiers::new(
            state,
            winit::keyboard::ModifiersKeys::empty(),
        ))
    }

    fn ch(c: &str) -> winit::keyboard::Key {
        winit::keyboard::Key::Character(c.into())
    }

    /// The key input table: each row is the winit events one window receives.
    fn key_table() -> Vec<(&'static str, Vec<winit::event::WindowEvent>)> {
        use winit::event::ElementState::{Pressed, Released};
        use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey};
        vec![
            (
                "plain letter",
                vec![
                    key(KeyCode::KeyA, ch("a"), ch("a"), Pressed, false),
                    key(KeyCode::KeyA, ch("a"), ch("a"), Released, false),
                ],
            ),
            (
                "Shift",
                vec![
                    key(
                        KeyCode::ShiftLeft,
                        Key::Named(NamedKey::Shift),
                        Key::Named(NamedKey::Shift),
                        Pressed,
                        false,
                    ),
                    mods(ModifiersState::SHIFT),
                    key(KeyCode::KeyA, ch("A"), ch("a"), Pressed, false),
                    key(KeyCode::KeyA, ch("A"), ch("a"), Released, false),
                    key(
                        KeyCode::ShiftLeft,
                        Key::Named(NamedKey::Shift),
                        Key::Named(NamedKey::Shift),
                        Released,
                        false,
                    ),
                    mods(ModifiersState::empty()),
                ],
            ),
            (
                "AltGr",
                vec![
                    mods(ModifiersState::CONTROL | ModifiersState::ALT),
                    key(KeyCode::KeyQ, ch("@"), ch("q"), Pressed, false),
                    key(KeyCode::KeyQ, ch("@"), ch("q"), Released, false),
                    mods(ModifiersState::empty()),
                ],
            ),
            (
                "macOS Option dead key then a letter",
                vec![
                    mods(ModifiersState::ALT),
                    key(
                        KeyCode::KeyE,
                        Key::Dead(Some('\u{b4}')),
                        ch("e"),
                        Pressed,
                        false,
                    ),
                    key(
                        KeyCode::KeyE,
                        Key::Dead(Some('\u{b4}')),
                        ch("e"),
                        Released,
                        false,
                    ),
                    mods(ModifiersState::empty()),
                    key(KeyCode::KeyE, ch("\u{e9}"), ch("e"), Pressed, false),
                    key(KeyCode::KeyE, ch("e"), ch("e"), Released, false),
                ],
            ),
            (
                "Cmd shortcut",
                vec![
                    mods(ModifiersState::META),
                    key(KeyCode::KeyC, ch("c"), ch("c"), Pressed, false),
                    key(KeyCode::KeyC, ch("c"), ch("c"), Released, false),
                    mods(ModifiersState::empty()),
                ],
            ),
            (
                "repeat",
                vec![
                    key(KeyCode::KeyA, ch("a"), ch("a"), Pressed, false),
                    key(KeyCode::KeyA, ch("a"), ch("a"), Pressed, true),
                    key(KeyCode::KeyA, ch("a"), ch("a"), Pressed, true),
                    key(KeyCode::KeyA, ch("a"), ch("a"), Released, false),
                ],
            ),
            (
                "modifier change on its own",
                vec![mods(ModifiersState::CONTROL), mods(ModifiersState::empty())],
            ),
        ]
    }

    /// What the app handle's translation gives a real window for `events`.
    pub(crate) fn translated(events: &[winit::event::WindowEvent]) -> Seen {
        let mut reducer = ui_events_winit::WindowEventReducer::default();
        events
            .iter()
            .filter_map(|event| match reducer.reduce(1.0, event) {
                Some(ui_events_winit::WindowEventTranslation::Keyboard(ke)) => {
                    let down = ke.state == ui_events::keyboard::KeyState::Down;
                    crate::app::handle::key_event_from_winit(ke, event).map(|e| (down, e))
                }
                _ => None,
            })
            .collect()
    }

    /// What a focused view in a headless app receives for `events`.
    fn received(events: Vec<winit::event::WindowEvent>) -> Seen {
        use crate::event::listener;
        use crate::style::Style;
        use crate::view::HasViewId;
        let seen: Rc<std::cell::RefCell<Seen>> = Default::default();
        let mut app = app()
            .open_window(
                {
                    let seen = seen.clone();
                    move |_| {
                        let down = seen.clone();
                        let up = seen.clone();
                        let view = Empty::new()
                            .style(|s: Style| s.size(100.0, 100.0).focusable())
                            .on_event_stop(listener::KeyDown, move |_, e| {
                                down.borrow_mut().push((true, e.clone()))
                            })
                            .on_event_stop(listener::KeyUp, move |_, e| {
                                up.borrow_mut().push((false, e.clone()))
                            });
                        view.view_id().request_focus();
                        view
                    }
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        let window = app.windows()[0];
        for event in events {
            app.send_window_event(window, event);
        }
        app.settle().unwrap();
        seen.take()
    }

    #[test]
    fn a_view_receives_the_key_events_a_real_window_translates() {
        for (row, events) in key_table() {
            let expected = translated(&events);
            assert_eq!(
                expected.is_empty(),
                row == "modifier change on its own",
                "row {row} translates to {expected:?}"
            );
            assert_eq!(received(events), expected, "row: {row}");
        }
    }

    fn pointer(state: Option<winit::event::ElementState>) -> winit::event::WindowEvent {
        match state {
            None => winit::event::WindowEvent::PointerMoved {
                device_id: None,
                position: (10.0, 10.0).into(),
                primary: true,
                source: winit::event::PointerSource::Mouse,
            },
            Some(state) => winit::event::WindowEvent::PointerButton {
                device_id: None,
                state,
                position: (10.0, 10.0).into(),
                primary: true,
                button: winit::event::ButtonSource::Mouse(winit::event::MouseButton::Left),
                is_macos_activation_click: false,
            },
        }
    }

    #[test]
    fn a_click_can_open_a_window() {
        let mut app = app()
            .open_window(
                |_| {
                    Empty::new()
                        .style(|s| s.size(100.0, 100.0))
                        .on_click(|_| Window::open(|_| Empty::new(), None))
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        let window = app.windows()[0];
        for state in [
            None,
            Some(winit::event::ElementState::Pressed),
            Some(winit::event::ElementState::Released),
        ] {
            app.send_window_event(window, pointer(state));
        }
        app.settle().unwrap();
        assert_eq!(app.windows().len(), 2);
    }

    /// An app whose one window counts its close requests, and prevents the close if `keep`.
    fn close_request(keep: bool) -> (Vec<WindowId>, usize) {
        use crate::event::{EventPropagation, listener};
        let requests = Rc::new(Cell::new(0));
        let mut app = app()
            .open_window(
                {
                    let requests = requests.clone();
                    move |_| {
                        Empty::new().on_event(listener::WindowCloseRequested, move |cx, _| {
                            requests.set(requests.get() + 1);
                            if keep {
                                cx.prevent_default();
                            }
                            EventPropagation::Continue
                        })
                    }
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        let window = app.windows()[0];
        app.send_window_event(window, winit::event::WindowEvent::CloseRequested);
        app.settle().unwrap();
        (app.windows(), requests.get())
    }

    fn exited_after_closing_its_window(exit_on_close: bool) -> bool {
        let mut app = Application::new_headless(AppConfig::default().exit_on_close(exit_on_close))
            .open_window(|_| Empty::new(), None)
            .run_headless();
        app.settle().unwrap();
        let window = app.windows()[0];
        app.send_window_event(window, winit::event::WindowEvent::CloseRequested);
        app.settle().unwrap();
        app.exited()
    }

    /// An app with one window and a listener that records, at each `WillTerminate`, whether the
    /// window's view is still there (its cleanup has not run).
    fn recording_app(exit_on_close: bool) -> (HeadlessApp, Rc<std::cell::RefCell<Vec<bool>>>) {
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let cleaned = Rc::new(Cell::new(false));
        let app = Application::new_headless(AppConfig::default().exit_on_close(exit_on_close))
            .on_event({
                let (seen, cleaned) = (seen.clone(), cleaned.clone());
                move |event| {
                    if let crate::AppEvent::WillTerminate = event {
                        seen.borrow_mut().push(!cleaned.get());
                    }
                }
            })
            .open_window(
                move |_| {
                    let cleaned = cleaned.clone();
                    Empty::new().on_cleanup(move || cleaned.set(true))
                },
                None,
            )
            .run_headless();
        (app, seen)
    }

    #[test]
    fn quitting_sends_will_terminate_once_while_the_window_lives() {
        let (mut app, seen) = recording_app(true);
        app.settle().unwrap();
        Application::quit();
        Application::quit();
        app.settle().unwrap();
        assert!(app.exited(), "the app exited");
        assert_eq!(
            *seen.borrow(),
            [true],
            "WillTerminate sent by Application::quit, with the window's view there"
        );
        assert!(app.windows().is_empty(), "the quit closed the window");
        app.advance_clock(std::time::Duration::from_secs(1));
        Application::quit();
        app.settle().unwrap();
        assert_eq!(*seen.borrow(), [true], "and nothing sends it again");
    }

    type Log = Rc<RefCell<Vec<String>>>;

    /// A window's view that logs its close and its cleanup, reading a signal of its own and
    /// writing one of the app's, and asks for all it can while it goes.
    fn asks_as_it_goes(name: &'static str, log: &Log, of_app: RwSignal<u32>) -> Empty {
        let own = RwSignal::new(0);
        let ask = {
            let log = log.clone();
            move || {
                let never = |what: &'static str| {
                    let log = log.clone();
                    move || log.borrow_mut().push(format!("{what} asked for by {name}"))
                };
                let (timer, window) = (never("timer"), never("window"));
                Timer::after(Duration::ZERO, timer);
                Window::open(
                    move |_| {
                        window();
                        Empty::new()
                    },
                    None,
                );
                Window::current().set_title("too late");
                Application::quit();
                Application::reopen();
            }
        };
        let (closed, cleaned) = (log.clone(), log.clone());
        let ask_too = ask.clone();
        Empty::new()
            .on_event_cont(crate::event::listener::WindowCloseRequested, |_, _| {
                panic!("a quit asks nobody")
            })
            .on_event_cont(crate::event::listener::WindowClosed, move |_, _| {
                own.set(1);
                closed.borrow_mut().push(format!("{name} closed"));
                ask();
            })
            .on_cleanup(move || {
                own.update(|n| *n += 1);
                of_app.update(|n| *n += 1);
                let (own, of_app) = (own.get_untracked(), of_app.get_untracked());
                cleaned
                    .borrow_mut()
                    .push(format!("{name} cleaned {own} {of_app}"));
                ask_too();
            })
    }

    /// Asks for a timer and a window, tells the current window something, and quits.
    fn quit_with_things_waiting(log: &Log) {
        let never = |what: &'static str| {
            let log = log.clone();
            move || log.borrow_mut().push(format!("{what} that waited"))
        };
        for quit in [Application::quit as fn(), || {}] {
            let (timer, window) = (never("timer"), never("window"));
            Timer::after(Duration::from_millis(5), timer);
            Window::open(
                move |_| {
                    window();
                    Empty::new()
                },
                None,
            );
            Window::current().set_title("too late");
            quit();
        }
    }

    const ON_QUIT: [&str; 7] = [
        "terminate",
        "a closed",
        "a cleaned 2 1",
        "b closed",
        "b cleaned 2 2",
        "c closed",
        "c cleaned 2 3",
    ];

    #[test]
    fn quitting_closes_the_windows_in_order_and_does_nothing_asked_since() {
        let log = Log::default();
        let of_app = RwSignal::new(0);
        let heard = log.clone();
        let mut app = Application::new_headless(AppConfig::default()).on_event(move |event| {
            heard.borrow_mut().push(match event {
                crate::AppEvent::WillTerminate => "terminate".into(),
                crate::AppEvent::Reopen { .. } => "reopen".into(),
            });
            Timer::after(Duration::ZERO, || panic!("asked for by the listener"));
        });
        for name in ["a", "b", "c"] {
            let log = log.clone();
            app = app.open_window(move |_| asks_as_it_goes(name, &log, of_app), None);
        }
        let mut app = app.run_headless();
        app.settle().unwrap();
        let windows = app.windows();
        let mocks: Vec<_> = windows
            .iter()
            .map(|window| app.window_mut(*window).unwrap().window.clone())
            .collect();
        let l = log.clone();
        let root = app.window_mut(windows[1]).unwrap().id;
        set_current_root(root);
        Timer::after(Duration::ZERO, move || quit_with_things_waiting(&l));
        app.settle().unwrap();
        assert_eq!(*log.borrow(), ON_QUIT);
        assert!(app.exited());
        assert_eq!(app.windows(), []);
        for mock in mocks {
            let told = mock.cast_ref::<MockWindow>().unwrap().take_told();
            assert!(!told.contains(&"title too late".into()), "{told:?}");
        }
        Window::open(|_| -> Empty { panic!("the app has quit") }, None);
        app.advance_clock(Duration::from_secs(1));
        app.settle().unwrap();
        assert_eq!(*log.borrow(), ON_QUIT);
        assert_eq!(app.windows(), []);
    }

    #[test]
    fn nothing_that_waits_with_what_quits_is_done() {
        let log = Log::default();
        let quits = |what: &'static str| {
            let log = log.clone();
            move || {
                log.borrow_mut().push(what.into());
                Application::quit();
            }
        };
        let window = |app: Application, quits: Box<dyn Fn()>| {
            app.open_window(
                move |_| {
                    quits();
                    Empty::new()
                },
                None,
            )
        };
        let new = || Application::new_headless(AppConfig::default());
        for name in ["timer", "window", "window given"] {
            let mut app = new();
            if name == "window given" {
                app = window(app, Box::new(quits(name)));
                app = window(app, Box::new(quits(name)));
            } else {
                app = window(app, Box::new(|| {}));
            }
            let mut app = app.run_headless();
            app.settle().unwrap();
            for _ in 0..5 {
                let quits = quits(name);
                match name {
                    "timer" => _ = Timer::after(Duration::ZERO, quits),
                    "window" => Window::open(
                        move |_| {
                            quits();
                            Empty::new()
                        },
                        None,
                    ),
                    _ => {}
                }
            }
            app.settle().unwrap();
            assert_eq!(log.take(), [name]);
            assert!(app.exited(), "{name}");
            assert_eq!(app.windows(), [], "{name}");
        }
    }

    #[test]
    fn an_app_that_quits_settles_with_effects_left_to_run() {
        use floem_reactive::{Effect, SignalUpdate, SyncRwSignal};
        let shared = SyncRwSignal::new_sync(0);
        let seen = Rc::new(Cell::new(0));
        let s = seen.clone();
        Effect::new(move |_| s.set(shared.get()));
        let mut app = Application::new_headless(AppConfig::default())
            .open_window(
                move |_| {
                    Empty::new().on_cleanup(move || {
                        std::thread::spawn(move || shared.set(1)).join().unwrap();
                    })
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        Application::quit();
        app.settle().unwrap();
        assert!(app.exited());
        assert_eq!(seen.get(), 1);
    }

    #[test]
    fn a_quit_ends_an_app_that_stays_open_with_no_window() {
        let config = AppConfig::default().exit_on_close(false);
        let mut app = Application::new_headless(config)
            .open_window(|_| Empty::new(), None)
            .run_headless();
        app.settle().unwrap();
        Window::from(app.windows()[0]).close();
        app.settle().unwrap();
        assert!(!app.exited());
        Application::quit();
        app.settle().unwrap();
        assert!(app.exited());
    }

    #[test]
    fn a_window_told_to_close_after_one_that_quits_opens_goes_with_the_app() {
        let log = Log::default();
        let heard = log.clone();
        let closed = log.clone();
        let mut app = Application::new_headless(AppConfig::default())
            .on_event(move |_| heard.borrow_mut().push("terminate".into()))
            .open_window(
                move |_| {
                    Empty::new().on_event_cont(crate::event::listener::WindowClosed, move |_, _| {
                        closed.borrow_mut().push("closed".into())
                    })
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        Window::open(
            |_| {
                Application::quit();
                Empty::new()
            },
            None,
        );
        Window::from(app.windows()[0]).close();
        app.settle().unwrap();
        assert_eq!(*log.borrow(), ["terminate", "closed"]);
    }

    #[test]
    fn a_window_takes_no_event_once_the_app_is_asked_to_quit() {
        let mut app = Application::new_headless(AppConfig::default())
            .open_window(
                |_| {
                    let requested = crate::event::listener::WindowCloseRequested;
                    Empty::new().on_event_stop(requested, |_, _| panic!("the app is quitting"))
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        let window = app.windows()[0];
        Application::quit();
        app.send_window_event(window, winit::event::WindowEvent::CloseRequested);
        assert!(app.exited());
    }

    #[test]
    fn a_timer_that_waited_when_the_harnesses_quit_does_not_fire_and_a_later_ones_does() {
        use crate::headless::{HeadlessHarness, TestRoot};
        let log = Log::default();
        let second = Duration::from_secs(1);
        // Kept, so that each harness joins the app the one before quit.
        let mut closed = Vec::new();
        for (name, due_before_the_quit) in [("a", false), ("b", true), ("c", false)] {
            let mut harness = HeadlessHarness::new(TestRoot::new(), Empty::new());
            let fired = log.clone();
            let ask = |what: &'static str| {
                let fired = fired.clone();
                Timer::after(second, move || {
                    fired.borrow_mut().push(format!("{what} of {name}"))
                });
            };
            ask("first");
            harness.settle().unwrap();
            harness.advance_clock(second);
            harness.settle().unwrap();
            assert_eq!(log.take(), [format!("first of {name}")]);
            ask("second");
            harness.settle().unwrap();
            Application::quit();
            if due_before_the_quit {
                harness.advance_clock(second);
            }
            harness.settle().unwrap();
            assert!(harness.is_window_closed(), "{name}");
            harness.advance_clock(second);
            harness.settle().unwrap();
            assert!(log.borrow().is_empty(), "{log:?}");
            closed.push(harness);
        }
    }

    #[test]
    fn quitting_closes_the_harnesses_windows_as_it_does_an_apps() {
        use crate::headless::{HeadlessHarness, TestRoot};
        let log = Log::default();
        let of_app = RwSignal::new(0);
        let mut harnesses: Vec<HeadlessHarness> = ["a", "b", "c"]
            .map(|name| {
                let root = TestRoot::new();
                HeadlessHarness::new(root, asks_as_it_goes(name, &log, of_app))
            })
            .into();
        let l = log.clone();
        set_current_root(harnesses[1].root_id());
        Timer::after(Duration::ZERO, move || quit_with_things_waiting(&l));
        harnesses[0].settle().unwrap();
        // The harnesses' app has no listener to hear `WillTerminate`.
        assert_eq!(*log.borrow(), ON_QUIT[1..]);
        harnesses[0].advance_clock(Duration::from_secs(1));
        harnesses[0].settle().unwrap();
        assert_eq!(*log.borrow(), ON_QUIT[1..]);
        assert!(harnesses.iter().all(HeadlessHarness::is_window_closed));
    }

    fn end_by_macos(app: &HeadlessApp) {
        app.handle.listener.hear_the_system();
        crate::app::ended_by_system();
    }

    #[test]
    fn what_the_app_event_listener_holds_is_dropped_with_the_app() {
        let held = Rc::new(());
        let of_listener = held.clone();
        let app = Application::new_headless(AppConfig::default()).on_event(move |_| {
            let _ = &of_listener;
        });
        let app = app.run_headless();
        end_by_macos(&app);
        assert_eq!(Rc::strong_count(&held), 2);
        drop(app);
        assert_eq!(Rc::strong_count(&held), 1);
        crate::app::ended_by_system();
    }

    /// An app with the windows a and b that macOS ends, as it does: winit closes one by one.
    /// `at_the_end` runs in the listener. Returns what was heard.
    fn ended_by_macos(at_the_end: impl Fn() + 'static) -> Vec<String> {
        let log = Log::default();
        let heard = log.clone();
        let mut app = Application::new_headless(AppConfig::default().exit_on_close(false))
            .on_event(move |event| {
                if let crate::AppEvent::WillTerminate = event {
                    heard.borrow_mut().push("terminate".into());
                    at_the_end();
                }
            });
        for name in ["a", "b"] {
            let log = log.clone();
            app = app.open_window(
                move |_| {
                    let (closed, cleaned) = (log.clone(), log.clone());
                    Empty::new()
                        .on_event_cont(listener::WindowClosed, move |_, _| {
                            closed.borrow_mut().push(format!("{name} closed"));
                        })
                        .on_cleanup(move || cleaned.borrow_mut().push(format!("{name} cleaned")))
                },
                None,
            );
        }
        let mut app = app.run_headless();
        app.settle().unwrap();
        end_by_macos(&app);
        for window in app.windows() {
            app.send_window_event(window, winit::event::WindowEvent::Destroyed);
        }
        log.take()
    }

    const ENDED: [&str; 5] = [
        "terminate",
        "a closed",
        "a cleaned",
        "b closed",
        "b cleaned",
    ];

    #[test]
    fn an_app_that_macos_ends_hears_will_terminate_once_before_its_windows_close() {
        assert_eq!(ended_by_macos(|| {}), ENDED);
    }

    #[test]
    fn an_app_with_no_window_that_macos_ends_hears_will_terminate_once() {
        let seen = Rc::new(Cell::new(0));
        let heard = seen.clone();
        let app = app_that_stays().on_event(move |event| {
            if let crate::AppEvent::WillTerminate = event {
                heard.set(heard.get() + 1);
            }
        });
        let mut app = app.run_headless();
        app.settle().unwrap();
        assert_eq!(seen.get(), 0);
        end_by_macos(&app);
        assert_eq!(seen.get(), 1);
        end_by_macos(&app);
        assert_eq!(seen.get(), 1, "when it is asked again");
    }

    #[test]
    fn a_window_asked_for_as_macos_ends_the_app_changes_nothing_for_the_others() {
        let opens = || {
            Window::open(|_| Empty::new(), None);
        };
        assert_eq!(ended_by_macos(opens), ENDED);
        assert_eq!(ended_by_macos(Application::quit), ENDED);
        let closes = || Window::current().close();
        assert_eq!(ended_by_macos(closes), ENDED);
    }

    #[test]
    fn closing_a_closed_window_again_sends_no_will_terminate_while_another_is_open() {
        let seen = Rc::new(Cell::new(0));
        let mut app = Application::new_headless(AppConfig::default().exit_on_close(true))
            .on_event({
                let seen = seen.clone();
                move |event| {
                    if let crate::AppEvent::WillTerminate = event {
                        seen.set(seen.get() + 1);
                    }
                }
            })
            .open_window(|_| Empty::new(), None)
            .open_window(|_| Empty::new(), None)
            .run_headless();
        app.settle().unwrap();
        let first = app.windows()[0];
        Window::from(first).close();
        app.settle().unwrap();
        Window::from(first).close();
        app.settle().unwrap();
        assert_eq!(
            (app.windows().len(), seen.get()),
            (1, 0),
            "(windows left, WillTerminate sent)"
        );
    }

    #[test]
    fn closing_the_last_window_sends_will_terminate_as_exit_on_close_says() {
        for (exit_on_close, expected) in [(true, vec![true]), (false, vec![])] {
            let (mut app, seen) = recording_app(exit_on_close);
            app.settle().unwrap();
            let window = app.windows()[0];
            app.send_window_event(window, winit::event::WindowEvent::CloseRequested);
            app.settle().unwrap();
            assert_eq!(
                *seen.borrow(),
                expected,
                "WillTerminate with exit_on_close {exit_on_close}"
            );
        }
    }

    #[test]
    fn what_a_window_view_function_makes_ends_with_the_window() {
        use floem_reactive::{RwSignal, SignalGet};
        let made: Rc<Cell<Option<RwSignal<u32>>>> = Rc::new(Cell::new(None));
        let mut app = Application::new_headless(AppConfig::default().exit_on_close(false))
            .open_window(
                {
                    let made = made.clone();
                    move |_| {
                        made.set(Some(RwSignal::new(7)));
                        Empty::new()
                    }
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        let signal = made.get().unwrap();
        assert_eq!(
            signal.try_get_untracked(),
            Some(7),
            "while the window is open"
        );
        let window = app.windows()[0];
        app.send_window_event(window, winit::event::WindowEvent::CloseRequested);
        app.settle().unwrap();
        assert_eq!(signal.try_get_untracked(), None, "after the window closed");
    }

    #[test]
    fn closing_the_last_window_ends_the_app_as_its_exit_on_close_says() {
        assert!(exited_after_closing_its_window(true));
        assert!(!exited_after_closing_its_window(false));
    }

    #[test]
    fn a_close_request_runs_the_close_handlers_and_closes_the_window() {
        assert_eq!(close_request(false), (vec![], 1));
    }

    #[test]
    fn a_close_request_a_handler_prevents_leaves_the_window_open() {
        let (windows, requests) = close_request(true);
        assert_eq!((windows.len(), requests), (1, 1));
    }

    type AppJob = Box<dyn FnOnce(&mut HeadlessApp) + Send>;

    /// A headless app running on its own thread, which runs the jobs it is sent in order.
    struct AppThread {
        jobs: std::sync::mpsc::Sender<AppJob>,
        thread: std::thread::JoinHandle<()>,
    }

    impl AppThread {
        /// Starts an app with one empty window and an automation handle for it.
        fn start() -> (Self, crate::automation::AutomationHandle) {
            Self::start_with(|| app().open_window(|_| Empty::new(), None).run_headless())
        }

        /// Starts the app `build` makes on its own thread, and an automation handle for it.
        fn start_with(
            build: impl FnOnce() -> HeadlessApp + Send + 'static,
        ) -> (Self, crate::automation::AutomationHandle) {
            let (jobs, receiver) = std::sync::mpsc::channel::<AppJob>();
            let (handle_sender, handle) = std::sync::mpsc::channel();
            let thread = std::thread::spawn(move || {
                let mut app = build();
                handle_sender
                    .send(crate::automation::AutomationHandle::new())
                    .unwrap();
                for job in receiver {
                    job(&mut app);
                }
            });
            let handle = handle.recv().expect("the app started");
            (Self { jobs, thread }, handle)
        }

        /// Runs `job` with the app on its thread and waits for it.
        fn run<T: Send + 'static>(
            &self,
            job: impl FnOnce(&mut HeadlessApp) -> T + Send + 'static,
        ) -> T {
            let (done, result) = std::sync::mpsc::channel();
            self.jobs
                .send(Box::new(move |app| done.send(job(app)).unwrap()))
                .expect("the app thread is running");
            result.recv().expect("the job ran")
        }

        /// Settles the app, which serves the automation requests already queued, and waits for
        /// `call`.
        fn answer<T>(&self, call: impl std::future::Future<Output = T>) -> T {
            self.run(|app| app.settle().unwrap());
            futures::executor::block_on(call)
        }

        fn stop(self) {
            drop(self.jobs);
            self.thread
                .join()
                .expect("the app thread ends without panicking");
        }
    }

    fn listed(
        windows: Result<Vec<crate::automation::WindowInfo>, crate::automation::AutomationError>,
    ) -> Vec<WindowId> {
        let mut ids: Vec<_> = windows.unwrap().into_iter().map(|w| w.id).collect();
        ids.sort_by_key(|id| id.into_raw());
        ids
    }

    /// An app with `windows` empty windows that ends when its last closes, and the count of
    /// `WillTerminate` events it sends.
    fn closing_app(
        windows: usize,
        keep: bool,
    ) -> (
        AppThread,
        crate::automation::AutomationHandle,
        std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let terminations = std::sync::Arc::new(AtomicUsize::new(0));
        let counted = terminations.clone();
        let (app, handle) = AppThread::start_with(move || {
            let mut app = Application::new_headless(AppConfig::default().exit_on_close(true))
                .on_event(move |event| {
                    if let crate::AppEvent::WillTerminate = event {
                        counted.fetch_add(1, Ordering::SeqCst);
                    }
                });
            for _ in 0..windows {
                app = app.open_window(
                    move |_| {
                        Empty::new().on_event_cont(
                            crate::event::listener::WindowCloseRequested,
                            move |cx, _| {
                                if keep {
                                    cx.prevent_default();
                                }
                            },
                        )
                    },
                    None,
                );
            }
            app.run_headless()
        });
        (app, handle, terminations)
    }

    #[test]
    fn an_automation_close_request_closes_a_window_and_the_app_with_its_last() {
        use crate::automation::{AutomationError, CloseOutcome};
        use std::sync::atomic::Ordering;
        let (app, handle, terminations) = closing_app(2, false);
        let ids = listed(app.answer(handle.windows()));
        assert_eq!(
            app.answer(handle.close_window(ids[0])),
            Ok(CloseOutcome::Closed)
        );
        assert_eq!(listed(app.answer(handle.windows())), [ids[1]]);
        assert_eq!(
            app.answer(handle.close_window(ids[0])),
            Err(AutomationError::NoWindow),
            "a closed window"
        );
        assert_eq!(terminations.load(Ordering::SeqCst), 0, "one window is open");

        assert_eq!(
            app.answer(handle.close_window(ids[1])),
            Ok(CloseOutcome::Closed)
        );
        assert!(app.run(|app| app.exited()), "the last window ended the app");
        assert_eq!(terminations.load(Ordering::SeqCst), 1, "WillTerminate once");
        app.stop();
    }

    #[test]
    fn an_automation_close_request_a_handler_prevents_leaves_the_window_open() {
        use crate::automation::CloseOutcome;
        let (app, handle, terminations) = closing_app(1, true);
        let ids = listed(app.answer(handle.windows()));
        assert_eq!(
            app.answer(handle.close_window(ids[0])),
            Ok(CloseOutcome::KeptOpen)
        );
        assert_eq!(listed(app.answer(handle.windows())), ids);
        assert!(!app.run(|app| app.exited()));
        assert_eq!(terminations.load(std::sync::atomic::Ordering::SeqCst), 0);
        app.stop();
    }

    #[test]
    fn an_automation_close_request_reaches_the_window_as_the_platform_one_does() {
        use crate::event::listener;
        use crate::view::HasViewId;
        use std::sync::{Arc, Mutex};
        // Records each window's KeyDown and WindowCloseRequested in order, and keeps it open.
        let recording = || {
            let seen = Arc::new(Mutex::new(Vec::<String>::new()));
            let record = seen.clone();
            let (app, handle) = AppThread::start_with(move || {
                let (keys, closes) = (record.clone(), record);
                app()
                    .open_window(
                        move |_| {
                            let view = Empty::new()
                                .style(|s| s.size_full().focusable())
                                .on_event_cont(listener::KeyDown, move |_, event| {
                                    keys.lock().unwrap().push(format!("{:?}", event.key));
                                })
                                .on_event_cont(listener::WindowCloseRequested, move |cx, _| {
                                    closes.lock().unwrap().push("close".to_string());
                                    cx.prevent_default();
                                });
                            let id = view.view_id();
                            id.request_focus();
                            view
                        },
                        None,
                    )
                    .run_headless()
            });
            (app, handle, seen)
        };
        let key = ui_events::keyboard::Key::Character("a".into());

        let (by_automation, handle, automation_seen) = recording();
        let window = listed(by_automation.answer(handle.windows()))[0];
        by_automation
            .answer(handle.input(
                window,
                crate::automation::SyntheticInput::Key {
                    key: key.clone(),
                    code: ui_events::keyboard::Code::KeyA,
                    modifiers: ui_events::keyboard::Modifiers::empty(),
                },
            ))
            .unwrap();
        by_automation.answer(handle.close_window(window)).unwrap();
        by_automation.stop();

        let (by_event, handle, event_seen) = recording();
        let window = listed(by_event.answer(handle.windows()))[0];
        by_event
            .answer(handle.input(
                window,
                crate::automation::SyntheticInput::Key {
                    key,
                    code: ui_events::keyboard::Code::KeyA,
                    modifiers: ui_events::keyboard::Modifiers::empty(),
                },
            ))
            .unwrap();
        by_event.run(move |app| {
            app.send_window_event(window, winit::event::WindowEvent::CloseRequested);
            app.settle().unwrap();
        });
        by_event.stop();

        let automation_seen = automation_seen.lock().unwrap().clone();
        assert_eq!(automation_seen, *event_seen.lock().unwrap());
        assert_eq!(automation_seen.last().map(String::as_str), Some("close"));
    }

    /// An app whose one focused full-size view records its pointer presses and releases, keys
    /// and IME commits, in order.
    fn recording_input() -> (
        AppThread,
        crate::automation::AutomationHandle,
        std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    ) {
        use crate::event::listener;
        use crate::view::HasViewId;
        use std::sync::{Arc, Mutex};
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let record = seen.clone();
        let (app, handle) = AppThread::start_with(move || {
            app()
                .open_window(
                    move |_| {
                        let push = |record: &Arc<Mutex<Vec<String>>>, line: String| {
                            record.lock().unwrap().push(line)
                        };
                        let (a, b, c, d, e) = (
                            record.clone(),
                            record.clone(),
                            record.clone(),
                            record.clone(),
                            record.clone(),
                        );
                        let view = Empty::new()
                            .style(|s| s.size_full().focusable())
                            .on_event_cont(listener::PointerDown, move |_, ev| {
                                push(&a, format!("down {:?} {:?}", ev.button, ev.state.modifiers))
                            })
                            .on_event_cont(listener::PointerUp, move |_, ev| {
                                push(&b, format!("up {:?} {:?}", ev.button, ev.state.modifiers))
                            })
                            .on_event_cont(listener::KeyDown, move |_, ev| {
                                push(&c, format!("key down {:?}", ev.key))
                            })
                            .on_event_cont(listener::KeyUp, move |_, ev| {
                                push(&d, format!("key up {:?}", ev.key))
                            })
                            .on_event_cont(listener::ImeCommit, move |_, text| {
                                push(&e, format!("commit {text}"))
                            });
                        view.view_id().request_focus();
                        view
                    },
                    None,
                )
                .run_headless()
        });
        (app, handle, seen)
    }

    #[test]
    fn automation_input_reaches_a_view_as_the_same_window_events_do() {
        use crate::automation::{SyntheticButton, SyntheticInput};
        use ui_events::keyboard::{Code, Key, Modifiers};
        let point = crate::kurbo::Point::new(20.0, 20.0);
        let key = Key::Character("a".into());

        let (by_automation, handle, automation_seen) = recording_input();
        let window = listed(by_automation.answer(handle.windows()))[0];
        for input in [
            SyntheticInput::Click {
                point,
                button: SyntheticButton::Primary,
                modifiers: Modifiers::empty(),
            },
            SyntheticInput::Click {
                point,
                button: SyntheticButton::Middle,
                modifiers: Modifiers::empty(),
            },
            SyntheticInput::Click {
                point,
                button: SyntheticButton::Secondary,
                modifiers: Modifiers::empty(),
            },
            SyntheticInput::Click {
                point,
                button: SyntheticButton::Back,
                modifiers: Modifiers::empty(),
            },
            SyntheticInput::Click {
                point,
                button: SyntheticButton::Forward,
                modifiers: Modifiers::empty(),
            },
            SyntheticInput::Click {
                point,
                button: SyntheticButton::Middle,
                modifiers: Modifiers::CONTROL,
            },
            SyntheticInput::Key {
                key: key.clone(),
                code: Code::KeyA,
                modifiers: Modifiers::empty(),
            },
            SyntheticInput::Text("hi".to_string()),
        ] {
            by_automation
                .answer(handle.input(window, input))
                .expect("input");
        }
        by_automation.stop();

        let (by_event, handle, event_seen) = recording_input();
        let window = listed(by_event.answer(handle.windows()))[0];
        by_event.run(move |app| {
            let scale = app
                .window_mut(window)
                .unwrap()
                .window_state
                .effective_scale();
            let mut events = Vec::new();
            for (button, modifiers) in [
                (SyntheticButton::Primary, Modifiers::empty()),
                (SyntheticButton::Middle, Modifiers::empty()),
                (SyntheticButton::Secondary, Modifiers::empty()),
                (SyntheticButton::Back, Modifiers::empty()),
                (SyntheticButton::Forward, Modifiers::empty()),
                (SyntheticButton::Middle, Modifiers::CONTROL),
            ] {
                events.extend(crate::automation::pointer_window_events(
                    point,
                    scale,
                    button,
                    modifiers,
                    &[true, false],
                ));
            }
            events.extend(crate::automation::key_window_events(
                &key,
                Code::KeyA,
                Modifiers::empty(),
            ));
            events.push(winit::event::WindowEvent::Ime(winit::event::Ime::Commit(
                "hi".to_string(),
            )));
            for event in events {
                app.send_window_event(window, event);
            }
            app.settle().unwrap();
        });
        by_event.stop();

        let automation_seen = automation_seen.lock().unwrap().clone();
        assert_eq!(automation_seen, *event_seen.lock().unwrap());
        assert_eq!(
            automation_seen,
            [
                "down Some(Primary) Modifiers(0x0)",
                "up Some(Primary) Modifiers(0x0)",
                "down Some(Auxiliary) Modifiers(0x0)",
                "up Some(Auxiliary) Modifiers(0x0)",
                "down Some(Secondary) Modifiers(0x0)",
                "up Some(Secondary) Modifiers(0x0)",
                "down Some(X1) Modifiers(0x0)",
                "up Some(X1) Modifiers(0x0)",
                "down Some(X2) Modifiers(0x0)",
                "up Some(X2) Modifiers(0x0)",
                "down Some(Auxiliary) Modifiers(CONTROL)",
                "up Some(Auxiliary) Modifiers(CONTROL)",
                "key down Character(\"a\")",
                "key up Character(\"a\")",
                "commit hi",
            ]
        );
    }

    #[test]
    fn an_automation_secondary_click_opens_the_context_menu() {
        use crate::automation::{SyntheticButton, SyntheticInput};
        let (app, handle) = AppThread::start_with(|| {
            app()
                .open_window(
                    |_| {
                        Empty::new()
                            .style(|s| s.size(100.0, 100.0))
                            .context_menu(every_kind_of_item)
                    },
                    None,
                )
                .run_headless()
        });
        let window = listed(app.answer(handle.windows()))[0];
        app.answer(handle.input(
            window,
            SyntheticInput::Click {
                point: crate::kurbo::Point::new(10.0, 10.0),
                button: SyntheticButton::Secondary,
                modifiers: ui_events::keyboard::Modifiers::empty(),
            },
        ))
        .expect("input");
        let shown = app.run(move |app| {
            app.settle().unwrap();
            app.context_menu(window).map(|menu| describe(&menu.items()))
        });
        assert_eq!(shown, Some(every_kind_of_item_described()));
        app.stop();
    }

    #[test]
    fn the_release_of_an_automation_click_on_an_app_meets_what_its_press_took_away() {
        use crate::automation::{SyntheticButton, SyntheticInput};
        use crate::event::listener;
        use crate::view::{HasViewId, IntoView, ParentView, ViewId};
        use crate::views::Stack;
        use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
        use std::sync::{Arc, Mutex};

        let old_alive_at_release = Arc::new(Mutex::new(None));
        let recorded = old_alive_at_release.clone();
        let (app, handle) = AppThread::start_with(move || {
            app()
                .open_window(
                    move |_| {
                        let show_first = RwSignal::new(true);
                        let first: Rc<Cell<Option<ViewId>>> = Rc::new(Cell::new(None));
                        let container = Stack::new().children_from(move || show_first.get(), {
                            let first = first.clone();
                            move |show| {
                                let view = Empty::new().style(|s| s.size(10.0, 10.0));
                                if show {
                                    first.set(Some(view.view_id()));
                                }
                                vec![view.into_any()]
                            }
                        });
                        let recorded = recorded.clone();
                        let area = Empty::new()
                            .style(|s| s.size(100.0, 50.0))
                            .on_event_cont(listener::PointerDown, move |_, _| show_first.set(false))
                            .on_event_cont(listener::PointerUp, move |_, _| {
                                *recorded.lock().unwrap() = first.get().map(|id| id.is_valid());
                            });
                        Stack::new().children((area, container))
                    },
                    None,
                )
                .run_headless()
        });
        let window = listed(app.answer(handle.windows()))[0];
        app.run(|app| app.settle().unwrap());
        app.answer(handle.input(
            window,
            SyntheticInput::Click {
                point: crate::kurbo::Point::new(50.0, 25.0),
                button: SyntheticButton::Primary,
                modifiers: ui_events::keyboard::Modifiers::empty(),
            },
        ))
        .expect("input");
        assert_eq!(
            *old_alive_at_release.lock().unwrap(),
            Some(false),
            "the swapped-out child is gone at the release"
        );
        app.stop();
    }

    /// Runs the app `build` makes on its own thread, on a tick, while `body` drives it from this
    /// one.
    fn while_served<T>(
        build: impl FnOnce() -> HeadlessApp + Send + 'static,
        body: impl FnOnce(&crate::automation::AutomationHandle, &[WindowId]) -> T,
    ) -> T {
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let (started, handle) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut app = build();
            started
                .send((crate::automation::AutomationHandle::new(), app.windows()))
                .unwrap();
            while let Err(std::sync::mpsc::TryRecvError::Empty) = stopped.try_recv() {
                let _ = app.settle_within(Duration::ZERO);
                std::thread::yield_now();
            }
        });
        let (handle, windows) = handle.recv().expect("the app started");
        let result = body(&handle, &windows);
        drop(stop);
        thread
            .join()
            .expect("the app thread ends without panicking");
        result
    }

    /// Clicks in `window` and settles it. Both are queued before either is answered, so one pump
    /// can serve the two.
    fn click_and_settle(handle: &crate::automation::AutomationHandle, window: WindowId) {
        use crate::automation::{SyntheticButton, SyntheticInput};
        use futures::executor::block_on;
        let click = handle.input(
            window,
            SyntheticInput::Click {
                point: crate::kurbo::Point::new(5.0, 5.0),
                button: SyntheticButton::Primary,
                modifiers: ui_events::keyboard::Modifiers::empty(),
            },
        );
        let settled = handle.settle(window);
        block_on(click).unwrap();
        block_on(settled).unwrap();
    }

    /// Clicks in `clicked` and settles it, 200 times with no pause, and returns how many times
    /// `counted` had painted no frame by then.
    fn rounds_settled_before_a_frame(
        handle: &crate::automation::AutomationHandle,
        clicked: WindowId,
        counted: WindowId,
    ) -> usize {
        use futures::executor::block_on;
        (0..200)
            .filter(|_| {
                block_on(handle.counts(counted)).unwrap();
                click_and_settle(handle, clicked);
                block_on(handle.counts(counted)).unwrap().paints == 0
            })
            .count()
    }

    #[test]
    fn a_settle_through_a_handle_ends_after_the_frame_of_a_background_a_click_changed() {
        use crate::event::listener;
        use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
        use peniko::color::palette::css::{BLUE, RED};
        let build = || {
            app()
                .open_window(
                    |_| {
                        let blue = RwSignal::new(false);
                        Empty::new()
                            .style(move |s| {
                                s.size_full()
                                    .background(if blue.get() { BLUE } else { RED })
                            })
                            .on_event_cont(listener::Click, move |_, _| blue.update(|b| *b = !*b))
                    },
                    None,
                )
                .run_headless()
        };
        let unpainted = while_served(build, |handle, windows| {
            rounds_settled_before_a_frame(handle, windows[0], windows[0])
        });
        assert_eq!(unpainted, 0, "rounds settled with no frame painted");
    }

    #[test]
    fn a_settle_through_a_handle_ends_after_the_frame_of_a_canvas_a_click_changed() {
        use crate::event::listener;
        use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
        let build = || {
            app()
                .open_window(
                    |_| {
                        let clicks = RwSignal::new(0);
                        crate::views::Canvas::new(move |_, _| {
                            clicks.get();
                        })
                        .style(|s| s.size_full())
                        .on_event_cont(listener::Click, move |_, _| clicks.update(|c| *c += 1))
                    },
                    None,
                )
                .run_headless()
        };
        let unpainted = while_served(build, |handle, windows| {
            rounds_settled_before_a_frame(handle, windows[0], windows[0])
        });
        assert_eq!(unpainted, 0, "rounds settled with no frame painted");
    }

    #[test]
    fn a_settle_of_one_window_ends_after_the_frames_the_other_windows_were_asked_for() {
        use crate::event::listener;
        use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
        let build = || {
            let clicks = RwSignal::new(0);
            app()
                .open_window(
                    move |_| {
                        Empty::new()
                            .style(|s| s.size_full())
                            .on_event_cont(listener::Click, move |_, _| clicks.update(|c| *c += 1))
                    },
                    None,
                )
                .open_window(
                    move |_| {
                        crate::views::Canvas::new(move |_, _| {
                            clicks.get();
                        })
                        .style(|s| s.size_full())
                    },
                    None,
                )
                .run_headless()
        };
        let unpainted = while_served(build, |handle, windows| {
            rounds_settled_before_a_frame(handle, windows[0], windows[1])
        });
        assert_eq!(unpainted, 0, "rounds settled with no frame painted");
    }

    type Written = std::sync::Arc<std::sync::atomic::AtomicUsize>;

    /// Clicks in the first window and settles it, 50 times, and returns how many times the last
    /// frame `painted` has seen was not of the last value `written`.
    fn rounds_settled_on_an_old_frame(
        build: impl FnOnce() -> HeadlessApp + Send + 'static,
        written: &std::sync::atomic::AtomicUsize,
        painted: &std::sync::atomic::AtomicUsize,
    ) -> usize {
        use std::sync::atomic::Ordering::SeqCst;
        while_served(build, |handle, windows| {
            (0..50)
                .filter(|_| {
                    let before = written.load(SeqCst);
                    click_and_settle(handle, windows[0]);
                    assert_ne!(written.load(SeqCst), before, "the click writes");
                    painted.load(SeqCst) != written.load(SeqCst)
                })
                .count()
        })
    }

    /// A canvas that takes a while to paint and then says which value of `written` it painted.
    fn slow_canvas(written: &Written, painted: &Written) -> crate::views::Canvas {
        use std::sync::atomic::Ordering::SeqCst;
        let (written, painted) = (written.clone(), painted.clone());
        crate::views::Canvas::new(move |_, _| {
            let value = written.load(SeqCst);
            std::thread::sleep(Duration::from_millis(2));
            painted.store(value, SeqCst);
        })
    }

    #[test]
    fn a_settle_ends_after_the_frame_of_a_change_deferred_past_the_first() {
        use crate::event::listener;
        use std::sync::atomic::Ordering::SeqCst;
        let (written, painted): (Written, Written) = Default::default();
        let build = {
            let (written, painted) = (written.clone(), painted.clone());
            move || {
                app()
                    .open_window(
                        move |_| {
                            let view = slow_canvas(&written, &painted);
                            let id = crate::View::id(&view);
                            view.style(|s| s.size_full()).on_event_cont(
                                listener::Click,
                                move |_, _| {
                                    id.request_paint();
                                    let written = written.clone();
                                    Timer::after(Duration::ZERO, move || {
                                        written.fetch_add(1, SeqCst);
                                        id.request_paint();
                                    });
                                },
                            )
                        },
                        None,
                    )
                    .run_headless()
            }
        };
        assert_eq!(rounds_settled_on_an_old_frame(build, &written, &painted), 0);
    }

    #[test]
    fn a_settle_of_one_window_ends_after_a_frame_it_asked_another_window_for() {
        use crate::event::listener;
        use std::sync::atomic::Ordering::SeqCst;
        let (written, painted): (Written, Written) = Default::default();
        let build = {
            let (written, painted) = (written.clone(), painted.clone());
            move || {
                let other = Rc::new(Cell::new(None::<crate::ViewId>));
                let ask = other.clone();
                let write = written.clone();
                app()
                    .open_window(
                        move |_| {
                            Empty::new().style(|s| s.size_full()).on_event_cont(
                                listener::Click,
                                move |_, _| {
                                    write.fetch_add(1, SeqCst);
                                    ask.get().expect("the other window").request_paint();
                                },
                            )
                        },
                        None,
                    )
                    .open_window(
                        move |_| {
                            let view = slow_canvas(&written, &painted);
                            other.set(Some(crate::View::id(&view)));
                            view.style(|s| s.size_full())
                        },
                        None,
                    )
                    .run_headless()
            }
        };
        assert_eq!(rounds_settled_on_an_old_frame(build, &written, &painted), 0);
    }

    /// Pumps `app`, with no settle pass of its own, while `body` drives it from another thread.
    fn while_pumped<T: Send + 'static>(
        app: &mut HeadlessApp,
        body: impl FnOnce(crate::automation::AutomationHandle) -> T + Send + 'static,
    ) -> T {
        let handle = crate::automation::AutomationHandle::new();
        let caller = std::thread::spawn(move || body(handle));
        while !caller.is_finished() {
            app.pump();
            std::thread::yield_now();
        }
        caller.join().expect("the driving thread ends")
    }

    #[test]
    fn a_settle_ends_after_the_frame_an_action_asked_another_window_for() {
        use crate::event::listener;
        use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
        use futures::executor::block_on;
        let clicks = RwSignal::new(0);
        let target = Rc::new(Cell::new(None::<crate::ViewId>));
        let button = target.clone();
        let mut app = app()
            .open_window(
                move |_| {
                    let view = Empty::new().style(|s| s.size_full());
                    button.set(Some(crate::View::id(&view)));
                    view.on_event_cont(listener::Click, move |_, _| clicks.update(|c| *c += 1))
                },
                None,
            )
            .open_window(
                move |_| {
                    crate::views::Canvas::new(move |_, _| {
                        clicks.get();
                    })
                    .style(|s| s.size_full())
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        let windows = app.windows();
        let request = accesskit::ActionRequest {
            action: accesskit::Action::Click,
            target_tree: accesskit::TreeId::ROOT,
            target_node: target.get().expect("the first window").accesskit_id(),
            data: None,
        };
        let paints = while_pumped(&mut app, move |handle| {
            block_on(handle.counts(windows[1])).unwrap();
            let delivered = block_on(handle.perform_action(windows[0], request)).unwrap();
            assert!(delivered, "the first window takes the click");
            block_on(handle.settle(windows[0])).unwrap();
            block_on(handle.counts(windows[1])).unwrap().paints
        });
        assert_eq!(paints, 1, "frames of the other window");
    }

    #[test]
    fn what_the_app_event_listener_tells_a_window_is_done_in_an_app_at_rest() {
        let window = Rc::new(Cell::new(None));
        let told = window.clone();
        let mut app = app()
            .on_event(move |_| {
                if let Some(id) = told.get() {
                    crate::window::Window::from(id).set_visible(false);
                }
            })
            .open_window(|_| Empty::new(), None)
            .run_headless();
        app.settle().unwrap();
        window.set(Some(app.windows()[0]));
        assert!(!Application::update_posted(), "the app is at rest");
        let reopen = crate::app::UserEvent::Reopen {
            has_visible_windows: true,
        };
        app.handle.handle_user_event(&app.event_loop, reopen);
        assert!(Application::update_posted(), "an update is on its way");
    }

    #[test]
    fn files_to_open_come_together_outside_windows_with_the_first_ones_open() {
        use crate::window::Window;
        let told = Rc::new(RefCell::new(Vec::new()));
        let heard = told.clone();
        let mut app = app()
            .on_open_files(|_| panic!("another action took its place"))
            .on_open_files(move |paths| {
                assert_eq!(Window::current().id(), None);
                heard.borrow_mut().push(paths);
                Window::open(|_| Empty::new(), None);
            })
            .open_window(|_| Empty::new(), None)
            .run_headless();
        app.settle().unwrap();
        let folder = std::path::absolute("a folder").unwrap();
        app.open_files([folder.join("文 1.txt"), "b.txt".into(), folder.clone()]);
        app.open_files([""; 0]);
        let b = std::path::absolute("b.txt").unwrap();
        assert_eq!(*told.borrow(), [[folder.join("文 1.txt"), b, folder]]);
        assert_eq!(app.windows().len(), 2, "what the action asks for is done");
    }

    #[test]
    fn an_app_that_opens_no_files_goes_on() {
        let mut app = app().open_window(|_| Empty::new(), None).run_headless();
        app.open_files(["a.txt"]);
        app.settle().unwrap();
        assert_eq!(app.windows().len(), 1);
    }

    #[test]
    fn a_value_sent_before_the_app_runs_arrives_and_one_after_it_has_ended_is_dropped() {
        use floem_reactive::Scope;
        use std::sync::Arc;
        let got = Rc::new(Cell::new(0));
        let (early, late) = (got.clone(), got.clone());
        let send = Scope::new().create_sender(move |value| early.set(value));
        let send_late = Scope::new().create_sender(move |_: Arc<()>| late.set(2));
        std::thread::spawn(move || send(1)).join().unwrap();
        let mut app = app().open_window(|_| Empty::new(), None).run_headless();
        app.settle().unwrap();
        assert_eq!(got.get(), 1);

        drop(app);
        assert_eq!(Rc::strong_count(&got), 1, "the handler has gone");
        let value = Arc::new(());
        let sent = value.clone();
        std::thread::spawn(move || send_late(sent)).join().unwrap();
        assert_eq!(Arc::strong_count(&value), 1, "and so has the value");
        assert_eq!(got.get(), 1);
    }

    /// What a view asks its app for in its `frame`th frame from now, each frame before it asking
    /// for the next, and whether the app has done it.
    struct AskInFrame {
        app: HeadlessApp,
        asked: Rc<Cell<bool>>,
        done: Rc<Cell<bool>>,
    }

    #[derive(Clone, Copy, Debug)]
    enum Ask {
        Quit,
        Reopen,
        Window,
        Timer,
    }

    impl AskInFrame {
        fn new(ask: Ask, frame: usize) -> Self {
            let asked = Rc::new(Cell::new(false));
            let done = Rc::new(Cell::new(false));
            let left = Rc::new(Cell::new(0));
            let id = Rc::new(Cell::new(None));
            let mut app = app()
                .on_event({
                    let done = done.clone();
                    move |event| match (ask, event) {
                        (Ask::Quit, crate::AppEvent::WillTerminate)
                        | (
                            Ask::Reopen,
                            crate::AppEvent::Reopen {
                                has_visible_windows: false,
                            },
                        ) => done.set(true),
                        _ => {}
                    }
                })
                .open_window(
                    {
                        let (asked, done) = (asked.clone(), done.clone());
                        let (left, id) = (left.clone(), id.clone());
                        move |_| {
                            let own = id.clone();
                            let canvas = crate::views::Canvas::new(move |_, _| {
                                if left.get() == 0 {
                                    return;
                                }
                                left.set(left.get() - 1);
                                if left.get() > 0 {
                                    let id: Option<crate::ViewId> = own.get();
                                    let id = id.expect("the canvas");
                                    Timer::after(Duration::ZERO, move || id.request_paint());
                                    return;
                                }
                                asked.set(true);
                                let done = done.clone();
                                match ask {
                                    Ask::Quit => Application::quit(),
                                    Ask::Reopen => Application::reopen(),
                                    Ask::Window => Window::open(
                                        move |_| {
                                            done.set(true);
                                            Empty::new()
                                        },
                                        None,
                                    ),
                                    Ask::Timer => {
                                        Timer::after(Duration::ZERO, move || done.set(true));
                                    }
                                }
                            })
                            .style(|s| s.size_full());
                            id.set(Some(crate::View::id(&canvas)));
                            canvas
                        }
                    },
                    None,
                )
                .run_headless();
            app.settle().unwrap();
            left.set(frame);
            let view = id.get().expect("the canvas");
            view.request_paint();
            Self { app, asked, done }
        }
    }

    const ASKS: [Ask; 4] = [Ask::Quit, Ask::Reopen, Ask::Window, Ask::Timer];

    #[test]
    fn a_settle_does_what_a_frame_of_it_asked_the_app_for() {
        for ask in ASKS {
            for frame in 1..=8 {
                let mut test = AskInFrame::new(ask, frame);
                test.app.settle().unwrap();
                assert!(test.asked.get(), "{ask:?} was asked for in frame {frame}");
                assert!(test.done.get(), "{ask:?} asked for in frame {frame}");
            }
        }
    }

    #[test]
    fn a_settle_through_a_handle_does_what_a_frame_of_it_asked_the_app_for() {
        use futures::FutureExt;
        for ask in ASKS {
            for frame in 1..=8 {
                let mut test = AskInFrame::new(ask, frame);
                let window = test.app.windows()[0];
                let handle = crate::automation::AutomationHandle::new();
                let mut settled = std::thread::scope(|scope| {
                    let asked = scope.spawn(|| handle.settle(window).boxed());
                    asked.join().unwrap()
                });
                let settled = (0..100).find_map(|_| {
                    test.app.pump();
                    (&mut settled).now_or_never()
                });
                let settled = settled.expect("the settle ends");
                match ask {
                    Ask::Quit => assert!(settled.is_err(), "the window has closed"),
                    _ => settled.unwrap(),
                }
                assert!(test.asked.get(), "{ask:?} was asked for in frame {frame}");
                assert!(test.done.get(), "{ask:?} asked for in frame {frame}");
            }
        }
    }

    #[test]
    fn a_settle_with_no_time_left_names_what_the_app_was_asked_for_and_the_next_does_it() {
        for ask in [Ask::Quit, Ask::Reopen] {
            let left = (1..=8)
                .filter(|&frame| {
                    let mut test = AskInFrame::new(ask, frame);
                    let settled = test.app.settle_within(Duration::ZERO);
                    if test.done.get() || !test.asked.get() {
                        return false;
                    }
                    let error = settled.expect_err("the app was asked for something");
                    let crate::settle::SettleError::Pending(items) = error else {
                        panic!("{ask:?} asked for in frame {frame}: {error}");
                    };
                    assert!(
                        items
                            .iter()
                            .any(|item| item.kind == crate::settle::PendingKind::Updates),
                        "{ask:?} asked for in frame {frame}: {items:?}"
                    );
                    test.app.settle().unwrap();
                    assert!(test.done.get(), "{ask:?} asked for in frame {frame}");
                    true
                })
                .count();
            assert!(left > 0, "no settle left {ask:?} undone");
        }
    }

    #[test]
    fn a_settle_ends_after_the_frame_that_follows_a_screenshot() {
        use futures::executor::block_on;
        let mut app = app()
            .open_window(|_| Empty::new().style(|s| s.size_full()), None)
            .run_headless();
        app.settle().unwrap();
        let window = app.windows()[0];
        let paints = while_pumped(&mut app, move |handle| {
            block_on(handle.counts(window)).unwrap();
            block_on(handle.screenshot(window)).unwrap();
            block_on(handle.settle(window)).unwrap();
            block_on(handle.counts(window)).unwrap().paints
        });
        assert_eq!(paints, 2, "the screenshot's paint and the frame after it");
    }

    #[test]
    fn a_settle_through_a_handle_of_a_view_that_repaints_itself_ends() {
        use futures::executor::block_on;
        let build = || {
            app()
                .open_window(
                    |_| {
                        crate::views::Canvas::new(|cx, _| cx.target_id.owning_id().request_paint())
                            .style(|s| s.size_full())
                    },
                    None,
                )
                .run_headless()
        };
        while_served(build, |handle, windows| {
            let settled = handle.settle_within(windows[0], Duration::from_secs(2));
            assert_eq!(block_on(settled), Ok(()));
        });
    }

    #[test]
    fn a_settle_through_a_handle_ends_while_an_animation_runs() {
        use futures::executor::block_on;
        let build = || {
            app()
                .open_window(
                    |_| {
                        Empty::new().style(|s| s.size_full()).animation(|a| {
                            a.keyframe(0, |f| f.style(|s| s.width(10.0)))
                                .keyframe(100, |f| f.style(|s| s.width(90.0)))
                                .duration(Duration::from_secs(60))
                                .repeat(true)
                        })
                    },
                    None,
                )
                .run_headless()
        };
        while_served(build, |handle, windows| {
            let settled = handle.settle_within(windows[0], Duration::from_secs(2));
            assert_eq!(block_on(settled), Ok(()));
        });
    }

    #[test]
    fn a_settle_held_by_work_ends_at_its_bound_or_when_its_window_closes() {
        use crate::automation::{AutomationError, CloseOutcome};
        use futures::executor::block_on;
        let build = || {
            app()
                .open_window(
                    |_| {
                        let guard = crate::settle::PendingWork::current().guard("never done");
                        Empty::new().on_event_cont(
                            crate::event::listener::WindowClosed,
                            move |_, _| {
                                let _ = &guard;
                            },
                        )
                    },
                    None,
                )
                .open_window(|_| Empty::new(), None)
                .run_headless()
        };
        while_served(build, |handle, windows| {
            let past_its_bound = handle.settle_within(windows[0], Duration::from_millis(20));
            let error = block_on(past_its_bound).expect_err("work is held");
            assert!(error.to_string().contains("never done"), "{error}");

            let parked = handle.settle(windows[0]);
            assert_eq!(
                block_on(handle.close_window(windows[0])),
                Ok(CloseOutcome::Closed)
            );
            assert_eq!(
                block_on(parked),
                Err(crate::settle::SettleError::Automation(
                    AutomationError::NoWindow
                ))
            );
        });
    }

    #[test]
    fn each_apps_counts_hold_only_its_own_work() {
        use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};
        let (a, a_handle) = AppThread::start();
        let (b, b_handle) = AppThread::start();
        let a_window = a.answer(a_handle.windows()).unwrap()[0].id;
        let b_window = b.answer(b_handle.windows()).unwrap()[0].id;
        a.answer(a_handle.counts(a_window)).unwrap();
        b.answer(b_handle.counts(b_window)).unwrap();

        a.run(|app| {
            let count = RwSignal::new(0);
            Effect::new(move |_| {
                count.get();
            });
            count.set(1);
            app.settle().unwrap();
        });
        a.answer(a_handle.screenshot(a_window)).unwrap();

        let b_counts = b.answer(b_handle.counts(b_window)).unwrap();
        let a_counts = a.answer(a_handle.counts(a_window)).unwrap();
        assert!(
            a_counts.effect_runs >= 2 && a_counts.paints == 2,
            "A's counts, with a frame for its first settle and one for the screenshot: {a_counts:?}"
        );
        assert_eq!(
            b_counts,
            crate::automation::WorkCounts::default(),
            "B's counts"
        );
        a.stop();
        b.stop();
    }

    #[test]
    fn a_resize_a_timer_asks_for_is_painted_in_the_pump_that_runs_the_timer() {
        use crate::kurbo::Size;
        const ASKED: Size = Size::new(500.0, 200.0);
        let painted = Rc::new(Cell::new(Size::ZERO));
        let last = painted.clone();
        let mut app = app()
            .open_window(
                move |id| {
                    Timer::after(Duration::from_millis(50), move || id.set_inner_size(ASKED));
                    crate::views::Canvas::new(move |_, size| last.set(size))
                        .style(|s| s.size_full())
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        assert_ne!(painted.get(), ASKED);
        app.advance_clock(Duration::from_millis(50));
        app.pump();
        assert_eq!(painted.get(), ASKED);
    }

    type Made = Rc<Cell<Option<crate::ViewId>>>;

    /// A view 20 wide in the dark theme and 10 in the light one, whose id it puts in `made`.
    fn themed_view(made: &Made) -> impl crate::IntoView + use<> {
        let view = Empty::new().style(|s| s.size(10.0, 10.0).dark_mode(|s| s.width(20.0)));
        made.set(Some(crate::View::id(&view)));
        view
    }

    fn width(made: &Made) -> f64 {
        made.get()
            .expect("the view")
            .layout_rect_in_parent()
            .width()
    }

    #[test]
    fn files_dropped_on_a_window_come_in_move_and_drop_where_they_are_let_go() {
        use crate::event::{FileDragEvent, listener};
        use crate::kurbo::Point;

        let here = std::env::current_dir().unwrap();
        let whole = here.join("no such file, 100% #1.txt");
        let paths = Some(vec![whole.clone(), here.join("b.txt")]);
        for (os_scale, app_scale) in [(1., 1.), (2., 1.), (2., 1.5)] {
            let heard = Rc::new(RefCell::new(Vec::new()));
            let log = heard.clone();
            let view = move |_| {
                Empty::new()
                    .style(|s| s.absolute().inset(20.).size(50., 50.))
                    .on_event_cont(listener::AnyFileDrag, move |_, event| {
                        let kind = match event {
                            FileDragEvent::Enter(_) => "enter",
                            FileDragEvent::Move(_) => "move",
                            FileDragEvent::Leave(_) => "leave",
                            FileDragEvent::Drop(_) => "drop",
                        };
                        let paths = event.paths().map(|paths| paths.to_vec());
                        log.borrow_mut().push((kind, event.logical_point(), paths));
                    })
            };
            let mut app = app().open_window(view, None).run_headless();
            let window = app.windows()[0];
            app.send_window_event(
                window,
                WindowEvent::ScaleFactorChanged {
                    scale_factor: os_scale,
                    surface_size_writer: winit::event::SurfaceSizeWriter::new(
                        std::sync::Weak::new(),
                    ),
                },
            );
            Window::from(window).set_scale(app_scale);
            app.settle().unwrap();

            app.drop_files(window, Point::new(30., 40.), Vec::<String>::new());
            app.drop_files(window, Point::new(150., 40.), ["b.txt"]);
            assert_eq!(*heard.borrow(), [], "no files, and files beside the view");

            let two = [whole.clone(), "b.txt".into()];
            app.drop_files(window, Point::new(30., 40.), two);
            let case = format!("scales {os_scale} and {app_scale}");
            let events = heard.take();
            let kinds: Vec<_> = events.iter().map(|(kind, ..)| *kind).collect();
            assert_eq!(kinds, ["move", "enter", "move", "drop"], "{case}");
            for (kind, at, of) in events {
                assert_eq!(of, paths, "{case}: {kind}");
                let at = (at.x.round(), at.y.round());
                assert_eq!(at, (10., 20.), "{case}: {kind}");
            }
        }
    }

    /// Each of these reaches for the platform's window on macOS, and a headless one has none.
    fn a_window_opens_with(config: WindowConfig) {
        let app = Application::new_headless(AppConfig::default());
        let mut app = app
            .open_window(|_| Empty::new(), Some(config))
            .run_headless();
        app.settle().unwrap();
        assert_eq!(app.windows().len(), 1);
    }

    #[test]
    fn a_headless_window_without_a_title_bar_opens() {
        a_window_opens_with(WindowConfig::default().show_titlebar(false));
    }

    #[test]
    fn a_headless_window_that_says_whether_it_moves_opens() {
        a_window_opens_with(WindowConfig::default().mac_os_config(|mac| mac.movable(true)));
    }

    #[test]
    fn a_headless_window_with_its_traffic_lights_moved_opens() {
        let lights = |mac: crate::window::MacOsWindowConfig| mac.traffic_lights_offset((10.0, 8.0));
        a_window_opens_with(WindowConfig::default().mac_os_config(lights));
    }

    #[test]
    fn a_headless_window_has_no_handle_of_the_platforms() {
        use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

        let window = MockWindow::with_size(10, 10);
        let window: &dyn winit::window::Window = &window;
        assert!(window.window_handle().is_err());
        assert!(window.display_handle().is_err());
    }

    #[test]
    fn a_headless_window_follows_the_platforms_theme_unless_it_opened_in_an_asked_one() {
        let (light, dark) = (10.0, 20.0);
        for (global, own, opens, after) in [
            (None, None, light, dark),
            (None, Some(Theme::Light), light, light),
            (Some(Theme::Light), None, light, light),
        ] {
            let case = format!("the app's theme {global:?}, the window's {own:?}");
            let config = AppConfig {
                global_theme_override: global,
                ..Default::default()
            };
            let window_config = WindowConfig {
                theme_override: own,
                ..Default::default()
            };
            let made = Made::default();
            let view = made.clone();
            let mut app = Application::new_headless(config)
                .open_window(move |_| themed_view(&view), Some(window_config))
                .run_headless();
            app.settle().unwrap();
            assert_eq!(width(&made), opens, "{case}: at open");
            let window = app.windows()[0];
            app.deliver_window_event(window, WindowEvent::ThemeChanged(Theme::Dark));
            app.settle().unwrap();
            assert_eq!(width(&made), after, "{case}: the platform's turned dark");
        }
    }

    #[test]
    fn the_window_toggle_works_from_a_menu_action_and_a_timer() {
        use crate::IntoView;
        use crate::Timer;
        let made = Made::default();
        let view = made.clone();
        let mut app = app()
            .open_window(
                move |_| {
                    Timer::after(Duration::from_millis(50), || {
                        Window::current().toggle_theme()
                    });
                    themed_view(&view).into_view().window_menu(|| {
                        crate::Menu::new().item("Toggle", |item| {
                            item.action(|| Window::current().toggle_theme())
                        })
                    })
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        assert_eq!(width(&made), 10.0, "light at open");
        app.advance_clock(Duration::from_millis(50));
        app.settle().unwrap();
        assert_eq!(width(&made), 20.0, "dark after the timer");
        for (expected, theme) in [(10.0, "light"), (20.0, "dark")] {
            choose_first_window_menu_item(&mut app);
            assert_eq!(width(&made), expected, "{theme} after the menu's action");
        }
    }

    #[test]
    fn the_current_theme_follows_the_platforms_and_a_set_one() {
        use crate::Timer;
        let read = Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = read.clone();
        let mut app = app()
            .open_window(
                move |_| {
                    seen.borrow_mut().push(Window::current().theme());
                    for at in [10, 30, 50] {
                        let seen = seen.clone();
                        Timer::after(Duration::from_millis(at), move || {
                            seen.borrow_mut().push(Window::current().theme());
                        });
                    }
                    Timer::after(Duration::from_millis(40), || {
                        Window::current().set_theme(Some(Theme::Light))
                    });
                    Empty::new()
                },
                None,
            )
            .run_headless();
        let pass = |app: &mut HeadlessApp| {
            app.advance_clock(Duration::from_millis(20));
            app.settle().unwrap();
        };
        pass(&mut app);
        let window = app.windows()[0];
        app.deliver_window_event(window, WindowEvent::ThemeChanged(Theme::Dark));
        pass(&mut app);
        pass(&mut app);
        let (light, dark) = (Some(Theme::Light), Some(Theme::Dark));
        assert_eq!(*read.borrow(), [light, light, dark, light]);
    }

    #[test]
    fn a_window_opened_after_the_global_theme_is_set_opens_in_it() {
        let mut app = app().open_window(|_| Empty::new(), None).run_headless();
        Application::set_global_theme(Theme::Dark);
        app.settle().unwrap();
        let made = Made::default();
        let view = made.clone();
        Window::open(move |_| themed_view(&view), None);
        app.settle().unwrap();
        assert_eq!(width(&made), 20.0);
    }

    /// How much darker than the page the text of a window with `font_embolden` is, summed over a
    /// screenshot. The page is the last pixel, which the text does not reach.
    fn ink(font_embolden: impl Into<crate::text::FontEmbolden>) -> u64 {
        let font_embolden = font_embolden.into();
        let (app, handle) = AppThread::start_with(move || {
            app()
                .open_window(
                    |_| crate::views::Label::new("lll").style(|s| s.font_size(40.0)),
                    Some(crate::window::WindowConfig::default().font_embolden(font_embolden)),
                )
                .run_headless()
        });
        let window = app.answer(handle.windows()).unwrap()[0].id;
        let shot = app.answer(handle.screenshot(window)).expect("a screenshot");
        app.stop();
        let (pixels, _) = shot.data.as_chunks::<4>();
        let page = u64::from(pixels.last().unwrap()[0]);
        pixels
            .iter()
            .map(|pixel| page.saturating_sub(u64::from(pixel[0])))
            .sum()
    }

    #[test]
    fn a_headless_windows_screenshot_follows_its_font_embolden() {
        let (plain, bold, default) = (ink(0.0), ink(2.0), ink(crate::text::FontEmbolden::Platform));
        assert!(plain > 0, "the text is drawn");
        assert!(
            bold > plain,
            "emboldened text has more ink: {bold} against {plain}"
        );
        if !cfg!(target_os = "macos") {
            assert_eq!(default, plain, "the default is as the font has it");
        }
    }

    #[test]
    fn a_headless_apps_window_answers_a_screenshot_at_its_physical_size() {
        let (app, handle) = AppThread::start();
        let windows = app.answer(handle.windows()).unwrap();
        let info = windows[0].clone();
        let shot = app
            .answer(handle.screenshot(info.id))
            .expect("a screenshot");
        let physical = info.size * info.scale;
        assert_eq!(
            (shot.width, shot.height),
            (
                physical.width.round() as u32,
                physical.height.round() as u32
            )
        );
        app.stop();
    }

    #[test]
    fn starting_an_app_ignores_a_handle_another_thread_made_before_starting_its_own() {
        use std::sync::{Arc, Barrier, mpsc::channel};
        let made = Arc::new(Barrier::new(2));
        let (start, started) = channel::<()>();
        let (handle_sender, handle) = channel();
        let (stop, stopped) = channel::<()>();
        let u = std::thread::spawn({
            let made = made.clone();
            move || {
                handle_sender
                    .send(crate::automation::AutomationHandle::new())
                    .unwrap();
                made.wait();
                started.recv().unwrap();
                let mut app = app().open_window(|_| Empty::new(), None).run_headless();
                while stopped.try_recv().is_err() {
                    app.settle().unwrap();
                    std::thread::yield_now();
                }
            }
        });
        let handle = handle.recv().unwrap();
        made.wait();

        let t = std::thread::spawn(|| {
            let mut app = app().open_window(|_| Empty::new(), None).run_headless();
            app.settle().unwrap();
        })
        .join();
        assert!(
            t.is_ok(),
            "an app started while another thread's handle waited for its own"
        );

        start.send(()).unwrap();
        let windows = futures::executor::block_on(handle.windows());
        stop.send(()).unwrap();
        u.join().expect("the handle's thread runs its app");
        assert_eq!(
            windows.map(|w| w.len()),
            Ok(1),
            "the handle is answered by its own app"
        );
    }

    #[test]
    fn two_apps_on_two_threads_each_open_list_and_quit_only_their_own_windows() {
        let (a, a_handle) = AppThread::start();
        let (b, b_handle) = AppThread::start();

        a.run(|app| {
            Window::open(|_| Empty::new(), None);
            app.settle().unwrap();
        });
        let a_windows = a.run(|app| app.windows());
        let b_windows = b.run(|app| app.windows());
        assert_eq!(
            (a_windows.len(), b_windows.len()),
            (2, 1),
            "windows of (A, B)"
        );
        let (a_call, b_call) = (a_handle.windows(), b_handle.windows());
        assert_eq!(listed(a.answer(a_call)), a_windows, "A's handle");
        assert_eq!(listed(b.answer(b_call)), b_windows, "B's handle");

        b.run(|app| {
            Application::quit();
            app.settle().unwrap();
        });
        let exited = (a.run(|app| app.exited()), b.run(|app| app.exited()));
        assert_eq!(exited, (false, true), "exited (A, B)");
        b.stop();
        let a_call = a_handle.windows();
        assert_eq!(
            listed(a.answer(a_call)),
            a_windows,
            "A's handle after B's app ended"
        );
        a.stop();
    }

    /// Runs the ignored test `name` of this module alone in a child process. Every app thread's
    /// teardown disposes ids no thread owns, which wakes every UI thread of the process, so a
    /// test counting wakes cannot share its process with other tests.
    fn in_its_own_process(name: &str) {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("app::headless::tests::{name}"),
                "--ignored",
                "--test-threads=1",
            ])
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn a_sync_write_from_a_worker_wakes_only_the_app_whose_effect_reads_it() {
        in_its_own_process(
            "a_sync_write_from_a_worker_wakes_only_the_app_whose_effect_reads_it_alone",
        );
    }

    #[test]
    #[ignore = "run alone in a child process by a_sync_write_from_a_worker_wakes_only_the_app_whose_effect_reads_it"]
    fn a_sync_write_from_a_worker_wakes_only_the_app_whose_effect_reads_it_alone() {
        use floem_reactive::{Effect, SignalGet, SignalUpdate, SyncRwSignal};
        let (a, _a_handle) = AppThread::start();
        let (b, _b_handle) = AppThread::start();
        let signal = SyncRwSignal::new_sync(0);
        let seen = std::sync::Arc::new(std::sync::atomic::AtomicI32::new(0));
        a.run({
            let seen = seen.clone();
            move |app| {
                Effect::new(move |_| seen.store(signal.get(), std::sync::atomic::Ordering::SeqCst));
                app.settle().unwrap();
            }
        });

        std::thread::spawn(move || signal.set(7)).join().unwrap();
        let pending = |app: &mut HeadlessApp| {
            let woken = app.receiver.try_iter().count();
            (woken, app.pending().len())
        };
        let a_pending = a.run(pending);
        let b_pending = b.run(pending);
        assert_eq!(
            (a_pending, b_pending),
            ((1, 1), (0, 0)),
            "(wakes, pending items) of (A, B) after the write"
        );
        a.run(|app| app.settle().unwrap());
        assert_eq!(seen.load(std::sync::atomic::Ordering::SeqCst), 7);
        a.stop();
        b.stop();
    }

    #[test]
    fn each_apps_diagnostics_hold_only_what_its_thread_raised() {
        use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};
        let (a, a_handle) = AppThread::start();
        let (b, b_handle) = AppThread::start();
        a.run(|app| {
            let (x, y) = (RwSignal::new(0), RwSignal::new(0));
            let start = RwSignal::new(false);
            Effect::new(move |_| {
                x.get();
                if start.get_untracked() {
                    y.update(|v| *v += 1);
                }
            });
            Effect::new(move |_| {
                y.get();
                if start.get_untracked() {
                    x.update(|v| *v += 1);
                }
            });
            start.set(true);
            x.update(|v| *v += 1);
            app.settle().unwrap();
        });
        let kinds = |report: Result<crate::automation::DiagnosticsReport, _>| -> Vec<_> {
            report.unwrap().diagnostics.iter().map(|d| d.kind).collect()
        };
        let a_kinds = kinds(a.answer(a_handle.diagnostics()));
        let b_kinds = kinds(b.answer(b_handle.diagnostics()));
        assert_eq!(
            (a_kinds, b_kinds),
            (vec![crate::diagnostics::DiagnosticKind::RunLimit], vec![]),
            "diagnostics of (A, B)"
        );
        a.stop();
        b.stop();
    }

    #[test]
    fn a_scope_disposed_from_a_worker_stops_each_apps_reader_on_its_own_thread() {
        use floem_reactive::{Effect, Scope, SignalGet, SyncRwSignal};
        use std::sync::{Arc, Mutex};
        use std::thread::ThreadId;
        struct OnDrop(Arc<Mutex<Vec<ThreadId>>>);
        impl Drop for OnDrop {
            fn drop(&mut self) {
                self.0.lock().unwrap().push(std::thread::current().id());
            }
        }
        let (a, a_handle) = AppThread::start();
        let (b, b_handle) = AppThread::start();
        let (scope, signal) = a.run(|_| {
            let scope = Scope::new();
            (scope, scope.enter(|| SyncRwSignal::new_sync(0)))
        });
        let dropped: Arc<Mutex<Vec<ThreadId>>> = Default::default();
        let mut threads = Vec::new();
        for app in [&a, &b] {
            let dropped = dropped.clone();
            threads.push(app.run(move |app| {
                let on_drop = OnDrop(dropped);
                Effect::new(move |_| {
                    let _ = &on_drop;
                    signal.get();
                });
                app.settle().unwrap();
                std::thread::current().id()
            }));
        }
        std::thread::spawn(move || scope.dispose()).join().unwrap();
        for _ in 0..2 {
            a.run(|app| app.settle().unwrap());
            b.run(|app| app.settle().unwrap());
        }
        let mut dropped_on = dropped.lock().unwrap().clone();
        dropped_on.sort_by_key(|id| format!("{id:?}"));
        threads.sort_by_key(|id| format!("{id:?}"));
        assert_eq!(
            dropped_on, threads,
            "the threads each reader was dropped on"
        );
        let kinds = |report: Result<crate::automation::DiagnosticsReport, _>| -> Vec<_> {
            report.unwrap().diagnostics.iter().map(|d| d.kind).collect()
        };
        // Only builds with debug assertions raise diagnostics.
        let disposed = if cfg!(debug_assertions) {
            vec![crate::diagnostics::DiagnosticKind::DisposedReader]
        } else {
            Vec::new()
        };
        assert_eq!(
            (
                kinds(a.answer(a_handle.diagnostics())),
                kinds(b.answer(b_handle.diagnostics()))
            ),
            (disposed.clone(), disposed),
            "diagnostics of (A, B)"
        );
        a.stop();
        b.stop();
    }

    #[test]
    fn a_window_menu_set_on_a_test_thread_is_recorded() {
        let mut app = app()
            .open_window(|_| Empty::new().window_menu(every_kind_of_item), None)
            .run_headless();
        app.settle().unwrap();
        let window = app.windows()[0];
        let menu = app
            .window_menu(window)
            .expect("the window menu is recorded");
        assert_eq!(describe(&menu.items()), every_kind_of_item_described());
    }

    #[test]
    fn a_context_menu_shown_in_a_headless_app_is_recorded() {
        use crate::view::HasViewId;
        let target = std::rc::Rc::new(Cell::new(None));
        let mut app = app()
            .open_window(
                {
                    let target = target.clone();
                    move |_| {
                        let view = Empty::new()
                            .style(|s| s.size(100.0, 100.0))
                            .context_menu(every_kind_of_item);
                        target.set(Some(view.view_id()));
                        view
                    }
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        let window = app.windows()[0];
        assert!(
            app.context_menu(window).is_none(),
            "recorded before a click"
        );
        for state in [
            winit::event::ElementState::Pressed,
            winit::event::ElementState::Released,
        ] {
            app.send_window_event(
                window,
                winit::event::WindowEvent::PointerButton {
                    device_id: None,
                    state,
                    position: (10.0, 10.0).into(),
                    primary: true,
                    button: winit::event::ButtonSource::Mouse(winit::event::MouseButton::Right),
                    is_macos_activation_click: false,
                },
            );
        }
        app.settle().unwrap();
        let menu = app
            .context_menu(window)
            .expect("the context menu is recorded");
        assert_eq!(describe(&menu.items()), every_kind_of_item_described());
    }

    /// Sends the platform's event for the first item of the first window's menu.
    fn choose_first_window_menu_item(app: &mut HeadlessApp) {
        let window = app.windows()[0];
        let id = app.window_menu(window).unwrap().items()[0].id().clone();
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        crate::app::on_native_menu_event(muda::MenuEvent {
            id: muda::MenuId(id.0),
        });
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        crate::app::add_app_update_event(crate::app::AppUpdateEvent::MenuAction { action_id: id });
        app.settle().unwrap();
    }

    #[test]
    fn a_native_menu_event_for_a_window_menu_items_id_runs_its_action() {
        let ran = std::rc::Rc::new(Cell::new(0));
        let mut app = app()
            .open_window(
                {
                    let ran = ran.clone();
                    move |_| {
                        Empty::new().window_menu(move || {
                            let ran = ran.clone();
                            crate::Menu::new().item("Run", move |item| {
                                item.action(move || ran.set(ran.get() + 1))
                            })
                        })
                    }
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        choose_first_window_menu_item(&mut app);
        assert_eq!(ran.get(), 1);
    }

    /// A menu with the one item `text`.
    fn menu_with(text: &str, action: impl Fn() + 'static) -> crate::Menu {
        crate::Menu::new().item(text, move |item| item.action(action))
    }

    fn first_item(menu: Option<&crate::menu::items::Menu>) -> crate::menu::items::MenuId {
        menu.expect("a menu").items()[0].id().clone()
    }

    fn close_first_window(app: &mut HeadlessApp) {
        let window = app.windows()[0];
        app.handle.close_window(window, &app.event_loop);
        app.settle().unwrap();
    }

    fn app_that_stays() -> Application {
        Application::new_headless(crate::AppConfig::default().exit_on_close(false))
    }

    #[test]
    fn the_apps_menu_runs_its_actions_with_no_window() {
        let ran = Rc::new(RefCell::new(Vec::new()));
        let mut app = app_that_stays().run_headless();
        assert!(app.app_menu().is_none());
        let log = ran.clone();
        Application::set_menu(menu_with("Run", move || {
            log.borrow_mut()
                .push(crate::window::current::current_root().is_some());
        }));
        app.settle().unwrap();
        assert_eq!(app.handle.menu_bar.shown, Bar::App);

        let id = first_item(app.app_menu());
        app.choose_menu_item(&id);
        assert_eq!(*ran.borrow(), [false]);

        Window::open(|_| Empty::new(), None);
        app.settle().unwrap();
        app.choose_menu_item(&id);
        assert_eq!(
            *ran.borrow(),
            [false, false],
            "with a window without a menu"
        );
    }

    #[test]
    fn a_menu_set_before_the_app_runs_is_there() {
        Application::set_menu(menu_with("Run", || {}));
        let app = app_that_stays().run_headless();
        assert_eq!(app.app_menu().unwrap().items().len(), 1);
        assert_eq!(app.handle.menu_bar.shown, Bar::App);
    }

    #[test]
    fn an_apps_menu_opens_a_window_whose_own_menu_takes_the_bar() {
        Application::set_menu(menu_with("New Window", || {
            Window::open(
                |_| Empty::new().window_menu(|| menu_with("Own", || {})),
                None,
            );
        }));
        let mut app = app_that_stays().run_headless();
        let id = first_item(app.app_menu());
        app.choose_menu_item(&id);
        app.settle().unwrap();
        let window = app.windows()[0];
        assert_eq!(app.handle.menu_bar.shown, Bar::Window(window));

        close_first_window(&mut app);
        assert_eq!(app.handle.menu_bar.shown, Bar::App);
        app.choose_menu_item(&id);
        app.settle().unwrap();
        assert_eq!(app.windows().len(), 1);
    }

    #[test]
    fn an_apps_menu_set_behind_a_windows_own_shows_once_the_window_is_gone() {
        let mut app = app_that_stays()
            .open_window(
                |_| Empty::new().window_menu(|| menu_with("Own", || {})),
                None,
            )
            .run_headless();
        app.settle().unwrap();
        let window = app.windows()[0];
        assert_eq!(app.handle.menu_bar.shown, Bar::Window(window));
        let own = first_item(app.window_menu(window));

        Application::set_menu(menu_with("Run", || {}));
        app.settle().unwrap();
        assert_eq!(app.handle.menu_bar.shown, Bar::Window(window));
        assert_eq!(first_item(app.window_menu(window)), own);

        close_first_window(&mut app);
        assert_eq!(app.handle.menu_bar.shown, Bar::App);
    }

    #[test]
    fn the_last_menu_set_for_the_app_is_the_one_it_has() {
        let ran = Rc::new(RefCell::new(Vec::new()));
        let mut app = app_that_stays().run_headless();
        let mut ids = Vec::new();
        for text in ["first", "second"] {
            let log = ran.clone();
            Application::set_menu(menu_with(text, move || log.borrow_mut().push(text)));
            app.settle().unwrap();
            ids.push(first_item(app.app_menu()));
        }
        assert_eq!(app.app_menu().unwrap().items().len(), 1);
        crate::app::add_app_update_event(AppUpdateEvent::MenuAction {
            action_id: ids[0].clone(),
        });
        app.choose_menu_item(&ids[1]);
        assert_eq!(*ran.borrow(), ["second"]);
    }

    #[test]
    fn an_effect_keeps_the_apps_menu_up_to_date() {
        let mut app = app_that_stays().run_headless();
        let name = RwSignal::new("before");
        Effect::new(move |_| {
            Application::set_menu(menu_with(name.get(), || {}));
        });
        app.settle().unwrap();
        name.set("after");
        app.settle().unwrap();
        let items = app.app_menu().unwrap().items();
        let crate::menu::items::MenuItemKind::MenuItem(item) = &items[0] else {
            panic!("{items:?}");
        };
        assert_eq!(item.text(), "after");
    }

    #[test]
    fn the_window_that_has_the_focus_decides_whose_menu_shows() {
        let mut app = app_that_stays()
            .open_window(
                |_| Empty::new().window_menu(|| menu_with("Own", || {})),
                None,
            )
            .open_window(|_| Empty::new(), None)
            .run_headless();
        Application::set_menu(menu_with("Run", || {}));
        app.settle().unwrap();
        let [with, without] = app.windows()[..] else {
            panic!("two windows");
        };
        for (window, shown) in [(with, Bar::Window(with)), (without, Bar::App)] {
            app.send_window_event(window, WindowEvent::Focused(true));
            assert_eq!(app.handle.menu_bar.shown, shown);
            app.send_window_event(window, WindowEvent::Focused(false));
            assert_eq!(
                app.handle.menu_bar.shown, shown,
                "while a dialog has the focus"
            );
        }
    }

    #[test]
    fn an_app_that_sets_no_menu_has_the_bare_one_after_its_last_window() {
        let mut app = app_that_stays()
            .open_window(
                |_| Empty::new().window_menu(|| menu_with("Own", || {})),
                None,
            )
            .run_headless();
        app.settle().unwrap();
        close_first_window(&mut app);
        assert_eq!(app.handle.menu_bar.shown, Bar::Bare);
        assert!(app.app_menu().is_none());
    }

    #[test]
    fn an_item_of_a_windows_menu_is_chosen_in_a_submenu_and_only_if_enabled() {
        let ran = Rc::new(RefCell::new(Vec::new()));
        let log = ran.clone();
        let mut app = app()
            .open_window(
                move |_| {
                    Empty::new().window_menu(move || {
                        let (on, off) = (log.clone(), log.clone());
                        crate::Menu::new().submenu("File", move |menu| {
                            menu.item("On", move |item| {
                                item.action(move || {
                                    on.borrow_mut().push(Window::current().id());
                                })
                            })
                            .item("Off", move |item| {
                                item.enabled(false)
                                    .action(move || off.borrow_mut().push(None))
                            })
                        })
                    })
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        let window = app.windows()[0];
        let items = app.window_menu(window).unwrap().items();
        let crate::menu::items::MenuItemKind::Submenu(file) = &items[0] else {
            panic!("{items:?}");
        };
        for item in file.items() {
            app.choose_menu_item(item.id());
        }
        assert_eq!(*ran.borrow(), [Some(window)]);
    }

    #[test]
    #[should_panic(expected = "no menu has the item")]
    fn an_item_that_no_menu_has_is_not_chosen() {
        let mut app = app_that_stays().run_headless();
        app.choose_menu_item(&crate::menu::items::MenuId::new("none"));
    }

    #[test]
    fn a_theme_set_before_the_app_is_made_is_that_of_its_windows() {
        for theme in [Theme::Dark, Theme::Light] {
            Application::set_global_theme(theme);
            let mut app = app_that_stays()
                .open_window(|_| Empty::new(), None)
                .run_headless();
            let theme_of = |window| Window::from(window).theme();
            assert_eq!(theme_of(app.windows()[0]), Some(theme));
            Window::open(|_| Empty::new(), None);
            app.settle().unwrap();
            assert_eq!(theme_of(app.windows()[1]), Some(theme));
        }
    }

    #[test]
    fn a_window_asked_for_before_the_app_is_made_opens_as_it_runs() {
        Window::open(|_| Empty::new(), None);
        let app = app_that_stays().run_headless();
        assert_eq!(app.windows().len(), 1);
    }

    #[test]
    fn a_timer_asked_for_before_the_app_is_made_runs() {
        let ran = Rc::new(Cell::new(false));
        let run = ran.clone();
        Timer::after(Duration::from_millis(20), move || run.set(true));
        let mut app = app_that_stays().run_headless();
        app.advance_clock(Duration::from_millis(30));
        assert!(ran.get());
    }

    #[test]
    fn a_window_menu_set_before_the_app_is_made_is_there() {
        Window::open(
            |window| {
                window.set_menu(crate::Menu::new().item("Run", |item| item));
                Empty::new()
            },
            None,
        );
        let app = app_that_stays().run_headless();
        let menu = app.window_menu(app.windows()[0]).expect("the menu");
        assert_eq!(menu.items().len(), 1);
    }

    /// A menu with one of each kind of item, every field set.
    fn every_kind_of_item() -> crate::Menu {
        use crate::menu::{
            AboutMetadataBuilder, Accelerator, Icon, NativeIcon, PredefinedMenuItem,
        };
        use ui_events::keyboard::{Code, Modifiers};
        crate::Menu::new()
            .item("Open", |item| {
                item.accelerator(Accelerator::new(
                    Some(Modifiers::META | Modifiers::SHIFT),
                    Code::KeyO,
                ))
            })
            .item("Wrap", |item| item.checked(true).enabled(false))
            .item("Red", |item| {
                item.icon(Icon::from_rgba(vec![255, 0, 0, 255], 1, 1).unwrap())
            })
            .item("Add", |item| item.native_icon(NativeIcon::Add))
            .separator()
            .predefined(&PredefinedMenuItem::copy(Some("Copy it")))
            .predefined(&PredefinedMenuItem::about(
                Some("About Demo"),
                Some(
                    AboutMetadataBuilder::new()
                        .name(Some("Demo"))
                        .version(Some("1.2"))
                        .authors(Some(vec!["A".to_string()]))
                        .build(),
                ),
            ))
            .submenu("More", |more| {
                more.native_icon(NativeIcon::Folder)
                    .item("Inner", |item| item)
            })
    }

    fn every_kind_of_item_described() -> Vec<String> {
        [
            "item Open enabled accelerator=Modifiers(META | SHIFT)+KeyO",
            "check Wrap disabled checked accelerator=none",
            "icon Red enabled icon=rgba 1x1 native=None accelerator=none",
            "icon Add enabled icon=none native=Some(Add) accelerator=none",
            "predefined Separator text=None about=None",
            "predefined Copy text=Some(\"Copy it\") about=None",
            "predefined About text=Some(\"About Demo\") about=Some(name=Some(\"Demo\") version=Some(\"1.2\") authors=Some([\"A\"]))",
            "submenu More enabled native=Some(Folder) [item Inner enabled accelerator=none]",
        ]
        .map(str::to_string)
        .to_vec()
    }

    fn accelerator(accelerator: Option<crate::menu::Accelerator>) -> String {
        accelerator.map_or("none".to_string(), |a| {
            format!("{:?}+{}", a.modifiers(), a.key())
        })
    }

    /// One line per item, its id left out; submenus nest in brackets.
    fn describe(items: &[crate::menu::items::MenuItemKind]) -> Vec<String> {
        use crate::menu::items::{IconSource, MenuItemKind};
        let on = |enabled: bool| if enabled { "enabled" } else { "disabled" };
        items
            .iter()
            .map(|item| match item {
                MenuItemKind::MenuItem(i) => format!(
                    "item {} {} accelerator={}",
                    i.text(),
                    on(i.is_enabled()),
                    accelerator(i.accelerator())
                ),
                MenuItemKind::Check(i) => format!(
                    "check {} {} {} accelerator={}",
                    i.text(),
                    on(i.is_enabled()),
                    if i.is_checked() {
                        "checked"
                    } else {
                        "unchecked"
                    },
                    accelerator(i.accelerator())
                ),
                MenuItemKind::Icon(i) => format!(
                    "icon {} {} icon={} native={:?} accelerator={}",
                    i.text(),
                    on(i.is_enabled()),
                    match i.icon().as_ref().map(|icon| icon.source().clone()) {
                        Some(IconSource::Rgba { width, height, .. }) =>
                            format!("rgba {width}x{height}"),
                        #[allow(unreachable_patterns)]
                        Some(_) => "other".to_string(),
                        None => "none".to_string(),
                    },
                    i.native_icon(),
                    accelerator(i.accelerator())
                ),
                MenuItemKind::Predefined(i) => format!(
                    "predefined {:?} text={:?} about={}",
                    i.kind(),
                    i.text(),
                    match i.about_metadata() {
                        Some(m) => format!(
                            "Some(name={:?} version={:?} authors={:?})",
                            m.name, m.version, m.authors
                        ),
                        None => "None".to_string(),
                    }
                ),
                MenuItemKind::Submenu(i) => format!(
                    "submenu {} {} native={:?} [{}]",
                    i.text(),
                    on(i.is_enabled()),
                    i.native_icon(),
                    describe(&i.items()).join(", ")
                ),
            })
            .collect()
    }

    /// The shortcut modifier: Cmd on macOS, Ctrl elsewhere.
    fn shortcut() -> winit::keyboard::ModifiersState {
        if cfg!(target_os = "macos") {
            winit::keyboard::ModifiersState::META
        } else {
            winit::keyboard::ModifiersState::CONTROL
        }
    }

    /// Sends the shortcut with `letter` to `window`.
    fn press_shortcut(app: &mut HeadlessApp, window: WindowId, letter: &str) {
        use winit::event::ElementState::{Pressed, Released};
        let state = shortcut();
        let code = match letter {
            "a" => winit::keyboard::KeyCode::KeyA,
            "c" => winit::keyboard::KeyCode::KeyC,
            "v" => winit::keyboard::KeyCode::KeyV,
            _ => unreachable!("no key for {letter}"),
        };
        app.send_window_event(window, mods(state));
        app.send_window_event(window, key(code, ch(letter), ch(letter), Pressed, false));
        app.send_window_event(window, key(code, ch(letter), ch(letter), Released, false));
        app.send_window_event(window, mods(winit::keyboard::ModifiersState::empty()));
        app.settle().unwrap();
    }

    /// An app with one focused text input holding `text`, and that input's buffer.
    fn text_input_app(text: &str) -> (HeadlessApp, floem_reactive::RwSignal<String>) {
        use crate::view::HasViewId;
        let buffer = floem_reactive::RwSignal::new(text.to_string());
        let mut app = app()
            .open_window(
                move |_| {
                    let input = crate::views::TextInput::new_rw(buffer);
                    input.view_id().request_focus();
                    input
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        (app, buffer)
    }

    #[test]
    fn a_copy_in_one_text_input_pastes_in_another_of_the_same_app_only() {
        use crate::view::{HasViewId, ParentView};
        use floem_reactive::SignalGet;
        let from = floem_reactive::RwSignal::new("copied".to_string());
        let to = floem_reactive::RwSignal::new(String::new());
        let to_id = std::rc::Rc::new(Cell::new(None));
        let (started, other_started) = std::sync::mpsc::channel();
        let (paste, other_paste) = std::sync::mpsc::channel::<()>();
        let other = std::thread::spawn(move || {
            let (mut other, buffer) = text_input_app("");
            started.send(()).unwrap();
            other_paste.recv().unwrap();
            let window = other.windows()[0];
            press_shortcut(&mut other, window, "v");
            buffer.get_untracked()
        });
        other_started.recv().expect("the other app started");
        let mut app = app()
            .open_window(
                {
                    let to_id = to_id.clone();
                    move |_| {
                        let from_input = crate::views::TextInput::new_rw(from);
                        let to_input = crate::views::TextInput::new_rw(to);
                        from_input.view_id().request_focus();
                        to_id.set(Some(to_input.view_id()));
                        crate::views::Stack::vertical().children((from_input, to_input))
                    }
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        let window = app.windows()[0];
        press_shortcut(&mut app, window, "a");
        press_shortcut(&mut app, window, "c");
        to_id.get().unwrap().request_focus();
        app.settle().unwrap();
        press_shortcut(&mut app, window, "v");
        assert_eq!(to.get_untracked(), "copied", "pasted in the same app");
        paste.send(()).unwrap();

        let other = other.join().expect("the other app's thread");
        assert_eq!(other, "", "pasted in another app");
    }

    #[test]
    fn a_headless_window_asking_for_paint_queues_no_frame() {
        let mut app = app().open_window(|_| Empty::new(), None).run_headless();
        app.settle().unwrap();
        let window = app.windows()[0];
        let handle = app.handle.window_handles.get_mut(&window).unwrap();
        handle.window_state.request_paint = true;
        std::thread::sleep(Duration::from_millis(20));
        app.handle.handle_updates_for_all_windows_budgeted(
            std::time::Instant::now(),
            Duration::from_secs(1),
        );
        let queued = super::super::APP_UPDATE_EVENTS.with(|events| events.borrow().len());
        assert_eq!(queued, 0, "app update events queued by an update pass");
    }

    /// Takes longer than an update pass of a real window may.
    #[derive(Debug)]
    struct Slow;

    impl crate::easing::Easing for Slow {
        fn eval(&self, time: f64) -> f64 {
            std::thread::sleep(Duration::from_millis(6));
            time
        }
    }

    #[test]
    fn an_event_returns_while_a_view_with_slow_styles_animates() {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let is_red = RwSignal::new(false);
            let view = move |_| {
                Empty::new().style(move |s| {
                    let color = if is_red.get() { css::RED } else { css::BLUE };
                    s.size(100, 50)
                        .background(color)
                        .transition(Background, Transition::new(Duration::from_secs(1), Slow))
                })
            };
            let mut harness = HeadlessHarness::open(view, (200., 100.));
            is_red.set(true);
            harness.pointer_move(20., 20.);
            harness.pointer_move(30., 20.);
            sender.send(()).unwrap();
        });
        let returned = receiver.recv_timeout(Duration::from_secs(60));
        assert!(returned.is_ok(), "the event does not return");
    }
}
