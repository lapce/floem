use std::{
    any::Any,
    cell::RefCell,
    collections::{HashMap, HashSet},
};

use floem_reactive::Scope;
use peniko::kurbo::{Point, Rect, Size};
use ui_events::pointer::PointerId;
use winit::window::{ResizeDirection, Theme};

use crate::{
    ElementId,
    event::{Event, RouteKind, listener},
    platform::menu::Menu,
    style::recalc::StyleReason,
    view::{View, ViewId},
    window::{id::WindowUpdate, state::WindowState},
};

thread_local! {
    /// Stores all the update message with their original `ViewId`
    /// When a view sends a update message, we need to store them in `CENTRAL_UPDATE_MESSAGES`,
    /// because when the view was built, it probably hasn't got a parent yet,
    /// so we didn't know which window root view it belonged to.
    /// In `process_update_messages`, it will parse all the entries in `CENTRAL_UPDATE_MESSAGES`,
    /// and put the messages to `UPDATE_MESSAGES` according to their root `ViewId`.
    pub(crate) static CENTRAL_UPDATE_MESSAGES: RefCell<Vec<(ViewId, UpdateMessage)>> = Default::default();
    /// Stores a queue of update messages for each view. This is a list of build in messages, including a built-in State message
    /// that you can use to send a state update to a view.
    pub(crate) static UPDATE_MESSAGES: RefCell<HashMap<ViewId, Vec<UpdateMessage>>> = Default::default();
    /// Similar to `CENTRAL_UPDATE_MESSAGES` but for `DEFERRED_UPDATE_MESSAGES`
    pub(crate) static CENTRAL_DEFERRED_UPDATE_MESSAGES: RefCell<Vec<(ViewId, Box<dyn Any>)>> = Default::default();
    pub(crate) static DEFERRED_UPDATE_MESSAGES: RefCell<DeferredUpdateMessages> = Default::default();
    /// Window requests made on views waiting to go in, in the order made.
    static HELD_UPDATE_MESSAGES: RefCell<HeldUpdateMessages> = Default::default();
}

/// Queues `msg` for the window of `root`, behind what it was told before.
pub(crate) fn tell_window(root: ViewId, msg: UpdateMessage) {
    // Code that runs as the thread exits can still tell a window something.
    let _ = UPDATE_MESSAGES.try_with(|msgs| {
        msgs.borrow_mut().entry(root).or_default().push(msg);
    });
}

/// Drops every view message and app update event queued on this thread, whichever window it is
/// for.
pub(crate) fn clear_queues() {
    // An app left by a harness whose build panicked drops at thread exit, when a queue may be
    // destroyed already. What was queued drops outside the borrow, since dropping it can run app
    // code that queues more.
    fn clear<T: Default>(queue: &'static std::thread::LocalKey<RefCell<T>>) {
        drop(queue.try_with(RefCell::take));
    }
    clear(&CENTRAL_UPDATE_MESSAGES);
    clear(&UPDATE_MESSAGES);
    clear(&CENTRAL_DEFERRED_UPDATE_MESSAGES);
    clear(&DEFERRED_UPDATE_MESSAGES);
    clear(&crate::app::APP_UPDATE_EVENTS);
}

#[derive(Default)]
struct HeldUpdateMessages {
    /// Each waiting view with the view whose call it waits to go in under.
    holders: HashMap<ViewId, ViewId>,
    /// Each with the waiting view that holds it.
    held: Vec<(ViewId, UpdateMessage)>,
    /// Released views whose requests are back in the central queue and not yet routed.
    released: HashSet<ViewId>,
}

/// Holds the window requests made on `ids`, waiting to go in under `owner`, or on views under
/// them, until [`release_window_requests`] or [`drop_window_requests`].
pub(crate) fn hold_window_requests(owner: ViewId, ids: &[ViewId]) {
    HELD_UPDATE_MESSAGES.with_borrow_mut(|h| h.holders.extend(ids.iter().map(|&id| (id, owner))));
}

/// The view `id` waits to go in under, while its requests are held.
pub(crate) fn waiting_under(id: ViewId) -> Option<ViewId> {
    HELD_UPDATE_MESSAGES.with_borrow(|h| h.holders.get(&id).copied())
}

/// Puts the requests `ids` held back at the front of the central queue, in the order they were
/// made.
pub(crate) fn release_window_requests(ids: &[ViewId]) {
    let released: Vec<(ViewId, UpdateMessage)> = HELD_UPDATE_MESSAGES.with_borrow_mut(|h| {
        for id in ids {
            h.holders.remove(id);
        }
        let (released, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut h.held)
            .into_iter()
            .partition(|(holder, _)| ids.contains(holder));
        h.held = kept;
        if !released.is_empty() {
            h.released.extend(ids.iter().copied());
        }
        released
    });
    if !released.is_empty() {
        CENTRAL_UPDATE_MESSAGES.with_borrow_mut(|msgs| {
            msgs.splice(0..0, released);
        });
    }
}

/// Drops the requests `id` holds.
pub(crate) fn drop_window_requests(id: ViewId) {
    HELD_UPDATE_MESSAGES.with_borrow_mut(|h| {
        h.holders.remove(&id);
        h.held.retain(|(holder, _)| *holder != id);
    });
}

/// The central queue has been routed, released requests with it.
pub(crate) fn released_requests_routed() {
    HELD_UPDATE_MESSAGES.with_borrow_mut(|h| h.released.clear());
}

/// Gives `msg` back to act now, unless it is a window request on a view waiting to go in, which
/// it holds, or on a view whose released requests have yet to act, which it queues behind them.
pub(crate) fn hold_if_waiting(msg: UpdateMessage) -> Option<UpdateMessage> {
    let target = match &msg {
        UpdateMessage::Focus(id)
        | UpdateMessage::ScrollTo { id, .. }
        | UpdateMessage::SetPointerCapture { element_id: id, .. }
        | UpdateMessage::ReleasePointerCapture { element_id: id, .. }
        | UpdateMessage::RouteEvent { id, .. } => id.owning_id(),
        UpdateMessage::ClearFocus { on: Some(id) }
        | UpdateMessage::RegisterListener(_, id)
        | UpdateMessage::RemoveListener(_, id) => *id,
        _ => return Some(msg),
    };
    let requeue = HELD_UPDATE_MESSAGES.with_borrow_mut(|h| {
        if h.holders.is_empty() && h.released.is_empty() {
            return Ok(Some(msg));
        }
        let mut view = Some(target);
        while let Some(id) = view {
            if h.holders.contains_key(&id) {
                h.held.push((id, msg));
                return Ok(None);
            }
            if h.released.contains(&id) {
                return Err((id, msg));
            }
            view = id.parent();
        }
        Ok(Some(msg))
    });
    match requeue {
        Ok(msg) => msg,
        Err(queued) => {
            CENTRAL_UPDATE_MESSAGES.with_borrow_mut(|msgs| msgs.push(queued));
            None
        }
    }
}

type DeferredUpdateMessages = HashMap<ViewId, Vec<(ViewId, Box<dyn Any>)>>;

pub enum UpdateMessage {
    ///
    /// This will build a focus path from the root to the target element,
    /// including all focusable ancestors. The path respects the current
    /// keyboard navigation mode:
    /// - In keyboard navigation mode: only includes keyboard-navigable elements
    /// - In non-keyboard mode: includes all focusable elements
    ///
    /// Elements that gain or lose focus will receive `FocusEvent::Gained` or
    /// `FocusEvent::Lost` events respectively.
    Focus(ElementId),

    /// Clear all focus state.
    ///
    /// This removes focus from all elements in the current focus path.
    /// Each element in the path will receive a `FocusEvent::Lost` event
    /// in order from deepest to shallowest.
    ClearFocus {
        /// The view it was asked on, if any.
        on: Option<ViewId>,
    },

    /// Set pointer capture for a view (W3C Pointer Events API).
    SetPointerCapture {
        element_id: ElementId,
        pointer_id: PointerId,
    },
    /// Release pointer capture from an element.
    ReleasePointerCapture {
        element_id: ElementId,
        pointer_id: PointerId,
    },
    WindowScale(f64),
    RequestPaint,
    RequestLayout,
    /// Request that the box tree be updated from the layout tree (full walk) and committed
    RequestBoxTreeUpdate,
    /// Request that a specific view's box tree node be updated and committed
    RequestBoxTreeUpdateForView(ViewId),
    /// Request that the box tree be committed without updating from layout
    RequestBoxTreeCommit,
    State {
        id: ViewId,
        state: Box<dyn Any>,
    },
    RequestStyle(ElementId, StyleReason),
    Window(WindowUpdate),
    /// The window is about to be closed: what it is told after this is dropped.
    Close {
        /// Whether the app has been asked to close it.
        app_asked: bool,
    },
    /// Ask the window's views whether it may close, and close it if none objects.
    RequestClose,
    ToggleWindowMaximized,
    DragWindow,
    DragResizeWindow(ResizeDirection),
    ShowContextMenu {
        menu: Menu,
        pos: Option<Point>,
    },
    #[cfg(not(target_arch = "wasm32"))]
    WindowMenu {
        menu: Menu,
    },
    SetWindowTitle {
        title: String,
    },
    AddOverlay {
        view: Box<dyn View>,
    },
    RemoveOverlay {
        id: ViewId,
    },
    Inspect,
    ScrollTo {
        id: ElementId,
        rect: Option<Rect>,
    },
    FocusWindow,
    SetImeAllowed {
        allowed: bool,
    },
    ResetDeadKeys,
    SetImeCursorArea {
        position: Point,
        size: Size,
    },
    ViewTransitionAnimComplete(ViewId),
    SetTheme(Option<Theme>),
    /// Remove views from the tree (used by keyed children).
    /// Each view and its children will be properly cleaned up.
    RemoveViews(Vec<ViewId>),
    /// Set up a `ParentView` call's children.
    /// The setup is deferred to ensure it runs inside the correct scope.
    SetupReactiveChildren {
        setup: DeferredReactiveSetup,
    },
    RegisterListener(listener::EventListenerKey, ViewId),
    RemoveListener(listener::EventListenerKey, ViewId),
    RouteEvent {
        id: ElementId,
        event: Box<Event>, // boxed because of large size
        route_kind: RouteKind,
        triggered_by: Option<Box<Event>>,
    },
    MarkViewLayoutDirty(ViewId),
    AccessibilityAction {
        id: ElementId,
        request: Box<accesskit::ActionRequest>,
    },
}

impl UpdateMessage {
    /// The view this acts on. `None` for a message that acts on the window, even when it names
    /// the view it was sent from.
    fn acts_on(&self) -> Option<ViewId> {
        match self {
            Self::Focus(id)
            | Self::SetPointerCapture { element_id: id, .. }
            | Self::ReleasePointerCapture { element_id: id, .. }
            | Self::RequestStyle(id, _)
            | Self::ScrollTo { id, .. }
            | Self::AccessibilityAction { id, .. }
            | Self::RouteEvent {
                route_kind:
                    RouteKind::Directed { target: id, .. } | RouteKind::Subtree { target: id, .. },
                ..
            } => Some(id.owning_id()),
            Self::RequestBoxTreeUpdateForView(id)
            | Self::State { id, .. }
            | Self::ViewTransitionAnimComplete(id)
            | Self::RegisterListener(_, id)
            | Self::RemoveListener(_, id)
            | Self::MarkViewLayoutDirty(id) => Some(*id),
            Self::SetupReactiveChildren { setup } => Some(setup.view_id),
            Self::RouteEvent {
                route_kind:
                    RouteKind::Focused { .. } | RouteKind::Spatial { .. } | RouteKind::Broadcast { .. },
                ..
            }
            | Self::ClearFocus { .. }
            | Self::WindowScale(_)
            | Self::RequestPaint
            | Self::RequestLayout
            | Self::RequestBoxTreeUpdate
            | Self::RequestBoxTreeCommit
            | Self::ToggleWindowMaximized
            | Self::Window(_)
            | Self::Close { .. }
            | Self::RequestClose
            | Self::DragWindow
            | Self::DragResizeWindow(_)
            | Self::ShowContextMenu { .. }
            | Self::SetWindowTitle { .. }
            | Self::AddOverlay { .. }
            | Self::RemoveOverlay { .. }
            | Self::Inspect
            | Self::FocusWindow
            | Self::SetImeAllowed { .. }
            | Self::ResetDeadKeys
            | Self::SetImeCursorArea { .. }
            | Self::SetTheme(_)
            | Self::RemoveViews(_) => None,
            #[cfg(not(target_arch = "wasm32"))]
            Self::WindowMenu { .. } => None,
        }
    }

    /// Whether the view this acts on has been removed since it was queued.
    pub(crate) fn is_stale(&self) -> bool {
        self.acts_on().is_some_and(|id| !id.is_valid())
    }
}

/// Context passed during the update phase of the view lifecycle.
pub struct UpdateCx<'a> {
    pub window_state: &'a mut WindowState,
}

/// Deferred setup for a `ParentView` call's children.
///
/// This captures all the setup logic in a closure that will be executed when the
/// message is processed. The scope is resolved at run time by looking up the parent's
/// scope in the view hierarchy.
pub struct DeferredReactiveSetup {
    view_id: ViewId,
    setup: Option<Box<dyn FnOnce()>>,
}

impl DeferredReactiveSetup {
    /// Create a new deferred reactive setup.
    ///
    /// The setup function will be called inside the view's scope (resolved via `find_scope()`)
    /// when `run()` is invoked. It should set up the reactive effect and initial children.
    pub fn new(view_id: ViewId, setup: impl FnOnce() + 'static) -> Self {
        Self {
            view_id,
            setup: Some(Box::new(setup)),
        }
    }

    /// Run the setup inside the view's scope.
    ///
    /// The scope is resolved by walking up the view hierarchy to find the nearest
    /// ancestor with a scope. If none is found, uses the current scope.
    ///
    /// # Panics
    /// Panics if called more than once.
    pub fn run(&mut self) {
        let setup = self
            .setup
            .take()
            .expect("DeferredReactiveSetup::run called twice");
        let scope = self.view_id.find_scope().unwrap_or_else(Scope::current);
        scope.enter(setup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HasViewId, headless::TestRoot, views::Empty};

    /// Takes the central queue, as `(sender, message kind)` for the kinds these tests make.
    fn central() -> Vec<(ViewId, &'static str)> {
        CENTRAL_UPDATE_MESSAGES.with_borrow_mut(|msgs| {
            std::mem::take(msgs)
                .into_iter()
                .filter_map(|(id, msg)| {
                    let kind = match msg {
                        UpdateMessage::Focus(_) => "focus",
                        UpdateMessage::ClearFocus { .. } => "clear",
                        UpdateMessage::RequestPaint => "paint",
                        _ => return None,
                    };
                    Some((id, kind))
                })
                .collect()
        })
    }

    #[test]
    fn a_released_views_requests_go_to_the_front_of_the_queue_in_the_order_made() {
        let _root = TestRoot::new();
        let waiting = Empty::new().view_id();
        let other = Empty::new().view_id();
        central();
        hold_window_requests(ViewId::new(), &[waiting]);
        assert!(hold_if_waiting(UpdateMessage::Focus(waiting.get_element_id())).is_none());
        assert!(hold_if_waiting(UpdateMessage::ClearFocus { on: Some(waiting) }).is_none());
        assert!(
            hold_if_waiting(UpdateMessage::Focus(other.get_element_id())).is_some(),
            "a request on another view acts"
        );
        other.add_update_message(UpdateMessage::RequestPaint);

        release_window_requests(&[waiting]);
        assert_eq!(
            central(),
            vec![(waiting, "focus"), (waiting, "clear"), (other, "paint")]
        );
        released_requests_routed();
    }

    #[test]
    fn a_request_on_a_released_view_before_its_released_requests_are_routed_goes_behind_them() {
        let _root = TestRoot::new();
        let waiting = Empty::new().view_id();
        central();
        hold_window_requests(ViewId::new(), &[waiting]);
        assert!(hold_if_waiting(UpdateMessage::Focus(waiting.get_element_id())).is_none());
        release_window_requests(&[waiting]);

        assert!(hold_if_waiting(UpdateMessage::ClearFocus { on: Some(waiting) }).is_none());
        assert_eq!(central(), vec![(waiting, "focus"), (waiting, "clear")]);

        released_requests_routed();
        assert!(
            hold_if_waiting(UpdateMessage::ClearFocus { on: Some(waiting) }).is_some(),
            "acts once the released requests are routed"
        );
    }

    #[test]
    fn a_dropped_views_requests_are_never_released() {
        let _root = TestRoot::new();
        let waiting = Empty::new().view_id();
        central();
        hold_window_requests(ViewId::new(), &[waiting]);
        assert!(hold_if_waiting(UpdateMessage::Focus(waiting.get_element_id())).is_none());
        drop_window_requests(waiting);
        release_window_requests(&[waiting]);
        assert_eq!(central(), vec![]);
        assert!(
            hold_if_waiting(UpdateMessage::Focus(waiting.get_element_id())).is_some(),
            "no longer held"
        );
    }

    #[test]
    fn requests_that_name_no_view_act_while_views_wait() {
        let _root = TestRoot::new();
        let waiting = Empty::new().view_id();
        hold_window_requests(ViewId::new(), &[waiting]);
        assert!(hold_if_waiting(UpdateMessage::ClearFocus { on: None }).is_some());
        assert!(hold_if_waiting(UpdateMessage::RequestPaint).is_some());
        drop_window_requests(waiting);
    }
}
