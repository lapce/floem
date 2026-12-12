//! Animation and transition types for the style system.
//!
//! This module provides types for animating style property changes over time:
//! - [`Transition`] - Animation parameters (duration, easing)
//! - [`TransitionState`] - Internal state for tracking active transitions
//! - [`DirectTransition`] - Standalone transition controller

use std::rc::Rc;

#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};
#[cfg(target_arch = "wasm32")]
use web_time::{Duration, Instant};

use super::easing::{Bezier, Easing, Linear, Spring};

use super::StylePropValue;

#[derive(Clone, Debug)]
pub(super) struct ActiveTransition<T: StylePropValue> {
    pub(super) start: Instant,
    pub(super) before: T,
    pub(super) current: T,
    pub(super) after: T,
}

#[derive(Clone, Debug)]
pub struct TransitionState<T: StylePropValue> {
    pub(super) transition: Option<Transition>,
    pub(super) active: Option<Box<ActiveTransition<T>>>,
    pub(super) initial: bool,
}

impl<T: StylePropValue> TransitionState<T> {
    pub(super) fn read(&mut self, transition: Option<Transition>) {
        self.transition = transition;
    }

    pub(super) fn transition(&mut self, before: &T, after: &T, start: Instant) {
        if !self.initial {
            return;
        }
        if self.transition.is_some() {
            self.active = Some(Box::new(ActiveTransition {
                start,
                before: before.clone(),
                current: before.clone(),
                after: after.clone(),
            }));
        }
    }

    /// Returns true if changed
    pub(super) fn step(&mut self, now: &Instant, request_transition: &mut bool) -> bool {
        if !self.initial {
            // We have observed the initial value. Any further changes may trigger animations.
            self.initial = true;
        }
        if let Some(active) = &mut self.active {
            if let Some(transition) = &self.transition {
                let time = now.saturating_duration_since(active.start);
                let time_percent = time.as_secs_f64() / transition.duration.as_secs_f64();
                if (time < transition.duration || !transition.easing.finished(time_percent))
                    && let Some(i) = T::interpolate(
                        &active.before,
                        &active.after,
                        transition.easing.eval(time_percent),
                    )
                {
                    active.current = i;
                    *request_transition = true;
                    return true;
                }
            }
            // time has past duration, or the value is not interpolatable
            self.active = None;

            true
        } else {
            false
        }
    }

    pub(super) fn get(&self, value: &T) -> T {
        if let Some(active) = &self.active {
            active.current.clone()
        } else {
            value.clone()
        }
    }
}

impl<T: StylePropValue> Default for TransitionState<T> {
    fn default() -> Self {
        Self {
            transition: None,
            active: None,
            initial: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Transition {
    pub duration: Duration,
    pub easing: Rc<dyn Easing>,
}

impl Transition {
    pub fn new(duration: Duration, easing: impl Easing + 'static) -> Self {
        Self {
            duration,
            easing: Rc::new(easing),
        }
    }

    pub fn linear(duration: Duration) -> Self {
        Self::new(duration, Linear)
    }

    pub fn ease_in_out(duration: Duration) -> Self {
        Self::new(duration, Bezier::ease_in_out())
    }

    pub fn spring(duration: Duration) -> Self {
        Self::new(duration, Spring::default())
    }
}

/// Direct transition controller using TransitionState without the Style system.
///
/// This allows you to animate any value that implements `StylePropValue` by managing
/// the transition state directly. You control when transitions start, how they're
/// configured, and when to step them forward.
///
/// # Example
///
/// ```rust
/// use std::time::{Duration, Instant};
/// use floem_style::{DirectTransition, Transition};
///
/// // Create a transition for animating opacity
/// let mut opacity = DirectTransition::new(1., None);
///
/// // Configure transition timing and easing
/// opacity.set_transition(Some(
///     Transition::ease_in_out(Duration::from_millis(300))
/// ));
///
/// // Start transition to new value
/// let start_time = Instant::now();
/// opacity.transition_to(0.0, &start_time);
///
/// // Animation loop - call this every frame
/// loop {
///     let now = Instant::now();
///
///     // Step the transition forward
///     let changed = opacity.step(&now);
///
///     // Get current interpolated value
///     let current_opacity = opacity.get();
///
///     // Only update rendering if value changed
///     if changed {
///         println!("Current opacity: {:.3}", current_opacity);
///         // render_with_opacity(current_opacity);
///     }
///
///     // Exit when transition completes
///     if !opacity.is_active() {
///         println!("Transition complete!");
///         break;
///     }
///
///     // Wait for next frame (~60fps)
///     std::thread::sleep(Duration::from_millis(16));
///
///     // Safety timeout
///     if now.duration_since(start_time) > Duration::from_secs(2) {
///         break;
///     }
/// }
///
/// // Chain multiple transitions
/// opacity.transition_to(0.5, &Instant::now()); // Start new transition from current position
/// // ... repeat animation loop
///
/// // Or jump immediately without animation
/// opacity.set_immediate(1.0);
/// ```
#[derive(Debug, Clone)]
pub struct DirectTransition<T: StylePropValue> {
    pub current_value: T,
    transition_state: TransitionState<T>,
}

impl<T: StylePropValue> DirectTransition<T> {
    /// Create a new transition starting at the given value
    pub fn new(initial_value: T, transition: Option<Transition>) -> Self {
        let mut t = Self {
            current_value: initial_value,
            transition_state: TransitionState::default(),
        };
        t.transition_state.read(transition);
        t
    }

    /// Configure the transition timing and easing function
    ///
    /// Pass `None` to disable transitions (values will change immediately)
    pub fn set_transition(&mut self, transition: Option<Transition>) {
        // If we're currently transitioning, preserve the current interpolated state
        // as the new baseline instead of reverting to the original target
        if self.transition_state.active.is_some() {
            let current_interpolated = self.get();
            self.current_value = current_interpolated;
            self.transition_state.active = None;
        }

        self.transition_state.read(transition);
    }

    /// Start transitioning to a new target value, timed from `start`
    ///
    /// Pass the same clock's time to [`step`](Self::step). Returns `true` if a transition was
    /// started, `false` if no transition is configured or the target equals the current value
    pub fn transition_to(&mut self, target: T, start: &Instant) -> bool {
        let before = if self.transition_state.active.is_some() {
            // If already transitioning, start from current interpolated position
            self.get()
        } else {
            self.current_value.clone()
        };

        self.current_value = target;

        // Ensure transitions can start by marking as initialized
        if !self.transition_state.initial {
            self.transition_state.initial = true;
        }

        self.transition_state
            .transition(&before, &self.current_value, *start);
        self.transition_state.active.is_some()
    }

    /// Step the transition forward in time
    ///
    /// Call this every frame with the current time. Returns `true` if the
    /// interpolated value changed this frame, `false` otherwise.
    ///
    /// You can use the return value to optimize rendering - only update
    /// when something actually changed.
    pub fn step(&mut self, now: &Instant) -> bool {
        let mut request_transition = false;
        self.transition_state.step(now, &mut request_transition)
    }

    /// Get the current interpolated value
    ///
    /// During a transition, this returns the smoothly interpolated value.
    /// When no transition is active, returns the target value.
    pub fn get(&self) -> T {
        self.transition_state.get(&self.current_value)
    }

    /// Check if a transition is currently active
    pub fn is_active(&self) -> bool {
        self.transition_state.active.is_some()
    }

    /// Get the target value (final destination of current/last transition)
    pub fn target(&self) -> &T {
        &self.current_value
    }

    /// Set value immediately without any transition
    ///
    /// This cancels any active transition and jumps directly to the new value
    pub fn set_immediate(&mut self, value: T) {
        self.current_value = value;
        self.transition_state.active = None;
    }

    /// Get the progress of the current transition as a value from 0.0 to 1.0
    ///
    /// Returns `None` if no transition is active or configured
    pub fn progress(&self, now: &Instant) -> Option<f64> {
        if let Some(active) = &self.transition_state.active {
            if let Some(transition) = &self.transition_state.transition {
                let elapsed = now.saturating_duration_since(active.start);
                let progress = elapsed.as_secs_f64() / transition.duration.as_secs_f64();
                Some(progress.min(1.0))
            } else {
                None
            }
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::mem::size_of;

    use peniko::Brush;

    use super::{DirectTransition, Duration, Instant, Transition, TransitionState};

    fn linear_100ms(from: f64) -> DirectTransition<f64> {
        DirectTransition::new(from, Some(Transition::linear(Duration::from_millis(100))))
    }

    #[test]
    fn a_transition_runs_to_its_target_and_ends() {
        let mut t = linear_100ms(0.0);
        let t0 = Instant::now();
        assert!(t.transition_to(10.0, &t0), "the transition started");
        assert!(t.step(&(t0 + Duration::from_millis(50))));
        assert_eq!(t.get(), 5.0, "halfway value");
        assert!(t.is_active());
        t.step(&(t0 + Duration::from_millis(200)));
        assert_eq!(t.get(), 10.0);
        assert!(!t.is_active(), "the transition ended");
        assert!(
            !t.step(&(t0 + Duration::from_millis(300))),
            "nothing left to step"
        );
    }

    #[test]
    fn an_interrupted_transition_reverses_from_where_it_was() {
        let mut t = linear_100ms(0.0);
        let t0 = Instant::now();
        t.transition_to(10.0, &t0);
        let t1 = t0 + Duration::from_millis(50);
        t.step(&t1);
        assert!(t.transition_to(0.0, &t1), "the reverse transition started");
        t.step(&t1);
        assert_eq!(
            t.get(),
            5.0,
            "the reverse starts where the interrupted one was"
        );
        t.step(&(t1 + Duration::from_millis(200)));
        assert_eq!(t.get(), 0.0);
        assert!(!t.is_active());
    }

    #[test]
    fn a_value_without_a_transition_changes_at_once() {
        let mut t = DirectTransition::new(1.0, None);
        assert!(
            !t.transition_to(2.0, &Instant::now()),
            "no transition started"
        );
        assert_eq!(t.get(), 2.0);
        assert!(!t.is_active());
        assert!(!t.step(&Instant::now()));
    }

    #[test]
    fn transition_state_holds_no_in_flight_value_inline() {
        let config = size_of::<Option<Transition>>();
        let pointer = size_of::<usize>();
        for (name, size) in [
            ("f64", size_of::<TransitionState<f64>>()),
            ("Brush", size_of::<TransitionState<Brush>>()),
        ] {
            assert!(
                size <= config + 2 * pointer,
                "TransitionState<{name}> is {size} bytes, over its transition config ({config}) plus a pointer and a flag"
            );
        }
    }
}
