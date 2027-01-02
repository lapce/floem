#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashMap;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    mem,
    rc::Rc,
    sync::Arc,
};

#[cfg(feature = "crossbeam")]
use crossbeam::channel::bounded as sync_channel;
#[cfg(not(feature = "crossbeam"))]
use std::sync::mpsc::sync_channel;

use crate::accessibility::{WindowSemantics, remove_window_semantics, set_window_semantics};
use crate::event::Phases;
use crate::event::{CustomEvent, ScrollTo, UpdatePhaseEvent};
use crate::platform::menu_types::{Menu, MenuId};
use crate::style::recalc::StyleReason;
use crate::style::{StyleSelector, StyleSelectors};
#[cfg(target_os = "windows")]
use muda::MenuTheme as MudaMenuTheme;

use crate::platform::{Duration, Instant};
use ui_events::keyboard::{Key, Modifiers, NamedKey};
use ui_events::pointer::PointerEvent;
use ui_events_winit::{WindowEventReducer, WindowEventTranslation};

use winit::window::{
    ImeCapabilities, ImeEnableRequest, ImeHint, ImePurpose, ImeRequest, ImeRequestData,
};

use floem_reactive::{Effect, Runtime, RwSignal, Scope, SignalGet, SignalUpdate, place};
use floem_renderer::gpu_resources::GpuResources;
use floem_renderer::{FinishedFrame, Renderer};
use peniko::color::palette;
use peniko::kurbo::{self, Point, Size};
use winit::{
    cursor::CursorIcon,
    dpi::{LogicalPosition, LogicalSize, PhysicalSize},
    event::Ime,
    monitor::MonitorHandle,
    window::{Window, WindowId},
};

use super::clock::Clock;
use super::current::set_current_root;
use super::frame_clock::{FrameClock, Next, frame_of};
use super::gesture::wants_momentum;
use super::id::{WindowUpdate, update_window};
use super::state::{PendingFocus, WindowState};
use super::tracking::{
    remove_window_id_mapping, store_app_scale, store_shown_theme, store_window_id_mapping,
};
use crate::app::{AppUpdateEvent, MenuWrapper, add_app_update_event};
use crate::platform::context_menu::BuiltinMenu;
use crate::timer::FrameAction;
use crate::view::{LayoutTree, VIEW_STORAGE};
use crate::{
    Application,
    app::UserEvent,
    context::{FrameUpdate, PaintState, StyleCx, UpdateCx},
    event::{
        Event, FileDragEvent, GlobalEventCx, ImeEvent, LayoutChanged, PointerWheelEvent, RouteCx,
        ScrollDelta, ScrollPhase, ScrollSource, VisualChanged, WindowEvent, clear_hit_test_cache,
    },
    inspector::{
        self, Capture, CaptureState, CapturedView,
        profiler::{Profile, ProfileEvent},
    },
    message::{
        CENTRAL_DEFERRED_UPDATE_MESSAGES, CENTRAL_UPDATE_MESSAGES, DEFERRED_UPDATE_MESSAGES,
        StateQueue, UPDATE_MESSAGES, UpdateMessage, hold_if_waiting, released_requests_routed,
        update_view,
    },
    style::{CursorStyle, Style},
    view::{IntoView, View, ViewId},
};

/// How often an update goes round for views that never come to rest.
pub(crate) const MAX_UPDATE_ROUNDS: usize = 32;
/// How often a window handles the messages that came of its messages before it goes on to its
/// layout. A chain of ten is a long one.
const MAX_MESSAGE_ROUNDS: usize = 100;

/// The top-level window handle that owns the winit `Window`.
/// Meant only for use with the root view of the application.
/// Owns the [`WindowState`] and is responsible for
/// - processing all requests to update the [`WindowState`] from the reactive system
/// - processing all requests to update the animation state from the reactive system
/// - requesting a new animation frame from the backend
pub(crate) struct WindowHandle {
    pub(crate) window: Arc<dyn winit::window::Window>,
    window_id: WindowId,
    /// The root view ID for this window.
    pub(crate) id: ViewId,
    /// Reactive Scope for this `WindowHandle`
    scope: Scope,
    pub(crate) window_state: WindowState,
    pub(crate) paint_state: PaintState,
    size: RwSignal<Size>,
    /// A turn of the wheel leaves messages for the end of the update too, and many come at once.
    last_input_was_wheel: bool,
    pub(crate) profile: Option<Profile>,
    is_maximized: bool,
    pub(crate) transparent: bool,
    pub(crate) modifiers: Modifiers,
    /// The keyboard that automation's physical key input types on, and its pending dead key.
    pub(crate) simulated_keyboard: crate::keyboard_layout::SimulatedKeyboard,
    /// Whether the window last allowed IME.
    pub(crate) ime_allowed: bool,
    /// The place of the caret that the window last told the system for the input method's window,
    /// in the window's own coordinates. The system forgets it when input methods are turned off.
    ime_cursor_area: kurbo::Rect,
    pub(crate) context_menu: BuiltinMenu,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) window_menu_actions: HashMap<MenuId, Box<dyn Fn()>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) window_menu: Option<Menu>,
    pub(crate) event_reducer: WindowEventReducer,
    pub(crate) file_drag: super::file_drag::FileDrag,
    pub(crate) activation_clicks: super::activation_click::ActivationClicks,
    /// Whether a [`Window::focus`](crate::Window::focus) request reaches the window.
    pub(crate) activate: bool,
    pub(crate) gpu_resources: Option<GpuResources>,
    pub(crate) frame_clock: FrameClock,
    /// The monitor the length of a frame was read from.
    monitor: Option<MonitorHandle>,
    /// What [`Timer::next_frame`](crate::Timer::next_frame) asked for, in order.
    pub(crate) frame_actions: Vec<FrameAction>,
    /// A headless frame was painted for a request not yet cleared.
    painted_request: bool,
    pub(crate) paints_headless_frames: bool,
    /// The app's current pump has painted this headless window.
    pub(crate) painted_in_pump: bool,
    is_occluded: bool,
    /// The window was told to be minimized no more, and is not back yet.
    is_coming_back: bool,
    focuses_once_back: bool,
    /// A headless window's paint state never gets a renderer, so it does not render: rendering
    /// would queue a frame event on every update pass and never paint. It creates no platform
    /// menus either; it records them.
    pub(crate) headless: bool,
    /// Whether the window was last told to be shown.
    shown: bool,
    /// Whether a swipe on a touchpad goes on by floem's own doing, since the system leaves it to
    /// the app.
    pub(crate) makes_momentum: bool,
    /// Where this turn of the event loop put the window's frame.
    put_at: Option<Point>,
    /// The size the platform last applied at once, until the window is laid out at it.
    size_applied: Option<PhysicalSize<u32>>,
    told_of_no_rest: bool,
    /// Whether the window was told to close. What it is told after that is dropped.
    closing: bool,
    /// The last context menu a headless window was asked to show.
    pub(crate) recorded_context_menu: Option<Menu>,
    /// The window menu as the platform installed it, kept alive while it is installed.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    native_window_menu: Option<muda::Menu>,
    /// Whether the menu bar has yet to get `native_window_menu` as it is now.
    #[cfg(target_os = "macos")]
    native_window_menu_changed: bool,
    live_resize_until: Option<Instant>,
    title: String,
    #[cfg(feature = "accessibility")]
    pub(crate) accessibility: Option<crate::platform_accessibility::WindowAdapter>,
}

/// What a window's handle is built from besides its view, its menu and its paint state.
struct WindowParts {
    root: ViewId,
    window: Arc<dyn Window>,
    /// The window's size in logical pixels.
    size: Size,
    os_scale: f64,
    /// Whether the app's view goes under the built-in context menu's views.
    mount_context_menu: bool,
    gpu_resources: Option<GpuResources>,
    apply_default_theme: bool,
    transparent: bool,
    title: String,
    /// The theme the window was asked to open in.
    theme: Option<winit::window::Theme>,
    headless: bool,
}

/// What a headless window follows of its config.
pub(crate) struct HeadlessConfig {
    pub(crate) apply_default_theme: bool,
    pub(crate) transparent: bool,
    pub(crate) font_embolden: crate::text::FontEmbolden,
    pub(crate) title: String,
    pub(crate) theme: Option<winit::window::Theme>,
}

impl Default for HeadlessConfig {
    /// A harness's window, which has no config.
    fn default() -> Self {
        Self {
            apply_default_theme: true,
            transparent: false,
            font_embolden: crate::text::FontEmbolden::Fixed(0.0),
            title: String::new(),
            theme: None,
        }
    }
}

impl Drop for WindowHandle {
    fn drop(&mut self) {
        VIEW_STORAGE.with_borrow_mut(|s| {
            s.box_tree.remove(&self.id);
        })
    }
}

impl WindowHandle {
    const LIVE_RESIZE_IDLE_TIMEOUT: Duration = Duration::from_millis(120);

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        window: Box<dyn winit::window::Window>,
        gpu_resources: Option<GpuResources>,
        required_features: wgpu::Features,
        backends: Option<wgpu::Backends>,
        view_fn: impl FnOnce(winit::window::WindowId) -> Box<dyn View> + 'static,
        transparent: bool,
        apply_default_theme: bool,
        font_embolden: crate::text::FontEmbolden,
        title: String,
        theme: Option<winit::window::Theme>,
    ) -> Self {
        let window: Arc<dyn Window> = window.into();
        let os_scale = window.scale_factor();
        let size: LogicalSize<f64> = window.surface_size().to_logical(os_scale);
        let size = Size::new(size.width, size.height);
        let mut window_handle = Self::build(
            WindowParts {
                root: ViewId::new_root(),
                window,
                size,
                os_scale,
                mount_context_menu: true,
                gpu_resources: gpu_resources.clone(),
                apply_default_theme,
                transparent,
                title,
                theme,
                headless: false,
            },
            BuiltinMenu::new,
            view_fn,
            |window, size| {
                Self::new_paint_state(
                    window,
                    gpu_resources,
                    os_scale,
                    size,
                    font_embolden,
                    transparent,
                    required_features,
                    backends,
                )
            },
        );
        let paint_state_initialized =
            matches!(window_handle.paint_state, PaintState::Initialized { .. });
        let size = window_handle.size;
        // Start-up passes differ from a headless window's on purpose: only a real window gets
        // an accessibility adapter, a renderer, and `ThemeChanged` and `Resized` at start.
        #[cfg(feature = "accessibility")]
        {
            window_handle.accessibility =
                crate::platform_accessibility::WindowAdapter::new(&*window_handle.window);
        }
        window_handle
            .window_state
            .set_root_size(size.get_untracked());
        window_handle.window_state.update_screen_size_bp();
        window_handle.process_update_no_paint();

        window_handle.event(Event::Window(WindowEvent::ThemeChanged(
            window_handle.window_state.light_dark_theme.get(),
        )));
        window_handle
            .window_state
            .mark_style_dirty_selector(window_handle.id.element_id(), StyleSelector::DarkMode);
        window_handle.size(size.get_untracked());
        // Shows the window, so what it was told while its view was built has to be done.
        if paint_state_initialized {
            window_handle.init_renderer();
        }
        window_handle.set_window_semantics();
        window_handle
    }

    #[cfg(feature = "skia")]
    #[allow(clippy::too_many_arguments)]
    fn new_paint_state(
        window: Arc<dyn Window>,
        _gpu_resources: Option<GpuResources>,
        os_scale: f64,
        size: Size,
        font_embolden: crate::text::FontEmbolden,
        _transparent: bool,
        _required_features: wgpu::Features,
        _backends: Option<wgpu::Backends>,
    ) -> PaintState {
        PaintState::new_skia(window, os_scale, size, font_embolden)
    }

    #[cfg(not(feature = "skia"))]
    #[allow(clippy::too_many_arguments)]
    fn new_paint_state(
        window: Arc<dyn Window>,
        gpu_resources: Option<GpuResources>,
        os_scale: f64,
        size: Size,
        font_embolden: crate::text::FontEmbolden,
        transparent: bool,
        required_features: wgpu::Features,
        backends: Option<wgpu::Backends>,
    ) -> PaintState {
        if let Some(resources) = gpu_resources {
            let surface =
                later_window_surface(resources.instance.create_surface(Arc::clone(&window)));
            match surface {
                Some(surface) => PaintState::new(
                    window,
                    surface,
                    resources,
                    os_scale,
                    size,
                    font_embolden,
                    transparent,
                ),
                None => PaintState::Initialized {
                    renderer: crate::paint::Renderer::new_cpu(
                        window,
                        os_scale,
                        size,
                        font_embolden,
                    ),
                },
            }
        } else {
            let gpu_resources_rx = GpuResources::request(
                move |window_id| {
                    Application::send_proxy_event(UserEvent::GpuResourcesUpdate { window_id });
                },
                required_features,
                backends,
                window.clone(),
            );
            PaintState::new_pending(window, gpu_resources_rx, size, font_embolden)
        }
    }

    /// Builds a window's handle: its root and scope, the app's view under the context menu, the
    /// window id mapping, the window state and the handle's fields. Real and headless windows
    /// both build theirs here; what differs is in `parts`, the menu, and the paint state, which
    /// `paint_state` makes from the window and its physical size.
    fn build(
        parts: WindowParts,
        context_menu: impl FnOnce(Scope) -> BuiltinMenu,
        view_fn: impl FnOnce(WindowId) -> Box<dyn View>,
        paint_state: impl FnOnce(Arc<dyn Window>, Size) -> PaintState,
    ) -> Self {
        let WindowParts {
            root: id,
            window,
            size: logical_size,
            os_scale,
            mount_context_menu,
            gpu_resources,
            apply_default_theme,
            transparent,
            title,
            theme,
            headless,
        } = parts;
        let window_id = window.id();
        let scope = Scope::new();
        super::current::scope_made(id, scope);
        let size = scope.create_rw_signal(logical_size);
        let opening_theme = theme.or_else(|| window.theme());
        let shown_theme = Rc::new(Cell::new(
            opening_theme.unwrap_or(winit::window::Theme::Light),
        ));
        store_shown_theme(id, shown_theme.clone());
        // Before the view is built, so its function can ask and tell its own window.
        store_window_id_mapping(id, window_id, &window);
        let is_maximized = crate::platform::maximized::is_maximized(&*window);

        set_current_root(id);

        let context_menu = context_menu(scope);
        let app_view = scope.enter(|| view_fn(window_id));
        let app_view_id = app_view.id();
        let view = if mount_context_menu {
            scope.enter(|| context_menu.mount(scope, app_view, size))
        } else {
            app_view
        };
        id.set_children([view]);
        id.set_view(WindowView { id }.into_any());

        let paint_state = paint_state(window.clone(), logical_size * os_scale);

        let mut window_state = WindowState::new(id, opening_theme, os_scale);
        window_state.light_dark_theme = shown_theme;
        if !apply_default_theme {
            window_state.drop_default_look();
        }
        window_state.theme_overriden = theme.is_some();
        window_state.app_view_id = Some(app_view_id);

        let monitor = window.current_monitor();
        let frame_clock = if headless {
            FrameClock::new(frame_of(monitor.as_ref()), false)
        } else {
            FrameClock::of(&*window, monitor.as_ref())
        };
        if !headless {
            id.keep_told_time();
        }

        let makes_momentum = !headless && wants_momentum(&*window);

        Self {
            window,
            window_id,
            id,
            scope,
            paint_state,
            size,
            last_input_was_wheel: false,
            window_state,
            is_maximized,
            transparent,
            profile: None,
            modifiers: Modifiers::default(),
            simulated_keyboard: Default::default(),
            ime_allowed: false,
            ime_cursor_area: kurbo::Rect::ZERO,
            context_menu,
            #[cfg(not(target_arch = "wasm32"))]
            window_menu_actions: HashMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            window_menu: None,
            event_reducer: WindowEventReducer::default(),
            file_drag: Default::default(),
            activation_clicks: Default::default(),
            activate: true,
            gpu_resources,
            frame_clock,
            monitor,
            frame_actions: Vec::new(),
            painted_request: false,
            paints_headless_frames: true,
            painted_in_pump: false,
            is_occluded: false,
            is_coming_back: false,
            focuses_once_back: false,
            headless,
            recorded_context_menu: None,
            shown: true,
            makes_momentum,
            put_at: None,
            size_applied: None,
            told_of_no_rest: false,
            closing: false,
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            native_window_menu: None,
            #[cfg(target_os = "macos")]
            native_window_menu_changed: false,
            live_resize_until: None,
            title,
            #[cfg(feature = "accessibility")]
            accessibility: None,
        }
    }

    /// Creates a headless WindowHandle for testing purposes.
    ///
    /// This constructor creates a WindowHandle with a MockWindow and no GPU resources,
    /// suitable for testing the event handling and view update logic without a real window.
    ///
    /// # Arguments
    /// * `root_id` - The root ViewId (from TestRoot)
    /// * `view` - The root view for this window
    /// * `size` - The virtual window size
    /// * `scale` - The window scale factor (default 1.0)
    pub(crate) fn new_headless(
        root_id: ViewId,
        view: impl IntoView,
        size_val: Size,
        os_scale: f64,
    ) -> Self {
        Self::new_headless_inner(root_id, view, size_val, os_scale, false)
    }

    /// The window's scope, which its teardown disposes.
    #[cfg(test)]
    pub(crate) fn scope(&self) -> Scope {
        self.scope
    }

    /// Shows the menu requested since the last call, as the app does at the end of an event-loop
    /// turn. Returns whether there was one.
    #[cfg(test)]
    pub(crate) fn show_pending_context_menu(&mut self) -> bool {
        let Some((menu, pos)) = self.context_menu.take_pending() else {
            return false;
        };
        self.show_context_menu(menu, pos);
        true
    }

    #[allow(unused_variables)]
    pub(crate) fn new_headless_inner(
        root_id: ViewId,
        view: impl IntoView,
        size_val: Size,
        os_scale: f64,
        with_context_menu: bool,
    ) -> Self {
        use super::mock::MockWindow;

        let mock_window = MockWindow::with_size(size_val.width as u32, size_val.height as u32);
        Self::new_headless_on(
            root_id,
            move || view.into_view().into_any(),
            Arc::new(mock_window),
            size_val,
            os_scale,
            with_context_menu,
            HeadlessConfig::default(),
        )
    }

    /// A handle on `window`, a mock platform window, with no GPU set-up: a mock's raw handle
    /// must never reach wgpu.
    #[allow(unused_variables)]
    pub(crate) fn new_headless_on(
        root_id: ViewId,
        build_view: impl FnOnce() -> Box<dyn View>,
        window: Arc<dyn Window>,
        size_val: Size,
        os_scale: f64,
        with_context_menu: bool,
        config: HeadlessConfig,
    ) -> Self {
        let mut window_handle = Self::build(
            WindowParts {
                root: root_id,
                window,
                size: size_val,
                os_scale,
                mount_context_menu: with_context_menu,
                gpu_resources: None,
                apply_default_theme: config.apply_default_theme,
                transparent: config.transparent,
                title: config.title,
                theme: config.theme,
                headless: true,
            },
            |scope| BuiltinMenu::headless(scope, with_context_menu),
            |_| build_view(),
            |window, size| {
                // A paint state that never initializes: its sender is dropped at once.
                let (tx, rx) = sync_channel(1);
                drop(tx);
                PaintState::new_pending(window, rx, size, config.font_embolden)
            },
        );
        let size = window_handle.size;

        // Start-up passes differ from a real window's on purpose: no renderer, no accessibility
        // adapter, and no `ThemeChanged` or `Resized` at start.
        window_handle
            .window_state
            .set_root_size(size.get_untracked());
        window_handle.window_state.update_screen_size_bp();

        // Run initial style and layout passes
        window_handle.process_update_messages();
        // Mark root view as needing style so initial style pass runs compute_combined
        // and populates has_style_selectors for selector detection
        window_handle.id.request_style(StyleReason::full_recalc());
        window_handle.process_update_messages();
        window_handle.style();
        window_handle.layout();
        window_handle.commit_box_tree();

        window_handle.set_window_semantics();
        window_handle
    }

    pub(crate) fn init_renderer(&mut self) {
        // On the web, we need to get the canvas size once. The size will be updated automatically
        // when the canvas element is resized subsequently. This is the correct place to do so
        // because the renderer is not initialized until now.
        #[cfg(target_arch = "wasm32")]
        {
            use winit::platform::web::WindowExtWeb;

            let rect = self.window.canvas().unwrap().get_bounding_client_rect();
            // let rect = canvas.get_bounding_client_rect();
            let size = LogicalSize::new(rect.width(), rect.height());
            self.size(Size::new(size.width, size.height));
        }
        // Now that the renderer is initialized, draw the first frame
        self.process_update_no_paint();
        if self.window_state.request_paint {
            self.paint_frame();
        }
        self.window.set_visible(self.shown);
        self.ask_for_frame(Instant::now());
    }

    pub fn event(&mut self, event: Event) {
        set_current_root(self.id.root());
        if event.is_pointer_down() && self.window_state.drag_tracker.is_flying_back() {
            // Before the press looks for the view it hits.
            self.window_state.end_drag_in_place();
            self.window_state.process_pending_box_tree_updates();
            self.window_state.commit_box_tree();
        }

        let root_element_id = self.window_state.root_view_id.element_id();
        let window_state = &mut self.window_state;
        self.context_menu.around_event(event, |event| {
            GlobalEventCx::new(window_state, root_element_id, event).route_window_event();
        });
    }

    /// Handles a key, a press, a move, a drop or what an input method does.
    ///
    /// Several can come before the window updates its views. Each meets what the one before it
    /// set, told, took away or gave the focus to. The style, the layout and the paint are one for
    /// all of them, but where the next one goes by them.
    pub(crate) fn input(&mut self, event: Event) {
        let key_up = match &event {
            Event::Key(key) if !key.state.is_down() => Some(key.code),
            _ => None,
        };
        if self.make_ready_for(&event) {
            self.event(event);
            self.settle_input();
        }
        if let Some(code) = key_up {
            self.window_state.trigger_goes_up(code);
        }
    }

    /// Does what `event` is to find done. Returns whether the window is still there for it.
    fn make_ready_for(&mut self, event: &Event) -> bool {
        // Timers and tasks may have run since the last one.
        self.settle_input();
        if self.goes_by_layout(event) {
            if self.has_pending_updates() {
                self.update_before_input();
            }
        } else if matches!(event, Event::Key(_) | Event::Ime(_))
            && self.key_target_waits_for_style()
        {
            self.settle_styles(MAX_UPDATE_ROUNDS);
            self.settle_input();
        }
        // The mouse can move a little while its wheel turns.
        if !matches!(event, Event::Pointer(PointerEvent::Move(_))) {
            self.last_input_was_wheel = matches!(event, Event::PointerWheel(_));
        }
        !self.closing
    }

    fn goes_by_layout(&self, event: &Event) -> bool {
        // A view that is new has no place yet.
        let is_new = self.window_state.has_new_listeners;
        // What an event before the wheel scrolls to would undo what the wheel does.
        let is_asked = self.has_deferred_update_messages()
            || CENTRAL_DEFERRED_UPDATE_MESSAGES.with_borrow(|msgs| !msgs.is_empty());
        let scrolls = is_asked && !self.last_input_was_wheel;
        match event {
            Event::PointerWheel(_) if scrolls => true,
            Event::Pointer(PointerEvent::Down(_) | PointerEvent::Up(_))
            | Event::FileDrag(FileDragEvent::Drop(_)) => true,
            Event::Pointer(_) | Event::PointerWheel(_) | Event::FileDrag(_) => is_new,
            Event::Key(key) => match key.key {
                Key::Named(NamedKey::Tab) => true,
                Key::Named(
                    NamedKey::ArrowUp
                    | NamedKey::ArrowDown
                    | NamedKey::ArrowLeft
                    | NamedKey::ArrowRight,
                ) if key.modifiers == Modifiers::ALT => true,
                _ => false,
            },
            _ => false,
        }
    }

    /// Whether a view that a key goes to may be about to hide or be disabled: its target or one
    /// around it.
    fn key_target_waits_for_style(&self) -> bool {
        let waiting = &self.window_state.style_dirty;
        if waiting.is_empty() {
            return false;
        }
        let target = self.window_state.key_target().map(|id| id.owning_id());
        std::iter::successors(target, |view| view.parent()).any(|view| waiting.contains_key(&view))
    }

    /// Handles what the last event left for the update that the next event is to meet.
    fn settle_input(&mut self) {
        if self.has_update_messages() {
            self.process_update_messages();
        }
        // Whether a view can have the focus is a matter of its style. And one that is gone gives
        // it back only where the app has no other to give it to, which can take a layout to tell.
        if self.window_state.pending_focus.is_some() || self.focus_is_unavailable() {
            self.update_before_input();
        }
    }

    /// The whole update, which gives up on views that never come to rest.
    fn update_before_input(&mut self) {
        self.process_update_budgeted(Instant::now(), Duration::MAX);
    }

    fn has_update_messages(&self) -> bool {
        CENTRAL_UPDATE_MESSAGES.with_borrow(|msgs| !msgs.is_empty())
            || UPDATE_MESSAGES.with_borrow(|msgs| msgs.contains_key(&self.id))
    }

    pub(crate) fn window_id(&self) -> WindowId {
        self.window_id
    }

    pub(crate) fn os_scale(&mut self, os_scale: f64) {
        self.window_state.os_scale = os_scale;
        self.monitor = self.window.current_monitor();
        self.frame_clock.read_frame(self.monitor.as_ref());
        let scale = self.window_state.effective_scale();
        self.paint_state.set_scale(scale);
        self.tell_ime_cursor_area();
        self.event(Event::Window(WindowEvent::ScaleChanged(scale)));
        self.window_state.request_paint = true;
        self.schedule_repaint();
        self.set_window_semantics();
    }

    fn ime_cursor_area(&self) -> (winit::dpi::Position, winit::dpi::Size) {
        let area = self
            .ime_cursor_area
            .scale_from_origin(self.window_state.user_scale);
        (
            LogicalPosition::new(area.x0, area.y0).into(),
            LogicalSize::new(area.width(), area.height()).into(),
        )
    }

    /// Tells the system where the caret is, if an input method is on.
    fn tell_ime_cursor_area(&self) {
        let capabilities = self.window.ime_capabilities();
        if capabilities.is_some_and(|capabilities| capabilities.cursor_area()) {
            let (position, size) = self.ime_cursor_area();
            let _ = self.window.request_ime_update(ImeRequest::Update(
                ImeRequestData::default().with_cursor_area(position, size),
            ));
        }
    }

    pub(crate) fn automation_info(&self) -> crate::automation::WindowInfo {
        crate::automation::WindowInfo {
            id: self.window_id,
            title: self.title.clone(),
            size: self.size.get_untracked() / self.window_state.user_scale,
            scale: self.window_state.effective_scale(),
            focused: self.window.has_focus(),
        }
    }

    /// Paints the current state into an image, or `None` when the renderer cannot capture.
    pub(crate) fn screenshot(&mut self) -> Option<crate::automation::Screenshot> {
        if self.headless {
            self.prepare_headless_capture()?;
        }
        if !matches!(self.paint_state, PaintState::Initialized { .. }) {
            return None;
        }
        self.process_update_no_paint();
        self.finish_updates();
        let previous = self.window_state.capture.take();
        let image = self.paint_captured();
        self.window_state.capture = previous;
        // The capture paint drew to an offscreen target; the window still shows the last frame.
        self.window_state.request_paint = true;
        self.schedule_repaint();
        crate::automation::Screenshot::from_image(&image?.image)
    }

    fn paint_captured(&mut self) -> Option<peniko::ImageBrush> {
        loop {
            self.window_state.capture = Some(CaptureState::default());
            match self.paint() {
                FinishedFrame::Captured(image) => return Some(image),
                FinishedFrame::Dropped if self.paint_state.renderer().needs_retry() => continue,
                FinishedFrame::Dropped | FinishedFrame::Presented => return None,
            }
        }
    }

    /// The work this window and its thread did since the previous call.
    pub(crate) fn take_counts(&mut self) -> crate::automation::WorkCounts {
        crate::automation::WorkCounts {
            effect_runs: floem_reactive::Runtime::take_effect_runs(),
            ..std::mem::take(&mut self.window_state.work)
        }
    }

    /// Brings a headless window's views up to date and gives it a renderer that draws into
    /// memory at the window's physical size.
    fn prepare_headless_capture(&mut self) -> Option<()> {
        self.process_scheduled_updates();
        self.process_update();
        let scale = self.window_state.effective_scale();
        let size = self.size.get_untracked() / self.window_state.user_scale * scale;
        let (width, height) = (size.width.round().max(1.0), size.height.round().max(1.0));
        let size = Size::new(width, height);
        match &mut self.paint_state {
            PaintState::Initialized { renderer } => renderer.resize(scale, size),
            PaintState::PendingGpuResources { font_embolden, .. } => {
                let renderer = floem_tiny_skia_renderer::TinySkiaRenderer::new_offscreen(
                    width as u32,
                    height as u32,
                    scale,
                    *font_embolden,
                )
                .ok()?;
                self.paint_state = PaintState::Initialized {
                    renderer: crate::paint::Renderer::TinySkia(renderer),
                };
            }
        }
        Some(())
    }

    /// Records the state [`crate::accessibility::tree_update`] reads for this window.
    fn set_window_semantics(&mut self) {
        set_window_semantics(
            self.id,
            WindowSemantics {
                focus: self.window_state.focus_state.current_path().last().copied(),
                scale: self.window_state.effective_scale(),
                title: self.title.clone(),
            },
        );
        #[cfg(feature = "accessibility")]
        crate::platform_accessibility::semantics_recorded(self);
    }

    pub(crate) fn set_theme(&mut self, theme: Option<winit::window::Theme>, change_from_os: bool) {
        if change_from_os && self.window_state.theme_overriden {
            // if the window theme has been set manually then changes from the os shouldn't do anything
            return;
        }
        self.window_state.mark_style_dirty_selector(
            self.window_state.root_view_id.element_id(),
            StyleSelector::DarkMode,
        );
        if let Some(theme) = theme {
            self.window_state.update_default_theme(theme);
            self.window_state.light_dark_theme.set(theme);
            if !change_from_os {
                self.window_state.theme_overriden = true
            }
            #[cfg(target_os = "windows")]
            {
                self.set_menu_theme_for_windows(theme);
            }
            // Mark dark mode changed if theme actually changed
            // if theme != old_theme {}
        } else {
            self.window_state.theme_overriden = false;
        }
        if !change_from_os {
            self.window.set_theme(theme);
        }
        self.id.request_style(StyleReason::inherited());
        if let Some(theme) = theme {
            self.event(Event::Window(WindowEvent::ThemeChanged(theme)));
        }
    }

    pub(crate) fn size(&mut self, size: Size) {
        let width_changed = (self.window_state.root_size.width - size.width).abs() > f64::EPSILON;
        self.size.set(size);

        // Update root size first so any style work triggered by resize observes
        // the new width instead of the previous frame's value.
        self.window_state.set_root_size(size);
        if width_changed {
            self.window_state.mark_style_dirty_with(
                self.window_state.root_view_id.element_id(),
                StyleReason::with_selectors(StyleSelectors::empty().responsive()),
            );
        }

        self.window_state.update_screen_size_bp();
        self.event(Event::Window(WindowEvent::Resized(size)));
        let scale = self.window_state.effective_scale();
        self.paint_state
            .resize(scale, size * self.window_state.os_scale);

        let is_maximized = crate::platform::maximized::is_maximized(&*self.window);
        if is_maximized != self.is_maximized {
            self.is_maximized = is_maximized;
            self.event(Event::Window(WindowEvent::MaximizeChanged(is_maximized)));
        }

        self.style();
        self.layout();
        self.commit_box_tree();
        self.process_update_no_paint();
        self.window_state.request_paint = true;
        self.schedule_repaint();
    }

    /// Takes the surface size, in physical pixels, that the platform's resize event carries.
    pub(crate) fn surface_resized(&mut self, size: PhysicalSize<u32>) {
        self.refresh_live_resize();
        let size: LogicalSize<f64> = size.to_logical(self.window_state.os_scale);
        self.size(Size::new(size.width, size.height));
    }

    pub(crate) fn end_turn(&mut self) {
        self.put_at = None;
    }

    /// Lays the window out at the surface size the platform applied at once to a request for one,
    /// for which it may send no event. Returns whether there is one and it is new.
    pub(crate) fn follow_applied_size(&mut self) -> bool {
        let Some(size) = self.size_applied.take() else {
            return false;
        };
        let current = self.size.get_untracked();
        let current: PhysicalSize<u32> =
            LogicalSize::new(current.width, current.height).to_physical(self.window_state.os_scale);
        if size == current {
            return false;
        }
        #[cfg(feature = "accessibility")]
        crate::platform_accessibility::window_event(
            self,
            &winit::event::WindowEvent::SurfaceResized(size),
        );
        self.surface_resized(size);
        true
    }

    pub(crate) fn refresh_live_resize(&mut self) {
        self.live_resize_until = Some(Instant::now() + Self::LIVE_RESIZE_IDLE_TIMEOUT);
    }

    fn live_resize_active(&self) -> bool {
        self.live_resize_until
            .is_some_and(|deadline| Instant::now() < deadline)
    }

    pub(crate) fn position(&mut self, point: Point) {
        self.event(Event::Window(WindowEvent::Moved(point)));
    }

    pub(crate) fn file_drag_dropped(&mut self, file_drag_event: FileDragEvent) {
        let event = Event::FileDrag(file_drag_event);
        // The views that this update moves are told while the files are still known.
        if !self.make_ready_for(&event) {
            return;
        }
        self.window_state.files_over = None;
        self.event(event);
        self.settle_input();
    }

    pub(crate) fn file_drag_start(&mut self, paths: Vec<std::path::PathBuf>, position: Point) {
        // What the pointer hovers would not count as entered.
        self.leave_all_hovered();
        let paths_rc: Rc<[std::path::PathBuf]> = paths.into();
        self.window_state.files_over = Some((paths_rc.clone(), position));
        // Dispatched as a move, which triggers hit testing
        self.input(Event::FileDrag(FileDragEvent::Move(
            crate::event::FileDragMoveEvent {
                paths: paths_rc,
                position,
            },
        )));
    }

    pub(crate) fn file_drag_move(&mut self, position: Point) {
        if let Some((paths, at)) = &mut self.window_state.files_over {
            *at = position;
            let paths = paths.clone();
            self.input(Event::FileDrag(FileDragEvent::Move(
                crate::event::FileDragMoveEvent { paths, position },
            )));
        }
    }

    pub(crate) fn file_drag_end(&mut self) {
        // The views left are told while the files are still known.
        self.leave_all_hovered();
        self.window_state.files_over = None;
        self.process_update();
    }

    /// Tells the hovered views that what hovers them, the pointer or files, has left them.
    fn leave_all_hovered(&mut self) {
        set_current_root(self.id.root());
        let root_element_id = self.window_state.root_view_id.element_id();
        GlobalEventCx::new(&mut self.window_state, root_element_id, Event::Extracted)
            .update_hover_from_path(&[]);
    }

    pub(crate) fn key_event(&mut self, key_event: crate::event::KeyEvent) {
        let is_altgr = key_event.key == Key::Named(NamedKey::AltGraph);
        if key_event.state.is_down() {
            self.stop_momentum();
            if is_altgr {
                self.modifiers.set(Modifiers::ALT_GRAPH, true);
            }
        } else if is_altgr {
            self.modifiers.set(Modifiers::ALT_GRAPH, false);
        }
        // winit hands over a key already queued behind a dead press as soon as this returns, so a
        // reset asked for while handling the press is applied in here.
        self.input(Event::Key(key_event));
    }

    fn reset_dead_keys(&mut self) {
        self.window.reset_dead_keys();
        self.simulated_keyboard.reset_dead_key();
    }

    /// The window events a physical key going down or up gives on `keyboard`.
    pub(crate) fn simulated_key_events(
        &self,
        keyboard: crate::keyboard_layout::Keyboard,
        code: ui_events::keyboard::Code,
        modifiers: Modifiers,
        state: ui_events::keyboard::KeyState,
    ) -> Vec<winit::event::WindowEvent> {
        self.simulated_keyboard
            .events(keyboard, code, modifiers, state, self.ime_allowed)
    }

    pub(crate) fn pointer_event(&mut self, pointer_event: PointerEvent) {
        match &pointer_event {
            PointerEvent::Down(_) => self.stop_momentum(),
            PointerEvent::Move(update) => {
                let point = update.current.logical_point();
                self.window_state.gestures.pointer_moved(point);
            }
            _ => {}
        }
        self.input(Event::Pointer(pointer_event));
    }

    /// The pointer came into the window at `point`, which can be with no move of its own, as when
    /// the window opened under it.
    pub(crate) fn pointer_entered(&mut self, point: Point) {
        self.window_state.last_pointer.0 = point;
        self.window_state.pointer_is_inside = true;
        self.event(Event::Window(WindowEvent::ChangeUnderCursor));
    }

    /// Handles a wheel event of the system's.
    pub(crate) fn wheel(&mut self, event: PointerWheelEvent) {
        // A finger on the touchpad or a turn of the wheel ends floem's own momentum.
        self.stop_momentum();
        let ends_swipe =
            event.source == ScrollSource::Touchpad && event.phase == ScrollPhase::Ended;
        if !self.make_ready_for(&Event::PointerWheel(event.clone())) {
            return;
        }
        self.route_wheel(event.clone());
        self.settle_input();
        if ends_swipe && self.makes_momentum {
            let now = self.id.now();
            self.window_state.gestures.begin_momentum(event, now);
        }
    }

    /// Routes a wheel event as a part of its gesture.
    fn route_wheel(&mut self, mut event: PointerWheelEvent) {
        let now = self.id.now();
        self.window_state.gestures.begin(&mut event, now, self.id);
        self.event(Event::PointerWheel(event));
        self.window_state.gestures.end();
    }

    fn stop_momentum(&mut self) {
        if let Some(event) = self.window_state.gestures.stop_momentum() {
            self.route_wheel(event);
        }
    }

    /// Takes the momentum of a swipe on by a frame.
    fn go_on_with_momentum(&mut self) {
        let now = self.id.now();
        let pointer = self.window_state.last_pointer.0;
        let gestures = &mut self.window_state.gestures;
        let Some(event) = gestures.momentum_at(now, pointer) else {
            return;
        };
        self.route_wheel(event);
        if self.window_state.gestures.momentum_is_spent(self.id) {
            self.stop_momentum();
        }
    }

    /// A wheel event where the pointer is.
    pub(crate) fn simulated_wheel(
        &mut self,
        delta: ScrollDelta,
        phase: ScrollPhase,
        source: ScrollSource,
    ) {
        let event = winit::event::WindowEvent::MouseWheel {
            device_id: None,
            delta: winit::event::MouseScrollDelta::LineDelta(0.0, 0.0),
            phase: winit::event::TouchPhase::Moved,
            source: winit::event::ScrollSource::Unknown,
        };
        let scale = self.window_state.effective_scale();
        let now = self.id.now();
        let reduced = self.event_reducer.reduce_at(scale, &event, now);
        if let Some(WindowEventTranslation::Pointer(PointerEvent::Scroll(mut scroll))) = reduced {
            scroll.delta = delta;
            self.wheel(PointerWheelEvent::new(scroll, phase, source));
        }
    }

    /// Puts the window's menu in the menu bar, if the bar showed `another` until now or the menu
    /// has changed.
    #[cfg(target_os = "macos")]
    pub(crate) fn show_menu_in_bar(&mut self, another: bool) {
        let changed = mem::take(&mut self.native_window_menu_changed);
        if (another || changed)
            && let Some(native) = &self.native_window_menu
        {
            native.init_for_nsapp();
        }
    }

    pub(crate) fn focused(&mut self, focused: bool) {
        if focused {
            // A request that is still to come would take the focus from where it goes next.
            self.is_coming_back = false;
            self.focuses_once_back = false;
            self.event(Event::Window(WindowEvent::FocusGained));
        } else {
            // Their releases go to another window.
            self.window_state.trigger_presses.clear();
            if mem::take(&mut self.window_state.key_trigger_state) {
                for id in self.window_state.focus_state.current_path().to_vec() {
                    self.window_state
                        .mark_style_dirty_selector(id, StyleSelector::Active);
                }
            }
            self.event(Event::Window(WindowEvent::FocusLost));
        }
    }

    fn style(&mut self) {
        // Capture a single timestamp for the entire style pass.
        // All views in this frame see the same `now`, which is both cheaper
        // (avoids per-view syscall) and more correct (no sub-frame jitter).
        self.window_state.frame_start = self.id.now();

        // Loop until no more views need styling
        // This handles the case where styling a parent marks children dirty
        // (e.g., when inherited properties change)
        loop {
            // Build explicit traversal order
            let traversal = self.window_state.build_style_traversal(self.id);
            if traversal.is_empty() {
                break;
            }

            // Style each view in order, passing the global change for first iteration
            for (view_id, mut traversal_reason) in traversal {
                // A mark that arrived since the traversal was built, from a view styled earlier
                // in this pass, is styled now rather than in another pass.
                if let Some(pending) = self.window_state.style_dirty.remove(&view_id) {
                    traversal_reason.merge(pending);
                }
                let cx = &mut StyleCx::new(&mut self.window_state, view_id, traversal_reason);
                cx.style_view();
            }
            if self.window_state.capture.is_some() {
                self.window_state.style_dirty.clear();
                // we need to break if capture because when capturing we style all views so no need to loop here.
                // we style all views so that the capture can accurately report how long a full style takes
                break;
            }
        }

        // Clear pending child changes after style pass completes
        let root_element_id = self.window_state.root_view_id.element_id();
        let event = Event::Window(WindowEvent::UpdatePhase(UpdatePhaseEvent::Style));
        GlobalEventCx::new(&mut self.window_state, root_element_id, event).route_window_event();
    }

    fn layout(&mut self) -> Duration {
        let start = Instant::now();
        self.window_state.has_new_listeners = false;
        // An effect that changes the layout tree can't run while the layout has it borrowed.
        Runtime::batch_without_flush(|| self.window_state.compute_layout());
        let taffy_duration = start.elapsed();

        // Update box tree from layout after layout completes
        self.window_state.update_box_tree_from_layout();

        let root_element_id = self.window_state.root_view_id.element_id();
        let event = Event::Window(WindowEvent::UpdatePhase(UpdatePhaseEvent::Layout));
        GlobalEventCx::new(&mut self.window_state, root_element_id, event).route_window_event();

        taffy_duration
    }

    fn update_box_tree_from_layout(&mut self) {
        self.window_state.update_box_tree_from_layout();
        let root_element_id = self.window_state.root_view_id.element_id();
        let event = Event::Window(WindowEvent::UpdatePhase(UpdatePhaseEvent::BoxTreeUpdate));
        GlobalEventCx::new(&mut self.window_state, root_element_id, event).route_window_event();
    }

    fn process_pending_box_tree_updates(&mut self) {
        self.window_state.process_pending_box_tree_updates();
        let root_element_id = self.window_state.root_view_id.element_id();
        let event = Event::Window(WindowEvent::UpdatePhase(
            UpdatePhaseEvent::BoxTreePendingUpdates,
        ));
        GlobalEventCx::new(&mut self.window_state, root_element_id, event).route_window_event();
    }

    fn commit_box_tree(&mut self) -> Duration {
        let start = Instant::now();
        self.window_state.commit_box_tree();
        self.window_state.needs_box_tree_commit = false;

        let has_layout_listener: smallvec::SmallVec<[ViewId; 64]> = self
            .window_state
            .listeners
            .get(&LayoutChanged::listener_key())
            .into_iter()
            .flatten()
            .copied()
            .collect();
        for id in has_layout_listener {
            if let Some(layout) = id.layout() {
                let new_box = kurbo::Rect::from_origin_size(
                    (layout.location.x as f64, layout.location.y as f64),
                    (layout.size.width as f64, layout.size.height as f64),
                );
                let new_content_box = kurbo::Rect::from_origin_size(
                    (layout.content_box_x() as f64, layout.content_box_y() as f64),
                    (
                        layout.content_box_width() as f64,
                        layout.content_box_height() as f64,
                    ),
                );
                let new_layout = LayoutChanged {
                    new_box,
                    new_content_box,
                };
                let (old_layout, element_id) = {
                    let state = id.state();
                    let mut state = state.borrow_mut();
                    let old: Option<LayoutChanged> = state.layout;
                    state.layout = Some(new_layout);
                    let element_id = state.element_id;
                    (old, element_id)
                };
                if old_layout.is_none_or(|old| old != new_layout) {
                    use crate::event::Phases;
                    use crate::event::RouteKind;
                    GlobalEventCx::new(
                        &mut self.window_state,
                        element_id,
                        Event::new_custom(new_layout),
                    )
                    .route_normal(
                        RouteKind::Directed {
                            target: element_id,
                            phases: Phases::TARGET,
                        },
                        None,
                    );
                }
            }
        }

        let needs_moved: smallvec::SmallVec<[ViewId; 64]> = self
            .window_state
            .listeners
            .get(&VisualChanged::listener_key())
            .into_iter()
            .flatten()
            .copied()
            .collect();
        for id in needs_moved {
            let transform = id.visual_transform();
            let visual_aabb = id.visual_rect();
            let element_id = id.element_id();

            let new_visual = VisualChanged {
                new_visual_aabb: visual_aabb,
                new_world_transform: transform,
            };

            let old_visual = {
                let state = id.state();
                let mut state = state.borrow_mut();
                let old = state.visual_change;
                state.visual_change = Some(new_visual);
                old
            };

            if old_visual.is_none_or(|old| old != new_visual) {
                use crate::event::Phases;
                use crate::event::RouteKind;
                GlobalEventCx::new(
                    &mut self.window_state,
                    element_id,
                    Event::new_custom(new_visual),
                )
                .route_normal(
                    RouteKind::Directed {
                        target: element_id,
                        phases: Phases::TARGET,
                    },
                    None,
                );
            }
        }

        let root_element_id = self.window_state.root_view_id.element_id();
        let event = Event::Window(WindowEvent::UpdatePhase(UpdatePhaseEvent::BoxTreeCommit));
        GlobalEventCx::new(&mut self.window_state, root_element_id, event).route_window_event();

        start.elapsed()
    }

    /// Process any scheduled updates (style/layout/paint requests from previous frame).
    /// This converts scheduled updates to immediate requests.
    pub(crate) fn process_scheduled_updates(&mut self) {
        for update in mem::take(&mut self.window_state.scheduled_updates) {
            match update {
                FrameUpdate::Layout => {
                    self.window_state.needs_layout = true;
                }
                FrameUpdate::Style(id, reason) => {
                    self.window_state.mark_style_dirty_with(id, reason);
                }
                FrameUpdate::Paint(id) => self.window_state.request_paint(id),
            }
        }
    }

    /// Whether the window can take a frame now: it shows and there is something to paint it with.
    fn can_tick(&self) -> bool {
        let shows = !self.is_occluded && self.window.is_visible().unwrap_or(true);
        shows && (self.headless || matches!(self.paint_state, PaintState::Initialized { .. }))
    }

    /// Asks the window's clock for a tick if something waits for the next frame.
    pub(crate) fn ask_for_frame(&mut self, now: Instant) {
        let waits = self.window_state.request_paint
            || !self.window_state.scheduled_updates.is_empty()
            || !self.frame_actions.is_empty()
            || self.window_state.gestures.has_momentum();
        let shows = self.can_tick();
        let first = waits && shows && self.frame_clock.ask(now);
        self.frame_clock.run_display(shows);
        if !first || self.headless {
            return;
        }
        if self.frame_clock.next() == Some(Next::Redraw) {
            self.window.request_redraw();
        }
    }

    /// When the next tick is due, if that is a matter of time.
    pub(crate) fn next_tick(&self) -> Option<Instant> {
        match self.frame_clock.next()? {
            Next::At(at) => self.can_tick().then_some(at),
            Next::Display | Next::Redraw => None,
        }
    }

    /// Runs the tick that was asked for if its time has come, and returns whether it had.
    pub(crate) fn tick_if_due(&mut self, now: Instant) -> bool {
        let due = self.can_tick() && self.frame_clock.is_due(now);
        if due {
            self.tick(now);
        }
        due
    }

    /// Does what waited for the next frame, brings the views up to date and paints them, all at
    /// one time.
    fn tick(&mut self, now: Instant) {
        let start = Instant::now();
        self.follow_monitor();
        let point = self.frame_clock.begin(now);
        let clock = self.id.clock();
        let at = self.id.told_time().map_or(point, |told| told.max(point));
        self.id.set_clock(Clock::Held(at));
        self.window_state.frame = self.frame_clock.frame();

        for action in mem::take(&mut self.frame_actions) {
            if Application::quit_asked() {
                break;
            }
            // One that ran before it can have cancelled it, which the app has yet to handle.
            if !Application::will_cancel(action.timer) {
                Effect::batch(|| (action.action)());
            }
        }
        self.go_on_with_momentum();
        Runtime::drain_pending_work();
        self.process_scheduled_updates();
        if !self.process_update_budgeted(start, Duration::MAX) {
            Application::request_update();
        }
        let presented = if self.headless {
            self.paint_headless_frame();
            false
        } else {
            self.window_state.request_paint && self.paint_frame()
        };

        self.id.set_clock(clock);
        if let Some(profile) = &mut self.profile {
            let end = Instant::now();
            profile.current.events.push(ProfileEvent {
                start,
                end,
                name: "Frame",
            });
            profile.next_frame();
        }
        let end = match clock {
            Clock::System => Instant::now(),
            Clock::Held(at) => at,
        };
        self.frame_clock.end(point, end, presented);
        self.ask_for_frame(end);
    }

    /// Answers the window system's wish for a frame: the one the clock waits for, or one of its
    /// own, as for a window that was uncovered.
    pub(crate) fn redraw_requested(&mut self, now: Instant) {
        if !matches!(self.paint_state, PaintState::Initialized { .. }) {
            return;
        }
        if self.frame_clock.next() == Some(Next::Redraw) {
            self.tick(now);
        } else {
            self.process_update_no_paint();
            self.paint_frame();
            self.ask_for_frame(now);
        }

        if self.live_resize_active() {
            self.window_state.request_paint = true;
            self.schedule_repaint();
        } else {
            self.live_resize_until = None;
        }
    }

    /// [`Self::paint`]s the window.
    ///
    /// Returns whether the frame is on its way to the screen. One that was
    /// lost is still asked for.
    fn paint_frame(&mut self) -> bool {
        self.finish_updates();
        self.window_state.request_paint = false;
        let frame = self.paint();
        #[cfg(feature = "accessibility")]
        crate::platform_accessibility::frame_painted(self);
        let presented = matches!(frame, FinishedFrame::Presented);
        self.window_state.request_paint |= !presented;
        presented
    }

    /// Reads the length of a frame again if the window has come to another monitor. Wayland does
    /// not tell when it does, nor on which one it opens.
    fn follow_monitor(&mut self) {
        let monitor = self.window.current_monitor();
        if monitor != self.monitor || self.frame_clock.is_stale() {
            self.monitor = monitor;
            self.frame_clock.read_frame(self.monitor.as_ref());
        }
    }

    /// Paints one frame into a record, checking that its clips and layers balance.
    pub(crate) fn record_frame(&mut self) -> crate::paint::PaintRecord {
        let state = &self.window_state;
        let record = crate::paint::PaintRecord::new(
            state.root_size * state.os_scale,
            state.effective_scale(),
        );
        let previous = mem::replace(
            self.paint_state.renderer_mut(),
            crate::paint::Renderer::Recording(record),
        );
        self.paint();
        let crate::paint::Renderer::Recording(record) =
            mem::replace(self.paint_state.renderer_mut(), previous)
        else {
            unreachable!("the recording renderer is swapped out only here")
        };
        record.assert_balanced();
        record
    }

    /// Paints a headless window's frame if one was requested, as [`Self::render_frame`] paints a
    /// real window's. A paint requested while painting waits for the next call.
    pub(crate) fn paint_headless_frame(&mut self) {
        if self.headless && self.paints_headless_frames && self.window_state.request_paint {
            self.finish_updates();
            self.window_state.request_paint = false;
            self.painted_request = true;
            self.record_frame();
        }
    }

    /// [`Self::paint_headless_frame`] for a pass inside a pump of the app, once in each pump: a
    /// pump runs until no event is left, and a paint can queue the next. The pump's end paints
    /// what is requested after that.
    pub(crate) fn paint_headless_frame_in_pump(&mut self) {
        if !self.painted_in_pump && self.window_state.request_paint {
            self.painted_in_pump = true;
            self.paint_headless_frame();
        }
    }

    /// Whether a paint was requested since the last [`Self::clear_paint_request`], painted since
    /// or not.
    pub(crate) fn paint_requested(&self) -> bool {
        self.window_state.request_paint || self.painted_request
    }

    pub(crate) fn clear_paint_request(&mut self) {
        self.window_state.request_paint = false;
        self.painted_request = false;
    }

    /// Paints the views as the last pass over them left them. Call
    /// [`Self::process_update_no_paint`] first, for a frame that shows what is there now.
    pub fn paint(&mut self) -> FinishedFrame {
        // What replaces a child or takes away a row ends its scope at once, and its view stays in
        // place until this. Painted before, it reads signals that are gone.
        if self.has_update_messages() {
            self.process_update_messages();
            Application::request_update();
        }
        self.window_state.work.paints += 1;
        // Create GlobalPaintCx (global/shared state)
        let mut cx = crate::paint::GlobalPaintCx {
            window_state: &mut self.window_state,
            paint_state: &mut self.paint_state,
            gpu_resources: self.gpu_resources.clone(),
            window: self.window.clone(),
        };

        cx.paint_state
            .renderer_mut()
            .begin(cx.window_state.capture.is_some());

        // Background fill (unchanged)
        if !self.transparent {
            let color = cx
                .window_state
                .default_theme
                .get(crate::style::Background)
                .unwrap_or(peniko::Brush::Solid(palette::css::WHITE));

            // Fill the full render target. The renderer now operates in device space
            // during paint, so this must use the physical surface size, not logical size.
            let renderer = cx.paint_state.renderer_mut();
            renderer.fill(&renderer.size().to_rect().expand(), &color, 0.0);
        }

        // Paint main tree with overlays using explicit traversal
        let painting = crate::paint::Painting::begin();
        cx.paint_with_traversal(self.id);
        drop(painting);

        let root_element_id = cx.window_state.root_view_id.element_id();
        let event = Event::Window(WindowEvent::UpdatePhase(UpdatePhaseEvent::PaintPresent));
        GlobalEventCx::new(cx.window_state, root_element_id, event).route_window_event();

        let window = &self.window;
        let renderer = cx.paint_state.renderer_mut();
        renderer.finish(|| window.pre_present_notify())
    }

    pub(crate) fn capture(&mut self) -> Capture {
        self.process_update_no_paint();
        self.finish_updates();
        // Capture the view before we run `style` and `layout` to catch missing `request_style`` or
        // `request_layout` flags.
        let root = CapturedView::capture(self.id, &mut self.window_state);

        self.window_state.capture = Some(CaptureState::default());

        // Trigger painting to create a Vger renderer which can capture the output.
        // This can be expensive so it could skew the paint time measurement.
        self.paint();

        // Ensure we run layout and styling again for accurate timing. We also need to ensure
        // styles are recomputed to capture them.
        fn request_changes(id: ViewId) {
            id.request_all();
            for child in id.children() {
                request_changes(child);
            }
        }
        request_changes(self.id);

        fn get_taffy_depth(taffy: Rc<RefCell<LayoutTree>>, root: taffy::tree::NodeId) -> usize {
            let children = taffy.borrow().children(root).unwrap();
            if children.is_empty() {
                1
            } else {
                children
                    .iter()
                    .map(|child| get_taffy_depth(taffy.clone(), *child))
                    .max()
                    .unwrap()
                    + 1
            }
        }

        let start = Instant::now();
        self.style();
        let post_style = Instant::now();

        let taffy_root_node = self.id.state().borrow().layout_id;
        let taffy_duration = self.layout();
        let _box_tree_duration = self.commit_box_tree();
        let post_layout = Instant::now();
        let window = self.paint_captured();
        let end = Instant::now();
        let window_size = self.paint_state.renderer().size() / self.window_state.effective_scale();

        let capture = Capture {
            start,
            post_style,
            post_layout,
            end,
            taffy_duration,
            taffy_node_count: self.id.taffy().borrow().total_node_count(),
            taffy_depth: get_taffy_depth(self.id.taffy(), taffy_root_node),
            window,
            window_size,
            root: Rc::new(root),
            state: self.window_state.capture.take().unwrap(),
            renderer: self.paint_state.renderer().debug_info(),
        };
        // Process any updates produced by capturing
        self.process_update();

        capture
    }

    pub(crate) fn process_update(&mut self) {
        self.process_update_no_paint();
    }

    pub(crate) fn set_occluded(&mut self, is_occluded: bool) {
        self.is_occluded = is_occluded;
        if !is_occluded {
            self.is_coming_back = false;
            if std::mem::take(&mut self.focuses_once_back) {
                self.window.focus_window();
            }
        }
        self.frame_clock.run_display(self.can_tick());
    }

    /// Processes updates up to a shared budget and returns whether this window is quiescent.
    pub(crate) fn process_update_budgeted(&mut self, start: Instant, budget: Duration) -> bool {
        let mut iterations = 0usize;
        loop {
            loop {
                let is_handled = self.process_update_messages();
                let needs_style = self.needs_style();
                let needs_layout = self.needs_layout();
                let needs_box_update = self.needs_box_tree_update();
                let needs_box = self.needs_box_tree_commit();
                let has_pending_box_updates =
                    !self.window_state.views_needing_box_tree_update.is_empty();
                let has_pending_focus = self.window_state.pending_focus.is_some();
                if !needs_layout
                    && !needs_style
                    && !needs_box
                    && !has_pending_box_updates
                    && !needs_box_update
                    && !has_pending_focus
                    && is_handled
                {
                    break;
                }

                if needs_style {
                    self.style();
                }
                iterations += self.settle_focus(MAX_UPDATE_ROUNDS - iterations);

                if self.needs_layout() {
                    self.layout();
                }

                if self.needs_box_tree_update() {
                    self.update_box_tree_from_layout();
                }

                if !self.window_state.views_needing_box_tree_update.is_empty() {
                    self.process_pending_box_tree_updates();
                }

                if self.needs_box_tree_commit() {
                    self.commit_box_tree();
                }

                iterations += 1;
                if !is_handled || iterations >= MAX_UPDATE_ROUNDS {
                    self.tell_of_no_rest();
                }
                if !is_handled || iterations >= MAX_UPDATE_ROUNDS || start.elapsed() >= budget {
                    self.set_window_semantics();
                    return false;
                }
            }

            if !self.has_deferred_update_messages() {
                break;
            }
            self.process_deferred_update_messages();

            iterations += 1;
            if iterations >= MAX_UPDATE_ROUNDS {
                self.tell_of_no_rest();
            }
            if iterations >= MAX_UPDATE_ROUNDS || start.elapsed() >= budget {
                self.set_window_semantics();
                return false;
            }
        }

        self.set_cursor();
        self.set_window_semantics();

        let root_element_id = self.window_state.root_view_id.element_id();
        let event = Event::Window(WindowEvent::UpdatePhase(UpdatePhaseEvent::Complete));
        GlobalEventCx::new(&mut self.window_state, root_element_id, event).route_window_event();

        self.told_of_no_rest = false;
        true
    }

    /// Handles messages and runs styles until none waits, in `rounds` style passes at most, and
    /// returns how many it ran. One is not enough for a view such as `Tab`, which shows and hides
    /// the views in it by a message from its own style pass.
    fn settle_styles(&mut self, rounds: usize) -> usize {
        for round in 0..rounds {
            self.process_update_messages();
            if !self.needs_style() {
                return round;
            }
            self.style();
        }
        rounds
    }

    /// Gives the focus where it was asked for and takes it off a view that cannot have it, after
    /// the styles that this goes by. Returns how many style passes it ran, `rounds` at most.
    fn settle_focus(&mut self, rounds: usize) -> usize {
        let is_settled = self.window_state.pending_focus.is_none() && !self.focus_is_unavailable();
        let ran = if is_settled {
            0
        } else {
            self.settle_styles(rounds)
        };
        self.resolve_pending_focus();
        self.leave_unavailable_focus();
        ran
    }

    /// Applies the last focus request or clear made since the last style pass, against the
    /// styles that pass computed. A request for a removed view is dropped.
    fn resolve_pending_focus(&mut self) {
        let Some(pending) = self.window_state.pending_focus.take() else {
            return;
        };
        let root_element_id = self.window_state.root_view_id.element_id();
        // Not routed, so no ProcessingMessages event reaches views here; one is sent separately.
        let cx = GlobalEventCx::new(
            &mut self.window_state,
            root_element_id,
            Event::Window(WindowEvent::UpdatePhase(
                UpdatePhaseEvent::ProcessingMessages,
            )),
        );
        match pending {
            PendingFocus::Focus(id) if id.owning_id().is_valid() => cx.update_focus(id),
            PendingFocus::Focus(_) => {}
            PendingFocus::Clear => cx.clear_focus(),
        }
    }

    /// Whether the focused element, or one above it on the focus path, is hidden or removed.
    fn focus_is_unavailable(&self) -> bool {
        let box_tree = self.window_state.box_tree.borrow();
        RouteCx::unavailable_focus_fallback(&box_tree, self.window_state.focus_state.current_path())
            .is_some()
    }

    /// Moves focus off a hidden or removed element, against the styles the last pass computed.
    fn leave_unavailable_focus(&mut self) {
        if !self.focus_is_unavailable() {
            return;
        }
        let root_element_id = self.window_state.root_view_id.element_id();
        GlobalEventCx::new(
            &mut self.window_state,
            root_element_id,
            Event::Window(WindowEvent::UpdatePhase(
                UpdatePhaseEvent::ProcessingMessages,
            )),
        )
        .leave_unavailable_focus();
    }

    /// Processes updates and runs style and layout if needed.
    pub(crate) fn process_update_no_paint(&mut self) {
        if !self.process_update_budgeted(Instant::now(), Duration::MAX) {
            Application::request_update();
        }
    }

    /// Runs a pass for what the end of the last one brought, so that the frame has it in its
    /// place. A listener can bring something at each end, so what is left after a few passes waits.
    fn finish_updates(&mut self) {
        for _ in 0..3 {
            if !self.has_update_messages() {
                return;
            }
            self.process_update_no_paint();
        }
    }

    fn process_central_messages(&self) {
        CENTRAL_UPDATE_MESSAGES.with_borrow_mut(|central_msgs| {
            if !central_msgs.is_empty() {
                UPDATE_MESSAGES.with_borrow_mut(|msgs| {
                    // We need to retain any messages which are for a view that either belongs
                    // to a different window, or which does not yet have a root
                    let removed_central_msgs =
                        std::mem::replace(central_msgs, Vec::with_capacity(central_msgs.len()));
                    for (id, msg) in removed_central_msgs {
                        if let Some(root) = id.try_root() {
                            let msgs = msgs.entry(root).or_default();
                            msgs.push(msg);
                        }
                    }
                });
            }
        });
        released_requests_routed();

        CENTRAL_DEFERRED_UPDATE_MESSAGES.with(|central_msgs| {
            if !central_msgs.borrow().is_empty() {
                DEFERRED_UPDATE_MESSAGES.with(|msgs| {
                    let mut msgs = msgs.borrow_mut();
                    let removed_central_msgs = std::mem::replace(
                        &mut *central_msgs.borrow_mut(),
                        Vec::with_capacity(msgs.len()),
                    );
                    for (id, msg) in removed_central_msgs {
                        if let Some(root) = id.try_root() {
                            let msgs = msgs.entry(root).or_default();
                            msgs.push((id, msg));
                        }
                    }
                });
            }
        });
    }

    /// Handles what waits and what comes of it. Returns whether that came to an end.
    pub(crate) fn process_update_messages(&mut self) -> bool {
        set_current_root(self.id.root());
        let mut opens_menu = false;
        let mut is_handled = false;
        for _ in 0..MAX_MESSAGE_ROUNDS {
            self.process_central_messages();
            let msgs =
                UPDATE_MESSAGES.with(|msgs| msgs.borrow_mut().remove(&self.id).unwrap_or_default());
            if self.closing {
                is_handled = true;
                break;
            }
            if msgs.is_empty() {
                // After all messages, as a view can ask for the capture behind the menu.
                if std::mem::take(&mut opens_menu) {
                    self.end_presses();
                    continue;
                }
                is_handled = true;
                break;
            }
            // A view built in this batch sends messages to itself (`update_state` and the like)
            // before the `ParentView` call that attaches it runs, so the calls run first: a
            // message to a view not yet attached reaches a placeholder and is lost.
            let (setups, msgs): (Vec<_>, Vec<_>) = msgs
                .into_iter()
                .partition(|msg| matches!(msg, UpdateMessage::SetupReactiveChildren { .. }));
            for msg in setups.into_iter().chain(msgs) {
                if msg.is_stale() {
                    continue;
                }
                // After the setups, so the views they attach have their parents.
                let Some(msg) = hold_if_waiting(msg) else {
                    continue;
                };
                let mut cx = UpdateCx {
                    window_state: &mut self.window_state,
                };
                match msg {
                    UpdateMessage::RequestStyle(id, reason) => {
                        self.window_state.mark_style_dirty_with(id, reason);
                    }
                    UpdateMessage::RequestLayout => {
                        self.window_state.needs_layout = true;
                        self.window_state.request_paint = true;
                    }
                    UpdateMessage::RequestQuietLayout => {
                        self.window_state.needs_layout = true;
                    }
                    UpdateMessage::MarkViewLayoutDirty(id) => {
                        let _ = id.mark_view_layout_dirty();
                    }
                    UpdateMessage::RequestBoxTreeUpdate => {
                        self.window_state.needs_box_tree_from_layout = true;
                    }
                    UpdateMessage::RequestBoxTreeUpdateForView(view_id) => {
                        self.window_state
                            .views_needing_box_tree_update
                            .insert(view_id);
                    }
                    UpdateMessage::RequestBoxTreeCommit => {
                        self.window_state.needs_box_tree_commit = true;
                    }
                    UpdateMessage::RequestPaint => {
                        cx.window_state.request_paint = true;
                    }
                    UpdateMessage::Focus(id) => {
                        cx.window_state.pending_focus = Some(PendingFocus::Focus(id));
                    }
                    UpdateMessage::ClearFocus { .. } => {
                        cx.window_state.pending_focus = Some(PendingFocus::Clear);
                    }
                    UpdateMessage::SetPointerCapture {
                        element_id: view_id,
                        pointer_id,
                    } => {
                        cx.window_state.set_pointer_capture(pointer_id, view_id);
                    }
                    UpdateMessage::ReleasePointerCapture {
                        element_id: view_id,
                        pointer_id,
                    } => {
                        cx.window_state.release_pointer_capture(pointer_id, view_id);
                    }
                    UpdateMessage::ScrollTo { id, rect, is_focus } => {
                        self.window_state.scrolls_to_focus = is_focus;
                        let event = ScrollTo { id, rect };
                        let event = Event::new_custom(event);
                        // A scroll moves the boxes under its box, which need not be its view's descendants.
                        GlobalEventCx::new(&mut self.window_state, self.id.element_id(), event)
                            .route_along_boxes(id, Phases::BUBBLE);
                    }
                    UpdateMessage::State { id, state } => {
                        update_view(&mut cx, id, state, StateQueue::Update);
                    }
                    UpdateMessage::DragWindow => {
                        let _ = self.window.drag_window();
                    }
                    UpdateMessage::FocusWindow => {
                        if self.activate {
                            self.window.focus_window();
                            // macOS gives a window no focus while it is on its way out of the Dock.
                            self.focuses_once_back =
                                cfg!(target_os = "macos") && self.is_coming_back;
                        }
                    }
                    UpdateMessage::DragResizeWindow(direction) => {
                        let _ = self.window.drag_resize_window(direction);
                    }
                    UpdateMessage::ToggleWindowMaximized => {
                        // winit does nothing if it is asked for the state that it takes the window to
                        // be in, so the answer has to be its own.
                        self.window.set_maximized(!self.window.is_maximized());
                    }
                    UpdateMessage::Window(update) => {
                        if let WindowUpdate::Visibility(visible) = update {
                            self.shown = visible;
                        }
                        if let WindowUpdate::Minimize(minimized) = update {
                            self.is_coming_back =
                                !minimized && self.window.is_minimized() == Some(true);
                            self.focuses_once_back = false;
                        }
                        if let Some(size) = update_window(&self.window, update, &mut self.put_at) {
                            self.size_applied = Some(size);
                        }
                    }
                    UpdateMessage::Close { app_asked } => {
                        self.closing = true;
                        if !app_asked {
                            let window_id = self.window_id;
                            add_app_update_event(AppUpdateEvent::CloseWindow { window_id });
                        }
                        break;
                    }
                    UpdateMessage::RequestClose => {
                        self.event(Event::Window(WindowEvent::CloseRequested));
                    }
                    UpdateMessage::WindowScale(scale) => {
                        cx.window_state.user_scale = scale;
                        store_app_scale(self.id, scale);
                        cx.window_state.mark_style_dirty_with(
                            cx.window_state.root_view_id.element_id(),
                            StyleReason::with_selectors(StyleSelectors::empty().responsive()),
                        );
                        cx.window_state.update_screen_size_bp();
                        self.id.request_layout();
                        let scale = cx.window_state.effective_scale();
                        self.paint_state.set_scale(scale);
                        self.tell_ime_cursor_area();
                    }
                    UpdateMessage::ShowContextMenu { menu, pos } => {
                        opens_menu = true;
                        let (menu, registry) = menu.build();
                        if self.headless {
                            self.recorded_context_menu = Some(menu.clone());
                        }
                        cx.window_state.context_menu.clear();
                        cx.window_state.update_context_menu(registry);

                        let Some((menu, pos)) = self.context_menu.request(menu, pos) else {
                            continue;
                        };

                        // Queue the context menu to show after this event completes
                        Application::send_proxy_event(UserEvent::ShowContextMenu {
                            window_id: self.window_id,
                            menu: MenuWrapper(menu),
                            pos,
                        });
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    UpdateMessage::WindowMenu { menu } => {
                        self.window_menu_actions.clear();
                        let (menu, registry) = menu.build();
                        self.window_menu_actions = registry;
                        #[cfg(any(target_os = "windows", target_os = "macos"))]
                        if !self.headless {
                            let native = crate::platform::native_menu::to_muda(&menu);
                            #[cfg(target_os = "macos")]
                            {
                                self.native_window_menu_changed = true;
                            }
                            #[cfg(target_os = "windows")]
                            self.init_menu_for_windows(&native);
                            self.native_window_menu = Some(native);
                        }
                        self.window_menu = Some(menu);
                    }
                    UpdateMessage::SetWindowTitle { title } => {
                        self.window.set_title(&title);
                        self.title = title;
                    }
                    UpdateMessage::SetImeAllowed { allowed } => {
                        self.ime_allowed = allowed;
                        if self.window.ime_capabilities().is_some() != allowed {
                            let ime = if allowed {
                                let (position, size) = self.ime_cursor_area();
                                let request_data = ImeRequestData::default()
                                    .with_cursor_area(position, size)
                                    .with_hint_and_purpose(ImeHint::NONE, ImePurpose::Normal);

                                ImeRequest::Enable(
                                    ImeEnableRequest::new(
                                        ImeCapabilities::new()
                                            .with_hint_and_purpose()
                                            .with_cursor_area(),
                                        request_data,
                                    )
                                    .unwrap(),
                                )
                            } else {
                                ImeRequest::Disable
                            };

                            let _ = self.window.request_ime_update(ime);
                        }
                    }
                    UpdateMessage::ResetDeadKeys => {
                        self.reset_dead_keys();
                    }
                    UpdateMessage::SetImeCursorArea { position, size } => {
                        self.ime_cursor_area = kurbo::Rect::from_origin_size(position, size);
                        self.tell_ime_cursor_area();
                    }
                    UpdateMessage::Inspect => {
                        inspector::capture(self.window_id);
                    }
                    UpdateMessage::AddOverlay { view } => {
                        let overlay = view.id();
                        self.id.add_child(view);
                        // Its creation-time style request is dropped if it ran while the view
                        // was not yet reachable from the root.
                        overlay.request_style(StyleReason::full_recalc());
                        self.id.request_layout();
                        self.id.request_box_tree_commit();
                        self.id.request_paint();
                    }
                    UpdateMessage::RemoveOverlay { id } => {
                        cx.window_state.remove_view(id);
                        crate::view::request_structural_selector_restyle(&self.id.children());
                        self.id.request_layout();
                        self.id.request_box_tree_commit();
                        self.id.request_paint();
                    }
                    UpdateMessage::RegisterListener(key, id) => {
                        cx.window_state.listeners.entry(key).or_default().push(id);
                        cx.window_state.has_new_listeners = true;
                        id.state().borrow_mut().registered_listener_keys.push(key);
                    }
                    UpdateMessage::RemoveListener(key, id) => {
                        if let Some(ids) = cx.window_state.listeners.get_mut(&key) {
                            ids.retain(|v| *v != id);
                        }
                        if let Ok(mut state) = id.state().try_borrow_mut() {
                            state.registered_listener_keys.retain(|k| *k != key);
                        }
                    }
                    UpdateMessage::ViewTransitionAnimComplete(id) => {
                        let num_waiting =
                            id.state().borrow().num_waiting_animations.saturating_sub(1);
                        id.state().borrow_mut().num_waiting_animations = num_waiting;
                    }
                    UpdateMessage::SetTheme(theme) => {
                        self.set_theme(theme, false);

                        #[cfg(target_os = "windows")]
                        if let Some(new) = theme {
                            self.set_menu_theme_for_windows(new);
                        }
                    }
                    UpdateMessage::RemoveViews(view_ids) => {
                        for view_id in view_ids {
                            cx.window_state.remove_view(view_id);
                        }
                    }
                    UpdateMessage::SetupReactiveChildren { mut setup } => {
                        Effect::batch(|| setup.run());
                    }
                    UpdateMessage::RouteEvent {
                        id,
                        event,
                        route_kind: dispatch_kind,
                        triggered_by,
                    } => {
                        let cx = GlobalEventCx::new(&mut self.window_state, id, *event);
                        cx.route_normal(dispatch_kind, triggered_by.as_deref());
                    }
                    UpdateMessage::AccessibilityAction { id, request } => {
                        let action = request.action;
                        let event = Event::new_custom(crate::event::AccessibilityAction {
                            request: *request,
                        });
                        let cx = GlobalEventCx::new(&mut self.window_state, id, event);
                        cx.route_accessibility_action(id, action);
                    }
                }
            }
        }
        self.window_state.turn += 1;
        if opens_menu {
            self.end_presses();
        }

        // After all messages are processed, re-parent any scopes that couldn't find
        // a parent scope earlier (because the view tree wasn't fully assembled yet).
        crate::view::process_pending_scope_reparents();
        let root_element_id = self.window_state.root_view_id.element_id();
        let event = Event::Window(WindowEvent::UpdatePhase(
            UpdatePhaseEvent::ProcessingMessages,
        ));
        GlobalEventCx::new(&mut self.window_state, root_element_id, event).route_window_event();
        is_handled
    }

    /// Ends the press of each button, with the captures and the drag it was to begin. A menu of the
    /// system has the pointer while it is open, and can take the release.
    fn end_presses(&mut self) {
        let captured = self.window_state.end_presses();
        for pointer_id in captured {
            let root = self.window_state.root_view_id.element_id();
            let event = Event::Window(WindowEvent::UpdatePhase(
                UpdatePhaseEvent::ProcessingMessages,
            ));
            GlobalEventCx::new(&mut self.window_state, root, event)
                .with_route_cx(|rcx| rcx.process_pending_pointer_capture(pointer_id));
        }
    }

    fn process_deferred_update_messages(&mut self) {
        self.process_central_messages();
        let msgs = DEFERRED_UPDATE_MESSAGES
            .with(|msgs| msgs.borrow_mut().remove(&self.id).unwrap_or_default());
        let mut cx = UpdateCx {
            window_state: &mut self.window_state,
        };
        for (id, state) in msgs {
            if !id.takes_messages() {
                continue;
            }
            update_view(&mut cx, id, state, StateQueue::Deferred);
        }
    }

    fn needs_layout(&mut self) -> bool {
        self.window_state.needs_layout
    }

    fn needs_box_tree_commit(&mut self) -> bool {
        self.window_state.needs_box_tree_commit
            || self.window_state.box_tree.borrow().needs_commit()
    }

    fn needs_box_tree_update(&mut self) -> bool {
        self.window_state.needs_box_tree_from_layout
    }

    /// The views that an update which gave up still has something to do for, and the events that
    /// wait for them.
    fn unsettled(&self) -> (Vec<ViewId>, Vec<crate::event::listener::EventListenerKey>) {
        let mut views = Vec::new();
        let mut events = Vec::new();
        CENTRAL_UPDATE_MESSAGES.with_borrow(|msgs| {
            for (id, msg) in msgs.iter().filter(|(id, _)| id.try_root() == Some(self.id)) {
                views.push(*id);
                if let UpdateMessage::RouteEvent { event, .. } = msg {
                    events.extend(event.listener_keys());
                }
            }
        });
        CENTRAL_DEFERRED_UPDATE_MESSAGES.with_borrow(|msgs| {
            let of_window = msgs.iter().filter(|(id, _)| id.try_root() == Some(self.id));
            views.extend(of_window.map(|(id, _)| *id));
        });
        DEFERRED_UPDATE_MESSAGES.with_borrow(|msgs| {
            views.extend(msgs.get(&self.id).into_iter().flatten().map(|(id, _)| *id));
        });
        views.extend(self.window_state.style_dirty.keys());
        if let Some(PendingFocus::Focus(id)) = self.window_state.pending_focus {
            views.push(id.owning_id());
        }
        let mut seen = HashSet::new();
        views.retain(|id| id.is_valid() && seen.insert(*id));
        let mut seen = HashSet::new();
        events.retain(|key| seen.insert(*key));
        (views, events)
    }

    /// Once until the window comes to rest, as every event and frame until then gives up too.
    fn tell_of_no_rest(&mut self) {
        if !mem::replace(&mut self.told_of_no_rest, true) {
            let (views, events) = self.unsettled();
            tracing::warn!(
                "The window's views do not come to rest: a listener or an effect changes them, or \
                 fires an event, again and again. Still to do for {views:?}, events {events:?}.",
            );
        }
    }

    fn needs_style(&mut self) -> bool {
        !self.window_state.style_dirty.is_empty()
    }

    /// Whether update messages, or the passes they lead to, are waiting for this window. A
    /// scheduled paint is not, nor the restyle a running animation or transition schedules each
    /// frame.
    pub(crate) fn has_pending_updates(&mut self) -> bool {
        let holds = |msg: &UpdateMessage| !matches!(msg, UpdateMessage::RequestPaint);
        let messages = CENTRAL_UPDATE_MESSAGES
            .with_borrow(|msgs| msgs.iter().any(|(_, msg)| holds(msg)))
            || UPDATE_MESSAGES
                .with_borrow(|msgs| msgs.get(&self.id).is_some_and(|m| m.iter().any(holds)))
            || CENTRAL_DEFERRED_UPDATE_MESSAGES.with_borrow(|msgs| !msgs.is_empty())
            || self.has_deferred_update_messages();
        let scheduled = self
            .window_state
            .scheduled_updates
            .iter()
            .any(|update| match update {
                FrameUpdate::Paint(_) => false,
                FrameUpdate::Style(_, reason) => {
                    !(reason.has_animation() || reason.has_transition())
                }
                FrameUpdate::Layout => true,
            });
        messages
            || scheduled
            || self.needs_style()
            || self.needs_layout()
            || self.needs_box_tree_update()
            || self.needs_box_tree_commit()
            || !self.window_state.views_needing_box_tree_update.is_empty()
            || self.window_state.pending_focus.is_some()
    }

    fn has_deferred_update_messages(&self) -> bool {
        DEFERRED_UPDATE_MESSAGES.with(|m| {
            m.borrow()
                .get(&self.id)
                .map(|m| !m.is_empty())
                .unwrap_or(false)
        })
    }

    fn set_cursor(&mut self) {
        if self.window_state.needs_cursor_resolution {
            let mut temp = None;
            for hover in self.window_state.hover_state.current_path() {
                if hover.is_view()
                    && let Some(cursor) = hover.owning_id().state().borrow().cursor()
                {
                    temp = Some(cursor);
                }
                // it is important that the node cursors override the widget cursor because non View nodes will have a widget that maps to the parent View that they are associated with
                if let Some(cursor) = self.window_state.element_id_cursors.get(hover) {
                    temp = Some(*cursor);
                }
            }
            self.window_state.needs_cursor_resolution = false;
            self.window_state.cursor = temp;
        }
        let cursor = match self.window_state.cursor {
            Some(CursorStyle::Default) => CursorIcon::Default,
            Some(CursorStyle::Pointer) => CursorIcon::Pointer,
            Some(CursorStyle::Progress) => CursorIcon::Progress,
            Some(CursorStyle::Wait) => CursorIcon::Wait,
            Some(CursorStyle::Crosshair) => CursorIcon::Crosshair,
            Some(CursorStyle::Text) => CursorIcon::Text,
            Some(CursorStyle::Move) => CursorIcon::Move,
            Some(CursorStyle::Grab) => CursorIcon::Grab,
            Some(CursorStyle::Grabbing) => CursorIcon::Grabbing,
            Some(CursorStyle::ColResize) => CursorIcon::ColResize,
            Some(CursorStyle::RowResize) => CursorIcon::RowResize,
            Some(CursorStyle::WResize) => CursorIcon::WResize,
            Some(CursorStyle::EResize) => CursorIcon::EResize,
            Some(CursorStyle::NwResize) => CursorIcon::NwResize,
            Some(CursorStyle::NeResize) => CursorIcon::NeResize,
            Some(CursorStyle::SwResize) => CursorIcon::SwResize,
            Some(CursorStyle::SeResize) => CursorIcon::SeResize,
            Some(CursorStyle::SResize) => CursorIcon::SResize,
            Some(CursorStyle::NResize) => CursorIcon::NResize,
            Some(CursorStyle::NeswResize) => CursorIcon::NeswResize,
            Some(CursorStyle::NwseResize) => CursorIcon::NwseResize,
            None => CursorIcon::Default,
        };
        if cursor != self.window_state.last_cursor_icon {
            self.window.set_cursor(cursor.into());
            self.window_state.last_cursor_icon = cursor;
        }
    }

    /// Has the window system ask for the frame that `request_paint` wants, where the clock does not
    /// paint it by itself.
    fn schedule_repaint(&self) {
        if !self.frame_clock.is_called() {
            self.window.request_redraw();
        }
    }

    pub(crate) fn destroy(&mut self) {
        Effect::batch(|| {
            self.event(Event::Window(WindowEvent::Closed));
            self.remove_views_and_scope();
        });
        self.drop_queued_messages();
        remove_window_id_mapping(&self.id, &self.window_id);
        remove_window_semantics(self.id);
    }

    /// Removes every view of the window, children before parents, then the views their removal
    /// queued for removal, such as views waiting to replace others, then disposes the window's
    /// scope. Run in a batch, so the effects this triggers run once the window's own are gone.
    fn remove_views_and_scope(&mut self) {
        self.window_state.remove_view(self.id);
        self.remove_queued_views();
        self.scope.dispose();
    }

    /// Drops the messages and window requests queued for the window and its removed views, keeping
    /// other windows'.
    fn drop_queued_messages(&self) {
        CENTRAL_UPDATE_MESSAGES.with_borrow_mut(|msgs| msgs.retain(|(id, _)| id.is_valid()));
        UPDATE_MESSAGES.with_borrow_mut(|msgs| msgs.remove(&self.id));
        CENTRAL_DEFERRED_UPDATE_MESSAGES
            .with_borrow_mut(|msgs| msgs.retain(|(id, _)| id.is_valid()));
        DEFERRED_UPDATE_MESSAGES.with_borrow_mut(|msgs| msgs.remove(&self.id));
    }

    /// Shows `menu` as a native context menu. A headless window shows none; it recorded the
    /// menu when it was requested.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub(crate) fn show_context_menu(&self, menu: Menu, pos: Option<Point>) {
        if self.headless {
            return;
        }
        self.show_native_context_menu(crate::platform::native_menu::to_muda(&menu), pos);
    }

    #[cfg(target_os = "macos")]
    fn show_native_context_menu(&self, menu: muda::Menu, pos: Option<Point>) {
        use dispatch2::DispatchQueue;
        use muda::{
            ContextMenu,
            dpi::{LogicalPosition, Position},
        };
        use raw_window_handle::HasWindowHandle;
        use raw_window_handle::RawWindowHandle;

        if let Ok(RawWindowHandle::AppKit(handle)) =
            self.window.window_handle().map(|handle| handle.as_raw())
        {
            let ns_view = handle.ns_view.as_ptr() as usize;
            let scale = self.window_state.user_scale;
            let height = self.size.get_untracked().height;
            let logical_pos = pos.map(|pos| (pos.x * scale, (height - pos.y) * scale));

            struct SendMenu(muda::Menu);
            unsafe impl Send for SendMenu {}
            impl SendMenu {
                unsafe fn show(self, ns_view: usize, logical_pos: Option<(f64, f64)>) {
                    unsafe {
                        self.0.show_context_menu_for_nsview(
                            ns_view as _,
                            logical_pos.map(|(x, y)| Position::Logical(LogicalPosition::new(x, y))),
                        );
                    }
                }
            }

            let menu = SendMenu(menu);
            DispatchQueue::main().exec_async(move || {
                unsafe {
                    menu.show(ns_view, logical_pos);
                };
            });
        }
    }

    #[cfg(target_os = "windows")]
    fn show_native_context_menu(&self, menu: muda::Menu, pos: Option<Point>) {
        use muda::{
            ContextMenu,
            dpi::{LogicalPosition, Position},
        };
        use raw_window_handle::HasWindowHandle;
        use raw_window_handle::RawWindowHandle;

        if let Ok(RawWindowHandle::Win32(handle)) =
            self.window.window_handle().map(|handle| handle.as_raw())
        {
            unsafe {
                menu.show_context_menu_for_hwnd(
                    isize::from(handle.hwnd),
                    pos.map(|pos| {
                        Position::Logical(LogicalPosition::new(
                            pos.x * self.window_state.user_scale,
                            pos.y * self.window_state.user_scale,
                        ))
                    }),
                );
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn init_menu_for_windows(&self, menu: &muda::Menu) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        if let Ok(RawWindowHandle::Win32(handle)) =
            self.window.window_handle().map(|handle| handle.as_raw())
        {
            unsafe {
                let menu_theme = match (
                    self.window_state.theme_overriden,
                    self.window_state.light_dark_theme.get(),
                ) {
                    (false, winit::window::Theme::Light) => MudaMenuTheme::Light,
                    (false, winit::window::Theme::Dark) => MudaMenuTheme::Dark,
                    (true, winit::window::Theme::Light) => MudaMenuTheme::Light,
                    (true, winit::window::Theme::Dark) => MudaMenuTheme::Dark,
                };
                let _ = menu.init_for_hwnd_with_theme(isize::from(handle.hwnd), menu_theme);
                let _ = menu.show_for_hwnd(isize::from(handle.hwnd));
            }
        }
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn set_menu_theme_for_windows(&self, theme: winit::window::Theme) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        if let Ok(RawWindowHandle::Win32(handle)) =
            self.window.window_handle().map(|handle| handle.as_raw())
            && let Some(menu) = &self.native_window_menu
        {
            unsafe {
                let menu_theme = match theme {
                    winit::window::Theme::Light => MudaMenuTheme::Light,
                    winit::window::Theme::Dark => MudaMenuTheme::Dark,
                };
                let _ = menu.set_theme_for_hwnd(handle.hwnd.into(), menu_theme);
            }
        }
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32"))]
    pub(crate) fn show_context_menu(&self, menu: Menu, pos: Option<Point>) {
        let pos = pos.unwrap_or(self.window_state.last_pointer.0);
        let pos = Point::new(
            pos.x / self.window_state.user_scale,
            pos.y / self.window_state.user_scale,
        );
        self.context_menu.show(menu, pos);
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn menu_action(&mut self, id: &MenuId) {
        set_current_root(self.id);
        if let Some(action) = self.window_state.context_menu.get(id) {
            Effect::batch(|| (*action)());
            self.process_update();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn menu_action(&mut self, id: &MenuId) {
        set_current_root(self.id);
        if let Some(action) = self.window_state.context_menu.get(id) {
            Effect::batch(|| (*action)());
            self.process_update();
        } else if let Some(action) = self.window_menu_actions.get(id) {
            Effect::batch(|| (*action)());
            self.process_update();
        }
    }

    pub(crate) fn ime(&mut self, ime: Ime) {
        let floem_ime = match ime {
            Ime::Enabled => ImeEvent::Enabled,
            Ime::Preedit(text, cursor) => ImeEvent::Preedit { text, cursor },
            Ime::Commit(text) => ImeEvent::Commit(text),
            Ime::Disabled => ImeEvent::Disabled,
            Ime::DeleteSurrounding {
                before_bytes,
                after_bytes,
            } => ImeEvent::DeleteSurrounding {
                before_bytes,
                after_bytes,
            },
        };
        self.input(Event::Ime(floem_ime));
    }

    pub(crate) fn modifiers_changed(&mut self, modifiers: Modifiers) {
        let is_altgr = self.modifiers.contains(Modifiers::ALT_GRAPH);
        let mut modifiers: Modifiers = modifiers;
        if is_altgr {
            modifiers.set(Modifiers::ALT_GRAPH, true);
        }
        self.modifiers = modifiers;
    }

    /// Removes the views queued for removal in this window, until none are queued.
    fn remove_queued_views(&mut self) {
        loop {
            self.process_central_messages();
            let removed: Vec<ViewId> = UPDATE_MESSAGES
                .with(|msgs| msgs.borrow_mut().remove(&self.id).unwrap_or_default())
                .into_iter()
                .filter_map(|msg| match msg {
                    UpdateMessage::RemoveViews(ids) => Some(ids),
                    _ => None,
                })
                .flatten()
                .collect();
            if removed.is_empty() {
                break;
            }
            for id in removed {
                self.window_state.remove_view(id);
            }
        }
    }

    /// Closes a headless window whose owner drops, as [`Self::destroy`] closes a real one. The
    /// view that was current stays so, unless it was this window's root.
    ///
    /// While the thread panics the window sends no [`WindowEvent::Closed`]: a listener that
    /// panicked then would abort the process.
    pub(crate) fn close_dropped(&mut self) {
        if std::thread::panicking() {
            Effect::batch(|| self.remove_views_and_scope());
            self.drop_queued_messages();
            remove_window_id_mapping(&self.id, &self.window_id);
            remove_window_semantics(self.id);
        } else {
            let previous = place::place();
            self.destroy();
            place::set_place(previous);
        }
        clear_hit_test_cache();
    }
}

/// The GPU surface made for a window opened once the app holds GPU resources, or `None` to
/// paint that window on the CPU when it has none.
#[cfg(not(feature = "skia"))]
fn later_window_surface<S, E: std::fmt::Display>(created: Result<S, E>) -> Option<S> {
    match created {
        Ok(surface) => Some(surface),
        Err(err) => {
            eprintln!("[Floem] No GPU surface for this window, painting on the CPU: {err}");
            None
        }
    }
}

/// A view representing a window which manages the main window view and any overlays.
struct WindowView {
    id: ViewId,
}

impl View for WindowView {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_style(&self) -> Option<crate::style::Style> {
        Some(Style::new().width_full().height_full())
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Window".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HasViewId;
    use crate::view::ParentView;
    use crate::{
        event::{Event, WindowEvent, listener},
        views::{Decorators, Empty},
    };
    use std::{cell::Cell, rc::Rc};

    /// Test that we can create a headless WindowHandle.
    #[test]
    fn test_headless_window_handle_creation() {
        let root_id = ViewId::new_root();
        set_current_root(root_id);
        let view = Empty::new().style(|s| s.size(100.0, 100.0));
        let window_handle = WindowHandle::new_headless(root_id, view, Size::new(800.0, 600.0), 1.0);

        // Just verify creation doesn't panic
        assert!(window_handle.window_state.os_scale > 0.0);
    }

    /// Test that headless WindowHandle can dispatch events.
    #[test]
    fn test_headless_event_dispatch() {
        use ui_events::pointer::{
            PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerType,
        };

        let root_id = ViewId::new_root();
        set_current_root(root_id);
        let view = Empty::new().style(|s| s.size(100.0, 100.0));
        let mut window_handle =
            WindowHandle::new_headless(root_id, view, Size::new(800.0, 600.0), 1.0);

        // Create a pointer down event
        let event = Event::Pointer(PointerEvent::Down(PointerButtonEvent {
            state: ui_events::pointer::PointerState {
                position: dpi::PhysicalPosition::new(50.0, 50.0),
                count: 1,
                ..Default::default()
            },
            button: Some(PointerButton::Primary),
            pointer: PointerInfo {
                pointer_id: Some(PointerId::PRIMARY),
                persistent_device_id: None,
                pointer_type: PointerType::Mouse,
            },
        }));

        // Dispatch should not panic
        window_handle.event(event);
    }

    /// Test that headless WindowHandle runs process_update correctly.
    #[test]
    fn test_headless_process_update() {
        use ui_events::pointer::{
            PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerType,
        };

        let root_id = ViewId::new_root();
        set_current_root(root_id);
        let view = Empty::new().style(|s| s.size(100.0, 100.0));
        let mut window_handle =
            WindowHandle::new_headless(root_id, view, Size::new(800.0, 600.0), 1.0);

        // Dispatch pointer down
        window_handle.event(Event::Pointer(PointerEvent::Down(PointerButtonEvent {
            state: ui_events::pointer::PointerState {
                position: dpi::PhysicalPosition::new(50.0, 50.0),
                count: 1,
                ..Default::default()
            },
            button: Some(PointerButton::Primary),
            pointer: PointerInfo {
                pointer_id: Some(PointerId::PRIMARY),
                persistent_device_id: None,
                pointer_type: PointerType::Mouse,
            },
        })));

        // Dispatch pointer up
        window_handle.event(Event::Pointer(PointerEvent::Up(PointerButtonEvent {
            state: ui_events::pointer::PointerState {
                position: dpi::PhysicalPosition::new(50.0, 50.0),
                count: 1,
                ..Default::default()
            },
            button: Some(PointerButton::Primary),
            pointer: PointerInfo {
                pointer_id: Some(PointerId::PRIMARY),
                persistent_device_id: None,
                pointer_type: PointerType::Mouse,
            },
        })));

        // All should complete without panic
    }

    #[test]
    fn test_headless_window_destroy_emits_window_closed() {
        let root_id = ViewId::new_root();
        set_current_root(root_id);

        let closed_count = Rc::new(Cell::new(0));
        let closed_count_for_listener = closed_count.clone();

        let view = Empty::new().style(|s| s.size(100.0, 100.0)).on_event_cont(
            listener::WindowClosed,
            move |_cx, _| {
                closed_count_for_listener.set(closed_count_for_listener.get() + 1);
            },
        );

        let mut window_handle =
            WindowHandle::new_headless(root_id, view, Size::new(800.0, 600.0), 1.0);

        window_handle.event(Event::Window(WindowEvent::CloseRequested));
        assert_eq!(closed_count.get(), 0);

        window_handle.destroy();

        assert_eq!(closed_count.get(), 1);
    }

    /// A window that is not headless and paints with a renderer that loses each frame.
    fn window_that_loses_its_frames() -> (WindowHandle, Arc<super::super::mock::MockWindow>) {
        window_that_loses_its_frames_of(|| Empty::new().into_any())
    }

    fn window_that_loses_its_frames_of(
        view: impl FnOnce() -> crate::view::AnyView,
    ) -> (WindowHandle, Arc<super::super::mock::MockWindow>) {
        let (root, size) = (ViewId::new_root(), Size::new(80.0, 60.0));
        set_current_root(root);
        let mock = Arc::new(super::super::mock::MockWindow::with_size(80, 60));
        let mut window = WindowHandle::new_headless_on(
            root,
            view,
            mock.clone(),
            size,
            1.0,
            false,
            HeadlessConfig::default(),
        );
        window.process_update();
        window.paint_state = PaintState::Initialized {
            renderer: crate::paint::Renderer::Uninitialized { size },
        };
        window.headless = false;
        window.window_state.request_paint = false;
        (window, mock)
    }

    fn asks_in_a_frame(window: &mut WindowHandle, action: impl FnOnce() + 'static) {
        window.frame_actions.push(FrameAction {
            timer: crate::Timer::after(Duration::ZERO, || {}),
            action: Box::new(action),
        });
    }

    #[test]
    fn what_was_asked_for_before_the_renderer_came_is_asked_for_when_it_has() {
        let (mut window, _) = window_that_loses_its_frames();
        asks_in_a_frame(&mut window, || {});
        window.init_renderer();
        assert!(window.next_tick().is_some());
    }

    #[test]
    fn frames_asked_for_before_the_renderer_came_follow_the_display_once_it_has() {
        let display = super::super::frame_clock::tests::TestDisplay::new();
        let (mut window, mock) = window_that_loses_its_frames();
        window.frame_clock = display.clock();
        let (_gpu, waits_for_gpu) = crate::ext_event::channel();
        let pending = PaintState::new_pending(
            mock,
            waits_for_gpu,
            Size::new(80.0, 60.0),
            crate::text::FontEmbolden::Fixed(0.0),
        );
        let ready = mem::replace(&mut window.paint_state, pending);
        asks_in_a_frame(&mut window, || {});
        window.ask_for_frame(Instant::now());
        assert_eq!(window.next_tick(), None, "there is nothing to paint with");
        window.paint_state = ready;
        window.init_renderer();
        let first = window.next_tick().expect("the first frame is its own");
        assert!(!display.runs.get());
        assert!(window.tick_if_due(first));
        // The frame was lost, so it is asked for again.
        assert!(display.runs.get());
        assert_eq!(window.next_tick(), None, "it waits for the display");
        display.called.set(Some(first + Duration::from_millis(16)));
        assert!(window.tick_if_due(Instant::now()));
    }

    /// A window that has shown "old", whose view was replaced by one of "new" since the last pass
    /// over its views, and what each paint shows.
    fn window_with_a_view_replaced() -> (WindowHandle, Rc<RefCell<Vec<&'static str>>>) {
        let painted = Rc::new(RefCell::new(Vec::new()));
        let shows = RwSignal::new("old");
        let scopes = Rc::new(RefCell::new(Vec::new()));
        let (log, made) = (painted.clone(), scopes.clone());
        let (mut window, _) = window_that_loses_its_frames_of(move || {
            crate::views::Stack::new()
                .children_from(
                    move || shows.get(),
                    move |name| {
                        let scope = floem_reactive::Scope::new();
                        made.borrow_mut().push(scope);
                        let (log, name) = (log.clone(), scope.create_rw_signal(name));
                        crate::views::Canvas::new(move |_, _| {
                            log.borrow_mut().push(name.get_untracked());
                        })
                        .style(|s| s.size(20.0, 20.0))
                    },
                )
                .into_any()
        });
        window.paint();
        assert_eq!(painted.take(), ["old"]);
        window.window_state.request_paint = false;
        set_current_root(window.id.root());
        shows.set("new");
        scopes.borrow()[0].dispose();
        (window, painted)
    }

    #[test]
    fn a_paint_shows_what_is_there_now_and_no_view_that_is_gone() {
        type Paint = fn(&mut WindowHandle);
        let cases: [(&str, Paint); 5] = [
            ("the first frame", |window| {
                window.window_state.request_paint = true;
                window.init_renderer();
            }),
            ("the first frame, which nothing asked for", |window| {
                window.init_renderer();
            }),
            ("a frame of the system's own", |window| {
                window.redraw_requested(Instant::now());
            }),
            ("a screenshot", |window| {
                window.screenshot();
            }),
            ("the inspector's", |window| {
                window.capture();
            }),
        ];
        for (case, paint) in cases {
            let (mut window, painted) = window_with_a_view_replaced();
            let paint = std::panic::AssertUnwindSafe(|| paint(&mut window));
            assert!(std::panic::catch_unwind(paint).is_ok(), "{case}");
            let painted = painted.take();
            assert!(!painted.is_empty(), "{case}");
            assert!(
                painted.iter().all(|name| *name == "new"),
                "{case}: {painted:?}"
            );
        }
    }

    /// What is in its place has no layout yet.
    #[test]
    fn a_paint_with_no_pass_before_it_leaves_out_a_view_that_is_gone() {
        let (mut window, painted) = window_with_a_view_replaced();
        window.paint();
        assert!(painted.take().is_empty());
        window.process_update();
        window.paint();
        assert_eq!(painted.take(), ["new"]);
    }

    /// The number that each paint shows, and its width.
    type Painted = Rc<RefCell<Vec<(i32, f64)>>>;

    /// A window whose view is replaced by the next number at the end of each pass, up to `last`,
    /// and what each paint shows with its width.
    fn window_that_replaces_at_the_end_of_a_pass(last: i32) -> (WindowHandle, Painted) {
        let painted = Rc::new(RefCell::new(Vec::new()));
        let shows = RwSignal::new(0);
        let log = painted.clone();
        let (mut window, _) = window_that_loses_its_frames_of(move || {
            crate::views::Stack::new()
                .children_from(
                    move || shows.get(),
                    move |n| {
                        let (log, shown) = (log.clone(), RwSignal::new(n));
                        crate::views::Canvas::new(move |_, size| {
                            log.borrow_mut().push((shown.get_untracked(), size.width));
                        })
                        .style(move |s| s.size(20.0 + f64::from(n), 20.0))
                    },
                )
                .on_event_cont(listener::UpdatePhaseComplete, move |_, _| {
                    let n = shows.get_untracked();
                    if (1..last).contains(&n) {
                        shows.set(n + 1);
                    }
                })
                .into_any()
        });
        shows.set(1);
        window.window_state.request_paint = true;
        (window, painted)
    }

    /// A listener hears of the end of a pass right before the frame is painted.
    #[test]
    fn a_view_that_the_end_of_a_pass_puts_in_is_in_that_frame() {
        type Paint = fn(&mut WindowHandle);
        let cases: [(&str, Paint); 6] = [
            ("the first frame", |window| window.init_renderer()),
            ("a frame of the clock", |window| window.tick(Instant::now())),
            ("a frame of the system's own", |window| {
                window.redraw_requested(Instant::now());
            }),
            ("a screenshot", |window| {
                window.screenshot();
            }),
            ("the inspector's", |window| {
                window.capture();
            }),
            ("a frame without a screen", |window| {
                window.headless = true;
                window.paints_headless_frames = true;
                window.tick(Instant::now());
            }),
        ];
        for (case, paint) in cases {
            let (mut window, painted) = window_that_replaces_at_the_end_of_a_pass(2);
            paint(&mut window);
            // The inspector paints twice.
            let mut painted = painted.take();
            painted.dedup();
            assert_eq!(painted, [(2, 22.0)], "{case}");
        }
    }

    #[test]
    fn a_view_that_is_replaced_at_the_end_of_every_pass_ends_no_frame() {
        let (mut window, painted) = window_that_replaces_at_the_end_of_a_pass(20);
        for _ in 0..20 {
            window.window_state.request_paint = true;
            window.tick(Instant::now());
        }
        assert_eq!(painted.borrow().last(), Some(&(20, 40.0)));
    }

    #[test]
    fn a_frame_of_the_systems_own_that_is_lost_is_asked_for_again() {
        let (mut window, _) = window_that_loses_its_frames();
        window.redraw_requested(Instant::now());
        assert!(window.window_state.request_paint, "the frame was lost");
        assert!(window.next_tick().is_some());
    }

    #[test]
    fn a_window_follows_its_monitor_without_being_told_of_it() {
        #[derive(Debug)]
        struct At144;
        impl winit::monitor::MonitorHandleProvider for At144 {
            fn id(&self) -> u128 {
                144
            }
            fn native_id(&self) -> u64 {
                144
            }
            fn name(&self) -> Option<std::borrow::Cow<'_, str>> {
                None
            }
            fn position(&self) -> Option<winit::dpi::PhysicalPosition<i32>> {
                None
            }
            fn scale_factor(&self) -> f64 {
                1.0
            }
            fn current_video_mode(&self) -> Option<winit::monitor::VideoMode> {
                let rate = std::num::NonZeroU32::new(144_000);
                Some(winit::monitor::VideoMode::new((9, 9).into(), None, rate))
            }
            fn video_modes(&self) -> Box<dyn Iterator<Item = winit::monitor::VideoMode>> {
                Box::new(std::iter::empty())
            }
        }
        let (mut window, mock) = window_that_loses_its_frames();
        *mock.monitor.lock().unwrap() = Some(winit::monitor::MonitorHandle(Arc::new(At144)));
        let start = Instant::now();
        asks_in_a_frame(&mut window, || {});
        window.ask_for_frame(start);
        assert!(window.tick_if_due(start));
        // The frame was lost, so it is asked for again.
        let gap = window.next_tick().unwrap() - start;
        assert_eq!(gap.as_nanos(), 1_000_000_000 / 144);
    }

    /// In a browser an app that wakes itself before the GPU has arrived never lets it arrive.
    #[test]
    fn a_window_that_waits_for_its_gpu_does_not_wake_the_app() {
        let root = ViewId::new_root();
        set_current_root(root);
        let mut window = WindowHandle::new_headless(root, Empty::new(), Size::new(80.0, 60.0), 1.0);
        assert!(matches!(
            window.paint_state,
            PaintState::PendingGpuResources { .. }
        ));
        window.window_state.request_paint = true;
        crate::app::APP_UPDATE_EVENTS.with_borrow_mut(Vec::clear);
        let now = Instant::now();
        window.headless = false;
        window.ask_for_frame(now);
        assert_eq!(window.next_tick(), None);
        assert!(!window.tick_if_due(now));
        window.redraw_requested(now);
        assert!(crate::app::APP_UPDATE_EVENTS.with_borrow(Vec::is_empty));
        assert!(
            window.window_state.request_paint,
            "it still wants its frame"
        );
    }

    #[test]
    fn test_budgeted_update_quiesces_with_unreachable_style_dirty_view() {
        let root_id = ViewId::new_root();
        set_current_root(root_id);
        let view = Empty::new().style(|s| s.size(100.0, 100.0));
        let mut window_handle =
            WindowHandle::new_headless(root_id, view, Size::new(800.0, 600.0), 1.0);

        // Create a view ID that belongs to this root but is not in the tree.
        let orphan = ViewId::new();
        window_handle
            .window_state
            .mark_style_dirty_with(orphan.element_id(), StyleReason::full_recalc());

        // Must quiesce immediately instead of repeatedly trying to style an unreachable view.
        let quiescent =
            window_handle.process_update_budgeted(Instant::now(), Duration::from_secs(5));
        assert!(
            quiescent,
            "process_update_budgeted should quiesce when style dirty contains unreachable views"
        );
        assert!(
            window_handle.window_state.style_dirty.is_empty(),
            "unreachable style dirty entries should be drained"
        );
    }

    #[test]
    fn a_refused_ime_cursor_area_update_does_not_panic() {
        let root_id = ViewId::new_root();
        set_current_root(root_id);
        let view = Empty::new().style(|s| s.size(100.0, 100.0));
        let mut window_handle =
            WindowHandle::new_headless(root_id, view, Size::new(800.0, 600.0), 1.0);
        window_handle.window = Arc::new(crate::window::MockWindow::with_ime_cursor_area_refused());
        assert!(
            window_handle
                .window
                .ime_capabilities()
                .is_some_and(|caps| caps.cursor_area()),
            "the window reports the cursor-area capability, so the update is requested"
        );

        crate::Window::current().set_ime_cursor_area(Point::new(10.0, 10.0), Size::new(1.0, 16.0));
        window_handle.process_update_messages();
    }

    #[test]
    fn an_input_method_is_told_its_place_again_on_a_screen_of_another_scale() {
        let root_id = ViewId::new_root();
        set_current_root(root_id);
        let view = Empty::new().style(|s| s.size(100.0, 100.0));
        let mut handle = WindowHandle::new_headless(root_id, view, Size::new(800.0, 600.0), 1.0);
        let window = Arc::new(crate::window::MockWindow::with_ime());
        handle.window = window.clone();
        let asked = crate::Window::current();
        asked.set_ime_allowed(true);
        asked.set_ime_cursor_area(Point::new(10.0, 10.0), Size::new(1.0, 16.0));
        handle.process_update_messages();
        window.take_told();
        handle.os_scale(2.0);
        let told = window.take_told();
        let updates: Vec<_> = told.iter().filter(|t| t.starts_with("Update")).collect();
        assert_eq!(updates.len(), 1, "{told:?}");
        assert!(updates[0].contains(" x: 10.0"), "{told:?}");
    }

    #[test]
    fn an_input_method_that_is_turned_on_has_the_last_place_it_was_given() {
        let root_id = ViewId::new_root();
        set_current_root(root_id);
        let view = Empty::new().style(|s| s.size(100.0, 100.0));
        let mut handle = WindowHandle::new_headless(root_id, view, Size::new(800.0, 600.0), 1.0);
        let window = Arc::new(crate::window::MockWindow::with_ime());
        handle.window = window.clone();
        let asked = crate::Window::current();
        // The x and the height of each place that the system is told, and what it is told it with.
        let mut told = |scale: f64, ask: &dyn Fn()| -> Vec<(String, f64, f64)> {
            handle.window_state.user_scale = scale;
            ask();
            handle.process_update_messages();
            let told = window.take_told().into_iter();
            told.map(|told| {
                let what = told.split(['(', ' ']).next().unwrap().to_string();
                let number = |name: &str| {
                    told.split_once(name).map_or(-1.0, |(_, rest)| {
                        rest[..rest.find([',', ' ']).unwrap()].parse().unwrap()
                    })
                };
                (what, number(" x: "), number(" height: "))
            })
            .collect()
        };
        let place = |x: f64| asked.set_ime_cursor_area(Point::new(x, 10.0), Size::new(1.0, 16.0));
        let heard = |what: &str, x: f64, height: f64| (what.to_string(), x, height);
        let off = heard("Disable", -1.0, -1.0);
        assert_eq!(
            told(1.0, &|| {
                asked.set_ime_allowed(true);
                place(10.0);
            }),
            [heard("Enable", 0.0, 0.0), heard("Update", 10.0, 16.0)]
        );
        assert_eq!(
            told(1.0, &|| {
                asked.set_ime_allowed(false);
                asked.set_ime_allowed(true);
            }),
            [off.clone(), heard("Enable", 10.0, 16.0)]
        );
        assert_eq!(
            told(2.0, &|| {
                asked.set_ime_allowed(false);
                place(20.0);
                asked.set_ime_allowed(true);
            }),
            [off, heard("Enable", 40.0, 32.0)],
            "a place that is given while it is off, in a window that shows all twice as large"
        );
    }

    /// A headless window holding one focused view that resets dead keys on every key press, and
    /// the mock window it asks.
    fn dead_key_window() -> (WindowHandle, Arc<crate::window::MockWindow>) {
        let root_id = ViewId::new_root();
        set_current_root(root_id);
        let view = Empty::new()
            .style(|s| s.size(100.0, 100.0).focusable())
            .on_event_stop(listener::KeyDown, |_, _| {
                crate::Window::current().reset_dead_keys()
            });
        let view_id = view.view_id();
        let mut window_handle =
            WindowHandle::new_headless(root_id, view, Size::new(800.0, 600.0), 1.0);
        let mock = Arc::new(crate::window::MockWindow::new());
        window_handle.window = mock.clone();
        window_handle.process_update();
        view_id.request_focus();
        window_handle.process_update();
        (window_handle, mock)
    }

    /// German dead circumflex on Backquote, as winit reports it.
    fn dead_circumflex() -> crate::event::KeyEvent {
        crate::event::KeyEvent {
            event: ui_events::keyboard::KeyboardEvent {
                state: ui_events::keyboard::KeyState::Down,
                key: Key::Named(NamedKey::Dead),
                code: ui_events::keyboard::Code::Backquote,
                ..Default::default()
            },
            key_without_modifiers: Key::Named(NamedKey::Unidentified),
            dead_char: Some('^'),
        }
    }

    #[test]
    fn a_dead_key_reset_from_a_key_handler_is_applied_once_before_dispatch_returns() {
        let (mut window_handle, mock) = dead_key_window();
        window_handle.key_event(dead_circumflex());
        assert_eq!(mock.dead_key_resets(), 1, "when dispatch returns");
        window_handle.process_update();
        assert_eq!(mock.dead_key_resets(), 1, "after the next update");
    }

    #[test]
    fn a_dead_key_reset_outside_a_key_event_is_applied_at_the_next_update() {
        let (mut window_handle, mock) = dead_key_window();
        set_current_root(window_handle.id.root());
        crate::Window::current().reset_dead_keys();
        assert_eq!(mock.dead_key_resets(), 0, "before the update");
        window_handle.process_update();
        assert_eq!(mock.dead_key_resets(), 1, "after the update");
    }

    /// A view that counts its style passes, with children.
    struct Counted {
        id: ViewId,
        styled: Rc<Cell<u32>>,
    }

    impl View for Counted {
        fn id(&self) -> ViewId {
            self.id
        }

        fn style_pass(&mut self, _cx: &mut crate::style::StyleCx<'_>) {
            self.styled.set(self.styled.get() + 1);
        }
    }

    /// A tree `depth` levels deep with `width` children per view, each counting its style passes.
    fn counted_tree(
        depth: u32,
        width: u32,
        counts: &mut Vec<(ViewId, Rc<Cell<u32>>)>,
    ) -> impl IntoView + use<> {
        let id = ViewId::new();
        let styled = Rc::new(Cell::new(0));
        counts.push((id, styled.clone()));
        if depth > 1 {
            let children: Vec<_> = (0..width)
                .map(|_| counted_tree(depth - 1, width, counts).into_any())
                .collect();
            id.set_children_vec(children);
        }
        Counted { id, styled }.style(|s| s.padding(1.0))
    }

    #[test]
    fn a_nested_build_styles_each_view_once() {
        use crate::headless::{HeadlessHarness, TestRoot};

        let root = TestRoot::new();
        let mut counts = Vec::new();
        let view = counted_tree(5, 2, &mut counts)
            .into_view()
            .style(|s| s.font_size(14.0));
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        let styled: Vec<u32> = counts.iter().map(|(_, c)| c.get()).collect();
        assert!(
            styled.iter().all(|&n| n == 1),
            "style passes per view, depth first: {styled:?}"
        );
        assert!(
            counts.iter().all(|&(id, _)| !harness.is_style_dirty(id)),
            "a style pass is still pending"
        );
    }

    #[test]
    fn an_inherited_change_reaches_every_descendant_styled_once() {
        use crate::headless::{HeadlessHarness, TestRoot};
        use crate::style::FontSize;

        let root = TestRoot::new();
        let size = RwSignal::new(14.0);
        let mut counts = Vec::new();
        let tree = counted_tree(4, 2, &mut counts);
        let view = tree.into_view().style(move |s| s.font_size(size.get()));
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        for (_, c) in &counts {
            c.set(0);
        }
        size.set(20.0);
        harness.process_update_no_paint();
        for (i, (id, c)) in counts.iter().enumerate().skip(1) {
            assert_eq!(c.get(), 1, "view {i} styled {} times", c.get());
            assert_eq!(
                harness.computed_style(*id).get(FontSize),
                20.0,
                "view {i} kept the old font size"
            );
        }
    }

    /// A view whose first style pass marks `earlier` for restyling, noting how often `earlier`
    /// had been styled by then.
    struct MarksEarlier {
        id: ViewId,
        earlier: ViewId,
        earlier_styled: Rc<Cell<u32>>,
        styled_at_mark: Rc<Cell<Option<u32>>>,
    }

    impl View for MarksEarlier {
        fn id(&self) -> ViewId {
            self.id
        }

        fn style_pass(&mut self, cx: &mut crate::style::StyleCx<'_>) {
            if self.styled_at_mark.get().is_none() {
                self.styled_at_mark.set(Some(self.earlier_styled.get()));
                cx.window_state
                    .mark_style_dirty_with(self.earlier.element_id(), StyleReason::full_recalc());
            }
        }
    }

    #[test]
    fn a_mark_for_a_view_already_styled_in_the_pass_restyles_it() {
        use crate::headless::{HeadlessHarness, TestRoot};
        use crate::views::Stack;

        let root = TestRoot::new();
        let styled = Rc::new(Cell::new(0));
        let styled_at_mark = Rc::new(Cell::new(None));
        let earlier = Counted {
            id: ViewId::new(),
            styled: styled.clone(),
        };
        let earlier_id = earlier.id;
        let later = MarksEarlier {
            id: ViewId::new(),
            earlier: earlier_id,
            earlier_styled: styled.clone(),
            styled_at_mark: styled_at_mark.clone(),
        };
        let mut harness = HeadlessHarness::new_with_size(
            root,
            Stack::new().children((earlier, later)),
            400.0,
            400.0,
        );
        harness.rebuild();
        let at_mark = styled_at_mark.get().expect("the later view was styled");
        assert!(at_mark >= 1, "the earlier view was styled before the mark");
        assert!(
            styled.get() > at_mark,
            "styled {} times, {at_mark} of them before the mark",
            styled.get()
        );
        assert!(!harness.is_style_dirty(earlier_id), "the window settled");
    }

    crate::style_class!(OverlayItem);

    /// A window of counted views with an inherited font size and colour, and a class rule
    /// for overlay items.
    fn styled_window(counts: &mut Vec<(ViewId, Rc<Cell<u32>>)>) -> impl IntoView {
        counted_tree(3, 2, counts).into_view().style(|s| {
            s.font_size(20.0)
                .color(peniko::color::palette::css::BLUE)
                .class(OverlayItem, |s| {
                    s.background(peniko::color::palette::css::RED)
                })
        })
    }

    /// A nested overlay: a container with two items, one of them holding a third.
    fn nested_overlay() -> (Vec<ViewId>, impl View) {
        use crate::HasViewId;
        use crate::views::Stack;
        let inner = Empty::new().class(OverlayItem);
        let a = Empty::new().class(OverlayItem);
        let inner_id = inner.view_id();
        let b = Stack::new().children(inner);
        let ids = vec![a.view_id(), b.view_id(), inner_id];
        let overlay = Stack::new().children((a, b.class(OverlayItem)));
        let mut all = vec![overlay.view_id()];
        all.extend(ids);
        (all, overlay)
    }

    #[test]
    fn opening_an_overlay_restyles_no_other_view() {
        use crate::headless::{HeadlessHarness, TestRoot};

        let root = TestRoot::new();
        let mut counts = Vec::new();
        let view = styled_window(&mut counts);
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        for (_, c) in &counts {
            c.set(0);
        }
        set_current_root(harness.root_id());
        crate::Window::current().add_overlay(|| Empty::new().style(|s| s.size(10.0, 10.0)));
        harness.process_update_no_paint();
        let styled: Vec<u32> = counts.iter().map(|(_, c)| c.get()).collect();
        assert!(
            styled.iter().all(|&n| n == 0),
            "style passes per window view: {styled:?}"
        );
    }

    /// A window whose theme sets an inherited font size and colour and a class rule for
    /// overlay items, run to a settled state.
    fn themed_window<V: IntoView + 'static>(view: impl FnOnce() -> V) -> WindowHandle {
        use peniko::color::palette::css;
        let root_id = ViewId::new_root();
        set_current_root(root_id);
        let view = view();
        let mut handle = WindowHandle::new_headless(root_id, view, Size::new(400.0, 400.0), 1.0);
        let theme = handle
            .window_state
            .default_theme
            .clone()
            .font_size(20.0)
            .color(css::BLUE)
            .class(OverlayItem, |s| s.background(css::RED));
        handle.window_state.default_theme_inherited = WindowState::extract_inherited_props(&theme);
        handle.window_state.default_theme = theme;
        handle.window_state.style_cache.clear();
        root_id.request_all();
        handle.process_update_no_paint();
        handle
    }

    /// The props the themed window sets, as a view computed them.
    fn themed_props(id: ViewId) -> (f64, Option<peniko::Color>, Option<peniko::Brush>) {
        use crate::style::{Background, FontSize, TextColor};
        let style = id.state().borrow().computed_style.clone();
        (
            style.get(FontSize),
            style.get(TextColor),
            style.get(Background),
        )
    }

    #[test]
    fn an_opened_overlay_gets_the_window_s_inherited_and_class_styles() {
        use peniko::color::palette::css;
        let mut counts = Vec::new();
        let mut handle = themed_window(|| counted_tree(3, 2, &mut counts));
        let (ids, overlay) = nested_overlay();
        set_current_root(handle.id);
        crate::Window::current().add_overlay(|| overlay);
        handle.process_update_no_paint();
        for (i, id) in ids.iter().enumerate() {
            let (size, color, background) = themed_props(*id);
            assert_eq!(size, 20.0, "overlay view {i}: font size");
            assert_eq!(color, Some(css::BLUE), "overlay view {i}: text colour");
            if i > 0 {
                assert!(
                    matches!(background, Some(peniko::Brush::Solid(c)) if c == css::RED),
                    "overlay view {i}: the class rule's background, got {background:?}"
                );
            }
        }
    }

    #[test]
    fn closing_an_overlay_leaves_other_views_styled_as_before() {
        let mut counts = Vec::new();
        let mut handle = themed_window(|| counted_tree(3, 2, &mut counts));
        let props = || -> Vec<_> { counts.iter().map(|(id, _)| themed_props(*id)).collect() };
        let before = props();
        let (_, overlay) = nested_overlay();
        set_current_root(handle.id);
        let overlay_id = crate::Window::current().add_overlay(|| overlay).unwrap();
        handle.process_update_no_paint();
        set_current_root(handle.id);
        crate::Window::current().remove_overlay(overlay_id);
        handle.process_update_no_paint();
        assert_eq!(props(), before);
        assert_eq!(before[0].0, 20.0, "the window theme reached the views");
    }

    #[test]
    fn an_overlay_built_before_an_update_gets_the_window_s_styles_when_opened() {
        use peniko::color::palette::css;
        let mut counts = Vec::new();
        let mut handle = themed_window(|| counted_tree(3, 2, &mut counts));
        set_current_root(handle.id);
        let (ids, overlay) = nested_overlay();
        handle.process_update_no_paint();
        set_current_root(handle.id);
        crate::Window::current().add_overlay(|| overlay);
        handle.process_update_no_paint();
        for (i, id) in ids.iter().enumerate() {
            let (size, color, background) = themed_props(*id);
            assert_eq!(size, 20.0, "overlay view {i}: font size");
            assert_eq!(color, Some(css::BLUE), "overlay view {i}: text colour");
            if i > 0 {
                assert!(
                    matches!(background, Some(peniko::Brush::Solid(c)) if c == css::RED),
                    "overlay view {i}: the class rule's background, got {background:?}"
                );
            }
        }
    }

    #[test]
    fn closing_an_overlay_restyles_a_sibling_whose_last_child_rule_applies_again() {
        use crate::HasViewId;
        use peniko::color::palette::css;
        let mut counts = Vec::new();
        let mut handle = themed_window(|| counted_tree(2, 1, &mut counts));
        let a = Empty::new().style(|s| s.size(10.0, 10.0).last_child(|s| s.background(css::RED)));
        let a_id = a.view_id();
        set_current_root(handle.id);
        crate::Window::current().add_overlay(|| a);
        handle.process_update_no_paint();
        let red = || matches!(themed_props(a_id).2, Some(peniko::Brush::Solid(c)) if c == css::RED);
        assert!(red(), "the overlay is the last child");
        set_current_root(handle.id);
        let b = crate::Window::current()
            .add_overlay(|| Empty::new().style(|s| s.size(10.0, 10.0)))
            .unwrap();
        handle.process_update_no_paint();
        assert!(
            !red(),
            "the overlay is not the last child while another is open"
        );
        set_current_root(handle.id);
        crate::Window::current().remove_overlay(b);
        handle.process_update_no_paint();
        assert!(
            red(),
            "the overlay is the last child again once the other is closed"
        );
    }

    #[test]
    fn closing_an_overlay_restyles_no_other_view() {
        use crate::headless::{HeadlessHarness, TestRoot};

        let root = TestRoot::new();
        let mut counts = Vec::new();
        let view = styled_window(&mut counts);
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        set_current_root(harness.root_id());
        let overlay = crate::Window::current()
            .add_overlay(|| Empty::new().style(|s| s.size(10.0, 10.0)))
            .unwrap();
        harness.process_update_no_paint();
        for (_, c) in &counts {
            c.set(0);
        }
        set_current_root(harness.root_id());
        crate::Window::current().remove_overlay(overlay);
        harness.process_update_no_paint();
        let styled: Vec<u32> = counts.iter().map(|(_, c)| c.get()).collect();
        assert!(
            styled.iter().all(|&n| n == 0),
            "style passes per window view: {styled:?}"
        );
    }

    crate::style_class!(MarkedItem);

    #[test]
    fn a_class_rule_change_reaches_a_view_marked_for_a_narrow_reason() {
        use crate::headless::{HeadlessHarness, TestRoot};
        use crate::style::{Background, recalc::StyleReason};
        use peniko::{Brush, color::palette::css};

        let root = TestRoot::new();
        let red = RwSignal::new(false);
        let child_id = ViewId::new();
        let child = Counted {
            id: child_id,
            styled: Rc::new(Cell::new(0)),
        }
        .class(MarkedItem)
        .style(|s| s.size(10.0, 10.0));
        let parent = crate::views::Stack::new()
            .children((child, Empty::new()))
            .style(move |s| {
                let c = if red.get() { css::RED } else { css::GRAY };
                s.class(MarkedItem, move |s| s.background(c))
            });
        let mut harness = HeadlessHarness::new_with_size(root, parent, 400.0, 400.0);
        harness.rebuild();
        let background = |h: &HeadlessHarness| h.computed_style(child_id).get(Background);
        assert!(
            matches!(background(&harness), Some(Brush::Solid(c)) if c == css::GRAY),
            "built with the first class rule: {:?}",
            background(&harness)
        );

        child_id.request_style(StyleReason::animation());
        red.set(true);
        harness.process_update_no_paint();
        assert!(
            matches!(background(&harness), Some(Brush::Solid(c)) if c == css::RED),
            "the view kept the old class rule: {:?}",
            background(&harness)
        );
    }

    /// Where a [`Probe`] calls its function.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Pass {
        Style,
        Measure,
        Finalize,
        Paint,
    }

    /// A view of 10 by 10 that calls `call` in one of the passes.
    struct Probe {
        id: ViewId,
        pass: Pass,
        call: Rc<dyn Fn()>,
    }

    impl Probe {
        fn new(pass: Pass, call: impl Fn() + 'static) -> Self {
            let id = ViewId::new();
            let call: Rc<dyn Fn()> = Rc::new(call);
            if pass == Pass::Finalize {
                let node = id.taffy_node();
                let finalize = call.clone();
                let context = crate::view::LayoutNodeCx::Custom {
                    measure: Box::new(|_, _, node, _, cx| {
                        cx.needs_finalization(node);
                        taffy::Size {
                            width: 10.0,
                            height: 10.0,
                        }
                    }),
                    finalize: Some(Box::new(move |_, _| finalize())),
                    baseline: None,
                };
                id.taffy()
                    .borrow_mut()
                    .set_node_context(node, Some(context))
                    .unwrap();
            }
            Self { id, pass, call }
        }
    }

    impl View for Probe {
        fn id(&self) -> ViewId {
            self.id
        }

        fn style_pass(&mut self, _cx: &mut StyleCx<'_>) {
            if self.pass == Pass::Style {
                (self.call)();
            }
        }

        fn measure(&mut self, _cx: &mut crate::view::MeasureCx) -> Option<Size> {
            if self.pass == Pass::Measure {
                (self.call)();
            }
            Some(Size::new(10.0, 10.0))
        }

        fn paint(&mut self, _cx: &mut crate::context::PaintCx) {
            if self.pass == Pass::Paint {
                (self.call)();
            }
        }
    }

    /// In the first `pass` over it a probe sets the rows of a stack from `before` to `after`.
    /// Row 0 is the probe.
    fn sets_rows_in_a_pass(pass: Pass, before: &[usize], after: &[usize]) {
        use crate::headless::{HeadlessHarness, TestRoot};
        use crate::views::Stack;

        let root = TestRoot::new();
        let rows = RwSignal::new(before.to_vec());
        let set = Rc::new(Cell::new(false));
        let probe_set = set.clone();
        let to = after.to_vec();
        let stack = Stack::new()
            .keyed_children(
                move || rows.get(),
                |row| *row,
                move |row| {
                    if row > 0 {
                        return Empty::new().style(|s| s.size(10.0, 10.0)).into_any();
                    }
                    let (set, to) = (probe_set.clone(), to.clone());
                    Probe::new(pass, move || {
                        if !set.replace(true) {
                            rows.set(to.clone());
                        }
                    })
                    .into_any()
                },
            )
            .style(|s| s.flex_col());
        let id = stack.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, stack, 100.0, 100.0);
        harness.rebuild();
        assert!(set.get(), "{pass:?}: the probe was called");
        if pass == Pass::Paint {
            harness.rebuild();
        }
        let shown: Vec<_> = id
            .children()
            .iter()
            .map(|child| child.layout_rect_in_parent())
            .collect();
        let expected: Vec<_> = (0..after.len())
            .map(|n| {
                kurbo::Rect::new(0.0, 0.0, 10.0, 10.0)
                    + peniko::kurbo::Vec2::new(0.0, n as f64 * 10.0)
            })
            .collect();
        assert_eq!(shown, expected, "{pass:?}: {before:?} to {after:?}");
    }

    fn sets_all_rows_in_a_pass(pass: Pass) {
        sets_rows_in_a_pass(pass, &[1, 0], &[1, 0, 2, 3]);
        sets_rows_in_a_pass(pass, &[1, 2, 0, 3], &[0]);
        sets_rows_in_a_pass(pass, &[1, 0, 2], &[2, 0, 1]);
        sets_rows_in_a_pass(pass, &[1, 0, 2], &[1, 2]);
    }

    #[test]
    fn a_measure_can_change_what_is_in_the_tree() {
        sets_all_rows_in_a_pass(Pass::Measure);
    }

    #[test]
    fn a_finalize_function_can_change_what_is_in_the_tree() {
        sets_all_rows_in_a_pass(Pass::Finalize);
    }

    #[test]
    fn a_style_pass_can_change_what_is_in_the_tree() {
        sets_all_rows_in_a_pass(Pass::Style);
    }

    #[test]
    fn a_paint_can_change_what_is_in_the_tree() {
        sets_all_rows_in_a_pass(Pass::Paint);
    }

    #[cfg(feature = "editor")]
    #[test]
    fn a_line_first_laid_out_in_a_measure_can_change_the_rows_in_view() {
        use crate::headless::{HeadlessHarness, TestRoot};
        use crate::views::{Stack, TextEditor};

        let root = TestRoot::new();
        let text: String = (0..100)
            .map(|n| format!("line {n} {}\n", "and more words ".repeat(20)))
            .collect();
        let editor = TextEditor::new(text.as_str()).style(|s| s.size(300.0, 200.0));
        let ed = editor.editor().clone();
        let measured = ed.clone();
        let line = Rc::new(Cell::new(None));
        let to_lay_out = line.clone();
        let probe = Probe::new(Pass::Measure, move || {
            if let Some(line) = to_lay_out.take() {
                measured.text_layout(line);
            }
        });
        let probe_id = probe.id;
        let screen_lines = ed.screen_lines;
        let numbers = Stack::new().keyed_children(
            move || screen_lines.get().lines.to_vec(),
            |row| *row,
            |_| Empty::new().style(|s| s.size(10.0, 10.0)),
        );
        let view = Stack::new().children((editor, probe, numbers));
        let mut harness = HeadlessHarness::new_with_size(root, view, 600.0, 400.0);
        harness.rebuild();
        ed.scroll_to
            .set(Some(peniko::kurbo::Vec2::new(0.0, 1500.0)));
        harness.rebuild();
        let before = screen_lines.get_untracked().lines.to_vec();
        let first = before[0].line;
        assert!(first > 1, "{before:?}");
        line.set(Some(first - 1));
        probe_id.mark_view_layout_dirty().unwrap();
        probe_id.request_layout();
        harness.rebuild();
        assert_eq!(line.get(), None, "the line was laid out");
        assert_ne!(screen_lines.get_untracked().lines.to_vec(), before);
    }
}

#[cfg(test)]
mod focus_tests {
    use super::MAX_UPDATE_ROUNDS;
    use crate::view::ParentView;
    use std::{
        any::Any,
        cell::{Cell, RefCell},
        rc::Rc,
        time::Duration,
    };

    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};

    use crate::{
        HasViewId, IntoView, Timer,
        context::UpdateCx,
        event::listener,
        headless::{HeadlessHarness, TestRoot},
        platform::Instant,
        style::{StyleCx, recalc::StyleReason},
        view::{AnyView, View, ViewId},
        views::{Decorators, Empty, Stack, Tab},
    };

    /// A focusable 10 by 10 view.
    fn focusable() -> Empty {
        Empty::new().style(|s| s.size(10., 10.).focusable())
    }

    /// A window holding a focusable view `existing`, styled and focused, and a derived child that
    /// builds `child` while `show` is true. Returns the harness and `existing`'s id.
    fn scene(
        show: RwSignal<bool>,
        child: impl Fn() -> Empty + 'static,
    ) -> (HeadlessHarness, ViewId) {
        let root = TestRoot::new();
        let existing = focusable();
        let existing_id = existing.view_id();
        let view = Stack::new().children((
            existing,
            Stack::new().children(move || {
                if show.get() {
                    child().into_any()
                } else {
                    Empty::new().into_any()
                }
            }),
        ));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100., 100.);
        harness.rebuild();
        existing_id.request_focus();
        harness.rebuild();
        assert!(
            harness.is_focused(existing_id),
            "the existing view starts focused"
        );
        (harness, existing_id)
    }

    /// A child builder that makes `make()`, requests focus on it, and records its id.
    fn requesting(
        built: Rc<Cell<Option<ViewId>>>,
        make: impl Fn() -> Empty + 'static,
    ) -> impl Fn() -> Empty + 'static {
        move || {
            let view = make();
            view.view_id().request_focus();
            built.set(Some(view.view_id()));
            view
        }
    }

    #[test]
    fn a_view_that_requests_focus_while_built_is_focused_after_that_update() {
        let show = RwSignal::new(false);
        let built = Rc::new(Cell::new(None));
        let (mut harness, existing) = scene(show, requesting(built.clone(), focusable));

        show.set(true);
        harness.process_update_no_paint();

        let new = built.get().expect("the child was built");
        assert!(harness.is_focused(new), "the new view is focused");
        assert!(
            !harness.is_focused(existing),
            "the existing view lost focus"
        );
    }

    /// How a view that has just been shown comes to be asked the focus for.
    #[derive(Clone, Copy, Debug)]
    enum Asks {
        BeforeItIsShown,
        AfterItIsShown,
        ByATimer,
    }

    /// Asks for the focus of the view that `scene` makes as it is shown, and expects it there after
    /// a frame and after an update alone.
    #[track_caller]
    fn has_the_focus_once_shown(scene: impl Fn() -> (AnyView, ViewId, Rc<dyn Fn()>)) {
        for asks in [Asks::BeforeItIsShown, Asks::AfterItIsShown, Asks::ByATimer] {
            for paints in [false, true] {
                let root = TestRoot::new();
                let (view, target, show) = scene();
                let existing = focusable();
                let existing_id = existing.view_id();
                let view = Stack::vertical().children((existing.into_any(), view));
                let mut harness = HeadlessHarness::new_with_size(root, view, 100., 100.);
                existing_id.request_focus();
                harness.rebuild();
                match asks {
                    Asks::BeforeItIsShown => {
                        target.request_focus();
                        show();
                    }
                    Asks::AfterItIsShown => {
                        show();
                        target.request_focus();
                    }
                    Asks::ByATimer => {
                        Timer::after(Duration::from_millis(10), move || {
                            show();
                            target.request_focus();
                        });
                        harness.advance_clock(Duration::from_millis(20));
                    }
                }
                if paints {
                    harness.rebuild();
                } else {
                    harness.process_update_no_paint();
                }
                assert!(harness.is_focused(target), "{asks:?}, paints: {paints}");
            }
        }
    }

    /// Two pages, or pages in the second one `deep` times, with `target` in the last.
    fn pages(page: RwSignal<usize>, deep: usize, target: Rc<RefCell<Option<Empty>>>) -> Tab<usize> {
        Tab::new(
            move || Some(page.get()),
            || [0, 1],
            |page| *page,
            move |at| match (at, deep) {
                (0, _) => focusable().into_any(),
                (_, 0) => target.take().expect("made once").into_any(),
                _ => pages(page, deep - 1, target.clone()).into_any(),
            },
        )
    }

    #[test]
    fn a_page_has_the_focus_that_is_asked_for_as_it_is_shown() {
        for deep in 0..3 {
            has_the_focus_once_shown(|| {
                let page = RwSignal::new(0);
                let target = focusable();
                let id = target.view_id();
                let target = Rc::new(RefCell::new(Some(target)));
                let view = pages(page, deep, target).into_any();
                (view, id, Rc::new(move || page.set(1)))
            });
        }
    }

    #[test]
    fn a_child_made_from_a_state_has_the_focus_that_is_asked_for() {
        has_the_focus_once_shown(|| {
            let page = RwSignal::new(0);
            let second = focusable();
            let id = second.view_id();
            let second = RefCell::new(Some(second));
            let place = Stack::new().children_from(
                move || page.get(),
                move |page| match page {
                    0 => (focusable(),),
                    _ => (second.take().expect("made once"),),
                },
            );
            (place.into_any(), id, Rc::new(move || page.set(1)))
        });
    }

    #[test]
    fn a_view_that_its_own_style_shows_has_the_focus_that_is_asked_for() {
        has_the_focus_once_shown(|| {
            let shown = RwSignal::new(false);
            let view = focusable().style(move |s| s.apply_if(!shown.get(), |s| s.hide()));
            let id = view.view_id();
            (view.into_any(), id, Rc::new(move || shown.set(true)))
        });
    }

    /// Shows its child a step after it is shown itself: its style pass tells it to.
    struct ShowsInTurn {
        id: ViewId,
    }

    impl View for ShowsInTurn {
        fn id(&self) -> ViewId {
            self.id
        }

        fn update(&mut self, _cx: &mut UpdateCx, _state: Box<dyn Any>) {
            for child in self.id.children() {
                child.set_visible();
            }
        }

        fn style_pass(&mut self, _cx: &mut StyleCx<'_>) {
            let state = self.id.state();
            let state = state.borrow();
            let inherited = &state.style_interaction_cx;
            if !inherited.hidden && !state.parent_set_style_interaction.hidden {
                self.id.update_state(());
            }
        }
    }

    #[test]
    fn a_view_shown_by_views_that_show_each_other_in_turn_has_the_focus_that_is_asked_for() {
        has_the_focus_once_shown(|| {
            let target = focusable();
            let id = target.view_id();
            let mut view = target.into_any();
            for _ in 0..3 {
                let around = ShowsInTurn { id: ViewId::new() };
                view.id().set_hidden();
                around.id.set_children([view]);
                view = around.into_any();
            }
            let shown = RwSignal::new(false);
            let view = Stack::new()
                .children((view,))
                .style(move |s| s.apply_if(!shown.get(), |s| s.hide()));
            (view.into_any(), id, Rc::new(move || shown.set(true)))
        });
    }

    #[test]
    fn a_view_that_cannot_have_the_focus_leaves_it_where_it_is() {
        for what in ["plain", "hidden", "in a hidden one", "disabled"] {
            let root = TestRoot::new();
            let heard = Rc::new(RefCell::new(Vec::new()));
            let (lost, gained) = (heard.clone(), heard.clone());
            let holder = focusable()
                .on_event_cont(listener::FocusLost, move |_, _| {
                    lost.borrow_mut().push("lost")
                })
                .on_event_cont(listener::FocusGained, move |_, _| {
                    gained.borrow_mut().push("gained")
                });
            let holder_id = holder.view_id();
            let other = match what {
                "plain" => Empty::new().style(|s| s.size(10., 10.)),
                "hidden" => focusable().style(|s| s.hide()),
                "disabled" => focusable().style(|s| s.set_disabled(true)),
                _ => focusable(),
            };
            let other_id = other.view_id();
            let is_hidden = what == "in a hidden one";
            let around = Stack::new()
                .children((other,))
                .style(move |s| s.apply_if(is_hidden, |s| s.hide()));
            let view = Stack::vertical().children((holder.into_any(), around.into_any()));
            let mut harness = HeadlessHarness::new_with_size(root, view, 100., 100.);
            holder_id.request_focus();
            harness.rebuild();
            other_id.request_focus();
            harness.rebuild();
            assert!(harness.is_focused(holder_id), "{what}");
            assert_eq!(*heard.borrow(), ["gained"], "{what}");
        }
    }

    /// A palette over a page that goes as the first page, whose view had the focus, comes back.
    #[test]
    fn the_focus_goes_back_into_a_page_that_is_shown_as_its_holder_goes() {
        let root = TestRoot::new();
        let page = RwSignal::new(0);
        let is_open = RwSignal::new(true);
        let first = focusable();
        let first_id = first.view_id();
        let first = RefCell::new(Some(first));
        let pages = Tab::new(
            move || Some(page.get()),
            || [0, 1],
            |page| *page,
            move |page| match page {
                0 => first.take().expect("made once"),
                _ => focusable(),
            },
        );
        let input = focusable();
        let input_id = input.view_id();
        let palette = Stack::new().children((input,)).style(move |s| {
            s.focus_scope(crate::style::FocusScope::new().restore_focus(true))
                .apply_if(!is_open.get(), |s| s.hide())
        });
        let view = Stack::vertical().children((pages.into_any(), palette.into_any()));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100., 100.);
        first_id.request_focus();
        harness.rebuild();
        page.set(1);
        input_id.request_focus();
        harness.rebuild();
        assert!(harness.is_focused(input_id));
        page.set(0);
        is_open.set(false);
        harness.rebuild();
        assert!(harness.is_focused(first_id));
    }

    /// Asks for a style and for the focus in each of its style passes.
    struct NeverRests {
        id: ViewId,
        passes: Rc<Cell<usize>>,
    }

    impl View for NeverRests {
        fn id(&self) -> ViewId {
            self.id
        }

        fn style_pass(&mut self, _cx: &mut StyleCx<'_>) {
            self.passes.set(self.passes.get() + 1);
            self.id.request_style(StyleReason::style_pass());
            self.id.request_focus();
        }
    }

    #[test]
    fn a_view_that_never_rests_and_asks_for_the_focus_takes_no_more_rounds() {
        let root = TestRoot::new();
        let passes = Rc::new(Cell::new(0));
        let id = ViewId::new();
        let view = NeverRests {
            id,
            passes: passes.clone(),
        };
        let harness = HeadlessHarness::new_with_size(root, view, 100., 100.);
        harness.with_window(|window| {
            passes.set(0);
            window.process_update_budgeted(Instant::now(), Duration::MAX);
        });
        let passes = passes.get();
        assert!(passes <= MAX_UPDATE_ROUNDS + 1, "{passes} style passes");
    }

    #[test]
    fn a_focus_asked_for_into_a_page_that_stays_hidden_is_dropped() {
        let root = TestRoot::new();
        let page = RwSignal::new(0);
        let target = focusable();
        let id = target.view_id();
        let pages = pages(page, 0, Rc::new(RefCell::new(Some(target))));
        let mut harness = HeadlessHarness::new_with_size(root, pages, 100., 100.);
        id.request_focus();
        harness.settle().expect("the rounds end");
        assert!(!harness.is_focused(id));
        page.set(1);
        harness.settle().expect("the rounds end");
        assert!(!harness.is_focused(id), "asked for before it was shown");
    }

    #[test]
    fn a_view_in_the_windows_first_build_that_requests_focus_is_focused() {
        let root = TestRoot::new();
        let view = focusable();
        let id = view.view_id();
        id.request_focus();
        let mut harness = HeadlessHarness::new_with_size(root, view, 100., 100.);
        harness.process_update_no_paint();

        assert!(harness.is_focused(id));
    }

    #[test]
    fn a_new_view_focused_this_way_gets_one_focus_event_and_its_focus_style() {
        let show = RwSignal::new(false);
        let built = Rc::new(Cell::new(None));
        let gained = Rc::new(Cell::new(0));
        let counter = gained.clone();
        let make = move || {
            let counter = counter.clone();
            Empty::new()
                .style(|s| s.size(10., 10.).focusable().focus(|s| s.width(30.)))
                .on_event_cont(listener::FocusGained, move |_, _| {
                    counter.set(counter.get() + 1)
                })
        };
        let (mut harness, _) = scene(show, requesting(built.clone(), make));

        show.set(true);
        harness.process_update_no_paint();

        let new = built.get().expect("the child was built");
        assert_eq!(gained.get(), 1, "one focus-gained event");
        assert_eq!(
            harness.layout_rect_in_parent(new).width(),
            30.,
            "the focus style applies in the same update"
        );
    }

    #[test]
    fn a_new_view_styled_not_focusable_resolves_as_a_styled_one_does() {
        let not_focusable = || Empty::new().style(|s| s.size(10., 10.));

        // The view already built and styled, then asked for focus.
        let show = RwSignal::new(true);
        let built = Rc::new(Cell::new(None));
        let recorded = built.clone();
        let (mut harness, existing) = scene(show, move || {
            let view = not_focusable();
            recorded.set(Some(view.view_id()));
            view
        });
        let target = built.get().expect("the child was built");
        target.request_focus();
        harness.process_update_no_paint();
        let styled = (harness.is_focused(existing), harness.is_focused(target));

        // The same view, asking for focus as it is built.
        let show = RwSignal::new(false);
        let built = Rc::new(Cell::new(None));
        let (mut harness, existing) = scene(show, requesting(built.clone(), not_focusable));
        show.set(true);
        harness.process_update_no_paint();
        let new = built.get().expect("the child was built");
        let fresh = (harness.is_focused(existing), harness.is_focused(new));

        assert!(!fresh.1, "the new view is not focused");
        assert_eq!(
            fresh, styled,
            "(existing focused, target focused) match the styled case"
        );
    }

    #[test]
    fn a_styled_view_asked_for_focus_is_focused_with_its_focus_style_in_that_update() {
        let root = TestRoot::new();
        let first = focusable();
        let second = Empty::new().style(|s| s.size(10., 10.).focusable().focus(|s| s.width(30.)));
        let (first_id, second_id) = (first.view_id(), second.view_id());
        let mut harness = HeadlessHarness::new_with_size(
            root,
            Stack::new().children((first, second)),
            100.,
            100.,
        );
        harness.rebuild();
        first_id.request_focus();
        harness.rebuild();

        second_id.request_focus();
        harness.process_update_no_paint();

        assert!(harness.is_focused(second_id));
        assert_eq!(
            harness.layout_rect_in_parent(second_id).width(),
            30.,
            "its focus style applies"
        );
    }

    /// A window with a focused view `other` and a focusable `target` placed by `wrap`.
    fn changed_in_the_same_update(
        wrap: impl FnOnce(Empty) -> crate::AnyView,
    ) -> (HeadlessHarness, ViewId, ViewId) {
        let root = TestRoot::new();
        let other = focusable();
        let target = focusable();
        let (other_id, target_id) = (other.view_id(), target.view_id());
        let mut harness = HeadlessHarness::new_with_size(
            root,
            Stack::new().children((other, wrap(target))),
            100.,
            100.,
        );
        harness.rebuild();
        other_id.request_focus();
        harness.rebuild();
        assert!(
            harness.is_focused(other_id),
            "the other view starts focused"
        );
        (harness, other_id, target_id)
    }

    #[test]
    fn a_hidden_view_shown_and_asked_for_focus_in_one_update_is_focused() {
        let hidden = RwSignal::new(true);
        let (mut harness, _, target) = changed_in_the_same_update(|t| {
            t.style(move |s| s.apply_if(hidden.get(), |s| s.hide()))
                .into_any()
        });

        hidden.set(false);
        target.request_focus();
        harness.process_update_no_paint();

        assert!(harness.is_focused(target));
    }

    #[test]
    fn a_view_whose_hidden_ancestor_is_shown_in_the_same_update_is_focused() {
        let hidden = RwSignal::new(true);
        let (mut harness, _, target) = changed_in_the_same_update(|t| {
            crate::views::Stack::new()
                .children(t)
                .style(move |s| s.apply_if(hidden.get(), |s| s.hide()))
                .into_any()
        });

        hidden.set(false);
        target.request_focus();
        harness.process_update_no_paint();

        assert!(harness.is_focused(target));
    }

    #[test]
    fn a_disabled_view_enabled_and_asked_for_focus_in_one_update_is_focused() {
        let disabled = RwSignal::new(true);
        let (mut harness, _, target) = changed_in_the_same_update(|t| {
            t.style(move |s| s.set_disabled(disabled.get())).into_any()
        });

        disabled.set(false);
        target.request_focus();
        harness.process_update_no_paint();

        assert!(harness.is_focused(target));
    }

    #[test]
    fn requests_and_clears_in_one_update_take_effect_in_order() {
        let root = TestRoot::new();
        let first = focusable();
        let second = focusable();
        let (first_id, second_id) = (first.view_id(), second.view_id());
        let mut harness = HeadlessHarness::new_with_size(
            root,
            Stack::new().children((first, second)),
            100.,
            100.,
        );
        harness.rebuild();
        first_id.request_focus();
        harness.rebuild();

        second_id.request_focus();
        second_id.clear_focus();
        harness.process_update_no_paint();
        assert!(
            !harness.is_focused(first_id) && !harness.is_focused(second_id),
            "request then clear leaves nothing focused"
        );

        second_id.clear_focus();
        second_id.request_focus();
        harness.process_update_no_paint();
        assert!(
            harness.is_focused(second_id),
            "clear then request focuses the target"
        );

        first_id.request_focus();
        second_id.request_focus();
        harness.process_update_no_paint();
        assert!(
            harness.is_focused(second_id),
            "of two requests the second wins"
        );
    }

    /// Runs one budgeted update, as a window does, and returns whether it was quiescent.
    fn budgeted_update(harness: &mut HeadlessHarness) -> bool {
        harness.with_window(|window| {
            window.process_update_budgeted(
                crate::platform::Instant::now(),
                crate::platform::Duration::from_secs(1),
            )
        })
    }

    #[test]
    fn a_windows_budgeted_update_focuses_a_styled_view_asked_with_no_style_change() {
        let root = TestRoot::new();
        let first = focusable();
        let second = focusable();
        let (first_id, second_id) = (first.view_id(), second.view_id());
        let mut harness = HeadlessHarness::new_with_size(
            root,
            Stack::new().children((first, second)),
            100.,
            100.,
        );
        harness.rebuild();
        first_id.request_focus();
        harness.rebuild();

        second_id.request_focus();
        let quiescent = budgeted_update(&mut harness);

        assert!(
            harness.is_focused(second_id),
            "the request lands in one call"
        );
        assert!(quiescent, "the call ends quiescent");
    }

    #[test]
    fn a_windows_budgeted_update_focuses_a_view_built_asking_for_focus() {
        let show = RwSignal::new(false);
        let built = Rc::new(Cell::new(None));
        let (mut harness, _) = scene(show, requesting(built.clone(), focusable));

        show.set(true);
        let quiescent = budgeted_update(&mut harness);

        let new = built.get().expect("the child was built");
        assert!(
            harness.is_focused(new),
            "the new view is focused in one call"
        );
        assert!(quiescent, "the call ends quiescent");
    }

    #[test]
    fn the_last_of_two_requests_in_one_update_wins() {
        // A new view first, then an existing one: the existing one ends focused.
        let show = RwSignal::new(false);
        let built = Rc::new(Cell::new(None));
        let (mut harness, existing) = scene(show, requesting(built.clone(), focusable));
        show.set(true);
        existing.request_focus();
        harness.process_update_no_paint();
        assert!(
            harness.is_focused(existing),
            "the later request, the existing view, wins"
        );

        // An existing view first, then a new one: the new one ends focused.
        let show = RwSignal::new(false);
        let built = Rc::new(Cell::new(None));
        let other = Rc::new(Cell::new(None));
        let other_in = other.clone();
        let make = move || {
            if let Some(other) = other_in.get() {
                ViewId::request_focus(&other);
            }
            focusable()
        };
        let (mut harness, existing) = scene(show, requesting(built.clone(), make));
        other.set(Some(existing));
        show.set(true);
        harness.process_update_no_paint();
        let new = built.get().expect("the child was built");
        assert!(
            harness.is_focused(new),
            "the later request, the new view, wins"
        );
    }

    #[test]
    fn a_clear_focus_after_a_waiting_request_leaves_nothing_focused() {
        let show = RwSignal::new(false);
        let built = Rc::new(Cell::new(None));
        let (mut harness, existing) = scene(show, requesting(built.clone(), focusable));

        show.set(true);
        existing.clear_focus();
        harness.process_update_no_paint();

        let new = built.get().expect("the child was built");
        assert!(!harness.is_focused(new), "the new view is not focused");
        assert!(
            !harness.is_focused(existing),
            "the existing view is not focused"
        );
    }

    #[test]
    fn a_new_view_removed_before_its_style_pass_leaves_focus_where_it_was() {
        let show = RwSignal::new(false);
        let built = Rc::new(Cell::new(None));
        let (mut harness, existing) = scene(show, requesting(built.clone(), focusable));

        show.set(true);
        show.set(false);
        harness.process_update_no_paint();

        assert!(built.get().is_some(), "the child was built");
        assert!(
            harness.is_focused(existing),
            "focus stays on the existing view"
        );
    }

    type Log = Rc<std::cell::RefCell<Vec<String>>>;

    /// Records `FocusGained`, `FocusLost` and `KeyDown` that target the view, as
    /// `"<event>:<name>"`.
    fn targeted<V: Decorators>(view: V, name: &'static str, log: &Log) -> V::Intermediate
    where
        V::Intermediate: Decorators<Intermediate = V::Intermediate>,
    {
        use crate::event::EventPropagation;
        use crate::event::{EventCallbackConfig, Phases};
        let target = EventCallbackConfig {
            phases: Phases::TARGET,
        };
        let (gained, lost, key) = (log.clone(), log.clone(), log.clone());
        view.on_event_with_config(listener::FocusGained, target, move |_, _| {
            gained.borrow_mut().push(format!("gained:{name}"));
            EventPropagation::Continue
        })
        .on_event_with_config(listener::FocusLost, target, move |_, _| {
            lost.borrow_mut().push(format!("lost:{name}"));
            EventPropagation::Continue
        })
        .on_event_with_config(listener::KeyDown, target, move |_, _| {
            key.borrow_mut().push(format!("key:{name}"));
            EventPropagation::Continue
        })
    }

    /// `outer` holding `middle` holding `slot` holding a keyboard-navigable `input`. `outer` and
    /// `middle` are focusable when `focusable`; `outer` is red while focus-visible, `middle` green
    /// while focused, and `slot` blue while focus is within it. `show_input` and `show_middle`
    /// hide those views; `present` removes the input.
    struct Hiding {
        harness: HeadlessHarness,
        outer: ViewId,
        middle: ViewId,
        slot: ViewId,
        input: Rc<Cell<Option<ViewId>>>,
        show_input: RwSignal<bool>,
        show_middle: RwSignal<bool>,
        present: RwSignal<bool>,
        log: Log,
    }

    impl Hiding {
        fn new(focusable: bool) -> Hiding {
            let root = TestRoot::new();
            let log = Log::default();
            let show_input = RwSignal::new(true);
            let show_middle = RwSignal::new(true);
            let present = RwSignal::new(true);
            let input = Rc::new(Cell::new(None));
            let slot = {
                let (log, input) = (log.clone(), input.clone());
                Stack::new()
                    .children(move || {
                        if present.get() {
                            let view = targeted(
                                Empty::new().style(move |s| {
                                    s.size(10., 10.)
                                        .keyboard_navigable()
                                        .apply_if(!show_input.get(), |s| s.hide())
                                }),
                                "input",
                                &log,
                            );
                            input.set(Some(view.view_id()));
                            view.into_any()
                        } else {
                            Empty::new().into_any()
                        }
                    })
                    .style(|s| s.focus_within(|s| s.background(palette::css::BLUE)))
            };
            let slot_id = slot.view_id();
            let middle = targeted(
                Stack::new().children((slot,)).style(move |s| {
                    s.size(40., 40.)
                        .apply_if(focusable, |s| s.focusable())
                        .focus(|s| s.background(palette::css::GREEN))
                        .apply_if(!show_middle.get(), |s| s.hide())
                }),
                "middle",
                &log,
            );
            let middle_id = middle.view_id();
            let outer = targeted(
                Stack::new().children((middle,)).style(move |s| {
                    s.size(80., 80.)
                        .apply_if(focusable, |s| s.focusable())
                        .focus_visible(|s| s.background(palette::css::RED))
                }),
                "outer",
                &log,
            );
            let outer_id = outer.view_id();
            let mut harness = HeadlessHarness::new_with_size(root, outer, 100., 100.);
            harness.rebuild();
            Hiding {
                harness,
                outer: outer_id,
                middle: middle_id,
                slot: slot_id,
                input,
                show_input,
                show_middle,
                present,
                log,
            }
        }

        fn input(&self) -> ViewId {
            self.input.get().expect("the input was built")
        }

        /// Focuses the input by request, then forgets the events that caused.
        fn focus_input(&mut self) {
            self.input().request_focus();
            self.harness.rebuild();
            assert!(
                self.harness.is_focused(self.input()),
                "the input is focused"
            );
            self.log.borrow_mut().clear();
        }

        fn events(&self) -> Vec<String> {
            std::mem::take(&mut *self.log.borrow_mut())
        }

        fn nothing_focused(&self) -> bool {
            self.harness
                .with_window(|window| window.window_state.focus_state.current_path().is_empty())
        }

        fn background(&self, id: ViewId) -> Option<peniko::Brush> {
            self.harness
                .computed_style(id)
                .get(crate::style::Background)
        }

        fn press_a(&mut self) {
            use ui_events::keyboard::{Code, Key, Modifiers};
            self.harness
                .key_down(Key::Character("a".into()), Code::KeyA, Modifiers::empty());
        }
    }

    use peniko::color::palette;

    #[test]
    fn a_hidden_focused_view_hands_focus_to_its_nearest_focusable_ancestor() {
        let mut scene = Hiding::new(true);
        scene.focus_input();

        scene.show_input.set(false);
        scene.harness.rebuild();

        assert!(
            scene.harness.is_focused(scene.middle),
            "the middle has focus"
        );
        assert_eq!(scene.events(), ["lost:input", "gained:middle"]);
    }

    #[test]
    fn the_focus_within_and_focus_styles_follow_the_move_off_a_hidden_view() {
        use peniko::Brush;
        let mut scene = Hiding::new(true);
        scene.focus_input();
        assert_eq!(
            scene.background(scene.slot),
            Some(Brush::Solid(palette::css::BLUE)),
            "the slot has focus within before the hide"
        );

        scene.show_input.set(false);
        scene.harness.rebuild();

        assert_ne!(
            scene.background(scene.slot),
            Some(Brush::Solid(palette::css::BLUE)),
            "the slot loses focus within"
        );
        assert_eq!(
            scene.background(scene.middle),
            Some(Brush::Solid(palette::css::GREEN)),
            "the middle takes the focus style"
        );
    }

    #[test]
    fn a_windows_budgeted_update_moves_focus_off_a_hidden_view() {
        let mut scene = Hiding::new(true);
        scene.focus_input();

        scene.show_input.set(false);
        let quiescent = budgeted_update(&mut scene.harness);

        assert!(
            scene.harness.is_focused(scene.middle),
            "the middle has focus after one call"
        );
        assert!(quiescent, "the call ends quiescent");
    }

    #[test]
    fn a_key_after_the_hide_reaches_the_ancestor_not_the_hidden_view() {
        let mut scene = Hiding::new(true);
        scene.focus_input();
        scene.show_input.set(false);
        scene.harness.rebuild();
        scene.events();

        scene.press_a();

        assert_eq!(scene.events(), ["key:middle"]);
    }

    #[test]
    fn a_removed_focused_view_hands_focus_on_with_no_focus_lost() {
        let mut scene = Hiding::new(true);
        scene.focus_input();
        let input = scene.input().element_id();

        scene.present.set(false);
        scene.harness.rebuild();

        assert!(
            scene.harness.is_focused(scene.middle),
            "the middle has focus"
        );
        let path = scene
            .harness
            .with_window(|window| window.window_state.focus_state.current_path().to_vec());
        assert!(
            !path.contains(&input),
            "the path holds no removed view: {path:?}"
        );
        assert_eq!(scene.events(), ["gained:middle"]);
    }

    #[test]
    fn with_no_focusable_ancestor_hiding_the_focused_view_clears_focus() {
        let mut scene = Hiding::new(false);
        scene.focus_input();

        scene.show_input.set(false);
        scene.harness.rebuild();

        assert!(scene.nothing_focused(), "nothing is focused");
        assert_eq!(scene.events(), ["lost:input"]);
    }

    #[test]
    fn with_no_focusable_ancestor_removing_the_focused_view_clears_focus() {
        let mut scene = Hiding::new(false);
        scene.focus_input();

        scene.present.set(false);
        scene.harness.rebuild();

        assert!(scene.nothing_focused(), "nothing is focused");
        assert_eq!(scene.events(), Vec::<String>::new());
    }

    #[test]
    fn a_hidden_ancestor_moves_focus_above_it() {
        let mut scene = Hiding::new(true);
        scene.focus_input();

        scene.show_middle.set(false);
        scene.harness.rebuild();

        assert!(
            scene.harness.is_focused(scene.outer),
            "the outer view has focus"
        );
        assert_eq!(scene.events(), ["lost:input", "gained:outer"]);
    }

    #[test]
    fn focus_moved_off_a_hidden_view_is_not_keyboard_focus() {
        let mut scene = Hiding::new(true);
        scene.show_middle.set(true);
        scene.harness.rebuild();
        scene.harness.key_down(
            ui_events::keyboard::Key::Named(ui_events::keyboard::NamedKey::Tab),
            ui_events::keyboard::Code::Tab,
            ui_events::keyboard::Modifiers::empty(),
        );
        assert!(
            scene.harness.is_focused(scene.input()),
            "Tab focuses the input"
        );

        scene.show_middle.set(false);
        scene.harness.rebuild();

        assert!(
            scene.harness.is_focused(scene.outer),
            "the outer view has focus"
        );
        let background = scene
            .harness
            .computed_style(scene.outer)
            .get(crate::style::Background);
        assert_ne!(
            background,
            Some(peniko::Brush::Solid(palette::css::RED)),
            "the outer view is not focus-visible"
        );
    }

    #[test]
    fn hiding_a_view_without_focus_leaves_focus_where_it_was() {
        let mut scene = Hiding::new(true);
        scene.middle.request_focus();
        scene.harness.rebuild();
        scene.events();

        scene.show_input.set(false);
        scene.harness.rebuild();

        assert!(
            scene.harness.is_focused(scene.middle),
            "the middle keeps focus"
        );
        assert_eq!(scene.events(), Vec::<String>::new());
    }

    #[test]
    fn a_visible_focused_view_keeps_focus_across_updates() {
        let mut scene = Hiding::new(true);
        scene.focus_input();

        scene.show_middle.set(true);
        scene.harness.rebuild();

        assert!(
            scene.harness.is_focused(scene.input()),
            "the input keeps focus"
        );
        assert_eq!(scene.events(), Vec::<String>::new());
    }

    /// A focus-visible-red keyboard-navigable view, logged as `name`.
    fn navigable(name: &'static str, log: &Log) -> Empty {
        targeted(
            Empty::new().style(|s| {
                s.size(10., 10.)
                    .keyboard_navigable()
                    .focus_visible(|s| s.background(palette::css::RED))
            }),
            name,
            log,
        )
    }

    /// A row of `button`, `other` and the `outer` scope. `outer` holds `outer_button` and the
    /// `inner` scope, which holds `input`. `inner` restores focus; `outer` does while
    /// `restore_outer`. The `show_*` signals hide, the `present_*` signals remove.
    struct Scoped {
        harness: HeadlessHarness,
        button: Rc<Cell<Option<ViewId>>>,
        other: ViewId,
        outer_button: ViewId,
        input: Rc<Cell<Option<ViewId>>>,
        restore_outer: RwSignal<bool>,
        restore_inner: RwSignal<bool>,
        show_outer: RwSignal<bool>,
        show_inner: RwSignal<bool>,
        present_inner: RwSignal<bool>,
        present_button: RwSignal<bool>,
        log: Log,
    }

    impl Scoped {
        fn new() -> Scoped {
            use crate::style::FocusScope;
            let root = TestRoot::new();
            let log = Log::default();
            let restore_outer = RwSignal::new(false);
            let restore_inner = RwSignal::new(true);
            let show_outer = RwSignal::new(true);
            let show_inner = RwSignal::new(true);
            let present_inner = RwSignal::new(true);
            let present_button = RwSignal::new(true);
            let button = Rc::new(Cell::new(None));
            let button_slot = {
                let (log, button) = (log.clone(), button.clone());
                Stack::new().children(move || {
                    if present_button.get() {
                        let view = navigable("button", &log);
                        button.set(Some(view.view_id()));
                        view.into_any()
                    } else {
                        Empty::new().into_any()
                    }
                })
            };
            let other = navigable("other", &log);
            let other_id = other.view_id();
            let input = Rc::new(Cell::new(None));
            let inner_slot = {
                let (log, input) = (log.clone(), input.clone());
                Stack::new().children(move || {
                    if present_inner.get() {
                        let view = navigable("input", &log);
                        input.set(Some(view.view_id()));
                        Stack::new()
                            .children((view,))
                            .style(move |s| {
                                s.size(20., 20.)
                                    .focus_scope(
                                        FocusScope::new().restore_focus(restore_inner.get()),
                                    )
                                    .apply_if(!show_inner.get(), |s| s.hide())
                            })
                            .into_any()
                    } else {
                        Empty::new().into_any()
                    }
                })
            };
            let outer_button = navigable("outer button", &log);
            let outer_button_id = outer_button.view_id();
            let outer = Stack::new()
                .children((outer_button, inner_slot))
                .style(move |s| {
                    s.size(40., 40.)
                        .focus_scope(FocusScope::new().restore_focus(restore_outer.get()))
                        .apply_if(!show_outer.get(), |s| s.hide())
                });
            let view = Stack::new()
                .children((button_slot, other, outer))
                .style(|s| s.flex_row().gap(10.));
            let mut harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
            harness.rebuild();
            Scoped {
                harness,
                button,
                other: other_id,
                outer_button: outer_button_id,
                input,
                restore_outer,
                restore_inner,
                show_outer,
                show_inner,
                present_inner,
                present_button,
                log,
            }
        }

        fn button(&self) -> ViewId {
            self.button.get().expect("the button was built")
        }

        fn input(&self) -> ViewId {
            self.input.get().expect("the input was built")
        }

        #[track_caller]
        fn focus(&mut self, id: ViewId, what: &str) {
            id.request_focus();
            self.harness.rebuild();
            assert!(self.harness.is_focused(id), "{what} is focused");
            self.log.borrow_mut().clear();
        }

        /// The button focused, then the input inside the inner scope.
        fn focus_button_then_input(&mut self) {
            self.focus(self.button(), "the button");
            self.focus(self.input(), "the input");
        }

        fn events(&self) -> Vec<String> {
            std::mem::take(&mut *self.log.borrow_mut())
        }

        fn nothing_focused(&self) -> bool {
            self.harness
                .with_window(|window| window.window_state.focus_state.current_path().is_empty())
        }

        fn focus_visible(&self, id: ViewId) -> bool {
            self.harness
                .computed_style(id)
                .get(crate::style::Background)
                == Some(peniko::Brush::Solid(palette::css::RED))
        }

        fn click(&mut self, id: ViewId) {
            let centre = id.visual_rect().center();
            self.harness.click(centre.x, centre.y);
            self.harness.rebuild();
        }
    }

    #[test]
    fn hiding_a_restore_scope_returns_focus_to_what_had_it_before() {
        let mut scene = Scoped::new();
        scene.focus_button_then_input();

        scene.show_inner.set(false);
        scene.harness.rebuild();

        assert!(
            scene.harness.is_focused(scene.button()),
            "the button has focus back"
        );
        assert_eq!(scene.events(), ["lost:input", "gained:button"]);
    }

    #[test]
    fn removing_a_restore_scope_returns_focus_to_what_had_it_before() {
        let mut scene = Scoped::new();
        scene.focus_button_then_input();

        scene.present_inner.set(false);
        scene.harness.rebuild();

        assert!(
            scene.harness.is_focused(scene.button()),
            "the button has focus back"
        );
        assert_eq!(scene.events(), ["gained:button"]);
    }

    #[test]
    fn focus_restored_after_keyboard_navigation_is_focus_visible_again() {
        use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
        let mut scene = Scoped::new();
        scene
            .harness
            .key_down(Key::Named(NamedKey::Tab), Code::Tab, Modifiers::empty());
        assert!(
            scene.harness.is_focused(scene.button()),
            "Tab focuses the button"
        );
        scene.focus(scene.input(), "the input");
        assert!(
            !scene.focus_visible(scene.button()),
            "the button is not focus-visible while the input has focus"
        );

        scene.show_inner.set(false);
        scene.harness.rebuild();

        assert!(
            scene.harness.is_focused(scene.button()),
            "the button has focus back"
        );
        assert!(
            scene.focus_visible(scene.button()),
            "the button is focus-visible again"
        );
    }

    #[test]
    fn a_click_out_of_the_scope_drops_its_record() {
        let mut scene = Scoped::new();
        scene.focus_button_then_input();
        scene.click(scene.other);
        assert!(
            scene.harness.is_focused(scene.other),
            "the click focuses the other view"
        );

        scene.show_inner.set(false);
        scene.harness.rebuild();

        assert!(
            scene.harness.is_focused(scene.other),
            "focus stays where the click put it"
        );
    }

    #[test]
    fn restore_turned_off_while_the_scope_holds_focus_drops_its_record() {
        let mut scene = Scoped::new();
        scene.focus_button_then_input();
        scene.restore_inner.set(false);
        scene.harness.rebuild();
        scene.restore_inner.set(true);
        scene.harness.rebuild();

        scene.show_inner.set(false);
        scene.harness.rebuild();

        assert!(
            scene.nothing_focused(),
            "the scope has no focusable ancestor, so nothing is focused"
        );
    }

    #[test]
    fn a_recorded_view_that_is_gone_leaves_the_fallback_to_the_nearest_ancestor() {
        let mut scene = Scoped::new();
        scene.focus_button_then_input();
        scene.present_button.set(false);
        scene.harness.rebuild();
        assert!(
            scene.harness.is_focused(scene.input()),
            "the input keeps focus while the button goes"
        );

        scene.show_inner.set(false);
        scene.harness.rebuild();

        assert!(
            scene.nothing_focused(),
            "the scope has no focusable ancestor, so nothing is focused"
        );
    }

    #[test]
    fn closing_nested_scopes_one_at_a_time_restores_each_record() {
        let mut scene = Scoped::new();
        scene.restore_outer.set(true);
        scene.harness.rebuild();
        scene.focus(scene.button(), "the button");
        scene.focus(scene.outer_button, "the outer button");
        scene.focus(scene.input(), "the input");

        scene.show_inner.set(false);
        scene.harness.rebuild();
        assert!(
            scene.harness.is_focused(scene.outer_button),
            "closing the inner scope restores the outer button"
        );

        scene.show_outer.set(false);
        scene.harness.rebuild();
        assert!(
            scene.harness.is_focused(scene.button()),
            "closing the outer scope restores the button"
        );
    }

    #[test]
    fn closing_nested_scopes_together_restores_the_outermost_record() {
        let mut scene = Scoped::new();
        scene.restore_outer.set(true);
        scene.harness.rebuild();
        scene.focus(scene.button(), "the button");
        scene.focus(scene.outer_button, "the outer button");
        scene.focus(scene.input(), "the input");

        scene.show_outer.set(false);
        scene.harness.rebuild();

        assert!(
            scene.harness.is_focused(scene.button()),
            "the outer scope's record wins"
        );
    }

    #[test]
    fn a_scope_left_by_a_click_and_entered_again_restores_to_where_focus_came_from_last() {
        let mut scene = Scoped::new();
        scene.focus_button_then_input();
        scene.click(scene.other);
        assert!(
            scene.harness.is_focused(scene.other),
            "the click focuses other"
        );
        scene.focus(scene.input(), "the input again");
        scene.show_inner.set(false);
        scene.harness.rebuild();
        assert!(
            scene.harness.is_focused(scene.other),
            "focus returns to other, where it entered from last"
        );
    }

    #[test]
    fn a_scope_left_by_shift_tab_and_entered_again_restores_to_where_focus_came_from_last() {
        use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
        let mut scene = Scoped::new();
        scene.focus_button_then_input();
        scene
            .harness
            .key_down(Key::Named(NamedKey::Tab), Code::Tab, Modifiers::SHIFT);
        assert!(
            scene.harness.is_focused(scene.outer_button),
            "Shift+Tab goes to the outer button"
        );
        scene.focus(scene.input(), "the input again");
        scene.show_inner.set(false);
        scene.harness.rebuild();
        assert!(
            scene.harness.is_focused(scene.outer_button),
            "focus returns to the outer button, where it entered from last"
        );
    }

    #[test]
    fn a_scope_left_by_request_focus_and_entered_again_restores_to_where_focus_came_from_last() {
        let mut scene = Scoped::new();
        scene.focus_button_then_input();
        scene.focus(scene.other, "other");
        scene.focus(scene.input(), "the input again");
        scene.show_inner.set(false);
        scene.harness.rebuild();
        assert!(
            scene.harness.is_focused(scene.other),
            "focus returns to other, where it entered from last"
        );
    }

    #[test]
    fn a_scope_entered_again_after_clear_focus_restores_to_nothing() {
        let mut scene = Scoped::new();
        scene.focus_button_then_input();
        scene.input().clear_focus();
        scene.harness.rebuild();
        assert!(scene.nothing_focused(), "clear_focus clears");
        scene.focus(scene.input(), "the input again");
        scene.show_inner.set(false);
        scene.harness.rebuild();
        assert!(
            scene.nothing_focused(),
            "focus entered from nothing, so fv1's rule: nothing focused"
        );
    }

    #[test]
    fn a_restore_into_another_restore_scope_records_on_entry() {
        use crate::style::FocusScope;
        let root = TestRoot::new();
        let log = Log::default();
        let show_a = RwSignal::new(true);
        let show_b = RwSignal::new(true);
        let a = navigable("a", &log);
        let a_id = a.view_id();
        let b = navigable("b", &log);
        let b_id = b.view_id();
        let scope = |child: Empty, show: RwSignal<bool>| {
            Stack::new().children((child,)).style(move |s| {
                s.size(20., 20.)
                    .focus_scope(FocusScope::new().restore_focus(true))
                    .apply_if(!show.get(), |s| s.hide())
            })
        };
        let view = Stack::new()
            .children((scope(a, show_a), scope(b, show_b)))
            .style(|s| s.flex_row().gap(10.));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
        harness.rebuild();
        a_id.request_focus();
        harness.rebuild();
        b_id.request_focus();
        harness.rebuild();
        show_b.set(false);
        harness.rebuild();
        assert!(harness.is_focused(a_id), "hiding B restores a");
        show_b.set(true);
        harness.rebuild();
        show_a.set(false);
        harness.rebuild();
        assert!(
            harness.is_focused(b_id),
            "focus entered A from b by the restore, so hiding A restores b"
        );
    }

    #[test]
    fn focus_within_follows_a_restore() {
        use crate::style::FocusScope;
        let root = TestRoot::new();
        let log = Log::default();
        let show = RwSignal::new(true);
        let button = navigable("button", &log);
        let button_id = button.view_id();
        let holder = Stack::new().children((button,)).style(|s| {
            s.size(20., 20.)
                .focus_within(|s| s.background(palette::css::BLUE))
        });
        let holder_id = holder.view_id();
        let input = navigable("input", &log);
        let input_id = input.view_id();
        let scope = Stack::new().children((input,)).style(move |s| {
            s.size(20., 20.)
                .focus_scope(FocusScope::new().restore_focus(true))
                .apply_if(!show.get(), |s| s.hide())
        });
        let view = Stack::new()
            .children((holder, scope))
            .style(|s| s.flex_row().gap(10.));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
        harness.rebuild();
        button_id.request_focus();
        harness.rebuild();
        input_id.request_focus();
        harness.rebuild();
        let blue = Some(peniko::Brush::Solid(palette::css::BLUE));
        assert_ne!(
            harness
                .computed_style(holder_id)
                .get(crate::style::Background),
            blue,
            "the holder is not focus-within while the input has focus"
        );
        show.set(false);
        harness.rebuild();
        assert!(harness.is_focused(button_id), "the button has focus back");
        assert_eq!(
            harness
                .computed_style(holder_id)
                .get(crate::style::Background),
            blue,
            "the holder is focus-within again"
        );
    }

    /// A button in a box, and a focusable holder around a restore scope holding an input. The
    /// button, then the input, are focused. Returns the harness, the button, the holder, the
    /// input, and the signals: box shown, button shown, button focusable, scope shown.
    #[allow(clippy::type_complexity)]
    fn held_scene() -> (HeadlessHarness, ViewId, ViewId, ViewId, [RwSignal<bool>; 4]) {
        use crate::style::FocusScope;
        let root = TestRoot::new();
        let log = Log::default();
        let [show_box, show_button, button_focusable, show_scope] =
            [(); 4].map(|_| RwSignal::new(true));
        let button = targeted(
            Empty::new().style(move |s| {
                s.size(10., 10.)
                    .apply_if(button_focusable.get(), |s| s.keyboard_navigable())
                    .apply_if(!show_button.get(), |s| s.hide())
            }),
            "button",
            &log,
        );
        let button_id = button.view_id();
        let boxed = Stack::new()
            .children((button,))
            .style(move |s| s.size(20., 20.).apply_if(!show_box.get(), |s| s.hide()));
        let input = navigable("input", &log);
        let input_id = input.view_id();
        let scope = Stack::new().children((input,)).style(move |s| {
            s.size(20., 20.)
                .focus_scope(FocusScope::new().restore_focus(true))
                .apply_if(!show_scope.get(), |s| s.hide())
        });
        let holder = Stack::new()
            .children((scope,))
            .style(|s| s.size(40., 40.).focusable());
        let holder_id = holder.view_id();
        let view = Stack::new()
            .children((boxed, holder))
            .style(|s| s.flex_row().gap(10.));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
        harness.rebuild();
        button_id.request_focus();
        harness.rebuild();
        assert!(harness.is_focused(button_id), "the button is focused");
        input_id.request_focus();
        harness.rebuild();
        assert!(harness.is_focused(input_id), "the input is focused");
        (
            harness,
            button_id,
            holder_id,
            input_id,
            [show_box, show_button, button_focusable, show_scope],
        )
    }

    #[track_caller]
    fn assert_an_unavailable_recorded_view_falls_back(change: usize) {
        let (mut harness, _button, holder, input, signals) = held_scene();
        signals[change].set(false);
        harness.rebuild();
        assert!(harness.is_focused(input), "the input keeps focus");
        signals[3].set(false);
        harness.rebuild();
        assert!(
            harness.is_focused(holder),
            "the recorded button is unavailable, so fv1's rule: the holder has focus"
        );
    }

    #[test]
    fn a_recorded_view_in_a_hidden_box_falls_back_to_the_nearest_ancestor() {
        assert_an_unavailable_recorded_view_falls_back(0);
    }

    #[test]
    fn a_recorded_view_hidden_itself_falls_back_to_the_nearest_ancestor() {
        assert_an_unavailable_recorded_view_falls_back(1);
    }

    #[test]
    fn a_recorded_view_made_unfocusable_falls_back_to_the_nearest_ancestor() {
        assert_an_unavailable_recorded_view_falls_back(2);
    }

    #[test]
    fn a_recorded_view_still_available_is_restored_inside_a_focusable_holder() {
        let (mut harness, button, _holder, _input, signals) = held_scene();
        signals[3].set(false);
        harness.rebuild();
        assert!(harness.is_focused(button), "the button is restored");
    }

    /// A keyboard-navigable 10 by 10 view.
    fn nav() -> Empty {
        Empty::new().style(|s| s.size(10., 10.).keyboard_navigable())
    }

    /// A column of `children` with a 10-unit gap.
    fn column(children: Vec<crate::AnyView>) -> Stack {
        Stack::new()
            .children(children)
            .style(|s| s.flex_col().gap(10.))
    }

    /// `scope` styled a focus scope that contains while `contain`, restores while `restore`, and
    /// is keyboard navigable while `navigable`.
    fn contain_scope(
        scope: Stack,
        contain: RwSignal<bool>,
        restore: bool,
        navigable: bool,
    ) -> Stack {
        use crate::style::FocusScope;
        scope.style(move |s| {
            s.focus_scope(
                FocusScope::new()
                    .contain(contain.get())
                    .restore_focus(restore),
            )
            .apply_if(navigable, |s| s.keyboard_navigable())
        })
    }

    struct Contained {
        harness: HeadlessHarness,
    }

    impl Contained {
        /// `root` must be made before `view` is built.
        fn new(root: TestRoot, view: impl IntoView + 'static) -> Contained {
            let mut harness = HeadlessHarness::new_with_size(root, view, 100., 300.);
            harness.rebuild();
            Contained { harness }
        }

        #[track_caller]
        fn focus(&mut self, id: ViewId) {
            id.request_focus();
            self.harness.rebuild();
            assert!(self.harness.is_focused(id), "the requested view is focused");
        }

        fn key(
            &mut self,
            key: ui_events::keyboard::NamedKey,
            modifiers: ui_events::keyboard::Modifiers,
        ) {
            use ui_events::keyboard::{Code, Key, NamedKey};
            let code = match key {
                NamedKey::Tab => Code::Tab,
                NamedKey::ArrowDown => Code::ArrowDown,
                NamedKey::ArrowUp => Code::ArrowUp,
                _ => unreachable!("only Tab and arrows"),
            };
            self.harness.key_down(Key::Named(key), code, modifiers);
            self.harness.key_up(Key::Named(key), code, modifiers);
            self.harness.rebuild();
        }

        /// Focuses `from`, presses `key` with `modifiers`, and asserts `to` is focused.
        #[track_caller]
        fn moves(
            &mut self,
            from: (&str, ViewId),
            key: ui_events::keyboard::NamedKey,
            modifiers: ui_events::keyboard::Modifiers,
            to: (&str, ViewId),
        ) {
            self.focus(from.1);
            self.key(key, modifiers);
            assert!(
                self.harness.is_focused(to.1),
                "{key:?} {modifiers:?} from {} focuses {}",
                from.0,
                to.0
            );
        }
    }

    /// A above a scope holding B and C, above D. The scope contains while `contain`.
    struct Abcd {
        scene: Contained,
        a: ViewId,
        b: ViewId,
        c: ViewId,
        d: ViewId,
        scope: ViewId,
    }

    impl Abcd {
        fn new(contain: bool, navigable_scope: bool) -> Abcd {
            let root = TestRoot::new();
            let [a, b, c, d] = [nav(), nav(), nav(), nav()];
            let ids = [a.view_id(), b.view_id(), c.view_id(), d.view_id()];
            let scope = contain_scope(
                column(vec![b.into_any(), c.into_any()]),
                RwSignal::new(contain),
                false,
                navigable_scope,
            );
            let scope_id = scope.view_id();
            let view = column(vec![a.into_any(), scope.into_any(), d.into_any()]);
            Abcd {
                scene: Contained::new(root, view),
                a: ids[0],
                b: ids[1],
                c: ids[2],
                d: ids[3],
                scope: scope_id,
            }
        }
    }

    use ui_events::keyboard::{Modifiers as Mods, NamedKey as NK};

    #[test]
    fn tab_inside_a_contain_scope_wraps_within_it() {
        let mut s = Abcd::new(true, false);
        let (b, c) = (("B", s.b), ("C", s.c));
        s.scene.moves(b, NK::Tab, Mods::empty(), c);
        s.scene.moves(c, NK::Tab, Mods::empty(), b);
        s.scene.moves(c, NK::Tab, Mods::SHIFT, b);
        s.scene.moves(b, NK::Tab, Mods::SHIFT, c);
    }

    #[test]
    fn alt_arrows_inside_a_contain_scope_stay_inside_without_wrapping() {
        let mut s = Abcd::new(true, false);
        let (b, c) = (("B", s.b), ("C", s.c));
        s.scene.moves(b, NK::ArrowDown, Mods::ALT, c);
        s.scene.moves(c, NK::ArrowDown, Mods::ALT, c);
        s.scene.moves(b, NK::ArrowUp, Mods::ALT, b);
    }

    #[test]
    fn a_keyboard_navigable_scope_view_is_one_of_its_candidates() {
        let mut s = Abcd::new(true, true);
        let (scope, b, c) = (("the scope", s.scope), ("B", s.b), ("C", s.c));
        s.scene.moves(scope, NK::Tab, Mods::empty(), b);
        s.scene.moves(c, NK::Tab, Mods::empty(), scope);
    }

    #[test]
    fn explicit_order_inside_a_contain_scope_is_followed_and_wraps() {
        let root = TestRoot::new();
        let [a, b, c, f, d] = [nav(), nav(), nav(), nav(), nav()];
        let [b_id, c_id, f_id] = [b.view_id(), c.view_id(), f.view_id()];
        let scope = contain_scope(
            column(vec![b.into_any(), c.into_any(), f.into_any()]),
            RwSignal::new(true),
            false,
            false,
        );
        let mut scene = Contained::new(
            root,
            column(vec![a.into_any(), scope.into_any(), d.into_any()]),
        );
        for (id, order) in [(b_id, 1), (f_id, 2), (c_id, 3)] {
            let element = id.element_id();
            let mut meta = id
                .focus_nav_meta_for_element(element)
                .expect("the view has focus metadata");
            meta.order = Some(order);
            assert!(
                id.set_focus_nav_meta_for_element(element, meta),
                "the order is set"
            );
        }
        scene.moves(("B", b_id), NK::Tab, Mods::empty(), ("F", f_id));
        scene.moves(("F", f_id), NK::Tab, Mods::empty(), ("C", c_id));
        scene.moves(("C", c_id), NK::Tab, Mods::empty(), ("B", b_id));
    }

    #[test]
    fn tab_from_a_focusable_view_inside_moves_to_the_next_navigable_one_inside() {
        for (modifiers, to) in [(Mods::empty(), "C"), (Mods::SHIFT, "B")] {
            let root = TestRoot::new();
            let [a, b, c, d] = [nav(), nav(), nav(), nav()];
            let e = focusable();
            let [b_id, c_id, e_id] = [b.view_id(), c.view_id(), e.view_id()];
            let scope = contain_scope(
                column(vec![b.into_any(), e.into_any(), c.into_any()]),
                RwSignal::new(true),
                false,
                false,
            );
            let mut scene = Contained::new(
                root,
                column(vec![a.into_any(), scope.into_any(), d.into_any()]),
            );
            let to_id = if to == "C" { c_id } else { b_id };
            scene.moves(("E", e_id), NK::Tab, modifiers, (to, to_id));
        }
    }

    #[test]
    fn tab_in_a_contain_scope_with_nothing_navigable_leaves_focus_where_it_is() {
        let root = TestRoot::new();
        let [a, d] = [nav(), nav()];
        let scope = contain_scope(
            column(vec![Empty::new().style(|s| s.size(10., 10.)).into_any()]),
            RwSignal::new(true),
            false,
            false,
        )
        .style(|s| s.focusable());
        let scope_id = scope.view_id();
        let mut scene = Contained::new(
            root,
            column(vec![a.into_any(), scope.into_any(), d.into_any()]),
        );
        let scope = ("the scope", scope_id);
        scene.moves(scope, NK::Tab, Mods::empty(), scope);
        scene.moves(scope, NK::Tab, Mods::SHIFT, scope);
    }

    #[test]
    fn the_innermost_contain_scope_holding_focus_applies() {
        let root = TestRoot::new();
        let [a, b, c, f, d] = [nav(), nav(), nav(), nav(), nav()];
        let [c_id, f_id] = [c.view_id(), f.view_id()];
        let contain = RwSignal::new(true);
        let inner = contain_scope(
            column(vec![c.into_any(), f.into_any()]),
            contain,
            false,
            false,
        );
        let outer = contain_scope(
            column(vec![b.into_any(), inner.into_any()]),
            contain,
            false,
            false,
        );
        let mut scene = Contained::new(
            root,
            column(vec![a.into_any(), outer.into_any(), d.into_any()]),
        );
        scene.moves(("F", f_id), NK::Tab, Mods::empty(), ("C", c_id));
        scene.moves(("C", c_id), NK::Tab, Mods::SHIFT, ("F", f_id));
    }

    #[test]
    fn tab_and_clicks_reach_into_and_out_of_a_contain_scope() {
        let mut s = Abcd::new(true, false);
        let (a, b, d) = (("A", s.a), ("B", s.b), ("D", s.d));
        s.scene.moves(a, NK::Tab, Mods::empty(), b);
        let centre = s.d.visual_rect().center();
        s.scene.harness.click(centre.x, centre.y);
        s.scene.harness.rebuild();
        assert!(
            s.scene.harness.is_focused(d.1),
            "a click on D moves focus out to D"
        );
    }

    #[test]
    fn a_scope_without_contain_leaves_navigation_as_before() {
        let mut s = Abcd::new(false, false);
        let (a, b, c, d) = (("A", s.a), ("B", s.b), ("C", s.c), ("D", s.d));
        s.scene.moves(b, NK::Tab, Mods::empty(), c);
        s.scene.moves(c, NK::Tab, Mods::empty(), d);
        s.scene.moves(b, NK::Tab, Mods::SHIFT, a);
        s.scene.moves(b, NK::ArrowDown, Mods::ALT, c);
        s.scene.moves(c, NK::ArrowDown, Mods::ALT, d);
    }

    #[test]
    fn restore_and_contain_together_still_restore() {
        let root = TestRoot::new();
        let show = RwSignal::new(true);
        let [x, b, c] = [nav(), nav(), nav()];
        let [x_id, b_id] = [x.view_id(), b.view_id()];
        let scope = contain_scope(
            column(vec![b.into_any(), c.into_any()]),
            RwSignal::new(true),
            true,
            false,
        )
        .style(move |s| s.apply_if(!show.get(), |s| s.hide()));
        let mut scene = Contained::new(root, column(vec![x.into_any(), scope.into_any()]));
        scene.focus(x_id);
        scene.focus(b_id);
        scene.key(NK::Tab, Mods::empty());
        show.set(false);
        scene.harness.rebuild();
        assert!(scene.harness.is_focused(x_id), "focus returns to X");
    }

    #[test]
    fn contain_turned_off_by_style_releases_tab() {
        let root = TestRoot::new();
        let [a, b, c, d] = [nav(), nav(), nav(), nav()];
        let [c_id, d_id] = [c.view_id(), d.view_id()];
        let contain = RwSignal::new(true);
        let scope = contain_scope(
            column(vec![b.into_any(), c.into_any()]),
            contain,
            false,
            false,
        );
        let mut scene = Contained::new(
            root,
            column(vec![a.into_any(), scope.into_any(), d.into_any()]),
        );
        contain.set(false);
        scene.harness.rebuild();
        scene.moves(("C", c_id), NK::Tab, Mods::empty(), ("D", d_id));
    }
}

#[cfg(test)]
mod close_tests {
    use crate::window::Window;
    use std::any::Any;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use floem_reactive::{Effect, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate};
    use peniko::kurbo::Size;

    use super::WindowHandle;
    use crate::animate::{AnimStateCommand, Linear};
    use crate::context::UpdateCx;
    use crate::event::listener;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::message::{
        CENTRAL_DEFERRED_UPDATE_MESSAGES, CENTRAL_UPDATE_MESSAGES, DEFERRED_UPDATE_MESSAGES,
        UPDATE_MESSAGES,
    };
    use crate::platform::Duration;
    use crate::view::{AnyView, ParentView, VIEW_STORAGE, View, ViewId};
    use crate::views::{Decorators, Empty, Stack};
    use crate::{HasViewId, IntoView};
    use winit::window::WindowId;

    /// A window around the view `build` makes, built with the window's root current.
    fn open<V: IntoView>(build: impl FnOnce() -> V) -> WindowHandle {
        let root = TestRoot::new();
        let view = build();
        WindowHandle::new_headless(root.id(), view, Size::new(200.0, 200.0), 1.0)
    }

    /// Closes `handle` as the app closes a window.
    fn close(mut handle: WindowHandle) {
        handle.destroy();
    }

    fn settle(handle: &mut WindowHandle) {
        for _ in 0..2 {
            handle.process_scheduled_updates();
            handle.process_update_no_paint();
        }
    }

    /// Views, layout nodes and box trees in view storage.
    fn storage_counts() -> (usize, usize, usize) {
        VIEW_STORAGE.with_borrow(|s| {
            (
                s.view_ids.len(),
                s.taffy.borrow().total_node_count(),
                s.box_tree.len(),
            )
        })
    }

    /// Messages and requests queued for any of `ids`, routed or not.
    fn queued_for(ids: &[ViewId]) -> usize {
        let central = CENTRAL_UPDATE_MESSAGES
            .with_borrow(|m| m.iter().filter(|(id, _)| ids.contains(id)).count());
        let routed = UPDATE_MESSAGES.with_borrow(|m| {
            ids.iter()
                .filter_map(|id| m.get(id))
                .map(Vec::len)
                .sum::<usize>()
        });
        let central_deferred = CENTRAL_DEFERRED_UPDATE_MESSAGES
            .with_borrow(|m| m.iter().filter(|(id, _)| ids.contains(id)).count());
        let deferred = DEFERRED_UPDATE_MESSAGES.with_borrow(|m| {
            ids.iter()
                .filter_map(|id| m.get(id))
                .map(Vec::len)
                .sum::<usize>()
        });
        central + routed + central_deferred + deferred
    }

    #[test]
    fn closing_a_window_leaves_view_storage_as_before_it_was_built() {
        let before = storage_counts();
        for cycle in 0..3 {
            let mut handle = open(|| {
                let inner = Stack::new().children((Empty::new(), Empty::new()));
                Stack::new().children((inner, Empty::new()))
            });
            settle(&mut handle);
            let ids = subtree(handle.id);
            assert_eq!(
                ids.len(),
                6,
                "cycle {cycle}: the window root and its five views"
            );
            close(handle);

            for id in &ids {
                assert!(!id.is_valid(), "cycle {cycle}: {id:?} is still in storage");
            }
            assert_eq!(
                storage_counts(),
                before,
                "cycle {cycle}: (views, layout nodes, box trees) after close"
            );
        }
    }

    /// `id` and every view under it.
    fn subtree(id: ViewId) -> Vec<ViewId> {
        let mut ids = vec![id];
        for child in id.children() {
            ids.extend(subtree(child));
        }
        ids
    }

    #[test]
    fn a_nested_views_cleanup_runs_once_after_its_childrens_and_reads_the_window() {
        let order = Rc::new(RefCell::new(Vec::new()));
        let window_size = Rc::new(Cell::new(None::<RwSignal<Size>>));
        let read = Rc::new(Cell::new(None));
        let (o_child, o_parent, size, r) = (
            order.clone(),
            order.clone(),
            window_size.clone(),
            read.clone(),
        );
        let handle = open(move || {
            let child = Empty::new().on_cleanup(move || o_child.borrow_mut().push("child"));
            Stack::new()
                .children((child, Empty::new()))
                .on_cleanup(move || {
                    o_parent.borrow_mut().push("parent");
                    r.set(size.get().map(|s| s.get_untracked()));
                })
        });
        window_size.set(Some(handle.size));
        close(handle);

        assert_eq!(
            *order.borrow(),
            ["child", "parent"],
            "each runs once, child first"
        );
        assert_eq!(
            read.get(),
            Some(Size::new(200.0, 200.0)),
            "the parent's cleanup read the window's size signal"
        );
    }

    #[test]
    fn a_cleanup_write_reruns_effects_outside_the_window_and_not_the_windows() {
        let x = RwSignal::new(0);
        let (inside, outside) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let handle = open(move || Empty::new().on_cleanup(move || x.set(1)));
        let i = inside.clone();
        handle.scope.enter(|| {
            Effect::new(move |_| {
                x.track();
                i.set(i.get() + 1);
            })
        });
        let o = outside.clone();
        Effect::new(move |_| {
            x.track();
            o.set(o.get() + 1);
        });
        close(handle);

        assert_eq!(inside.get(), 1, "the window's effect does not rerun");
        assert_eq!(outside.get(), 2, "the effect outside the window reruns");
    }

    #[test]
    fn an_app_effect_that_a_closed_listener_triggers_disposes_state_after_cleanups_read_it() {
        let app = Scope::new();
        let state = app.create_rw_signal(5u32);
        let closed = RwSignal::new(false);
        Effect::new(move |_| {
            if closed.get() {
                app.dispose();
            }
        });
        let read = Rc::new(Cell::new(None));
        let r = read.clone();
        let handle = open(move || {
            Empty::new()
                .on_event_cont(listener::WindowClosed, move |_, _| closed.set(true))
                .on_cleanup(move || r.set(Some(state.get_untracked())))
        });
        close(handle);

        assert_eq!(
            read.get(),
            Some(5),
            "the cleanup listener ran and read the state"
        );
        assert_eq!(
            state.try_get_untracked(),
            None,
            "the app effect disposed the state once the close returned"
        );
    }

    /// Records the `u32` states it is sent.
    struct Recorder {
        id: ViewId,
        got: Rc<RefCell<Vec<u32>>>,
    }

    impl View for Recorder {
        fn id(&self) -> ViewId {
            self.id
        }

        fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn Any>) {
            if let Ok(v) = state.downcast::<u32>() {
                self.got.borrow_mut().push(*v);
            }
        }
    }

    #[test]
    fn closing_one_window_drops_what_is_queued_for_it_and_keeps_the_others() {
        let got = Rc::new(RefCell::new(Vec::new()));
        let g = got.clone();
        let mut a = open(move || Recorder {
            id: ViewId::new(),
            got: g,
        });
        settle(&mut a);
        let a_view = a.id.children()[0];

        let b_window = Rc::new(Cell::new(None::<WindowId>));
        let closing = RwSignal::new(false);
        let w = b_window.clone();
        crate::window::current::outside_windows(|| {
            Effect::new(move |_| {
                if closing.get() {
                    Window::current().set_title("from an effect");
                    if let Some(w) = w.get() {
                        Window::from(w).set_visible(true);
                    }
                    a_view.update_state(7u32);
                    a_view.update_state_deferred(8u32);
                }
            })
        });
        let mut b = open(move || Empty::new().on_cleanup(move || closing.set(true)));
        settle(&mut b);
        b_window.set(Some(b.window_id));
        let b_ids = vec![b.id, b.id.children()[0]];

        b_ids[1].update_state_deferred(5u32);
        settle(&mut a);
        assert_eq!(
            DEFERRED_UPDATE_MESSAGES.with_borrow(|m| m.get(&b.id).map_or(0, Vec::len)),
            1,
            "the open window's update routed the closing window's deferred message"
        );
        a_view.update_state(3u32);
        crate::window::current::set_current_root(a.id);
        Window::current().set_title("a");
        b_ids[1].update_state(4u32);
        crate::window::current::set_current_root(b.id);
        Window::current().set_title("b");
        Window::from(b.window_id).set_visible(false);
        let b_window = b.window_id;
        close(b);

        assert_eq!(
            queued_for(&b_ids),
            0,
            "nothing queued for the closed window's views is left"
        );
        Window::from(b_window).set_visible(true);
        assert_eq!(queued_for(&b_ids), 0, "nor is what it is told once closed");
        settle(&mut a);
        let mut got = got.borrow().clone();
        got.sort();
        assert_eq!(
            got,
            [3, 7, 8],
            "the open window's view got the message sent before the close and the two the close's effect sent"
        );
        assert_eq!(a.title, "a", "the open window's request was carried out");
    }

    /// Width 100 to 0 over 100 ms when its view is replaced.
    fn leaving() -> AnyView {
        Empty::new()
            .style(|s| s.size(100.0, 20.0))
            .animation(|a| {
                a.run_on_remove(true)
                    .initial_state(AnimStateCommand::Stop)
                    .duration(Duration::from_millis(100))
                    .keyframe(0, |f| f.style(|s| s.width(0.0)).ease(Linear))
                    .keyframe(100, |f| f.style(|s| s.width(100.0)).ease(Linear))
            })
            .into_any()
    }

    #[test]
    fn a_view_waiting_to_replace_another_goes_with_the_window_and_its_cleanup_reads_it() {
        let value = RwSignal::new(0);
        let waiting = Rc::new(Cell::new(None));
        let window_size = Rc::new(Cell::new(None::<RwSignal<Size>>));
        let read = Rc::new(Cell::new(None));
        let (w, size, r) = (waiting.clone(), window_size.clone(), read.clone());
        let mut handle = open(move || {
            Stack::new()
                .children_from(
                    move || value.get(),
                    move |v| {
                        if v == 0 {
                            return vec![leaving()];
                        }
                        let (size, r) = (size.clone(), r.clone());
                        let view = Empty::new()
                            .on_cleanup(move || r.set(size.get().map(|s| s.get_untracked())));
                        w.set(Some(view.view_id()));
                        vec![view.into_any()]
                    },
                )
                .style(|s| s.size(200.0, 200.0))
        });
        window_size.set(Some(handle.size));
        settle(&mut handle);
        value.set(1);
        settle(&mut handle);
        let waiting = waiting.get().expect("1 was built");
        assert!(
            waiting.is_valid() && waiting.parent().is_none(),
            "1 waits for 0's remove animation"
        );
        close(handle);

        assert!(!waiting.is_valid(), "the waiting view goes with the window");
        assert_eq!(
            read.get(),
            Some(Size::new(200.0, 200.0)),
            "its cleanup read the window's size signal"
        );
    }

    #[test]
    fn dropping_a_harness_runs_cleanups_that_read_the_window() {
        let root = TestRoot::new();
        let window_size = Rc::new(Cell::new(None::<RwSignal<Size>>));
        let read = Rc::new(Cell::new(None));
        let (size, r) = (window_size.clone(), read.clone());
        let written = RwSignal::new(0);
        let view = Empty::new().on_cleanup(move || {
            r.set(size.get().map(|s| s.get_untracked()));
            written.set(1);
        });
        let harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
        window_size.set(Some(harness.with_window(|window| window.size)));
        let runs = Rc::new(Cell::new(0));
        let n = runs.clone();
        harness.with_window(|window| window.scope).enter(|| {
            Effect::new(move |_| {
                written.track();
                n.set(n.get() + 1);
            })
        });
        drop(harness);

        assert_eq!(
            read.get(),
            Some(Size::new(200.0, 200.0)),
            "the cleanup read the window's size signal"
        );
        assert_eq!(
            runs.get(),
            1,
            "the window's effect does not rerun for the cleanup's write"
        );
    }
}

#[cfg(test)]
mod menu_tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};
    use peniko::kurbo::Size;

    use super::WindowHandle;
    use crate::headless::TestRoot;
    use crate::platform::menu_types::MenuId;
    use crate::views::Empty;

    /// The pairs an effect reading `a` and `b` saw, in order.
    fn seen(a: RwSignal<u32>, b: RwSignal<u32>) -> Rc<RefCell<Vec<(u32, u32)>>> {
        let log = Rc::new(RefCell::new(Vec::new()));
        let l = log.clone();
        Effect::new(move |_| l.borrow_mut().push((a.get(), b.get())));
        log
    }

    fn write_both(a: RwSignal<u32>, b: RwSignal<u32>) -> Box<dyn Fn()> {
        Box::new(move || {
            a.set(1);
            b.set(1);
        })
    }

    #[test]
    fn a_context_menu_actions_writes_rerun_an_effect_once_with_both() {
        let root = TestRoot::new();
        let mut handle =
            WindowHandle::new_headless(root.id(), Empty::new(), Size::new(200.0, 200.0), 1.0);
        let (a, b) = (RwSignal::new(0), RwSignal::new(0));
        let log = seen(a, b);
        let id = MenuId::new(String::from("context"));
        handle
            .window_state
            .context_menu
            .insert(id.clone(), write_both(a, b));
        handle.menu_action(&id);
        assert_eq!(*log.borrow(), [(0, 0), (1, 1)]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_window_menu_actions_writes_rerun_an_effect_once_with_both() {
        let root = TestRoot::new();
        let mut handle =
            WindowHandle::new_headless(root.id(), Empty::new(), Size::new(200.0, 200.0), 1.0);
        let (a, b) = (RwSignal::new(0), RwSignal::new(0));
        let log = seen(a, b);
        let id = MenuId::new(String::from("window"));
        handle
            .window_menu_actions
            .insert(id.clone(), write_both(a, b));
        handle.menu_action(&id);
        assert_eq!(*log.borrow(), [(0, 0), (1, 1)]);
    }

    #[test]
    fn a_view_hears_files_come_and_go_with_their_place() {
        use crate::event::{FileDragDropEvent, FileDragEvent, listener};
        use crate::headless::HeadlessHarness;
        use crate::views::Decorators;
        use peniko::kurbo::Point;

        let root = TestRoot::new();
        let heard = Rc::new(RefCell::new(Vec::new()));
        let (files, enter, leave) = (heard.clone(), heard.clone(), heard.clone());
        let view = Empty::new()
            .style(|s| s.absolute().inset(20.0).size(50.0, 50.0))
            .on_event_cont(listener::AnyFileDrag, move |_, event| {
                let kind = match event {
                    FileDragEvent::Enter(_) => "enter",
                    FileDragEvent::Move(_) => return,
                    FileDragEvent::Leave(_) => "leave",
                    FileDragEvent::Drop(_) => "drop",
                };
                files.borrow_mut().push((kind, event.logical_point()));
            })
            .on_event_cont(listener::PointerEnter, move |_, _| {
                enter.borrow_mut().push(("pointer enter", Point::ZERO))
            })
            .on_event_cont(listener::PointerLeave, move |_, _| {
                leave.borrow_mut().push(("pointer leave", Point::ZERO))
            });
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
        harness.rebuild();
        harness.pointer_move(60.0, 60.0);
        assert_eq!(heard.take(), [("pointer enter", Point::ZERO)]);
        let paths = || vec![std::path::PathBuf::from("/a.txt")];
        let at = Point::new;

        harness.with_window(|window| window.file_drag_start(paths(), at(30.0, 40.0)));
        let came = [("pointer leave", Point::ZERO), ("enter", at(10.0, 20.0))];
        assert_eq!(heard.take(), came, "over a view that was hovered");
        harness.with_window(|window| window.file_drag_move(at(100.0, 45.0)));
        assert_eq!(heard.take(), [("leave", at(80.0, 25.0))], "off the view");
        harness.with_window(|window| window.file_drag_move(at(35.0, 45.0)));
        assert_eq!(heard.take(), [("enter", at(15.0, 25.0))], "back on it");
        harness.with_window(|window| window.file_drag_end());
        assert_eq!(
            heard.take(),
            [("leave", at(15.0, 25.0))],
            "out of the window"
        );

        for turn in ["first", "second"] {
            harness.with_window(|window| {
                window.file_drag_start(paths(), at(30.0, 40.0));
                window.file_drag_dropped(FileDragEvent::Drop(FileDragDropEvent {
                    paths: paths().into(),
                    position: at(30.0, 40.0),
                }));
            });
            let mut heard = heard.take();
            heard.retain(|(kind, _)| !kind.starts_with("pointer"));
            let place = at(10.0, 20.0);
            assert_eq!(heard, [("enter", place), ("drop", place)], "{turn} drop");
        }
    }

    #[test]
    fn files_leave_and_enter_the_views_that_go_and_come_under_them_as_the_pointer_does() {
        use std::{cell::RefCell, rc::Rc};

        use crate::event::{FileDragEvent, listener};
        use crate::headless::{HeadlessHarness, TestRoot};
        use crate::view::ParentView;
        use crate::views::{Decorators, Empty, Stack};
        use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
        use peniko::kurbo::Point;

        type Way = fn(crate::style::Style) -> crate::style::Style;
        let ways: [Way; 2] = [|s| s.inset_left(100.0), |s| s.hide()];
        let told = |way: Way, files: bool| {
            let root = TestRoot::new();
            let heard = Rc::new(RefCell::new(Vec::new()));
            let gone = RwSignal::new(false);
            let hears = |name: &'static str| {
                let (by_files, enter, leave) = (heard.clone(), heard.clone(), heard.clone());
                Empty::new()
                    .style(|s| s.absolute().size(50.0, 50.0))
                    .on_event_cont(listener::AnyFileDrag, move |_, event| match event {
                        FileDragEvent::Enter(_) => by_files.borrow_mut().push((name, "enter")),
                        FileDragEvent::Leave(_) => by_files.borrow_mut().push((name, "leave")),
                        _ => {}
                    })
                    .on_event_cont(listener::PointerEnter, move |_, _| {
                        enter.borrow_mut().push((name, "enter"))
                    })
                    .on_event_cont(listener::PointerLeave, move |_, _| {
                        leave.borrow_mut().push((name, "leave"))
                    })
            };
            let over = hears("over").style(move |s| if gone.get() { way(s) } else { s });
            let view = Stack::new().children((hears("under"), over));
            let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
            harness.rebuild();
            if files {
                // The system may leave the pointer where it was.
                harness.pointer_move(150.0, 150.0);
                let paths = vec!["/a.txt".into()];
                harness.with_window(|window| window.file_drag_start(paths, Point::new(10.0, 10.0)));
            } else {
                harness.pointer_move(10.0, 10.0);
            }
            assert_eq!(heard.take(), [("over", "enter")]);
            gone.set(true);
            harness.rebuild();
            heard.take()
        };
        for way in ways {
            let by_pointer = told(way, false);
            assert_eq!(by_pointer.len(), 2, "{by_pointer:?}");
            assert_eq!(told(way, true), by_pointer);
        }
    }

    #[test]
    fn a_file_drag_ends_hover_leave_handlers_writes_rerun_an_effect_once_with_both() {
        use crate::event::listener;
        use crate::headless::HeadlessHarness;
        use crate::views::Decorators;

        let root = TestRoot::new();
        let (a, b) = (RwSignal::new(0), RwSignal::new(0));
        let view = Empty::new().style(|s| s.size(100.0, 100.0)).on_event_stop(
            listener::PointerLeave,
            move |_, _| {
                a.set(1);
                b.set(1);
            },
        );
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
        harness.rebuild();
        harness.pointer_move(50.0, 50.0);
        let log = seen(a, b);
        harness.with_window(|window| window.file_drag_end());
        assert_eq!(*log.borrow(), [(0, 0), (1, 1)]);
    }
}

#[cfg(test)]
mod window_scale_tests {
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::layout::responsive::ScreenSizeBp;
    use crate::views::Empty;
    use crate::window::Window;

    #[test]
    fn a_window_scale_change_picks_the_breakpoint_from_the_layout_width() {
        let root = TestRoot::new();
        let mut harness = HeadlessHarness::new_with_size(root, Empty::new(), 800.0, 100.0);
        harness.rebuild();
        let bp = |harness: &HeadlessHarness| harness.with_window(|w| w.window_state.screen_size_bp);
        assert_eq!(bp(&harness), ScreenSizeBp::Md, "800 wide at window scale 1");
        Window::current().set_scale(1.2);
        harness.rebuild();
        assert_eq!(
            bp(&harness),
            ScreenSizeBp::Sm,
            "800 / 1.2 = 667 at window scale 1.2"
        );
    }
}

#[cfg(test)]
mod closed_window_tests {
    use crate::window::Window;
    use std::{cell::Cell, rc::Rc};

    use crate::{
        HasViewId, Timer,
        headless::{HeadlessHarness, TestRoot},
        message::{CENTRAL_UPDATE_MESSAGES, UPDATE_MESSAGES},
        platform::Duration,
        view::ViewId,
        views::{Decorators, Empty},
    };

    use crate::window::current::current_root;

    /// Runs in A's timer with A's clicked view.
    type Run = Rc<dyn Fn(ViewId)>;

    /// Window A, whose click starts a 10 ms timer running `in_timer` and closes A. The timer
    /// fires once A is closed. Returns A and its root.
    fn closed_window(in_timer: Run) -> (HeadlessHarness, ViewId) {
        let root = TestRoot::new();
        let clicked = Empty::new().style(|s| s.size(100., 100.));
        let clicked_id = clicked.view_id();
        let clicked = clicked.on_click(move |_| {
            let in_timer = in_timer.clone();
            Timer::after(Duration::from_millis(10), move || in_timer(clicked_id));
            clicked_id.window().close();
        });
        let mut a = HeadlessHarness::new_with_size(root, clicked, 100., 100.);
        let root_a = a.root_id();
        a.click(50., 50.);
        a.settle().unwrap();
        assert!(a.is_window_closed(), "A closed from its own handler");
        a.advance_clock(Duration::from_millis(20));
        a.settle().unwrap();
        (a, root_a)
    }

    #[test]
    fn a_timer_after_its_window_closed_runs_with_no_closed_root_current() {
        let seen = Rc::new(Cell::new(None));
        let in_timer: Run = {
            let seen = seen.clone();
            Rc::new(move |_| seen.set(Some(current_root())))
        };
        let (_a, root_a) = closed_window(in_timer);

        assert_eq!(
            seen.get().expect("the timer ran"),
            None,
            "no view is current, and the closed window's root ({root_a:?}) is not"
        );
        assert_eq!(current_root(), None, "nothing is current after the close");
    }

    #[test]
    fn a_view_built_after_its_window_closed_is_of_no_window() {
        let built = Rc::new(Cell::new(None));
        let in_timer: Run = {
            let built = built.clone();
            Rc::new(move |_| {
                let view = Empty::new();
                built.set(Some(view.view_id()));
                assert_eq!(Window::current().add_overlay(|| view), None);
            })
        };
        closed_window(in_timer);
        let built = built.get().expect("the timer built a view");
        assert!(!built.is_valid());
        assert_eq!(built.window().id(), None);
    }

    #[test]
    fn messages_sent_after_a_window_closed_are_dropped() {
        let in_timer: Run = Rc::new(move |clicked| {
            clicked.request_paint();
            Window::current().toggle_maximized();
        });
        let (_a, root_a) = closed_window(in_timer);
        let mut b = HeadlessHarness::new_with_size(TestRoot::new(), Empty::new(), 10., 10.);
        b.settle().unwrap();

        assert!(
            UPDATE_MESSAGES.with_borrow(|msgs| !msgs.contains_key(&root_a)),
            "nothing stays queued for A's root"
        );
        assert!(
            CENTRAL_UPDATE_MESSAGES.with_borrow(|msgs| msgs.iter().all(|(id, _)| id.is_valid())),
            "nothing stays queued for A's views"
        );
    }

    #[test]
    fn a_closed_windows_timer_firing_while_another_is_open_runs_in_no_window() {
        let seen = Rc::new(Cell::new(None));
        let in_timer: Run = {
            let seen = seen.clone();
            Rc::new(move |_| seen.set(Some(current_root())))
        };
        let _other = HeadlessHarness::new_with_size(TestRoot::new(), Empty::new(), 10., 10.);
        let (_a, _) = closed_window(in_timer);

        assert_eq!(seen.get(), Some(None));
    }

    #[test]
    fn a_timer_made_in_an_open_window_runs_with_its_root_current() {
        let seen = Rc::new(Cell::new(None));
        let root = TestRoot::new();
        let view = {
            let seen = seen.clone();
            Empty::new()
                .style(|s| s.size(100., 100.))
                .on_click(move |_| {
                    let seen = seen.clone();
                    Timer::after(Duration::from_millis(10), move || {
                        seen.set(Some(current_root()))
                    });
                })
        };
        let mut harness = HeadlessHarness::new_with_size(root, view, 100., 100.);
        let other = HeadlessHarness::new_with_size(TestRoot::new(), Empty::new(), 10., 10.);
        harness.click(50., 50.);
        harness.advance_clock(Duration::from_millis(20));
        harness.settle().unwrap();

        assert_eq!(seen.get(), Some(Some(harness.root_id())));
        drop(other);
    }
}

#[cfg(all(test, not(feature = "skia")))]
mod later_window_surface_tests {
    use std::sync::Arc;

    use winit::window::Window;

    use super::later_window_surface;
    use crate::window::mock::MockWindow;

    #[test]
    fn a_surface_that_cannot_be_made_paints_on_the_cpu() {
        // No backends, so the surface fails on every OS without reading the window's handle.
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::empty(),
            ..Default::default()
        });
        let window: Arc<dyn Window> = Arc::new(MockWindow::new());
        let created = instance.create_surface(window);
        assert!(created.is_err(), "the surface cannot be made");

        assert!(later_window_surface(created).is_none());
    }

    #[test]
    fn a_surface_that_is_made_is_used() {
        assert_eq!(later_window_surface::<_, String>(Ok(7)), Some(7));
    }
}

#[cfg(test)]
mod burst_tests {
    //! Events that come with no update between them.

    use std::cell::RefCell;
    use std::rc::Rc;

    use floem_reactive::{RwSignal, SignalGet, SignalTrack, SignalUpdate, SignalWith};
    use ui_events::keyboard::{Code, Key, KeyState, Modifiers, NamedKey};

    use crate::event::{Event, RouteKind, listener};
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::view::{AnyView, ParentView};
    #[cfg(feature = "editor")]
    use crate::views::TextEditor;
    #[cfg(feature = "editor")]
    use crate::views::editor::Editor;
    #[cfg(feature = "editor")]
    use crate::views::editor::command::Command;
    #[cfg(feature = "editor")]
    use crate::views::editor::core::command::MoveCommand;
    #[cfg(feature = "editor")]
    use crate::views::editor::text::WrapMethod;
    use crate::views::{Decorators, Empty, Scroll, Stack};
    use crate::{HasViewId, IntoView, custom_event};

    #[derive(Clone, Debug)]
    struct Told;
    custom_event!(Told);

    const SIDE: f64 = 50.0;

    fn letter(harness: &mut HeadlessHarness, letter: &str) {
        harness.key_down(
            Key::Character(letter.into()),
            Code::Unidentified,
            Modifiers::empty(),
        );
    }

    fn tile() -> Empty {
        Empty::new().style(|s| s.size(SIDE, SIDE).keyboard_navigable())
    }

    /// A tile that writes down each key, press, move and release it hears.
    fn listening(name: &'static str, log: &Log) -> Empty {
        let writes = |what: &'static str| {
            let log = log.clone();
            move || log.borrow_mut().push(format!("{name}: {what}"))
        };
        let (press, release, moves) = (writes("press"), writes("release"), writes("move"));
        let keys = log.clone();
        tile()
            .on_event_stop(listener::PointerDown, move |_, _| press())
            .on_event_stop(listener::PointerUp, move |_, _| release())
            .on_event_stop(listener::PointerMove, move |_, _| moves())
            .on_event_stop(listener::KeyDown, move |_, key| {
                if let Key::Character(letter) = &key.key {
                    keys.borrow_mut().push(format!("{name}: {letter}"))
                }
            })
    }

    fn burst(view: impl IntoView, root: TestRoot) -> HeadlessHarness {
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
        harness.rebuild();
        harness
    }

    type Log = Rc<RefCell<Vec<String>>>;

    fn read(log: &Log) -> Vec<String> {
        log.borrow_mut().drain(..).collect()
    }

    #[test]
    fn an_app_hears_of_one_event_before_the_next() {
        let root = TestRoot::new();
        let log = Log::default();
        let told = log.clone();
        let view = tile();
        let id = view.view_id();
        let writes = |what: &'static str| {
            let log = log.clone();
            move || {
                log.borrow_mut().push(what.into());
                id.route_event(Event::new_custom(Told), RouteKind::target(id.element_id()));
            }
        };
        let (key, commit) = (writes("key"), writes("commit"));
        let (press, moves, wheel) = (writes("press"), writes("move"), writes("wheel"));
        let view = view
            .on_event_stop(listener::KeyDown, move |_, _| key())
            .on_event_stop(listener::ImeCommit, move |_, _| commit())
            .on_event_stop(listener::PointerDown, move |_, _| press())
            .on_event_stop(listener::PointerMove, move |_, _| moves())
            .on_event_stop(listener::PointerWheel, move |_, _| wheel())
            .on_event_stop(Told::listener(), move |_, _| {
                told.borrow_mut().push("told".into())
            });
        let mut harness = burst(view, root);
        id.request_focus();
        harness.pointer_move(1.0, 1.0);
        read(&log);
        harness.queue_events(true);
        letter(&mut harness, "a");
        harness.type_text("b");
        harness.pointer_down(5.0, 5.0);
        harness.scroll_down(5.0, 5.0, 10.0);
        let heard = read(&log);
        let (events, told): (Vec<_>, Vec<_>) = heard
            .chunks(2)
            .map(|pair| (pair[0].as_str(), pair[1].as_str()))
            .unzip();
        assert_eq!(events, ["key", "commit", "move", "press", "move", "wheel"]);
        assert_eq!(told, ["told"; 6]);
    }

    #[test]
    fn a_focus_that_one_key_asks_for_has_the_next() {
        let root = TestRoot::new();
        let log = Log::default();
        let second = listening("second", &log);
        let id = second.view_id();
        let first = listening("first", &log)
            .on_event_cont(listener::KeyDown, move |_, _| id.request_focus());
        let first_id = first.view_id();
        let mut harness = burst(Stack::vertical().children((first, second)), root);
        first_id.request_focus();
        harness.rebuild();
        harness.queue_events(true);
        letter(&mut harness, "a");
        letter(&mut harness, "b");
        assert_eq!(read(&log), ["first: a", "second: b"]);
    }

    /// Two tiles in one place, of which `is_there` says whether the upper is.
    fn two_in_one_place(is_there: RwSignal<bool>, log: &Log) -> impl IntoView + use<> {
        let logs = log.clone();
        let upper = move || {
            is_there
                .get()
                .then(|| {
                    listening("upper", &logs)
                        .on_event_cont(listener::PointerDown, move |_, _| is_there.set(false))
                        .on_event_cont(listener::KeyDown, move |_, _| is_there.set(false))
                        .style(|s| s.absolute().inset_left(0.0).inset_top(0.0))
                })
                .into_iter()
                .collect::<Vec<_>>()
        };
        Stack::vertical()
            .children((listening("lower", log),))
            .children(upper)
    }

    #[test]
    fn a_view_that_a_press_takes_away_hears_no_more() {
        let root = TestRoot::new();
        let log = Log::default();
        let is_there = RwSignal::new(true);
        let mut harness = burst(two_in_one_place(is_there, &log), root);
        harness.pointer_move(10.0, 10.0);
        read(&log);
        harness.queue_events(true);
        harness.pointer_down(10.0, 10.0);
        assert_eq!(read(&log), ["upper: move", "upper: press"]);
        harness.pointer_move(12.0, 10.0);
        harness.pointer_up(12.0, 10.0);
        harness.pointer_down(12.0, 10.0);
        let heard = read(&log);
        assert_eq!(
            heard,
            [
                "lower: move",
                "lower: move",
                "lower: release",
                "lower: move",
                "lower: press"
            ]
        );
    }

    #[test]
    fn a_view_that_a_key_takes_away_hears_no_more() {
        let root = TestRoot::new();
        let log = Log::default();
        let is_there = RwSignal::new(true);
        let mut harness = burst(two_in_one_place(is_there, &log), root);
        for _ in 0..2 {
            harness.key_press(Key::Named(NamedKey::Tab), Code::Tab, Modifiers::empty());
        }
        harness.queue_events(true);
        letter(&mut harness, "a");
        letter(&mut harness, "b");
        assert_eq!(read(&log), ["upper: a"]);
    }

    #[test]
    fn a_view_that_a_key_adds_is_laid_out_before_it_hears_one() {
        let root = TestRoot::new();
        let is_there = RwSignal::new(false);
        let sizes = Rc::new(RefCell::new(Vec::new()));
        let seen = sizes.clone();
        let opener = tile();
        let opener_id = opener.view_id();
        let view = Stack::vertical()
            .children((opener.on_event_cont(listener::KeyDown, move |_, _| {
                if !is_there.get_untracked() {
                    is_there.set(true)
                }
            }),))
            .children(move || {
                let seen = seen.clone();
                is_there
                    .get()
                    .then(|| {
                        let view = tile();
                        let id = view.view_id();
                        id.request_focus();
                        view.on_event_stop(listener::KeyDown, move |_, _| {
                            seen.borrow_mut().push(id.local_rect().size())
                        })
                    })
                    .into_iter()
                    .collect::<Vec<_>>()
            });
        let mut harness = burst(view, root);
        opener_id.request_focus();
        harness.rebuild();
        harness.queue_events(true);
        for (key, code) in [(NamedKey::F1, Code::F1), (NamedKey::F2, Code::F2)] {
            harness.key_down(Key::Named(key), code, Modifiers::empty());
        }
        assert_eq!(*sizes.borrow(), [peniko::kurbo::Size::new(SIDE, SIDE)]);
    }

    #[test]
    fn a_capture_that_a_press_asks_for_holds_at_the_release() {
        let root = TestRoot::new();
        let log = Log::default();
        let view = listening("tile", &log);
        let id = view.view_id();
        let view = view.on_event_cont(listener::PointerDown, move |_, press| {
            id.set_pointer_capture(press.pointer.pointer_id.expect("a pointer"))
        });
        let mut harness = burst(Stack::vertical().children((view,)), root);
        for queued in [false, true] {
            harness.queue_events(queued);
            harness.pointer_down(10.0, 10.0);
            harness.pointer_up(150.0, 150.0);
            assert_eq!(
                read(&log),
                ["tile: move", "tile: press", "tile: release"],
                "queued: {queued}"
            );
        }
    }

    #[test]
    fn a_drag_and_its_drop_can_come_in_a_burst() {
        let root = TestRoot::new();
        let log = Log::default();
        let writes = |what: &'static str| {
            let log = log.clone();
            move || log.borrow_mut().push(what.to_string())
        };
        let (starts, ends, dropped) = (writes("start"), writes("end"), writes("dropped"));
        let source = tile()
            .style(|s| s.size(SIDE, SIDE))
            .draggable()
            .on_event_cont(listener::DragStart, move |_, _| starts())
            .on_event_cont(listener::DragEnd, move |_, _| ends());
        let target = tile().on_event_cont(listener::DragTargetDrop, move |_, _| dropped());
        let mut harness = burst(Stack::vertical().children((source, target)), root);
        for queued in [false, true] {
            harness.queue_events(queued);
            harness.pointer_down(10.0, 10.0);
            harness.pointer_move(20.0, 30.0);
            harness.pointer_up(20.0, SIDE + 20.0);
            assert_eq!(read(&log), ["start", "dropped", "end"], "queued: {queued}");
            harness.queue_events(false);
            harness.advance_clock(std::time::Duration::from_secs(2));
            harness.rebuild();
        }
    }

    #[test]
    fn a_window_that_one_event_closes_hears_no_more() {
        for asked in [false, true] {
            let root = TestRoot::new();
            let log = Log::default();
            let view = listening("tile", &log);
            let id = view.view_id();
            let view = view.on_event_cont(listener::KeyDown, move |_, _| {
                if asked {
                    crate::Window::current().request_close()
                } else {
                    crate::Window::current().close()
                }
            });
            let mut harness = burst(view, root);
            id.request_focus();
            harness.rebuild();
            harness.queue_events(true);
            letter(&mut harness, "a");
            letter(&mut harness, "b");
            harness.pointer_down(10.0, 10.0);
            assert_eq!(read(&log), ["tile: a"], "asked: {asked}");
        }
    }

    #[test]
    fn a_burst_is_styled_laid_out_and_painted_once() {
        let root = TestRoot::new();
        let width = RwSignal::new(10.0);
        let grows = move || width.update(|width| *width += 1.0);
        let view = tile()
            .on_event_cont(listener::KeyDown, move |_, _| grows())
            .on_event_cont(listener::PointerMove, move |_, _| grows());
        let id = view.view_id();
        let beside = Empty::new().style(move |s| s.size(width.get(), SIDE));
        let beside_id = beside.view_id();
        let mut harness = burst(Stack::vertical().children((view, beside)), root);
        id.request_focus();
        harness.pointer_move(5.0, 5.0);
        harness.rebuild();
        harness.counts();
        harness.queue_events(true);
        for at in 0..5 {
            letter(&mut harness, "a");
            harness.pointer_move(1.0 + f64::from(at), 5.0);
        }
        harness.rebuild();
        assert_eq!(width.get_untracked(), 21.0);
        let counts = harness.counts();
        assert_eq!((counts.restyles, counts.layouts, counts.paints), (1, 1, 1));
        assert_eq!(beside_id.local_rect().width(), 21.0);
    }

    fn named(harness: &mut HeadlessHarness, key: NamedKey, code: Code, modifiers: Modifiers) {
        harness.key_press(Key::Named(key), code, modifiers);
    }

    #[test]
    fn an_app_view_that_a_key_disables_hears_no_second_one() {
        for is_focused in [false, true] {
            for (key, code) in [(NamedKey::F1, Code::F1), (NamedKey::Enter, Code::Enter)] {
                let root = TestRoot::new();
                let log = Log::default();
                let heard = log.clone();
                let is_done = RwSignal::new(false);
                let view = Stack::new()
                    .style(move |s| {
                        s.size(SIDE, SIDE)
                            .keyboard_navigable()
                            .set_disabled(is_done.get())
                    })
                    .on_event_stop(listener::KeyDown, move |_, _| {
                        heard.borrow_mut().push("app".into());
                        is_done.set(true);
                    });
                let id = view.view_id();
                let mut harness = burst(view, root);
                if is_focused {
                    id.request_focus();
                }
                harness.rebuild();
                harness.queue_events(true);
                for _ in 0..2 {
                    named(&mut harness, key, code, Modifiers::empty());
                }
                assert_eq!(read(&log), ["app"], "{key:?}, focused: {is_focused}");
            }
        }
    }

    #[test]
    fn a_button_that_its_first_click_disables_or_hides_sends_once() {
        for hides in [false, true] {
            for (key, code) in [
                (Key::Named(NamedKey::Enter), Code::Enter),
                (Key::Character(" ".into()), Code::Space),
            ] {
                let root = TestRoot::new();
                let sent = RwSignal::new(0);
                let button = crate::views::Button::new()
                    .children("Send")
                    .on_click(move |_| sent.update(|sent| *sent += 1))
                    .style(move |s| {
                        let done = sent.get() > 0;
                        s.set_disabled(done && !hides)
                            .apply_if(done && hides, |s| s.hide())
                    });
                let id = button.view_id();
                let mut harness = burst(Stack::vertical().children((button,)), root);
                id.request_focus();
                harness.rebuild();
                harness.queue_events(true);
                for _ in 0..2 {
                    harness.key_press(key.clone(), code, Modifiers::empty());
                }
                assert_eq!(sent.get_untracked(), 1, "hides: {hides}, {code:?}");
            }
        }
    }

    /// A tile that writes down when it gets the focus and which releases of keys it hears.
    fn focused_tile(name: &'static str, log: &Log) -> Empty {
        let (gains, ups) = (log.clone(), log.clone());
        tile()
            .on_event_cont(listener::FocusGained, move |_, _| {
                gains.borrow_mut().push(format!("{name} has it"))
            })
            .on_event_cont(listener::KeyUp, move |_, _| {
                ups.borrow_mut().push(format!("{name}: release"))
            })
    }

    /// How an app gives the focus to an editor as it closes a palette.
    #[derive(Clone, Copy, Debug)]
    enum Asks {
        /// At once, for an editor that is there.
        AtOnce,
        /// For one that the same key shows.
        Shown,
        /// For one that the same key adds, as it is made.
        Added,
        /// Once the editor is laid out.
        LaidOut,
    }

    /// What is heard as Enter closes a palette that was opened over a tile with the focus.
    fn a_palette_closes(asks: Asks, queued: bool) -> Vec<String> {
        let root = TestRoot::new();
        let log = Log::default();
        let is_open = RwSignal::new(true);
        let before = focused_tile("before", &log);
        let before_id = before.view_id();
        let editor = focused_tile("editor", &log);
        let editor_id = editor.view_id();
        let editor = editor
            .style(move |s| {
                s.apply_if(is_open.get() && matches!(asks, Asks::Shown), |s| s.hide())
                    .apply_if(!is_open.get(), |s| s.height(30.0))
            })
            .on_event_cont(listener::LayoutChanged, move |_, _| {
                if matches!(asks, Asks::LaidOut) && !is_open.get_untracked() {
                    editor_id.request_focus()
                }
            });
        let input = focused_tile("input", &log).on_event_cont(listener::KeyDown, move |_, _| {
            is_open.set(false);
            if matches!(asks, Asks::AtOnce | Asks::Shown) {
                editor_id.request_focus()
            }
        });
        let input_id = input.view_id();
        let palette = Stack::vertical().children((input,)).style(move |s| {
            s.focus_scope(crate::style::FocusScope::new().restore_focus(true))
                .apply_if(!is_open.get(), |s| s.hide())
        });
        let logs = log.clone();
        let added = Stack::vertical().children(move || {
            let is_there = matches!(asks, Asks::Added) && !is_open.get();
            let view = is_there.then(|| {
                let view = focused_tile("editor", &logs);
                view.view_id().request_focus();
                view
            });
            view.into_iter().collect::<Vec<_>>()
        });
        let view = Stack::vertical().children((before, palette, editor, added));
        let mut harness = burst(view, root);
        before_id.request_focus();
        harness.rebuild();
        input_id.request_focus();
        harness.rebuild();
        read(&log);
        harness.queue_events(queued);
        named(
            &mut harness,
            NamedKey::Enter,
            Code::Enter,
            Modifiers::empty(),
        );
        harness.queue_events(false);
        harness.rebuild();
        read(&log)
    }

    #[test]
    fn the_focus_goes_where_the_app_has_it_and_not_back() {
        for asks in [Asks::AtOnce, Asks::Shown, Asks::Added, Asks::LaidOut] {
            let slow = a_palette_closes(asks, false);
            let fast = a_palette_closes(asks, true);
            assert_eq!(
                slow.last().map(String::as_str),
                Some("editor: release"),
                "{asks:?}: {slow:?}"
            );
            assert_eq!(fast, slow, "{asks:?}");
        }
    }

    /// Enter or Space hides an input, which gives the focus back to `opener`.
    #[track_caller]
    fn release_after_the_focus_came_back(opener: impl Fn(RwSignal<u32>) -> AnyView) {
        for (key, code) in [
            (Key::Named(NamedKey::Enter), Code::Enter),
            (Key::Character(" ".into()), Code::Space),
        ] {
            for (queued, repeats) in [(false, false), (true, false), (false, true), (true, true)] {
                let root = TestRoot::new();
                let (ran, is_open) = (RwSignal::new(0), RwSignal::new(false));
                let opener = opener(ran);
                let opener_id = opener.view_id();
                let input = tile().on_event_stop(listener::KeyDown, move |_, _| is_open.set(false));
                let input_id = input.view_id();
                let dialog = Stack::vertical().children((input,)).style(move |s| {
                    s.focus_scope(crate::style::FocusScope::new().restore_focus(true))
                        .apply_if(!is_open.get(), |s| s.hide())
                });
                let view = Stack::vertical().children((opener, dialog));
                let mut harness = burst(view, root);
                opener_id.request_focus();
                harness.rebuild();
                is_open.set(true);
                harness.rebuild();
                input_id.request_focus();
                harness.rebuild();
                assert!(harness.is_focused(input_id));

                harness.queue_events(queued);
                harness.key_down(key.clone(), code, Modifiers::empty());
                if repeats {
                    let mut event = crate::headless::winit_key_event(KeyState::Down, &key, code);
                    event.repeat = true;
                    harness.send(winit::event::WindowEvent::KeyboardInput {
                        device_id: None,
                        event,
                        is_synthetic: false,
                    });
                }
                harness.key_up(key.clone(), code, Modifiers::empty());
                harness.queue_events(false);
                harness.rebuild();
                assert!(harness.is_focused(opener_id), "it has the focus back");
                let context = format!("{code:?}, queued: {queued}, repeats: {repeats}");
                assert_eq!(ran.get_untracked(), 0, "{context}");
                harness.key_press(key.clone(), code, Modifiers::empty());
                assert_eq!(ran.get_untracked(), 1, "a press of its own, {context}");
            }
        }
    }

    #[test]
    fn a_release_does_not_click_what_had_not_the_press() {
        release_after_the_focus_came_back(|ran| {
            crate::views::Button::new()
                .children("Open")
                .on_click(move |_| ran.update(|ran| *ran += 1))
                .into_any()
        });
    }

    #[test]
    fn a_release_does_not_open_a_dropdown_that_had_not_the_press() {
        release_after_the_focus_came_back(|ran| {
            crate::views::dropdown::Dropdown::new(1, [1, 2])
                .on_event_cont(
                    crate::views::dropdown::DropdownOpenChanged::listener(),
                    move |_, is_open| ran.update(|ran| *ran += u32::from(*is_open)),
                )
                .into_any()
        });
    }

    #[test]
    fn a_release_after_the_window_lost_the_keyboard_clicks_nothing() {
        let root = TestRoot::new();
        let ran = RwSignal::new(0);
        let button = crate::views::Button::new()
            .children("Go")
            .on_click(move |_| ran.update(|ran| *ran += 1));
        let id = button.view_id();
        let mut harness = burst(button, root);
        id.request_focus();
        harness.rebuild();
        let enter = Key::Named(NamedKey::Enter);
        harness.key_up(enter.clone(), Code::Enter, Modifiers::empty());
        assert_eq!(ran.get_untracked(), 0, "a press in another window");
        harness.key_down(enter.clone(), Code::Enter, Modifiers::empty());
        harness.with_window(|window| {
            window.focused(false);
            window.focused(true);
        });
        harness.key_up(enter, Code::Enter, Modifiers::empty());
        assert_eq!(ran.get_untracked(), 0, "a release in another window");
    }

    #[test]
    fn a_press_finds_the_view_over_the_pointer_that_only_a_style_put_there() {
        for by_order in [false, true] {
            let root = TestRoot::new();
            let log = Log::default();
            let is_over = RwSignal::new(false);
            let below = listening("below", &log)
                .on_event_cont(listener::KeyDown, move |_, _| is_over.set(true))
                .style(|s| s.absolute().inset_left(0.0).inset_top(0.0).z_index(1));
            let id = below.view_id();
            let over = listening("over", &log).style(move |s| {
                let s = s.absolute().inset_left(0.0).inset_top(0.0);
                match (by_order, is_over.get()) {
                    (true, is_over) => s.z_index(if is_over { 2 } else { 0 }),
                    (false, true) => s.z_index(2),
                    (false, false) => s.z_index(2).pointer_events_none(),
                }
            });
            let mut harness = burst(Stack::vertical().children((below, over)), root);
            id.request_focus();
            harness.pointer_move(10.0, 10.0);
            letter(&mut harness, "a");
            read(&log);
            harness.pointer_down(10.0, 10.0);
            assert_eq!(
                read(&log),
                ["over: move", "over: press"],
                "by order: {by_order}"
            );
        }
    }

    #[test]
    fn a_press_finds_an_overlay_that_was_hidden_and_shown_again() {
        let root = TestRoot::new();
        let log = Log::default();
        let is_shown = RwSignal::new(true);
        let button = crate::views::Button::new()
            .children("Toggle")
            .on_click(move |_| is_shown.update(|shown| *shown = !*shown));
        let id = button.view_id();
        let overlay = listening("overlay", &log).style(move |s| {
            s.absolute()
                .inset_left(0.0)
                .inset_top(0.0)
                .apply_if(!is_shown.get(), |s| s.hide())
        });
        let mut harness = burst(Stack::vertical().children((button, overlay)), root);
        id.request_focus();
        harness.rebuild();
        harness.queue_events(true);
        for _ in 0..2 {
            named(
                &mut harness,
                NamedKey::Enter,
                Code::Enter,
                Modifiers::empty(),
            );
        }
        harness.pointer_down(10.0, 10.0);
        assert_eq!(
            read(&log).last().map(String::as_str),
            Some("overlay: press")
        );
    }

    #[test]
    fn a_shortcut_goes_past_a_layer_that_the_one_before_it_disabled() {
        for (key, code) in [(NamedKey::Escape, Code::Escape), (NamedKey::F1, Code::F1)] {
            let root = TestRoot::new();
            let log = Log::default();
            let layer = |name: &'static str, inner: Vec<Stack>| {
                let log = log.clone();
                let is_done = RwSignal::new(false);
                Stack::new()
                    .children(inner)
                    .style(|s| s.size(SIDE, SIDE).keyboard_navigable())
                    .style(move |s| s.set_disabled(is_done.get()))
                    .on_event_stop(listener::KeyDown, move |_, _| {
                        log.borrow_mut().push(name.into());
                        is_done.set(true)
                    })
            };
            let first = layer("first", vec![]);
            let id = first.view_id();
            let mut harness = burst(layer("second", vec![first]), root);
            id.request_focus();
            harness.rebuild();
            harness.queue_events(true);
            for _ in 0..2 {
                named(&mut harness, key, code, Modifiers::empty());
            }
            assert_eq!(read(&log), ["first", "second"], "{key:?}");
        }
    }

    #[test]
    fn a_release_finds_what_the_move_before_it_put_there() {
        let root = TestRoot::new();
        let log = Log::default();
        let covered = RwSignal::new(false);
        let below = listening("below", &log)
            .on_event_cont(listener::PointerMove, move |_, _| covered.set(true));
        let over = listening("over", &log).style(move |s| {
            s.absolute()
                .inset_left(0.0)
                .inset_top(0.0)
                .apply_if(!covered.get(), |s| s.hide())
        });
        let mut harness = burst(Stack::vertical().children((below, over)), root);
        harness.queue_events(true);
        // Its move comes first.
        harness.pointer_up(10.0, 10.0);
        assert_eq!(read(&log), ["below: move", "over: release"]);
    }

    #[test]
    fn a_key_meets_what_was_set_since_the_last_event() {
        let root = TestRoot::new();
        let log = Log::default();
        let (first, second) = (listening("first", &log), listening("second", &log));
        let (first_id, second_id) = (first.view_id(), second.view_id());
        let mut harness = burst(Stack::vertical().children((first, second)), root);
        first_id.request_focus();
        harness.rebuild();
        harness.queue_events(true);
        letter(&mut harness, "a");
        second_id.request_focus();
        letter(&mut harness, "b");
        assert_eq!(read(&log), ["first: a", "second: b"]);
    }

    #[test]
    fn a_drop_after_a_move_that_changed_the_layout_tells_the_views_of_files() {
        let ends = [false, true].map(|queued| {
            use crate::event::{FileDragDropEvent, FileDragEvent};
            use peniko::kurbo::Point;
            let root = TestRoot::new();
            let log = Log::default();
            let height = RwSignal::new(SIDE);
            let writes = |name: &'static str| {
                let (files, enters) = (log.clone(), log.clone());
                tile()
                    .on_event_cont(listener::AnyFileDrag, move |_, event| {
                        let what = match event {
                            FileDragEvent::Enter(_) => "in",
                            FileDragEvent::Move(_) => return,
                            FileDragEvent::Leave(_) => "out",
                            FileDragEvent::Drop(_) => "drop",
                        };
                        files.borrow_mut().push(format!("{name}: files {what}"))
                    })
                    .on_event_cont(listener::PointerEnter, move |_, _| {
                        enters.borrow_mut().push(format!("{name}: pointer in"))
                    })
            };
            let first = writes("first")
                .style(move |s| s.height(height.get()))
                .on_event_cont(listener::FileDragMove, move |_, _| height.set(2.0 * SIDE));
            let view = Stack::vertical().children((first, writes("second")));
            let mut harness = burst(view, root);
            let paths = || vec![std::path::PathBuf::from("/a.txt")];
            let below = Point::new(10.0, SIDE + 10.0);
            harness.pointer_move(below.x, below.y);
            read(&log);
            harness.with_window(|window| {
                window.file_drag_start(paths(), Point::new(10.0, 10.0));
                window.file_drag_move(below);
                if !queued {
                    window.process_update();
                }
                window.file_drag_dropped(FileDragEvent::Drop(FileDragDropEvent {
                    paths: paths().into(),
                    position: below,
                }));
            });
            read(&log)
        });
        assert_eq!(
            ends[0],
            [
                "first: files in",
                "second: files in",
                "first: files out",
                "first: files in",
                "second: files out",
                "first: files drop",
                "first: pointer in"
            ]
        );
        assert_eq!(ends[1], ends[0]);
    }

    #[cfg(feature = "editor")]
    #[test]
    fn a_key_for_an_editor_that_the_one_before_it_added_goes_by_its_width() {
        let ends = [false, true].map(|queued| {
            let root = TestRoot::new();
            let is_there = RwSignal::new(false);
            let made = Rc::new(RefCell::new(None));
            let editors = made.clone();
            let opener = tile().on_event_cont(listener::KeyDown, move |_, _| is_there.set(true));
            let opener_id = opener.view_id();
            let place = Stack::vertical().children(move || {
                let editor = is_there.get().then(|| {
                    let text = "some words that take more than a hundred pixels\nnext";
                    let view = TextEditor::new(text)
                        .editor_style(|s| s.wrap_method(WrapMethod::EditorWidth))
                        .style(|s| s.size(1000.0, 200.0));
                    let editor = view.editor().clone();
                    editor
                        .editor_view_id
                        .get_untracked()
                        .unwrap()
                        .request_focus();
                    *editors.borrow_mut() = Some(editor);
                    view
                });
                editor.into_iter().collect::<Vec<_>>()
            });
            let mut harness = burst(Stack::vertical().children((opener, place)), root);
            opener_id.request_focus();
            harness.rebuild();
            harness.queue_events(queued);
            letter(&mut harness, "a");
            named(
                &mut harness,
                NamedKey::ArrowDown,
                Code::ArrowDown,
                Modifiers::empty(),
            );
            letter(&mut harness, "b");
            harness.queue_events(false);
            harness.rebuild();
            let editor = made.borrow().clone().unwrap();
            editor.doc().text().to_string()
        });
        assert!(ends[0].ends_with("\nbnext"), "{ends:?}");
        assert_eq!(ends[1], ends[0]);
    }

    /// The keys are the app's, which sends them on by what it shows, as Lapce does.
    #[cfg(feature = "editor")]
    #[test]
    fn a_key_that_the_app_sends_on_to_a_new_page_goes_by_its_width() {
        let ends = [false, true].map(|queued| {
            let root = TestRoot::new();
            let page = RwSignal::new(0);
            let shown = Rc::new(RefCell::new(None::<Editor>));
            let editors = shown.clone();
            let pages = crate::views::Tab::new(
                move || Some(page.get()),
                || [0, 1],
                |page| *page,
                move |page| {
                    if page == 0 {
                        return tile().into_any();
                    }
                    let text = "some words that take more than a hundred pixels\nnext";
                    let view = TextEditor::new(text)
                        .editor_style(|s| s.wrap_method(WrapMethod::EditorWidth))
                        .style(|s| s.size(1000.0, 200.0));
                    *editors.borrow_mut() = Some(view.editor().clone());
                    view.into_any()
                },
            );
            let editors = shown.clone();
            let view = Stack::vertical().children((pages,)).on_event_stop(
                listener::KeyDown,
                move |_, key| {
                    let editor = editors
                        .borrow()
                        .clone()
                        .filter(|_| page.get_untracked() == 1);
                    let Some(editor) = editor else {
                        page.set(1);
                        return;
                    };
                    match &key.key {
                        Key::Character(letter) => editor.receive_char(letter),
                        _ => {
                            let down = Command::Move(MoveCommand::Down);
                            editor
                                .doc()
                                .run_command(&editor, &down, None, key.modifiers);
                        }
                    }
                },
            );
            let mut harness = burst(view, root);
            harness.click(10.0, 10.0);
            harness.queue_events(queued);
            letter(&mut harness, "a");
            named(
                &mut harness,
                NamedKey::ArrowDown,
                Code::ArrowDown,
                Modifiers::empty(),
            );
            letter(&mut harness, "b");
            harness.queue_events(false);
            harness.rebuild();
            let editor = shown.borrow().clone().unwrap();
            editor.doc().text().to_string()
        });
        assert!(ends[0].ends_with("\nbnext"), "{ends:?}");
        assert_eq!(ends[1], ends[0]);
    }

    #[test]
    fn a_page_that_a_key_puts_away_hears_no_more() {
        let root = TestRoot::new();
        let log = Log::default();
        let logs = log.clone();
        let page = RwSignal::new(0);
        let pages = crate::views::Tab::new(
            move || Some(page.get()),
            || ["first", "second"],
            |name| *name,
            move |name| {
                let view = listening(name, &logs)
                    .on_event_cont(listener::KeyDown, move |_, _| page.set(1));
                if name == "first" {
                    view.view_id().request_focus();
                }
                view
            },
        );
        let mut harness = burst(pages, root);
        harness.click(10.0, 10.0);
        read(&log);
        harness.queue_events(true);
        letter(&mut harness, "a");
        letter(&mut harness, "b");
        assert_eq!(read(&log), ["first: a"]);
    }

    #[test]
    fn a_tab_goes_by_what_the_key_before_it_showed_and_hid() {
        for shows in [false, true] {
            for (key, code, modifiers) in [
                (NamedKey::Tab, Code::Tab, Modifiers::empty()),
                (NamedKey::ArrowDown, Code::ArrowDown, Modifiers::ALT),
            ] {
                let root = TestRoot::new();
                let changed = RwSignal::new(false);
                let log = Log::default();
                let first = listening("first", &log)
                    .on_event_cont(listener::KeyDown, move |_, _| changed.set(true));
                let id = first.view_id();
                let second = listening("second", &log)
                    .style(move |s| s.apply_if(changed.get() != shows, |s| s.hide()));
                let view = Stack::vertical().children((first, second, listening("third", &log)));
                let mut harness = burst(view, root);
                id.request_focus();
                harness.rebuild();
                harness.queue_events(true);
                letter(&mut harness, "a");
                named(&mut harness, key, code, modifiers);
                letter(&mut harness, "b");
                let next = if shows { "second: b" } else { "third: b" };
                assert_eq!(read(&log), ["first: a", next], "{key:?}, shows: {shows}");
            }
        }
    }

    #[test]
    fn a_move_finds_the_rows_that_the_move_before_it_made() {
        let ends = [false, true].map(|queued| {
            let root = TestRoot::new();
            let over = RwSignal::new(usize::MAX);
            let log = Log::default();
            let logs = log.clone();
            let rows = Stack::vertical().children(move || {
                over.track();
                (0..4)
                    .map(|row| {
                        let log = logs.clone();
                        tile().on_event_cont(listener::PointerMove, move |_, _| {
                            log.borrow_mut().push(row.to_string());
                            over.set(row);
                        })
                    })
                    .collect::<Vec<_>>()
            });
            let mut harness = burst(rows, root);
            harness.queue_events(queued);
            for row in 0..4 {
                harness.pointer_move(10.0, SIDE * f64::from(row) + 10.0);
            }
            read(&log)
        });
        assert_eq!(ends[0], ["0", "1", "2", "3"]);
        assert_eq!(ends[0], ends[1]);
    }

    /// Four rows, made anew when `built` changes.
    fn rows_made_anew(built: RwSignal<usize>, row: impl Fn(usize) -> Empty + 'static) -> Stack {
        Stack::vertical().children(move || {
            built.track();
            (0..4).map(&row).collect::<Vec<_>>()
        })
    }

    #[test]
    fn the_wheel_finds_the_rows_that_the_key_before_it_made() {
        let ends = [false, true].map(|queued| {
            use super::{ScrollDelta, ScrollPhase, ScrollSource};
            let root = TestRoot::new();
            let built = RwSignal::new(0);
            let log = Log::default();
            let logs = log.clone();
            let rows = rows_made_anew(built, move |row| {
                let log = logs.clone();
                tile().on_event_cont(listener::PointerWheel, move |_, _| {
                    log.borrow_mut().push(row.to_string())
                })
            })
            .style(|s| s.focusable())
            .on_event_cont(listener::KeyDown, move |_, _| built.update(|n| *n += 1));
            let id = rows.view_id();
            let mut harness = burst(rows, root);
            id.request_focus();
            harness.pointer_move(10.0, SIDE + 10.0);
            harness.rebuild();
            harness.queue_events(queued);
            letter(&mut harness, "a");
            // The harness would move the mouse first.
            harness.with_window(|window| {
                window.simulated_wheel(
                    ScrollDelta::LineDelta(0.0, -1.0),
                    ScrollPhase::Moved,
                    ScrollSource::Wheel,
                )
            });
            read(&log)
        });
        assert_eq!(ends[0], ["1"]);
        assert_eq!(ends[0], ends[1]);
    }

    #[test]
    fn files_find_the_rows_that_their_move_before_made() {
        let ends = [false, true].map(|queued| {
            use peniko::kurbo::Point;
            let root = TestRoot::new();
            let over = RwSignal::new(usize::MAX);
            let log = Log::default();
            let logs = log.clone();
            let rows = rows_made_anew(over, move |row| {
                let log = logs.clone();
                tile().on_event_cont(listener::FileDragMove, move |_, _| {
                    log.borrow_mut().push(row.to_string());
                    over.set(row);
                })
            });
            let harness = burst(rows, root);
            harness.with_window(|window| {
                let paths = vec![std::path::PathBuf::from("/a.txt")];
                window.file_drag_start(paths, Point::new(10.0, 10.0));
                for row in 1..4 {
                    window.file_drag_move(Point::new(10.0, SIDE * f64::from(row) + 10.0));
                    if !queued {
                        window.process_update();
                    }
                }
            });
            read(&log)
        });
        assert_eq!(ends[0], ["0", "1", "2", "3"]);
        assert_eq!(ends[0], ends[1]);
    }

    #[test]
    fn a_release_after_a_move_that_moved_the_views_goes_by_where_they_are() {
        let ends = [false, true].map(|queued| {
            let root = TestRoot::new();
            let log = Log::default();
            let height = RwSignal::new(SIDE);
            let first = listening("first", &log).style(move |s| s.height(height.get()));
            let second = listening("second", &log)
                .on_event_cont(listener::PointerMove, move |_, _| height.set(2.0 * SIDE));
            let mut harness = burst(Stack::vertical().children((first, second)), root);
            harness.queue_events(queued);
            // Its move comes first.
            harness.pointer_up(10.0, SIDE + 10.0);
            read(&log)
        });
        assert_eq!(ends[0], ["second: move", "first: release"]);
        assert_eq!(ends[0], ends[1]);
    }

    #[test]
    fn a_view_in_one_that_a_key_hides_hears_no_more() {
        let ends = [false, true].map(|queued| {
            let root = TestRoot::new();
            let log = Log::default();
            let hidden = RwSignal::new(false);
            let commits = |name: &'static str| {
                let log = log.clone();
                move || log.borrow_mut().push(format!("{name}: commit"))
            };
            let (inner_commits, outer_commits) = (commits("inner"), commits("outer"));
            let inner = listening("inner", &log)
                .on_event_cont(listener::KeyDown, move |_, _| hidden.set(true))
                .on_event_stop(listener::ImeCommit, move |_, _| inner_commits());
            let id = inner.view_id();
            let around = Stack::vertical()
                .children((inner,))
                .style(move |s| s.apply_if(hidden.get(), |s| s.hide()));
            let keys = log.clone();
            let outer = Stack::vertical()
                .children((around,))
                .style(|s| s.focusable().size(SIDE, SIDE))
                .on_event_stop(listener::KeyDown, move |_, key| {
                    if let Key::Character(letter) = &key.key {
                        keys.borrow_mut().push(format!("outer: {letter}"))
                    }
                })
                .on_event_stop(listener::ImeCommit, move |_, _| outer_commits());
            let mut harness = burst(outer, root);
            id.request_focus();
            harness.rebuild();
            harness.queue_events(queued);
            letter(&mut harness, "a");
            harness.type_text("b");
            letter(&mut harness, "c");
            read(&log)
        });
        assert_eq!(ends[0], ["inner: a", "outer: commit", "outer: c"]);
        assert_eq!(ends[0], ends[1]);
    }

    #[test]
    fn a_drop_finds_what_the_move_before_it_put_over_the_target() {
        use crate::event::{FileDragDropEvent, FileDragEvent};
        use peniko::kurbo::Point;
        let root = TestRoot::new();
        let covered = RwSignal::new(false);
        let log = Log::default();
        let writes = |what: &'static str| {
            let log = log.clone();
            move || log.borrow_mut().push(what.to_string())
        };
        let (target, cover) = (writes("target"), writes("cover"));
        let target = tile()
            .on_event_cont(listener::FileDragMove, move |_, _| covered.set(true))
            .on_event_cont(listener::FileDragDrop, move |_, _| target());
        let cover = tile()
            .style(move |s| {
                s.absolute()
                    .inset_left(0.0)
                    .inset_top(0.0)
                    .apply_if(!covered.get(), |s| s.hide())
            })
            .on_event_cont(listener::FileDragDrop, move |_, _| cover());
        let harness = burst(Stack::vertical().children((target, cover)), root);
        let paths = || vec![std::path::PathBuf::from("/a.txt")];
        let position = Point::new(10.0, 10.0);
        harness.with_window(|window| {
            window.file_drag_start(paths(), position);
            window.file_drag_move(position);
            window.file_drag_dropped(FileDragEvent::Drop(FileDragDropEvent {
                paths: paths().into(),
                position,
            }));
        });
        assert_eq!(read(&log), ["cover"]);
    }

    #[test]
    fn a_press_comes_through_views_that_never_settle() {
        let root = TestRoot::new();
        let log = Log::default();
        let width = RwSignal::new(10.0);
        let beside = Empty::new()
            .style(move |s| s.size(width.get(), SIDE))
            .on_event_cont(listener::LayoutChanged, move |_, _| {
                // An end, for a run without the bound to fail and not to hang.
                if width.get_untracked() < 5000.0 {
                    width.update(|width| *width += 1.0)
                }
            });
        let view = Stack::vertical().children((listening("tile", &log), beside));
        let mut harness = burst(view, root);
        harness.queue_events(true);
        width.set(10.0);
        harness.pointer_down(5.0, 5.0);
        assert_eq!(read(&log), ["tile: move", "tile: press"]);
        assert!(width.get_untracked() < 200.0, "{}", width.get_untracked());
    }

    #[test]
    fn a_window_that_the_update_before_a_press_closes_hears_no_press() {
        let root = TestRoot::new();
        let log = Log::default();
        let width = RwSignal::new(10.0);
        let beside = Empty::new()
            .style(move |s| s.size(width.get(), SIDE))
            .on_event_cont(listener::LayoutChanged, move |_, _| {
                if width.get_untracked() > 10.0 {
                    crate::Window::current().close()
                }
            });
        let tile =
            listening("tile", &log).on_event_cont(listener::KeyDown, move |_, _| width.set(20.0));
        let id = tile.view_id();
        let mut harness = burst(Stack::vertical().children((tile, beside)), root);
        id.request_focus();
        harness.rebuild();
        harness.queue_events(true);
        letter(&mut harness, "a");
        harness.pointer_down(5.0, 5.0);
        assert_eq!(read(&log), ["tile: a", "tile: move"]);
    }

    #[test]
    fn a_scroll_to_what_one_key_adds_is_right_after_the_update() {
        let ends = [false, true].map(|queued| {
            let root = TestRoot::new();
            let rows = RwSignal::new(vec![0]);
            let list = Stack::vertical().children(move || {
                let last = rows.with(|rows| rows.len());
                (0..last)
                    .map(|_| {
                        let row = tile();
                        row.view_id().scroll_to(None);
                        row
                    })
                    .collect::<Vec<_>>()
            });
            let view = tile().on_event_stop(listener::KeyDown, move |_, _| {
                rows.update(|rows| rows.push(0))
            });
            let id = view.view_id();
            let scroll = Scroll::new(list).style(|s| s.size(100.0, 100.0));
            let scroll_id = scroll.view_id();
            let mut harness = burst(Stack::vertical().children((view, scroll)), root);
            id.request_focus();
            harness.rebuild();
            harness.queue_events(queued);
            for _ in 0..5 {
                letter(&mut harness, "a");
            }
            harness.rebuild();
            let list = scroll_id.children()[0];
            (list.visual_origin().y, list.children().len())
        });
        assert_eq!(ends[0].1, 6);
        assert_eq!(ends[0], ends[1]);
    }

    #[test]
    fn a_press_after_a_key_meets_what_the_key_moved() {
        let root = TestRoot::new();
        let log = Log::default();
        let above = RwSignal::new(0.0);
        let first = listening("first", &log)
            .style(move |s| s.margin_top(above.get()))
            .on_event_cont(listener::KeyDown, move |_, _| above.set(SIDE));
        let id = first.view_id();
        let view = Stack::vertical().children((first, listening("second", &log)));
        let mut harness = burst(view, root);
        id.request_focus();
        harness.pointer_move(10.0, SIDE + 10.0);
        read(&log);
        harness.queue_events(true);
        letter(&mut harness, "a");
        harness.pointer_down(10.0, SIDE + 10.0);
        let heard = read(&log);
        assert_eq!(heard.last().map(String::as_str), Some("first: press"));
    }
}

/// Views that never come to rest. Each runs on a thread of its own, as one without a bound would
/// run for ever.
#[cfg(test)]
mod restless_tests {
    use std::{cell::Cell, rc::Rc, sync::mpsc::channel, time::Duration};

    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};

    use crate::{
        event::{CustomEvent, RouteKind, listener},
        headless::{HeadlessHarness, TestRoot},
        view::{HasViewId, ParentView, View},
        views::{Decorators, Empty, Stack},
    };

    #[derive(Clone)]
    pub struct Again;
    crate::custom_event!(Again);

    #[track_caller]
    fn ends(what: &str, f: impl FnOnce() + Send + 'static) {
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            f();
            sender.send(()).unwrap();
        });
        let ended = receiver.recv_timeout(Duration::from_secs(60));
        assert_eq!(ended, Ok(()), "{what}: it runs on, or has failed");
    }

    /// `view` beside one that counts the clicks on it, and claims that it still hears them.
    fn beside_a_button(
        root: TestRoot,
        view: impl View + 'static,
    ) -> (HeadlessHarness, Rc<Cell<u32>>) {
        let clicks = Rc::new(Cell::new(0));
        let count = clicks.clone();
        let button = Empty::new()
            .style(|s| s.size(20., 20.))
            .on_event_stop(listener::Click, move |_, _| count.set(count.get() + 1));
        let view = Stack::vertical().children((button, view));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
        harness.rebuild();
        (harness, clicks)
    }

    fn named(harness: &HeadlessHarness, name: &str) -> bool {
        let (views, _) = harness.with_window(|window| window.unsettled());
        views.iter().any(|id| id.debug_name().contains(name))
    }

    #[test]
    fn an_app_that_changes_something_in_each_layout_goes_on() {
        for by in ["a resize", "a rebuild", "an event"] {
            ends(by, move || {
                let width = RwSignal::new(20.);
                let is_on = Rc::new(Cell::new(false));
                let on = is_on.clone();
                let root = TestRoot::new();
                let view = Empty::new()
                    .debug_name("Restless")
                    .style(move |s| s.size(width.get(), 20.))
                    .on_event_cont(listener::LayoutChanged, move |_, _| {
                        if on.get() {
                            width.update(|w| *w = if *w > 50. { 20. } else { *w + 1. });
                        }
                    });
                let (mut harness, clicks) = beside_a_button(root, view);
                is_on.set(true);
                width.set(30.);
                match by {
                    "a resize" => drop(harness.set_size(300., 100.)),
                    "a rebuild" => harness.rebuild(),
                    _ => harness.pointer_move(5., 5.),
                }
                assert!(named(&harness, "Restless"), "{by}");
                harness.click(5., 5.);
                assert_eq!(clicks.get(), 1, "{by}");
                is_on.set(false);
                harness.settle().expect("it is at rest");
            });
        }
    }

    #[test]
    fn two_views_that_hand_the_focus_to_each_other_end() {
        ends("the focus", || {
            let root = TestRoot::new();
            let view = || Empty::new().style(|s| s.size(20., 20.).focusable());
            let (a, b) = (view().debug_name("First"), view().debug_name("Second"));
            let (a_id, b_id) = (a.view_id(), b.view_id());
            let a = a.on_event_cont(listener::FocusGained, move |_, _| b_id.request_focus());
            let b = b.on_event_cont(listener::FocusGained, move |_, _| a_id.request_focus());
            let (mut harness, clicks) = beside_a_button(root, Stack::new().children((a, b)));
            a_id.request_focus();
            harness.rebuild();
            assert!(named(&harness, "First") || named(&harness, "Second"));
            harness.click(5., 5.);
            assert_eq!(clicks.get(), 1);
        });
    }

    #[test]
    fn a_view_that_sends_itself_state_after_each_layout_is_named() {
        struct Sender {
            id: crate::ViewId,
            sends: Rc<Cell<bool>>,
        }
        impl View for Sender {
            fn id(&self) -> crate::ViewId {
                self.id
            }
            fn debug_name(&self) -> std::borrow::Cow<'static, str> {
                "Restless".into()
            }
            fn update(&mut self, _: &mut crate::context::UpdateCx, _: Box<dyn std::any::Any>) {
                if self.sends.get() {
                    self.id.update_state_deferred(());
                }
            }
        }
        ends("the state", || {
            let root = TestRoot::new();
            let (id, sends) = (crate::ViewId::new(), Rc::new(Cell::new(true)));
            let view = Sender {
                id,
                sends: sends.clone(),
            };
            let (mut harness, clicks) = beside_a_button(root, view);
            id.update_state_deferred(());
            harness.rebuild();
            assert!(named(&harness, "Restless"));
            assert!(harness.with_window(|window| window.told_of_no_rest));
            harness.click(5., 5.);
            assert_eq!(clicks.get(), 1);
            sends.set(false);
            harness.settle().expect("it is at rest");
        });
    }

    /// A view whose listener fires `Again` for itself `steps` times. Returns what fires the first
    /// one and the count of those heard.
    fn chain(steps: usize) -> (HeadlessHarness, impl Fn(), Rc<Cell<usize>>) {
        let root = TestRoot::new();
        let (left, heard) = (Rc::new(Cell::new(steps)), Rc::new(Cell::new(0)));
        let view = Empty::new();
        let id = view.view_id();
        let fire = move || {
            let phases = crate::event::Phases::TARGET;
            let target = id.element_id();
            let route = RouteKind::Directed { target, phases };
            id.route_event(crate::event::Event::new_custom(Again), route);
        };
        let count = heard.clone();
        let view = view.on_event_stop(Again::listener(), move |_, _| {
            count.set(count.get() + 1);
            if left.get() > 0 {
                left.set(left.get() - 1);
                fire();
            }
        });
        let harness = HeadlessHarness::new_with_size(root, view, 100., 100.);
        (harness, fire, heard)
    }

    #[test]
    fn a_long_chain_and_many_messages_at_once_are_done_in_one_update() {
        let (harness, fire, heard) = chain(50);
        for _ in 0..10_000 {
            fire();
        }
        assert!(harness.with_window(|window| {
            window.process_update_budgeted(crate::platform::Instant::now(), Duration::MAX)
        }));
        assert_eq!(heard.get(), 10_050);
    }

    #[test]
    fn a_chain_that_an_update_does_not_end_goes_on_by_itself() {
        let (harness, fire, heard) = chain(250);
        fire();
        harness.with_window(|window| window.process_update_no_paint());
        assert!((2..251).contains(&heard.get()), "{}", heard.get());
        crate::headless::with_app(|app| app.pump());
        assert_eq!(heard.get(), 251);
    }

    #[test]
    fn an_event_that_fires_itself_again_ends() {
        ends("the event", || {
            let root = TestRoot::new();
            let is_on = Rc::new(Cell::new(true));
            let on = is_on.clone();
            let view = Empty::new().debug_name("Restless");
            let id = view.view_id();
            let fire = move || {
                let target = id.element_id();
                id.route_event(
                    crate::event::Event::new_custom(Again),
                    RouteKind::Directed {
                        target,
                        phases: crate::event::Phases::TARGET,
                    },
                );
            };
            let view = view.on_event_stop(Again::listener(), move |_, _| {
                if on.get() {
                    fire();
                }
            });
            let (mut harness, clicks) = beside_a_button(root, view);
            fire();
            harness.rebuild();
            assert!(named(&harness, "Restless"));
            let (_, events) = harness.with_window(|window| window.unsettled());
            assert_eq!(events, [Again::listener_key()]);
            let is_told = |harness: &HeadlessHarness| harness.with_window(|w| w.told_of_no_rest);
            assert!(is_told(&harness));
            harness.click(5., 5.);
            assert_eq!(clicks.get(), 1);
            is_on.set(false);
            harness.settle().expect("it is at rest");
            assert!(!is_told(&harness), "the next one is told of too");
        });
    }
}
