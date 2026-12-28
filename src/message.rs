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
    window::{current::current_root, id::WindowUpdate, state::WindowState},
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
    /// The states sent to views that are made and not put in yet.
    static HELD_STATES: RefCell<HashMap<ViewId, HeldStates>> = Default::default();
}

/// What a view is told once it is put in, in the order sent.
#[derive(Default)]
struct HeldStates {
    states: Vec<Box<dyn Any>>,
    deferred: Vec<Box<dyn Any>>,
}

/// A state that is no more than a call to give a view what is held for it.
struct GiveHeld;

/// Which of a view's two queues a state came by.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum StateQueue {
    Update,
    Deferred,
}

impl HeldStates {
    fn of(&mut self, queue: StateQueue) -> &mut Vec<Box<dyn Any>> {
        match queue {
            StateQueue::Update => &mut self.states,
            StateQueue::Deferred => &mut self.deferred,
        }
    }
}

/// Gives the view of `id` what was held for it and then `state`, or holds `state` until the view
/// is put in.
pub(crate) fn update_view(cx: &mut UpdateCx, id: ViewId, state: Box<dyn Any>, queue: StateQueue) {
    let Some(view) = id.view_put_in() else {
        HELD_STATES.with_borrow_mut(|held| held.entry(id).or_default().of(queue).push(state));
        return;
    };
    let held = HELD_STATES.with_borrow_mut(|held| {
        let of_view = held.get_mut(&id)?;
        let states = std::mem::take(of_view.of(queue));
        if of_view.states.is_empty() && of_view.deferred.is_empty() {
            held.remove(&id);
        }
        Some(states)
    });
    for state in held.into_iter().flatten().chain([state]) {
        if !state.is::<GiveHeld>() {
            view.borrow_mut().update(cx, state);
        }
    }
    crate::accessibility::mark(id, crate::box_tree::SemanticsMark::Rebuild);
}

/// The view of `id` is put in: has it given what is held for it. What it is sent before that comes
/// after what is held.
pub(crate) fn view_put_in(id: ViewId) {
    let (states, deferred) = HELD_STATES.with_borrow(|held| {
        held.get(&id).map_or((false, false), |held| {
            (!held.states.is_empty(), !held.deferred.is_empty())
        })
    });
    if states {
        let state = Box::new(GiveHeld);
        id.add_update_message(UpdateMessage::State { id, state });
    }
    if deferred {
        id.update_state_deferred(GiveHeld);
    }
}

/// Drops the states held for `id`, which is removed.
pub(crate) fn drop_held_states_of_view(id: ViewId) {
    // Dropped outside the borrow, as that can run app code.
    let _dropped = HELD_STATES.try_with(|held| held.borrow_mut().remove(&id));
}

/// Drops the states held for the views made in the window with `root`, which is removed.
pub(crate) fn drop_held_states_of_window(root: ViewId) {
    // Dropped outside the borrow, as that can run app code.
    let _dropped = HELD_STATES.try_with(|held| {
        let mut held = held.borrow_mut();
        let of_window = held.extract_if(|id, _| id.try_root() == Some(root));
        of_window.collect::<Vec<_>>()
    });
}

/// Queues `msg` for the window of `root`, behind what it was told before.
pub(crate) fn tell_window(root: ViewId, msg: UpdateMessage) {
    // Code that runs as the thread exits can still tell a window something.
    let _ = UPDATE_MESSAGES.try_with(|msgs| {
        msgs.borrow_mut().entry(root).or_default().push(msg);
    });
}

/// Queues `msg` for the current window. With none it is dropped.
pub(crate) fn add_update_message(msg: UpdateMessage) {
    if let Some(root) = current_root() {
        tell_window(root, msg);
    }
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
    clear(&HELD_STATES);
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
    /// Lays the window out, and paints it whether anything moved or not.
    RequestLayout,
    /// Lays the window out, and paints it if anything moved.
    RequestQuietLayout,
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
        /// Whether a key gave it the focus: it is shown in every scroll view around it then.
        is_focus: bool,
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
            | Self::RequestQuietLayout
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

    /// Whether the view this acts on has been removed since it was queued, or is about to be.
    pub(crate) fn is_stale(&self) -> bool {
        self.acts_on().is_some_and(|id| !id.takes_messages())
    }
}

/// Context passed during the update phase of the view lifecycle.
pub struct UpdateCx<'a> {
    pub window_state: &'a mut WindowState,
}

/// Deferred setup for a `ParentView` call's children.
///
/// This captures all the setup logic in a closure that will be executed when the
/// message is processed. The scope is resolved at run time, see [`run`](Self::run).
pub struct DeferredReactiveSetup {
    view_id: ViewId,
    /// The scope the call was made in.
    made_in: Scope,
    setup: Option<Box<dyn FnOnce()>>,
}

impl DeferredReactiveSetup {
    /// Create a new deferred reactive setup.
    ///
    /// The setup function will be called in the scope that [`run`](Self::run) finds, when it is
    /// invoked. It should set up the reactive effect and initial children.
    pub fn new(view_id: ViewId, setup: impl FnOnce() + 'static) -> Self {
        Self {
            view_id,
            made_in: Scope::current(),
            setup: Some(Box::new(setup)),
        }
    }

    /// Run the setup inside the view's scope.
    ///
    /// The scope is that of the nearest ancestor with one, for its context. The scope the call
    /// was made in goes before it if it is within that one, or if there is none: an item of a
    /// list has a scope that its view does not tell of, and what is nested in it ends with it.
    ///
    /// # Panics
    /// Panics if called more than once.
    pub fn run(&mut self) {
        let setup = self
            .setup
            .take()
            .expect("DeferredReactiveSetup::run called twice");
        let scope = match self.view_id.find_scope() {
            Some(found) if !self.made_in.is_within(found) => found,
            _ => self.made_in,
        };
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
        assert!(hold_if_waiting(UpdateMessage::Focus(waiting.element_id())).is_none());
        assert!(hold_if_waiting(UpdateMessage::ClearFocus { on: Some(waiting) }).is_none());
        assert!(
            hold_if_waiting(UpdateMessage::Focus(other.element_id())).is_some(),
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
        assert!(hold_if_waiting(UpdateMessage::Focus(waiting.element_id())).is_none());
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
        assert!(hold_if_waiting(UpdateMessage::Focus(waiting.element_id())).is_none());
        drop_window_requests(waiting);
        release_window_requests(&[waiting]);
        assert_eq!(central(), vec![]);
        assert!(
            hold_if_waiting(UpdateMessage::Focus(waiting.element_id())).is_some(),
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

/// Views replaced or removed while messages for them wait.
#[cfg(test)]
#[allow(deprecated)]
mod leaving_tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};

    use super::*;
    use crate::context::{EventCx, UpdateCx};
    use crate::event::EventPropagation;
    use crate::event::Phases;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::platform::Duration;
    use crate::unit::DurationUnitExt;
    use crate::view::{AnyView, HasViewId, IntoView, ParentView};
    use crate::views::{
        Decorators, Empty, NavigationStack, Stack, Tab, TextInput, VirtualStack, dyn_container,
        dyn_stack, dyn_view,
    };

    #[derive(Clone)]
    pub struct Told;
    crate::custom_event!(Told);

    /// What each view did, by its name.
    type Log = Rc<RefCell<Vec<(String, &'static str)>>>;

    /// A view whose code reads a signal of the scope it was built in.
    struct Reader {
        id: ViewId,
        own: RwSignal<String>,
        log: Log,
    }

    impl Reader {
        fn new(name: impl Into<String>, log: &Log) -> Self {
            Self {
                id: ViewId::new(),
                own: RwSignal::new(name.into()),
                log: log.clone(),
            }
        }

        fn did(&self, what: &'static str) {
            self.log.borrow_mut().push((self.own.get_untracked(), what));
        }
    }

    impl ParentView for Reader {}

    impl View for Reader {
        fn id(&self) -> ViewId {
            self.id
        }

        fn update(&mut self, _cx: &mut UpdateCx, _state: Box<dyn Any>) {
            self.did("update");
        }

        fn event_capture(&mut self, cx: &mut EventCx) -> EventPropagation {
            if Told::extract(&cx.event).is_some() {
                self.did("event_capture");
            }
            EventPropagation::Continue
        }

        fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
            if Told::extract(&cx.event).is_some() {
                self.did("event");
            }
            EventPropagation::Continue
        }
    }

    /// Each child a parent has built, with the view under it.
    type Built = Rc<RefCell<Vec<[ViewId; 2]>>>;

    /// The `n`th child: a [`Reader`] over a [`Reader`], both with a listener that reads.
    fn child(n: u32, log: &Log, built: &Built) -> AnyView {
        let reader = |name: String| {
            let view = Reader::new(name, log);
            let (own, l) = (view.own, log.clone());
            let l2 = log.clone();
            view.on_event_cont(Told::listener(), move |_, _| {
                l.borrow_mut().push((own.get_untracked(), "listener"));
            })
            .on_event_cont(
                crate::event::AccessibilityAction::listener(),
                move |_, _| {
                    l2.borrow_mut().push((own.get_untracked(), "action"));
                },
            )
        };
        let under = reader(format!("under {n}"));
        let view = reader(format!("child {n}")).style(|s| s.focusable().size(20.0, 20.0));
        built.borrow_mut().push([view.view_id(), under.view_id()]);
        view.children(under).into_any()
    }

    type Parent = fn(RwSignal<u32>, Rc<dyn Fn(u32) -> AnyView>) -> AnyView;

    /// The ways that dispose a child's scope ahead of the child.
    const AHEAD: &[(&str, Parent)] = &[
        ("children", |n, child| {
            Stack::new().children(move || child(n.get())).into_any()
        }),
        ("children_from", |n, child| {
            Stack::new()
                .children_from(move || n.get(), move |n| vec![child(n)])
                .into_any()
        }),
        ("keyed_children", |n, child| {
            Stack::new()
                .keyed_children(move || [n.get()], |n| *n, move |n| child(n))
                .into_any()
        }),
        ("dyn_container", |n, child| {
            dyn_container(move || n.get(), move |n| child(n)).into_any()
        }),
    ];

    /// The ways that remove the child as its scope goes.
    const TOGETHER: &[(&str, Parent)] = &[
        ("dyn_view", |n, child| {
            dyn_view(move || child(n.get())).into_any()
        }),
        ("dyn_stack", |n, child| {
            dyn_stack(move || [n.get()], |n| *n, move |n| child(n)).into_any()
        }),
        ("VirtualStack", |n, child| {
            VirtualStack::full(move || imbl::vector![n.get()], |n| *n, move |n| child(n))
                .style(|s| s.size(100.0, 100.0))
                .into_any()
        }),
        ("Tab", |n, child| {
            Tab::new(|| Some(0), move || [n.get()], |n| *n, move |n| child(n)).into_any()
        }),
        ("NavigationStack", |n, child| {
            NavigationStack::new(move || vec![n.get()])
                .key(|n| *n)
                .view(move |n| child(n))
                .into_any()
        }),
    ];

    /// Queues an event of each kind of route, a state, a deferred state and an accessibility
    /// action for each of `ids`, whose parent is `parent`. The first has the focus.
    fn tell(parent: ViewId, ids: [ViewId; 2]) {
        for id in ids {
            let target = id.element_id();
            id.route_event(Event::new_custom(Told), RouteKind::target(target));
            id.route_event(
                Event::new_custom(Told),
                RouteKind::Directed {
                    target,
                    phases: Phases::STANDARD,
                },
            );
            id.update_state(());
            id.update_state_deferred(());
            let request = accesskit::ActionRequest {
                action: accesskit::Action::Click,
                target_tree: accesskit::TreeId::ROOT,
                target_node: id.accesskit_id(),
                data: None,
            };
            assert!(crate::accessibility::perform_action(id, request));
        }
        for kind in [
            RouteKind::Focused {
                phases: Phases::STANDARD,
            },
            RouteKind::Subtree {
                target: parent.element_id(),
                respect_propagation: false,
            },
            RouteKind::Broadcast {
                respect_propagation: false,
            },
        ] {
            parent.route_event(Event::new_custom(Told), kind);
        }
    }

    /// Shows child 0 of `parent`, focuses it, tells it things, replaces it by child 1 before it
    /// is told, and returns what ran.
    fn replaced(parent: Parent) -> Vec<(String, &'static str)> {
        let (log, built) = (Log::default(), Built::default());
        let n = RwSignal::new(0);
        let root = TestRoot::new();
        let (l, b) = (log.clone(), built.clone());
        let view = parent(n, Rc::new(move |n| child(n, &l, &b)));
        let id = view.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.settle().unwrap();
        let first = built.borrow()[0];
        first[0].request_focus();
        harness.settle().unwrap();
        assert!(harness.is_focused(first[0]), "the child has the focus");
        log.borrow_mut().clear();
        tell(id, first);
        n.set(1);
        harness.settle().unwrap();
        assert!(first.iter().all(|id| !id.is_valid()), "the child has gone");
        assert_eq!(built.borrow().len(), 2, "one child more");
        let leaving = crate::view::VIEW_STORAGE.with_borrow(|s| s.leaving.len());
        assert_eq!(leaving, 0, "none is on its way out");
        log.take()
    }

    #[test]
    fn a_view_whose_scope_goes_ahead_of_it_takes_nothing_queued_for_it() {
        for (name, parent) in AHEAD {
            let ran = replaced(*parent);
            let old: Vec<_> = ran.iter().filter(|(who, _)| who.ends_with('0')).collect();
            assert!(old.is_empty(), "{name}: {old:?}");
            for who in ["child 1", "under 1"] {
                for what in ["event", "listener"] {
                    let new = (who.to_string(), what);
                    assert!(ran.contains(&new), "{name}: the new one takes it, {ran:?}");
                }
            }
        }
    }

    #[test]
    fn a_view_whose_scope_goes_with_it_runs_nothing_without_its_scope() {
        // Its code panics if it reads a signal that has gone.
        for (_, parent) in TOGETHER {
            replaced(*parent);
        }
    }

    #[test]
    fn a_text_input_can_be_replaced_while_events_for_it_wait() {
        let n = RwSignal::new(0);
        let root = TestRoot::new();
        let view = Stack::new().children_from(
            move || n.get(),
            |n| TextInput::new_rw(RwSignal::new(n.to_string())),
        );
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        for i in 1..4 {
            n.set(i);
            n.set(i + 10);
            harness.settle().unwrap();
        }
    }

    #[test]
    fn children_a_leaving_view_has_yet_to_build_are_never_built() {
        type Give = fn(Stack, Rc<dyn Fn() -> AnyView>) -> Stack;
        let ways: [(&str, Give); 3] = [
            ("children", |s, child| s.children(move || child())),
            ("children_from", |s, child| {
                s.children_from(|| (), move |()| vec![child()])
            }),
            ("keyed_children", |s, child| {
                s.keyed_children(|| [0], |n| *n, move |_| child())
            }),
        ];
        for (name, give) in ways {
            for (parent_name, parent) in AHEAD {
                let built = Rc::new(RefCell::new(Vec::new()));
                let n = RwSignal::new(0);
                let root = TestRoot::new();
                let b = built.clone();
                let view = parent(
                    n,
                    Rc::new(move |n| {
                        let (own, b) = (RwSignal::new(n), b.clone());
                        let child = move || {
                            b.borrow_mut().push(own.get_untracked());
                            Empty::new().into_any()
                        };
                        give(Stack::new(), Rc::new(child)).into_any()
                    }),
                );
                let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
                harness.settle().unwrap();
                n.set(1);
                n.set(2);
                harness.settle().unwrap();
                assert_eq!(built.take(), [0, 2], "{name} of a child of {parent_name}");
            }
        }
    }

    #[test]
    fn a_view_playing_its_remove_animation_still_takes_events_and_state() {
        let (log, built) = (Log::default(), Built::default());
        let n = RwSignal::new(0);
        let root = TestRoot::new();
        let (l, b) = (log.clone(), built.clone());
        let clicks = Rc::new(RefCell::new(Vec::new()));
        let clicked = clicks.clone();
        let view = Stack::new().children_from(
            move || n.get(),
            move |n| {
                let clicked = clicked.clone();
                child(n, &l, &b)
                    .animation(|a| a.run_on_remove(true).duration(100.millis()))
                    .on_click(move |_| clicked.borrow_mut().push(n))
            },
        );
        let id = view.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.settle().unwrap();
        let first = built.borrow()[0];
        n.set(1);
        harness.advance_clock(Duration::from_millis(20));
        harness.settle().unwrap();
        assert!(first[0].is_valid(), "still leaving");
        log.borrow_mut().clear();
        harness.click(5.0, 5.0);
        assert_eq!(clicks.take(), [0]);
        first[0].request_focus();
        tell(id, first);
        harness.settle().unwrap();
        let ran = log.take();
        for who in ["child 0", "under 0"] {
            for what in ["event", "listener", "action", "update"] {
                assert!(ran.contains(&(who.into(), what)), "{who}, {what}: {ran:?}");
            }
        }
        assert!(ran.contains(&("child 0".into(), "event_capture")));
        for _ in 0..10 {
            harness.advance_clock(Duration::from_millis(20));
            harness.settle().unwrap();
        }
        assert!(!first[0].is_valid(), "gone");
    }

    /// Sets a signal when it is given a state.
    struct Setter(ViewId, RwSignal<u32>);

    impl View for Setter {
        fn id(&self) -> ViewId {
            self.0
        }

        fn update(&mut self, _cx: &mut UpdateCx, _state: Box<dyn Any>) {
            self.1.set(1);
        }
    }

    #[test]
    fn a_view_replaced_by_one_state_does_not_get_the_next() {
        for deferred in [false, true] {
            let (log, built) = (Log::default(), Built::default());
            let n = RwSignal::new(0);
            let root = TestRoot::new();
            let (l, b) = (log.clone(), built.clone());
            let setter = Setter(ViewId::new(), n);
            let first = setter.0;
            let view = Stack::new()
                .children(setter)
                .children_from(move || n.get(), move |n| child(n, &l, &b));
            let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
            harness.settle().unwrap();
            log.borrow_mut().clear();
            for id in [first, built.borrow()[0][0]] {
                match deferred {
                    false => id.update_state(()),
                    true => id.update_state_deferred(()),
                }
            }
            harness.settle().unwrap();
            assert_eq!(built.borrow().len(), 2);
            assert_eq!(log.take(), [], "deferred {deferred}");
        }
    }

    #[test]
    fn an_event_for_a_leaving_view_does_not_pass_its_parent() {
        let (log, built) = (Log::default(), Built::default());
        let n = RwSignal::new(0);
        let root = TestRoot::new();
        let (l, b) = (log.clone(), built.clone());
        let parent =
            Reader::new("parent", &log).children_from(move || n.get(), move |n| child(n, &l, &b));
        let mut harness = HeadlessHarness::new_with_size(root, parent, 100.0, 100.0);
        harness.settle().unwrap();
        let tell = || {
            let target = built.borrow()[0][0];
            let route = RouteKind::Directed {
                target: target.element_id(),
                phases: Phases::STANDARD,
            };
            target.route_event(Event::new_custom(Told), route);
        };
        let parents = |harness: &mut HeadlessHarness| {
            harness.settle().unwrap();
            let ran = log.take().into_iter().filter(|(who, _)| who == "parent");
            ran.map(|(_, what)| what).collect::<Vec<_>>()
        };
        tell();
        assert_eq!(parents(&mut harness), ["event_capture", "event"]);
        tell();
        n.set(1);
        assert!(parents(&mut harness).is_empty());
    }

    #[test]
    fn what_a_leaving_view_told_its_parent_arrives() {
        let log = Log::default();
        let n = RwSignal::new(0);
        let root = TestRoot::new();
        let parent = Reader::new("parent", &log);
        let id = parent.view_id();
        let child = Rc::new(RefCell::new(None));
        let c = child.clone();
        let l = log.clone();
        let view = parent
            .on_event_cont(Told::listener(), move |_, _| {
                l.borrow_mut().push(("parent".into(), "listener"));
            })
            .children_from(
                move || n.get(),
                move |n| {
                    let view = Empty::new().on_cleanup(move || {
                        if n == 0 {
                            id.update_state(())
                        }
                    });
                    c.borrow_mut().get_or_insert(view.view_id());
                    view
                },
            );
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.settle().unwrap();
        log.borrow_mut().clear();
        let child: ViewId = child.take().unwrap();
        id.update_state(());
        child.route_event(
            Event::new_custom(Told),
            RouteKind::Directed {
                target: id.element_id(),
                phases: Phases::TARGET,
            },
        );
        n.set(1);
        harness.settle().unwrap();
        let ran: Vec<_> = log.take().into_iter().map(|(_, what)| what).collect();
        assert_eq!(ran, ["update", "event", "listener", "update"]);
    }
}

/// Views that are told things before they are put into the window.
#[cfg(test)]
mod early_state_tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};

    use super::*;
    use crate::context::UpdateCx;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::view::{AnyView, HasViewId, IntoView, ParentView};
    use crate::views::{Decorators, Empty, Label, Stack, Tab};

    type Log = Rc<RefCell<Vec<u32>>>;

    /// A view that writes down the numbers it is told.
    struct Told {
        id: ViewId,
        log: Log,
    }

    impl Told {
        fn new(log: &Log) -> Self {
            Self {
                id: ViewId::new(),
                log: log.clone(),
            }
        }
    }

    impl View for Told {
        fn id(&self) -> ViewId {
            self.id
        }

        fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn Any>) {
            let number = *state.downcast::<u32>().expect("a number");
            self.log.borrow_mut().push(number);
        }
    }

    /// A window that shows what `make` made with it once `shown` is set.
    fn shown_later<R>(make: impl FnOnce() -> (AnyView, R)) -> (HeadlessHarness, RwSignal<bool>, R) {
        let root = TestRoot::new();
        let shown = RwSignal::new(false);
        let (made, rest) = make();
        let made = Cell::new(Some(made));
        let view = Stack::new().children(move || match shown.get() {
            true => made.take().expect("shown once"),
            false => Empty::new().into_any(),
        });
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        harness.settle().unwrap();
        (harness, shown, rest)
    }

    #[test]
    fn a_tab_made_before_it_is_shown_has_its_pages() {
        let (mut harness, shown, page) = shown_later(|| {
            let page = Empty::new().style(|s| s.size(20.0, 10.0));
            let id = page.view_id();
            let page = Cell::new(Some(page));
            let tab = Tab::new(|| Some(0), || [0], |n| *n, move |_| page.take().unwrap());
            (tab.into_any(), id)
        });
        shown.set(true);
        harness.settle().unwrap();
        assert!(page.parent().is_some());
        assert_eq!(harness.layout_rect_in_parent(page).width(), 20.0);
    }

    #[test]
    fn a_label_made_before_it_is_shown_has_its_last_text() {
        let text = RwSignal::new("a".to_string());
        let (mut harness, shown, label) = shown_later(|| {
            let label = Label::new(move || text.get());
            let id = label.view_id();
            (label.into_any(), id)
        });
        text.set("some words".to_string());
        harness.settle().unwrap();
        shown.set(true);
        harness.settle().unwrap();
        assert_eq!(label.debug_name(), "Label: \"some words\"");
    }

    #[test]
    fn what_a_view_is_told_before_it_is_shown_comes_first_and_in_order() {
        let log = Log::default();
        let (mut harness, shown, id) = shown_later(|| {
            let view = Told::new(&log);
            let id = view.id;
            (view.into_any(), id)
        });
        for n in [1u32, 2] {
            id.update_state(n);
            harness.settle().unwrap();
        }
        assert_eq!(log.take(), []);
        // In the queue before the call that `put_in` sends, and after it.
        id.update_state(3u32);
        shown.set(true);
        id.update_state(4u32);
        harness.settle().unwrap();
        id.update_state(5u32);
        harness.settle().unwrap();
        assert_eq!(log.take(), [1, 2, 3, 4, 5]);
        assert!(HELD_STATES.with_borrow(HashMap::is_empty));
    }

    #[test]
    fn deferred_state_told_before_a_view_is_shown_comes_first_and_in_order() {
        let log = Log::default();
        let (mut harness, shown, id) = shown_later(|| {
            let view = Told::new(&log);
            let id = view.id;
            (view.into_any(), id)
        });
        for n in [1u32, 2] {
            id.update_state_deferred(n);
            harness.settle().unwrap();
        }
        assert_eq!(log.take(), []);
        shown.set(true);
        harness.settle().unwrap();
        assert_eq!(log.take(), [1, 2]);
        assert!(HELD_STATES.with_borrow(HashMap::is_empty));
    }

    #[test]
    fn deferred_state_sent_as_a_view_is_shown_comes_after_what_it_was_told_before() {
        let log = Log::default();
        let (mut harness, shown, id) = shown_later(|| {
            let view = Told::new(&log);
            let id = view.id;
            (view.into_any(), id)
        });
        id.update_state_deferred(1u32);
        harness.settle().unwrap();
        id.update_state_deferred(2u32);
        shown.set(true);
        id.update_state_deferred(3u32);
        harness.settle().unwrap();
        assert_eq!(log.take(), [1, 2, 3]);
    }

    #[test]
    fn a_view_in_one_that_waits_is_told_at_once() {
        let log = Log::default();
        let (mut harness, _shown, id) = shown_later(|| {
            let view = Told::new(&log);
            let id = view.id;
            (Stack::new().children((view,)).into_any(), id)
        });
        id.update_state(1u32);
        harness.settle().unwrap();
        assert_eq!(log.take(), [1]);
    }

    #[test]
    fn nothing_is_kept_for_a_view_that_is_removed_or_whose_window_closes() {
        let held = || HELD_STATES.with_borrow(|held| held.len());
        // While a window is left, the queues are not cleared as a whole.
        let _other = HeadlessHarness::new(TestRoot::new(), Empty::new());
        let (mut harness, _shown, id) = shown_later(|| {
            let view = Told::new(&Log::default());
            let id = view.id;
            (view.into_any(), id)
        });
        let removed = Told::new(&Log::default()).id;
        id.update_state(1u32);
        removed.update_state(1u32);
        removed.update_state_deferred(1u32);
        harness.settle().unwrap();
        assert_eq!(held(), 2);
        removed.remove();
        assert_eq!(held(), 1);
        drop(harness);
        assert_eq!(held(), 0);
    }
}
