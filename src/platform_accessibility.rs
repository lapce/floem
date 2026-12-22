//! The platform accessibility adapter for each window, behind the `accessibility` feature. The
//! only user of `accesskit_xplat`.
//!
//! The platform asks for the tree and for actions on any thread; those requests wake the event
//! loop and are answered on the UI thread. While the platform is listening, each window holds
//! its [`TreeUpdates`] stream: the first request gets the full tree, and each update pass or
//! painted frame after it sends what changed, if anything did.

use std::sync::Arc;

use accesskit::{NodeId, Rect};
use accesskit_xplat::{Adapter, EventHandler, WindowEvent as AdapterEvent};
use winit::event::WindowEvent;
use winit::window::{Window, WindowId};

use crate::accessibility::{TreeUpdates, perform_action};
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
    /// The window's stream, while the platform is listening.
    stream: Option<TreeUpdates>,
    /// The focus the platform last got an update for.
    sent_focus: Option<NodeId>,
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
            stream: None,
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

/// Sends what changed since the last update, if anything did and the platform is listening.
fn send_changes(handle: &mut WindowHandle) {
    let Some(accessibility) = handle.accessibility.as_mut() else {
        return;
    };
    let Some(stream) = accessibility.stream.as_mut() else {
        return;
    };
    let update = stream.next_update();
    if update.nodes.is_empty()
        && update.tree.is_none()
        && accessibility.sent_focus == Some(update.focus)
    {
        return;
    }
    accessibility.sent_focus = Some(update.focus);
    accessibility.adapter.update_if_active(|| update);
}

/// After a painted frame.
pub(crate) fn frame_painted(handle: &mut WindowHandle) {
    send_changes(handle);
}

/// After an update pass has recorded the window's semantics.
pub(crate) fn semantics_recorded(handle: &mut WindowHandle) {
    send_changes(handle);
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
        AdapterEvent::InitialTreeRequested => {
            if let Some(accessibility) = handle.accessibility.as_mut() {
                accessibility.stream = Some(TreeUpdates::new(handle.id));
            }
            send_changes(handle);
        }
        AdapterEvent::ActionRequested(action) => {
            perform_action(handle.id, action);
            handle.process_scheduled_updates();
            handle.process_update();
            if handle.window_state.request_paint {
                handle.window.request_redraw();
            }
            // The action may have changed other windows.
            Application::request_update();
        }
        AdapterEvent::AccessibilityDeactivated => {
            if let Some(accessibility) = handle.accessibility.as_mut() {
                accessibility.stream = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use accesskit::{Action, ActionRequest, TreeId};
    use accesskit_xplat::{EventHandler, WindowEvent as AdapterEvent};
    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};

    use super::Handler;
    use crate::views::{Canvas, Decorators, Empty};
    use crate::{AppConfig, Application, View};

    #[test]
    fn an_action_from_the_platform_paints_the_other_window_it_changes() {
        let presses = RwSignal::new(0);
        let painted = Rc::new(Cell::new(None));
        let last = painted.clone();
        let button = Rc::new(Cell::new(None));
        let made = button.clone();
        let mut app = Application::new_headless(AppConfig::default())
            .window(
                move |_| {
                    let view = Empty::new().action(move || presses.update(|n| *n += 1));
                    made.set(Some(view.id()));
                    view
                },
                None,
            )
            .window(
                move |_| {
                    Canvas::new(move |_, _| last.set(Some(presses.get()))).style(|s| s.size_full())
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        assert_eq!(painted.get(), Some(0));
        let handler = Handler {
            window_id: app.windows()[0],
        };
        handler.handle_accesskit_event(AdapterEvent::ActionRequested(ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: button.get().expect("the button").accesskit_id(),
            data: None,
        }));
        app.pump();
        assert_eq!(painted.get(), Some(1));
    }
}
