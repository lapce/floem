//! Mock Window implementation for headless testing.
//!
//! This module provides a mock implementation of `winit::window::Window` that can be used
//! for testing WindowHandle without creating a real window.

use std::fmt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};
use winit::cursor::Cursor;
use winit::dpi::{PhysicalInsets, PhysicalPosition, PhysicalSize, Position, Size};
use winit::error::RequestError;
use winit::event::WindowEvent;
use winit::icon::Icon;
use winit::monitor::{Fullscreen, MonitorHandle};
use winit::window::{
    CursorGrabMode, ImeCapabilities, ImeRequest, ImeRequestError, ResizeDirection, Theme,
    UserAttentionType, Window, WindowButtons, WindowId, WindowLevel,
};

/// Counter for generating unique window IDs.
static WINDOW_ID_COUNTER: AtomicUsize = AtomicUsize::new(1);

/// A mock window implementation for headless testing.
///
/// This struct implements the `winit::window::Window` trait with stub implementations
/// that are suitable for testing without a real window system.
pub struct MockWindow {
    id: WindowId,
    scale_factor: Mutex<f64>,
    surface_size: Mutex<PhysicalSize<u32>>,
    title: Mutex<String>,
    visible: AtomicBool,
    maximized: bool,
    minimized: AtomicBool,
    resizable: bool,
    decorated: bool,
    theme: Option<Theme>,
    has_focus: bool,
    #[cfg(test)]
    ime_cursor_area: bool,
    /// Whether an input method is on, in a window that has one.
    #[cfg(test)]
    ime: Option<AtomicBool>,
    #[cfg(test)]
    dead_key_resets: AtomicUsize,
    #[cfg(test)]
    focus_requests: std::sync::Arc<AtomicUsize>,
    #[cfg(test)]
    asked_positions: Mutex<Vec<Position>>,
    #[cfg(test)]
    told: Mutex<Vec<String>>,
    #[cfg(test)]
    redraws: AtomicUsize,
    #[cfg(test)]
    pub(crate) monitor: Mutex<Option<MonitorHandle>>,
    /// How far the frame reaches past the content.
    #[cfg(test)]
    frame: Mutex<PhysicalInsets<u32>>,
    /// A handle of the web is a number, so nothing can follow it.
    #[cfg(test)]
    pub(crate) web_handle: Option<WebHandle>,
}

impl MockWindow {
    /// Create a new mock window with default settings.
    pub fn new() -> Self {
        let id = WindowId::from_raw(WINDOW_ID_COUNTER.fetch_add(1, Ordering::SeqCst));
        Self {
            id,
            scale_factor: Mutex::new(1.0),
            surface_size: Mutex::new(PhysicalSize::new(800, 600)),
            title: Mutex::new(String::new()),
            visible: AtomicBool::new(true),
            maximized: false,
            minimized: AtomicBool::new(false),
            resizable: true,
            decorated: true,
            theme: None,
            has_focus: true,
            #[cfg(test)]
            ime_cursor_area: false,
            #[cfg(test)]
            ime: None,
            #[cfg(test)]
            dead_key_resets: AtomicUsize::new(0),
            #[cfg(test)]
            focus_requests: Default::default(),
            #[cfg(test)]
            asked_positions: Default::default(),
            #[cfg(test)]
            told: Default::default(),
            #[cfg(test)]
            redraws: AtomicUsize::new(0),
            #[cfg(test)]
            monitor: Mutex::new(None),
            #[cfg(test)]
            frame: Default::default(),
            #[cfg(test)]
            web_handle: None,
        }
    }

    /// The window with the title it opens with.
    pub(crate) fn with_title(self, title: String) -> Self {
        Self {
            title: Mutex::new(title),
            ..self
        }
    }

    /// A window that reports the IME cursor-area capability and still refuses every request.
    #[cfg(test)]
    pub(crate) fn with_ime_cursor_area_refused() -> Self {
        Self {
            ime_cursor_area: true,
            ..Self::new()
        }
    }

    /// A window with an input method that is off, and has a place for its window only while on.
    #[cfg(test)]
    pub(crate) fn with_ime() -> Self {
        Self {
            ime: Some(AtomicBool::new(false)),
            ..Self::new()
        }
    }

    /// How many times the window was asked to reset its dead keys.
    #[cfg(test)]
    pub(crate) fn dead_key_resets(&self) -> usize {
        self.dead_key_resets.load(Ordering::SeqCst)
    }

    /// A window that adds each request to take focus to `counter`.
    #[cfg(test)]
    pub(crate) fn counting_focus_requests(counter: std::sync::Arc<AtomicUsize>) -> Self {
        Self {
            focus_requests: counter,
            ..Self::new()
        }
    }

    /// Where the window was asked to be since the last call. It stays at the screen's corner, as
    /// a window whose window manager has not moved it yet.
    #[cfg(test)]
    pub(crate) fn take_asked_positions(&self) -> Vec<Position> {
        std::mem::take(&mut *self.asked_positions.lock().unwrap())
    }

    /// A window with the id of `other`, as a platform can give one made after `other` closed.
    #[cfg(test)]
    pub(crate) fn with_id_of(other: WindowId) -> Self {
        Self {
            id: other,
            ..Self::new()
        }
    }

    /// A window that says it is maximized, minimized and hidden.
    #[cfg(test)]
    pub(crate) fn maximized_minimized_and_hidden() -> Self {
        Self {
            maximized: true,
            minimized: AtomicBool::new(true),
            visible: AtomicBool::new(false),
            ..Self::new()
        }
    }

    /// Puts a frame round the content, at the screen's corner: 8 physical pixels at the sides and
    /// below, and 30 above.
    #[cfg(test)]
    pub(crate) fn add_frame(&self) {
        *self.frame.lock().unwrap() = PhysicalInsets::new(30, 8, 8, 8);
    }

    /// How many times the window was asked to draw again.
    #[cfg(test)]
    pub(crate) fn redraws(&self) -> usize {
        self.redraws.load(Ordering::SeqCst)
    }

    /// Has the window say whether it is minimized. As on macOS, it is not so at once when told.
    #[cfg(test)]
    pub(crate) fn say_minimized(&self, minimized: bool) {
        self.minimized.store(minimized, Ordering::SeqCst);
    }

    /// What the window was told since the last call, in order.
    #[cfg(test)]
    pub(crate) fn take_told(&self) -> Vec<String> {
        std::mem::take(&mut *self.told.lock().unwrap())
    }

    #[cfg(test)]
    fn hear(&self, what: String) {
        self.told.lock().unwrap().push(what);
    }

    /// Create a new mock window with the given size.
    pub fn with_size(width: u32, height: u32) -> Self {
        Self {
            surface_size: Mutex::new(PhysicalSize::new(width, height)),
            ..Self::new()
        }
    }

    /// Set the scale factor for this mock window.
    pub fn set_scale_factor(&mut self, scale: f64) {
        *self.scale_factor.get_mut().unwrap() = scale;
    }

    /// Takes the size or scale `event` carries: a platform window reports them by the time it
    /// sends the event.
    pub(crate) fn follow(&self, event: &WindowEvent) {
        match event {
            WindowEvent::SurfaceResized(size) => *self.surface_size.lock().unwrap() = *size,
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                *self.scale_factor.lock().unwrap() = *scale_factor
            }
            _ => {}
        }
    }
}

impl Default for MockWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for MockWindow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MockWindow")
            .field("id", &self.id)
            .field("scale_factor", &self.scale_factor())
            .field("surface_size", &self.surface_size())
            .finish()
    }
}

/// A mock window has no window of the platform. What takes a handle believes it: a made-up one is
/// a pointer that AppKit follows.
#[derive(Debug)]
pub(crate) struct NoHandle;

impl HasDisplayHandle for NoHandle {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

impl HasWindowHandle for NoHandle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

#[cfg(test)]
pub(crate) struct WebHandle(pub(crate) u32);

#[cfg(test)]
impl HasWindowHandle for WebHandle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = raw_window_handle::WebWindowHandle::new(self.0);
        // SAFETY: the handle holds a number and no pointer.
        Ok(unsafe { WindowHandle::borrow_raw(handle.into()) })
    }
}

impl Window for MockWindow {
    fn window_type(&self) -> winit::window::WindowType {
        winit::window::WindowType::Window
    }

    fn id(&self) -> WindowId {
        self.id
    }

    fn scale_factor(&self) -> f64 {
        *self.scale_factor.lock().unwrap()
    }

    fn request_redraw(&self) {
        #[cfg(test)]
        self.redraws.fetch_add(1, Ordering::SeqCst);
    }

    fn pre_present_notify(&self) {
        // No-op for mock
    }

    fn reset_dead_keys(&self) {
        #[cfg(test)]
        self.dead_key_resets.fetch_add(1, Ordering::SeqCst);
    }

    fn surface_position(&self) -> PhysicalPosition<i32> {
        #[cfg(test)]
        {
            let frame = *self.frame.lock().unwrap();
            PhysicalPosition::new(frame.left as i32, frame.top as i32)
        }
        #[cfg(not(test))]
        PhysicalPosition::new(0, 0)
    }

    fn outer_position(&self) -> Result<PhysicalPosition<i32>, RequestError> {
        Ok(PhysicalPosition::new(0, 0))
    }

    #[allow(unused_variables)] // only the tests read it
    fn set_outer_position(&self, position: Position) {
        #[cfg(test)]
        self.asked_positions.lock().unwrap().push(position);
    }

    fn surface_size(&self) -> PhysicalSize<u32> {
        *self.surface_size.lock().unwrap()
    }

    fn request_surface_size(&self, size: Size) -> Option<PhysicalSize<u32>> {
        let size = size.to_physical(self.scale_factor());
        *self.surface_size.lock().unwrap() = size;
        Some(size)
    }

    fn outer_size(&self) -> PhysicalSize<u32> {
        let size = *self.surface_size.lock().unwrap();
        #[cfg(test)]
        {
            let frame = *self.frame.lock().unwrap();
            PhysicalSize::new(
                size.width + frame.left + frame.right,
                size.height + frame.top + frame.bottom,
            )
        }
        #[cfg(not(test))]
        size
    }

    fn safe_area(&self) -> PhysicalInsets<u32> {
        PhysicalInsets::new(0, 0, 0, 0)
    }

    fn set_min_surface_size(&self, _min_size: Option<Size>) {
        // No-op for mock
    }

    fn set_max_surface_size(&self, _max_size: Option<Size>) {
        // No-op for mock
    }

    fn surface_resize_increments(&self) -> Option<PhysicalSize<u32>> {
        None
    }

    fn set_surface_resize_increments(&self, _increments: Option<Size>) {
        // No-op for mock
    }

    fn set_title(&self, title: &str) {
        *self.title.lock().unwrap() = title.to_string();
        #[cfg(test)]
        self.hear(format!("title {title}"));
    }

    fn set_transparent(&self, _transparent: bool) {
        // No-op for mock
    }

    fn set_blur(&self, _blur: bool) {
        // No-op for mock
    }

    fn set_visible(&self, visible: bool) {
        self.visible.store(visible, Ordering::SeqCst);
        #[cfg(test)]
        self.hear(format!("visible {visible}"));
    }

    fn is_visible(&self) -> Option<bool> {
        Some(self.visible.load(Ordering::SeqCst))
    }

    fn set_resizable(&self, _resizable: bool) {
        // No-op for mock
    }

    fn is_resizable(&self) -> bool {
        self.resizable
    }

    fn set_enabled_buttons(&self, _buttons: WindowButtons) {
        // No-op for mock
    }

    fn enabled_buttons(&self) -> WindowButtons {
        WindowButtons::all()
    }

    #[allow(unused_variables)] // only the tests read it
    fn set_minimized(&self, minimized: bool) {
        #[cfg(test)]
        self.hear(format!("minimized {minimized}"));
    }

    fn is_minimized(&self) -> Option<bool> {
        Some(self.minimized.load(Ordering::SeqCst))
    }

    #[allow(unused_variables)] // only the tests read it
    fn set_maximized(&self, maximized: bool) {
        #[cfg(test)]
        self.hear(format!("maximized {maximized}"));
    }

    fn is_maximized(&self) -> bool {
        self.maximized
    }

    fn set_fullscreen(&self, _fullscreen: Option<Fullscreen>) {
        // No-op for mock
    }

    fn fullscreen(&self) -> Option<Fullscreen> {
        None
    }

    fn set_decorations(&self, _decorations: bool) {
        // No-op for mock
    }

    fn is_decorated(&self) -> bool {
        self.decorated
    }

    fn set_window_level(&self, _level: WindowLevel) {
        // No-op for mock
    }

    fn set_window_icon(&self, _window_icon: Option<Icon>) {
        // No-op for mock
    }

    fn request_ime_update(&self, request: ImeRequest) -> Result<(), ImeRequestError> {
        #[cfg(test)]
        if self.ime_cursor_area {
            self.told.lock().unwrap().push(format!("{request:?}"));
        }
        #[cfg(test)]
        if let Some(on) = &self.ime {
            self.told.lock().unwrap().push(format!("{request:?}"));
            match request {
                ImeRequest::Enable(_) => on.store(true, Ordering::SeqCst),
                ImeRequest::Disable => on.store(false, Ordering::SeqCst),
                _ => {}
            }
            return Ok(());
        }
        #[cfg(not(test))]
        let _ = request;
        // Return error indicating IME is not supported in mock
        Err(ImeRequestError::NotSupported)
    }

    fn ime_capabilities(&self) -> Option<ImeCapabilities> {
        #[cfg(test)]
        if self.ime_cursor_area || (self.ime.as_ref()).is_some_and(|on| on.load(Ordering::SeqCst)) {
            return Some(ImeCapabilities::new().with_cursor_area());
        }
        None
    }

    fn focus_window(&self) {
        #[cfg(test)]
        {
            self.focus_requests.fetch_add(1, Ordering::SeqCst);
            self.hear("focus".into());
        }
    }

    fn has_focus(&self) -> bool {
        self.has_focus
    }

    #[allow(unused_variables)] // only the tests read it
    fn request_user_attention(&self, request_type: Option<UserAttentionType>) {
        #[cfg(test)]
        self.hear(format!("attention {request_type:?}"));
    }

    #[allow(unused_variables)] // only the tests read it
    fn set_theme(&self, theme: Option<Theme>) {
        #[cfg(test)]
        self.hear(format!("theme {theme:?}"));
    }

    fn theme(&self) -> Option<Theme> {
        self.theme
    }

    fn set_content_protected(&self, _protected: bool) {
        // No-op for mock
    }

    fn title(&self) -> String {
        self.title.lock().unwrap().clone()
    }

    fn set_cursor(&self, _cursor: Cursor) {
        // No-op for mock
    }

    fn set_cursor_position(&self, _position: Position) -> Result<(), RequestError> {
        Ok(())
    }

    fn set_cursor_grab(&self, _mode: CursorGrabMode) -> Result<(), RequestError> {
        Ok(())
    }

    fn set_cursor_visible(&self, _visible: bool) {
        // No-op for mock
    }

    fn drag_window(&self) -> Result<(), RequestError> {
        #[cfg(test)]
        self.hear("drag".into());
        Ok(())
    }

    #[allow(unused_variables)] // only the tests read it
    fn drag_resize_window(&self, direction: ResizeDirection) -> Result<(), RequestError> {
        #[cfg(test)]
        self.hear(format!("drag resize {direction:?}"));
        Ok(())
    }

    fn show_window_menu(&self, _position: Position) {
        // No-op for mock
    }

    fn set_cursor_hittest(&self, _hittest: bool) -> Result<(), RequestError> {
        Ok(())
    }

    fn current_monitor(&self) -> Option<MonitorHandle> {
        #[cfg(test)]
        return self.monitor.lock().unwrap().clone();
        #[cfg(not(test))]
        None
    }

    fn available_monitors(&self) -> Box<dyn Iterator<Item = MonitorHandle>> {
        Box::new(std::iter::empty())
    }

    fn primary_monitor(&self) -> Option<MonitorHandle> {
        None
    }

    fn rwh_06_display_handle(&self) -> &dyn HasDisplayHandle {
        &NoHandle
    }

    fn rwh_06_window_handle(&self) -> &dyn HasWindowHandle {
        #[cfg(test)]
        if let Some(handle) = &self.web_handle {
            return handle;
        }
        &NoHandle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mock_window_creation() {
        let window = MockWindow::new();
        assert_eq!(window.scale_factor(), 1.0);
        assert_eq!(window.surface_size(), PhysicalSize::new(800, 600));
    }

    #[test]
    fn test_mock_window_with_size() {
        let window = MockWindow::with_size(1024, 768);
        assert_eq!(window.surface_size(), PhysicalSize::new(1024, 768));
    }

    #[test]
    fn test_unique_window_ids() {
        let window1 = MockWindow::new();
        let window2 = MockWindow::new();
        assert_ne!(window1.id(), window2.id());
    }
}
