use dpi::PhysicalPosition;
use floem_renderer::gpu_resources::GpuResources;
use ui_events::pointer::PointerEvent;
use ui_events_winit::WindowEventTranslation;

#[cfg(target_arch = "wasm32")]
use wgpu::web_sys;

use floem_reactive::{Effect, Runtime, SignalUpdate};
use peniko::kurbo::Point;
use std::{collections::HashMap, rc::Rc, time::Duration};
use winit::{
    data_transfer::TypeHint,
    dpi::{LogicalPosition, LogicalSize},
    event::{PointerKind, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow},
    window::{Theme, WindowId},
};

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use winit::{
    platform::{startup_notify::EventLoopExtStartupNotify, wayland::ActiveEventLoopExtWayland},
    window::ActivationToken,
};

#[cfg(target_os = "macos")]
use super::menu_bar::Bar;
#[cfg(not(target_arch = "wasm32"))]
use super::menu_bar::{AppMenu, MenuBar, OpenWindow};
use super::{APP_UPDATE_EVENTS, AppConfig, AppEventCallback, AppUpdateEvent, UserEvent};
#[cfg(not(feature = "skia"))]
use crate::context::PaintState;
use crate::{
    AppEvent, Application,
    event::{FileDragDropEvent, FileDragEvent, Notch, PointerWheelEvent},
    inspector::{
        Capture,
        profiler::{Profile, ProfileEvent},
    },
    platform::Instant,
    timer::{PendingTimer, Timer},
    view::View,
    window::{
        WindowConfig, activation_click::ActivationClicks, current::outside_windows,
        file_drag::FileDragStep, handle::WindowHandle,
    },
};

struct PendingContextMenu {
    window_id: WindowId,
    menu: super::MenuWrapper,
    pos: Option<Point>,
}

pub(crate) struct ApplicationHandle {
    pub(crate) window_handles: HashMap<winit::window::WindowId, WindowHandle>,
    pub(crate) timers: HashMap<Timer, PendingTimer>,
    pending_context_menus: Vec<PendingContextMenu>,
    pub(crate) event_listener: Option<Box<AppEventCallback>>,
    will_terminate_sent: bool,
    /// The app is asked to quit: nothing asked of it from here on is done.
    pub(crate) quitting: bool,
    pub(crate) gpu_resources: Option<GpuResources>,
    pub(crate) config: AppConfig,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) menu_bar: MenuBar,
    parked_settles: Vec<ParkedSettle>,
    /// The time the app's timers are due by: the system clock, or a headless app's held one.
    pub(crate) clock: crate::window::clock::Clock,
    /// Makes each window's handle: on a real platform window, or a headless app's mock one.
    pub(crate) new_window_handle: NewWindowHandle,
    /// Whether a window has opened, which has taken the launcher's activation token if there
    /// was one to take.
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    opened_a_window: bool,
    /// Wakes the app for what is due while Windows keeps winit from it. None in a headless app.
    #[cfg(target_os = "windows")]
    pub(crate) wake_timer: Option<crate::platform::wake_timer::WakeTimer>,
}

/// An automation settle request waiting for its window to have no work left.
struct ParkedSettle {
    window: WindowId,
    deadline: Instant,
    reply: crate::automation::Reply<Result<(), crate::settle::SettleError>>,
}

impl ApplicationHandle {
    const UPDATE_BUDGET: Duration = Duration::from_millis(4);

    pub(crate) fn new(config: AppConfig) -> Self {
        Self {
            window_handles: HashMap::new(),
            timers: HashMap::new(),
            pending_context_menus: Vec::new(),
            event_listener: None,
            will_terminate_sent: false,
            quitting: false,
            gpu_resources: None,
            #[cfg(not(target_arch = "wasm32"))]
            menu_bar: MenuBar::new(),
            parked_settles: Vec::new(),
            clock: Default::default(),
            new_window_handle: WindowHandle::new,
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            opened_a_window: false,
            #[cfg(target_os = "windows")]
            wake_timer: None,
            config,
        }
    }

    pub(crate) fn handle_user_event(&mut self, event_loop: &dyn ActiveEventLoop, event: UserEvent) {
        Application::event_taken(&event);
        self.quit_if_asked(event_loop);
        if self.quitting {
            self.drop_requests();
            // Whoever waits for an answer gets one.
            if let UserEvent::Automation = event {
                self.serve_automation(event_loop);
            }
            return;
        }
        match event {
            UserEvent::AppUpdate => {
                self.handle_update_event(event_loop);
            }
            UserEvent::Idle => {
                self.idle();
            }
            UserEvent::QuitApp => {}
            UserEvent::Automation => {
                self.serve_automation(event_loop);
            }
            #[cfg(feature = "accessibility")]
            UserEvent::Accessibility { window_id, request } => {
                if let Some(handle) = self.window_handles.get_mut(&window_id) {
                    crate::platform_accessibility::request(handle, request);
                }
            }
            UserEvent::Reopen {
                has_visible_windows,
            } => {
                self.app_event(AppEvent::Reopen {
                    has_visible_windows,
                });
                self.request_update();
            }
            #[cfg(not(feature = "skia"))]
            UserEvent::GpuResourcesUpdate { window_id } => {
                let Some(handle) = self.window_handles.get_mut(&window_id) else {
                    return;
                };
                if let PaintState::PendingGpuResources {
                    window,
                    rx,
                    font_embolden,
                    renderer,
                } = &handle.paint_state
                {
                    let scale = handle.window_state.effective_scale();
                    let size = renderer.size();
                    let renderer = match received_gpu_resources(rx.recv()) {
                        Some((gpu_resources, surface)) => {
                            self.gpu_resources = Some(gpu_resources.clone());
                            crate::paint::Renderer::new(
                                window.clone(),
                                gpu_resources,
                                surface,
                                scale,
                                size,
                                *font_embolden,
                                handle.transparent,
                            )
                        }
                        None => crate::paint::Renderer::new_cpu(
                            window.clone(),
                            scale,
                            size,
                            *font_embolden,
                        ),
                    };
                    handle.paint_state = PaintState::Initialized { renderer };
                    handle.gpu_resources = self.gpu_resources.clone();
                    handle.init_renderer();
                } else {
                    panic!("Sent a gpu resource update after it had already been initialized");
                }
            }
            UserEvent::ShowContextMenu {
                window_id,
                menu,
                pos,
            } => {
                self.pending_context_menus.push(PendingContextMenu {
                    window_id,
                    menu,
                    pos,
                });
            }
        }
    }

    pub(crate) fn handle_update_event(&mut self, event_loop: &dyn ActiveEventLoop) {
        Application::clear_update_posted();

        let events = APP_UPDATE_EVENTS.with(|events| {
            let mut events = events.borrow_mut();
            std::mem::take(&mut *events)
        });

        for event in events {
            if Application::quit_asked() {
                break;
            }
            match event {
                AppUpdateEvent::NewWindow { window_creation } => self.new_window(
                    event_loop,
                    window_creation.view_fn,
                    self.config.global_theme_override,
                    window_creation.config.unwrap_or_default(),
                ),
                AppUpdateEvent::CloseWindow { window_id } => {
                    if let Some(handle) = self.window_handles.get_mut(&window_id) {
                        // What it was told before this.
                        handle.process_update_messages();
                    }
                    self.close_window(window_id, event_loop);
                }
                AppUpdateEvent::RequestTimer { timer } => {
                    self.timers.insert(timer.timer, timer);
                }
                AppUpdateEvent::RequestFrame { action, window_id } => {
                    // A window that has closed has no frame for it to wait for.
                    if let Some(handle) = self.window_handles.get_mut(&window_id) {
                        handle.frame_actions.push(action);
                    }
                }
                AppUpdateEvent::CancelTimer { timer } => {
                    self.timers.remove(&timer);
                    for handle in self.window_handles.values_mut() {
                        handle.frame_actions.retain(|action| action.timer != timer);
                    }
                }
                AppUpdateEvent::CaptureWindow { window_id, capture } => {
                    capture.set(self.capture_window(window_id).map(Rc::new));
                }
                AppUpdateEvent::ProfileWindow {
                    window_id,
                    end_profile,
                } => {
                    let handle = self.window_handles.get_mut(&window_id);
                    if let Some(handle) = handle {
                        if let Some(profile) = end_profile {
                            profile.set(handle.profile.take().map(|mut profile| {
                                profile.next_frame();
                                Rc::new(profile)
                            }));
                        } else {
                            handle.profile = Some(Profile::default());
                        }
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                AppUpdateEvent::MenuAction { action_id } => {
                    if let Some(app) = &self.menu_bar.app
                        && let Some(action) = app.actions.get(&action_id)
                    {
                        outside_windows(|| Effect::batch(action));
                    }
                    for handle in self.window_handles.values_mut() {
                        if handle.window_state.context_menu.contains_key(&action_id)
                            || handle.window_menu_actions.contains_key(&action_id)
                        {
                            handle.menu_action(&action_id);
                            break;
                        }
                    }
                }
                #[cfg(target_arch = "wasm32")]
                AppUpdateEvent::MenuAction { action_id } => {
                    for handle in self.window_handles.values_mut() {
                        if handle.window_state.context_menu.contains_key(&action_id) {
                            handle.menu_action(&action_id);
                            break;
                        }
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                AppUpdateEvent::SetMenu { menu } => {
                    let (menu, actions) = menu.build();
                    self.menu_bar.set_app_menu(AppMenu { menu, actions });
                }
                AppUpdateEvent::ThemeChanged { theme, told } => {
                    self.config.global_theme_override = Some(theme);
                    for window_handle in self.window_handles.values_mut() {
                        if !told.contains(&window_handle.id) {
                            window_handle.set_theme(Some(theme), false);
                        }
                    }
                }
            }
        }

        let start = Instant::now();
        // Each pass of a headless window takes in the styles of its next frame, at a time that
        // stands still, so asking for another pass because of the time taken would never end.
        let is_headless = self.window_handles.values().any(|handle| handle.headless);
        let budget = if is_headless {
            Duration::MAX
        } else {
            Self::UPDATE_BUDGET
        };
        let mut any_work_remaining = self.handle_updates_for_all_windows_budgeted(start, budget);

        if start.elapsed() < budget && Runtime::has_pending_work() {
            Runtime::drain_pending_work();
            if Runtime::has_pending_work() {
                any_work_remaining = true;
            }
        }

        if any_work_remaining {
            self.request_update();
        }
    }

    pub(crate) fn handle_window_event(
        &mut self,
        window_id: winit::window::WindowId,
        event: WindowEvent,
        event_loop: &dyn ActiveEventLoop,
    ) {
        let is_redraw = matches!(event, WindowEvent::RedrawRequested);
        let window_handle = match self.window_handles.get_mut(&window_id) {
            Some(window_handle) => window_handle,
            None => return,
        };
        #[cfg(feature = "accessibility")]
        crate::platform_accessibility::window_event(window_handle, &event);

        let start = window_handle.profile.is_some().then(|| {
            let name = match event {
                WindowEvent::ActivationTokenDone { .. } => "ActivationTokenDone",
                WindowEvent::SurfaceResized(..) => "Resized",
                WindowEvent::Moved(..) => "Moved",
                WindowEvent::CloseRequested => "CloseRequested",
                WindowEvent::Destroyed => "Destroyed",
                WindowEvent::Focused(..) => "Focused",
                WindowEvent::KeyboardInput { .. } => "KeyboardInput",
                WindowEvent::ModifiersChanged(..) => "ModifiersChanged",
                WindowEvent::Ime(..) => "Ime",
                WindowEvent::PointerMoved { .. } => "PointerMoved",
                WindowEvent::PointerEntered { .. } => "PointerEntered",
                WindowEvent::PointerLeft { .. } => "PointerLeft",
                WindowEvent::MouseWheel { .. } => "MouseWheel",
                WindowEvent::PointerButton { .. } => "PointerButton",
                WindowEvent::TouchpadPressure { .. } => "TouchpadPressure",
                WindowEvent::ScaleFactorChanged { .. } => "ScaleFactorChanged",
                WindowEvent::ThemeChanged(..) => "ThemeChanged",
                WindowEvent::Occluded(..) => "Occluded",
                WindowEvent::RedrawRequested => "RedrawRequested",
                WindowEvent::PinchGesture { .. } => "PinchGesture",
                WindowEvent::PanGesture { .. } => "PanGesture",
                WindowEvent::DoubleTapGesture { .. } => "DoubleTapGesture",
                WindowEvent::RotationGesture { .. } => "RotationGesture",
                WindowEvent::DragDropped { .. } => "DroppedFile",
                WindowEvent::DragEntered { .. } => "DragEntered",
                WindowEvent::DragLeft { .. } => "DragLeft",
                WindowEvent::DragPosition { .. } => "DragPosition",
                WindowEvent::DataTransferReceived { .. } => "DataTransferReceived",
                _ => "Other",
            };
            (name, Instant::now())
        });

        let event_scale = window_handle.window_state.effective_scale();

        let reduced = if window_handle.activation_clicks.admit(&event) {
            let now = window_handle.id.now();
            window_handle
                .event_reducer
                .reduce_at(event_scale, &event, now)
        } else {
            None
        };
        match reduced {
            Some(WindowEventTranslation::Keyboard(ke)) => {
                if let Some(key_event) = key_event_from_winit(ke, &event) {
                    window_handle.key_event(key_event)
                }
            }
            Some(WindowEventTranslation::Pointer(PointerEvent::Scroll(scroll))) => {
                if let WindowEvent::MouseWheel { phase, source, .. } = event {
                    let notch = (!window_handle.headless).then(Notch::of_system).flatten();
                    let wheel = PointerWheelEvent::of_winit(scroll, phase, source, notch);
                    window_handle.wheel(wheel);
                }
            }
            Some(WindowEventTranslation::Pointer(pe)) => {
                window_handle.pointer_event(pe);
            }
            None => {}
        }

        match event {
            WindowEvent::ActivationTokenDone { .. } => {}
            WindowEvent::SurfaceResized(size) => {
                window_handle.surface_resized(size);
            }
            WindowEvent::Moved(position) => {
                let position: LogicalPosition<f64> =
                    position.to_logical(window_handle.window_state.os_scale);
                let point = Point::new(position.x, position.y);
                window_handle.position(point);
            }
            WindowEvent::CloseRequested => {
                if let Some(handle) = self.window_handles.get_mut(&window_id) {
                    handle.event(crate::event::Event::Window(
                        crate::event::WindowEvent::CloseRequested,
                    ));
                }
            }
            WindowEvent::Destroyed => {
                self.close_window(window_id, event_loop);
            }
            WindowEvent::DragEntered { id, position } => {
                let offers_uri_list = event_loop
                    .data_transfer(id)
                    .is_ok_and(|transfer| transfer.has_type(&TypeHint::UriList));
                let steps = window_handle
                    .file_drag
                    .entered(id, position, offers_uri_list);
                apply_file_drag_steps(window_handle, event_loop, event_scale, steps);
            }
            WindowEvent::DragPosition { id, position, .. } => {
                let steps = window_handle.file_drag.moved(id, position);
                apply_file_drag_steps(window_handle, event_loop, event_scale, steps);
            }
            WindowEvent::DragDropped { id, .. } => {
                let steps = window_handle.file_drag.dropped(id);
                apply_file_drag_steps(window_handle, event_loop, event_scale, steps);
            }
            WindowEvent::DragLeft { id } => {
                let steps = window_handle.file_drag.left(id);
                apply_file_drag_steps(window_handle, event_loop, event_scale, steps);
            }
            WindowEvent::DataTransferReceived { id, value, .. } => {
                if value.type_().hint() == Some(TypeHint::UriList) {
                    let uris = match value.try_as_uris() {
                        Ok(uris) => Some(uris),
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => None,
                        Err(_) => Some(Vec::new()),
                    };
                    if let Some(uris) = uris {
                        let steps = window_handle.file_drag.uris_received(id, &uris);
                        apply_file_drag_steps(window_handle, event_loop, event_scale, steps);
                    }
                }
            }
            WindowEvent::Focused(focused) => {
                #[cfg(not(target_arch = "wasm32"))]
                if focused {
                    self.menu_bar.front = Some(window_id);
                }
                window_handle.focused(focused);
            }
            WindowEvent::KeyboardInput { .. } => {
                // already handled by the ui-events reducer
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                window_handle.modifiers_changed(
                    ui_events_winit::keyboard::from_winit_modifier_state(modifiers.state()),
                );
            }
            WindowEvent::Ime(ime) => {
                window_handle.ime(ime);
            }
            WindowEvent::MouseWheel { .. } => {}
            WindowEvent::PinchGesture { .. } => {}
            WindowEvent::TouchpadPressure { .. } => {}
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                window_handle.os_scale(scale_factor);
            }
            WindowEvent::ThemeChanged(theme) => {
                window_handle.set_theme(Some(theme), true);
            }
            WindowEvent::Occluded(occluded) => {
                window_handle.set_occluded(occluded);
            }
            WindowEvent::RedrawRequested => {
                window_handle.redraw_requested(self.clock.now());
            }
            WindowEvent::PanGesture { .. } => {}
            WindowEvent::DoubleTapGesture { .. } => {}
            WindowEvent::RotationGesture { .. } => {}
            WindowEvent::PointerMoved { .. } => {
                //already handled by the ui-events reducer
            }
            WindowEvent::PointerEntered {
                position,
                kind: PointerKind::Mouse,
                ..
            } => {
                let point: LogicalPosition<f64> = position.to_logical(event_scale);
                window_handle.pointer_entered(Point::new(point.x, point.y));
            }
            WindowEvent::PointerEntered { .. } => {}
            WindowEvent::PointerLeft { .. } => {
                //already handled by the ui-events reducer
            }
            WindowEvent::PointerButton { .. } => {
                //already handled by the ui-events reducer
            }
            _ => {}
        }

        if let Some((name, start)) = start {
            let end = Instant::now();

            if let Some(window_handle) = self.window_handles.get_mut(&window_id) {
                let profile = window_handle.profile.as_mut().unwrap();

                profile
                    .current
                    .events
                    .push(ProfileEvent { start, end, name });
            }
        }
        if !is_redraw {
            self.request_update();
        }
    }

    pub(crate) fn new_window(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        view_fn: Box<dyn FnOnce(WindowId) -> Box<dyn View>>,
        override_theme: Option<Theme>,
        config: WindowConfig,
    ) {
        self.open_window(
            event_loop,
            view_fn,
            override_theme,
            config,
            self.new_window_handle,
        );
    }

    pub(crate) fn open_window(
        &mut self,
        event_loop: &dyn ActiveEventLoop,
        view_fn: Box<dyn FnOnce(WindowId) -> Box<dyn View>>,
        override_theme: Option<Theme>,
        config: WindowConfig,
        new_handle: NewWindowHandle,
    ) {
        if Application::quit_asked() {
            return;
        }
        let window_attributes = window_attributes(&config, override_theme, self.config.activate);
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        let window_attributes =
            DesktopIdentity::of(&self.config, &config, !self.opened_a_window, || {
                event_loop.read_token_from_env()
            })
            .give_to(window_attributes, event_loop.is_wayland());
        #[cfg(target_os = "macos")]
        let movable = Moving::new(config.show_titlebar, config.mac_os_config.as_ref()).movable;
        let WindowConfig {
            transparent,
            apply_default_theme,
            mac_os_config,
            font_embolden,
            title,
            theme_override,
            ..
        } = config;

        let font_embolden = crate::platform::font_smoothing::font_embolden(font_embolden);

        let Ok(window) = event_loop.create_window(window_attributes) else {
            return;
        };
        #[cfg(target_os = "macos")]
        if let Some(movable) = movable {
            set_movable(&*window, movable);
        }
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        {
            self.opened_a_window = true;
        }
        #[cfg(target_os = "macos")]
        if let Some(mac) = &mac_os_config
            && let Some((x, y)) = mac.traffic_lights_offset
        {
            use raw_window_handle::HasWindowHandle;

            if let Ok(wh) = window.window_handle() {
                use raw_window_handle::RawWindowHandle;

                if let RawWindowHandle::AppKit(app_kit) = wh.as_raw() {
                    let _ = setup_traffic_light_constraints_all_pixels(&app_kit, x, y, 6.);
                }
            }
        }
        let accept_first_mouse = mac_os_config
            .as_ref()
            .and_then(|mac| mac.accepts_first_mouse)
            .unwrap_or(true);
        let window_id = window.id();
        let mut window_handle = new_handle(
            window,
            self.gpu_resources.clone(),
            self.config.wgpu_features,
            self.config.wgpu_backends,
            view_fn,
            transparent,
            apply_default_theme,
            font_embolden,
            title,
            theme_override.or(override_theme),
        );
        window_handle.activation_clicks = ActivationClicks::new(accept_first_mouse);
        window_handle.activate = self.config.activate;
        self.window_handles.insert(window_id, window_handle);
    }

    pub(crate) fn close_window(&mut self, window_id: WindowId, event_loop: &dyn ActiveEventLoop) {
        #[cfg(any(target_os = "macos", test))]
        if super::ENDED_BY_SYSTEM.get() {
            self.will_terminate();
        }
        let last = self.window_handles.len() == 1 && self.window_handles.contains_key(&window_id);
        if last && self.config.exit_on_close {
            self.will_terminate();
        }
        if let Some(handle) = self.window_handles.get_mut(&window_id) {
            #[cfg(not(feature = "skia"))]
            if self.gpu_resources.is_none()
                && let PaintState::PendingGpuResources { rx, .. } = &handle.paint_state
                && let Ok(Ok((gpu_resources, _))) = rx.try_recv()
            {
                self.gpu_resources = Some(gpu_resources);
            }
            handle.destroy();
        }
        self.window_handles.remove(&window_id);
        if self.window_handles.is_empty() && self.config.exit_on_close {
            event_loop.exit();
        }
    }

    /// The app's windows, in the order they were opened.
    pub(crate) fn windows(&self) -> Vec<WindowId> {
        crate::window::current::open_roots()
            .into_iter()
            .filter_map(crate::window::tracking::window_id_for_root)
            .filter(|window| self.window_handles.contains_key(window))
            .collect()
    }

    /// If the app is asked to quit, closes every window without asking its views, and ends the
    /// event loop.
    fn quit_if_asked(&mut self, event_loop: &dyn ActiveEventLoop) {
        if self.quitting || !Application::quit_asked() {
            return;
        }
        self.quitting = true;
        self.will_terminate();
        self.drop_requests();
        for window in self.windows() {
            self.close_window(window, event_loop);
        }
        self.drop_requests();
        event_loop.exit();
    }

    /// Drops what was asked of the app and is not done.
    fn drop_requests(&mut self) {
        self.timers.clear();
        self.pending_context_menus.clear();
        Application::clear_update_posted();
        // Outside the borrow, since what drops can ask for more.
        drop(APP_UPDATE_EVENTS.take());
    }

    fn capture_window(&mut self, window_id: WindowId) -> Option<Capture> {
        self.window_handles
            .get_mut(&window_id)
            .map(|handle| handle.capture())
    }

    pub(crate) fn serve_automation(&mut self, event_loop: &dyn ActiveEventLoop) {
        crate::automation::serve_app(&mut self.automation_windows(event_loop));
    }

    pub(crate) fn automation_windows<'a>(
        &'a mut self,
        event_loop: &'a dyn ActiveEventLoop,
    ) -> AppWindows<'a> {
        AppWindows {
            app: self,
            event_loop,
        }
    }

    #[cfg(test)]
    fn answer_settles(&mut self) {
        self.answer_settles_with(false);
    }

    /// Answers the parked settle requests whose window has no work left or whose bound has
    /// passed, with something asked of the app also pending if `update_queued`. Call it once the event
    /// loop has nothing else to do.
    pub(crate) fn answer_settles_with(&mut self, update_queued: bool) {
        use crate::settle::{PendingItem, PendingKind, SettleError};
        let now = Instant::now();
        let timers_now = self.clock.now();
        for parked in std::mem::take(&mut self.parked_settles) {
            let Some(window) = self.window_handles.get_mut(&parked.window) else {
                let _ = parked
                    .reply
                    .send(Err(crate::automation::AutomationError::NoWindow));
                continue;
            };
            let mut pending = Vec::new();
            if Runtime::has_pending_work() {
                pending.push(PendingItem::of(PendingKind::Effects));
            }
            if floem_reactive::deliveries::waiting() > 0 {
                pending.push(PendingItem::of(PendingKind::SentValues));
            }
            if update_queued || Application::events_queued() || window.has_pending_updates() {
                pending.push(PendingItem::of(PendingKind::Updates));
            }
            if self
                .timers
                .values()
                .any(|timer| timer.deadline <= timers_now)
            {
                pending.push(PendingItem::of(PendingKind::Timers));
            }
            pending.extend(crate::settle::guards_here());
            if pending.is_empty() {
                let _ = parked.reply.send(Ok(Ok(())));
            } else if now >= parked.deadline {
                let _ = parked.reply.send(Ok(Err(SettleError::Pending(pending))));
            } else {
                self.parked_settles.push(parked);
            }
        }
    }

    /// Call it once the event loop has nothing else to do.
    pub(crate) fn end_turn(&mut self) {
        for handle in self.window_handles.values_mut() {
            handle.end_turn();
        }
    }

    /// Decides whose menu the menu bar shows, and says whether it is another one than before.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn update_menu_bar(&mut self) -> bool {
        // The bar stays as it is while the app ends.
        if self.quitting {
            return false;
        }
        let open: Vec<_> = self
            .windows()
            .into_iter()
            .map(|id| OpenWindow {
                id,
                has_menu: self.window_handles[&id].window_menu.is_some(),
            })
            .collect();
        self.menu_bar.update(&open)
    }

    /// Puts in the menu bar what it is to show now.
    #[cfg(target_os = "macos")]
    pub(crate) fn show_menu_bar(&mut self) {
        let another = self.update_menu_bar();
        if let Bar::Window(id) = self.menu_bar.shown {
            if let Some(handle) = self.window_handles.get_mut(&id) {
                handle.show_menu_in_bar(another);
            }
        } else {
            self.menu_bar.install_own(another);
        }
    }

    pub(crate) fn idle(&mut self) {
        floem_reactive::deliveries::run();
        self.request_update();
    }

    pub(crate) fn request_update(&self) {
        Application::request_update();
    }

    pub(crate) fn handle_updates_for_all_windows_budgeted(
        &mut self,
        start: Instant,
        budget: Duration,
    ) -> bool {
        let mut any_work_remaining = false;

        for handle in self.window_handles.values_mut() {
            if handle.headless {
                handle.process_scheduled_updates();
            }
            let done = handle.process_update_budgeted(start, budget);
            if !done {
                any_work_remaining = true;
            }

            handle.paint_headless_frame_in_pump();
            handle.ask_for_frame(self.clock.now());
            if !handle.headless {
                handle.tick_if_due(self.clock.now());
            }
            if !done || start.elapsed() >= budget {
                any_work_remaining = true;
                break;
            }

            any_work_remaining |= handle.follow_applied_size();
            if start.elapsed() >= budget {
                any_work_remaining = true;
                break;
            }
        }

        any_work_remaining
    }

    /// Waits until the next timer or frame is due.
    pub(crate) fn update_control_flow(&mut self, event_loop: &dyn ActiveEventLoop) {
        let timers = self.timers.values().map(|timer| timer.deadline);
        let handles = self.window_handles.values();
        let frames = handles.filter_map(|handle| handle.next_tick());
        let due = timers.chain(frames).min();
        #[cfg(target_os = "windows")]
        if let Some(timer) = &mut self.wake_timer {
            // Later than winit's own wait, which is over before it wherever winit waits.
            timer.set(due.map(|due| due + Duration::from_millis(1)));
        }
        event_loop.set_control_flow(match due {
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        });
    }

    pub(crate) fn handle_timer(&mut self, event_loop: &dyn ActiveEventLoop) {
        #[cfg(target_os = "windows")]
        if let Some(timer) = &mut self.wake_timer {
            timer.set(None);
        }
        self.quit_if_asked(event_loop);
        let mut ran = run_due_timers(&mut self.timers, self.clock.now());
        if !self.quitting {
            for handle in self.window_handles.values_mut() {
                if !handle.headless {
                    ran |= handle.tick_if_due(self.clock.now());
                }
            }
        }
        if ran {
            self.request_update();
        }
        self.update_control_flow(event_loop);
    }

    /// Sends [`AppEvent::WillTerminate`] the first time floem is about to end its event loop.
    pub(crate) fn will_terminate(&mut self) {
        if !std::mem::replace(&mut self.will_terminate_sent, true) {
            self.app_event(AppEvent::WillTerminate);
        }
    }

    /// Calls the app's event listener with `event`.
    pub(crate) fn app_event(&self, event: AppEvent) {
        if let Some(action) = self.event_listener.as_ref() {
            outside_windows(|| Effect::batch(|| action(event)));
        }
    }

    pub(crate) fn flush_deferred_context_menus(&mut self) {
        let pending = std::mem::take(&mut self.pending_context_menus);
        for item in pending {
            if let Some(handle) = self.window_handles.get_mut(&item.window_id) {
                handle.show_context_menu(item.menu.0, item.pos);
            }
        }
    }
}

/// Runs the actions of the timers in `timers` due at `now`, and returns whether any was due.
pub(crate) fn run_due_timers(timers: &mut HashMap<Timer, PendingTimer>, now: Instant) -> bool {
    let mut due: Vec<_> = timers
        .values()
        .filter(|timer| timer.deadline <= now)
        .map(|timer| (timer.order(), timer.timer))
        .collect();
    due.sort_unstable_by_key(|(order, _)| *order);
    for &(_, id) in &due {
        if Application::quit_asked() {
            break;
        }
        let Some(timer) = timers.remove(&id) else {
            continue;
        };
        // One that ran before it can have cancelled it, which the app has yet to handle.
        if Application::will_cancel(id) {
            continue;
        }
        Effect::batch(|| (timer.action)());
    }
    !due.is_empty()
}

/// Builds a window's handle around the window winit made for it.
pub(crate) type NewWindowHandle = fn(
    Box<dyn winit::window::Window>,
    Option<GpuResources>,
    wgpu::Features,
    Option<wgpu::Backends>,
    Box<dyn FnOnce(WindowId) -> Box<dyn View>>,
    bool,
    bool,
    crate::text::FontEmbolden,
    String,
    Option<Theme>,
) -> WindowHandle;

/// What a window tells a Wayland or X11 desktop about the app it belongs to.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
#[derive(Debug, PartialEq)]
struct DesktopIdentity {
    app_id: Option<String>,
    /// Ends the launch the desktop is waiting on.
    launch_token: Option<ActivationToken>,
}

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
impl DesktopIdentity {
    /// `first` is whether the window is the app's first, and `launch_token` reads the token the
    /// app was launched with.
    fn of(
        app: &AppConfig,
        window: &WindowConfig,
        first: bool,
        launch_token: impl FnOnce() -> Option<ActivationToken>,
    ) -> Self {
        DesktopIdentity {
            app_id: window.app_id.clone().or_else(|| app.app_id.clone()),
            launch_token: (first && app.activate)
                .then(launch_token)
                .flatten()
                .filter(|token| !token.as_raw().is_empty()),
        }
    }

    fn give_to(
        self,
        attributes: winit::window::WindowAttributes,
        wayland: bool,
    ) -> winit::window::WindowAttributes {
        use winit::platform::{wayland::WindowAttributesWayland, x11::WindowAttributesX11};

        let DesktopIdentity {
            app_id,
            launch_token,
        } = self;
        if app_id.is_none() && launch_token.is_none() {
            return attributes;
        }
        // winit takes the attributes of one platform, and ignores another's.
        if wayland {
            let mut platform = WindowAttributesWayland::default();
            if let Some(id) = app_id {
                platform = platform.with_name(id.clone(), id);
            }
            if let Some(token) = launch_token {
                platform = platform.with_activation_token(token);
            }
            attributes.with_platform_attributes(Box::new(platform))
        } else {
            let mut platform = WindowAttributesX11::default();
            if let Some(id) = app_id {
                platform = platform.with_name(id.clone(), id);
            }
            if let Some(token) = launch_token {
                platform = platform.with_activation_token(token);
            }
            attributes.with_platform_attributes(Box::new(platform))
        }
    }
}

/// The winit attributes for a window made from `config`.
fn window_attributes(
    #[allow(unused_variables)] WindowConfig {
        size,
        min_size,
        max_size,
        position,
        show_titlebar,
        transparent,
        fullscreen,
        window_icon,
        title,
        enabled_buttons,
        resizable,
        undecorated,
        undecorated_shadow,
        window_level,
        theme_override,
        apply_default_theme,
        mac_os_config,
        windows_config,
        web_config,
        font_embolden,
        app_id,
    }: &WindowConfig,
    override_theme: Option<Theme>,
    activate: bool,
) -> winit::window::WindowAttributes {
    let logical_size = size.map(|size| LogicalSize::new(size.width, size.height));
    let logical_min_size = min_size.map(|size| LogicalSize::new(size.width, size.height));
    let logical_max_size = max_size.map(|size| LogicalSize::new(size.width, size.height));

    #[cfg(target_os = "macos")]
    let mut mac_attrs = winit::platform::macos::WindowAttributesMacOS::default();

    let mut window_attributes = winit::window::WindowAttributes::default()
        .with_visible(false)
        .with_active(activate)
        .with_title(title.clone())
        .with_decorations(!*undecorated)
        .with_transparent(*transparent)
        .with_fullscreen(fullscreen.clone())
        .with_window_level(*window_level)
        .with_window_icon(window_icon.clone())
        .with_resizable(*resizable)
        // .with_theme(*theme_override)
        .with_enabled_buttons(*enabled_buttons);
    if theme_override.is_none() {
        window_attributes = window_attributes.with_theme(override_theme);
    } else {
        window_attributes = window_attributes.with_theme(*theme_override);
    }

    #[cfg(target_arch = "wasm32")]
    {
        use wgpu::web_sys::wasm_bindgen::JsCast;

        let parent_id = web_config
            .as_ref()
            .expect("Specify an id for the canvas.")
            .canvas_id
            .clone();
        let doc = web_sys::window()
            .and_then(|win| win.document())
            .expect("Couldn't get document.");
        let canvas = doc
            .get_element_by_id(&parent_id)
            .expect("Couldn't get canvas by supplied id.");
        let canvas = canvas
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .expect("Element behind supplied id is not a canvas.");

        if let Some(size) = logical_size {
            canvas.set_width(size.width as u32);
            canvas.set_height(size.height as u32);
        }

        let web_attrs =
            winit::platform::web::WindowAttributesWeb::default().with_canvas(Some(canvas));
        window_attributes = window_attributes.with_platform_attributes(Box::new(web_attrs));
    };

    if let Some(Point { x, y }) = *position {
        window_attributes = window_attributes.with_position(LogicalPosition::new(x, y));
    }

    if let Some(logical_size) = logical_size {
        window_attributes = window_attributes.with_surface_size(logical_size);
    }
    if let Some(logical_min_size) = logical_min_size {
        window_attributes = window_attributes.with_min_surface_size(logical_min_size);
    }
    if let Some(logical_max_size) = logical_max_size {
        window_attributes = window_attributes.with_max_surface_size(logical_max_size);
    }

    #[cfg(not(target_os = "macos"))]
    if !show_titlebar {
        window_attributes = window_attributes.with_decorations(false);
    }

    #[cfg(target_os = "windows")]
    {
        use winit::platform::windows::WindowAttributesWindows;
        let mut win = WindowAttributesWindows::default()
            .with_undecorated_shadow(*undecorated_shadow)
            // It gives a page as 3 lines. `Notch` reads the setting.
            .with_use_system_scroll_speed(false)
            .with_taskbar_icon(window_icon.clone());
        if let Some(cfg) = windows_config {
            use crate::window::convert_to_win;
            win = win
                .with_title_background_color(convert_to_win(cfg.title_background_color))
                .with_border_color(convert_to_win(cfg.border_color))
                .with_skip_taskbar(cfg.skip_taskbar)
                .with_corner_preference(cfg.corner_preference.clone().into())
                .with_system_backdrop(cfg.system_backdrop.clone().into())
                .with_title_text_color(convert_to_win(cfg.title_text_color).unwrap_or_default());
        }
        window_attributes = window_attributes.with_platform_attributes(Box::new(win));
    }

    #[cfg(target_os = "macos")]
    {
        let moving = Moving::new(*show_titlebar, mac_os_config.as_ref());
        mac_attrs = mac_attrs.with_movable_by_window_background(moving.by_background);
    }

    #[cfg(target_os = "macos")]
    if !show_titlebar {
        mac_attrs = mac_attrs
            .with_title_hidden(true)
            .with_titlebar_transparent(true)
            .with_fullsize_content_view(true);
        // .with_traffic_lights_offset(11.0, 16.0);
    }

    #[cfg(target_os = "macos")]
    if let Some(mac) = mac_os_config {
        if let Some(val) = mac.titlebar_transparent {
            mac_attrs = mac_attrs.with_titlebar_transparent(val);
        }
        if let Some(val) = mac.titlebar_hidden {
            mac_attrs = mac_attrs.with_titlebar_hidden(val);
        }
        if let Some(val) = mac.title_hidden {
            mac_attrs = mac_attrs.with_title_hidden(val);
        }
        if let Some(val) = mac.full_size_content_view {
            mac_attrs = mac_attrs.with_fullsize_content_view(val);
        }
        if let Some(val) = mac.unified_titlebar {
            mac_attrs = mac_attrs.with_unified_titlebar(val);
        }
        if let Some(val) = mac.option_as_alt {
            mac_attrs = mac_attrs.with_option_as_alt(val.into());
        }
        if let Some(title) = &mac.tabbing_identifier {
            mac_attrs = mac_attrs.with_tabbing_identifier(title.as_str());
        }
        if let Some(disallow_hidpi) = mac.disallow_high_dpi {
            mac_attrs = mac_attrs.with_disallow_hidpi(disallow_hidpi);
        }
        if let Some(shadow) = mac.has_shadow {
            mac_attrs = mac_attrs.with_has_shadow(shadow);
        }
        if let Some(hide) = mac.titlebar_buttons_hidden {
            mac_attrs = mac_attrs.with_titlebar_buttons_hidden(hide)
        }
        if let Some(panel) = mac.panel {
            mac_attrs = mac_attrs.with_panel(panel);
        }
    }

    #[cfg(target_os = "macos")]
    {
        window_attributes = window_attributes.with_platform_attributes(Box::new(mac_attrs));
    }
    window_attributes
}

/// How the user can move a macOS window.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, PartialEq)]
struct Moving {
    /// At all, if that is not as macOS has it.
    movable: Option<bool>,
    by_background: bool,
}

#[cfg(any(target_os = "macos", test))]
impl Moving {
    fn new(show_titlebar: bool, mac: Option<&crate::window::MacOsWindowConfig>) -> Self {
        let hidden_titlebar = (!show_titlebar).then_some(false);
        Self {
            movable: mac.and_then(|mac| mac.movable).or(hidden_titlebar),
            by_background: mac
                .and_then(|mac| mac.movable_by_window_background)
                .unwrap_or(false),
        }
    }
}

/// winit has no attribute for it.
#[cfg(target_os = "macos")]
fn set_movable(window: &dyn winit::window::Window, movable: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = window.window_handle() else {
        return;
    };
    if let RawWindowHandle::AppKit(handle) = handle.as_raw() {
        // SAFETY: the handle borrows `window`, whose view lives as long as it, and winit gives it
        // on the main thread only.
        let view = unsafe { handle.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
        if let Some(window) = view.window() {
            window.setMovable(movable);
        }
    }
}

/// Sets up traffic light button constraints with precise pixel positioning.
///
/// # Parameters
/// - `leading_pixels`: Distance from left edge of title bar to close button
///   (typically 10.0 for standard macOS positioning)
/// - `top_pixels`: Distance from top edge of title bar to **top edge** of
///   buttons
/// - `button_spacing_pixels`: Spacing between traffic light buttons (typically
///   6.0 for native macOS appearance)
///
/// # Calculating `top_pixels` for vertical centering
/// Traffic light buttons are typically 13pt tall, so to center them:
/// `top_pixels = (top_bar_height - 13.0) / 2.0`
///
/// # Example for centering in a 30pt top bar
/// ```rust,ignore
/// // Standard horizontal position (10pt), centered vertically (8.5pt from top), standard spacing (6pt)
/// setup_traffic_light_constraints_all_pixels(view_handle, 10.0, 8.5, 6.0)?;
/// ```
///
/// # Common values
/// - Standard positioning: `(10.0, 8.0, 6.0)`
/// - Centered in 30pt bar: `(10.0, 8.5, 6.0)`
/// - Centered in 40pt bar: `(10.0, 13.5, 6.0)`
/// - Centered in 50pt bar: `(10.0, 18.5, 6.0)`
#[cfg(target_os = "macos")]
fn setup_traffic_light_constraints_all_pixels(
    view_handle: &raw_window_handle::AppKitWindowHandle,
    leading_pixels: f64,
    top_pixels: f64,
    button_spacing_pixels: f64,
) -> std::result::Result<(), Box<dyn std::error::Error>> {
    use {
        objc2_app_kit::{NSLayoutAttribute, NSLayoutConstraint, NSLayoutRelation, NSWindowButton},
        objc2_foundation::NSArray,
    };

    let ns_view = view_handle.ns_view.cast::<objc2_app_kit::NSView>();
    let ns_view = unsafe { &*ns_view.as_ptr() };
    let window = ns_view
        .window()
        .ok_or("View must be attached to a window")?;

    let close_button = window.standardWindowButton(NSWindowButton::CloseButton);
    let miniaturize_button = window.standardWindowButton(NSWindowButton::MiniaturizeButton);
    let zoom_button = window.standardWindowButton(NSWindowButton::ZoomButton);
    let title_bar_view = close_button
        .as_ref()
        .and_then(|button| unsafe { button.superview() })
        .ok_or("Could not find title bar container view")?;

    unsafe {
        // Set up close button with exact pixel positioning
        if let Some(close_btn) = &close_button {
            close_btn.setTranslatesAutoresizingMaskIntoConstraints(false);

            let leading = NSLayoutConstraint::constraintWithItem_attribute_relatedBy_toItem_attribute_multiplier_constant(
                close_btn,
                NSLayoutAttribute::Leading,
                NSLayoutRelation::Equal,
                Some(&title_bar_view),
                NSLayoutAttribute::Leading,
                1.0,
                leading_pixels,
            );

            let top = NSLayoutConstraint::constraintWithItem_attribute_relatedBy_toItem_attribute_multiplier_constant(
                close_btn,
                NSLayoutAttribute::Top,
                NSLayoutRelation::Equal,
                Some(&title_bar_view),
                NSLayoutAttribute::Top,
                1.0,
                top_pixels,
            );

            title_bar_view.addConstraints(&NSArray::from_slice(&[&*leading, &*top]));
        }

        // Set up other buttons with custom spacing
        if let (Some(mini_btn), Some(close_btn)) = (&miniaturize_button, &close_button) {
            mini_btn.setTranslatesAutoresizingMaskIntoConstraints(false);

            let leading = NSLayoutConstraint::constraintWithItem_attribute_relatedBy_toItem_attribute_multiplier_constant(
                mini_btn,
                NSLayoutAttribute::Leading,
                NSLayoutRelation::Equal,
                Some(close_btn),
                NSLayoutAttribute::Trailing,
                1.0,
                button_spacing_pixels,
            );

            let center_y = NSLayoutConstraint::constraintWithItem_attribute_relatedBy_toItem_attribute_multiplier_constant(
                mini_btn,
                NSLayoutAttribute::CenterY,
                NSLayoutRelation::Equal,
                Some(close_btn),
                NSLayoutAttribute::CenterY,
                1.0,
                0.0,
            );

            title_bar_view.addConstraints(&NSArray::from_slice(&[&*leading, &*center_y]));
        }

        if let (Some(zoom_btn), Some(mini_btn)) = (&zoom_button, &miniaturize_button) {
            zoom_btn.setTranslatesAutoresizingMaskIntoConstraints(false);

            let leading = NSLayoutConstraint::constraintWithItem_attribute_relatedBy_toItem_attribute_multiplier_constant(
                zoom_btn,
                NSLayoutAttribute::Leading,
                NSLayoutRelation::Equal,
                Some(mini_btn),
                NSLayoutAttribute::Trailing,
                1.0,
                button_spacing_pixels,
            );

            let center_y = NSLayoutConstraint::constraintWithItem_attribute_relatedBy_toItem_attribute_multiplier_constant(
                zoom_btn,
                NSLayoutAttribute::CenterY,
                NSLayoutRelation::Equal,
                Some(mini_btn),
                NSLayoutAttribute::CenterY,
                1.0,
                0.0,
            );

            title_bar_view.addConstraints(&NSArray::from_slice(&[&*leading, &*center_y]));
        }
    }

    Ok(())
}

fn apply_file_drag_steps(
    window_handle: &mut WindowHandle,
    event_loop: &dyn ActiveEventLoop,
    scale: f64,
    steps: Vec<FileDragStep>,
) {
    let logical = |position: PhysicalPosition<f64>| {
        let position = position.to_logical::<f64>(scale);
        Point::new(position.x, position.y)
    };
    for step in steps {
        match step {
            FileDragStep::ValidActions(id, actions) => {
                let _ = event_loop.set_valid_dnd_actions(id, &actions);
            }
            FileDragStep::FetchUriList(id) => {
                let _ = event_loop.fetch_data_transfer(id, &TypeHint::UriList);
            }
            FileDragStep::Enter { paths, position } => {
                window_handle.file_drag_start(paths, logical(position));
            }
            FileDragStep::Move(position) => window_handle.file_drag_move(logical(position)),
            FileDragStep::Leave => window_handle.file_drag_end(),
            FileDragStep::Drop { paths, position } => {
                window_handle.file_drag_dropped(FileDragEvent::Drop(FileDragDropEvent {
                    paths: paths.into(),
                    position: logical(position),
                }));
            }
        }
    }
}

/// What a window waiting for the GPU received: its resources, or `None` when it has none.
#[cfg(not(feature = "skia"))]
fn received_gpu_resources<G, R: std::fmt::Debug + std::fmt::Display>(
    received: Result<Result<G, floem_renderer::gpu_resources::GpuResourceError>, R>,
) -> Option<G> {
    match received {
        Ok(Ok(resources)) => Some(resources),
        Ok(Err(err)) => {
            eprintln!("[Floem] No GPU resources, painting on the CPU: {err}");
            None
        }
        Err(err) => {
            eprintln!(
                "[Floem] The GPU resource request ended without a result, painting on the CPU: {err}"
            );
            None
        }
    }
}

#[cfg(all(test, not(feature = "skia")))]
mod tests {
    use floem_renderer::gpu_resources::GpuResourceError;

    use super::received_gpu_resources;

    #[test]
    fn received_gpu_resources_are_used() {
        assert_eq!(received_gpu_resources::<_, String>(Ok(Ok(7))), Some(7));
    }

    #[test]
    fn a_gpu_resource_error_leaves_the_window_without_gpu_resources() {
        let received: Result<Result<(), _>, String> =
            Ok(Err(GpuResourceError::AdapterNotFoundError));
        assert_eq!(received_gpu_resources(received), None);
    }

    #[test]
    fn a_dropped_gpu_request_leaves_the_window_without_gpu_resources() {
        let received: Result<Result<(), GpuResourceError>, String> = Err("disconnected".into());
        assert_eq!(received_gpu_resources(received), None);
    }
}

/// floem's key event for a winit keyboard input that `reduce` turned into `ke`, or `None` for a
/// synthetic one.
pub(crate) fn key_event_from_winit(
    ke: ui_events::keyboard::KeyboardEvent,
    event: &WindowEvent,
) -> Option<crate::event::KeyEvent> {
    match event {
        WindowEvent::KeyboardInput {
            event,
            is_synthetic: false,
            ..
        } => Some(crate::event::KeyEvent {
            event: ke,
            key_without_modifiers: ui_events_winit::keyboard::from_winit_key(
                event.key_without_modifiers.clone(),
            ),
            dead_char: match event.logical_key {
                winit::keyboard::Key::Dead(c) => c,
                _ => None,
            },
        }),
        _ => None,
    }
}

#[cfg(test)]
mod key_tests {
    use ui_events::keyboard::{Key, Modifiers, NamedKey};
    use ui_events_winit::{WindowEventReducer, WindowEventTranslation};
    use winit::event::{
        ElementState, KeyEvent as WinitKeyEvent, Modifiers as WinitModifiers, WindowEvent,
    };
    use winit::keyboard::{
        Key as WinitKey, KeyCode, KeyLocation, ModifiersKeys, ModifiersState,
        NamedKey as WinitNamedKey, NativeKey, PhysicalKey,
    };

    use super::key_event_from_winit;
    use crate::event::KeyEvent;

    /// Runs a press through floem's conversion after Ctrl and Shift go down.
    fn convert(logical_key: WinitKey, key_without_modifiers: WinitKey, code: KeyCode) -> KeyEvent {
        let mut reducer = WindowEventReducer::default();
        let mods = WinitModifiers::new(
            ModifiersState::CONTROL | ModifiersState::SHIFT,
            ModifiersKeys::empty(),
        );
        assert!(
            reducer
                .reduce(1.0, &WindowEvent::ModifiersChanged(mods))
                .is_none()
        );
        let event = WindowEvent::KeyboardInput {
            device_id: None,
            event: WinitKeyEvent {
                physical_key: PhysicalKey::Code(code),
                logical_key,
                text: None,
                location: KeyLocation::Standard,
                state: ElementState::Pressed,
                repeat: false,
                text_with_all_modifiers: None,
                key_without_modifiers,
            },
            is_synthetic: false,
        };
        let Some(WindowEventTranslation::Keyboard(ke)) = reducer.reduce(1.0, &event) else {
            panic!("a keyboard input reduces to a keyboard event");
        };
        key_event_from_winit(ke, &event).expect("a real key press is delivered")
    }

    #[test]
    fn a_shifted_character_keeps_the_key_it_was_typed_on() {
        let key = convert(
            WinitKey::Character("@".into()),
            WinitKey::Character("2".into()),
            KeyCode::Digit2,
        );
        assert_eq!(key.key, Key::Character("@".into()));
        assert_eq!(key.key_without_modifiers, Key::Character("2".into()));
        assert_eq!(key.modifiers, Modifiers::CONTROL | Modifiers::SHIFT);
    }

    #[test]
    fn a_dead_key_keeps_the_character_of_its_key() {
        let key = convert(
            WinitKey::Dead(Some('^')),
            WinitKey::Character("^".into()),
            KeyCode::BracketLeft,
        );
        assert_eq!(key.key, Key::Named(NamedKey::Dead));
        assert_eq!(key.key_without_modifiers, Key::Character("^".into()));
    }

    #[test]
    fn a_dead_key_carries_its_character() {
        let dead = convert(
            WinitKey::Dead(Some('^')),
            WinitKey::Unidentified(NativeKey::Xkb(0xFE52)),
            KeyCode::Backquote,
        );
        assert_eq!(dead.key, Key::Named(NamedKey::Dead));
        assert_eq!(dead.dead_char, Some('^'));
        let no_char = convert(
            WinitKey::Dead(None),
            WinitKey::Unidentified(NativeKey::Xkb(0xFE52)),
            KeyCode::Backquote,
        );
        assert_eq!(no_char.dead_char, None);
        let character = convert(
            WinitKey::Character("e".into()),
            WinitKey::Character("e".into()),
            KeyCode::KeyE,
        );
        assert_eq!(character.dead_char, None);
    }

    /// Dead key presses winit 0.31.0-beta.5 reported on X11 under Xvfb: layout and case, the
    /// physical key, the dead key's character and the key without modifiers.
    #[test]
    fn the_probed_dead_presses_carry_their_characters() {
        let unidentified = |keysym| WinitKey::Unidentified(NativeKey::Xkb(keysym));
        for (case, code, dead, own) in [
            (
                "de Backquote",
                KeyCode::Backquote,
                '^',
                unidentified(0xFE52),
            ),
            (
                "fr Shift+BracketLeft",
                KeyCode::BracketLeft,
                '¨',
                unidentified(0xFE52),
            ),
            ("us_intl Quote", KeyCode::Quote, '´', unidentified(0xFE51)),
            (
                "us_intl Shift+Digit6",
                KeyCode::Digit6,
                '^',
                WinitKey::Character("6".into()),
            ),
            (
                "de AltGr+J",
                KeyCode::KeyJ,
                '\u{323}',
                WinitKey::Character("j".into()),
            ),
        ] {
            let key = convert(WinitKey::Dead(Some(dead)), own.clone(), code);
            assert_eq!(key.key, Key::Named(NamedKey::Dead), "{case}");
            assert_eq!(key.dead_char, Some(dead), "{case}");
            assert_eq!(
                key.key_without_modifiers,
                ui_events_winit::keyboard::from_winit_key(own),
                "{case}"
            );
        }
    }

    #[test]
    fn a_named_key_is_the_same_without_modifiers() {
        let enter = WinitKey::Named(WinitNamedKey::Enter);
        let key = convert(enter.clone(), enter, KeyCode::Enter);
        assert_eq!(key.key, Key::Named(NamedKey::Enter));
        assert_eq!(key.key_without_modifiers, Key::Named(NamedKey::Enter));
    }
}

#[cfg(test)]
mod window_attribute_tests {
    use super::window_attributes;
    use crate::window::WindowConfig;

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_hidden_titlebar_is_a_window_without_decorations() {
        let attrs = window_attributes(&WindowConfig::default().show_titlebar(false), None, true);
        assert!(!attrs.decorations);
    }

    #[test]
    fn a_macos_window_moves_as_each_setting_says() {
        use super::Moving;
        use crate::window::MacOsWindowConfig;
        let asked = [None, Some(true), Some(false)];
        for show_titlebar in [true, false] {
            let unless_asked = if show_titlebar { None } else { Some(false) };
            let plain = Moving {
                movable: unless_asked,
                by_background: false,
            };
            assert_eq!(Moving::new(show_titlebar, None), plain);
            for movable in asked {
                for movable_by_window_background in asked {
                    let config = MacOsWindowConfig {
                        movable,
                        movable_by_window_background,
                        ..Default::default()
                    };
                    let expected = Moving {
                        movable: movable.or(unless_asked),
                        by_background: movable_by_window_background == Some(true),
                    };
                    let what = format!("titlebar {show_titlebar}, {config:?}");
                    assert_eq!(
                        Moving::new(show_titlebar, Some(&config)),
                        expected,
                        "{what}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_window_is_built_active_only_when_the_app_activates() {
        assert!(window_attributes(&WindowConfig::default(), None, true).active);
        assert!(!window_attributes(&WindowConfig::default(), None, false).active);
    }

    #[cfg(target_os = "macos")]
    mod macos {
        use winit::platform::macos::WindowAttributesMacOS;

        use super::{WindowConfig, window_attributes};

        /// The macOS attributes winit builds the window with: its defaults when floem attaches
        /// none.
        fn macos_attributes(config: WindowConfig) -> WindowAttributesMacOS {
            window_attributes(&config, None, true)
                .platform
                .as_ref()
                .map(|platform| {
                    platform
                        .cast_ref::<WindowAttributesMacOS>()
                        .expect("the platform attributes are macOS attributes")
                        .clone()
                })
                .unwrap_or_default()
        }

        fn hidden_titlebar() -> WindowAttributesMacOS {
            WindowAttributesMacOS::default()
                .with_title_hidden(true)
                .with_titlebar_transparent(true)
                .with_fullsize_content_view(true)
        }

        #[test]
        fn a_hidden_titlebar_without_a_macos_config_reaches_the_window() {
            let attrs = macos_attributes(WindowConfig::default().show_titlebar(false));
            assert_eq!(attrs, hidden_titlebar());
        }

        #[test]
        fn a_macos_config_field_overrides_the_hidden_titlebar() {
            let attrs = macos_attributes(
                WindowConfig::default()
                    .show_titlebar(false)
                    .mac_os_config(|mac| mac.transparent_title_bar(false)),
            );
            assert_eq!(attrs, hidden_titlebar().with_titlebar_transparent(false));
        }

        #[test]
        fn a_window_asked_to_be_a_panel_is_one() {
            for panel in [true, false] {
                let attrs =
                    macos_attributes(WindowConfig::default().mac_os_config(|mac| mac.panel(panel)));
                assert_eq!(attrs, WindowAttributesMacOS::default().with_panel(panel));
            }
        }

        #[test]
        fn a_default_window_gets_the_winit_defaults() {
            let attrs = macos_attributes(WindowConfig::default());
            assert_eq!(attrs, WindowAttributesMacOS::default());
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_windows_setting_reaches_the_window() {
        use peniko::color::palette::css;
        use winit::platform::windows::{
            BackdropType, Color, CornerPreference, WindowAttributesWindows,
        };

        use crate::window::{WindowsBackdropType, WindowsCornerPreference, WindowsWindowConfig};

        // winit gives no way to read or compare them but their `Debug`.
        fn attributes(set: fn(WindowsWindowConfig) -> WindowsWindowConfig) -> String {
            let attrs = window_attributes(&WindowConfig::default().windows_config(set), None, true);
            let platform = attrs.platform.as_ref().expect("Windows attributes");
            format!(
                "{:?}",
                platform.cast_ref::<WindowAttributesWindows>().unwrap()
            )
        }
        fn with(set: fn(WindowAttributesWindows) -> WindowAttributesWindows) -> String {
            let floems = WindowAttributesWindows::default()
                .with_undecorated_shadow(false)
                .with_use_system_scroll_speed(false)
                .with_title_background_color(None)
                .with_border_color(None)
                .with_corner_preference(CornerPreference::Default)
                .with_system_backdrop(BackdropType::Auto)
                .with_title_text_color(Color::default());
            format!("{:?}", set(floems))
        }
        assert_eq!(attributes(|c| c), with(|w| w));
        assert_eq!(
            attributes(|c| c.skip_taskbar(true)),
            with(|w| w.with_skip_taskbar(true))
        );
        assert_eq!(
            attributes(|c| c.corner_preference(WindowsCornerPreference::Round)),
            with(|w| w.with_corner_preference(CornerPreference::Round))
        );
        assert_eq!(
            attributes(|c| c.system_backdrop(WindowsBackdropType::MainWindow)),
            with(|w| w.with_system_backdrop(BackdropType::MainWindow))
        );
        assert_eq!(
            attributes(|c| c.border_color(css::RED)),
            with(|w| w.with_border_color(Some(Color::from_rgb(255, 0, 0))))
        );
        assert_eq!(
            attributes(|c| c.title_background_color(css::RED)),
            with(|w| w.with_title_background_color(Some(Color::from_rgb(255, 0, 0))))
        );
        assert_eq!(
            attributes(|c| c.title_text_color(css::RED)),
            with(|w| w.with_title_text_color(Color::from_rgb(255, 0, 0)))
        );
    }
}

#[cfg(test)]
mod app_window_tests {
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use floem_renderer::gpu_resources::GpuResources;
    use peniko::kurbo::Size;
    use winit::cursor::{CustomCursor, CustomCursorSource};
    use winit::error::{CreateWindowError, CustomCursorError};
    use winit::event_loop::{
        ActiveEventLoop, ControlFlow, DeviceEvents, EventLoopProxy, OwnedDisplayHandle,
    };
    use winit::monitor::MonitorHandle;
    use winit::window::{Theme, Window, WindowAttributes, WindowId};

    use super::ApplicationHandle;
    use crate::app::AppConfig;
    use crate::view::{IntoView, View, ViewId};
    use crate::views::Empty;
    use crate::window::{MockWindow, WindowConfig, handle::WindowHandle};

    /// Makes mock windows and records whether each was asked to be active.
    #[derive(Debug, Default)]
    struct FakeEventLoop {
        active: RefCell<Vec<bool>>,
        focus_requests: Arc<AtomicUsize>,
    }

    impl ActiveEventLoop for FakeEventLoop {
        fn create_window(
            &self,
            attributes: WindowAttributes,
        ) -> Result<Box<dyn Window>, CreateWindowError> {
            self.active.borrow_mut().push(attributes.active);
            Ok(Box::new(MockWindow::counting_focus_requests(
                self.focus_requests.clone(),
            )))
        }
        fn create_proxy(&self) -> EventLoopProxy {
            unimplemented!()
        }
        fn create_custom_cursor(
            &self,
            _: CustomCursorSource,
        ) -> Result<CustomCursor, CustomCursorError> {
            unimplemented!()
        }
        fn available_monitors(&self) -> Box<dyn Iterator<Item = MonitorHandle>> {
            unimplemented!()
        }
        fn primary_monitor(&self) -> Option<MonitorHandle> {
            unimplemented!()
        }
        fn listen_device_events(&self, _: DeviceEvents) {
            unimplemented!()
        }
        fn system_theme(&self) -> Option<Theme> {
            unimplemented!()
        }
        fn set_control_flow(&self, _: ControlFlow) {
            unimplemented!()
        }
        fn control_flow(&self) -> ControlFlow {
            unimplemented!()
        }
        fn exit(&self) {
            unimplemented!()
        }
        fn exiting(&self) -> bool {
            unimplemented!()
        }
        fn owned_display_handle(&self) -> OwnedDisplayHandle {
            unimplemented!()
        }
        fn rwh_06_handle(&self) -> &dyn raw_window_handle::HasDisplayHandle {
            unimplemented!()
        }
    }

    /// A handle with no GPU set-up: a mock window's raw handle must never reach wgpu.
    #[allow(clippy::too_many_arguments)]
    fn headless_handle(
        window: Box<dyn Window>,
        _: Option<GpuResources>,
        _: wgpu::Features,
        _: Option<wgpu::Backends>,
        view_fn: Box<dyn FnOnce(WindowId) -> Box<dyn View>>,
        _: bool,
        _: bool,
        _: crate::text::FontEmbolden,
        _: String,
        _: Option<Theme>,
    ) -> WindowHandle {
        let root = ViewId::new_root();
        crate::window::current::set_current_root(root);
        let view = view_fn(window.id());
        let mut handle = WindowHandle::new_headless(root, view, Size::new(800.0, 600.0), 1.0);
        handle.window = Arc::from(window);
        handle
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[test]
    fn a_window_has_its_own_app_id_or_the_apps_and_the_first_one_the_launchers_token() {
        use super::DesktopIdentity;
        use winit::window::ActivationToken;

        let token = |raw: &str| Some(ActivationToken::from_raw(raw.to_string()));
        for (app_id, window_id, expected) in [
            (None, None, None),
            (Some("app"), None, Some("app")),
            (None, Some("window"), Some("window")),
            (Some("app"), Some("window"), Some("window")),
        ] {
            for first in [true, false] {
                for activate in [true, false] {
                    for launched_with in [None, Some(""), Some("launch")] {
                        let mut app = AppConfig::default().activate(activate);
                        app.app_id = app_id.map(str::to_string);
                        let window = WindowConfig {
                            app_id: window_id.map(str::to_string),
                            ..WindowConfig::default()
                        };
                        let given = DesktopIdentity::of(&app, &window, first, || {
                            launched_with.and_then(token)
                        });
                        let takes = first && activate && launched_with == Some("launch");
                        let expected = DesktopIdentity {
                            app_id: expected.map(str::to_string),
                            launch_token: takes.then(|| token("launch")).flatten(),
                        };
                        assert_eq!(
                            given, expected,
                            "app {app_id:?}, window {window_id:?}, first {first}, \
                             activate {activate}, launched with {launched_with:?}"
                        );
                    }
                }
            }
        }
    }

    /// Opens a window in an app made from `config` and asks it for focus. Returns whether winit
    /// was asked to make each window active, and how many focus requests reached a window.
    fn open_and_request_focus(config: AppConfig) -> (Vec<bool>, usize) {
        let event_loop = FakeEventLoop::default();
        let mut app = ApplicationHandle::new(config);
        app.open_window(
            &event_loop,
            Box::new(|_| Empty::new().into_any()),
            None,
            WindowConfig::default(),
            headless_handle,
        );
        let handle = app
            .window_handles
            .values_mut()
            .next()
            .expect("a window opened");
        crate::Window::current().focus();
        handle.process_update_messages();
        (
            event_loop.active.take(),
            event_loop.focus_requests.load(Ordering::SeqCst),
        )
    }

    #[test]
    fn an_app_that_activates_opens_an_active_window_that_takes_focus_requests() {
        assert_eq!(
            open_and_request_focus(AppConfig::default()),
            (vec![true], 1)
        );
    }

    #[test]
    fn an_app_that_does_not_activate_opens_an_inactive_window_that_ignores_focus_requests() {
        assert_eq!(
            open_and_request_focus(AppConfig::default().activate(false)),
            (vec![false], 0)
        );
    }

    #[test]
    fn a_parked_settle_replies_once_its_window_is_idle_or_its_bound_has_passed() {
        use crate::settle::{PendingKind, PendingWork, SettleError};
        use floem_reactive::{SignalGet, SignalUpdate};
        use futures::channel::oneshot;
        use std::time::Duration;

        let event_loop = FakeEventLoop::default();
        let mut app = ApplicationHandle::new(AppConfig::default());
        app.open_window(
            &event_loop,
            Box::new(|_| Empty::new().into_any()),
            None,
            WindowConfig::default(),
            headless_handle,
        );
        let (&window, handle) = app.window_handles.iter_mut().next().unwrap();
        handle.process_scheduled_updates();
        handle.process_update_no_paint();
        let settle = |app: &mut ApplicationHandle, bound| {
            let (reply, replied) = oneshot::channel();
            crate::automation::AutomationWindows::settle(
                &mut app.automation_windows(&event_loop),
                window,
                bound,
                reply,
            );
            replied
        };

        let handle = app.window_handles.get_mut(&window).unwrap();
        handle.frame_actions.push(crate::timer::FrameAction {
            timer: crate::Timer::new(),
            action: Box::new(|| {}),
        });
        let guard = PendingWork::current().guard("loading");
        let mut replied = settle(&mut app, Duration::from_secs(60));
        app.answer_settles();
        assert!(
            matches!(replied.try_recv(), Ok(None)),
            "replied while a guard lived"
        );
        drop(guard);
        app.answer_settles();
        assert!(matches!(replied.try_recv(), Ok(Some(Ok(Ok(()))))));

        let handle = app.window_handles.get_mut(&window).unwrap();
        handle.id.request_layout();
        assert!(handle.has_pending_updates(), "a layout is left pending");
        let mut replied = settle(&mut app, Duration::from_secs(60));
        app.answer_settles();
        assert!(
            matches!(replied.try_recv(), Ok(None)),
            "replied while a layout was pending"
        );
        let handle = app.window_handles.get_mut(&window).unwrap();
        handle.process_update_no_paint();
        app.answer_settles();
        assert!(matches!(replied.try_recv(), Ok(Some(Ok(Ok(()))))));

        let mut replied = settle(&mut app, Duration::from_secs(60));
        let effect_runs = std::rc::Rc::new(std::cell::Cell::new(0));
        let written = floem_reactive::RwSignal::new(0);
        floem_reactive::Effect::new({
            let effect_runs = effect_runs.clone();
            move |_| {
                written.get();
                effect_runs.set(effect_runs.get() + 1);
            }
        });
        floem_reactive::Effect::batch(|| {
            written.set(1);
            app.answer_settles();
        });
        assert!(
            matches!(replied.try_recv(), Ok(None)),
            "replied while an effect was queued"
        );
        assert_eq!(effect_runs.get(), 2, "the batch ran the effect at its end");
        app.answer_settles();
        assert!(matches!(replied.try_recv(), Ok(Some(Ok(Ok(()))))));

        let _guard = PendingWork::current().guard("never done");
        let mut replied = settle(&mut app, Duration::ZERO);
        app.answer_settles();
        let Ok(Some(Ok(Err(SettleError::Pending(items))))) = replied.try_recv() else {
            panic!("the settle did not fail past its bound");
        };
        let kinds: Vec<_> = items
            .iter()
            .map(|item| (item.kind, item.label.as_deref()))
            .collect();
        assert_eq!(kinds, [(PendingKind::Guard, Some("never done"))]);
    }
}

pub(crate) struct AppWindows<'a> {
    app: &'a mut ApplicationHandle,
    event_loop: &'a dyn ActiveEventLoop,
}

impl crate::automation::AutomationWindows for AppWindows<'_> {
    fn ids(&self) -> Vec<WindowId> {
        self.app.window_handles.keys().copied().collect()
    }

    fn window(&mut self, id: WindowId) -> Option<&mut WindowHandle> {
        self.app.window_handles.get_mut(&id)
    }

    fn window_event(&mut self, id: WindowId, event: WindowEvent) {
        self.app.handle_window_event(id, event, self.event_loop);
    }

    fn run_app_updates(&mut self) {
        self.app.handle_update_event(self.event_loop);
    }

    fn settle(
        &mut self,
        id: WindowId,
        bound: Duration,
        reply: crate::automation::Reply<Result<(), crate::settle::SettleError>>,
    ) {
        if self
            .app
            .window_handles
            .get(&id)
            .is_some_and(|window| window.headless)
        {
            self.app.request_update();
        }
        self.app.parked_settles.push(ParkedSettle {
            window: id,
            deadline: Instant::now() + bound,
            reply,
        });
        #[cfg(not(target_arch = "wasm32"))]
        {
            let app_thread = std::thread::current().id();
            std::thread::spawn(move || {
                std::thread::sleep(bound);
                Application::send_proxy_event_to(app_thread, UserEvent::Idle);
            });
        }
    }

    fn run_updates(&mut self, id: WindowId) {
        if let Some(handle) = self.app.window_handles.get_mut(&id) {
            handle.process_scheduled_updates();
            handle.process_update();
            handle.paint_headless_frame_in_pump();
        }
        // The request may have changed other windows.
        self.app.request_update();
    }
}

#[cfg(test)]
mod callback_tests {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};

    use super::{ApplicationHandle, Instant, run_due_timers};
    use crate::AppEvent;
    use crate::app::AppConfig;
    use crate::timer::{PendingTimer, Timer};

    /// The pairs an effect reading `a` and `b` saw, in order.
    fn seen(a: RwSignal<u32>, b: RwSignal<u32>) -> Rc<RefCell<Vec<(u32, u32)>>> {
        let log = Rc::new(RefCell::new(Vec::new()));
        let l = log.clone();
        Effect::new(move |_| l.borrow_mut().push((a.get(), b.get())));
        log
    }

    fn write_both(a: RwSignal<u32>, b: RwSignal<u32>) {
        a.set(1);
        b.set(1);
    }

    #[test]
    fn a_timers_writes_rerun_an_effect_once_with_both() {
        let (a, b) = (RwSignal::new(0), RwSignal::new(0));
        let log = seen(a, b);
        let now = Instant::now();
        let timer = Timer::new();
        let mut timers = HashMap::from([(
            timer,
            PendingTimer {
                timer,
                action: Box::new(move || write_both(a, b)),
                deadline: now,
            },
        )]);
        assert!(run_due_timers(&mut timers, now), "the timer is due");
        assert_eq!(*log.borrow(), [(0, 0), (1, 1)]);
    }

    #[test]
    fn the_app_event_listeners_writes_rerun_an_effect_once_with_both() {
        let (a, b) = (RwSignal::new(0), RwSignal::new(0));
        let log = seen(a, b);
        let mut handle = ApplicationHandle::new(AppConfig::default());
        handle.event_listener = Some(Box::new(move |_| write_both(a, b)));
        handle.app_event(AppEvent::WillTerminate);
        assert_eq!(*log.borrow(), [(0, 0), (1, 1)]);
    }
}
