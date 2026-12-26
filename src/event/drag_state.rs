use std::{any::Any, rc::Rc, time::Duration};

use peniko::kurbo::Point;
use ui_events::pointer::{
    PointerButton, PointerButtonEvent, PointerInfo, PointerState, PointerUpdate,
};

use crate::{
    BoxTree, ElementId,
    animate::easing::{Easing, Linear},
    event::{
        DragCancelEvent, DragEndEvent, DragEnterEvent, DragLeaveEvent, DragMoveEvent,
        DragSourceEvent, DragStartEvent, DragTargetEvent,
    },
    message::{UpdateMessage, add_update_message},
    platform::Instant,
    timer::Timer,
    unit::Pct,
};

/// Default duration for drag preview return animation in milliseconds.
const DEFAULT_ANIMATION_DURATION_MS: f64 = 300.0;

/// Configuration for draggable behavior and animations.
#[derive(Clone, Debug)]
pub struct DragConfig {
    /// Minimum distance (in logical pixels) pointer must move before drag starts.
    pub threshold: f64,
    /// Duration of the return animation when drag is released.
    pub animation_duration: Duration,
    /// Easing function for the return animation.
    pub easing: Rc<dyn Easing>,
    /// Optional custom data to pass through drag events
    pub custom_data: Option<Rc<dyn Any>>,
    /// If true, track drop targets and emit DragTargetEvents (Enter/Move/Leave/Drop).
    /// If false, only emit DragSourceEvents (Start/Move/End/Cancel) - simpler state machine.
    pub track_targets: bool,
}

impl DragConfig {
    /// Create a new drag configuration with custom parameters.
    pub fn new(
        threshold: f64,
        animation_duration: Duration,
        easing: impl Easing + 'static,
    ) -> Self {
        Self {
            threshold,
            animation_duration,
            easing: Rc::new(easing),
            custom_data: None,
            track_targets: true,
        }
    }

    /// Set the drag threshold distance.
    pub fn threshold(mut self, threshold: f64) -> Self {
        self.threshold = threshold;
        self
    }

    /// Set the animation duration.
    pub fn animation_duration(mut self, duration: Duration) -> Self {
        self.animation_duration = duration;
        self
    }

    /// Set the easing function.
    pub fn easing(mut self, easing: impl Easing + 'static) -> Self {
        self.easing = Rc::new(easing);
        self
    }

    /// Attach custom data to pass through drag events.
    pub fn custom_data(mut self, data: impl Any + 'static) -> Self {
        self.custom_data = Some(Rc::new(data));
        self
    }

    /// Set whether to track drop targets.
    ///
    /// When `true` (default), emits DragTargetEvents (Enter/Move/Leave/Drop) to elements
    /// under the dragged element, and DragSourceEvents (Enter/Leave) when hovering targets.
    ///
    /// When `false`, only emits DragSourceEvents (Start/Move/End/Cancel) - a simpler
    /// state machine useful for pan/zoom, sliders, and custom drag interactions.
    pub fn track_targets(mut self, track_targets: bool) -> Self {
        self.track_targets = track_targets;
        self
    }
}

impl Default for DragConfig {
    fn default() -> Self {
        Self {
            threshold: 3.0,
            animation_duration: Duration::from_millis(DEFAULT_ANIMATION_DURATION_MS as u64),
            easing: Rc::new(Linear),
            custom_data: None,
            track_targets: true,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct DraggingPreview {
    pub element_id: ElementId,
    pub drag_point_pct: (Pct, Pct),
}

/// Tracks drag state for elements.
///
/// # Drag Lifecycle
///
/// 1. **Pointer Capture**: An element must first gain pointer capture via
///    `cx.set_pointer_capture()` in response to a pointer down event.
///
/// 2. **Request Drag**: When the element receives `PointerCaptureEvent::Gained`,
///    it can call `cx.request_drag()` to begin tracking a potential drag.
///
/// 3. **Threshold Tracking**: The drag tracker monitors pointer movement. Once
///    the pointer moves beyond the threshold distance, the drag activates.
///
/// 4. **Drag Start**: When threshold is exceeded, `DragSourceEvent::Start` is dispatched
///    to the dragging element.
///
/// 5. **Drag Movement**: While dragging, `DragSourceEvent::Move` is sent to the dragging
///    element, and `DragTargetEvent::Enter`/`Leave` are sent to drop targets.
///
/// 6. **Drag End**: On pointer up over a view, `DragTargetEvent::Drop` goes from that view outwards
///    until one stops it, then the dragged element gets `DragSourceEvent::End`, then the `Leave`
///    events for the elements the drag was over are sent, as the HTML drag-and-drop model fires
///    `drop` before `dragend`. The dragged element can be a drop target of its own drag. A drop
///    that a view stops, or whose default it prevents, is taken: the preview does not fly back.
///    A `PointerCancel` sends the `Leave` events and then `DragSourceEvent::Cancel`.
///
/// # Example
///
/// ```rust
/// use floem::event::{
///     DragConfig, DragEvent, DragSourceEvent, DragTargetEvent, Event, EventCx, EventPropagation,
///     PointerCaptureEvent,
/// };
/// use ui_events::pointer::PointerEvent;
///
/// fn handle(event: Event, cx: &mut EventCx) -> EventPropagation {
///     match event {
///         Event::Pointer(PointerEvent::Down(pe)) => {
///             if let Some(pointer_id) = pe.pointer.pointer_id {
///                 cx.request_pointer_capture(pointer_id);
///             }
///         }
///         Event::PointerCapture(PointerCaptureEvent::Gained(drag_token)) => {
///             cx.start_drag(drag_token, DragConfig::default(), true);
///         }
///         Event::Drag(DragEvent::Source(DragSourceEvent::Start(_))) => {
///             println!("Drag started!");
///         }
///         Event::Drag(DragEvent::Source(DragSourceEvent::End(e))) => {
///             println!("Drag ended, taken by {:?}", e.other_element);
///         }
///         Event::Drag(DragEvent::Target(DragTargetEvent::Drop(e))) => {
///             println!("Took element {:?}", e.other_element);
///             return EventPropagation::Stop;
///         }
///         _ => {}
///     }
///     EventPropagation::Continue
/// }
/// ```
pub(crate) struct DragTracker {
    /// Pending drag request (element has requested drag, tracking threshold).
    /// Only elements with pointer capture can request drag.
    pub pending_drag: Option<PendingDragState>,

    /// The currently active drag (after threshold exceeded).
    /// Only one drag can be active at a time per window.
    pub active_drag: Option<ActiveDragState>,

    /// Hover state for tracking drag enter/leave events on drop targets.
    pub hover_state: understory_event_state::hover::HoverState<ElementId>,
}

/// State of a pending drag request (before threshold exceeded).
#[derive(Clone, Debug)]
pub(crate) struct PendingDragState {
    /// The element that requested drag
    pub element_id: ElementId,
    /// Pointer state when drag was requested
    pub start_state: PointerState,
    /// Which button initiated the drag
    pub button: Option<PointerButton>,
    /// Minimum distance (in logical pixels) pointer must move before drag starts.
    pub threshold: f64,
    /// When true, the view will be moved to be under the cursor automatically by floem.
    pub use_default_preview: bool,
    /// Duration of return animation
    pub animation_duration: Duration,
    /// Easing function for return animation
    pub easing: Rc<dyn Easing>,
    /// Custom data to pass through drag events
    pub custom_data: Option<Rc<dyn Any>>,
    /// Whether to track drop targets and emit target events
    pub track_targets: bool,
}

/// State of an active drag (threshold exceeded).
#[derive(Clone, Debug)]
pub(crate) struct ActiveDragState {
    /// The element being dragged
    pub element_id: ElementId,
    /// Current pointer state
    pub current_state: PointerState,
    /// Pointer state when drag started
    pub start_state: PointerState,
    /// Which button is being held
    pub button: Option<PointerButton>,
    /// When drag was released (for animation)
    pub released_at: Option<Instant>,
    /// Where drag was released (for animation)
    pub release_location: Option<Point>,
    /// Duration of the return animation
    pub animation_duration: Duration,
    /// Easing function for the return animation
    pub easing: Rc<dyn Easing>,
    /// Timer for scheduled animation frames
    pub animation_timer: Option<Timer>,
    /// Natural layout position before drag transform (for animation)
    pub natural_position: Option<Point>,
    /// Last position override we applied via set_world_position (for detecting layout changes)
    pub last_applied_position: Option<Point>,

    pub dragging_preview: Option<DraggingPreview>,
    /// Custom data to pass through drag events
    pub custom_data: Option<Rc<dyn Any>>,
    /// Whether to track drop targets and emit target events
    pub track_targets: bool,
}
impl ActiveDragState {
    /// Returns true if the animation has completed.
    pub fn is_animation_complete(&self, now: Instant) -> bool {
        let Some(released_at) = self.released_at else {
            return false;
        };

        let elapsed = now.saturating_duration_since(released_at).as_secs_f64();
        let duration_secs = self.animation_duration.as_secs_f64();
        let time = elapsed / duration_secs;

        self.easing.finished(time)
    }

    /// Update natural position by detecting layout changes.
    ///
    /// Compares the current transform translation to the last applied position.
    /// If they differ, layout has changed and natural position is updated.
    ///
    /// # Arguments
    /// * `current_transform` - The current world transform from get-or-compute APIs
    ///
    /// # Returns
    /// The natural position to use for positioning calculations
    pub fn update_and_get_natural_position(
        &mut self,
        current_transform: peniko::kurbo::Affine,
    ) -> Point {
        // Extract current translation from transform
        let current_translation = Point::new(
            current_transform.translation().x,
            current_transform.translation().y,
        );

        // Detect if layout changed by comparing to last applied position
        let layout_changed = self
            .last_applied_position
            .map(|last| {
                // If current translation doesn't match what we applied, layout changed
                (current_translation.x - last.x).abs() > 0.01
                    || (current_translation.y - last.y).abs() > 0.01
            })
            .unwrap_or(true); // First time, always update

        // Update natural position if layout changed
        if layout_changed {
            self.natural_position = Some(current_translation);
        }

        // Return natural position to use
        self.natural_position.unwrap_or(current_translation)
    }

    /// Record the position that was just applied.
    ///
    /// This is used for detecting layout changes on the next frame.
    pub fn record_applied_position(&mut self, position: Point) {
        self.last_applied_position = Some(position);
    }

    /// Returns true if an animation frame should be scheduled.
    pub fn should_schedule_animation_frame(&self, now: Instant) -> bool {
        self.released_at.is_some() && !self.is_animation_complete(now)
    }

    /// Calculate the position for the drag preview.
    ///
    /// # Arguments
    /// * `natural_position` - The natural layout position (top-left corner) of the element
    /// * `drag_point_offset` - The offset from top-left to where the user grabbed the element
    /// * `now` - The time of the window, by which the flight back goes
    ///
    /// # Returns
    /// The position to set via `set_world_position(Some(...))`
    pub fn calculate_position(
        &self,
        natural_position: Point,
        drag_point_offset: Point,
        now: Instant,
    ) -> Point {
        if let Some(released_at) = self.released_at
            && !self.is_animation_complete(now)
        {
            // Animating: interpolate element top-left from release position to natural position
            let release_top_left = Point::new(
                self.release_location.unwrap().x - drag_point_offset.x,
                self.release_location.unwrap().y - drag_point_offset.y,
            );

            // Calculate animation progress
            let elapsed = now.saturating_duration_since(released_at).as_secs_f64();
            let duration_secs = self.animation_duration.as_secs_f64();
            let time = elapsed / duration_secs;
            let progress = self.easing.eval(time); // 0.0 at start, 1.0 at end

            // Interpolate from release position to natural position
            Point::new(
                release_top_left.x + (natural_position.x - release_top_left.x) * progress,
                release_top_left.y + (natural_position.y - release_top_left.y) * progress,
            )
        } else if self.released_at.is_some() {
            // Animation complete: position at natural layout position (top-left corner)
            natural_position
        } else {
            // Normal drag: position at cursor (subtract drag_point_offset to position top-left)
            let cursor_point = self.current_state.logical_point();
            Point::new(
                cursor_point.x - drag_point_offset.x,
                cursor_point.y - drag_point_offset.y,
            )
        }
    }
}

/// Events that need to be dispatched, with target element IDs.
pub(crate) enum DragEventDispatch {
    Source(ElementId, DragSourceEvent),
    Target(ElementId, DragTargetEvent),
}

impl DragTracker {
    pub fn new() -> Self {
        Self {
            pending_drag: None,
            active_drag: None,
            hover_state: understory_event_state::hover::HoverState::new(),
        }
    }

    /// Returns true if a drag is currently active (threshold exceeded).
    pub fn is_dragging(&self) -> bool {
        self.active_drag.is_some()
    }

    /// Whether a view that was let go is on its way back to its place.
    pub fn is_flying_back(&self) -> bool {
        self.active_drag
            .as_ref()
            .is_some_and(|drag| drag.released_at.is_some())
    }

    /// Request a drag for an element that has pointer capture.
    pub fn request_drag(
        &mut self,
        element_id: ElementId,
        pointer_state: PointerState,
        button: Option<PointerButton>,
        config: DragConfig,
        use_default_preview: bool,
    ) -> bool {
        // Can't request drag if one is already pending or active (but if the active is animating then we can interrupt it with a new drag)
        if self.pending_drag.is_some()
            || self
                .active_drag
                .as_ref()
                .is_some_and(|a| a.released_at.is_none())
        {
            return false;
        }

        self.pending_drag = Some(PendingDragState {
            element_id,
            start_state: pointer_state,
            button,
            threshold: config.threshold,
            use_default_preview,
            animation_duration: config.animation_duration,
            easing: config.easing,
            custom_data: config.custom_data,
            track_targets: config.track_targets,
        });

        true
    }

    /// Check if the pending drag has exceeded the threshold.
    pub fn check_threshold(
        &mut self,
        move_event: &PointerUpdate,
        box_tree: &mut BoxTree,
    ) -> Option<DragEventDispatch> {
        let pending_state = self.pending_drag.as_ref()?;
        let start_pos = pending_state.start_state.logical_point();
        let current_pos = move_event.current.logical_point();
        let offset = current_pos - start_pos;
        let distance = offset.length();

        if distance >= pending_state.threshold {
            let pending = self.pending_drag.take().unwrap();

            let dragging_preview = if pending.use_default_preview {
                // Get the element's local bounds for size
                let local_bounds = box_tree
                    .local_bounds(pending.element_id.0)
                    .unwrap_or_default();

                // Calculate percentage based on custom_pct or initial click position
                // Get world bounds at drag start to know where user clicked
                let start_world_bounds = box_tree
                    .world_bounds(pending.element_id.0)
                    .expect("drag source went stale during threshold check");

                let click_offset_x = start_pos.x - start_world_bounds.x0;
                let click_offset_y = start_pos.y - start_world_bounds.y0;

                // Convert to percentage
                let pct_x = Pct((click_offset_x / local_bounds.width()) * 100.0);
                let pct_y = Pct((click_offset_y / local_bounds.height()) * 100.0);

                Some(DraggingPreview {
                    element_id: pending.element_id,
                    drag_point_pct: (pct_x, pct_y),
                })
            } else {
                None
            };

            self.active_drag = Some(ActiveDragState {
                element_id: pending.element_id,
                current_state: move_event.current.clone(),
                start_state: pending.start_state.clone(),
                button: pending.button,
                released_at: None,
                release_location: None,
                animation_duration: pending.animation_duration,
                easing: pending.easing,
                animation_timer: None,
                natural_position: None,
                last_applied_position: None,
                dragging_preview,
                custom_data: pending.custom_data,
                track_targets: pending.track_targets,
            });

            Some(DragEventDispatch::Source(
                pending.element_id,
                DragSourceEvent::Start(DragStartEvent {
                    start_state: pending.start_state,
                    current_state: move_event.current.clone(),
                    button: pending.button,
                    pointer: move_event.pointer,
                    custom_data: self.active_drag.as_ref().unwrap().custom_data.clone(),
                }),
            ))
        } else {
            None
        }
    }

    pub fn on_pointer_move(
        &mut self,
        move_event: &PointerUpdate,
        hover_path: &[ElementId],
    ) -> Vec<DragEventDispatch> {
        let state = match self.active_drag.as_mut() {
            Some(s) => s,
            None => return Vec::new(),
        };

        if state.released_at.is_some() {
            return vec![];
        }

        state.current_state = move_event.current.clone();

        let mut events = Vec::new();

        // Emit Move event to the dragged element
        events.push(DragEventDispatch::Source(
            state.element_id,
            DragSourceEvent::Move(DragMoveEvent {
                other_element: None,
                start_state: state.start_state.clone(),
                current_state: move_event.current.clone(),
                button: state.button,
                pointer: move_event.pointer,
                custom_data: state.custom_data.clone(),
            }),
        ));

        let dragged_id = state.element_id;
        let track_targets = state.track_targets;

        // Only track drop targets if enabled
        if track_targets {
            // Emit Move event to the current drop target (if hovering over one)
            if let Some(current_target) = hover_path.last().copied()
                && current_target != dragged_id
            {
                events.push(DragEventDispatch::Target(
                    current_target,
                    DragTargetEvent::Move(DragMoveEvent {
                        other_element: Some(dragged_id),
                        start_state: state.start_state.clone(),
                        current_state: move_event.current.clone(),
                        button: state.button,
                        pointer: move_event.pointer,
                        custom_data: state.custom_data.clone(),
                    }),
                ));
            }

            // Update hover state and generate Enter/Leave events
            let hover_events = self.hover_state.update_path(hover_path);
            for hover_event in hover_events {
                match hover_event {
                    understory_event_state::hover::HoverEvent::Enter(drop_target) => {
                        if drop_target != dragged_id {
                            // Send Enter to the dragged element (telling it which target was entered)
                            events.push(DragEventDispatch::Source(
                                dragged_id,
                                DragSourceEvent::Enter(DragEnterEvent {
                                    other_element: drop_target,
                                    start_state: state.start_state.clone(),
                                    current_state: move_event.current.clone(),
                                    button: state.button,
                                    pointer: move_event.pointer,
                                    custom_data: state.custom_data.clone(),
                                }),
                            ));

                            // Send Enter to the drop target (telling it which element entered)
                            events.push(DragEventDispatch::Target(
                                drop_target,
                                DragTargetEvent::Enter(DragEnterEvent {
                                    other_element: dragged_id,
                                    start_state: state.start_state.clone(),
                                    current_state: move_event.current.clone(),
                                    button: state.button,
                                    pointer: move_event.pointer,
                                    custom_data: state.custom_data.clone(),
                                }),
                            ));
                        }
                    }
                    understory_event_state::hover::HoverEvent::Leave(drop_target) => {
                        if drop_target != dragged_id {
                            // Send Leave to the dragged element (telling it which target was left)
                            events.push(DragEventDispatch::Source(
                                dragged_id,
                                DragSourceEvent::Leave(DragLeaveEvent {
                                    other_element: drop_target,
                                    start_state: state.start_state.clone(),
                                    current_state: move_event.current.clone(),
                                    button: state.button,
                                    pointer: move_event.pointer,
                                    custom_data: state.custom_data.clone(),
                                }),
                            ));

                            // Send Leave to the drop target (telling it which element left)
                            events.push(DragEventDispatch::Target(
                                drop_target,
                                DragTargetEvent::Leave(DragLeaveEvent {
                                    other_element: dragged_id,
                                    start_state: state.start_state.clone(),
                                    current_state: move_event.current.clone(),
                                    button: state.button,
                                    pointer: move_event.pointer,
                                    custom_data: state.custom_data.clone(),
                                }),
                            ));
                        }
                    }
                }
            }
        }

        events
    }

    pub fn on_pointer_up(
        &mut self,
        button_event: &PointerButtonEvent,
        now: Instant,
    ) -> Vec<DragEventDispatch> {
        // Clear any pending drag
        if self.pending_drag.is_some() {
            self.pending_drag = None;
            return Vec::new();
        }

        let mut state = match self.active_drag.take() {
            Some(s) => s,
            None => return Vec::new(),
        };

        // Both are empty for a drag that does not track targets.
        let drop_target = self.hover_state.current_path().last().copied();
        let left = self.hover_state.clear();

        let ends_with = |other_element| DragEndEvent {
            other_element,
            start_state: state.start_state.clone(),
            current_state: button_event.state.clone(),
            button: state.button,
            pointer: button_event.pointer,
            custom_data: state.custom_data.clone(),
        };
        let leaves_from = |other_element| DragLeaveEvent {
            other_element,
            start_state: state.start_state.clone(),
            current_state: button_event.state.clone(),
            button: state.button,
            pointer: button_event.pointer,
            custom_data: state.custom_data.clone(),
        };

        let mut events = Vec::new();
        if let Some(target) = drop_target {
            events.push(DragEventDispatch::Target(
                target,
                DragTargetEvent::Drop(ends_with(Some(state.element_id))),
            ));
        }
        // The router fills in who took the drop.
        events.push(DragEventDispatch::Source(
            state.element_id,
            DragSourceEvent::End(ends_with(None)),
        ));
        for hover_event in left {
            if let understory_event_state::hover::HoverEvent::Leave(target) = hover_event
                && target != state.element_id
            {
                events.push(DragEventDispatch::Source(
                    state.element_id,
                    DragSourceEvent::Leave(leaves_from(target)),
                ));
                events.push(DragEventDispatch::Target(
                    target,
                    DragTargetEvent::Leave(leaves_from(state.element_id)),
                ));
            }
        }

        // If there's a dragging preview, keep the drag state alive for animation
        if state.dragging_preview.is_some() {
            state.released_at = Some(now);
            state.release_location = Some(button_event.state.logical_point());
            self.active_drag = Some(state);
            // Trigger the first animation frame
            add_update_message(UpdateMessage::RequestBoxTreeCommit);
        }

        events
    }

    /// Forgets a drag that was asked for and has not begun.
    pub(crate) fn drop_pending(&mut self) {
        if self.pending_drag.take().is_some() {
            self.hover_state.clear();
        }
    }

    /// Handle pointer cancel to abort the drag.
    pub fn on_pointer_cancel(&mut self, info: PointerInfo, now: Instant) -> Vec<DragEventDispatch> {
        // Clear any pending drag
        if self.pending_drag.is_some() {
            self.pending_drag = None;
            self.hover_state.clear();
            return Vec::new();
        }

        let mut state = match self.active_drag.take() {
            Some(s) => s,
            None => return Vec::new(),
        };

        let mut events = Vec::new();
        let track_targets = state.track_targets;

        // Only track drop targets if enabled
        if track_targets {
            // Clear hover state and generate Leave events
            let hover_events = self.hover_state.clear();
            for hover_event in hover_events {
                if let understory_event_state::hover::HoverEvent::Leave(drop_target) = hover_event
                    && drop_target != state.element_id
                {
                    // Send Leave to the dragged element
                    events.push(DragEventDispatch::Source(
                        state.element_id,
                        DragSourceEvent::Leave(DragLeaveEvent {
                            other_element: drop_target,
                            start_state: state.start_state.clone(),
                            current_state: state.current_state.clone(),
                            button: state.button,
                            pointer: info,
                            custom_data: state.custom_data.clone(),
                        }),
                    ));

                    // Send Leave to the drop target
                    events.push(DragEventDispatch::Target(
                        drop_target,
                        DragTargetEvent::Leave(DragLeaveEvent {
                            other_element: state.element_id,
                            start_state: state.start_state.clone(),
                            current_state: state.current_state.clone(),
                            button: state.button,
                            pointer: info,
                            custom_data: state.custom_data.clone(),
                        }),
                    ));
                }
            }
        }

        // Cancel event to the dragged element
        events.push(DragEventDispatch::Source(
            state.element_id,
            DragSourceEvent::Cancel(DragCancelEvent {
                start_state: state.start_state.clone(),
                current_state: state.current_state.clone(),
                button: state.button,
                pointer: info,
                custom_data: state.custom_data.clone(),
            }),
        ));

        // If there's a dragging preview, keep the drag state alive for animation
        if state.dragging_preview.is_some() {
            state.released_at = Some(now);
            state.release_location = Some(state.current_state.logical_point());
            self.active_drag = Some(state);
            // Trigger the first animation frame
            add_update_message(UpdateMessage::RequestBoxTreeCommit);
        }

        events
    }
}

#[cfg(test)]
mod tests {
    use crate::view::ParentView;
    use std::{cell::RefCell, rc::Rc};

    use peniko::kurbo::Point;
    use ui_events::pointer::{PointerEvent, PointerId, PointerInfo, PointerType};

    use crate::{
        HasViewId,
        event::{DragConfig, DragEndEvent, Event, EventCx, EventPropagation, listener},
        headless::{HeadlessHarness, TestRoot},
        views::{Decorators, Empty, Stack},
    };

    #[test]
    fn a_drag_is_set_up_by_name_as_by_new() {
        use crate::animate::easing::{Easing, Step};
        use std::time::Duration;

        let (threshold, duration) = (7.0, Duration::from_millis(40));
        let by_name = DragConfig::default()
            .threshold(threshold)
            .animation_duration(duration)
            .easing(Step::END)
            .custom_data("dragged")
            .track_targets(false);
        let by_new = DragConfig::new(threshold, duration, Step::END);
        assert_ne!(Step::END.eval(0.2), 0.2, "not as the default moves");
        for config in [&by_name, &by_new] {
            assert_eq!(config.threshold, threshold);
            assert_eq!(config.animation_duration, duration);
            assert_eq!(config.easing.eval(0.2), Step::END.eval(0.2));
        }
        let data = by_name.custom_data.expect("the data was given");
        assert_eq!(data.downcast_ref(), Some(&"dragged"));
        assert!(!by_name.track_targets && by_new.track_targets);
    }

    type Log = Rc<RefCell<Vec<&'static str>>>;

    /// Records each drag event the view gets, prefixed with `who`.
    fn logged(view: Empty, who: &'static str, log: &Log) -> Empty {
        macro_rules! record {
            ($view:expr, $listener:expr, $source:literal, $target:literal) => {{
                let log = log.clone();
                let what = if who == "source" { $source } else { $target };
                $view.on_event_cont($listener, move |_, _| log.borrow_mut().push(what))
            }};
        }
        let view = record!(view, listener::DragStart, "source start", "target start");
        let view = record!(view, listener::DragEnd, "source end", "target end");
        let view = record!(view, listener::DragCancel, "source cancel", "target cancel");
        let view = record!(
            view,
            listener::DragSourceEnter,
            "source enter",
            "target source enter"
        );
        let view = record!(
            view,
            listener::DragSourceLeave,
            "source leave",
            "target source leave"
        );
        let view = record!(
            view,
            listener::DragTargetEnter,
            "source target enter",
            "target enter"
        );
        let view = record!(view, listener::DragTargetDrop, "source drop", "target drop");
        record!(
            view,
            listener::DragTargetLeave,
            "source target leave",
            "target leave"
        )
    }

    #[derive(Clone, Copy)]
    enum Preview {
        /// `draggable()`, which draws the dragged view under the pointer.
        Default,
        /// A drag started with `use_default_preview: false`, which leaves the view in place.
        None,
    }

    fn dragged_by(view: Empty, preview: Preview) -> Empty {
        match preview {
            Preview::Default => view.draggable(),
            Preview::None => view
                .on_event_stop(listener::PointerDown, |cx, pbe| {
                    if let Some(pointer_id) = pbe.pointer.pointer_id {
                        cx.request_pointer_capture(pointer_id);
                    }
                })
                .on_event_stop(listener::GainedPointerCapture, |cx, dt| {
                    cx.start_drag(*dt, DragConfig::default(), false);
                }),
        }
    }

    /// The source and the target of `scene`, with the target drawn below the source.
    fn scene_target_below(log: &Log) -> HeadlessHarness {
        let root = TestRoot::new();
        let target = logged(Empty::new(), "target", log)
            .style(|s| s.absolute().inset_left(100.).inset_top(100.).size(50., 50.));
        let source = logged(Empty::new(), "source", log)
            .style(|s| s.absolute().size(20., 20.))
            .draggable();
        let view = Stack::new()
            .children((target, source))
            .style(|s| s.size(200., 200.));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 200.);
        harness.rebuild();
        harness
    }

    /// Drags to (120, 120), then moves around inside the target in steps small enough that the
    /// preview stays under the pointer, ending at (121, 121), and returns the log so far.
    fn drag_around_the_target(harness: &mut HeadlessHarness, log: &Log) -> Vec<&'static str> {
        let mut during = drag_to(harness, log, 120., 120.);
        for (x, y) in [(125., 125.), (130., 128.), (126., 124.), (121., 121.)] {
            harness.pointer_move(x, y);
            harness.rebuild();
        }
        during.extend(std::mem::take(&mut *log.borrow_mut()));
        during
    }

    #[test]
    fn a_target_drawn_above_the_source_keeps_its_enter_and_gets_the_drop() {
        let log = Log::default();
        let mut harness = scene(&log, true);
        let during = drag_around_the_target(&mut harness, &log);
        assert_eq!(
            target_events(&during),
            ["target enter"],
            "the pointer never left the target: {during:?}"
        );

        let release = released(&mut harness, &log, 121., 121.);
        assert_eq!(
            release.first(),
            Some(&"target drop"),
            "the drop goes to the target: {release:?}"
        );
    }

    #[test]
    fn a_target_drawn_below_the_source_gets_the_enter_and_the_drop() {
        let log = Log::default();
        let mut harness = scene_target_below(&log);
        let during = drag_around_the_target(&mut harness, &log);
        assert_eq!(
            target_events(&during),
            ["target enter"],
            "the dragged view drawn over the target does not hide it: {during:?}"
        );

        let release = released(&mut harness, &log, 121., 121.);
        assert_eq!(
            release[..2],
            ["target drop", "source end"],
            "the drop goes to the target, then the source ends: {release:?}"
        );
    }

    /// A 20 by 20 draggable source at the top left and a 50 by 50 target at (100, 100).
    fn scene(log: &Log, track_targets: bool) -> HeadlessHarness {
        let root = TestRoot::new();
        let source = logged(Empty::new(), "source", log)
            .style(|s| s.absolute().size(20., 20.))
            .draggable_with_config(move || DragConfig::default().track_targets(track_targets));
        let target = logged(Empty::new(), "target", log)
            .style(|s| s.absolute().inset_left(100.).inset_top(100.).size(50., 50.));
        let view = Stack::new()
            .children((source, target))
            .style(|s| s.size(200., 200.));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 200.);
        harness.rebuild();
        harness
    }

    /// Presses on the source and drags to (`x`, `y`), then returns the log so far.
    fn drag_to(harness: &mut HeadlessHarness, log: &Log, x: f64, y: f64) -> Vec<&'static str> {
        harness.pointer_down(10., 10.);
        for (px, py) in [(30., 30.), (x - 1., y - 1.), (x, y)] {
            harness.pointer_move(px, py);
            harness.rebuild();
        }
        std::mem::take(&mut *log.borrow_mut())
    }

    fn released(harness: &mut HeadlessHarness, log: &Log, x: f64, y: f64) -> Vec<&'static str> {
        harness.pointer_up(x, y);
        harness.rebuild();
        std::mem::take(&mut *log.borrow_mut())
    }

    #[test]
    fn a_drag_starts_with_the_first_button_and_with_a_finger() {
        use winit::event::{ElementState, MouseButton};
        for (button, starts) in [
            (MouseButton::Left, true),
            (MouseButton::Middle, false),
            (MouseButton::Right, false),
        ] {
            let log = Log::default();
            let mut harness = scene(&log, true);
            harness.mouse_button(10., 10., ElementState::Pressed, button);
            harness.pointer_move(30., 30.);
            harness.rebuild();
            harness.pointer_move(60., 60.);
            let started = log.borrow().contains(&"source start");
            assert_eq!(started, starts, "{button:?}: {:?}", log.borrow());
        }
        let log = Log::default();
        let mut harness = scene(&log, true);
        harness.touch_down(10., 10.);
        harness.touch_move(30., 30.);
        harness.rebuild();
        harness.touch_move(60., 60.);
        assert!(log.borrow().contains(&"source start"), "a finger");
    }

    #[test]
    fn a_release_over_a_target_sends_drop_then_end_then_the_leaves() {
        let log = Log::default();
        let mut harness = scene(&log, true);
        let during = drag_to(&mut harness, &log, 120., 120.);
        assert!(
            during.contains(&"target enter"),
            "the drag entered the target: {during:?}"
        );

        assert_eq!(
            released(&mut harness, &log, 120., 120.),
            [
                "target drop",
                "source end",
                "source leave",
                "target leave",
                "source leave",
                "source leave"
            ]
        );
    }

    #[test]
    fn a_drop_names_the_source_and_the_end_names_the_target() {
        let dropped_from = Rc::new(RefCell::new(None));
        let ended_on = Rc::new(RefCell::new(None));
        let root = TestRoot::new();
        let source = Empty::new()
            .style(|s| s.absolute().size(20., 20.))
            .draggable()
            .on_event_cont(listener::DragEnd, {
                let ended_on = ended_on.clone();
                move |_, e| *ended_on.borrow_mut() = Some(e.other_element)
            });
        let source_id = source.view_id();
        let target = Empty::new()
            .style(|s| s.absolute().inset_left(100.).inset_top(100.).size(50., 50.))
            .on_event_stop(listener::DragTargetDrop, {
                let dropped_from = dropped_from.clone();
                move |_, e| *dropped_from.borrow_mut() = Some(e.other_element)
            });
        let target_id = target.view_id();
        let view = Stack::new()
            .children((source, target))
            .style(|s| s.size(200., 200.));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 200.);
        harness.rebuild();
        let log = Log::default();
        drag_to(&mut harness, &log, 120., 120.);
        released(&mut harness, &log, 120., 120.);

        assert_eq!(
            *dropped_from.borrow(),
            Some(Some(source_id.element_id())),
            "the drop's other element is the source"
        );
        assert_eq!(
            *ended_on.borrow(),
            Some(Some(target_id.element_id())),
            "the end's other element is the target"
        );
    }

    #[test]
    fn a_drop_goes_outwards_from_the_view_under_the_pointer_until_one_takes_it() {
        let log = Log::default();
        let heard = |name: &'static str, then: EventPropagation| {
            let log = log.clone();
            move |_: &mut EventCx, _: &DragEndEvent| {
                log.borrow_mut().push(name);
                then
            }
        };
        let root = TestRoot::new();
        let source = Empty::new()
            .style(|s| s.absolute().size(20., 20.))
            .draggable();
        let inner = Empty::new().style(|s| s.size(50., 50.)).on_event(
            listener::DragTargetDrop,
            heard("inner", EventPropagation::Continue),
        );
        let target = Stack::new()
            .children(inner)
            .on_event(
                listener::DragTargetDrop,
                heard("target", EventPropagation::Stop),
            )
            .style(|s| s.absolute().inset_left(100.).inset_top(100.).size(50., 50.));
        let view = Stack::new()
            .children((source, target))
            .on_event(
                listener::DragTargetDrop,
                heard("around", EventPropagation::Stop),
            )
            .style(|s| s.size(200., 200.));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 200.);
        harness.rebuild();
        drag_to(&mut harness, &log, 120., 120.);
        assert_eq!(
            released(&mut harness, &log, 120., 120.),
            ["inner", "target"]
        );
    }

    #[test]
    fn a_taken_drop_ends_the_drag_there_and_names_who_took_it() {
        use EventPropagation::{Continue, Stop};

        // What the inner and the outer view do with the drop: prevent its default, and stop it.
        // Then which of them the source's end names.
        for (inner_does, outer_does, taker) in [
            ((false, Continue), (false, Continue), None),
            ((false, Stop), (false, Continue), Some("inner")),
            ((true, Continue), (false, Continue), Some("inner")),
            ((true, Continue), (true, Stop), Some("inner")),
            ((false, Continue), (false, Stop), Some("outer")),
            ((false, Continue), (true, Continue), Some("outer")),
        ] {
            let case = format!("the inner {inner_does:?}, the outer {outer_does:?}");
            let does = |(prevents, then): (bool, EventPropagation)| {
                move |cx: &mut EventCx, _: &DragEndEvent| {
                    if prevents {
                        cx.prevent_default();
                    }
                    then
                }
            };
            let ended_on = Rc::new(RefCell::new(None));
            let root = TestRoot::new();
            let source = Empty::new()
                .style(|s| s.absolute().size(20., 20.))
                .draggable()
                .on_event_cont(listener::DragEnd, {
                    let ended_on = ended_on.clone();
                    move |_, e| *ended_on.borrow_mut() = Some(e.other_element)
                });
            let source_id = source.view_id();
            let inner = Empty::new()
                .style(|s| s.size(50., 50.))
                .on_event(listener::DragTargetDrop, does(inner_does));
            let inner_id = inner.view_id();
            let outer = Stack::new()
                .children(inner)
                .on_event(listener::DragTargetDrop, does(outer_does))
                .style(|s| s.absolute().inset_left(100.).inset_top(100.).size(50., 50.));
            let outer_id = outer.view_id();
            let view = Stack::new()
                .children((source, outer))
                .style(|s| s.size(200., 200.));
            let mut harness = HeadlessHarness::new_with_size(root, view, 200., 200.);
            harness.rebuild();
            let log = Log::default();
            drag_to(&mut harness, &log, 120., 120.);
            assert!(source_id.visual_rect().x0 > 100., "under the pointer");
            released(&mut harness, &log, 120., 120.);

            let named = ended_on.borrow().expect("the source hears the end");
            let taken_by = taker.map(|name| match name {
                "inner" => inner_id.element_id(),
                _ => outer_id.element_id(),
            });
            assert_eq!(named, taken_by, "{case}");
            let still_away = source_id.visual_rect().x0 > 50.;
            assert_eq!(still_away, taker.is_none(), "{case}: flies back");
            if taker.is_some() {
                assert_eq!(source_id.visual_rect().origin(), Point::ZERO, "{case}");
            }
        }
    }

    #[test]
    fn a_row_let_go_on_itself_hears_itself_whatever_is_in_it() {
        for with_a_child in [false, true] {
            let heard = Rc::new(RefCell::new(Vec::new()));
            let root = TestRoot::new();
            let rows: Vec<_> = (0..2)
                .map(|_| {
                    let children = (0..with_a_child as usize)
                        .map(|_| Empty::new().style(|s| s.size(50., 20.)))
                        .collect::<Vec<_>>();
                    let row = Stack::new().children(children);
                    let id = row.view_id().element_id();
                    let (dropped, ended) = (heard.clone(), heard.clone());
                    row.on_event_stop(listener::DragTargetDrop, move |_, e| {
                        dropped.borrow_mut().push(("drop", id, e.other_element))
                    })
                    .on_event_stop(listener::DragEnd, move |_, e| {
                        ended.borrow_mut().push(("end", id, e.other_element))
                    })
                    .style(|s| s.size(50., 20.))
                    .draggable()
                })
                .collect();
            let first = rows[0].view_id();
            let view = Stack::vertical().children(rows);
            let mut harness = HeadlessHarness::new_with_size(root, view, 200., 200.);
            harness.rebuild();
            harness.pointer_down(10., 10.);
            for at in [14., 18.] {
                harness.pointer_move(at, at);
                harness.rebuild();
            }
            harness.pointer_up(18., 18.);
            harness.rebuild();

            let row = first.element_id();
            assert_eq!(
                *heard.borrow(),
                [("drop", row, Some(row)), ("end", row, Some(row))],
                "with a child: {with_a_child}"
            );
            assert_eq!(first.visual_rect().origin(), Point::ZERO, "no flight back");
        }
    }

    #[test]
    fn a_flight_back_goes_by_the_windows_clock() {
        for cancelled in [false, true] {
            let log = Log::default();
            let mut harness = scene(&log, true);
            drag_to(&mut harness, &log, 110., 110.);
            if cancelled {
                harness.dispatch_event(Event::Pointer(PointerEvent::Cancel(PointerInfo {
                    pointer_id: Some(PointerId::PRIMARY),
                    persistent_device_id: None,
                    pointer_type: PointerType::Mouse,
                })));
                harness.rebuild();
            } else {
                released(&mut harness, &log, 110., 110.);
            }
            let source = harness.root_id().children()[0].children()[0];
            let x = || source.visual_rect().x0;
            std::thread::sleep(std::time::Duration::from_millis(20));
            harness.rebuild();
            assert_eq!(x(), 100., "the clock stands still, cancelled: {cancelled}");
            harness.advance_clock(std::time::Duration::from_millis(150));
            assert!((x() - 50.).abs() < 6., "half way: {}", x());
            harness.advance_clock(std::time::Duration::from_millis(200));
            assert_eq!(x(), 0., "home, cancelled: {cancelled}");
        }
    }

    #[test]
    fn a_press_while_a_view_flies_back_ends_its_flight_and_can_begin_a_drag() {
        for again_the_same in [true, false] {
            let log = Log::default();
            let root = TestRoot::new();
            let first = logged(Empty::new(), "source", &log)
                .style(|s| s.absolute().size(20., 20.))
                .draggable();
            let second = logged(Empty::new(), "source", &log)
                .style(|s| s.absolute().inset_top(40.).size(20., 20.))
                .draggable();
            let ids = [first.view_id(), second.view_id()];
            let view = Stack::new()
                .children((first, second))
                .style(|s| s.size(200., 200.));
            let mut harness = HeadlessHarness::new_with_size(root, view, 200., 200.);
            harness.rebuild();
            drag_to(&mut harness, &log, 120., 120.);
            released(&mut harness, &log, 120., 120.);
            assert!(ids[0].visual_rect().x0 > 50., "nobody took it: it flies");

            let (y, dragged) = match again_the_same {
                true => (10., ids[0]),
                false => (50., ids[1]),
            };
            let place = dragged.visual_rect();
            harness.pointer_down(10., y);
            harness.rebuild();
            let case = format!("the same again: {again_the_same}");
            assert_eq!(ids[0].visual_rect().origin(), Point::ZERO, "{case}");
            harness.pointer_move(60., y);
            harness.rebuild();
            let heard = std::mem::take(&mut *log.borrow_mut());
            assert_eq!(heard.first(), Some(&"source start"), "{case}");
            assert_eq!(dragged.visual_rect().origin(), Point::new(50., y - 10.));
            if !again_the_same {
                assert_eq!(place.origin(), Point::new(0., 40.));
                assert_eq!(ids[0].visual_rect().origin(), Point::ZERO, "it stays there");
            }
        }
    }

    #[test]
    fn a_view_whose_drop_was_taken_can_be_dragged_again() {
        let log = Log::default();
        let root = TestRoot::new();
        let source = logged(Empty::new(), "source", &log)
            .style(|s| s.absolute().size(20., 20.))
            .draggable();
        let source_id = source.view_id();
        let target = Empty::new()
            .style(|s| s.absolute().inset_left(100.).inset_top(100.).size(50., 50.))
            .on_event_stop(listener::DragTargetDrop, |_, _| ());
        let view = Stack::new()
            .children((source, target))
            .style(|s| s.size(200., 200.));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 200.);
        harness.rebuild();
        for turn in 0..2 {
            let during = drag_to(&mut harness, &log, 120., 120.);
            assert_eq!(during.first(), Some(&"source start"), "turn {turn}");
            assert!(source_id.visual_rect().x0 > 100., "turn {turn}");
            released(&mut harness, &log, 120., 120.);
        }
    }

    #[test]
    fn a_target_sees_drag_state_that_the_source_clears_on_end() {
        let dragging = Rc::new(RefCell::new(None::<&str>));
        let seen_on_drop = Rc::new(RefCell::new(None));
        let root = TestRoot::new();
        let source = Empty::new()
            .style(|s| s.absolute().size(20., 20.))
            .draggable()
            .on_event_cont(listener::DragStart, {
                let dragging = dragging.clone();
                move |_, _| *dragging.borrow_mut() = Some("panel")
            })
            .on_event_cont(listener::DragEnd, {
                let dragging = dragging.clone();
                move |_, _| *dragging.borrow_mut() = None
            });
        let target = Empty::new()
            .style(|s| s.absolute().inset_left(100.).inset_top(100.).size(50., 50.))
            .on_event_cont(listener::DragTargetDrop, {
                let dragging = dragging.clone();
                let seen = seen_on_drop.clone();
                move |_, _| *seen.borrow_mut() = Some(*dragging.borrow())
            });
        let view = Stack::new()
            .children((source, target))
            .style(|s| s.size(200., 200.));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 200.);
        harness.rebuild();
        let log = Log::default();
        drag_to(&mut harness, &log, 120., 120.);
        released(&mut harness, &log, 120., 120.);

        assert_eq!(
            *seen_on_drop.borrow(),
            Some(Some("panel")),
            "the drop saw the drag state"
        );
        assert_eq!(*dragging.borrow(), None, "the source cleared it on end");
    }

    #[test]
    fn a_release_outside_the_window_sends_only_end_as_before() {
        let log = Log::default();
        let mut harness = scene(&log, true);
        drag_to(&mut harness, &log, 120., 120.);
        harness.pointer_move(250., 250.);
        harness.rebuild();
        log.borrow_mut().clear();

        assert_eq!(released(&mut harness, &log, 250., 250.), ["source end"]);
    }

    #[test]
    fn a_release_on_the_dragged_view_itself_is_a_drop_on_it() {
        let log = Log::default();
        let mut harness = scene(&log, true);
        harness.pointer_down(10., 10.);
        harness.pointer_move(14., 14.);
        harness.pointer_move(18., 18.);
        harness.rebuild();
        log.borrow_mut().clear();

        assert_eq!(
            released(&mut harness, &log, 18., 18.),
            ["source drop", "source end", "source leave", "source leave"]
        );
    }

    #[test]
    fn a_drag_that_does_not_track_targets_sends_only_end_as_before() {
        let log = Log::default();
        let mut harness = scene(&log, false);
        let during = drag_to(&mut harness, &log, 120., 120.);
        assert!(
            !during.contains(&"target enter"),
            "no target is tracked: {during:?}"
        );

        assert_eq!(released(&mut harness, &log, 120., 120.), ["source end"]);
    }

    /// The source and the 50 by 50 target at (100, 100), over a 20 by 20 sibling at (100, 100)
    /// that is under the target and not one of its ancestors.
    fn scene_over_a_sibling(log: &Log) -> HeadlessHarness {
        let root = TestRoot::new();
        let source = logged(Empty::new(), "source", log)
            .style(|s| s.absolute().size(20., 20.))
            .draggable();
        let sibling = logged(Empty::new(), "sibling", log)
            .style(|s| s.absolute().inset_left(100.).inset_top(100.).size(20., 20.));
        let target = logged(Empty::new(), "target", log)
            .style(|s| s.absolute().inset_left(100.).inset_top(100.).size(50., 50.));
        let view = Stack::new()
            .children((source, sibling, target))
            .style(|s| s.size(200., 200.));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 200.);
        harness.rebuild();
        harness
    }

    fn target_events(log: &[&'static str]) -> Vec<&'static str> {
        log.iter()
            .copied()
            .filter(|e| e.starts_with("target "))
            .collect()
    }

    #[test]
    fn a_target_stays_entered_while_a_sibling_under_it_enters_and_leaves_the_hit_set() {
        let log = Log::default();
        let mut harness = scene_over_a_sibling(&log);
        let mut during = drag_to(&mut harness, &log, 140., 140.);
        for (x, y) in [(110., 110.), (140., 140.), (112., 112.), (140., 140.)] {
            harness.pointer_move(x, y);
            harness.rebuild();
        }
        during.extend(std::mem::take(&mut *log.borrow_mut()));

        assert_eq!(
            target_events(&during),
            ["target enter"],
            "the pointer never left the target: {during:?}"
        );
    }

    #[test]
    fn a_release_after_the_sibling_moves_drops_on_the_target() {
        let log = Log::default();
        let mut harness = scene_over_a_sibling(&log);
        drag_to(&mut harness, &log, 140., 140.);
        harness.pointer_move(110., 110.);
        harness.rebuild();
        log.borrow_mut().clear();

        let release = released(&mut harness, &log, 110., 110.);
        assert_eq!(
            release.first(),
            Some(&"target drop"),
            "the drop goes to the target: {release:?}"
        );
    }

    type Hover = Rc<RefCell<Vec<(&'static str, &'static str)>>>;

    /// Records pointer Enter and Leave into `pointer`, and drag target Enter and Leave into `drag`.
    fn hovered(view: Stack, who: &'static str, pointer: &Hover, drag: &Hover) -> Stack {
        macro_rules! record {
            ($view:expr, $listener:expr, $into:expr, $what:literal) => {{
                let into = $into.clone();
                $view.on_event_cont($listener, move |_, _| into.borrow_mut().push((who, $what)))
            }};
        }
        let view = record!(view, listener::PointerEnter, pointer, "enter");
        let view = record!(view, listener::PointerLeave, pointer, "leave");
        let view = record!(view, listener::DragTargetEnter, drag, "enter");
        record!(view, listener::DragTargetLeave, drag, "leave")
    }

    /// Per pointer position, the sorted pointer hover events and the sorted drag hover events.
    type PerMove = Vec<((f64, f64), Vec<(&'static str, &'static str)>)>;

    /// Moves over an outer box, its child, and a sibling under both that reaches outside them,
    /// pressing on the source first when `drag` is set.
    fn hover_over_nested_and_overlapping(drag: Option<Preview>) -> (PerMove, PerMove) {
        let pointer = Hover::default();
        let dragged = Hover::default();
        let root = TestRoot::new();
        let source = dragged_by(
            Empty::new().style(|s| s.absolute().size(20., 20.)),
            drag.unwrap_or(Preview::Default),
        );
        let sibling = hovered(
            Stack::new().children(Empty::new()),
            "sibling",
            &pointer,
            &dragged,
        )
        .style(|s| s.absolute().inset_left(60.).inset_top(60.).size(60., 60.));
        let inner = hovered(
            Stack::new().children(Empty::new()),
            "inner",
            &pointer,
            &dragged,
        )
        .style(|s| s.absolute().inset_left(10.).inset_top(10.).size(40., 40.));
        let outer = hovered(Stack::new().children(inner), "outer", &pointer, &dragged)
            .style(|s| s.absolute().inset_left(100.).inset_top(100.).size(80., 80.));
        let view = Stack::new()
            .children((source, sibling, outer))
            .style(|s| s.size(200., 200.));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200., 200.);
        harness.rebuild();

        harness.pointer_move(10., 10.);
        if drag.is_some() {
            harness.pointer_down(10., 10.);
        }
        harness.pointer_move(30., 30.);
        harness.rebuild();
        pointer.borrow_mut().clear();
        dragged.borrow_mut().clear();
        let (mut pointer_moves, mut drag_moves) = (PerMove::new(), PerMove::new());
        for at in [
            (70., 70.),
            (110., 110.),
            (115., 115.),
            (130., 130.),
            (170., 170.),
            (115., 115.),
            (70., 70.),
            (190., 190.),
        ] {
            harness.pointer_move(at.0, at.1);
            harness.rebuild();
            for (log, moves) in [(&pointer, &mut pointer_moves), (&dragged, &mut drag_moves)] {
                let mut events = std::mem::take(&mut *log.borrow_mut());
                events.sort();
                moves.push((at, events));
            }
        }
        (pointer_moves, drag_moves)
    }

    #[test]
    fn drag_enter_and_leave_go_where_pointer_enter_and_leave_go() {
        let (pointer, _) = hover_over_nested_and_overlapping(None);
        let (_, with_preview) = hover_over_nested_and_overlapping(Some(Preview::Default));
        let (_, without_preview) = hover_over_nested_and_overlapping(Some(Preview::None));
        assert!(
            pointer.iter().any(|(_, events)| !events.is_empty()),
            "the moves crossed the boxes"
        );
        assert_eq!(
            without_preview, pointer,
            "drag hover without a preview, left, follows pointer hover for the same moves, right"
        );
        assert_eq!(
            with_preview, pointer,
            "drag hover with the default preview, left, follows pointer hover for the same moves, right"
        );
    }

    #[test]
    fn a_cancelled_drag_over_a_target_sends_the_leaves_then_cancel_as_before() {
        let log = Log::default();
        let mut harness = scene(&log, true);
        drag_to(&mut harness, &log, 120., 120.);

        harness.dispatch_event(Event::Pointer(PointerEvent::Cancel(PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        })));
        harness.rebuild();

        assert_eq!(
            std::mem::take(&mut *log.borrow_mut()),
            [
                "source leave",
                "target leave",
                "source leave",
                "source leave",
                "source cancel"
            ]
        );
    }
}
