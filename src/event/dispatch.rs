//! Event dispatch logic for handling events through the view tree.

use crate::event::KeyEvent;
use floem_reactive::Effect;
use std::{rc::Rc, sync::LazyLock};

use peniko::kurbo::{Affine, Point, Rect};
use smallvec::SmallVec;
use ui_events::{
    keyboard::{Key, KeyState, KeyboardEvent, Modifiers, NamedKey},
    pointer::{
        PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerType,
    },
};
use understory_box_tree::{NodeFlags, QueryFilter};
use understory_event_state::{click::ClickResult, hover::HoverEvent};
use understory_focus::{
    DefaultPolicy, FocusEntry, FocusPolicy, FocusSpace, Navigation as FocusNavigation, WrapMode,
};
use winit::keyboard::KeyCode;

use crate::{
    BoxTree, ElementId, ElementMeta, ViewId,
    context::MenuCallback,
    event::{
        DragEndEvent, DragEvent, DragSourceEvent, DragTargetEvent, DragToken, Event,
        EventPropagation, FileDragEvent, FocusEvent, InteractionEvent, Phase, Phases,
        PointerCaptureEvent, ScrollSource, WindowEvent,
        drag_state::DragEventDispatch,
        is_first_button,
        listener::{self, EventListenerTrait},
        path::{hit_test, hit_test_unplaced},
    },
    platform::Instant,
    style::{StyleSelector, StyleSelectors, recalc::StyleReason},
    view::{VIEW_STORAGE, View, ViewState},
    window::WindowState,
};

static START_TIME: LazyLock<Instant> = LazyLock::new(Instant::now);

/// A single step in a capture/target/bubble dispatch sequence.
#[derive(Clone, Copy, Debug)]
pub struct Dispatch {
    pub phase: Phase,
    /// The element this step is addressed to.
    pub target_element_id: ElementId,
    /// The view that owns `target_element_id`.
    pub owning_id: ViewId,
}

impl Dispatch {
    #[inline]
    fn capture(target: ElementId) -> Self {
        Self {
            phase: Phase::Capture,
            target_element_id: target,
            owning_id: target.owning_id(),
        }
    }
    #[inline]
    fn target(target: ElementId) -> Self {
        Self {
            phase: Phase::Target,
            target_element_id: target,
            owning_id: target.owning_id(),
        }
    }
    #[inline]
    fn bubble(target: ElementId) -> Self {
        Self {
            phase: Phase::Bubble,
            target_element_id: target,
            owning_id: target.owning_id(),
        }
    }
    #[inline]
    pub fn broadcast(target: ElementId) -> Self {
        Self {
            phase: Phase::Broadcast,
            target_element_id: target,
            owning_id: target.owning_id(),
        }
    }
}

/// Propagation control returned by per-node handlers.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Continue,
    Stop,
}

impl Outcome {
    #[inline]
    fn is_stop(self) -> bool {
        matches!(self, Self::Stop)
    }
}

/// Walk a dispatch sequence, calling `handler` for each step.
/// Returns the first `Dispatch` where `handler` returned `Stop`, or `None` if all completed.
#[inline]
fn run_dispatch(
    seq: impl IntoIterator<Item = Dispatch>,
    mut handler: impl FnMut(Dispatch) -> Outcome,
) -> Option<Dispatch> {
    seq.into_iter().find(|&d| handler(d).is_stop())
}

/// Which parent an event path steps to from each element.
#[derive(Clone, Copy)]
enum PathTree {
    /// A view's parent view; overlay content's window root; a sub-element's box parent.
    Logical,
    /// The box that holds the element's box.
    Boxes,
}

/// Builds the ancestor chain from target to root: `[target, parent, ..., root]`.
fn build_ancestor_chain(
    target: ElementId,
    box_tree: &BoxTree,
    tree: PathTree,
) -> SmallVec<[ElementId; 64]> {
    VIEW_STORAGE.with_borrow(|storage| {
        let parent = |element: ElementId| match tree {
            PathTree::Logical => storage.logical_parent(box_tree, element),
            PathTree::Boxes => box_tree
                .parent_of(element.0)
                .and_then(|node| box_tree.element_id_of(node)),
        };

        let mut path: SmallVec<[ElementId; 64]> = SmallVec::new();
        let mut current = target;

        const MAX_DEPTH: usize = 1000;

        path.push(current);

        while path.len() < MAX_DEPTH {
            let Some(next) = parent(current) else {
                break;
            };

            current = next;

            // Prevent trivial cycles via path scan instead of HashSet allocation.
            // Path length is expected to be small (UI tree depth is usually small).
            if path.contains(&current) {
                eprintln!("Warning: Detected cycle in the event path's parent chain");
                break;
            }

            path.push(current);
        }

        path
    })
}

fn hit_path_to_dispatch_path_from_chain(
    hit_path: &[ElementId],
    mut ancestor_chain: SmallVec<[ElementId; 64]>,
) -> SmallVec<[ElementId; 64]> {
    ancestor_chain.retain(|id| hit_path.contains(id));
    ancestor_chain.reverse();
    ancestor_chain
}

fn hit_path_to_dispatch_path(
    hit_path: &[ElementId],
    box_tree: &BoxTree,
) -> SmallVec<[ElementId; 64]> {
    let Some(&leaf) = hit_path.last() else {
        return SmallVec::new();
    };

    hit_path_to_dispatch_path_from_chain(
        hit_path,
        build_ancestor_chain(leaf, box_tree, PathTree::Logical),
    )
}

/// Iterator that yields `Dispatch` items for capture/target/bubble phases.
struct DispatchSequenceIter {
    ancestor_chain: SmallVec<[ElementId; 64]>,
    phase: DispatchPhase,
    index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DispatchPhase {
    Capture,
    Target,
    Bubble,
    Done,
}

impl DispatchSequenceIter {
    fn new(ancestor_chain: SmallVec<[ElementId; 64]>) -> Self {
        Self {
            ancestor_chain,
            phase: DispatchPhase::Capture,
            index: 0,
        }
    }
}

impl Iterator for DispatchSequenceIter {
    type Item = Dispatch;

    fn next(&mut self) -> Option<Self::Item> {
        if self.ancestor_chain.is_empty() {
            return None;
        }

        match self.phase {
            DispatchPhase::Capture => {
                let capture_count = self.ancestor_chain.len().saturating_sub(1);
                if self.index < capture_count {
                    let idx = self.ancestor_chain.len() - 1 - self.index;
                    let element_id = self.ancestor_chain[idx];
                    self.index += 1;
                    Some(Dispatch::capture(element_id))
                } else {
                    self.phase = DispatchPhase::Target;
                    self.index = 0;
                    self.next()
                }
            }
            DispatchPhase::Target => {
                self.phase = DispatchPhase::Bubble;
                let target = self.ancestor_chain[0];
                Some(Dispatch::target(target))
            }
            DispatchPhase::Bubble => {
                let bubble_count = self.ancestor_chain.len().saturating_sub(2);
                if self.index < bubble_count {
                    let idx = self.index + 1;
                    let element_id = self.ancestor_chain[idx];
                    self.index += 1;
                    Some(Dispatch::bubble(element_id))
                } else {
                    self.phase = DispatchPhase::Done;
                    None
                }
            }
            DispatchPhase::Done => None,
        }
    }
}

fn build_capture_bubble_path(
    target: ElementId,
    box_tree: &BoxTree,
    tree: PathTree,
) -> DispatchSequenceIter {
    DispatchSequenceIter::new(build_ancestor_chain(target, box_tree, tree))
}

/// Defines the routing strategy for dispatching events through the view tree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RouteKind {
    /// Route to a specific target with customizable phases.
    Directed { target: ElementId, phases: Phases },

    /// Route to the currently focused view with specified phases.
    Focused { phases: Phases },

    /// Route based on spatial hit testing at a point (pointer events).
    Spatial {
        point: Option<Point>,
        phases: Phases,
    },

    /// Route to a target and all its descendants.
    Subtree {
        target: ElementId,
        respect_propagation: bool,
    },

    /// Broadcast to all views in DOM order (global broadcast).
    Broadcast { respect_propagation: bool },
}
impl RouteKind {
    /// Bubble upward starting at the parent of `target`.
    ///
    /// Traversal: parent(target) → root
    pub fn bubble_from(target: ElementId) -> Self {
        Self::Directed {
            target,
            phases: Phases::BUBBLE,
        }
    }

    /// Invoke on the target, then bubble upward.
    ///
    /// Traversal: target → root
    pub fn target_and_bubble_from(target: ElementId) -> Self {
        Self::Directed {
            target,
            phases: Phases::TARGET | Phases::BUBBLE,
        }
    }

    /// Invoke on the target.
    ///
    /// Traversal: target
    pub fn target(target: ElementId) -> Self {
        Self::Directed {
            target,
            phases: Phases::TARGET,
        }
    }
}

/// Controls whether an event overrides the current event (synthetic) or uses it (normal).
#[expect(clippy::large_enum_variant)]
pub(crate) enum OverrideKind<'a> {
    /// Use the global event as-is. No triggered_by.
    Normal { triggered_by: Option<&'a Event> },
    /// Replace the event with a synthetic one. Carries the event that caused it.
    Synthetic {
        event: Event,
        triggered_by: Option<&'a Event>,
    },
}

// ============================================================================
// Tier 1: GlobalEventCx — window-event-level state
// ============================================================================

/// Window-event-level context. Holds state that is truly global for the duration
/// of one OS event dispatch. Routing and per-event state lives in [`RouteCx`].
pub(crate) struct GlobalEventCx<'a> {
    pub window_state: &'a mut WindowState,
    /// The original OS event being processed.
    event: Event,
    /// The source element for the original event (usually the window root).
    source: ElementId,
}

impl<'a> GlobalEventCx<'a> {
    pub fn new(window_state: &'a mut WindowState, source: ElementId, event: Event) -> Self {
        Self {
            window_state,
            event,
            source,
        }
    }

    /// Route using the original OS event, with an optional causal event.
    pub fn route_normal(
        mut self,
        kind: RouteKind,
        triggered_by: Option<&Event>,
    ) -> Option<Dispatch> {
        Effect::batch(move || self.route(kind, OverrideKind::Normal { triggered_by }))
    }

    /// Routes this accessibility action event at `target` with all phases, then, unless a
    /// handler stopped it or prevented its default, runs floem's default for `action`.
    pub(crate) fn route_accessibility_action(self, target: ElementId, action: accesskit::Action) {
        self.with_route_cx(move |rcx| {
            let kind = RouteKind::Directed {
                target,
                phases: Phases::STANDARD,
            };
            let stopped = rcx.dispatch(kind).is_some();
            if stopped || rcx.prevent_default || target.owning_id().is_disabled() {
                return;
            }
            match action {
                accesskit::Action::Click => rcx
                    .pending_events
                    .push((kind, Event::Interaction(InteractionEvent::Click))),
                accesskit::Action::Focus => rcx.update_focus(target, false),
                accesskit::Action::Blur => {
                    if rcx.gcx.window_state.is_focused(target) {
                        rcx.clear_focus();
                    }
                }
                accesskit::Action::ScrollIntoView => target.owning_id().scroll_to(None),
                _ => {}
            }
        });
    }

    /// Routes the event like [`RouteKind::Directed`], but along the box tree: through the
    /// boxes that hold `target`'s box, rather than its view's ancestors.
    pub(crate) fn route_along_boxes(
        mut self,
        target: ElementId,
        phases: Phases,
    ) -> Option<Dispatch> {
        Effect::batch(move || {
            let kind = RouteKind::Directed { target, phases };
            let mut rcx = RouteCx::new(
                &mut self,
                &kind,
                OverrideKind::Normal { triggered_by: None },
            );
            let box_tree = rcx.gcx.window_state.box_tree.clone();
            let seq: Vec<Dispatch> =
                build_capture_bubble_path(target, &box_tree.borrow(), PathTree::Boxes)
                    .filter(|d| phases.matches(&d.phase))
                    .collect();
            rcx.dispatch = (!seq.is_empty()).then(|| Rc::from(seq));
            rcx.dispatch(kind)
        })
    }

    /// Create exactly one event scope for this event and run `f` inside it.
    pub fn with_route_cx<R>(mut self, f: impl FnOnce(&mut RouteCx<'_, 'a>) -> R) -> R {
        Effect::batch(move || {
            let mut rcx = RouteCx::new_event_scope(&mut self);
            f(&mut rcx)
        })
    }

    /// Core routing entry point. Creates a [`RouteCx`] scope for this event,
    /// dispatches it, then runs lifecycle hooks on drop.
    fn route(&mut self, kind: RouteKind, override_kind: OverrideKind) -> Option<Dispatch> {
        let mut rcx = RouteCx::new(self, &kind, override_kind);
        rcx.dispatch(kind)
        // RouteCx drops here → finish() → handle_default_behaviors,
        // process_pending_pointer_capture, flush_pending_events
    }

    /// Route the original OS window event. This is the primary entry point
    /// called once per OS event from the window handle.
    pub fn route_window_event(self) {
        self.with_route_cx(|rcx| {
            let event = rcx.event.clone();

            match &event {
                Event::PointerWheel(_) if rcx.gcx.window_state.gestures.is_routing() => {
                    rcx.dispatch_wheel_of_gesture();
                }
                Event::Pointer(_) | Event::PointerWheel(_) => {
                    // Pointer leave — clear all hover state.
                    let pointer = event.pointer_info();
                    let point = event.point();
                    let capture_target = pointer
                        .and_then(|pointer| pointer.pointer_id)
                        .and_then(|id| rcx.gcx.window_state.get_pointer_capture_target(id));
                    if let Some(at) = point.zip(pointer) {
                        rcx.gcx.window_state.last_pointer = at;
                        rcx.gcx.window_state.pointer_is_inside = true;
                    }
                    if let Event::Pointer(PointerEvent::Down(press)) = &event {
                        rcx.gcx.window_state.last_press =
                            press.pointer.pointer_id.zip(press.button);
                    }

                    if let Some(capture_target) = capture_target {
                        rcx.dispatch(RouteKind::Directed {
                            target: capture_target,
                            phases: Phases::STANDARD,
                        });
                    } else if let Some(point) = point {
                        rcx.dispatch(RouteKind::Spatial {
                            point: Some(point),
                            phases: Phases::STANDARD,
                        });
                    } else {
                        rcx.handle_pointer_state_updates();
                    }
                }
                Event::Key(ke) => {
                    let clicked = focus_of_click(rcx.gcx.window_state, &event);
                    rcx.dispatch(RouteKind::Focused {
                        phases: Phases::STANDARD,
                    });
                    rcx.click_by_key(ke, clicked);
                }
                Event::Ime(_) => {
                    rcx.dispatch(RouteKind::Focused {
                        phases: Phases::STANDARD,
                    });
                }
                Event::FileDrag(fde) => {
                    let phases = match fde {
                        FileDragEvent::Drop(_) => Phases::STANDARD,
                        _ => Phases::TARGET,
                    };
                    rcx.dispatch(RouteKind::Spatial {
                        point: Some(fde.logical_point()),
                        phases,
                    });
                }
                Event::Window(we) => {
                    if matches!(we, WindowEvent::ChangeUnderCursor)
                        && let Some(point) = rcx.gcx.window_state.hovers_at()
                    {
                        rcx.update_hover_from_point(point);
                    }
                    let listener_keys = event.listener_keys();
                    let mut interested: SmallVec<[ViewId; 64]> = SmallVec::new();
                    for key in &listener_keys {
                        if let Some(ids) = rcx.gcx.window_state.listeners.get(key) {
                            for &id in ids {
                                if !interested.contains(&id) {
                                    interested.push(id);
                                }
                            }
                        }
                    }

                    for id in interested {
                        rcx.dispatch(RouteKind::Directed {
                            target: id.element_id(),
                            phases: Phases::TARGET,
                        });
                    }
                }
                Event::PointerCapture(_)
                | Event::Focus(_)
                | Event::Interaction(_)
                | Event::Drag(_)
                | Event::Custom(_)
                | Event::Extracted => {
                    panic!("received {:?}, which is not an external event.", event);
                }
            }

            if let Event::Pointer(PointerEvent::Leave(_) | PointerEvent::Cancel(_)) = &event {
                rcx.gcx.window_state.pointer_is_inside = false;
                rcx.update_hover_from_path(&[]);
            }
        })
    }

    /// Update hover from a path without dispatching any event to views.
    /// Used by `file_drag_end` and similar external callers.
    pub fn update_hover_from_path(mut self, path: &[ElementId]) {
        Effect::batch(move || RouteCx::new_lifecycle(&mut self).update_hover_from_path(path));
    }

    /// Gives `element_id` the focus because the app asks for it, without dispatching an event to
    /// views. The focus shows as the one before it did.
    pub fn update_focus(mut self, element_id: ElementId) {
        Effect::batch(move || {
            let shows = self.window_state.keyboard_navigation;
            RouteCx::new_lifecycle(&mut self).move_focus(element_id, shows, false)
        });
    }

    /// Update focus from an already-built path without dispatching an event to views.
    pub fn clear_focus(mut self) {
        Effect::batch(move || RouteCx::new_lifecycle(&mut self).clear_focus());
    }

    /// Moves focus off a hidden or removed element; see [`RouteCx::leave_unavailable_focus`].
    pub fn leave_unavailable_focus(mut self) {
        Effect::batch(move || RouteCx::new_lifecycle(&mut self).leave_unavailable_focus());
    }
}

// ============================================================================
// Tier 2: RouteCx — per-event scope
// ============================================================================

/// Per-event context. One `RouteCx` exists for each event dispatched — whether
/// the original OS event or a synthetic event generated during processing.
///
/// Internal routing strategies (spatial → directed) happen as plain method calls
/// on the same `RouteCx`; they do not create a new scope. Lifecycle hooks
/// (`handle_default_behaviors`, pointer capture, pending flush) run exactly once
/// when this scope ends via [`Drop`].
pub(crate) struct RouteCx<'r, 'w> {
    pub gcx: &'r mut GlobalEventCx<'w>,
    /// The active event for this route scope (may be a synthetic override).
    pub event: Event,
    /// Visual hit path for the active event's point, if any.
    pub hit_path: Option<Rc<[ElementId]>>,
    /// The full dispatch sequence for this event (capture/target/bubble steps).
    /// Pre-built for directed routes; set after hit-test for spatial routes.
    pub dispatch: Option<Rc<[Dispatch]>>,
    pub source: ElementId,
    /// The event that caused this one, if synthetic.
    pub triggered_by: Option<&'r Event>,
    /// Events generated during dispatch that will each get their own `RouteCx`, the last one first.
    pending_events: SmallVec<[(RouteKind, Event); 8]>,
    /// Those of the focus, which come after the others and in order: a view that gives up the
    /// input method must not do so after the next one has asked for it. `prevent_default` drops
    /// them.
    pending_default_events: SmallVec<[(RouteKind, Event); 8]>,
    /// Guard against double-finish (e.g. explicit call + drop).
    finished: bool,
    prevent_default: bool,
    given: Given,
}

/// Which views an event has been given to, to the view itself or to an element of it.
#[derive(Default)]
struct Given {
    /// By its route, but for the capture phase.
    routed: SmallVec<[ViewId; 16]>,
    /// By [`EventCx::pass_to`], with what each made of it.
    passed: SmallVec<[(ViewId, Outcome); 2]>,
    /// Those that handle it now, in any phase.
    handling: SmallVec<[ViewId; 4]>,
}

impl Given {
    /// What `view` made of the event, if it has it already.
    fn answer(&self, view: ViewId) -> Option<Outcome> {
        let passed = self.passed.iter().find(|(id, _)| *id == view);
        let has_it = || self.routed.contains(&view) || self.handling.contains(&view);
        passed
            .map(|(_, outcome)| *outcome)
            .or_else(|| has_it().then_some(Outcome::Continue))
    }
}

// ============================================================================
// RouteCx — Construction
// ============================================================================

impl<'r, 'w> RouteCx<'r, 'w> {
    /// Full constructor. Sets up event/triggered_by, computes hit path,
    /// and pre-builds the dispatch sequence for directed routes.
    fn new(
        gcx: &'r mut GlobalEventCx<'w>,
        kind: &RouteKind,
        override_kind: OverrideKind<'r>,
    ) -> Self {
        let (event, triggered_by) = match override_kind {
            OverrideKind::Normal { triggered_by } => (gcx.event.clone(), triggered_by),
            OverrideKind::Synthetic {
                event,
                triggered_by,
            } => (event, triggered_by),
        };

        let source = gcx.source;

        // Compute the hit path if the event has a spatial point.
        let hit_path = event
            .point()
            .and_then(|point| hit_test(gcx.window_state.root_view_id, point));

        // Pre-build the dispatch sequence for non-TARGET directed routes so
        // EventCx handlers can inspect the full sequence.
        let dispatch = match kind {
            RouteKind::Directed { target, phases } if *phases != Phases::TARGET => {
                let box_tree = gcx.window_state.box_tree.borrow();
                let seq: Vec<Dispatch> =
                    build_capture_bubble_path(*target, &box_tree, PathTree::Logical)
                        .filter(|d| phases.matches(&d.phase))
                        .collect();
                drop(box_tree);
                if seq.is_empty() {
                    None
                } else {
                    Some(Rc::from(seq))
                }
            }
            _ => None,
        };

        Self {
            gcx,
            event,
            hit_path,
            dispatch,
            source,
            triggered_by,
            pending_events: SmallVec::new(),
            pending_default_events: SmallVec::new(),
            finished: false,
            prevent_default: false,
            given: Given::default(),
        }
    }

    /// Constructor for one-scope-per-event routing inside `route_window_event`.
    fn new_event_scope(gcx: &'r mut GlobalEventCx<'w>) -> Self {
        let event = gcx.event.clone();
        let source = gcx.source;
        let hit_path = event
            .point()
            .and_then(|point| hit_test(gcx.window_state.root_view_id, point));

        Self {
            gcx,
            event,
            hit_path,
            dispatch: None,
            source,
            triggered_by: None,
            pending_events: SmallVec::new(),
            pending_default_events: SmallVec::new(),
            finished: false,
            prevent_default: false,
            given: Given::default(),
        }
    }

    /// Lifecycle-only constructor. No dispatch sequence or hit path.
    /// Used for hover/focus updates and for the "no dispatch target" path in
    /// `route_window_event` — the scope still runs lifecycle hooks on drop.
    fn new_lifecycle(gcx: &'r mut GlobalEventCx<'w>) -> Self {
        let event = gcx.event.clone();
        let source = gcx.source;
        Self {
            gcx,
            event,
            hit_path: None,
            dispatch: None,
            source,
            triggered_by: None,
            pending_events: SmallVec::new(),
            pending_default_events: SmallVec::new(),
            finished: false,
            prevent_default: false,
            given: Given::default(),
        }
    }
}

// ============================================================================
// RouteCx — Dispatch (internal routing, no lifecycle hooks)
// ============================================================================

impl RouteCx<'_, '_> {
    /// Main dispatch entry point. Routes the event according to `kind`.
    /// Does NOT run lifecycle hooks — those run in [`finish`] via [`Drop`].
    pub(crate) fn dispatch(&mut self, kind: RouteKind) -> Option<Dispatch> {
        self.handle_pointer_state_updates();

        match kind {
            RouteKind::Directed { target, phases } => self.dispatch_directed(target, phases),
            RouteKind::Focused { phases } => {
                if let Some(target) = self.gcx.window_state.key_target() {
                    self.dispatch_directed(target, phases)
                } else if phases.contains(Phases::BROADCAST) {
                    self.dispatch_global(true);
                    None
                } else {
                    None
                }
            }
            RouteKind::Spatial { point, phases } => {
                let point = point.or_else(|| self.event.point());
                if let Some(point) = point {
                    self.dispatch_spatial(point, phases)
                } else {
                    None
                }
            }
            RouteKind::Subtree {
                target,
                respect_propagation,
            } => {
                self.dispatch_subtree(target, respect_propagation);
                None
            }
            RouteKind::Broadcast {
                respect_propagation,
            } => {
                self.dispatch_global(respect_propagation);
                None
            }
        }
    }

    /// Has `key` click `focus`, the view it was to click before it was dispatched, unless that one
    /// has taken it or its default is prevented.
    fn click_by_key(&mut self, key: &KeyEvent, focus: Option<ElementId>) {
        let window_state = &mut self.gcx.window_state;
        if self.prevent_default {
            if key.state == KeyState::Down {
                window_state.trigger_goes_up(key.code);
            }
        } else if let Some(focus) = focus.filter(|focus| window_state.is_trigger(key.code, *focus))
        {
            self.pending_events.push((
                RouteKind::Directed {
                    target: focus,
                    phases: Phases::STANDARD,
                },
                Event::Interaction(InteractionEvent::Click),
            ));
        }
    }

    /// Dispatch through the capture/target/bubble path to a specific target.
    /// Called directly by `dispatch_spatial` — no new RouteCx is created.
    pub(crate) fn dispatch_directed(
        &mut self,
        target: ElementId,
        phases: Phases,
    ) -> Option<Dispatch> {
        use crate::event::Phases;

        if self.hit_path.is_some() {
            // Enter/Leave events are hover notifications — they are the *result* of hover
            // tracking, not events that should trigger another round of hover recalculation.
            // Calling update_hover_from_path for them causes infinite recursion:
            // FileDragEvent::Enter → update_hover_from_path → push synthetic FileDragEvent::Enter
            // → route_synthetic → dispatch_directed → update_hover_from_path → ...
            let is_hover_notification = matches!(
                &self.event,
                Event::Pointer(PointerEvent::Enter(_) | PointerEvent::Leave(_))
                    | Event::FileDrag(FileDragEvent::Enter(_) | FileDragEvent::Leave(_))
            );
            let is_here = self.event.is_pointer() && self.gcx.window_state.pointer_is_inside;
            if (is_here || self.event.is_file_drag()) && !is_hover_notification {
                self.update_hover_from_point(self.event.point().unwrap());
            }
        }

        let result = if phases == Phases::TARGET {
            // Fast path: single target step, no need for the full ancestor chain.
            let d = Dispatch::target(target);
            let outcome = self.dispatch_event_cx(&d);
            if outcome.is_stop() { Some(d) } else { None }
        } else {
            // Use dispatch pre-built in new(), or build it now (spatial routes).
            if self.dispatch.is_none() {
                let box_tree = self.gcx.window_state.box_tree.borrow();
                let seq: Vec<Dispatch> =
                    build_capture_bubble_path(target, &box_tree, PathTree::Logical)
                        .filter(|d| phases.matches(&d.phase))
                        .collect();
                drop(box_tree);
                if !seq.is_empty() {
                    self.dispatch = Some(Rc::from(seq.as_slice()));
                }
            }

            if let Some(dispatch) = self.dispatch.clone() {
                run_dispatch(dispatch.iter().copied(), |d| self.dispatch_event_cx(&d))
            } else {
                None
            }
        };

        // Keyboard event not consumed by the focused view → fall back to global.
        if result.is_none() && phases.contains(Phases::BROADCAST) {
            self.dispatch_global(true);
            None
        } else {
            result
        }
    }

    /// Dispatches a wheel event along the path its gesture has taken, or lets it take one: to the
    /// view that has captured the pointer, or the one under it. If nobody stops it on its way, the
    /// scroll view that has the gesture gets it in any case.
    fn dispatch_wheel_of_gesture(&mut self) {
        let pointer = self.event.pointer_info();
        if let Some(at) = self.event.point().zip(pointer) {
            self.gcx.window_state.last_pointer = at;
            // Momentum goes on when the pointer has left.
            self.gcx.window_state.pointer_is_inside |= !self.event.is_momentum();
        }
        let path = self.gcx.window_state.gestures.path().or_else(|| {
            let captured = pointer
                .and_then(|pointer| pointer.pointer_id)
                .and_then(|id| self.gcx.window_state.get_pointer_capture_target(id));
            let hit = || self.hit_path.as_ref()?.last().copied();
            let target = captured.or_else(hit)?;
            let box_tree = self.gcx.window_state.box_tree.clone();
            let path = build_ancestor_chain(target, &box_tree.borrow(), PathTree::Logical);
            self.gcx.window_state.gestures.set_path(&path);
            Some(path)
        });
        let Some(path) = path else {
            return self.update_hover_from_path(&[]);
        };
        let target = path[0];
        self.dispatch = Some(DispatchSequenceIter::new(path).collect());
        let stopped = self.dispatch(RouteKind::Directed {
            target,
            phases: Phases::STANDARD,
        });
        // A view that passed the gesture on to its scroll view can be gone or hidden by now.
        let root = self.gcx.window_state.root_view_id;
        if stopped.is_none()
            && let Some(scroll) = self.gcx.window_state.gestures.scroll(root)
            && self.given.answer(scroll).is_none()
        {
            self.dispatch_event_cx(&Dispatch::target(scroll.element_id()));
        }
    }

    /// Spatial hit-test routing. Updates hover/focus/pointer state, then
    /// calls `dispatch_directed` on the same scope (no new RouteCx).
    fn dispatch_spatial(&mut self, point: Point, phases: Phases) -> Option<Dispatch> {
        if self.event.is_pointer_down()
            && std::mem::replace(&mut self.gcx.window_state.keyboard_navigation, false)
            && let Some(focused) = self
                .gcx
                .window_state
                .focus_state
                .current_path()
                .last()
                .copied()
        {
            self.gcx.window_state.mark_style_dirty_with(
                focused,
                StyleReason::with_selectors(StyleSelectors::FOCUS_VISIBLE),
            );
        }

        // Override hit path with spatial point (may differ from event point).
        let path = hit_test(self.gcx.window_state.root_view_id, point);
        self.hit_path = path.clone();

        let path = self.hit_path.clone().unwrap_or_default();

        if let Some(target) = path.last().copied() {
            // Build and cache the dispatch sequence for this target.
            if self.dispatch.is_none() {
                let box_tree = self.gcx.window_state.box_tree.borrow();
                let seq: Vec<Dispatch> =
                    build_capture_bubble_path(target, &box_tree, PathTree::Logical)
                        .filter(|d| phases.matches(&d.phase))
                        .collect();
                drop(box_tree);
                if !seq.is_empty() {
                    self.dispatch = Some(Rc::from(seq.as_slice()));
                }
            }
            // Direct call — same RouteCx, lifecycle runs once when outer scope drops.
            self.dispatch_directed(target, phases)
        } else {
            // no hit, update hover
            self.update_hover_from_path(&[]);
            None
        }
    }

    /// Dispatch to a target and all its descendants.
    fn dispatch_subtree(&mut self, target: ElementId, respect_propagation: bool) {
        let target_view_id = target.owning_id();
        self.dispatch_tree_recursive(target_view_id, respect_propagation);
    }

    /// Dispatch to all views in DOM order (global broadcast).
    fn dispatch_global(&mut self, respect_propagation: bool) {
        let root = self.gcx.window_state.root_view_id.element_id();
        self.dispatch_subtree(root, respect_propagation);
    }

    /// Recursive tree walk for subtree/broadcast dispatch.
    fn dispatch_tree_recursive(&mut self, view_id: ViewId, respect_propagation: bool) {
        let d = Dispatch::target(view_id.element_id());
        let outcome = self.dispatch_event_cx(&d);

        if respect_propagation && outcome.is_stop() {
            return;
        }

        for child_id in view_id.children() {
            self.dispatch_tree_recursive(child_id, respect_propagation);
        }
    }
}

// ============================================================================
// Tier 3: EventCx — per-node dispatch step (construction lives on RouteCx)
// ============================================================================

impl RouteCx<'_, '_> {
    /// Gives the event to the element of `dispatch_step`, unless a view on its way has passed it
    /// to the view of that one.
    pub fn dispatch_event_cx(&mut self, dispatch_step: &Dispatch) -> Outcome {
        let view = dispatch_step.owning_id;
        if self.given.passed.iter().any(|(id, _)| *id == view) {
            return Outcome::Continue;
        }
        if dispatch_step.phase != Phase::Capture {
            self.given.routed.push(view);
        }
        let mut cx = EventCx {
            window_state: self.gcx.window_state,
            event: Event::Extracted,
            window_event: &self.event,
            world_transform: Affine::IDENTITY,
            triggered_by: self.triggered_by,
            hit_path: self.hit_path.clone(),
            phase: dispatch_step.phase,
            target: dispatch_step.target_element_id,
            source: self.source,
            dispatch: self.dispatch.clone(),
            source_id: self.source,
            default_prevented: &mut self.prevent_default,
            stop_immediate: false,
            given: &mut self.given,
        };
        cx.enter()
    }
}

pub struct EventCx<'a> {
    pub window_state: &'a mut WindowState,
    /// An event transformed to the local coordinate space of the target node.
    ///
    /// A handler given to [`on_event`](crate::views::Decorators::on_event) and the methods like it
    /// has the event as its second argument, and not here.
    pub event: Event,
    /// The transform from window space to the local space of the target element.
    pub world_transform: Affine,
    /// The event that caused this synthetic event, if any. Not transformed.
    pub triggered_by: Option<&'a Event>,
    /// All visual IDs under the pointer for pointer events.
    pub hit_path: Option<Rc<[ElementId]>>,
    /// The event phase for this local event.
    pub phase: Phase,
    /// The target of this event.
    pub target: ElementId,
    /// The visual ID that is the source/origin of this event.
    pub source: ElementId,
    /// The full dispatch sequence for this event.
    pub dispatch: Option<Rc<[Dispatch]>>,
    /// The element that caused the event to be dispatched.
    pub source_id: ElementId,
    /// Whether preventDefault() was called (shared across all phases).
    default_prevented: &'a mut bool,
    /// Whether stopImmediatePropagation() was called.
    stop_immediate: bool,
    /// The event in the window's coordinates. A listener has [`Self::event`] taken out.
    window_event: &'a Event,
    given: &'a mut Given,
}

impl<'a> EventCx<'a> {
    /// Stop propagation to other listeners on this target AND to other nodes in the path.
    pub fn stop_immediate_propagation(&mut self) {
        self.stop_immediate = true;
    }

    /// Prevent any default actions for this event.
    pub fn prevent_default(&mut self) {
        *self.default_prevented = true;
    }

    /// The event in the window's coordinates, as [`Self::triggered_by`] has it.
    pub(crate) fn window_event(&self) -> &'a Event {
        self.window_event
    }

    /// Check if preventDefault() was called on this event.
    pub fn is_default_prevented(&self) -> bool {
        *self.default_prevented
    }

    /// Request pointer capture for this element.
    pub fn request_pointer_capture(&mut self, pointer_id: PointerId) -> bool {
        self.window_state
            .set_pointer_capture(pointer_id, self.target)
    }

    /// Request that this element start tracking a drag.
    ///
    /// Should be called in response to `PointerCaptureEvent::Gained`.
    pub fn start_drag(
        &mut self,
        drag_token: DragToken,
        config: crate::event::DragConfig,
        use_default_preview: bool,
    ) -> bool {
        let Some(Event::Pointer(PointerEvent::Down(pbe))) = self.triggered_by.as_ref() else {
            return false;
        };

        let pointer_id = drag_token.pointer_id();
        let element_id = self.target;

        if self.window_state.get_pointer_capture_target(pointer_id) != Some(element_id) {
            return false;
        };

        self.window_state.drag_tracker.request_drag(
            self.target,
            pbe.state.clone(),
            pbe.button,
            config,
            use_default_preview,
        )
    }

    /// Gives the event that is being handled to `view` too, at once, and returns whether that one
    /// lets it go on.
    ///
    /// `view` gets it as if it had been for that one: its listeners hear it and it does what it does
    /// by itself, such as scroll. The views above `view` do not get it. What floem makes of an
    /// event stays with the view it was for: a press and a release passed to a button give it no
    /// click, no focus and no `:active` style. A listener returns the answer, so that what `view`
    /// has no use for goes on from here:
    ///
    /// ```
    /// use floem::prelude::*;
    ///
    /// let text = Scroll::new(Label::new("A long text"));
    /// let scroll = text.view_id();
    /// // The wheel over the line numbers scrolls the text.
    /// let numbers = Label::new("1").on_event(listener::PointerWheel, move |cx, _| cx.pass_to(scroll));
    /// ```
    ///
    /// A view gets an event once. Passed to a view that has it already, or that handles it now, it
    /// goes no further, and the answer is the one that view gave. One that is still at it, or that
    /// got it on the event's own way, lets it go on. So does a view that is gone, disabled or in
    /// another window.
    pub fn pass_to(&mut self, view: ViewId) -> EventPropagation {
        if !view.is_valid() || view.root() != self.window_state.root_view_id {
            return EventPropagation::Continue;
        }
        let outcome = self.given.answer(view).unwrap_or_else(|| {
            let at = self.given.passed.len();
            self.given.passed.push((view, Outcome::Continue));
            let outcome = EventCx {
                window_state: self.window_state,
                event: Event::Extracted,
                window_event: self.window_event,
                world_transform: Affine::IDENTITY,
                triggered_by: self.triggered_by,
                hit_path: self.hit_path.clone(),
                phase: Phase::Target,
                target: view.element_id(),
                source: self.source,
                dispatch: self.dispatch.clone(),
                source_id: self.source_id,
                default_prevented: self.default_prevented,
                stop_immediate: false,
                given: self.given,
            }
            .enter();
            self.given.passed[at].1 = outcome;
            outcome
        });
        match outcome {
            Outcome::Continue => EventPropagation::Continue,
            Outcome::Stop => EventPropagation::Stop,
        }
    }

    /// Brings the event to the coordinates of the target and gives it to that.
    fn enter(&mut self) -> Outcome {
        if self.window_event.is_pointer()
            && self.target.is_view()
            && self.target.owning_id().pointer_events_none()
        {
            return Outcome::Continue;
        }
        let transform = self
            .window_state
            .box_tree
            .borrow_mut()
            .world_transform(self.target.0);
        let Some(transform) = transform else {
            // we are storing pending events so it's possible that a node becomes stale. if it
            // did, don't panic, just continue.
            return Outcome::Continue;
        };
        self.world_transform = transform.inverse();
        self.event = self.window_event.clone().transform(self.world_transform);
        self.given.handling.push(self.target.owning_id());
        let outcome = self.dispatch_one();
        self.given.handling.pop();
        outcome
    }

    fn dispatch_one(&mut self) -> Outcome {
        let listener_keys = self.event.listener_keys();
        if self.target.owning_id().has_disabled_any(&listener_keys) {
            return Outcome::Continue;
        }

        if self.target.is_view()
            && self.target.owning_id().is_disabled()
            && !self.event.allow_disabled()
        {
            return Outcome::Continue;
        }

        let leaving = VIEW_STORAGE.with(|s| {
            let s = s
                .try_borrow_mut()
                .expect("VIEW_STORAGE is already borrowed when calling view.event()");
            s.is_leaving(self.target.owning_id())
        });
        if leaving {
            return Outcome::Continue;
        }
        assert!(
            self.target.owning_id().state().try_borrow_mut().is_ok(),
            "ViewState is already borrowed when calling view.event()"
        );
        let view = self.target.owning_id().view();
        assert!(
            view.try_borrow_mut().is_ok(),
            "View is already borrowed when calling view.event()"
        );

        let mut stop_propagation = false;

        let view_result = match self.phase {
            Phase::Capture => view.borrow_mut().event_capture(self),
            Phase::Broadcast | Phase::Target | Phase::Bubble => view.borrow_mut().event(self),
        };

        // A key that the view uses itself is no click on it. A listener's stop only keeps the key
        // from other views.
        if (view_result.is_stop() || self.stop_immediate)
            && let Event::Key(key) = self.window_event
        {
            self.window_state.trigger_is_used(key.code, self.target);
        }

        if self.stop_immediate {
            return Outcome::Stop;
        }

        if view_result.is_stop() {
            stop_propagation = true;
        }

        if self.target.is_view() {
            for key in &listener_keys {
                let handlers = self
                    .target
                    .owning_id()
                    .state()
                    .borrow()
                    .event_listeners
                    .get(key)
                    .cloned();
                if let Some(handlers) = handlers {
                    for (handler, config) in handlers {
                        if !config.phases.matches(&self.phase) {
                            continue;
                        }
                        let result = (handler.borrow_mut())(self);
                        if result.is_stop() {
                            stop_propagation = true;
                        }
                        if self.stop_immediate {
                            return Outcome::Stop;
                        }
                    }
                }
            }
        }

        if stop_propagation {
            Outcome::Stop
        } else {
            Outcome::Continue
        }
    }
}

// ============================================================================
// RouteCx — Lifecycle
// ============================================================================

impl Drop for RouteCx<'_, '_> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.finish();
        }
    }
}

impl RouteCx<'_, '_> {
    /// Run lifecycle hooks for this event scope. Called by `Drop`.
    /// Guarded by `finished` so it only ever runs once.
    fn finish(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;

        if !self.prevent_default {
            self.handle_default_behaviors();
        }

        if let Some(pointer) = self.event.pointer_info()
            && let Some(pointer_id) = pointer.pointer_id
        {
            self.process_pending_pointer_capture(pointer_id);
        }

        self.flush_pending_events();
    }

    /// Route a synthetic event, carrying the current event as `triggered_by`.
    fn route_synthetic(&mut self, kind: RouteKind, event: Event) {
        let triggered_by = Some(&self.event);
        self.gcx.route(
            kind,
            OverrideKind::Synthetic {
                event,
                triggered_by,
            },
        );
    }

    /// Flush all pending events. Each gets its own [`RouteCx`] scope (and thus
    /// its own lifecycle), with the current event as `triggered_by`.
    fn flush_pending_events(&mut self) {
        let pending = std::mem::take(&mut self.pending_events);
        for (kind, event) in pending.into_iter().rev() {
            self.route_synthetic(kind, event);
        }
        let pending = std::mem::take(&mut self.pending_default_events);
        if !self.prevent_default {
            for (kind, event) in pending {
                self.route_synthetic(kind, event);
            }
        }
    }
}

// ============================================================================
// RouteCx — Default Behaviors
// ============================================================================

impl RouteCx<'_, '_> {
    /// Handle browser-style default behaviors: drag threshold, drag events,
    /// pointer-up capture release, tab/arrow navigation, context menus, etc.
    fn handle_default_behaviors(&mut self) {
        if self.event.is_pointer_down()
            && let Some(hit) = self.hit_path.as_ref().and_then(|path| path.last().copied())
        {
            self.focus_by_press(hit);
        }

        // Pointer move — check drag threshold and dispatch active-drag events.
        let pointer_move = match &self.event {
            Event::Pointer(PointerEvent::Move(pu)) => Some(pu.clone()),
            _ => None,
        };

        if let Some(pu) = pointer_move {
            let box_tree = self.gcx.window_state.box_tree.clone();
            let res = self
                .gcx
                .window_state
                .drag_tracker
                .check_threshold(&pu, &mut box_tree.borrow_mut());
            if let Some(drag_dispatch) = res {
                self.gcx.window_state.needs_box_tree_commit = true;
                self.dispatch_drag_event(drag_dispatch);
            }
            if let Some(active) = &self.gcx.window_state.drag_tracker.active_drag {
                let preview = active.dragging_preview.as_ref().map(|p| p.element_id);
                self.gcx.window_state.needs_box_tree_from_layout = true;
                let hit_path = match (preview, self.event.point()) {
                    (Some(placed), Some(point)) => {
                        hit_test_unplaced(self.gcx.window_state.root_view_id, point, placed)
                    }
                    _ => self.hit_path.clone(),
                };
                let hover_path = hit_path
                    .as_ref()
                    .map(|p| hit_path_to_dispatch_path(p, &box_tree.borrow()))
                    .unwrap_or_default();
                let drag_events = self
                    .gcx
                    .window_state
                    .drag_tracker
                    .on_pointer_move(&pu, &hover_path);
                for drag_event in drag_events {
                    self.dispatch_drag_event(drag_event);
                }
            }
        }

        // Pointer up — end drag and release capture, but for another button than the first when
        // the capture was taken with that. Which are down is not asked: when the system takes the
        // pointer over, to move the window, a button has no release.
        let pe = match &self.event {
            Event::Pointer(PointerEvent::Up(pe)) => Some(pe.clone()),
            _ => None,
        };
        if let Some(pe) = &pe {
            let released = pe.pointer.pointer_id.zip(pe.button);
            self.gcx
                .window_state
                .last_press
                .take_if(|press| Some(*press) == released);
        }
        let captured_by_another = pe.as_ref().is_some_and(|pe| {
            pe.pointer
                .pointer_id
                .is_some_and(|id| self.gcx.window_state.is_captured_by_another(id, pe.button))
        });
        if let Some(pe) = pe
            && !captured_by_another
        {
            let now = self.gcx.window_state.root_view_id.now();
            let drag_events = self.gcx.window_state.drag_tracker.on_pointer_up(&pe, now);
            let mut taken_by = None;
            for drag_event in drag_events {
                match drag_event {
                    DragEventDispatch::Target(target, DragTargetEvent::Drop(dropped)) => {
                        taken_by = self.dispatch_drop(target, dropped);
                        if taken_by.is_some() {
                            self.gcx.window_state.end_drag_in_place();
                        }
                    }
                    DragEventDispatch::Source(source, DragSourceEvent::End(mut end)) => {
                        end.other_element = taken_by;
                        self.dispatch_drag_event(DragEventDispatch::Source(
                            source,
                            DragSourceEvent::End(end),
                        ));
                    }
                    other => self.dispatch_drag_event(other),
                }
            }
            if let Some(pointer_id) = pe.pointer.pointer_id {
                self.gcx
                    .window_state
                    .release_pointer_capture_unconditional(pointer_id);
            }
        }

        // Pointer cancel — abort drag and release capture.
        let pi = match &self.event {
            Event::Pointer(PointerEvent::Cancel(pi)) => Some(*pi),
            _ => None,
        };
        if let Some(pi) = pi {
            let now = self.gcx.window_state.root_view_id.now();
            let drag_events = self
                .gcx
                .window_state
                .drag_tracker
                .on_pointer_cancel(pi, now);
            for drag_event in drag_events {
                self.dispatch_drag_event(drag_event);
            }
            if let Some(pointer_id) = pi.pointer_id {
                self.gcx
                    .window_state
                    .release_pointer_capture_unconditional(pointer_id);
            }
        }

        // Tab navigation.
        if let Event::Key(KeyEvent {
            event:
                KeyboardEvent {
                    key: Key::Named(NamedKey::Tab),
                    modifiers,
                    state: KeyState::Down,
                    ..
                },
            ..
        }) = &self.event
            && (modifiers.is_empty() || *modifiers == Modifiers::SHIFT)
        {
            let backwards = modifiers.contains(Modifiers::SHIFT);
            self.element_tab_navigation(backwards);
        }

        // Arrow navigation.
        let arrow_key = match &self.event {
            Event::Key(KeyEvent {
                event:
                    KeyboardEvent {
                        key:
                            Key::Named(
                                name @ (NamedKey::ArrowUp
                                | NamedKey::ArrowDown
                                | NamedKey::ArrowLeft
                                | NamedKey::ArrowRight),
                            ),
                        modifiers,
                        state: KeyState::Down,
                        ..
                    },
                ..
            }) if *modifiers == Modifiers::ALT => Some(*name),
            _ => None,
        };
        if let Some(arrow_key) = arrow_key {
            self.element_arrow_navigation(&arrow_key);
        }

        // Context / popout menus (platform-specific timing).
        let pbe = match &self.event {
            Event::Pointer(PointerEvent::Down(pbe)) if cfg!(target_os = "macos") => Some(pbe),
            Event::Pointer(PointerEvent::Up(pbe)) if !cfg!(target_os = "macos") => Some(pbe),
            _ => None,
        };
        if let Some(pbe) = pbe {
            self.handle_menu_events(&pbe.clone());
        }

        // Window close — close the window if not prevented.
        if matches!(&self.event, Event::Window(WindowEvent::CloseRequested)) {
            crate::Window::of_root(self.gcx.window_state.root_view_id).close();
        }
    }

    /// Helper: dispatch a `DragEventDispatch` variant as a synthetic route.
    fn dispatch_drag_event(&mut self, drag_dispatch: DragEventDispatch) {
        use crate::event::Phases;
        match drag_dispatch {
            DragEventDispatch::Source(source_id, drag_source_event) => {
                self.route_synthetic(
                    RouteKind::Directed {
                        target: source_id,
                        phases: Phases::TARGET,
                    },
                    Event::Drag(DragEvent::Source(drag_source_event)),
                );
            }
            DragEventDispatch::Target(target_id, drag_target_event) => {
                let phases = if drag_target_event.is_move() {
                    Phases::STANDARD
                } else {
                    Phases::TARGET
                };
                self.route_synthetic(
                    RouteKind::Directed {
                        target: target_id,
                        phases,
                    },
                    Event::Drag(DragEvent::Target(drag_target_event)),
                );
            }
        }
    }

    /// Sends a drop from `target` outwards until a view stops it, and returns the first view that
    /// took it: that stopped it or prevented its default.
    fn dispatch_drop(&mut self, target: ElementId, dropped: DragEndEvent) -> Option<ElementId> {
        let kind = RouteKind::Directed {
            target,
            phases: Phases::STANDARD,
        };
        let event = Event::Drag(DragEvent::Target(DragTargetEvent::Drop(dropped)));
        let mut rcx = RouteCx::new(
            self.gcx,
            &kind,
            OverrideKind::Synthetic {
                event,
                triggered_by: Some(&self.event),
            },
        );
        let steps = rcx.dispatch.clone()?;
        let mut taken_by = None;
        run_dispatch(steps.iter().copied(), |step| {
            let outcome = rcx.dispatch_event_cx(&step);
            if outcome.is_stop() || rcx.prevent_default {
                taken_by.get_or_insert(step.target_element_id);
            }
            outcome
        });
        taken_by
    }

    fn handle_menu_events(&mut self, pbe: &PointerButtonEvent) {
        let Some(button) = pbe.button else { return };
        let Some(hit) = self
            .hit_path
            .as_ref()
            .and_then(|p| p.last().copied())
            .filter(|id| id.is_view())
        else {
            return;
        };

        if button == PointerButton::Secondary
            && let Some((_, menu)) = nearest_menu(hit.owning_id(), listener::PointerUp, |state| {
                state.context_menu.clone()
            })
        {
            let position = pbe.state.logical_point();
            hit.owning_id()
                .window()
                .show_context_menu(menu(), Some(position));
        }

        if button == PointerButton::Primary
            && let Some((owner, menu)) =
                nearest_menu(hit.owning_id(), listener::PointerDown, |state| {
                    state.popout_menu.clone()
                })
        {
            let bounds = self
                .gcx
                .window_state
                .box_tree
                .borrow_mut()
                .world_bounds(owner.element_id().0)
                .unwrap_or_default();
            let bottom_left = Point::new(bounds.x0, bounds.y1);
            owner.window().show_context_menu(menu(), Some(bottom_left));
        }
    }
}

/// The nearest view from `view` up the path events take that is not disabled and has the menu
/// `menu_of` reads, with that menu. A view that has disabled `opened_by` is passed over.
fn nearest_menu(
    view: ViewId,
    opened_by: impl EventListenerTrait,
    menu_of: impl Fn(&ViewState) -> Option<Rc<MenuCallback>>,
) -> Option<(ViewId, Rc<MenuCallback>)> {
    let mut current = Some(view);
    while let Some(id) = current {
        if !id.is_disabled()
            && !id.has_disabled_pointer(opened_by)
            && let Some(menu) = menu_of(&id.state().borrow())
        {
            return Some((id, menu));
        }
        current = VIEW_STORAGE.with_borrow(|storage| storage.logical_parent_view(id));
    }
    None
}

// ============================================================================
// RouteCx — Pointer Capture Processing
// ============================================================================

impl RouteCx<'_, '_> {
    /// Process pending pointer capture changes.
    ///
    /// Fires `LostPointerCapture` to the old target, then `GainedPointerCapture`
    /// to the new target, matching Chromium's two-phase capture model.
    pub(crate) fn process_pending_pointer_capture(&mut self, pointer_id: PointerId) {
        let current_target = self.gcx.window_state.get_pointer_capture_target(pointer_id);
        let pending_target = self.gcx.window_state.get_pending_capture_target(pointer_id);

        if current_target == pending_target {
            return;
        }

        if let Some(old_target) = current_target {
            self.gcx.window_state.remove_active_capture(pointer_id);
            let event = Event::PointerCapture(PointerCaptureEvent::Lost(pointer_id));
            self.gcx
                .window_state
                .mark_style_dirty_selector(old_target, StyleSelector::Active);
            self.route_synthetic(
                RouteKind::Directed {
                    target: old_target,
                    phases: Phases::TARGET,
                },
                event,
            );
        }

        if let Some(new_target) = pending_target
            && !new_target.owning_id().is_hidden()
        {
            self.gcx
                .window_state
                .set_active_capture(pointer_id, new_target);
            let event =
                Event::PointerCapture(PointerCaptureEvent::Gained(super::DragToken(pointer_id)));
            self.gcx
                .window_state
                .mark_style_dirty_selector(new_target, StyleSelector::Active);
            self.route_synthetic(
                RouteKind::Directed {
                    target: new_target,
                    phases: Phases::TARGET,
                },
                event,
            );

            if new_target.owning_id().is_hidden() {
                self.gcx.window_state.remove_active_capture(pointer_id);
                self.gcx
                    .window_state
                    .mark_style_dirty_selector(new_target, StyleSelector::Active);
                let event = Event::PointerCapture(PointerCaptureEvent::Lost(pointer_id));
                self.route_synthetic(
                    RouteKind::Directed {
                        target: new_target,
                        phases: Phases::TARGET,
                    },
                    event,
                );
            }
        }
    }
}

// ============================================================================
// RouteCx — Focus Management
// ============================================================================

impl RouteCx<'_, '_> {
    /// Update focus to a new element, firing FocusGained/FocusLost events.
    pub fn update_focus(&mut self, element_id: ElementId, keyboard_navigation: bool) {
        self.move_focus(element_id, keyboard_navigation, keyboard_navigation);
    }

    /// Moves the focus to `element_id` for Tab or an arrow key, and has the scroll views around it
    /// show it.
    fn focus_by_key(&mut self, element_id: ElementId) {
        self.update_focus(element_id, true);
        element_id
            .owning_id()
            .add_update_message(crate::message::UpdateMessage::ScrollTo {
                id: element_id,
                rect: None,
                is_focus: true,
            });
    }

    /// `keyboard_navigation` is whether the focus shows as the keyboard's, and `by_keyboard` whether
    /// a key moves it there.
    fn move_focus(&mut self, element_id: ElementId, keyboard_navigation: bool, by_keyboard: bool) {
        let new_focus = self.resolve_focus_targets(element_id, |box_tree, id| {
            if by_keyboard {
                Self::is_effectively_keyboard_navigable(box_tree, id)
            } else {
                Self::is_effectively_focusable(box_tree, id)
            }
        });
        if !new_focus.is_empty() {
            self.set_focus_path(new_focus, keyboard_navigation, by_keyboard);
        }
    }

    /// Gives the focus to what a press on `hit` is for: the nearest view from there up that can
    /// have the focus and has not disabled the press.
    fn focus_by_press(&mut self, hit: ElementId) {
        let new_focus = self.resolve_focus_targets(hit, |box_tree, id| {
            Self::is_effectively_focusable(box_tree, id)
                && !id.owning_id().has_disabled_pointer(listener::PointerDown)
        });
        self.set_focus_path(new_focus, false, false);
    }

    fn set_focus_path(
        &mut self,
        mut new_focus: SmallVec<[ElementId; 16]>,
        keyboard_navigation: bool,
        by_keyboard: bool,
    ) {
        new_focus.reverse();

        let old_focus_path: SmallVec<[ElementId; 16]> = self
            .gcx
            .window_state
            .focus_state
            .current_path()
            .iter()
            .copied()
            .collect();
        let old_focus = self
            .gcx
            .window_state
            .focus_state
            .current_path()
            .last()
            .copied();

        let old_keyboard_navigation = self.gcx.window_state.keyboard_navigation;

        if old_focus == new_focus.last().copied() {
            self.gcx.window_state.keyboard_navigation = keyboard_navigation;
            if let Some(focus) = old_focus
                && old_keyboard_navigation != keyboard_navigation
            {
                self.gcx.window_state.mark_style_dirty_with(
                    focus,
                    StyleReason::with_selectors(StyleSelectors::FOCUS_VISIBLE),
                );
            }
            return;
        }
        self.gcx.window_state.focus_state.update_path(&new_focus);
        self.gcx.window_state.sync_focus_scope_records(
            &old_focus_path,
            old_focus,
            old_keyboard_navigation,
        );

        for old in old_focus_path {
            self.gcx
                .window_state
                .mark_style_dirty_selector(old, StyleSelector::FocusWithin);
        }
        for new in &new_focus {
            self.gcx
                .window_state
                .mark_style_dirty_selector(*new, StyleSelector::FocusWithin);
        }

        if let Some(old) = old_focus {
            self.gcx.window_state.mark_style_dirty_with(
                old,
                StyleReason::with_selectors(StyleSelectors::FOCUS_VISIBLE | StyleSelectors::FOCUS),
            );
            self.pending_default_events.push((
                RouteKind::Directed {
                    target: old,
                    phases: Phases::STANDARD,
                },
                Event::Focus(FocusEvent::Lost),
            ));
        }

        if let Some(new_focus) = new_focus.last().copied() {
            self.gcx.window_state.last_focused_element = Some(new_focus);
            self.gcx.window_state.mark_style_dirty_with(
                new_focus,
                StyleReason::with_selectors(StyleSelectors::FOCUS_VISIBLE | StyleSelectors::FOCUS),
            );
            self.pending_default_events.push((
                RouteKind::Directed {
                    target: new_focus,
                    phases: Phases::STANDARD,
                },
                Event::Focus(FocusEvent::Gained(by_keyboard)),
            ));
        }

        self.gcx.window_state.keyboard_navigation = keyboard_navigation;
    }

    pub fn clear_focus(&mut self) {
        let old_focus_path: SmallVec<[ElementId; 16]> = self
            .gcx
            .window_state
            .focus_state
            .current_path()
            .iter()
            .copied()
            .collect();
        let old_focus = self
            .gcx
            .window_state
            .focus_state
            .current_path()
            .last()
            .copied();
        self.gcx.window_state.focus_state.clear();
        let old_keyboard_navigation = self.gcx.window_state.keyboard_navigation;
        self.gcx.window_state.sync_focus_scope_records(
            &old_focus_path,
            old_focus,
            old_keyboard_navigation,
        );

        for old in old_focus_path {
            self.gcx
                .window_state
                .mark_style_dirty_selector(old, StyleSelector::FocusWithin);
        }

        if let Some(old) = old_focus {
            self.gcx.window_state.mark_style_dirty_with(
                old,
                StyleReason::with_selectors(StyleSelectors::FOCUS_VISIBLE | StyleSelectors::FOCUS),
            );
            self.pending_default_events.push((
                RouteKind::Directed {
                    target: old,
                    phases: Phases::STANDARD,
                },
                Event::Focus(FocusEvent::Lost),
            ));
        }
    }

    /// The index on the focus path of the first element that is removed or hidden, if any.
    fn unavailable_focus_cut(box_tree: &BoxTree, path: &[ElementId]) -> Option<usize> {
        path.iter()
            .position(|&id| !id.owning_id().is_valid() || !Self::is_visible(box_tree, id))
    }

    /// Where focus goes when an element on the focus path is hidden or removed: `None` while
    /// every element on it is in the window and visible, else the index on the path of the
    /// nearest focusable element above the first that is not, or `Some(None)` with none.
    pub(crate) fn unavailable_focus_fallback(
        box_tree: &BoxTree,
        path: &[ElementId],
    ) -> Option<Option<usize>> {
        let cut = Self::unavailable_focus_cut(box_tree, path)?;
        Some(
            path[..cut]
                .iter()
                .rposition(|&id| Self::is_effectively_focusable(box_tree, id)),
        )
    }

    /// The element the outermost restore scope at or below `cut` on `path` recorded, with its
    /// keyboard-navigation state, while it is in the window, visible and focusable.
    fn focus_to_restore(&self, path: &[ElementId], cut: usize) -> Option<(ElementId, bool)> {
        let window_state = &self.gcx.window_state;
        let record = path[cut..].iter().find_map(|&id| {
            window_state
                .focus_scope_records
                .iter()
                .find(|record| record.scope == id)
        })?;
        let focus = record.focus?;
        if !focus.owning_id().is_valid() {
            return None;
        }
        let box_tree = window_state.box_tree.borrow();
        Self::is_effectively_focusable(&box_tree, focus)
            .then_some((focus, record.keyboard_navigation))
    }

    /// Moves focus off a focused element that is hidden or removed, or under one that is. The
    /// outermost restore scope closing with it returns focus to what it recorded, when that is
    /// still available; otherwise focus goes to the nearest focusable element above, else is
    /// cleared. A removed element gets no `FocusLost`.
    pub fn leave_unavailable_focus(&mut self) {
        let path: SmallVec<[ElementId; 16]> = self
            .gcx
            .window_state
            .focus_state
            .current_path()
            .iter()
            .copied()
            .collect();
        let Some(&old) = path.last() else {
            return;
        };
        let cut = {
            let box_tree = self.gcx.window_state.box_tree.borrow();
            Self::unavailable_focus_cut(&box_tree, &path)
        };
        let Some(cut) = cut else {
            return;
        };
        let (new_path, keyboard_navigation): (SmallVec<[ElementId; 16]>, bool) =
            match self.focus_to_restore(&path, cut) {
                Some((focus, keyboard_navigation)) => {
                    let mut new_path =
                        self.resolve_focus_targets(focus, Self::is_effectively_focusable);
                    new_path.reverse();
                    (new_path, keyboard_navigation)
                }
                None => {
                    let box_tree = self.gcx.window_state.box_tree.borrow();
                    let end = path[..cut]
                        .iter()
                        .rposition(|&id| Self::is_effectively_focusable(&box_tree, id))
                        .map_or(0, |index| index + 1);
                    (path[..end].iter().copied().collect(), false)
                }
            };
        let old_keyboard_navigation = self.gcx.window_state.keyboard_navigation;
        self.gcx.window_state.focus_state.update_path(&new_path);
        let old_valid = old.owning_id().is_valid();
        self.gcx.window_state.sync_focus_scope_records(
            &path,
            old_valid.then_some(old),
            old_keyboard_navigation,
        );
        for id in path.iter().chain(new_path.iter()) {
            if id.owning_id().is_valid() {
                self.gcx
                    .window_state
                    .mark_style_dirty_selector(*id, StyleSelector::FocusWithin);
            }
        }
        if old_valid {
            self.gcx.window_state.mark_style_dirty_with(
                old,
                StyleReason::with_selectors(StyleSelectors::FOCUS_VISIBLE | StyleSelectors::FOCUS),
            );
            self.pending_default_events.push((
                RouteKind::Directed {
                    target: old,
                    phases: Phases::STANDARD,
                },
                Event::Focus(FocusEvent::Lost),
            ));
        }
        if let Some(&new_focus) = new_path.last() {
            self.gcx.window_state.last_focused_element = Some(new_focus);
            self.gcx.window_state.mark_style_dirty_with(
                new_focus,
                StyleReason::with_selectors(StyleSelectors::FOCUS_VISIBLE | StyleSelectors::FOCUS),
            );
            self.pending_default_events.push((
                RouteKind::Directed {
                    target: new_focus,
                    phases: Phases::STANDARD,
                },
                Event::Focus(FocusEvent::Gained(false)),
            ));
        }
        self.gcx.window_state.keyboard_navigation = keyboard_navigation;
    }

    #[inline]
    fn is_visible(box_tree: &BoxTree, id: ElementId) -> bool {
        box_tree
            .flags(id.0)
            .is_some_and(|flags| flags.contains(NodeFlags::VISIBLE))
    }

    #[inline]
    fn is_effectively_focusable(box_tree: &BoxTree, id: ElementId) -> bool {
        Self::is_visible(box_tree, id)
            && box_tree
                .focus_nav_meta(id.0)
                .is_some_and(|focus| focus.is_focusable() && focus.enabled)
    }

    #[inline]
    fn is_effectively_keyboard_navigable(box_tree: &BoxTree, id: ElementId) -> bool {
        Self::is_visible(box_tree, id)
            && box_tree
                .focus_nav_meta(id.0)
                .is_some_and(|focus| focus.is_keyboard_navigable() && focus.enabled)
    }

    /// Walk up from `target` to find the first ancestor (or self) that is
    /// visible and focusable (or keyboard-navigable if using keyboard nav).
    fn resolve_focus_targets(
        &self,
        target: ElementId,
        can_focus: impl Fn(&BoxTree, ElementId) -> bool,
    ) -> SmallVec<[ElementId; 16]> {
        let box_tree = self.gcx.window_state.box_tree.borrow();
        let ancestors = build_ancestor_chain(target, &box_tree, PathTree::Logical);

        let Some(focus_at) = ancestors.iter().position(|&id| can_focus(&box_tree, id)) else {
            return SmallVec::new();
        };

        ancestors[focus_at..].iter().copied().collect()
    }
}

// ============================================================================
// RouteCx — Keyboard Navigation
// ============================================================================
//
// Keyboard navigation is split into two paths:
// - Tab/Shift+Tab: linear traversal in focus order.
// - Arrow keys: directional traversal with spatial filtering.
//
// Data model:
// - Candidates are represented as `FocusEntry<ElementId>`.
// - Full-space candidates come from `WindowState::keyboard_focus_space()` (cached).
// - Directional candidates are built from box-tree `intersect_rect` as a fast prefilter.
//
// Ordering model:
// - Explicit `FocusEntry.order` wins when present.
// - Otherwise Tab goes by the order of the views in their tree, wherever they are on the screen.
//
// Group model:
// - If the current focused element has a `group`, traversal first attempts that group.
// - If no result is found, traversal falls back to the full candidate space.
//
// Semantics:
// - Tab from no active focus starts at the beginning/end of tab order (Chrome-like behavior).
// - Arrow navigation does not wrap (`WrapMode::Never`).

impl RouteCx<'_, '_> {
    /// The elements of `entries`, which are in the order of the views, in the order of Tab: those
    /// with an `order` of their own first.
    fn tab_order(entries: &[FocusEntry<ElementId>]) -> SmallVec<[&FocusEntry<ElementId>; 64]> {
        let mut stops: SmallVec<[_; 64]> = entries.iter().filter(|entry| entry.enabled).collect();
        stops.sort_by_key(|entry| (entry.order.is_none(), entry.order));
        stops
    }

    /// Resolve a starting element for directional keyboard navigation.
    ///
    /// Fallback chain:
    /// 1. Current active focus (if present).
    /// 2. Last focused element (if still keyboard-navigable and enabled).
    /// 3. Topmost keyboard-navigable element under last pointer position.
    /// 4. Root element.
    ///
    /// This preserves user intent after transient blur while still allowing
    /// pointer context to seed navigation when no focus history is valid.
    #[inline]
    fn keyboard_navigation_origin(
        &self,
        box_tree: &mut BoxTree,
        root_element_id: ElementId,
    ) -> ElementId {
        if let Some(current_focus) = self
            .gcx
            .window_state
            .focus_state
            .current_path()
            .last()
            .copied()
        {
            return current_focus;
        }

        if let Some(last_focused) = self.gcx.window_state.last_focused_element
            && Self::is_effectively_keyboard_navigable(box_tree, last_focused)
        {
            return last_focused;
        }

        let pointer_point = self.gcx.window_state.last_pointer.0;
        box_tree
            .hit_test_visual_stack(
                root_element_id.0,
                pointer_point,
                QueryFilter::new().visible(),
            )
            .into_iter()
            .rev()
            .filter_map(|node| box_tree.element_id_of(node))
            .find(|&id| Self::is_effectively_keyboard_navigable(box_tree, id))
            .unwrap_or(root_element_id)
    }

    /// Convert box-tree metadata + world rect into a `FocusEntry`.
    #[inline]
    fn push_focus_entry(
        node_meta: ElementMeta,
        rect: Rect,
        out: &mut SmallVec<[FocusEntry<ElementId>; 64]>,
    ) {
        let focus = node_meta.focus;
        out.push(FocusEntry {
            id: node_meta.element_id,
            rect,
            order: focus.order,
            group: focus.group,
            enabled: focus.enabled,
            scope_depth: focus.scope_depth,
        });
    }

    /// Build directional candidates by spatial intersection.
    ///
    /// This is used as a high-performance first pass for arrow navigation.
    /// It intentionally avoids building the full focus space for every key press.
    #[inline]
    fn collect_keyboard_focus_entries_in_rect(
        box_tree: &mut BoxTree,
        rect: Rect,
        out: &mut SmallVec<[FocusEntry<ElementId>; 64]>,
    ) {
        let nodes: SmallVec<[understory_box_tree::NodeId; 64]> = box_tree
            .intersect_rect(rect, QueryFilter::new().visible())
            .collect();
        for node in nodes {
            let Some(meta) = box_tree.element_meta(node) else {
                continue;
            };
            if !meta.focus.is_keyboard_navigable() || !meta.focus.enabled {
                continue;
            }
            let Some(rect) = box_tree.world_bounds(node) else {
                continue;
            };
            Self::push_focus_entry(meta, rect, out);
        }
    }

    /// The innermost contain scope on the focus path.
    fn containing_scope(&self) -> Option<ElementId> {
        let window_state = &self.gcx.window_state;
        if window_state.contain_scopes.is_empty() {
            return None;
        }
        window_state
            .focus_state
            .current_path()
            .iter()
            .rev()
            .find(|id| window_state.contain_scopes.contains(id))
            .copied()
    }

    /// The entries that are `scope` or below it in the view tree.
    fn entries_inside(
        box_tree: &BoxTree,
        entries: impl Iterator<Item = FocusEntry<ElementId>>,
        scope: ElementId,
    ) -> SmallVec<[FocusEntry<ElementId>; 64]> {
        entries
            .filter(|entry| {
                build_ancestor_chain(entry.id, box_tree, PathTree::Logical).contains(&scope)
            })
            .collect()
    }

    /// Handle Tab / Shift+Tab keyboard focus traversal.
    ///
    /// - With nothing focused it goes to the first or the last stop.
    /// - From a stop it goes to the next, and from the last to the first. In a `group` of more
    ///   than one it stays in the group.
    /// - From a focused view that is no stop it goes on from where that view stands.
    ///
    /// Candidates come from the cached full focus space to minimize repeated
    /// tree walks and allocations during key-repeat.
    pub(crate) fn element_tab_navigation(&mut self, backwards: bool) {
        let focus = self
            .gcx
            .window_state
            .focus_state
            .current_path()
            .last()
            .copied();
        let scope = self.containing_scope();
        let window_state = &mut *self.gcx.window_state;
        let box_tree = window_state.box_tree.clone();
        let entries = window_state.keyboard_focus_space().nodes;
        let contained = scope
            .map(|scope| Self::entries_inside(&box_tree.borrow(), entries.iter().cloned(), scope));
        let entries = contained.as_deref().unwrap_or(entries);
        let mut stops = Self::tab_order(entries);

        let current = stops.iter().position(|stop| Some(stop.id) == focus);
        let next = if let Some(at) = current {
            let group = stops[at].group;
            let is_with = |stop: &&FocusEntry<ElementId>| stop.group == group;
            let at = if group.is_some() && stops.iter().filter(|stop| is_with(stop)).count() > 1 {
                stops.retain(|stop| is_with(stop));
                stops.iter().position(|stop| Some(stop.id) == focus)
            } else {
                Some(at)
            };
            at.map(|at| match backwards {
                true => at.checked_sub(1).unwrap_or(stops.len() - 1),
                false => (at + 1) % stops.len(),
            })
        } else {
            let mut box_tree = box_tree.borrow_mut();
            let from = focus.filter(|&focus| Self::is_visible(&box_tree, focus));
            let from = from.and_then(|focus| {
                let meta = box_tree.element_meta(focus.0)?.focus;
                (meta.is_focusable() && meta.enabled).then_some((focus, meta.order))
            });
            // How many stops come before the focused view.
            let before = from.map(|(focus, order)| {
                let earlier = crate::window::state::elements_before(&mut box_tree, focus);
                let key = (order.is_none(), order);
                let is_before = |stop: &&&FocusEntry<ElementId>| {
                    let stop_key = (stop.order.is_none(), stop.order);
                    stop_key < key || stop_key == key && earlier.contains(&stop.id)
                };
                stops.iter().filter(is_before).count()
            });
            match (before, backwards) {
                (Some(before), true) => before.checked_sub(1),
                (Some(before), false) => Some(before).filter(|&at| at < stops.len()),
                (None, _) => None,
            }
            .or(if backwards {
                stops.len().checked_sub(1)
            } else {
                Some(0)
            })
        };
        let next = next.and_then(|at| stops.get(at)).map(|stop| stop.id);
        drop(stops);

        if let Some(next) = next {
            self.focus_by_key(next);
        }
    }

    /// Handle directional arrow-key focus traversal.
    ///
    /// Behavior:
    /// - Builds a directional half-plane rectangle from the focused element center.
    /// - Collects candidates via box-tree `intersect_rect` (fast spatial prefilter).
    /// - Ensures current focus is present in the candidate set for stable policy behavior.
    /// - Runs directional policy with no wrap (`WrapMode::Never`).
    /// - Falls back to cached full focus space if the directional subset yields no target.
    ///
    /// Group semantics mirror tab traversal: group-first, then global fallback.
    pub(crate) fn element_arrow_navigation(&mut self, key: &NamedKey) {
        let direction = match key {
            NamedKey::ArrowUp => FocusNavigation::Up,
            NamedKey::ArrowDown => FocusNavigation::Down,
            NamedKey::ArrowLeft => FocusNavigation::Left,
            NamedKey::ArrowRight => FocusNavigation::Right,
            _ => return,
        };

        let root_element_id = self.gcx.window_state.root_view_id.element_id();
        let mut box_tree = self.gcx.window_state.box_tree.borrow_mut();
        let current_focus = self.keyboard_navigation_origin(&mut box_tree, root_element_id);
        let current_group = box_tree
            .focus_nav_meta(current_focus.0)
            .and_then(|m| m.group);
        let current_rect = box_tree.world_bounds(current_focus.0);
        let root_rect = box_tree.world_bounds(root_element_id.0);

        let directional_rect = current_rect.zip(root_rect).map(|(origin, root)| {
            let center = origin.center();
            match direction {
                FocusNavigation::Up => Rect::new(root.x0, root.y0, root.x1, center.y),
                FocusNavigation::Down => Rect::new(root.x0, center.y, root.x1, root.y1),
                FocusNavigation::Left => Rect::new(root.x0, root.y0, center.x, root.y1),
                FocusNavigation::Right => Rect::new(center.x, root.y0, root.x1, root.y1),
                _ => root,
            }
        });

        let scope = self.containing_scope();
        let mut entries: SmallVec<[FocusEntry<ElementId>; 64]> = SmallVec::new();
        if let Some(rect) = directional_rect {
            Self::collect_keyboard_focus_entries_in_rect(&mut box_tree, rect, &mut entries);
            if !entries.iter().any(|entry| entry.id == current_focus)
                && Self::is_effectively_keyboard_navigable(&box_tree, current_focus)
                && let Some(meta) = box_tree.element_meta(current_focus.0)
                && let Some(rect) = box_tree.world_bounds(current_focus.0)
            {
                Self::push_focus_entry(meta, rect, &mut entries);
            }
        }
        if let Some(scope) = scope {
            entries = Self::entries_inside(&box_tree, entries.iter().cloned(), scope);
        }

        let policy = DefaultPolicy {
            wrap: WrapMode::Never,
        };
        let mut next = if entries.is_empty() {
            None
        } else if let Some(group) = current_group {
            let grouped: SmallVec<[FocusEntry<ElementId>; 64]> = entries
                .iter()
                .filter(|&e| e.group == Some(group))
                .cloned()
                .collect();
            if grouped.iter().any(|e| e.id == current_focus) {
                let grouped_space = FocusSpace {
                    nodes: &grouped,
                    autofocus: None,
                };
                policy
                    .next(current_focus, direction, &grouped_space)
                    .or_else(|| {
                        let space = FocusSpace {
                            nodes: &entries,
                            autofocus: None,
                        };
                        policy.next(current_focus, direction, &space)
                    })
            } else {
                let space = FocusSpace {
                    nodes: &entries,
                    autofocus: None,
                };
                policy.next(current_focus, direction, &space)
            }
        } else {
            let space = FocusSpace {
                nodes: &entries,
                autofocus: None,
            };
            policy.next(current_focus, direction, &space)
        };

        if next.is_none() {
            drop(box_tree);
            let box_tree = self.gcx.window_state.box_tree.clone();
            let space = self.gcx.window_state.keyboard_focus_space();
            let contained = scope.map(|scope| {
                Self::entries_inside(&box_tree.borrow(), space.nodes.iter().cloned(), scope)
            });
            let space = FocusSpace {
                nodes: contained.as_deref().unwrap_or(space.nodes),
                autofocus: None,
            };
            if !space.nodes.is_empty() {
                next = policy.next(current_focus, direction, &space);
            }
        } else {
            drop(box_tree);
        }

        if let Some(next) = next {
            self.focus_by_key(next);
        }
    }
}

// ============================================================================
// RouteCx — Hover State Management
// ============================================================================

impl RouteCx<'_, '_> {
    pub(crate) fn update_hover_from_point(&mut self, point: Point) {
        let path = match hit_test(self.gcx.window_state.root_view_id, point) {
            Some(p) => p,
            None => return,
        };

        let chain =
            hit_path_to_dispatch_path(path.as_ref(), &self.gcx.window_state.box_tree.borrow());

        self.update_hover_from_path(&chain);
    }

    pub(crate) fn update_hover_from_path(&mut self, path: &[ElementId]) {
        if matches!(&self.event, Event::FileDrag(FileDragEvent::Drop(..))) {
            // Drop: clear hover, re-enter with pointer enters.
            let leave_events = self.gcx.window_state.hover_state.update_path(&[]);
            for event in leave_events {
                #[expect(irrefutable_let_patterns)]
                if let HoverEvent::Leave(target) | HoverEvent::Enter(target) = &event {
                    self.gcx
                        .window_state
                        .mark_style_dirty_selector(*target, StyleSelector::FileHover);
                }
            }
            let enter_events = self.gcx.window_state.hover_state.update_path(path);
            Self::push_hover_events(
                &mut self.pending_events,
                enter_events,
                false,
                self.gcx.window_state,
            );
        } else if matches!(&self.event, Event::FileDrag(FileDragEvent::Enter(..))) {
            // Drag start: pointer leaves then file-drag enters.
            let leave_events = self.gcx.window_state.hover_state.update_path(&[]);
            Self::push_hover_events(
                &mut self.pending_events,
                leave_events,
                false,
                self.gcx.window_state,
            );
            let enter_events = self.gcx.window_state.hover_state.update_path(path);
            Self::push_hover_events(
                &mut self.pending_events,
                enter_events,
                true,
                self.gcx.window_state,
            );
        } else {
            let events = self.gcx.window_state.hover_state.update_path(path);
            let use_file_drag = self.gcx.window_state.files_over.is_some();
            Self::push_hover_events(
                &mut self.pending_events,
                events,
                use_file_drag,
                self.gcx.window_state,
            );
        }
        self.gcx.window_state.needs_cursor_resolution = true;
    }

    fn push_hover_events(
        pending: &mut SmallVec<[(RouteKind, Event); 8]>,
        events: impl IntoIterator<Item = HoverEvent<ElementId>>,
        use_file_drag: bool,
        window_state: &mut WindowState,
    ) {
        let selector = if use_file_drag {
            StyleSelector::FileHover
        } else {
            StyleSelector::Hover
        };
        for event in events {
            match event {
                HoverEvent::Enter(target) => {
                    window_state.mark_style_dirty_selector(target, selector);
                    let event = if use_file_drag {
                        if let Some((paths, position)) = &window_state.files_over {
                            Event::FileDrag(FileDragEvent::Enter(
                                crate::event::FileDragEnterEvent {
                                    paths: paths.clone(),
                                    position: *position,
                                },
                            ))
                        } else {
                            Event::Pointer(PointerEvent::Enter(window_state.last_pointer.1))
                        }
                    } else {
                        Event::Pointer(PointerEvent::Enter(window_state.last_pointer.1))
                    };
                    pending.push((
                        RouteKind::Directed {
                            target,
                            phases: Phases::TARGET,
                        },
                        event,
                    ));
                }
                HoverEvent::Leave(target) => {
                    window_state.mark_style_dirty_selector(target, selector);
                    let event = if use_file_drag {
                        let at = window_state.files_over.as_ref().map(|(_, at)| *at);
                        Event::FileDrag(FileDragEvent::Leave(crate::event::FileDragLeaveEvent {
                            position: at.unwrap_or_default(),
                        }))
                    } else {
                        Event::Pointer(PointerEvent::Leave(window_state.last_pointer.1))
                    };
                    pending.push((
                        RouteKind::Directed {
                            target,
                            phases: Phases::TARGET,
                        },
                        event,
                    ));
                }
            }
        }
    }

    fn handle_pointer_state_updates(&mut self) {
        static START_TIME: LazyLock<Instant> = LazyLock::new(Instant::now);

        // Handle keyboard "active" trigger behavior for focused elements.
        // This implements a *toggle-on-repeat* model:
        //
        //  • First key press  → toggles active state
        //  • Each auto-repeat → toggles again
        //  • Key release      → always clears active state
        //
        // This is used to drive the :active style selector for keyboard interaction.
        if let Event::Key(key) = &self.event {
            // Only specific keys are considered "activation" keys.
            // These match typical UI semantics (button activation via keyboard).
            // In a view that edits text they are typed. One may have got the focus since the press.
            let focus_state = &self.gcx.window_state.focus_state;
            let focus = focus_state.current_path().last();
            let types = focus.is_some_and(|focus| {
                let owner = focus.owning_id();
                owner.is_valid() && owner.state().borrow().edits_text
            });
            if matches!(
                key.code,
                KeyCode::NumpadEnter | KeyCode::Enter | KeyCode::Space
            ) && (key.state == KeyState::Up || !types)
            {
                match key.state {
                    // Initial key press (non-repeat):
                    // Toggle the active state.
                    KeyState::Down if !key.repeat => {
                        self.gcx.window_state.key_trigger_state ^= true;
                        self.gcx.window_state.trigger_goes_down(key.code);
                    }

                    // Auto-repeat while key is held:
                    // Continue toggling so styles can animate/pulse.
                    KeyState::Down if key.repeat => {
                        self.gcx.window_state.key_trigger_state ^= true;
                    }

                    // Key release:
                    // Always clear the active state to avoid stuck :active styles.
                    KeyState::Up => {
                        self.gcx.window_state.key_trigger_state = false;
                    }

                    _ => {}
                }

                // Mark the entire focused path as needing :active selector recomputation.
                // This ensures:
                //  • The focused element updates immediately
                //  • Any ancestor selectors depending on :active also refresh
                for element_id in self.gcx.window_state.focus_state.clone().current_path() {
                    self.gcx
                        .window_state
                        .mark_style_dirty_selector(*element_id, StyleSelector::Active);
                }
            }
        }

        let Event::Pointer(pe) = &self.event else {
            return;
        };

        // A cancel has no place, and a release may be outside of the window, where nothing is
        // hit. Either ends the press.
        let ended = match pe {
            PointerEvent::Cancel(pointer) => Some(pointer.pointer_id),
            PointerEvent::Up(event) if self.hit_path.is_none() => Some(event.pointer.pointer_id),
            _ => None,
        };
        if let Some(pointer_id) = ended {
            let pointer_id = pointer_id.map(|p| p.get_inner());
            if let Some(canceled) = self.gcx.window_state.click_state.cancel(pointer_id) {
                for target in canceled.target.iter() {
                    self.gcx
                        .window_state
                        .mark_style_dirty_selector(*target, StyleSelector::Active);
                }
            }
            return;
        }
        let Some((point, path)) = pe.logical_point().zip(self.hit_path.clone()) else {
            return;
        };

        match pe {
            PointerEvent::Down(PointerButtonEvent {
                button, pointer, ..
            }) => {
                let click_path = {
                    let box_tree = self.gcx.window_state.box_tree.borrow();
                    hit_path_to_dispatch_path(path.as_ref(), &box_tree)
                };

                for hit in click_path.iter() {
                    self.gcx
                        .window_state
                        .mark_style_dirty_selector(*hit, StyleSelector::Active);
                }
                self.gcx.window_state.click_state.on_down(
                    pointer.pointer_id.map(|p| p.get_inner()),
                    button.map(|b| b as u8),
                    click_path,
                    point,
                    Instant::now().duration_since(*START_TIME).as_millis() as u64,
                );

                // Touch pointers get implicit capture on pointer down.
                // An explicit capture requested by handlers in the same dispatch can still
                // override this pending target before capture is processed.
                if pointer.pointer_type == PointerType::Touch
                    && let Some(pointer_id) = pointer.pointer_id
                    && let Some(target) = path.last().copied()
                {
                    self.gcx
                        .window_state
                        .set_pointer_capture(pointer_id, target);
                }
            }
            PointerEvent::Up(release) => {
                let release = release.clone();
                self.handle_click_events(&path, point, &release);
            }
            PointerEvent::Move(pu) => {
                self.gcx.window_state.last_pointer = (pu.current.logical_point(), pu.pointer);
                let _exceeded_nodes = self.gcx.window_state.click_state.on_move(
                    pu.pointer.pointer_id.map(|p| p.get_inner()),
                    pu.current.logical_point(),
                );
                // if let Some(element_ids) = exceeded_nodes {
                //     for id in element_ids
                //         .iter()
                //         .filter(|id| id.is_view())
                //         .map(|id| id.owning_id())
                //     {
                //         self.gcx.window_state.style_dirty.insert(id);
                //     }
                // }
            }
            _ => {}
        }
    }

    fn handle_click_events(
        &mut self,
        new_path: &[ElementId],
        point: Point,
        release: &PointerButtonEvent,
    ) {
        let new_path = {
            let box_tree = self.gcx.window_state.box_tree.borrow();
            hit_path_to_dispatch_path(new_path, &box_tree)
        };
        let hit_path_len = new_path.len();
        let res = self.gcx.window_state.click_state.on_up(
            release.pointer.pointer_id.map(|p| p.get_inner()),
            release.button.map(|b| b as u8),
            &new_path,
            point,
            Instant::now().duration_since(*START_TIME).as_millis() as u64,
        );

        for hit in new_path.iter() {
            self.gcx
                .window_state
                .mark_style_dirty_selector(*hit, StyleSelector::Active);
        }

        match res {
            ClickResult::Click(click_hit) => {
                for target in click_hit.iter() {
                    self.gcx
                        .window_state
                        .mark_style_dirty_selector(*target, StyleSelector::Active);
                }
                self.push_interaction_events(click_hit.last().copied(), release);
            }
            ClickResult::Suppressed(Some(og_target)) => {
                let common_ancestor_idx = og_target
                    .iter()
                    .zip(new_path.iter())
                    .position(|(a, b)| a != b)
                    .unwrap_or(og_target.len().min(hit_path_len));
                if common_ancestor_idx > 0 {
                    let common_path = &new_path[..common_ancestor_idx];
                    self.push_interaction_events(common_path.last().copied(), release);
                    for target in &og_target.iter().as_slice()[common_ancestor_idx..] {
                        self.gcx
                            .window_state
                            .mark_style_dirty_selector(*target, StyleSelector::Active);
                    }
                } else {
                    for target in og_target.iter() {
                        self.gcx
                            .window_state
                            .mark_style_dirty_selector(*target, StyleSelector::Active);
                    }
                }
            }
            ClickResult::Suppressed(None) => {}
        }
    }

    fn push_interaction_events(&mut self, target: Option<ElementId>, release: &PointerButtonEvent) {
        if let Some(id) = target {
            self.gcx
                .window_state
                .mark_style_dirty_selector(id, StyleSelector::Active);
            let route_kind = RouteKind::Directed {
                target: id,
                phases: Phases::STANDARD,
            };
            if release.button == Some(PointerButton::Secondary) {
                self.pending_events.push((
                    route_kind,
                    Event::Interaction(InteractionEvent::SecondaryClick),
                ));
            } else if is_first_button(release) {
                // The last one pushed is sent first.
                if release.state.count == 2 {
                    self.pending_events.push((
                        route_kind,
                        Event::Interaction(InteractionEvent::DoubleClick),
                    ));
                }
                self.pending_events
                    .push((route_kind, Event::Interaction(InteractionEvent::Click)));
            }
        }
    }
}

/// What a key clicks: the view with the focus, if it had it as the key went down.
fn focus_of_click(window_state: &WindowState, event: &Event) -> Option<ElementId> {
    let focus = *window_state.focus_state.current_path().last()?;
    window_state.clicks_by_key(focus, event).then_some(focus)
}

impl Event {
    fn is_momentum(&self) -> bool {
        matches!(self, Self::PointerWheel(wheel) if wheel.source == ScrollSource::Momentum)
    }

    fn pointer_info(&self) -> Option<PointerInfo> {
        match self {
            Self::Pointer(event) => Some(event.pointer_info()),
            Self::PointerWheel(event) => Some(event.pointer),
            _ => None,
        }
    }
}

trait PointerButtonExt {
    fn pointer_info(&self) -> PointerInfo;
    fn logical_point(&self) -> Option<Point>;
}
impl PointerButtonExt for PointerEvent {
    fn pointer_info(&self) -> PointerInfo {
        match self {
            Self::Down(pointer_button_event) | Self::Up(pointer_button_event) => {
                pointer_button_event.pointer
            }
            Self::Move(pointer_update) => pointer_update.pointer,
            Self::Cancel(pointer_info) | Self::Enter(pointer_info) | Self::Leave(pointer_info) => {
                *pointer_info
            }
            Self::Scroll(pointer_scroll_event) => pointer_scroll_event.pointer,
            Self::Gesture(pointer_gesture_event) => pointer_gesture_event.pointer,
        }
    }
    fn logical_point(&self) -> Option<Point> {
        match self {
            Self::Down(pointer_button_event) | Self::Up(pointer_button_event) => {
                Some(pointer_button_event.state.logical_point())
            }
            Self::Move(pointer_update) => Some(pointer_update.current.logical_point()),
            Self::Scroll(pointer_scroll_event) => Some(pointer_scroll_event.state.logical_point()),
            Self::Gesture(pointer_gesture_event) => {
                Some(pointer_gesture_event.state.logical_point())
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::view::ParentView;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    use super::hit_path_to_dispatch_path_from_chain;
    use crate::event::{Event, EventPropagation, listener};
    use crate::event::{EventCallbackConfig, Phases};
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::paint::PaintEntry;
    use crate::unit::UnitExt;
    use crate::views::slider::Slider;
    use crate::views::{Decorators, Empty, Overlay, Scroll, Stack, scroll::ScrollChanged};
    use crate::{HasViewId, IntoView};
    use crate::{ViewId, ViewRef};
    use peniko::{Brush, color::palette::css, kurbo::Rect};
    use smallvec::smallvec;
    use ui_events::keyboard::{Code, Key, KeyState, KeyboardEvent, Location, Modifiers, NamedKey};
    use ui_events::pointer::{PointerEvent, PointerId, PointerInfo, PointerType};
    use winit::event::{ElementState, FingerId};

    type Log = Rc<RefCell<Vec<String>>>;

    /// Records every pointer-down step that reaches the view as `"<phase>:<name>"`.
    fn logged<V: Decorators>(view: V, name: &'static str, log: &Log) -> V::Intermediate {
        let log = log.clone();
        view.on_event_with_config(
            listener::PointerDown,
            EventCallbackConfig {
                phases: Phases::STANDARD,
            },
            move |cx, _| {
                log.borrow_mut().push(format!("{:?}:{name}", cx.phase));
                EventPropagation::Continue
            },
        )
    }

    #[test]
    fn a_file_dropped_goes_outwards_until_one_stops_it_and_a_file_moved_does_not() {
        use crate::event::{EventCx, FileDragDropEvent, FileDragMoveEvent};

        let log = Log::default();
        let heard_here = log.clone();
        let view = move |_| {
            let log = heard_here;
            let heard = |name: &str, then: EventPropagation| {
                let (log, name) = (log.clone(), name.to_string());
                move |_: &mut EventCx, _: &FileDragDropEvent| {
                    log.borrow_mut().push(name.clone());
                    then
                }
            };
            let moved = |name: &str| {
                let (log, name) = (log.clone(), format!("{name} move"));
                move |_: &mut EventCx, _: &FileDragMoveEvent| log.borrow_mut().push(name.clone())
            };
            let inner = Empty::new()
                .style(|s| s.size(50., 50.))
                .on_event(
                    listener::FileDragDrop,
                    heard("inner", EventPropagation::Continue),
                )
                .on_event_cont(listener::FileDragMove, moved("inner"));
            let target = Stack::new().children(inner).on_event(
                listener::FileDragDrop,
                heard("target", EventPropagation::Stop),
            );
            let target = target.on_event_cont(listener::FileDragMove, moved("target"));
            Stack::new().children(target).on_event(
                listener::FileDragDrop,
                heard("around", EventPropagation::Stop),
            )
        };
        let mut app = crate::Application::new_headless(Default::default())
            .open_window(view, None)
            .run_headless();
        app.settle().unwrap();
        app.drop_files(app.windows()[0], (10., 10.).into(), ["a.txt"]);
        let moves = ["inner move", "inner move"];
        assert_eq!(*log.borrow(), [&moves[..], &["inner", "target"]].concat());
    }

    fn press_tab(harness: &mut HeadlessHarness) {
        harness.dispatch_event(Event::Key(
            KeyboardEvent {
                key: Key::Named(NamedKey::Tab),
                code: Code::Tab,
                modifiers: Modifiers::default(),
                location: Location::Standard,
                is_composing: false,
                repeat: false,
                state: KeyState::Down,
            }
            .into(),
        ));
    }

    /// The path a pointer down at `(x, y)` takes through the logged views.
    fn pointer_down_path(harness: &mut HeadlessHarness, log: &Log, x: f64, y: f64) -> Vec<String> {
        log.borrow_mut().clear();
        harness.pointer_down(x, y);
        harness.pointer_up(x, y);
        log.borrow().clone()
    }

    fn capture_target_bubble(ancestors: &[&str], target: &str) -> Vec<String> {
        let capture = ancestors.iter().map(|a| format!("Capture:{a}"));
        let bubble = ancestors.iter().rev().map(|a| format!("Bubble:{a}"));
        capture
            .chain([format!("Target:{target}")])
            .chain(bubble)
            .collect()
    }

    #[test]
    fn a_pointer_down_is_captured_down_and_bubbled_up_through_every_ancestor() {
        let log = Log::default();
        let root = TestRoot::new();
        let view = logged(
            Stack::new()
                .children((logged(
                    Stack::new()
                        .children((logged(
                            Empty::new().style(|s| s.size(20.0, 20.0)),
                            "leaf",
                            &log,
                        ),))
                        .style(|s| s.size(50.0, 50.0)),
                    "parent",
                    &log,
                ),))
                .style(|s| s.size(100.0, 100.0)),
            "grandparent",
            &log,
        );
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

        assert_eq!(
            pointer_down_path(&mut harness, &log, 10.0, 10.0),
            capture_target_bubble(&["grandparent", "parent"], "leaf")
        );
    }

    #[test]
    fn a_fixed_view_bubbles_through_its_ancestors_even_outside_its_parents_bounds() {
        let log = Log::default();
        let root = TestRoot::new();
        let view = logged(
            Stack::new()
                .children((logged(
                    Stack::new()
                        .children((logged(
                            Empty::new().style(|s| {
                                s.fixed().inset_left(60.0).inset_top(60.0).size(20.0, 20.0)
                            }),
                            "fixed",
                            &log,
                        ),))
                        .style(|s| s.size(20.0, 20.0)),
                    "parent",
                    &log,
                ),))
                .style(|s| s.size(40.0, 40.0)),
            "grandparent",
            &log,
        );
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

        assert_eq!(
            pointer_down_path(&mut harness, &log, 70.0, 70.0),
            capture_target_bubble(&["grandparent", "parent"], "fixed")
        );
    }

    #[test]
    fn a_view_in_a_scroll_bubbles_through_the_scroll() {
        let log = Log::default();
        let root = TestRoot::new();
        let view = logged(
            Scroll::new(logged(
                Stack::new()
                    .children((logged(
                        Empty::new().style(|s| s.size(20.0, 20.0)),
                        "leaf",
                        &log,
                    ),))
                    .style(|s| s.size(100.0, 400.0)),
                "content",
                &log,
            ))
            .style(|s| s.size(100.0, 100.0)),
            "scroll",
            &log,
        );
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

        assert_eq!(
            pointer_down_path(&mut harness, &log, 10.0, 10.0),
            capture_target_bubble(&["scroll", "content"], "leaf")
        );
    }

    #[test]
    fn overlay_content_does_not_bubble_to_the_view_that_declared_it() {
        let log = Log::default();
        let root = TestRoot::new();
        let view = logged(
            Stack::new()
                .children((logged(
                    Overlay::new().children(logged(
                        Empty::new().style(|s| s.size(40.0, 40.0)),
                        "content",
                        &log,
                    )),
                    "overlay",
                    &log,
                ),))
                .style(|s| s.size(100.0, 100.0)),
            "opener",
            &log,
        );
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);

        assert_eq!(
            pointer_down_path(&mut harness, &log, 10.0, 10.0),
            capture_target_bubble(&["overlay"], "content")
        );
    }

    #[test]
    fn a_click_on_unfocusable_overlay_content_does_not_focus_the_declaring_view() {
        let root = TestRoot::new();
        let opener = Stack::new()
            .children((Overlay::new().children(Empty::new().style(|s| s.size(40.0, 40.0))),))
            .style(|s| s.size(100.0, 100.0).focusable());
        let opener_id = opener.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, opener, 100.0, 100.0);

        harness.click(10.0, 10.0);
        assert!(
            !harness.is_focused(opener_id),
            "a click on overlay content focused the view that declared the overlay"
        );

        harness.click(80.0, 80.0);
        assert!(
            harness.is_focused(opener_id),
            "a click on the declaring view's own area should focus it"
        );
    }

    #[test]
    fn overlay_content_tabs_where_the_overlay_stands() {
        let root = TestRoot::new();
        let tab_stop = || {
            Empty::new().style(|s| {
                s.absolute()
                    .inset(0.0)
                    .size(20.0, 20.0)
                    .keyboard_navigable()
            })
        };
        let (a, b, in_overlay) = (tab_stop(), tab_stop(), tab_stop());
        let ids = [a.view_id(), b.view_id(), in_overlay.view_id()];
        let opener = Stack::new()
            .children((
                a,
                Overlay::new()
                    .children(in_overlay)
                    .style(|s| s.absolute().inset(0.0)),
                b,
            ))
            .style(|s| s.size(100.0, 100.0));
        let mut harness = HeadlessHarness::new_with_size(root, opener, 100.0, 100.0);

        let mut order = Vec::new();
        for _ in 0..3 {
            press_tab(&mut harness);
            order.push(ids.iter().position(|&id| harness.is_focused(id)));
        }
        assert_eq!(
            order,
            [Some(0), Some(2), Some(1)],
            "Tab order across views at one position, by index into [a, b, in_overlay]"
        );
    }

    #[test]
    fn an_overlay_of_the_window_tabs_behind_its_style_parent() {
        let root = TestRoot::new();
        let stop = || Empty::new().style(|s| s.size(20.0, 20.0).keyboard_navigable());
        let (a, in_a, b, of_a, of_a_too, of_none) =
            (stop(), stop(), stop(), stop(), stop(), stop());
        let ids = [&a, &in_a, &of_a, &of_a_too, &b, &of_none].map(|view| view.view_id());
        let [_, _, of_a_id, of_a_too_id, _, _] = ids;
        let owner = Stack::new().children((a, in_a));
        let owner_id = owner.view_id();
        let mut harness =
            HeadlessHarness::new_with_size(root, Stack::new().children((owner, b)), 100.0, 100.0);
        let window = owner_id.window();
        for overlay in [of_none, of_a, of_a_too] {
            window.add_overlay(|| overlay);
        }
        of_a_id.set_style_parent(owner_id);
        of_a_too_id.set_style_parent(owner_id);
        harness.rebuild();

        let tabbed = |harness: &mut HeadlessHarness| {
            ids.map(|_| {
                press_tab(harness);
                let at = ids.iter().position(|&id| harness.is_focused(id));
                at.expect("a stop has the focus")
            })
        };
        assert_eq!(tabbed(&mut harness), [0, 1, 2, 3, 4, 5]);
        of_a_id.clear_style_parent();
        // Behind the last overlay now, from which Tab goes on.
        assert_eq!(tabbed(&mut harness), [2, 0, 1, 3, 4, 5]);
        of_a_id.set_style_parent(owner_id);
        assert_eq!(tabbed(&mut harness), [0, 1, 2, 3, 4, 5]);
    }

    /// Moves `child`'s box under `new_parent`'s, after its children, leaving the view tree as it is.
    fn move_box(harness: &mut HeadlessHarness, child: ViewId, new_parent: ViewId) {
        child
            .box_tree()
            .borrow_mut()
            .reparent(child.element_id().0, Some(new_parent.element_id().0));
        crate::event::path::clear_hit_test_cache();
        harness.rebuild();
    }

    fn tab_stop(name: &'static str, log: &Log) -> (ViewId, impl IntoView) {
        let view = Empty::new().style(|s| {
            s.absolute()
                .inset(0.0)
                .size(20.0, 20.0)
                .keyboard_navigable()
        });
        (view.view_id(), logged(view, name, log))
    }

    /// `p` holds `c` and `q` holds `d`, all at the window's top-left corner, with `c`'s box moved
    /// under `q`'s after `d`.
    fn c_boxed_under_q(log: &Log) -> (HeadlessHarness, ViewId, ViewId) {
        let root = TestRoot::new();
        let (c_id, c) = tab_stop("c", log);
        let (d_id, d) = tab_stop("d", log);
        let holder = |child, name| {
            let view = Stack::new()
                .children((child,))
                .style(|s| s.absolute().inset(0.0).size(40.0, 40.0));
            (view.view_id(), logged(view, name, log))
        };
        let (_, p) = holder(c.into_any(), "p");
        let (q_id, q) = holder(d.into_any(), "q");
        let view = logged(
            Stack::new()
                .children((p, q))
                .style(|s| s.size(100.0, 100.0)),
            "top",
            log,
        );
        let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
        move_box(&mut harness, c_id, q_id);
        (harness, c_id, d_id)
    }

    /// The `c_boxed_under_q` shape with `p` and `q` focusable and `c` not: views `[top, p, q, c]`.
    fn unfocusable_c_boxed_under_focusable_q() -> (HeadlessHarness, [ViewId; 4]) {
        let root = TestRoot::new();
        let c = Empty::new().style(|s| s.absolute().inset(0.0).size(20.0, 20.0));
        let c_id = c.view_id();
        let d = Empty::new().style(|s| s.absolute().inset(0.0).size(20.0, 20.0));
        let holder = |child: crate::AnyView| {
            Stack::new()
                .children((child,))
                .style(|s| s.absolute().inset(0.0).size(40.0, 40.0).focusable())
        };
        let p = holder(c.into_any());
        let p_id = p.view_id();
        let q = holder(d.into_any());
        let q_id = q.view_id();
        let top = Stack::new()
            .children((p, q))
            .style(|s| s.size(100.0, 100.0));
        let top_id = top.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, top, 100.0, 100.0);
        move_box(&mut harness, c_id, q_id);
        (harness, [top_id, p_id, q_id, c_id])
    }

    #[test]
    fn a_click_focuses_the_nearest_focusable_logical_ancestor_not_box_ancestor() {
        let (mut harness, [_, p, q, _]) = unfocusable_c_boxed_under_focusable_q();

        harness.click(10.0, 10.0);
        assert!(harness.is_focused(p), "the logical parent is focused");
        assert!(!harness.is_focused(q), "the box parent is not focused");
    }

    #[test]
    fn hover_follows_a_views_logical_ancestors_not_its_box_ancestors() {
        let (mut harness, [top, p, q, c]) = unfocusable_c_boxed_under_focusable_q();

        harness.pointer_move(10.0, 10.0);
        let hovered: Vec<bool> = [top, p, q, c]
            .iter()
            .map(|&id| harness.is_hovered(id))
            .collect();
        assert_eq!(
            hovered,
            [true, true, false, true],
            "hovered, of [top, p, q, c]"
        );
    }

    #[test]
    fn events_bubble_through_a_views_logical_parent_not_its_box_parent() {
        let log = Log::default();
        let (mut harness, _, _) = c_boxed_under_q(&log);

        assert_eq!(
            pointer_down_path(&mut harness, &log, 10.0, 10.0),
            capture_target_bubble(&["top", "p"], "c")
        );
    }

    #[test]
    fn views_at_one_position_tab_in_view_tree_order_whatever_their_boxes() {
        let log = Log::default();
        let (mut harness, c, d) = c_boxed_under_q(&log);

        let gathered: Vec<ViewId> = harness.with_window(|window| {
            window
                .window_state
                .keyboard_focus_space()
                .nodes
                .iter()
                .map(|entry| entry.id.owning_id())
                .collect()
        });
        assert_eq!(gathered, [c, d], "views gathered for keyboard focus");

        let mut order = Vec::new();
        for _ in 0..2 {
            press_tab(&mut harness);
            order.push([c, d].iter().position(|&id| harness.is_focused(id)));
        }
        assert_eq!(order, [Some(0), Some(1)], "Tab order by index into [c, d]");
    }

    #[test]
    fn scroll_to_moves_the_scroll_that_holds_the_views_box() {
        let root = TestRoot::new();
        let scrolled = Rc::new(RefCell::new(Vec::<&'static str>::new()));
        let target_ref = ViewRef::new();
        let scroll_with = |holder: Stack, name: &'static str| {
            let scrolled = scrolled.clone();
            let content = Stack::new()
                .children((Empty::new().style(|s| s.size(100.0, 200.0)), holder))
                .style(|s| s.flex_col().size(100.0, 400.0));
            Scroll::new(content)
                .style(|s| s.size(100.0, 60.0))
                .on_event_stop(ScrollChanged::listener(), move |_, change| {
                    if change.offset != peniko::kurbo::Vec2::ZERO {
                        scrolled.borrow_mut().push(name)
                    }
                })
        };
        let p = Stack::new()
            .children((Empty::new()
                .view_ref(target_ref)
                .style(|s| s.size(20.0, 20.0)),))
            .style(|s| s.size(100.0, 20.0));
        let q = Stack::new()
            .children((Empty::new().style(|s| s.size(20.0, 20.0)),))
            .style(|s| s.size(100.0, 20.0));
        let q_id = q.view_id();
        let view = Stack::new()
            .children((scroll_with(p, "logical"), scroll_with(q, "boxes")))
            .style(|s| s.size(200.0, 60.0));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 60.0);
        let target = target_ref.get_untracked().expect("the target is built");
        move_box(&mut harness, target, q_id);

        target.scroll_to(None);
        harness.rebuild();

        assert_eq!(*scrolled.borrow(), ["boxes"], "scrolls that moved");
    }

    /// Ten stops of 20 in a scroll of 60, which is 100 down in a scroll of 80.
    fn stops_in_two_scrolls() -> (HeadlessHarness, Vec<ViewId>, impl Fn() -> [f64; 2]) {
        let offsets = [(); 2].map(|_| Rc::new(Cell::new(0.0)));
        let scroll = |content: Stack, height: f64, offset: &Rc<Cell<f64>>| {
            let offset = offset.clone();
            Scroll::new(content.style(|s| s.flex_col()))
                .style(move |s| s.size(100.0, height).flex_shrink(0.0))
                .on_event_stop(ScrollChanged::listener(), move |_, change| {
                    offset.set(change.offset.y)
                })
        };
        let root = TestRoot::new();
        let stop = |_| Empty::new().style(|s| s.size(100.0, 20.0).keyboard_navigable());
        let stops: Vec<_> = (0..10).map(stop).collect();
        let ids = stops.iter().map(|stop| stop.view_id()).collect();
        let inner = scroll(Stack::new().children(stops), 60.0, &offsets[1]);
        let above = Empty::new().style(|s| s.size(100.0, 100.0).flex_shrink(0.0));
        let content = Stack::new().children((above, inner));
        let outer = scroll(content, 80.0, &offsets[0]);
        let harness = HeadlessHarness::new_with_size(root, outer, 100.0, 80.0);
        (harness, ids, move || [offsets[0].get(), offsets[1].get()])
    }

    #[test]
    fn tab_scrolls_to_a_view_that_is_out_of_sight_and_no_further() {
        let (mut harness, stops, offsets) = stops_in_two_scrolls();
        // The outer one shows 80: at first none of the stops.
        for (n, expected) in [[40.0, 0.0], [60.0, 0.0], [80.0, 0.0], [80.0, 20.0]]
            .into_iter()
            .enumerate()
        {
            press_tab(&mut harness);
            harness.rebuild();
            assert!(harness.is_focused(stops[n]));
            assert_eq!(offsets(), expected, "at stop {n}");
        }
    }

    #[test]
    fn an_arrow_key_scrolls_to_the_view_it_focuses() {
        let (mut harness, stops, offsets) = stops_in_two_scrolls();
        press_tab(&mut harness);
        for _ in 0..3 {
            let down = Key::Named(NamedKey::ArrowDown);
            harness.key_down(down, Code::ArrowDown, Modifiers::ALT);
            harness.rebuild();
        }
        assert!(harness.is_focused(stops[3]));
        assert_eq!(offsets(), [80.0, 20.0]);
    }

    #[test]
    fn a_focus_that_no_key_moved_scrolls_nothing() {
        let (mut harness, stops, offsets) = stops_in_two_scrolls();
        stops[5].request_focus();
        harness.rebuild();
        assert!(harness.is_focused(stops[5]));
        assert_eq!(offsets(), [0.0, 0.0], "asked for");
        // A part of the first stop is out of sight below.
        stops[0].scroll_to(Some(Rect::new(0.0, 0.0, 100.0, 10.0)));
        let above = stops[0]
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        above.scroll_to(Some(Rect::new(0.0, 30.0, 100.0, 110.0)));
        harness.rebuild();
        assert_eq!(offsets(), [30.0, 0.0]);
        harness.pointer_down(50.0, 75.0);
        harness.pointer_up(50.0, 75.0);
        harness.rebuild();
        assert!(harness.is_focused(stops[0]), "a press moves the focus");
        assert_eq!(offsets(), [30.0, 0.0], "pressed");
    }

    #[test]
    fn tab_scrolls_a_view_larger_than_its_scroll_no_further_than_to_its_nearer_edge() {
        // In a scroll of 100 by 100: where it is, and where Tab leaves it.
        for (from, expected) in [
            ((0.0, 0.0), (300.0, 300.0)),
            ((250.0, 250.0), (300.0, 300.0)),
            ((450.0, 550.0), (450.0, 550.0)),
            ((750.0, 450.0), (700.0, 450.0)),
            ((950.0, 950.0), (700.0, 700.0)),
        ] {
            let root = TestRoot::new();
            let shown = Rc::new(Cell::new((0.0, 0.0)));
            let of_scroll = shown.clone();
            let large = Empty::new().style(|s| s.size(500.0, 500.0).keyboard_navigable());
            let id = large.view_id();
            let content = Stack::new()
                .children((large,))
                .style(|s| s.size(1100.0, 1100.0).padding(300.0));
            let scroll = Scroll::new(content)
                .scroll_to(move || Some(from.into()))
                .style(|s| s.size(100.0, 100.0))
                .on_event_stop(ScrollChanged::listener(), move |_, change| {
                    of_scroll.set((change.offset.x, change.offset.y))
                });
            let mut harness = HeadlessHarness::new_with_size(root, scroll, 100.0, 100.0);
            harness.settle().unwrap();
            assert_eq!(shown.get(), from);
            press_tab(&mut harness);
            harness.settle().unwrap();
            assert!(harness.is_focused(id));
            assert_eq!(shown.get(), expected, "from {from:?}");
        }
    }

    #[cfg(feature = "editor")]
    #[test]
    fn tab_into_an_editor_leaves_its_text_where_it_is_scrolled() {
        use floem_reactive::{SignalGet, SignalUpdate};
        let root = TestRoot::new();
        let editor = crate::views::TextEditor::new("a line\n".repeat(50));
        let ed = editor.editor().clone();
        let editor = editor.style(|s| s.size(200.0, 100.0));
        let mut harness = HeadlessHarness::new_with_size(root, editor, 200.0, 100.0);
        harness.settle().unwrap();
        ed.scroll_to.set(Some(peniko::kurbo::Vec2::new(0.0, 450.0)));
        harness.settle().unwrap();
        let scrolled = ed.viewport.get_untracked();
        assert_eq!(scrolled.y0, 450.0);
        press_tab(&mut harness);
        harness.settle().unwrap();
        assert!(harness.is_ime_allowed(), "the editor has the focus");
        assert_eq!(ed.viewport.get_untracked(), scrolled);
    }

    #[cfg(feature = "editor")]
    #[test]
    fn tab_into_a_scrolled_editor_shows_it_in_the_scroll_around_it() {
        use floem_reactive::{SignalGet, SignalUpdate};
        let root = TestRoot::new();
        let editor = crate::views::TextEditor::new("a line\n".repeat(50));
        let ed = editor.editor().clone();
        let editor = editor.style(|s| s.size(200.0, 60.0).flex_shrink(0.0));
        let above = Empty::new().style(|s| s.size(200.0, 300.0).flex_shrink(0.0));
        let content = Stack::new()
            .children((above, editor))
            .style(|s| s.flex_col());
        let offset = Rc::new(Cell::new(0.0));
        let of_outer = offset.clone();
        let outer = Scroll::new(content)
            .style(|s| s.size(200.0, 100.0))
            .on_event_stop(ScrollChanged::listener(), move |_, change| {
                of_outer.set(change.offset.y)
            });
        let mut harness = HeadlessHarness::new_with_size(root, outer, 200.0, 100.0);
        harness.settle().unwrap();
        ed.scroll_to.set(Some(peniko::kurbo::Vec2::new(0.0, 450.0)));
        harness.settle().unwrap();
        assert_eq!((offset.get(), ed.viewport.get_untracked().y0), (0.0, 450.0));
        press_tab(&mut harness);
        harness.settle().unwrap();
        assert!(harness.is_ime_allowed(), "the editor has the focus");
        assert_eq!(
            (offset.get(), ed.viewport.get_untracked().y0),
            (260.0, 450.0)
        );
    }

    #[test]
    fn a_scroll_view_is_scrolled_to_in_the_one_around_it() {
        let (mut harness, stops, offsets) = stops_in_two_scrolls();
        let inner = stops[0].parent().unwrap().parent().unwrap();
        inner.scroll_to(None);
        harness.rebuild();
        assert_eq!(offsets(), [80.0, 0.0]);
    }

    #[test]
    fn intersection_removes_non_ancestors_from_hit_path() {
        let root = ViewId::new().element_id();
        let container = ViewId::new().element_id();
        let sibling = ViewId::new().element_id();
        let target = ViewId::new().element_id();

        let hit_path = [root, container, sibling, target];
        let ancestor_chain = smallvec![target, container, root];

        let result = hit_path_to_dispatch_path_from_chain(&hit_path, ancestor_chain);

        assert_eq!(result.as_slice(), &[root, container, target]);
    }

    /// A view of 100 by 50 at the window's corner, red while it is active and blue else, and the
    /// clicks it had.
    fn red_while_active() -> (HeadlessHarness, ViewId, Rc<Cell<usize>>) {
        let root = TestRoot::new();
        let clicks = Rc::new(Cell::new(0));
        let view = Empty::new()
            .style(|s| s.size(100, 50).background(css::BLUE))
            .style(|s| s.active(|s| s.background(css::RED)))
            .on_click({
                let clicks = clicks.clone();
                move |_| clicks.set(clicks.get() + 1)
            });
        let id = view.view_id();
        let harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
        (harness, id, clicks)
    }

    fn is_red(harness: &mut HeadlessHarness, id: ViewId) -> bool {
        let record = harness.paint_record();
        let fill = record.entries().iter().find_map(|entry| match entry {
            PaintEntry::Fill { view, brush, .. } if *view == Some(id) => Some(brush.clone()),
            _ => None,
        });
        fill.expect("the view has a background") == Brush::Solid(css::RED)
    }

    #[test]
    fn a_press_released_outside_of_the_window_is_over() {
        for (x, y) in [(300., 20.), (20., -30.), (-1., -1.), (20., 100.)] {
            let (mut harness, id, clicks) = red_while_active();
            harness.pointer_down(20., 20.);
            assert!(is_red(&mut harness, id), "pressed");
            harness.pointer_move(x, y);
            harness.pointer_up(x, y);
            assert!(!is_red(&mut harness, id), "released at {x}, {y}");
            harness.pointer_move(20., 20.);
            assert!(!is_red(&mut harness, id), "back from {x}, {y}");
            assert_eq!(clicks.get(), 0, "released at {x}, {y}");
            harness.click(20., 20.);
            assert_eq!(clicks.get(), 1, "the next click");
            assert!(!is_red(&mut harness, id), "after the next click");
        }
    }

    /// A card of 100 by 50 at the window's corner with a button that fills it, both red while
    /// active, and a neighbour of that size at its right.
    fn a_card_with_a_button() -> (HeadlessHarness, [ViewId; 2], Rc<Cell<usize>>) {
        let root = TestRoot::new();
        let clicks = Rc::new(Cell::new(0));
        let look =
            |s: crate::style::Style| s.background(css::BLUE).active(|s| s.background(css::RED));
        let button = Empty::new()
            .style(move |s| look(s.size(100, 50)))
            .on_click({
                let clicks = clicks.clone();
                move |_| clicks.set(clicks.get() + 1)
            });
        let button_id = button.view_id();
        let card = Stack::horizontal()
            .children((button,))
            .style(move |s| look(s.size(100, 50)));
        let card_id = card.view_id();
        let neighbour = Empty::new().style(|s| s.size(100, 50));
        let view = Stack::horizontal().children((card, neighbour));
        let harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
        (harness, [card_id, button_id], clicks)
    }

    #[test]
    fn a_quick_release_just_outside_of_the_window_is_no_click() {
        let (mut harness, views, clicks) = a_card_with_a_button();
        harness.pointer_down(1., 20.);
        assert!(views.iter().all(|&id| is_red(&mut harness, id)), "pressed");
        harness.pointer_up(-1., 20.);
        assert_eq!(clicks.get(), 0);
        for id in views {
            assert!(!is_red(&mut harness, id), "{id:?}");
        }
    }

    #[test]
    fn a_quick_release_on_the_neighbour_ends_the_look_of_every_pressed_view() {
        let (mut harness, views, _) = a_card_with_a_button();
        harness.pointer_down(99., 20.);
        assert!(views.iter().all(|&id| is_red(&mut harness, id)), "pressed");
        harness.pointer_up(101., 20.);
        for id in views {
            assert!(!is_red(&mut harness, id), "{id:?}");
        }
    }

    #[test]
    fn a_cancelled_press_is_over() {
        for moves_out in [false, true] {
            let (mut harness, id, clicks) = red_while_active();
            harness.pointer_down(20., 20.);
            if moves_out {
                harness.pointer_move(300., 20.);
            }
            harness.dispatch_event(Event::Pointer(PointerEvent::Cancel(PointerInfo {
                pointer_id: Some(PointerId::PRIMARY),
                persistent_device_id: None,
                pointer_type: PointerType::Mouse,
            })));
            assert!(!is_red(&mut harness, id), "moved out: {moves_out}");
            harness.pointer_up(20., 20.);
            assert_eq!(clicks.get(), 0, "moved out: {moves_out}");
        }
    }

    /// Finger 1, the one that the harness touches with.
    fn the_finger_leaves(harness: &mut HeadlessHarness) {
        harness.send(winit::event::WindowEvent::PointerLeft {
            device_id: None,
            primary: true,
            position: Some((20., 20.).into()),
            kind: winit::event::PointerKind::Touch(FingerId::from_raw(1)),
        });
    }

    #[test]
    fn a_touch_that_the_system_ends_is_over() {
        let (mut harness, id, clicks) = red_while_active();
        harness.touch_down(20., 20.);
        assert!(is_red(&mut harness, id), "pressed");
        the_finger_leaves(&mut harness);
        assert!(!is_red(&mut harness, id), "ended");
        assert_eq!(clicks.get(), 0);
        harness.tap(20., 20.);
        the_finger_leaves(&mut harness);
        assert!(!is_red(&mut harness, id), "after a tap");
        assert_eq!(clicks.get(), 1, "a tap");
    }

    fn finger(harness: &mut HeadlessHarness, id: usize, state: ElementState, x: f64, y: f64) {
        harness.send(winit::event::WindowEvent::PointerButton {
            device_id: None,
            state,
            position: (x, y).into(),
            primary: id == 0,
            button: winit::event::ButtonSource::Touch {
                finger_id: FingerId::from_raw(id),
                force: None,
            },
            is_macos_activation_click: false,
        });
    }

    #[test]
    fn the_first_finger_of_a_system_that_counts_from_0_keeps_a_slider() {
        let root = TestRoot::new();
        let percent = Rc::new(Cell::new(0.));
        let slider = Slider::new(|| 0.pct())
            .on_change({
                let percent = percent.clone();
                move |state| percent.set(state.pct.0)
            })
            .style(|s| s.size(100, 20));
        let mut harness = HeadlessHarness::new_with_size(root, slider, 200., 100.);
        finger(&mut harness, 0, ElementState::Pressed, 20., 10.);
        let pressed = percent.get();
        harness.send(winit::event::WindowEvent::PointerMoved {
            device_id: None,
            position: (70., 80.).into(),
            primary: true,
            source: winit::event::PointerSource::Touch {
                finger_id: FingerId::from_raw(0),
                force: None,
            },
        });
        assert!(
            percent.get() > pressed + 30.,
            "{pressed} to {}",
            percent.get()
        );
    }

    /// The places of the presses, moves and releases that a 100 by 100 view hears, and `click`.
    fn places_heard_at_scale_2() -> (HeadlessHarness, Log) {
        let root = TestRoot::new();
        let log = Log::default();
        let tell = |what: &'static str| {
            let log = log.clone();
            move |point: peniko::kurbo::Point| log.borrow_mut().push(format!("{what} {point:?}"))
        };
        let (down, moved, up) = (tell("down"), tell("move"), tell("up"));
        let clicks = log.clone();
        let view = Empty::new()
            .style(|s| s.size(100., 100.))
            .on_event_cont(listener::PointerDown, move |_, e| {
                down(e.state.logical_point());
            })
            .on_event_cont(listener::PointerMove, move |_, e| {
                moved(e.current.logical_point());
            })
            .on_event_cont(listener::PointerUp, move |_, e| up(e.state.logical_point()))
            .on_event_cont(listener::Click, move |_, _| {
                clicks.borrow_mut().push("click".into());
            });
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 200.);
        harness.set_scale(2.);
        (harness, log)
    }

    const PRESS_MOVE_RELEASE: [&str; 4] = [
        "down (60.0, 50.0)",
        "move (62.0, 50.0)",
        "up (62.0, 50.0)",
        "click",
    ];

    #[test]
    fn a_finger_is_where_it_touches_at_scale_2() {
        let (mut harness, log) = places_heard_at_scale_2();
        harness.touch_down(60., 50.);
        harness.touch_move(62., 50.);
        harness.touch_up(62., 50.);
        assert_eq!(*log.borrow(), PRESS_MOVE_RELEASE);
    }

    #[test]
    fn a_pen_clicks_where_its_tip_is_at_scale_2() {
        use winit::event::{
            ButtonSource, PointerSource, TabletToolButton, TabletToolData, TabletToolKind,
        };
        let (mut harness, log) = places_heard_at_scale_2();
        let press = |state| winit::event::WindowEvent::PointerButton {
            device_id: None,
            state,
            position: (
                if state == ElementState::Pressed {
                    120.
                } else {
                    124.
                },
                100.,
            )
                .into(),
            primary: true,
            button: ButtonSource::TabletTool {
                kind: TabletToolKind::Pen,
                button: TabletToolButton::Contact,
                data: TabletToolData::default(),
            },
            is_macos_activation_click: false,
        };
        harness.send(press(ElementState::Pressed));
        harness.send(winit::event::WindowEvent::PointerMoved {
            device_id: None,
            position: (124., 100.).into(),
            primary: true,
            source: PointerSource::TabletTool {
                kind: TabletToolKind::Pen,
                data: TabletToolData::default(),
            },
        });
        harness.send(press(ElementState::Released));
        assert_eq!(*log.borrow(), PRESS_MOVE_RELEASE);
    }

    #[test]
    fn two_fingers_on_two_buttons_are_two_presses() {
        let root = TestRoot::new();
        let log = Log::default();
        let button = |name: &'static str| {
            let log = log.clone();
            Empty::new()
                .style(|s| s.size(100, 50))
                .on_click(move |_| log.borrow_mut().push(name.to_string()))
        };
        let view = Stack::horizontal().children((button("left"), button("right")));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
        finger(&mut harness, 0, ElementState::Pressed, 50., 20.);
        finger(&mut harness, 1, ElementState::Pressed, 150., 20.);
        finger(&mut harness, 0, ElementState::Released, 50., 20.);
        finger(&mut harness, 1, ElementState::Released, 150., 20.);
        assert_eq!(*log.borrow(), ["left", "right"]);
    }

    #[test]
    fn a_cancelled_pointer_is_over_nothing() {
        let root = TestRoot::new();
        let log = Log::default();
        let note = |what: &'static str| {
            let log = log.clone();
            move || log.borrow_mut().push(what.to_string())
        };
        let (enters, leaves, cancels) = (note("enters"), note("leaves"), note("cancelled"));
        let view = Empty::new()
            .style(|s| s.size(100, 50))
            .on_event_stop(listener::PointerEnter, move |_, _| enters())
            .on_event_stop(listener::PointerLeave, move |_, _| leaves())
            .on_event_stop(listener::PointerCancel, move |_, _| cancels());
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
        harness.touch_down(20., 20.);
        harness.touch_move(30., 20.);
        the_finger_leaves(&mut harness);
        assert_eq!(*log.borrow(), ["enters", "cancelled", "leaves"]);
    }

    #[test]
    fn only_the_first_button_and_a_finger_click() {
        use winit::event::{ElementState, MouseButton};
        let root = TestRoot::new();
        let log: Rc<RefCell<Vec<&str>>> = Rc::default();
        let note = |what: &'static str| {
            let log = log.clone();
            move |_: &mut crate::event::EventCx, _: &()| log.borrow_mut().push(what)
        };
        let view = Empty::new()
            .style(|s| s.size(100., 100.))
            .on_event_stop(listener::Click, note("click"))
            .on_event_stop(listener::DoubleClick, note("double"))
            .on_event_stop(listener::SecondaryClick, note("secondary"));
        let mut harness = HeadlessHarness::new_with_size(root, view, 100., 100.);
        for (button, heard) in [
            (MouseButton::Left, &["click", "click", "double"][..]),
            (MouseButton::Right, &["secondary", "secondary"]),
            (MouseButton::Middle, &[]),
            (MouseButton::Back, &[]),
            // This one has no name of floem's.
            (MouseButton::Button6, &[]),
        ] {
            for _ in 0..2 {
                harness.mouse_button(20., 20., ElementState::Pressed, button);
                harness.mouse_button(20., 20., ElementState::Released, button);
            }
            assert_eq!(std::mem::take(&mut *log.borrow_mut()), heard, "{button:?}");
        }
        harness.tap(20., 20.);
        assert_eq!(*log.borrow(), ["click"], "a finger");
    }

    /// A view that takes the capture at any press, above one that logs what it hears.
    fn a_taker_above_a_listener() -> (HeadlessHarness, Log) {
        let root = TestRoot::new();
        let log = Log::default();
        let taker = Empty::new()
            .style(|s| s.size(100., 50.))
            .on_event_stop(listener::PointerDown, |cx, press| {
                cx.request_pointer_capture(press.pointer.pointer_id.unwrap());
            })
            .on_event_stop(listener::LostPointerCapture, {
                let log = log.clone();
                move |_, _| log.borrow_mut().push("lost".into())
            });
        let below =
            Empty::new()
                .style(|s| s.size(100., 50.))
                .on_event_stop(listener::PointerMove, {
                    let log = log.clone();
                    move |_, _| log.borrow_mut().push("move below".into())
                });
        let view = Stack::vertical().children((taker, below));
        (HeadlessHarness::new_with_size(root, view, 100., 200.), log)
    }

    #[test]
    fn a_capture_of_the_first_button_outlasts_the_others() {
        use winit::event::{ElementState::*, MouseButton::*};
        for (first, other) in [(Left, Middle), (Left, Right)] {
            let (mut harness, log) = a_taker_above_a_listener();
            harness.mouse_button(20., 20., Pressed, first);
            harness.mouse_button(20., 20., Pressed, other);
            harness.mouse_button(20., 20., Released, other);
            harness.pointer_move(20., 70.);
            assert_eq!(*log.borrow(), [""; 0], "{other:?} with {first:?} down");
            harness.mouse_button(20., 70., Released, first);
            harness.pointer_move(20., 71.);
            assert_eq!(*log.borrow(), ["lost", "move below"], "{first:?}");
        }
    }

    /// On macOS the menu that a right press opens takes its release.
    #[test]
    fn a_first_click_ends_the_capture_of_a_right_press_with_no_release() {
        use winit::event::{ElementState::*, MouseButton::*};
        let (mut harness, log) = a_taker_above_a_listener();
        harness.mouse_button(20., 20., Pressed, Right);
        harness.mouse_button(20., 70., Pressed, Left);
        harness.mouse_button(20., 70., Released, Left);
        harness.pointer_move(20., 71.);
        assert_eq!(*log.borrow(), ["lost", "move below"]);
    }

    #[test]
    fn a_first_press_takes_over_its_views_capture_of_a_right_one() {
        use winit::event::{ElementState::*, MouseButton::*};
        let (mut harness, log) = a_taker_above_a_listener();
        harness.mouse_button(20., 20., Pressed, Right);
        harness.mouse_button(20., 20., Pressed, Left);
        harness.mouse_button(20., 20., Pressed, Middle);
        harness.mouse_button(20., 20., Released, Middle);
        harness.pointer_move(20., 70.);
        assert_eq!(*log.borrow(), [""; 0]);
    }

    /// A view can take the capture in a move, after a click that is over.
    #[test]
    fn a_capture_taken_with_no_button_down_ends_with_any_release() {
        use winit::event::{ElementState::*, MouseButton::*};
        let root = TestRoot::new();
        let log = Log::default();
        let taker = Empty::new()
            .style(|s| s.size(100., 50.))
            .on_event_stop(listener::PointerMove, |cx, update| {
                cx.request_pointer_capture(update.pointer.pointer_id.unwrap());
            })
            .on_event_stop(listener::LostPointerCapture, {
                let log = log.clone();
                move |_, _| log.borrow_mut().push("lost".into())
            });
        let mut harness = HeadlessHarness::new_with_size(root, taker, 100., 200.);
        harness.mouse_button(20., 150., Pressed, Left);
        harness.mouse_button(20., 150., Released, Left);
        harness.pointer_move(20., 20.);
        harness.mouse_button(20., 150., Pressed, Right);
        harness.mouse_button(20., 150., Released, Right);
        harness.pointer_move(20., 151.);
        assert_eq!(*log.borrow(), ["lost"]);
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32"))]
    fn a_menu_that_opens_ends_a_capture() {
        use winit::event::{ElementState::*, MouseButton::*};
        let root = TestRoot::new();
        let log = Log::default();
        let taker = Empty::new()
            .style(|s| s.size(100., 50.))
            .context_menu(|| crate::menu::Menu::new().item("Copy", |i| i))
            .on_event_cont(listener::PointerDown, |cx, press| {
                cx.request_pointer_capture(press.pointer.pointer_id.unwrap());
            })
            .on_event_cont(listener::LostPointerCapture, {
                let log = log.clone();
                move |_, _| log.borrow_mut().push("lost".into())
            });
        let mut harness = HeadlessHarness::new_with_context_menu(root, taker, 100., 200.);
        harness.mouse_button(20., 20., Pressed, Left);
        harness.mouse_button(20., 20., Pressed, Right);
        harness.mouse_button(20., 20., Released, Right);
        harness.pointer_move(20., 71.);
        assert_eq!(*log.borrow(), ["lost"]);
    }

    /// The menu of a system can take the release of the button that opened it, as on macOS.
    #[test]
    fn a_menu_opened_by_the_app_ends_the_press_and_its_capture() {
        use crate::context::EventCx;
        use winit::event::{ElementState::*, MouseButton::*};
        let show = || {
            let menu = crate::menu::Menu::new().item("Copy", |i| i);
            crate::Window::current().show_context_menu(menu, None);
        };
        type Press = fn(&mut EventCx, PointerId, &dyn Fn());
        let presses: [(&str, Press); 3] = [
            ("the capture first", |cx, pointer, show| {
                cx.request_pointer_capture(pointer);
                show();
            }),
            ("the menu first", |cx, pointer, show| {
                show();
                cx.request_pointer_capture(pointer);
            }),
            ("the menu first, by the view's id", |cx, pointer, show| {
                show();
                cx.target.owning_id().set_pointer_capture(pointer);
            }),
        ];
        for (order, press) in presses {
            for button in [Left, Right] {
                let root = TestRoot::new();
                let log = Log::default();
                fn heard<E>(log: &Log, what: &'static str) -> impl Fn(&mut EventCx, &E) + 'static {
                    let log = log.clone();
                    move |_, _| log.borrow_mut().push(what.to_string())
                }
                let taker = Empty::new()
                    .style(|s| s.size(100., 50.))
                    .on_event_stop(listener::PointerDown, move |cx, event| {
                        press(cx, event.pointer.pointer_id.unwrap(), &show);
                    })
                    .on_event_stop(listener::PointerMove, heard(&log, "move"))
                    .on_event_stop(listener::PointerUp, heard(&log, "up"))
                    .on_event_stop(listener::GainedPointerCapture, heard(&log, "gained"))
                    .on_event_stop(listener::LostPointerCapture, heard(&log, "lost"));
                let other = Empty::new()
                    .style(|s| s.size(100., 50.))
                    .on_event_stop(listener::PointerDown, heard(&log, "other down"))
                    .on_event_stop(listener::PointerUp, heard(&log, "other up"));
                let view = Stack::vertical().children((taker, other));
                let mut harness = HeadlessHarness::new_with_size(root, view, 100., 100.);
                harness.mouse_button(20., 20., Pressed, button);
                let held = |what: &str| log.borrow().iter().filter(|l| *l == what).count();
                assert_eq!(held("gained"), held("lost"), "{order}, {button:?}");
                log.borrow_mut().clear();
                harness.mouse_button(20., 70., Pressed, Left);
                harness.pointer_move(20., 71.);
                harness.mouse_button(20., 71., Released, Left);
                assert_eq!(
                    *log.borrow(),
                    ["other down", "other up"],
                    "{order}, {button:?}"
                );
            }
        }
    }

    #[test]
    fn a_drag_does_not_start_after_a_menu_opened_by_its_press() {
        let root = TestRoot::new();
        let log = Log::default();
        let source = Empty::new()
            .style(|s| s.size(100, 50))
            .draggable()
            .on_event_cont(listener::PointerDown, |_, _| {
                let menu = crate::menu::Menu::new().item("Copy", |i| i);
                crate::Window::current().show_context_menu(menu, None);
            })
            .on_event_stop(listener::DragStart, {
                let log = log.clone();
                move |_, _| log.borrow_mut().push("start".to_string())
            });
        let mut harness = HeadlessHarness::new_with_size(root, source, 200., 100.);
        harness.pointer_down(20., 20.);
        for x in [21., 40., 80.] {
            harness.pointer_move(x, 20.);
        }
        assert_eq!(*log.borrow(), [""; 0]);
    }

    /// As when the window manager takes the pointer over to move the window.
    #[test]
    fn a_press_with_no_release_holds_no_later_capture() {
        use winit::event::{ElementState::*, MouseButton::*};
        let (mut harness, log) = a_taker_above_a_listener();
        harness.mouse_button(20., 150., Pressed, Left);
        harness.mouse_button(20., 20., Pressed, Right);
        harness.mouse_button(20., 20., Released, Right);
        harness.pointer_move(20., 70.);
        assert_eq!(*log.borrow(), ["lost", "move below"]);
    }

    #[test]
    fn a_drag_released_outside_of_the_window_ends() {
        let root = TestRoot::new();
        let log = Log::default();
        let source = Empty::new()
            .style(|s| s.size(100, 50))
            .draggable()
            .on_event_stop(listener::DragStart, {
                let log = log.clone();
                move |_, _| log.borrow_mut().push("start".to_string())
            })
            .on_event_stop(listener::DragEnd, {
                let log = log.clone();
                move |_, _| log.borrow_mut().push("end".to_string())
            });
        let id = source.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, source, 200., 100.);
        harness.pointer_down(20., 20.);
        for x in [40., 80., 300.] {
            harness.pointer_move(x, 20.);
        }
        harness.pointer_up(300., 20.);
        assert_eq!(*log.borrow(), ["start", "end"]);
        assert!(!harness.is_active(id));
        harness.pointer_move(50., 20.);
        harness.pointer_move(90., 20.);
        assert_eq!(*log.borrow(), ["start", "end"], "no button is down");
    }
}

#[cfg(all(
    test,
    any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32")
))]
mod menu_tests {
    use crate::view::ParentView;
    use crate::views::Stack;
    use std::{cell::Cell, rc::Rc};

    use peniko::kurbo::Point;
    use ui_events::pointer::{
        PointerButton, PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerState,
        PointerType,
    };

    use crate::event::{Event, EventPropagation, listener};
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::menu::Menu;
    use crate::platform::menu_types::MenuItemKind;
    use crate::views::{Decorators, Empty, Overlay};

    fn menu(title: &'static str) -> impl Fn() -> Menu + 'static {
        move || Menu::new().item(title, |i| i)
    }

    /// The title of the shown menu's first item, or `None` with no menu shown.
    fn shown_title(harness: &HeadlessHarness) -> Option<String> {
        let menu = harness.shown_context_menu()?;
        match menu.items().first() {
            Some(MenuItemKind::MenuItem(item)) => Some(item.text().to_string()),
            _ => None,
        }
    }

    /// A 100 by 60 parent at the window's top left with a 10 by 10 child at (20, 20).
    fn scene(
        parent: impl FnOnce(Stack) -> Stack,
        child: impl FnOnce(Empty) -> Empty,
    ) -> HeadlessHarness {
        let root = TestRoot::new();
        let child = child(Empty::new().style(|s| s.size(10., 10.)));
        let parent = parent(Stack::new().children(child)).style(|s| s.size(100., 60.).padding(20.));
        let mut harness = HeadlessHarness::new_with_context_menu(root, parent, 800., 600.);
        harness.rebuild();
        harness
    }

    fn click_child(harness: &mut HeadlessHarness) {
        harness.click(25., 25.);
        harness.rebuild();
    }

    fn secondary_click_child(harness: &mut HeadlessHarness) {
        harness.secondary_click(25., 25.);
        harness.rebuild();
    }

    #[test]
    fn a_popout_menu_on_a_parent_opens_for_a_click_on_its_child() {
        let mut harness = scene(|p| p.popout_menu(menu("Parent")), |c| c);
        click_child(&mut harness);
        assert_eq!(shown_title(&harness).as_deref(), Some("Parent"));
    }

    #[test]
    fn a_context_menu_on_a_parent_opens_for_a_secondary_click_on_its_child() {
        let mut harness = scene(|p| p.context_menu(menu("Parent")), |c| c);
        secondary_click_child(&mut harness);
        assert_eq!(shown_title(&harness).as_deref(), Some("Parent"));
    }

    #[test]
    fn a_childs_own_popout_menu_wins_over_its_parents() {
        let mut harness = scene(
            |p| p.popout_menu(menu("Parent")),
            |c| c.popout_menu(menu("Child")),
        );
        click_child(&mut harness);
        assert_eq!(shown_title(&harness).as_deref(), Some("Child"));
    }

    #[test]
    fn a_childs_own_context_menu_wins_over_its_parents() {
        let mut harness = scene(
            |p| p.context_menu(menu("Parent")),
            |c| c.context_menu(menu("Child")),
        );
        secondary_click_child(&mut harness);
        assert_eq!(shown_title(&harness).as_deref(), Some("Child"));
    }

    #[test]
    fn each_kind_of_menu_opens_only_for_its_own_button() {
        let mut harness = scene(|p| p.popout_menu(menu("Popout")), |c| c);
        secondary_click_child(&mut harness);
        assert_eq!(
            shown_title(&harness),
            None,
            "a secondary click opens no popout menu"
        );

        let mut harness = scene(|p| p.context_menu(menu("Context")), |c| c);
        click_child(&mut harness);
        assert_eq!(
            shown_title(&harness),
            None,
            "a primary click opens no context menu"
        );
    }

    #[test]
    fn prevent_default_in_a_child_keeps_the_parents_menus_shut() {
        let mut harness = scene(
            |p| p.popout_menu(menu("Popout")).context_menu(menu("Context")),
            |c| c.on_event_cont(listener::PointerUp, |cx, _| cx.prevent_default()),
        );
        click_child(&mut harness);
        assert_eq!(shown_title(&harness), None, "no popout menu");
        secondary_click_child(&mut harness);
        assert_eq!(shown_title(&harness), None, "no context menu");
    }

    #[test]
    fn a_child_that_stops_propagation_leaves_the_parents_menu_to_open() {
        let mut harness = scene(
            |p| p.popout_menu(menu("Parent")),
            |c| c.on_event(listener::PointerUp, |_, _| EventPropagation::Stop),
        );
        click_child(&mut harness);
        assert_eq!(shown_title(&harness).as_deref(), Some("Parent"));
    }

    #[test]
    fn a_disabled_child_is_passed_over_for_its_parents_menu() {
        let mut harness = scene(
            |p| p.popout_menu(menu("Parent")),
            |c| c.popout_menu(menu("Child")).style(|s| s.set_disabled(true)),
        );
        click_child(&mut harness);
        assert_eq!(shown_title(&harness).as_deref(), Some("Parent"));
    }

    #[test]
    fn a_view_with_the_press_or_the_release_disabled_is_passed_over_for_its_parents_menu() {
        type Disable = fn(Empty) -> Empty;
        let cases: [(Disable, &str, &str); 3] = [
            (
                |view| view.disable_default_event(listener::PointerDown, || true),
                "parent",
                "child",
            ),
            (
                |view| view.disable_default_event(listener::PointerUp, || true),
                "child",
                "parent",
            ),
            (
                |view| view.disable_default_event(listener::AnyPointer, || true),
                "parent",
                "parent",
            ),
        ];
        for (disable, popout, context) in cases {
            let mut harness = scene(
                |parent| {
                    parent
                        .popout_menu(menu("parent"))
                        .context_menu(menu("parent"))
                },
                |child| {
                    disable(child)
                        .popout_menu(menu("child"))
                        .context_menu(menu("child"))
                },
            );
            click_child(&mut harness);
            assert_eq!(shown_title(&harness).as_deref(), Some(popout));
            secondary_click_child(&mut harness);
            assert_eq!(shown_title(&harness).as_deref(), Some(context));
        }
    }

    #[test]
    fn a_popout_menu_opens_at_the_bottom_left_of_the_view_that_owns_it() {
        let mut harness = scene(|p| p.popout_menu(menu("Parent")), |c| c);
        click_child(&mut harness);
        assert_eq!(
            harness.shown_context_menu_position(),
            Some(Point::new(0., 60.)),
            "the parent's bottom-left, not the child's"
        );
    }

    /// A 100 by 100 view with `menus` that declares a 40 by 40 overlay at the window's top left.
    fn overlay_scene(menus: impl FnOnce(Stack) -> Stack) -> HeadlessHarness {
        let root = TestRoot::new();
        let content = Empty::new().style(|s| s.size(40., 40.));
        let declarer = menus(Stack::new().children(Overlay::new().children(content)))
            .style(|s| s.size(100., 100.));
        let mut harness = HeadlessHarness::new_with_context_menu(root, declarer, 800., 600.);
        harness.rebuild();
        harness
    }

    #[test]
    fn a_click_on_overlay_content_opens_no_menu_of_the_view_that_declared_it() {
        let mut harness = overlay_scene(|v| v.context_menu(menu("Context")));
        harness.secondary_click(10., 10.);
        harness.rebuild();
        assert_eq!(
            shown_title(&harness),
            None,
            "no context menu over the overlay"
        );
        harness.secondary_click(80., 80.);
        harness.rebuild();
        assert_eq!(
            shown_title(&harness).as_deref(),
            Some("Context"),
            "the declaring view's own area opens its context menu"
        );

        let mut harness = overlay_scene(|v| v.popout_menu(menu("Popout")));
        harness.click(10., 10.);
        harness.rebuild();
        assert_eq!(
            shown_title(&harness),
            None,
            "no popout menu over the overlay"
        );
        harness.click(80., 80.);
        harness.rebuild();
        assert_eq!(
            shown_title(&harness).as_deref(),
            Some("Popout"),
            "the declaring view's own area opens its popout menu"
        );
    }

    /// A primary press or release of a second pointer at (`x`, `y`).
    fn second_pointer(down: bool, x: f64, y: f64) -> Event {
        let event = PointerButtonEvent {
            state: PointerState {
                position: dpi::PhysicalPosition::new(x, y),
                count: 1,
                ..Default::default()
            },
            button: Some(PointerButton::Primary),
            pointer: PointerInfo {
                pointer_id: PointerId::new(2),
                persistent_device_id: None,
                pointer_type: PointerType::Pen,
            },
        };
        Event::Pointer(if down {
            PointerEvent::Down(event)
        } else {
            PointerEvent::Up(event)
        })
    }

    /// Opens a parent's menu with `open` while a second pointer is pressed on the child, and
    /// returns how many clicks the child gets when that pointer is released.
    fn clicks_after_a_menu_opens(
        menus: impl FnOnce(Stack) -> Stack,
        open: impl FnOnce(&mut HeadlessHarness),
    ) -> u32 {
        let clicks = Rc::new(Cell::new(0));
        let counter = clicks.clone();
        let mut harness = scene(menus, |c| {
            c.on_event_cont(listener::Click, move |_, _| counter.set(counter.get() + 1))
        });
        harness.dispatch_event(second_pointer(true, 25., 25.));
        open(&mut harness);
        assert!(shown_title(&harness).is_some(), "the menu opened");
        let before = clicks.get();
        harness.dispatch_event(second_pointer(false, 25., 25.));
        clicks.get() - before
    }

    #[test]
    fn opening_a_parents_menu_ends_every_press_in_progress() {
        assert_eq!(
            clicks_after_a_menu_opens(|p| p.context_menu(menu("Context")), secondary_click_child),
            0,
            "the second pointer's release after a context menu opens is no click"
        );
        assert_eq!(
            clicks_after_a_menu_opens(|p| p.popout_menu(menu("Popout")), click_child),
            0,
            "the second pointer's release after a popout menu opens is no click"
        );
    }
}

#[cfg(test)]
mod focus_visible_tests {
    use crate::view::ParentView;
    use std::{cell::RefCell, rc::Rc};

    use peniko::color::palette;
    use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

    use crate::event::{EventCallbackConfig, Phases};
    use crate::event::{EventPropagation, listener};
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::views::{Decorators, Empty, Stack};
    use crate::{HasViewId, ViewId};

    type Log = Rc<RefCell<Vec<String>>>;

    /// Logs focus gained and lost at `view` as `gained:<name>` and `lost:<name>`.
    fn logged<V: Decorators>(view: V, name: &'static str, log: &Log) -> V::Intermediate
    where
        V::Intermediate: Decorators<Intermediate = V::Intermediate>,
    {
        let target = EventCallbackConfig {
            phases: Phases::TARGET,
        };
        let (gained, lost) = (log.clone(), log.clone());
        view.on_event_with_config(listener::FocusGained, target, move |_, _| {
            gained.borrow_mut().push(format!("gained:{name}"));
            EventPropagation::Continue
        })
        .on_event_with_config(listener::FocusLost, target, move |_, _| {
            lost.borrow_mut().push(format!("lost:{name}"));
            EventPropagation::Continue
        })
    }

    /// A row of the keyboard-navigable `first` and `second`, and the keyboard-navigable `container`
    /// holding the non-focusable `inner`. Each is red while focus-visible.
    struct Scene {
        harness: HeadlessHarness,
        first: ViewId,
        second: ViewId,
        container: ViewId,
        inner: ViewId,
        log: Log,
    }

    impl Scene {
        fn new() -> Scene {
            let root = TestRoot::new();
            let log = Log::default();
            let navigable = |name, size: f64| {
                logged(
                    Empty::new().style(move |s| {
                        s.size(size, size)
                            .keyboard_navigable()
                            .focus_visible(|s| s.background(palette::css::RED))
                    }),
                    name,
                    &log,
                )
            };
            let first = navigable("first", 10.);
            let second = navigable("second", 10.);
            let inner = Empty::new().style(|s| s.size(10., 10.));
            let inner_id = inner.view_id();
            let container = logged(
                Stack::new().children((inner,)).style(|s| {
                    s.size(30., 30.)
                        .padding(10.)
                        .keyboard_navigable()
                        .focus_visible(|s| s.background(palette::css::RED))
                }),
                "container",
                &log,
            );
            let (first_id, second_id, container_id) =
                (first.view_id(), second.view_id(), container.view_id());
            let view = Stack::new()
                .children((first, second, container))
                .style(|s| s.flex_row().gap(10.));
            let mut harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
            harness.rebuild();
            Scene {
                harness,
                first: first_id,
                second: second_id,
                container: container_id,
                inner: inner_id,
                log,
            }
        }

        fn tab(&mut self) {
            self.harness
                .key_down(Key::Named(NamedKey::Tab), Code::Tab, Modifiers::empty());
            self.harness.rebuild();
        }

        fn press(&mut self, id: ViewId) {
            let centre = id.visual_rect().center();
            self.harness.pointer_down(centre.x, centre.y);
            self.harness.pointer_up(centre.x, centre.y);
            self.harness.rebuild();
        }

        fn focus_visible(&self, id: ViewId) -> bool {
            self.harness
                .computed_style(id)
                .get(crate::style::Background)
                == Some(peniko::Brush::Solid(palette::css::RED))
        }

        fn events(&self) -> Vec<String> {
            std::mem::take(&mut *self.log.borrow_mut())
        }

        /// Tabs until `id` is focused, then clears the log.
        #[track_caller]
        fn tab_to(&mut self, id: ViewId) {
            for _ in 0..3 {
                self.tab();
                if self.harness.is_focused(id) {
                    assert!(self.focus_visible(id), "Tab focus is focus-visible");
                    self.events();
                    return;
                }
            }
            panic!("Tab never reached {id:?}");
        }
    }

    #[test]
    fn an_app_focuses_a_view_after_tab_that_tab_passes_over() {
        let root = TestRoot::new();
        let navigable = || Empty::new().style(|s| s.size(10., 10.).keyboard_navigable());
        let views = [
            navigable(),
            Empty::new().style(|s| s.size(10., 10.).focusable()),
            navigable(),
        ];
        let [first, passed_over, last] = views.each_ref().map(|view| view.view_id());
        let view = Stack::horizontal().children(views);
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
        harness.rebuild();
        let tab = |harness: &mut HeadlessHarness| {
            harness.key_down(Key::Named(NamedKey::Tab), Code::Tab, Modifiers::empty());
            harness.rebuild();
        };
        tab(&mut harness);
        assert!(harness.is_focused(first));
        tab(&mut harness);
        assert!(harness.is_focused(last), "Tab passes over it");
        passed_over.request_focus();
        harness.rebuild();
        assert!(harness.is_focused(passed_over));
    }

    #[test]
    fn a_press_on_the_keyboard_focused_view_ends_its_focus_visible() {
        let mut scene = Scene::new();
        scene.tab_to(scene.first);

        scene.press(scene.first);

        assert!(scene.harness.is_focused(scene.first), "it keeps focus");
        assert!(
            !scene.focus_visible(scene.first),
            "it is no longer focus-visible"
        );
        assert_eq!(scene.events(), Vec::<String>::new(), "no focus events");
    }

    #[test]
    fn a_press_on_a_child_that_resolves_to_the_keyboard_focused_view_ends_its_focus_visible() {
        let mut scene = Scene::new();
        scene.tab_to(scene.container);

        scene.press(scene.inner);

        assert!(scene.harness.is_focused(scene.container), "it keeps focus");
        assert!(
            !scene.focus_visible(scene.container),
            "it is no longer focus-visible"
        );
        assert_eq!(scene.events(), Vec::<String>::new(), "no focus events");
    }

    #[test]
    fn a_press_on_another_view_after_tab_focuses_it_without_focus_visible() {
        let mut scene = Scene::new();
        scene.tab_to(scene.first);

        scene.press(scene.second);

        assert!(scene.harness.is_focused(scene.second));
        assert!(!scene.focus_visible(scene.second));
        assert!(!scene.focus_visible(scene.first));
        assert_eq!(scene.events(), ["lost:first", "gained:second"]);
    }

    #[test]
    fn tab_after_a_press_is_focus_visible_again() {
        let mut scene = Scene::new();
        scene.tab_to(scene.first);
        scene.press(scene.first);

        scene.tab();

        assert!(scene.harness.is_focused(scene.second));
        assert!(scene.focus_visible(scene.second));
    }

    #[test]
    fn request_focus_after_keyboard_use_is_focus_visible() {
        let mut scene = Scene::new();
        scene.tab_to(scene.first);

        scene.second.request_focus();
        scene.harness.rebuild();

        assert!(scene.harness.is_focused(scene.second));
        assert!(scene.focus_visible(scene.second));
    }
}

#[cfg(test)]
mod focus_change_tests {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
    use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::view::ParentView;
    use crate::views::{Decorators, Empty, Stack, TextArea, TextInput};
    use crate::{AnyView, HasViewId, IntoView, ViewId};

    use crate::event::listener;

    fn tab(harness: &mut HeadlessHarness) {
        harness.key_press(Key::Named(NamedKey::Tab), Code::Tab, Modifiers::empty());
        harness.rebuild();
    }

    fn press(harness: &mut HeadlessHarness, id: ViewId) {
        let at = id.visual_rect().center();
        harness.click(at.x, at.y);
        harness.rebuild();
    }

    #[derive(Clone, Copy, Debug)]
    enum Field {
        Input,
        Area,
        #[cfg(feature = "editor")]
        Editor,
    }

    impl Field {
        /// The field, the view of it that has the focus, and its text.
        fn build(self) -> (AnyView, ViewId, Box<dyn Fn() -> String>) {
            let text = RwSignal::new(String::new());
            let read = Box::new(move || text.get_untracked());
            match self {
                Field::Input => {
                    let view = TextInput::new_rw(text).style(|s| s.size(100., 30.));
                    let id = view.view_id();
                    (view.into_any(), id, read)
                }
                Field::Area => {
                    let view = TextArea::new_rw(text).style(|s| s.size(100., 30.));
                    let id = view.view_id();
                    (view.into_any(), id, read)
                }
                #[cfg(feature = "editor")]
                Field::Editor => {
                    let view = crate::views::TextEditor::new("");
                    let editor = view.editor().clone();
                    let id = editor.editor_view_id.get_untracked().unwrap();
                    let read = Box::new(move || editor.doc().text().to_string());
                    let view = view.style(|s| s.size(100., 30.));
                    (view.into_any(), id, read)
                }
            }
        }
    }

    fn pairs() -> Vec<(Field, Field)> {
        use Field::*;
        vec![
            (Input, Input),
            (Input, Area),
            (Area, Input),
            (Area, Area),
            #[cfg(feature = "editor")]
            (Input, Editor),
            #[cfg(feature = "editor")]
            (Editor, Input),
            #[cfg(feature = "editor")]
            (Area, Editor),
            #[cfg(feature = "editor")]
            (Editor, Area),
            #[cfg(feature = "editor")]
            (Editor, Editor),
        ]
    }

    #[test]
    fn a_field_that_gets_the_focus_from_another_has_the_input_method() {
        type Change = fn(&mut HeadlessHarness, ViewId);
        let ways: [(&str, Change); 3] = [
            ("a click", press),
            ("Tab", |harness, _| tab(harness)),
            ("a request", |harness, id| {
                id.request_focus();
                harness.rebuild();
            }),
        ];
        for (first, second) in pairs() {
            for (way, change) in ways {
                // The editor takes Tab for its text.
                #[cfg(feature = "editor")]
                if way == "Tab" && matches!(first, Field::Editor) {
                    continue;
                }
                let what = format!("{first:?} to {second:?} by {way}");
                let root = TestRoot::new();
                let (first, first_id, _) = first.build();
                let (second, second_id, text) = second.build();
                let view = Stack::new()
                    .children((first, second))
                    .style(|s| s.flex_col().gap(10.));
                let mut harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
                harness.rebuild();
                press(&mut harness, first_id);
                assert!(harness.is_focused(first_id), "{what}");
                assert!(harness.is_ime_allowed(), "{what}: in the first");

                change(&mut harness, second_id);

                assert!(harness.is_focused(second_id), "{what}");
                assert!(harness.is_ime_allowed(), "{what}: in the second");
                harness.type_text("你");
                harness.rebuild();
                assert_eq!(text(), "你", "{what}");

                second_id.clear_focus();
                harness.rebuild();
                assert!(!harness.is_ime_allowed(), "{what}: with no focus");
            }
        }
    }

    /// A view that is there while `is_there`, above a text input and a plain view.
    fn over_two_others(
        view: impl Fn() -> AnyView + 'static,
        is_there: RwSignal<bool>,
    ) -> (HeadlessHarness, [ViewId; 2]) {
        let root = TestRoot::new();
        let input = TextInput::new("").style(|s| s.size(100., 30.));
        let plain = Empty::new().style(|s| s.size(100., 30.).keyboard_navigable());
        let ids = [input.view_id(), plain.view_id()];
        let slot = Stack::new()
            .children(move || is_there.get().then(&view).into_iter().collect::<Vec<_>>());
        let view = Stack::new()
            .children((slot.into_any(), input.into_any(), plain.into_any()))
            .style(|s| s.flex_col().gap(10.));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 200.);
        harness.rebuild();
        (harness, ids)
    }

    #[test]
    fn a_field_that_is_removed_with_the_focus_takes_the_input_method_along() {
        let fields = [
            Field::Input,
            Field::Area,
            #[cfg(feature = "editor")]
            Field::Editor,
        ];
        for field in fields {
            // What gets the focus in the same turn, and whether the input method is on then.
            for (next, is_on) in [(None, false), (Some(0), true), (Some(1), false)] {
                let what = format!("{field:?}, then {next:?}");
                let is_there = RwSignal::new(true);
                let field_id = Rc::new(Cell::new(None));
                let built = field_id.clone();
                let view = move || {
                    let (view, id, _) = field.build();
                    built.set(Some(id));
                    view
                };
                let (mut harness, others) = over_two_others(view, is_there);
                // The editor's own effects outlive its signals by a moment.
                #[cfg(feature = "editor")]
                if matches!(field, Field::Editor) {
                    harness.ignore_diagnostics();
                }
                press(&mut harness, field_id.get().unwrap());
                assert!(harness.is_ime_allowed(), "{what}");

                is_there.set(false);
                if let Some(next) = next {
                    others[next].request_focus();
                }
                harness.rebuild();

                let focused = next.map(|next| others[next]);
                let is_focused = |id: ViewId| harness.is_focused(id) == (focused == Some(id));
                assert!(others.into_iter().all(is_focused), "{what}");
                assert_eq!(harness.is_ime_allowed(), is_on, "{what}");
            }
        }
    }

    #[test]
    fn a_removed_field_without_the_focus_leaves_the_input_method_to_the_one_with_it() {
        let is_there = RwSignal::new(true);
        let (mut harness, [input, _]) = over_two_others(|| Field::Input.build().0, is_there);
        press(&mut harness, input);
        is_there.set(false);
        harness.rebuild();
        assert!(harness.is_focused(input) && harness.is_ime_allowed());
    }

    /// As one that draws its own text, and switches the input method itself.
    #[test]
    fn a_plain_view_that_is_removed_leaves_the_apps_input_method_as_it_is() {
        let is_there = RwSignal::new(true);
        let own = Rc::new(Cell::new(None));
        let built = own.clone();
        let view = move || {
            let view = Empty::new().style(|s| s.size(100., 30.).keyboard_navigable());
            built.set(Some(view.view_id()));
            view.into_any()
        };
        let (mut harness, _) = over_two_others(view, is_there);
        let own = own.get().unwrap();
        press(&mut harness, own);
        own.window().set_ime_allowed(true);
        harness.rebuild();
        assert!(harness.is_focused(own) && harness.is_ime_allowed());
        is_there.set(false);
        harness.rebuild();
        assert!(harness.is_ime_allowed());
    }

    type Log = Rc<RefCell<Vec<String>>>;

    /// Logs what `view` hears of the focus, from views in it too.
    fn logged<V: Decorators>(view: V, name: &'static str, log: &Log) -> V::Intermediate
    where
        V::Intermediate: Decorators<Intermediate = V::Intermediate>,
    {
        let (gained, lost) = (log.clone(), log.clone());
        view.on_event_cont(listener::FocusGained, move |_, by_keyboard| {
            let how = if *by_keyboard { " by keyboard" } else { "" };
            gained.borrow_mut().push(format!("{name} gained{how}"));
        })
        .on_event_cont(listener::FocusLost, move |_, _| {
            lost.borrow_mut().push(format!("{name} lost"));
        })
    }

    #[test]
    fn a_field_alone_in_its_window_keeps_the_focus_on_tab_and_hears_nothing() {
        let root = TestRoot::new();
        let log = Log::default();
        let text = RwSignal::new(String::new());
        let input = logged(TextInput::new_rw(text), "input", &log).style(|s| s.size(100., 30.));
        let id = input.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, input, 200., 100.);
        harness.rebuild();
        press(&mut harness, id);
        assert_eq!(log.take(), ["input gained"]);

        tab(&mut harness);

        assert!(harness.is_focused(id));
        assert_eq!(log.take(), Vec::<String>::new());
        assert!(harness.is_ime_allowed());
        harness.type_text("你");
        harness.rebuild();
        assert_eq!(text.get_untracked(), "你");
    }

    #[test]
    fn a_view_that_keeps_the_focus_gets_its_focus_visible_from_tab() {
        use crate::style::Background;
        use peniko::{Brush, color::palette::css::RED};
        let root = TestRoot::new();
        let view = Empty::new().style(|s| {
            s.size(10., 10.)
                .keyboard_navigable()
                .focus_visible(|s| s.background(RED))
        });
        let id = view.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
        harness.rebuild();
        press(&mut harness, id);
        let is_red = |harness: &HeadlessHarness| {
            harness.computed_style(id).get(Background) == Some(Brush::Solid(RED))
        };
        assert!(harness.is_focused(id) && !is_red(&harness), "by a press");
        tab(&mut harness);
        assert!(harness.is_focused(id) && is_red(&harness), "by Tab");
        press(&mut harness, id);
        assert!(
            harness.is_focused(id) && !is_red(&harness),
            "by a press again"
        );
    }

    #[test]
    fn a_button_whose_key_is_down_as_the_window_loses_the_keyboard_is_let_go() {
        for code in [Code::Enter, Code::Space] {
            let key = match code {
                Code::Enter => Key::Named(NamedKey::Enter),
                _ => Key::Character(" ".into()),
            };
            let root = TestRoot::new();
            let clicks = Rc::new(Cell::new(0));
            let count = clicks.clone();
            let button = crate::views::Button::new()
                .children("go")
                .style(|s| s.width(60.0).active(|s| s.width(70.0)))
                .on_event_stop(listener::Click, move |_, _| count.set(count.get() + 1));
            let id = button.view_id();
            let mut harness = HeadlessHarness::new_with_size(root, button, 100., 100.);
            id.request_focus();
            harness.rebuild();
            let down = |harness: &mut HeadlessHarness| {
                harness.key_down(key.clone(), code, Modifiers::empty());
                harness.rebuild();
            };
            down(&mut harness);
            assert!(harness.is_active(id), "{code:?} is down");
            clicks.set(0);
            harness.with_window(|window| window.focused(false));
            harness.rebuild();
            assert!(
                !harness.is_active(id),
                "{code:?}: the window lost the keyboard"
            );
            assert_eq!(harness.size(id).unwrap().width, 60.0, "{code:?}: its style");
            harness.with_window(|window| window.focused(true));
            harness.rebuild();
            assert_eq!(clicks.get(), 0);
            down(&mut harness);
            assert!(harness.is_active(id), "{code:?} is down again");
            harness.key_up(key.clone(), code, Modifiers::empty());
            harness.rebuild();
            assert!(!harness.is_active(id), "{code:?} is up");
            assert_eq!(clicks.get(), 1, "{code:?}");
        }
    }

    /// `outer` holds `first` and `inner`, which holds `second`.
    #[test]
    fn the_view_that_loses_the_focus_hears_of_it_before_the_one_that_gets_it() {
        let root = TestRoot::new();
        let log = Log::default();
        let view = |name| {
            let view = Empty::new().style(|s| s.size(10., 10.).keyboard_navigable());
            logged(view, name, &log)
        };
        let (first, second) = (view("first"), view("second"));
        let (first_id, second_id) = (first.view_id(), second.view_id());
        let inner = logged(Stack::new().children((second,)), "inner", &log)
            .style(|s| s.padding(10.).keyboard_navigable());
        let inner_id = inner.view_id();
        let outer = logged(Stack::new().children((first, inner)), "outer", &log)
            .style(|s| s.gap(10.).keyboard_navigable());
        let mut harness = HeadlessHarness::new_with_size(root, outer, 200., 100.);
        harness.rebuild();
        press(&mut harness, first_id);
        assert_eq!(log.take(), ["first gained", "outer gained"]);

        press(&mut harness, second_id);
        let to_second = ["second gained", "inner gained", "outer gained"];
        let from_first = ["first lost", "outer lost"];
        assert_eq!(log.take(), [&from_first[..], &to_second].concat());

        inner_id.request_focus();
        harness.rebuild();
        let from_second = ["second lost", "inner lost", "outer lost"];
        let to_inner = ["inner gained", "outer gained"];
        assert_eq!(log.take(), [&from_second[..], &to_inner].concat());

        second_id.request_focus();
        harness.rebuild();
        let from_inner = ["inner lost", "outer lost"];
        assert_eq!(log.take(), [&from_inner[..], &to_second].concat());

        second_id.clear_focus();
        harness.rebuild();
        assert_eq!(log.take(), from_second);
    }
}

#[cfg(test)]
mod key_click_tests {
    use std::{cell::RefCell, rc::Rc};

    use ui_events::keyboard::{Code, Key, KeyboardEvent, Modifiers, NamedKey};

    use crate::event::{Event, EventCallbackConfig, EventCx, EventPropagation, Phases, listener};
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::view::ParentView;
    use crate::views::{Button, Decorators, Stack, TextArea, TextInput};
    use crate::{AnyView, HasViewId, IntoView, ViewId};

    type Log = Rc<RefCell<Vec<String>>>;

    fn keys() -> [(Key, Code); 3] {
        let enter = Key::Named(NamedKey::Enter);
        [
            (Key::Character(" ".into()), Code::Space),
            (enter.clone(), Code::Enter),
            (enter, Code::NumpadEnter),
        ]
    }

    /// A view in a row that is clickable and that logs its clicks. `build` gives the view, and the one
    /// of it that is to have the focus.
    fn in_a_row(build: impl FnOnce() -> (AnyView, ViewId)) -> (HeadlessHarness, ViewId, Log) {
        let root = TestRoot::new();
        let (view, focus) = build();
        let log = Log::default();
        let clicks = log.clone();
        let row = Stack::new()
            .children((view,))
            .on_event_cont(listener::Click, move |_, _| {
                clicks.borrow_mut().push("row".into());
            });
        let row_id = row.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, row, 200., 100.);
        harness.rebuild();
        focus.request_focus();
        harness.rebuild();
        assert!(harness.is_focused(focus));
        (harness, row_id, log)
    }

    /// Presses the key, holds it for two repeats and lets go of it. Gives whether `row` looked
    /// pressed.
    fn hold(harness: &mut HeadlessHarness, row: ViewId, (key, code): (Key, Code)) -> bool {
        harness.key_down(key.clone(), code, Modifiers::empty());
        harness.rebuild();
        let was_active = harness.is_active(row);
        for _ in 0..2 {
            harness.dispatch_event(Event::Key(
                KeyboardEvent {
                    key: key.clone(),
                    code,
                    repeat: true,
                    ..KeyboardEvent::default()
                }
                .into(),
            ));
        }
        harness.key_up(key, code, Modifiers::empty());
        harness.rebuild();
        was_active
    }

    const FIELDS: usize = if cfg!(feature = "editor") { 3 } else { 2 };

    fn fields() -> Vec<(&'static str, AnyView, ViewId)> {
        let input = TextInput::new("").style(|s| s.size(100., 30.));
        let area = TextArea::new("").style(|s| s.size(100., 30.));
        let ids = [input.view_id(), area.view_id()];
        let mut fields = vec![
            ("input", input.into_any(), ids[0]),
            ("area", area.into_any(), ids[1]),
        ];
        #[cfg(feature = "editor")]
        {
            use floem_reactive::SignalGet;
            let editor = crate::views::TextEditor::new("");
            let id = editor.editor().editor_view_id.get_untracked().unwrap();
            let editor = editor.style(|s| s.size(100., 30.));
            fields.push(("editor", editor.into_any(), id));
        }
        fields
    }

    #[test]
    fn a_key_typed_in_a_field_clicks_nothing_around_it() {
        for key in keys() {
            for n in 0..FIELDS {
                let mut name = "";
                let (mut harness, row, log) = in_a_row(|| {
                    let (its_name, view, id) = fields().swap_remove(n);
                    name = its_name;
                    (view, id)
                });
                let was_active = hold(&mut harness, row, key.clone());
                let what = format!("{name}, {:?}", key.1);
                assert_eq!(log.take(), Vec::<String>::new(), "{what}");
                assert!(!was_active, "{what}: the row looks pressed");
            }
        }
    }

    /// A view that takes clicks and has the focus.
    fn own_view(log: &Log) -> Stack {
        let clicks = log.clone();
        Stack::new()
            .style(|s| s.size(20., 20.).keyboard_navigable())
            .on_event_cont(listener::Click, move |_, _| {
                clicks.borrow_mut().push("own".into());
            })
    }

    /// Has a [`Stack`] stop the key in `View::event`, or in `event_capture`.
    struct StopsKeys {
        stack: Stack,
        in_capture: bool,
    }

    impl crate::view::View for StopsKeys {
        fn id(&self) -> ViewId {
            self.stack.view_id()
        }

        fn event_capture(&mut self, cx: &mut EventCx) -> EventPropagation {
            self.answer(cx, true)
        }

        fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
            self.answer(cx, false)
        }
    }

    impl StopsKeys {
        fn answer(&self, cx: &EventCx, in_capture: bool) -> EventPropagation {
            if in_capture == self.in_capture && matches!(cx.event, Event::Key(_)) {
                EventPropagation::Stop
            } else {
                EventPropagation::Continue
            }
        }
    }

    type Handle = fn(Stack) -> AnyView;

    /// The clicks on a view with the focus, handled in this way, and on the row around it.
    fn clicks_of(handle: Handle, key: (Key, Code)) -> [Vec<String>; 2] {
        let own_clicks = Log::default();
        let (mut harness, row, log) = in_a_row(|| {
            let own = own_view(&own_clicks);
            let id = own.view_id();
            (handle(own), id)
        });
        hold(&mut harness, row, key);
        [own_clicks.take(), log.take()]
    }

    #[test]
    fn a_key_whose_press_was_handled_makes_no_click() {
        let ways: [(&str, Handle); 2] = [
            ("default prevented", |view| {
                view.on_event_cont(listener::KeyDown, |cx, _| cx.prevent_default())
                    .into_any()
            }),
            ("stopped by the view", |stack| {
                let in_capture = false;
                StopsKeys { stack, in_capture }.into_any()
            }),
        ];
        for key in keys() {
            for (way, handle) in ways {
                let clicks = clicks_of(handle, key.clone()).concat();
                assert_eq!(clicks, Vec::<String>::new(), "{way}, {:?}", key.1);
            }
        }
    }

    #[test]
    fn a_release_whose_default_is_prevented_makes_no_click() {
        for key in keys() {
            let handle: Handle = |view| {
                view.on_event_cont(listener::KeyUp, |cx, _| cx.prevent_default())
                    .into_any()
            };
            // Those of the two repeats.
            assert_eq!(clicks_of(handle, key), [["own"; 2], ["row"; 2]]);
        }
    }

    /// As in a list that takes the arrows, or a dialog that lets no key out.
    #[test]
    fn a_key_that_a_listener_or_a_view_above_stops_clicks() {
        let ways: [(&str, Handle); 5] = [
            ("on the view", |view| {
                view.on_event_stop(listener::KeyDown, |_, _| {})
                    .on_event_stop(listener::KeyUp, |_, _| {})
                    .into_any()
            }),
            ("above it", |view| {
                Stack::new()
                    .children((view,))
                    .on_event_stop(listener::KeyDown, |_, _| {})
                    .into_any()
            }),
            ("on the way down", |view| {
                let capture = EventCallbackConfig {
                    phases: Phases::CAPTURE,
                };
                Stack::new()
                    .children((view,))
                    .on_event_with_config(listener::KeyDown, capture, |_, _| EventPropagation::Stop)
                    .into_any()
            }),
            ("by a view above it", |view| {
                let stack = Stack::new().children((view,));
                let in_capture = false;
                StopsKeys { stack, in_capture }.into_any()
            }),
            ("by a view above it, on the way down", |view| {
                let stack = Stack::new().children((view,));
                let in_capture = true;
                StopsKeys { stack, in_capture }.into_any()
            }),
        ];
        for key in keys() {
            for (way, handle) in ways {
                let clicks = clicks_of(handle, key.clone());
                assert_eq!(clicks, [["own"; 3], ["row"; 3]], "{way}, {:?}", key.1);
            }
        }
    }

    /// As where Enter on a row opens a field for its name.
    #[test]
    fn a_press_that_opens_a_field_leaves_nothing_pressed() {
        for (key, code) in keys() {
            let root = TestRoot::new();
            let input = TextInput::new("").style(|s| s.size(100., 30.));
            let input_id = input.view_id();
            let opens = own_view(&Log::default())
                .on_event_cont(listener::KeyDown, move |_, _| input_id.request_focus());
            let other = own_view(&Log::default());
            let (opens_id, other_id) = (opens.view_id(), other.view_id());
            let view =
                Stack::new().children((opens.into_any(), input.into_any(), other.into_any()));
            let mut harness = HeadlessHarness::new_with_size(root, view, 200., 100.);
            harness.rebuild();
            opens_id.request_focus();
            harness.rebuild();

            harness.key_down(key.clone(), code, Modifiers::empty());
            harness.rebuild();
            assert!(harness.is_focused(input_id));
            harness.key_up(key.clone(), code, Modifiers::empty());
            harness.rebuild();
            assert!(!harness.is_active(input_id), "{code:?}: the field");

            other_id.request_focus();
            harness.rebuild();
            assert!(!harness.is_active(other_id), "{code:?}: before its press");
            harness.key_down(key, code, Modifiers::empty());
            harness.rebuild();
            assert!(harness.is_active(other_id), "{code:?}: while pressed");
        }
    }

    #[test]
    fn a_key_clicks_a_button_and_what_is_around_it() {
        for key in keys() {
            let button_clicks = Log::default();
            let clicks = button_clicks.clone();
            let (mut harness, row, log) = in_a_row(|| {
                let button =
                    Button::new()
                        .children("Send")
                        .on_event_cont(listener::Click, move |_, _| {
                            clicks.borrow_mut().push("button".into());
                        });
                let id = button.view_id();
                (button.into_any(), id)
            });
            assert!(hold(&mut harness, row, key), "the row looks pressed");
            // Two repeats and the release.
            assert_eq!(button_clicks.take(), ["button"; 3]);
            assert_eq!(log.take(), ["row"; 3]);
        }
    }
}

#[cfg(test)]
mod unfocused_key_tests {
    use crate::view::ParentView;
    use std::{cell::RefCell, rc::Rc};

    use floem_reactive::SignalGet;

    use ui_events::keyboard::{Code, Key, KeyState, KeyboardEvent, Location, Modifiers, NamedKey};

    use crate::event::{Event, EventPropagation, listener};
    use crate::event::{EventCallbackConfig, Phases};
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::views::{Decorators, Empty, RowList, Stack};
    use crate::{HasViewId, ViewId};

    type Log = Rc<RefCell<Vec<String>>>;

    fn press_tab(harness: &mut HeadlessHarness) {
        harness.dispatch_event(Event::Key(
            KeyboardEvent {
                key: Key::Named(NamedKey::Tab),
                code: Code::Tab,
                modifiers: Modifiers::default(),
                location: Location::Standard,
                is_composing: false,
                repeat: false,
                state: KeyState::Down,
            }
            .into(),
        ));
    }

    /// Records each key-down step that reaches the view as `"<phase>:<name>:<key>"`, continuing
    /// propagation unless `stop` holds.
    fn logged_keys<V: Decorators>(
        view: V,
        name: &'static str,
        log: &Log,
        stop: bool,
    ) -> V::Intermediate {
        let log = log.clone();
        view.on_event_with_config(
            listener::KeyDown,
            EventCallbackConfig {
                phases: Phases::STANDARD,
            },
            move |cx, event| {
                log.borrow_mut()
                    .push(format!("{:?}:{name}:{:?}", cx.phase, event.event.key));
                if stop {
                    EventPropagation::Stop
                } else {
                    EventPropagation::Continue
                }
            },
        )
    }

    fn character(c: &str) -> Key {
        Key::Character(c.into())
    }

    /// An app view holding a keyboard-navigable child, with nothing focused.
    struct Unfocused {
        harness: HeadlessHarness,
        app: ViewId,
        child: ViewId,
    }

    fn unfocused(
        app: impl FnOnce(Stack) -> Stack,
        child: impl FnOnce(Empty) -> Empty,
    ) -> Unfocused {
        unfocused_in(Window::Bare, app, child)
    }

    /// How the test window holds the app's view.
    #[derive(Clone, Copy, Debug)]
    enum Window {
        /// Directly under the window root.
        Bare,
        /// Under floem's context menu wrappers, as a real window holds it where floem draws its
        /// own context menus.
        #[cfg(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32"))]
        Wrapped,
    }

    /// Each way of holding the app's view that this platform's windows use.
    const WINDOWS: &[Window] = &[
        Window::Bare,
        #[cfg(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32"))]
        Window::Wrapped,
    ];

    fn unfocused_in(
        window: Window,
        app: impl FnOnce(Stack) -> Stack,
        child: impl FnOnce(Empty) -> Empty,
    ) -> Unfocused {
        let root = TestRoot::new();
        let child = child(Empty::new().style(|s| s.size(10.0, 10.0).keyboard_navigable()));
        let child_id = child.view_id();
        let app = app(Stack::new()
            .children((child,))
            .style(|s| s.size(100.0, 100.0)));
        let app_id = app.view_id();
        let harness = match window {
            Window::Bare => HeadlessHarness::new_with_size(root, app, 100.0, 100.0),
            #[cfg(any(target_os = "linux", target_os = "freebsd", target_arch = "wasm32"))]
            Window::Wrapped => HeadlessHarness::new_with_context_menu(root, app, 100.0, 100.0),
        };
        Unfocused {
            harness,
            app: app_id,
            child: child_id,
        }
    }

    fn nothing_focused(harness: &HeadlessHarness) -> bool {
        harness.with_window(|window| window.window_state.focused_view().is_none())
    }

    #[test]
    fn with_nothing_focused_a_typing_key_and_a_plain_arrow_reach_the_app_view_and_no_other_view() {
        for &window in WINDOWS {
            let log = Log::default();
            let mut scene = unfocused_in(
                window,
                |app| logged_keys(app, "app", &log, false),
                |child| logged_keys(child, "child", &log, false),
            );
            assert!(nothing_focused(&scene.harness));
            scene
                .harness
                .key_down(character("a"), Code::KeyA, Modifiers::empty());
            scene.harness.key_down(
                Key::Named(NamedKey::ArrowDown),
                Code::ArrowDown,
                Modifiers::empty(),
            );
            assert_eq!(
                *log.borrow(),
                [
                    format!("Target:app:{:?}", character("a")),
                    format!("Target:app:{:?}", Key::Named(NamedKey::ArrowDown)),
                ],
                "each key reaches the app view once, as its target, and the child not at all \
                 ({window:?} window)"
            );
        }
    }

    #[test]
    fn with_nothing_focused_a_key_up_and_an_ime_commit_reach_the_app_view() {
        for &window in WINDOWS {
            let log = Log::default();
            let ups = log.clone();
            let commits = log.clone();
            let mut scene = unfocused_in(
                window,
                |app| {
                    app.on_event_cont(listener::KeyUp, move |_, event| {
                        ups.borrow_mut().push(format!("up:{:?}", event.event.key));
                    })
                    .on_event_cont(listener::ImeCommit, move |_, text| {
                        commits.borrow_mut().push(format!("commit:{text}"));
                    })
                },
                |child| child,
            );
            scene
                .harness
                .key_up(character("a"), Code::KeyA, Modifiers::empty());
            scene.harness.type_text("é");
            assert_eq!(
                *log.borrow(),
                [format!("up:{:?}", character("a")), "commit:é".to_string()],
                "{window:?} window"
            );
        }
    }

    #[test]
    fn with_nothing_focused_a_shortcut_reaches_the_app_view_once_and_no_other_view() {
        for &window in WINDOWS {
            for app_stops in [false, true] {
                let log = Log::default();
                let mut scene = unfocused_in(
                    window,
                    |app| logged_keys(app, "app", &log, app_stops),
                    |child| logged_keys(child, "child", &log, false),
                );
                scene
                    .harness
                    .key_down(character("s"), Code::KeyS, Modifiers::CONTROL);
                let s = format!("{:?}", character("s"));
                assert_eq!(
                    *log.borrow(),
                    [format!("Target:app:{s}")],
                    "with the app view {} the key ({window:?} window)",
                    if app_stops {
                        "handling"
                    } else {
                        "not handling"
                    }
                );
            }
        }
    }

    #[test]
    fn with_nothing_focused_a_list_as_the_app_view_moves_its_selection_on_arrow_down() {
        let root = TestRoot::new();
        let selection = floem_reactive::RwSignal::new(Some(0));
        let rows = (0..3).map(|_| Empty::new().style(|s| s.size(10.0, 10.0)));
        let list = RowList::new(rows, selection, |_| {});
        let mut harness = HeadlessHarness::new_with_size(root, list, 100.0, 100.0);
        assert!(nothing_focused(&harness));
        harness.key_down(
            Key::Named(NamedKey::ArrowDown),
            Code::ArrowDown,
            Modifiers::empty(),
        );
        assert_eq!(
            selection.get_untracked(),
            Some(1),
            "ArrowDown moves the selection to the second item"
        );
        assert!(nothing_focused(&harness), "the list is not focused");
    }

    #[test]
    fn keys_routed_to_the_app_view_do_not_focus_it() {
        let log = Log::default();
        let gained = log.clone();
        let mut scene = unfocused(
            |app| {
                app.on_event_cont(listener::FocusGained, move |_, _| {
                    gained.borrow_mut().push("focus gained".to_string());
                })
                .style(|s| s.focus(|s| s.width(50.0)).focus_visible(|s| s.width(50.0)))
            },
            |child| child,
        );
        scene
            .harness
            .key_press(character("a"), Code::KeyA, Modifiers::empty());
        scene
            .harness
            .key_press(character("s"), Code::KeyS, Modifiers::CONTROL);
        scene.harness.type_text("é");
        scene.harness.recompute_styles();
        assert!(nothing_focused(&scene.harness), "nothing is focused");
        assert!(
            !scene.harness.is_focused(scene.app),
            "the app view is not focused"
        );
        assert!(
            log.borrow().is_empty(),
            "no FocusGained: {:?}",
            log.borrow()
        );
        assert!(
            scene.harness.layout_rect_in_parent(scene.app).width() > 99.0,
            "no focus style applied"
        );
    }

    #[test]
    fn with_nothing_focused_tab_focuses_the_first_navigable_view_unless_the_app_view_prevents_it() {
        for prevent in [false, true] {
            let mut scene = unfocused(
                |app| {
                    app.on_event_cont(listener::KeyDown, move |cx, _| {
                        if prevent {
                            cx.prevent_default();
                        }
                    })
                },
                |child| child,
            );
            press_tab(&mut scene.harness);
            assert_eq!(
                scene.harness.is_focused(scene.child),
                !prevent,
                "Tab focuses the child unless the app view prevents its default (prevent: {prevent})"
            );
        }
    }

    #[test]
    fn with_a_focused_view_a_typing_key_goes_to_it_and_bubbles_through_the_app_view() {
        let log = Log::default();
        let mut scene = unfocused(
            |app| logged_keys(app, "app", &log, false),
            |child| logged_keys(child, "child", &log, false),
        );
        press_tab(&mut scene.harness);
        assert!(scene.harness.is_focused(scene.child));
        log.borrow_mut().clear();
        scene
            .harness
            .key_down(character("a"), Code::KeyA, Modifiers::empty());
        let a = format!("{:?}", character("a"));
        assert_eq!(
            *log.borrow(),
            [
                format!("Capture:app:{a}"),
                format!("Target:child:{a}"),
                format!("Bubble:app:{a}"),
            ]
        );
    }
}
