//! The platform accessibility adapter for each window, behind the `accessibility` feature. The
//! only user of `accesskit_xplat`.
//!
//! The platform asks for the tree and for actions on any thread; those requests wake the event
//! loop and are answered on the UI thread. While the platform is listening, each window sends
//! its full tree after each frame it paints, after each focus change and after each action.

use std::sync::Arc;

use accesskit::Rect;
use accesskit_xplat::{Adapter, EventHandler, WindowEvent as AdapterEvent};
use winit::event::WindowEvent;
use winit::window::{Window, WindowId};

use crate::ElementId;
use crate::accessibility::{perform_action, tree_update};
use crate::app::{Application, UserEvent};
use crate::window::handle::WindowHandle;

/// A request from the platform, carried to the UI thread.
pub(crate) struct Request(AdapterEvent);

struct Handler {
    window_id: WindowId,
}

impl EventHandler for Handler {
    fn handle_accesskit_event(&self, event: AdapterEvent) {
        Application::send_proxy_event(UserEvent::Accessibility {
            window_id: self.window_id,
            request: Request(event),
        });
    }
}

pub(crate) struct WindowAdapter {
    adapter: Adapter,
    /// The focus the platform last got a tree for.
    sent_focus: Option<Option<ElementId>>,
}

impl WindowAdapter {
    /// Makes the adapter for `window`, which must not be visible yet.
    pub(crate) fn new(window: &dyn Window) -> Option<Self> {
        let handle = window.rwh_06_window_handle().window_handle().ok()?.as_raw();
        let mut adapter = Adapter::with_combined_handler(
            handle,
            Arc::new(Handler {
                window_id: window.id(),
            }),
        );
        let (outer, inner) = window_bounds(window);
        adapter.set_window_bounds(outer, inner);
        Some(Self {
            adapter,
            sent_focus: None,
        })
    }
}

/// The window's outer rect and its surface rect, in physical screen pixels.
fn window_bounds(window: &dyn Window) -> (Rect, Rect) {
    let outer_position = window.outer_position().unwrap_or_default();
    let outer_size = window.outer_size();
    let surface_position = window.surface_position();
    let surface_size = window.surface_size();
    let outer = Rect::from_origin_size(
        (outer_position.x as f64, outer_position.y as f64),
        (outer_size.width as f64, outer_size.height as f64),
    );
    // winit gives the surface's position relative to the window's outer position.
    let inner = Rect::from_origin_size(
        (
            (outer_position.x + surface_position.x) as f64,
            (outer_position.y + surface_position.y) as f64,
        ),
        (surface_size.width as f64, surface_size.height as f64),
    );
    (outer, inner)
}

/// Sends the window's full tree if the platform is listening.
fn send_tree(handle: &mut WindowHandle) {
    let root = handle.id;
    let focus = handle
        .window_state
        .focus_state
        .current_path()
        .last()
        .copied();
    if let Some(accessibility) = handle.accessibility.as_mut() {
        accessibility.sent_focus = Some(focus);
        accessibility.adapter.update_if_active(|| tree_update(root));
    }
}

/// After a painted frame.
pub(crate) fn frame_painted(handle: &mut WindowHandle) {
    send_tree(handle);
}

/// After an update pass has recorded the window's semantics: sends the tree if focus moved.
pub(crate) fn semantics_recorded(handle: &mut WindowHandle) {
    let focus = handle
        .window_state
        .focus_state
        .current_path()
        .last()
        .copied();
    let moved = handle
        .accessibility
        .as_ref()
        .is_some_and(|accessibility| accessibility.sent_focus != Some(focus));
    if moved {
        send_tree(handle);
    }
}

/// Window focus and geometry, before floem handles the event.
pub(crate) fn window_event(handle: &mut WindowHandle, event: &WindowEvent) {
    let window = handle.window.clone();
    let Some(accessibility) = handle.accessibility.as_mut() else {
        return;
    };
    match event {
        WindowEvent::Focused(focused) => accessibility.adapter.set_focus(*focused),
        WindowEvent::Moved(_) | WindowEvent::SurfaceResized(_) => {
            let (outer, inner) = window_bounds(&*window);
            accessibility.adapter.set_window_bounds(outer, inner);
        }
        _ => {}
    }
}

/// A request from the platform, on the UI thread.
pub(crate) fn request(handle: &mut WindowHandle, request: Request) {
    match request.0 {
        AdapterEvent::InitialTreeRequested => send_tree(handle),
        AdapterEvent::ActionRequested(action) => {
            perform_action(handle.id, action);
            handle.process_scheduled_updates();
            handle.process_update();
            if handle.window_state.request_paint {
                handle.window.request_redraw();
            }
            send_tree(handle);
        }
        AdapterEvent::AccessibilityDeactivated => {}
    }
}
