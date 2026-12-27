// Copyright 2025 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! This crate bridges [`winit`]'s native input events (mouse, touch, keyboard, etc.)
//! into the [`ui-events`] model.
//!
//! The primary entry point is [`WindowEventReducer`].
//!
//! [`ui-events`]: https://docs.rs/ui-events/

// LINEBENDER LINT SET - lib.rs - v3
// See https://linebender.org/wiki/canonical-lints/
// These lints shouldn't apply to examples or tests.
#![cfg_attr(not(test), warn(unused_crate_dependencies))]
// These lints shouldn't apply to examples.
#![warn(clippy::print_stdout, clippy::print_stderr)]
// Targeting e.g. 32-bit means structs containing usize can give false positives for 64-bit.
#![cfg_attr(target_pointer_width = "64", warn(clippy::trivially_copy_pass_by_ref))]
// END LINEBENDER LINT SET
#![cfg_attr(docsrs, feature(doc_cfg))]
#![no_std]

pub mod keyboard;
pub mod pointer;

extern crate alloc;
use alloc::{vec, vec::Vec};
use dpi::PhysicalPosition;

#[cfg(not(target_arch = "wasm32"))]
extern crate std;

#[cfg(not(target_arch = "wasm32"))]
pub use std::time::Instant;

#[cfg(target_arch = "wasm32")]
pub use web_time::Instant;

use ui_events::{
    ScrollDelta,
    keyboard::KeyboardEvent,
    pointer::{
        PointerButton, PointerButtonEvent, PointerButtons, PointerEvent, PointerGesture,
        PointerGestureEvent, PointerId, PointerInfo, PointerOrientation, PointerScrollEvent,
        PointerState, PointerType, PointerUpdate,
    },
};
use winit::{
    event::{
        ButtonSource, ElementState, FingerId, Force, MouseScrollDelta, PointerKind, PointerSource,
        TabletToolButton, TabletToolData, TabletToolKind, WindowEvent,
    },
    keyboard::ModifiersState,
};

/// A system can count its fingers from 0, which is no [`PointerId`], and 1 is the mouse's.
fn finger(finger_id: FingerId) -> PointerInfo {
    PointerInfo {
        pointer_id: PointerId::new((finger_id.into_raw() as u64).saturating_add(2)),
        // TODO: Maybe transmute device.
        persistent_device_id: None,
        pointer_type: PointerType::Touch,
    }
}

/// The pointer of every pen and other tool of a tablet, as winit tells none from another. No finger
/// has a number this high.
fn pen() -> PointerInfo {
    PointerInfo {
        pointer_id: PointerId::new(u64::MAX),
        persistent_device_id: None,
        pointer_type: PointerType::Pen,
    }
}

/// Manages stateful transformations of winit [`WindowEvent`].
///
/// Store a single instance of this per window, then call [`WindowEventReducer::reduce`]
/// on each [`WindowEvent`] for that window.
/// Use the [`WindowEventTranslation`] value to receive [`PointerEvent`]s and [`KeyboardEvent`]s.
///
/// This handles:
///  - [`ModifiersChanged`][`WindowEvent::ModifiersChanged`]
///  - [`KeyboardInput`][`WindowEvent::KeyboardInput`]
///  - [`PointerButton`][`WindowEvent::PointerButton`]
///  - [`MouseWheel`][`WindowEvent::MouseWheel`]
///  - [`PointerMoved`][`WindowEvent::PointerMoved`]
///  - [`PointerEntered`][`WindowEvent::PointerEntered`]
///  - [`PointerLeft`][`WindowEvent::PointerLeft`]
///  - [`PinchGesture`][`WindowEvent::PinchGesture`]
///  - [`RotationGesture`][`WindowEvent::RotationGesture`]
#[derive(Debug, Default)]
pub struct WindowEventReducer {
    /// State of modifiers.
    modifiers: ModifiersState,
    /// State of the primary mouse pointer.
    primary_state: PointerState,
    /// The buttons of a pen that are down, its tip among them.
    pen_buttons: PointerButtons,
    /// The pen's buttons that were pressed again while they were down.
    pen_doubled: PointerButtons,
    /// Click and tap counter.
    counter: TapCounter,
    /// First time an event was received..
    first_instant: Option<Instant>,
}

#[allow(clippy::cast_possible_truncation)]
impl WindowEventReducer {
    /// Process a [`WindowEvent`] received now.
    pub fn reduce(
        &mut self,
        scale_factor: f64,
        we: &WindowEvent,
    ) -> Option<WindowEventTranslation> {
        self.reduce_at(scale_factor, we, Instant::now())
    }

    /// Process a [`WindowEvent`] received at `now`, the time click and tap counts are measured
    /// on. Its callers give times that never go backwards.
    pub fn reduce_at(
        &mut self,
        scale_factor: f64,
        we: &WindowEvent,
        now: Instant,
    ) -> Option<WindowEventTranslation> {
        const PRIMARY_MOUSE: PointerInfo = PointerInfo {
            pointer_id: Some(PointerId::PRIMARY),
            // TODO: Maybe transmute device.
            persistent_device_id: None,
            pointer_type: PointerType::Mouse,
        };

        self.primary_state.scale_factor = scale_factor;

        let time = now
            .duration_since(*self.first_instant.get_or_insert(now))
            .as_nanos() as u64;

        self.primary_state.time = time;

        match we {
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                self.primary_state.modifiers = keyboard::from_winit_modifier_state(self.modifiers);
                None
            }
            WindowEvent::KeyboardInput { event, .. } => Some(WindowEventTranslation::Keyboard(
                keyboard::from_winit_keyboard_event(event.clone(), self.modifiers),
            )),
            WindowEvent::PointerEntered { position, kind, .. } => {
                // A wheel or a button can come before the pointer moves.
                if let PointerKind::Mouse = kind {
                    self.primary_state.position = PhysicalPosition::new(position.x, position.y);
                }
                let pointer = match kind {
                    PointerKind::TabletTool(_) => {
                        // On Windows a window that a press drags takes the release.
                        self.pen_buttons.clear();
                        self.pen_doubled.clear();
                        pen()
                    }
                    _ => PRIMARY_MOUSE,
                };
                Some(WindowEventTranslation::Pointer(PointerEvent::Enter(
                    pointer,
                )))
            }
            WindowEvent::PointerLeft { kind, .. } => {
                let event = match kind {
                    // Winit has no event for a touch that the system ends. The finger leaves
                    // with no release before it.
                    PointerKind::Touch(finger_id) if self.counter.is_held(&finger(*finger_id)) => {
                        PointerEvent::Cancel(finger(*finger_id))
                    }
                    PointerKind::TabletTool(_) => {
                        self.pen_buttons.clear();
                        self.pen_doubled.clear();
                        if self.counter.is_held(&pen()) {
                            PointerEvent::Cancel(pen())
                        } else {
                            PointerEvent::Leave(pen())
                        }
                    }
                    _ => PointerEvent::Leave(PRIMARY_MOUSE),
                };
                Some(WindowEventTranslation::Pointer(
                    self.counter.attach_count(scale_factor, event),
                ))
            }
            WindowEvent::PointerMoved {
                position,
                source: PointerSource::Mouse,
                ..
            } => {
                self.primary_state.position = PhysicalPosition::new(position.x, position.y);

                let info = PRIMARY_MOUSE;

                Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                    scale_factor,
                    PointerEvent::Move(PointerUpdate {
                        pointer: info,
                        current: self.primary_state.clone(),
                        coalesced: vec![],
                        predicted: vec![],
                    }),
                )))
            }

            WindowEvent::PointerMoved {
                position,
                source: PointerSource::Touch { finger_id, force },
                ..
            } => {
                self.primary_state.position = PhysicalPosition::new(position.x, position.y);

                self.primary_state.pressure = {
                    match force {
                        Some(Force::Calibrated { force, .. }) => (force * 0.5) as f32,
                        Some(Force::Normalized(q)) => *q as f32,
                        _ => 0.5,
                    }
                };

                let info = finger(*finger_id);

                Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                    scale_factor,
                    PointerEvent::Move(PointerUpdate {
                        pointer: info,
                        current: self.primary_state.clone(),
                        coalesced: vec![],
                        predicted: vec![],
                    }),
                )))
            }

            WindowEvent::PointerMoved {
                position,
                source: PointerSource::TabletTool { data, .. },
                ..
            } => Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                scale_factor,
                PointerEvent::Move(PointerUpdate {
                    pointer: pen(),
                    current: self.pen_state(*position, data),
                    coalesced: vec![],
                    predicted: vec![],
                }),
            ))),

            WindowEvent::PointerButton {
                state,
                button: source @ ButtonSource::TabletTool { kind, button, data },
                position,
                ..
            } => {
                let button = match (kind, button) {
                    (TabletToolKind::Eraser, TabletToolButton::Contact)
                    | (_, &ERASER | &ERASER_ON_THE_WEB) => PointerButton::PenEraser,
                    _ => pointer::try_from_winit_button(source.clone().mouse_button()?)?,
                };
                let is_press = *state == ElementState::Pressed;
                // On Wayland winit gives the first button of the barrel the tip's name. The
                // button is down until the last of the two is let go.
                if is_press && self.pen_buttons.contains(button) {
                    self.pen_doubled.insert(button);
                    return None;
                }
                if !is_press && self.pen_doubled.contains(button) {
                    self.pen_doubled.remove(button);
                    return None;
                }
                let button = if is_press {
                    self.pen_buttons.insert(button);
                    button
                } else {
                    // On Windows winit takes the button of a release from what changed in the
                    // pen's flags since the press. With the barrel's button held over the whole
                    // of it, or pressed in between, that is not the one it told as pressed.
                    let button = [
                        button,
                        PointerButton::Primary,
                        PointerButton::Secondary,
                        PointerButton::PenEraser,
                    ]
                    .into_iter()
                    .find(|button| self.pen_buttons.contains(*button))
                    .unwrap_or(button);
                    self.pen_buttons.remove(button);
                    button
                };
                let event = PointerButtonEvent {
                    pointer: pen(),
                    button: Some(button),
                    state: self.pen_state(*position, data),
                };
                Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                    scale_factor,
                    if is_press {
                        PointerEvent::Down(event)
                    } else {
                        PointerEvent::Up(event)
                    },
                )))
            }

            WindowEvent::PointerButton {
                state,
                button: ButtonSource::Touch { finger_id, force },
                position,
                ..
            } => {
                let info = finger(*finger_id);

                let pointer_state = PointerState {
                    time,
                    position: PhysicalPosition::new(position.x, position.y),
                    modifiers: self.primary_state.modifiers,
                    pressure: {
                        match force {
                            Some(Force::Calibrated { force, .. }) => (force * 0.5) as f32,
                            Some(Force::Normalized(q)) => *q as f32,
                            _ => 0.5,
                        }
                    },
                    scale_factor,
                    ..Default::default()
                };

                Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                    scale_factor,
                    match state {
                        ElementState::Pressed => PointerEvent::Down(PointerButtonEvent {
                            pointer: info,
                            button: None,
                            state: pointer_state,
                        }),
                        ElementState::Released => PointerEvent::Up(PointerButtonEvent {
                            pointer: info,
                            button: None,
                            state: pointer_state,
                        }),
                    },
                )))
            }
            WindowEvent::PointerButton {
                state: ElementState::Pressed,
                button: ButtonSource::Mouse(button),
                ..
            } => {
                let button = pointer::try_from_winit_button(*button);
                if let Some(button) = button {
                    self.primary_state.buttons.insert(button);
                }

                Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                    scale_factor,
                    PointerEvent::Down(PointerButtonEvent {
                        pointer: PRIMARY_MOUSE,
                        button,
                        state: self.primary_state.clone(),
                    }),
                )))
            }
            WindowEvent::PointerButton {
                state: ElementState::Released,
                button: ButtonSource::Mouse(button),
                ..
            } => {
                let button = pointer::try_from_winit_button(*button);
                if let Some(button) = button {
                    self.primary_state.buttons.remove(button);
                }

                Some(WindowEventTranslation::Pointer(self.counter.attach_count(
                    scale_factor,
                    PointerEvent::Up(PointerButtonEvent {
                        pointer: PRIMARY_MOUSE,
                        button,
                        state: self.primary_state.clone(),
                    }),
                )))
            }
            WindowEvent::MouseWheel { delta, .. } => Some(WindowEventTranslation::Pointer(
                PointerEvent::Scroll(PointerScrollEvent {
                    pointer: PRIMARY_MOUSE,
                    delta: match *delta {
                        MouseScrollDelta::LineDelta(x, y) => ScrollDelta::LineDelta(x, y),
                        MouseScrollDelta::PixelDelta(p) => {
                            ScrollDelta::PixelDelta(PhysicalPosition::new(p.x, p.y))
                        }
                        _ => return None,
                    },
                    state: self.primary_state.clone(),
                }),
            )),
            // Winit documentation says delta can be NaN; that is totally useless, so discard.
            WindowEvent::PinchGesture { delta, .. } if delta.is_finite() => Some(
                WindowEventTranslation::Pointer(PointerEvent::Gesture(PointerGestureEvent {
                    pointer: PRIMARY_MOUSE,
                    gesture: PointerGesture::Pinch(*delta as f32),
                    state: self.primary_state.clone(),
                })),
            ),
            // Winit documentation says delta can be NaN; that is totally useless, so discard.
            WindowEvent::RotationGesture { delta, .. } if delta.is_finite() => {
                Some(WindowEventTranslation::Pointer(PointerEvent::Gesture(
                    PointerGestureEvent {
                        pointer: PRIMARY_MOUSE,
                        // Winit gives this in counterclockwise degrees.
                        gesture: PointerGesture::Rotate((-*delta).to_radians()),
                        state: self.primary_state.clone(),
                    },
                )))
            }

            _ => None,
        }
    }

    fn pen_state(&self, position: PhysicalPosition<f64>, data: &TabletToolData) -> PointerState {
        let angle = data.clone().angle();
        PointerState {
            time: self.primary_state.time,
            position,
            buttons: self.pen_buttons,
            modifiers: self.primary_state.modifiers,
            orientation: angle.map_or_else(Default::default, |angle| PointerOrientation {
                altitude: angle.altitude as f32,
                azimuth: angle.azimuth as f32,
            }),
            pressure: match data.force {
                Some(force) => force.normalized(angle) as f32,
                None if self.pen_buttons.is_empty() => 0.0,
                None => 0.5,
            },
            tangential_pressure: data.tangential_force.unwrap_or_default(),
            scale_factor: self.primary_state.scale_factor,
            ..Default::default()
        }
    }
}

/// Result of [`WindowEventReducer::reduce`].
#[derive(Debug)]
pub enum WindowEventTranslation {
    /// Resulting [`KeyboardEvent`].
    Keyboard(KeyboardEvent),
    /// Resulting [`PointerEvent`].
    Pointer(PointerEvent),
}

/// What winit calls a pen's eraser on Windows. It would be a mouse's button to go forward.
const ERASER: TabletToolButton = TabletToolButton::Other(4);

/// The web's number for a pen's eraser.
const ERASER_ON_THE_WEB: TabletToolButton = TabletToolButton::Other(5);

/// The longest time between the release of a click and the press of the next that counts up, in
/// nanoseconds.
const CLICK_INTERVAL: u64 = 500_000_000;

/// A press, from when it goes down until no other can count up from it.
#[derive(Clone, Debug)]
struct Tap {
    pointer_id: Option<PointerId>,
    pointer_type: PointerType,
    button: Option<PointerButton>,
    held: bool,
    /// Nanosecond timestamp of the release, or of the press while it is held.
    time: u64,
    count: u8,
    position: PhysicalPosition<f64>,
}

impl Tap {
    fn is_of(&self, pointer: &PointerInfo) -> bool {
        self.pointer_id == pointer.pointer_id && self.pointer_type == pointer.pointer_type
    }

    fn is_near(&self, event: &PointerButtonEvent, scale_factor: f64) -> bool {
        let slop = match event.pointer.pointer_type {
            // This is on the low side of double tap slop, validated
            // experimentally to work on a few touchscreen laptops.
            PointerType::Touch => 12.0,
            PointerType::Pen => 6.0,
            // This is slightly more forgiving than the default on Windows for mice.
            // In order to make the slop calculation more similar between devices,
            // this uses a slightly different method than Windows, which tests if the
            // tap is in a box, rather than in a circle, centered on the anchor point.
            _ => 2.0,
        } * core::f64::consts::SQRT_2
            * scale_factor;
        let dx = self.position.x - event.state.position.x;
        let dy = self.position.y - event.state.position.y;
        (dx * dx + dy * dy).sqrt() < slop
    }

    fn is_recent(&self, now: u64) -> bool {
        self.time + CLICK_INTERVAL > now
    }
}

/// Counts the presses that follow each other at one place.
#[derive(Debug, Default)]
struct TapCounter {
    /// The oldest press first. A mouse or a pen has its last press here and those it still holds,
    /// one for each button.
    taps: Vec<Tap>,
}

impl TapCounter {
    fn is_held(&self, pointer: &PointerInfo) -> bool {
        self.taps.iter().any(|tap| tap.held && tap.is_of(pointer))
    }

    /// Enhance a [`PointerEvent`] with a `count`.
    fn attach_count(&mut self, scale_factor: f64, mut e: PointerEvent) -> PointerEvent {
        match &mut e {
            PointerEvent::Down(event) => event.state.count = self.press(event, scale_factor),
            PointerEvent::Up(event) => {
                if let Some(count) = self.release(event) {
                    event.state.count = count;
                }
            }
            PointerEvent::Move(update) => {
                let mut held = self.taps.iter().rev().filter(|tap| tap.held);
                if let Some(tap) = held.find(|tap| tap.is_of(&update.pointer)) {
                    update.current.count = tap.count;
                    for state in update.coalesced.iter_mut().chain(&mut update.predicted) {
                        state.count = tap.count;
                    }
                }
            }
            PointerEvent::Cancel(pointer) => self.taps.retain(|tap| !tap.is_of(pointer)),
            PointerEvent::Enter(..)
            | PointerEvent::Leave(..)
            | PointerEvent::Scroll(..)
            | PointerEvent::Gesture(..) => {}
        }
        e
    }

    /// Notes a press, and returns its count.
    fn press(&mut self, event: &PointerButtonEvent, scale_factor: f64) -> u8 {
        let PointerButtonEvent {
            button,
            pointer,
            state,
        } = event;
        self.taps
            .retain(|tap| tap.held || tap.is_recent(state.time));

        let carries_on = |tap: &Tap| tap.is_near(event, scale_factor) && tap.is_recent(state.time);
        let is_touch = pointer.pointer_type == PointerType::Touch;
        // Each tap is a new pointer, so it carries on from that of any other.
        let before = if is_touch {
            self.taps.iter().rposition(|tap| {
                tap.pointer_type == PointerType::Touch && !tap.held && carries_on(tap)
            })
        } else {
            let last = self.taps.iter().rposition(|tap| tap.is_of(pointer));
            last.filter(|last| self.taps[*last].button == *button && carries_on(&self.taps[*last]))
        };
        let count = before.map_or(1, |at| self.taps.remove(at).count.saturating_add(1));

        self.taps.retain(|tap| {
            let is_over = if is_touch {
                tap.held
            } else {
                !tap.held || tap.button == *button
            };
            !(tap.is_of(pointer) && is_over)
        });
        self.taps.push(Tap {
            pointer_id: pointer.pointer_id,
            pointer_type: pointer.pointer_type,
            button: *button,
            held: true,
            time: state.time,
            count,
            position: state.position,
        });
        count
    }

    /// Lets the press go that `event` releases, and returns its count.
    fn release(&mut self, event: &PointerButtonEvent) -> Option<u8> {
        let pointer = &event.pointer;
        let last = self.taps.iter().rposition(|tap| tap.is_of(pointer))?;
        let released = |tap: &Tap| tap.held && tap.button == event.button && tap.is_of(pointer);
        let at = self.taps.iter().rposition(released)?;
        let tap = &mut self.taps[at];
        tap.held = false;
        tap.time = event.state.time;
        let count = tap.count;
        if at != last {
            self.taps.remove(at);
        }
        Some(count)
    }
}

#[cfg(test)]
mod tests {
    use alloc::{vec, vec::Vec};
    use core::time::Duration;

    use ui_events::pointer::{
        PointerButton, PointerButtonEvent, PointerButtons, PointerEvent, PointerId, PointerInfo,
        PointerState, PointerType,
    };
    use winit::event::{
        ButtonSource,
        ElementState::{self, Pressed, Released},
        FingerId, Force,
        MouseButton::{self, Left, Middle, Right},
        MouseScrollDelta, PointerKind, PointerSource, ScrollSource, TabletToolAngle,
        TabletToolButton::{self, Barrel, Contact, Other},
        TabletToolData, TabletToolKind, TouchPhase, WindowEvent,
    };
    use winit::keyboard::ModifiersState;

    use super::{Instant, TapCounter, WindowEventReducer, WindowEventTranslation};

    fn button(state: ElementState) -> WindowEvent {
        WindowEvent::PointerButton {
            device_id: None,
            state,
            position: (10.0, 10.0).into(),
            primary: true,
            button: ButtonSource::Mouse(MouseButton::Left),
            is_macos_activation_click: false,
        }
    }

    fn press() -> WindowEvent {
        button(ElementState::Pressed)
    }

    fn release() -> WindowEvent {
        button(ElementState::Released)
    }

    fn move_to(x: f64) -> WindowEvent {
        WindowEvent::PointerMoved {
            device_id: None,
            primary: true,
            position: (x, 10.0).into(),
            source: PointerSource::Mouse,
        }
    }

    fn count(translation: Option<WindowEventTranslation>) -> u8 {
        match translation {
            Some(WindowEventTranslation::Pointer(PointerEvent::Down(down))) => down.state.count,
            other => panic!("not a pointer down: {other:?}"),
        }
    }

    fn up_count(translation: Option<WindowEventTranslation>) -> u8 {
        match translation {
            Some(WindowEventTranslation::Pointer(PointerEvent::Up(up))) => up.state.count,
            other => panic!("not a pointer up: {other:?}"),
        }
    }

    fn move_count(translation: Option<WindowEventTranslation>) -> u8 {
        match translation {
            Some(WindowEventTranslation::Pointer(PointerEvent::Move(update))) => {
                update.current.count
            }
            other => panic!("not a pointer move: {other:?}"),
        }
    }

    /// Presses and releases 300 times at one place and one time, checking each count.
    fn a_run_of_300_presses(reducer: &mut WindowEventReducer, at: Instant) {
        reducer.reduce_at(1.0, &move_to(10.0), at);
        for press_number in 1..=300_u32 {
            let expected = u8::try_from(press_number).unwrap_or(u8::MAX);
            let down = count(reducer.reduce_at(1.0, &press(), at));
            if press_number == 300 {
                assert_eq!(
                    move_count(reducer.reduce_at(1.0, &move_to(10.0), at)),
                    u8::MAX,
                    "a move while press 300 is held"
                );
            }
            let up = up_count(reducer.reduce_at(1.0, &release(), at));
            assert_eq!(
                (down, up),
                (expected, expected),
                "press {press_number}: (down, up) counts"
            );
        }
    }

    #[test]
    fn a_run_of_presses_stops_counting_at_255() {
        a_run_of_300_presses(&mut WindowEventReducer::default(), Instant::now());
    }

    #[test]
    fn a_press_after_the_window_ends_a_stopped_run() {
        let start = Instant::now();
        let mut reducer = WindowEventReducer::default();
        a_run_of_300_presses(&mut reducer, start);
        let later = start + Duration::from_millis(600);
        assert_eq!(count(reducer.reduce_at(1.0, &press(), later)), 1);
    }

    #[test]
    fn a_press_outside_the_slop_ends_a_stopped_run() {
        let start = Instant::now();
        let mut reducer = WindowEventReducer::default();
        a_run_of_300_presses(&mut reducer, start);
        reducer.reduce_at(1.0, &move_to(20.0), start);
        assert_eq!(count(reducer.reduce_at(1.0, &press(), start)), 1);
    }

    #[test]
    fn a_press_outside_the_slop_counts_one() {
        let at = Instant::now();
        let mut reducer = WindowEventReducer::default();
        assert_eq!(count(reducer.reduce_at(1.0, &press(), at)), 1);
        assert_eq!(count(reducer.reduce_at(1.0, &press(), at)), 2);
        reducer.reduce_at(1.0, &move_to(20.0), at);
        assert_eq!(count(reducer.reduce_at(1.0, &press(), at)), 1);
    }

    #[test]
    fn a_second_press_at_once_counts_as_a_double_click() {
        let mut reducer = WindowEventReducer::default();
        assert_eq!(count(reducer.reduce(1.0, &press())), 1);
        assert_eq!(count(reducer.reduce(1.0, &press())), 2);
    }

    #[test]
    fn presses_are_counted_on_the_time_reduce_at_is_given() {
        let start = Instant::now();
        let mut reducer = WindowEventReducer::default();
        assert_eq!(count(reducer.reduce_at(1.0, &press(), start)), 1);
        let later = start + Duration::from_millis(600);
        assert_eq!(count(reducer.reduce_at(1.0, &press(), later)), 1);
        assert_eq!(count(reducer.reduce_at(1.0, &press(), later)), 2);
    }

    /// What a person does with a window, each at a time in milliseconds, and the counts it gets.
    struct Hand {
        reducer: WindowEventReducer,
        start: Instant,
        scale: f64,
    }

    impl Hand {
        fn new() -> Self {
            Self {
                reducer: WindowEventReducer::default(),
                start: Instant::now(),
                scale: 1.0,
            }
        }

        fn does(&mut self, at: u64, event: &WindowEvent) -> u8 {
            let at = self.start + Duration::from_millis(at);
            match self.reducer.reduce_at(self.scale, event, at) {
                Some(WindowEventTranslation::Pointer(event)) => match event {
                    PointerEvent::Down(event) | PointerEvent::Up(event) => event.state.count,
                    PointerEvent::Move(update) => update.current.count,
                    _ => 0,
                },
                other => panic!("not of a pointer: {other:?}"),
            }
        }

        fn mouse(&mut self, at: u64, state: ElementState, button: MouseButton) -> u8 {
            let event = WindowEvent::PointerButton {
                device_id: None,
                state,
                position: (0.0, 0.0).into(),
                primary: true,
                button: ButtonSource::Mouse(button),
                is_macos_activation_click: false,
            };
            self.does(at, &event)
        }

        fn finger(&mut self, at: u64, state: ElementState, finger: usize, x: f64) -> u8 {
            let event = WindowEvent::PointerButton {
                device_id: None,
                state,
                position: (x, 10.0).into(),
                primary: true,
                button: ButtonSource::Touch {
                    finger_id: FingerId::from_raw(finger),
                    force: None,
                },
                is_macos_activation_click: false,
            };
            self.does(at, &event)
        }

        fn finger_moves(&mut self, at: u64, finger: usize, x: f64) -> u8 {
            let event = WindowEvent::PointerMoved {
                device_id: None,
                position: (x, 10.0).into(),
                primary: true,
                source: PointerSource::Touch {
                    finger_id: FingerId::from_raw(finger),
                    force: None,
                },
            };
            self.does(at, &event)
        }

        /// A click at `x`: the counts of the press, a move while it is held, the release and a
        /// move after it.
        fn clicks(&mut self, at: u64, x: f64, button: MouseButton) -> [u8; 4] {
            self.does(at, &move_to(x));
            [
                self.mouse(at, Pressed, button),
                self.does(at, &move_to(x)),
                self.mouse(at, Released, button),
                self.does(at, &move_to(x)),
            ]
        }
    }

    /// The counts of a click that is the `n`th.
    fn nth(n: u8) -> [u8; 4] {
        [n, n, n, 0]
    }

    #[test]
    fn a_double_click_after_a_click_elsewhere_counts_two() {
        for after in [0, 100, 499, 501] {
            let mut hand = Hand::new();
            assert_eq!(hand.clicks(0, 10.0, Left), nth(1));
            assert_eq!(hand.clicks(after, 50.0, Left), nth(1), "after {after} ms");
            assert_eq!(hand.clicks(after, 50.0, Left), nth(2), "after {after} ms");
        }
    }

    #[test]
    fn clicks_after_two_quick_ones_at_two_places_count_as_they_should() {
        let mut hand = Hand::new();
        let run = [
            (0, 10.0, 1),
            (100, 50.0, 1),
            (5_100, 90.0, 1),
            (5_200, 90.0, 2),
            (10_200, 130.0, 1),
            (10_300, 130.0, 2),
            (15_300, 130.0, 1),
            (15_400, 10.0, 1),
        ];
        for (at, x, count) in run {
            assert_eq!(hand.clicks(at, x, Left), nth(count), "{x} at {at} ms");
        }
    }

    #[test]
    fn a_click_back_at_the_first_of_two_places_starts_again() {
        let mut hand = Hand::new();
        for (at, x) in [(0, 10.0), (50, 50.0), (100, 10.0), (150, 50.0)] {
            assert_eq!(hand.clicks(at, x, Left), nth(1), "{x} at {at} ms");
        }
    }

    #[test]
    fn clicks_count_up_at_one_place_and_in_time() {
        let mut hand = Hand::new();
        for n in 1..=5 {
            let at = u64::from(n) * 499;
            assert_eq!(hand.clicks(at, 10.0, Left), nth(n));
        }
        let last = 5 * 499;
        assert_eq!(hand.clicks(last + 500, 10.0, Left), nth(1), "too late");

        // The limit is 2 by 2 pixels: 2.83.
        for (x, count) in [(12.8, 2), (12.9, 1), (7.2, 2), (7.1, 1)] {
            let mut hand = Hand::new();
            hand.clicks(0, 10.0, Left);
            assert_eq!(hand.clicks(10, x, Left), nth(count), "{x}");
        }

        for (x, y, count) in [(12.0, 11.9, 2), (12.5, 11.5, 1), (10.0, 12.9, 1)] {
            let mut hand = Hand::new();
            hand.clicks(0, 10.0, Left);
            let mut to = move_to(x);
            if let WindowEvent::PointerMoved { position, .. } = &mut to {
                position.y = y;
            }
            hand.does(10, &to);
            assert_eq!(hand.mouse(10, Pressed, Left), count, "{x}, {y}");
        }
    }

    #[test]
    fn the_room_for_a_double_click_grows_with_the_scale() {
        // At scale 2 the limit is 5.66 pixels of the screen.
        for (x, count) in [(15.6, 2), (15.7, 1)] {
            let mut hand = Hand::new();
            hand.scale = 2.0;
            hand.clicks(0, 10.0, Left);
            assert_eq!(hand.clicks(10, x, Left), nth(count), "{x}");
        }
    }

    #[test]
    fn the_time_between_two_clicks_is_from_the_release_of_the_first() {
        let mut hand = Hand::new();
        assert_eq!(hand.mouse(0, Pressed, Left), 1);
        assert_eq!(hand.mouse(2_000, Released, Left), 1);
        assert_eq!(hand.mouse(2_499, Pressed, Left), 2);
        assert_eq!(hand.mouse(2_499, Released, Left), 2);
    }

    #[test]
    fn a_drag_between_two_clicks_starts_the_count_again() {
        let mut hand = Hand::new();
        assert_eq!(hand.clicks(0, 10.0, Left), nth(1));
        assert_eq!(hand.does(50, &move_to(50.0)), 0);
        assert_eq!(hand.mouse(50, Pressed, Left), 1);
        assert_eq!(hand.does(60, &move_to(10.0)), 1);
        assert_eq!(hand.mouse(70, Released, Left), 1);
        assert_eq!(hand.clicks(80, 10.0, Left), nth(1), "where the drag ended");
    }

    #[test]
    fn clicks_of_two_buttons_do_not_count_up() {
        let mut hand = Hand::new();
        for (at, button) in [(0, Right), (50, Left), (100, Right), (150, Middle)] {
            assert_eq!(hand.clicks(at, 10.0, button), nth(1), "{button:?} at {at}");
        }
        for button in [Left, Right, Middle] {
            assert_eq!(hand.clicks(1_000, 10.0, button), nth(1));
            assert_eq!(hand.clicks(1_010, 10.0, button), nth(2));
        }
    }

    #[test]
    fn two_buttons_held_at_once_release_with_their_own_counts() {
        let mut hand = Hand::new();
        hand.does(0, &move_to(10.0));
        hand.mouse(0, Pressed, Left);
        hand.mouse(10, Released, Left);
        assert_eq!(hand.mouse(20, Pressed, Left), 2);
        assert_eq!(hand.mouse(30, Pressed, Right), 1);
        assert_eq!(hand.does(35, &move_to(10.0)), 1, "the last press");
        assert_eq!(hand.mouse(40, Released, Left), 2);
        assert_eq!(hand.does(45, &move_to(10.0)), 1);
        assert_eq!(hand.mouse(50, Released, Right), 1);
        assert_eq!(hand.clicks(60, 10.0, Left), nth(1), "right came between");

        let mut hand = Hand::new();
        assert_eq!(hand.mouse(0, Pressed, Left), 1);
        assert_eq!(hand.mouse(10, Pressed, Right), 1);
        assert_eq!(hand.mouse(20, Released, Right), 1);
        assert_eq!(hand.mouse(30, Pressed, Right), 2);
        assert_eq!(hand.mouse(40, Released, Left), 1);
        assert_eq!(hand.mouse(50, Released, Right), 2);
    }

    #[test]
    fn a_button_held_for_long_releases_with_its_count_after_another_is_pressed() {
        let mut hand = Hand::new();
        hand.clicks(0, 10.0, Left);
        assert_eq!(hand.mouse(10, Pressed, Left), 2);
        assert_eq!(hand.mouse(2_000, Pressed, Right), 1);
        assert_eq!(hand.mouse(2_010, Released, Left), 2);
        assert_eq!(hand.mouse(2_020, Released, Right), 1);
    }

    #[test]
    fn a_press_whose_release_never_came_is_dropped_at_the_next() {
        let mut hand = Hand::new();
        hand.does(0, &move_to(10.0));
        assert_eq!(hand.mouse(0, Pressed, Left), 1);
        assert_eq!(hand.clicks(1_000, 10.0, Left), nth(1), "the mouse");

        let mut hand = Hand::new();
        assert_eq!(hand.finger(0, Pressed, 1, 10.0), 1);
        assert_eq!(hand.finger(100, Pressed, 1, 10.0), 1);
        assert_eq!(hand.finger(110, Released, 1, 10.0), 1);
        assert_eq!(hand.finger_moves(120, 1, 10.0), 0, "a finger");
    }

    #[test]
    fn a_press_keeps_its_count_out_of_the_window_and_back() {
        let leaves = WindowEvent::PointerLeft {
            device_id: None,
            primary: true,
            position: None,
            kind: PointerKind::Mouse,
        };
        let mut hand = Hand::new();
        hand.clicks(0, 10.0, Left);
        hand.does(10, &move_to(10.0));
        assert_eq!(hand.mouse(10, Pressed, Left), 2);
        hand.does(20, &leaves);
        assert_eq!(hand.does(30, &move_to(10.0)), 2);
        assert_eq!(hand.mouse(40, Released, Left), 2);
        hand.does(50, &leaves);
        assert_eq!(hand.clicks(60, 10.0, Left), nth(3));
    }

    #[test]
    fn taps_count_up_from_the_one_near_them_by_any_finger() {
        let mut hand = Hand::new();
        // Each tap is a finger of its own.
        for (finger, count) in [(1, 1), (2, 2), (3, 3)] {
            let at = finger as u64 * 100;
            assert_eq!(hand.finger(at, Pressed, finger, 10.0), count);
            assert_eq!(hand.finger_moves(at, finger, 10.0), count);
            assert_eq!(hand.finger(at, Released, finger, 10.0), count);
        }
        assert_eq!(hand.finger(800, Pressed, 4, 10.0), 1, "too late");
    }

    #[test]
    fn a_second_tap_has_more_room_than_a_click() {
        // The limit is 12 by 12 pixels: 16.97.
        for (x, count) in [(26.9, 2), (27.0, 1)] {
            let mut hand = Hand::new();
            hand.finger(0, Pressed, 1, 10.0);
            hand.finger(10, Released, 1, 10.0);
            assert_eq!(hand.finger(20, Pressed, 2, x), count, "{x}");
        }
    }

    fn finger_leaves(finger: usize) -> WindowEvent {
        WindowEvent::PointerLeft {
            device_id: None,
            primary: true,
            position: Some((10.0, 10.0).into()),
            kind: PointerKind::Touch(FingerId::from_raw(finger)),
        }
    }

    /// The fingers that a cancel is of, and `None` for each leave.
    fn left(hand: &mut Hand, at: u64, finger: usize) -> Option<PointerInfo> {
        let at = hand.start + Duration::from_millis(at);
        match hand.reducer.reduce_at(1.0, &finger_leaves(finger), at) {
            Some(WindowEventTranslation::Pointer(PointerEvent::Cancel(pointer))) => Some(pointer),
            Some(WindowEventTranslation::Pointer(PointerEvent::Leave(_))) => None,
            other => panic!("neither a cancel nor a leave: {other:?}"),
        }
    }

    #[test]
    fn a_finger_that_leaves_while_it_is_down_is_cancelled() {
        let mut hand = Hand::new();
        assert_eq!(left(&mut hand, 0, 2), None, "never down");
        hand.finger(0, Pressed, 2, 10.0);
        hand.finger_moves(10, 2, 20.0);
        let cancelled = left(&mut hand, 20, 2).expect("a cancel");
        assert_eq!(cancelled.pointer_type, PointerType::Touch);
        assert_eq!(cancelled.pointer_id, PointerId::new(4));
        assert_eq!(left(&mut hand, 30, 2), None, "again");
    }

    #[test]
    fn a_finger_that_leaves_after_its_release_only_leaves() {
        let mut hand = Hand::new();
        hand.finger(0, Pressed, 2, 10.0);
        hand.finger(10, Released, 2, 10.0);
        assert_eq!(left(&mut hand, 10, 2), None);
        assert_eq!(hand.finger(20, Pressed, 3, 10.0), 2, "the next tap");
    }

    #[test]
    fn every_finger_has_an_id_that_is_not_the_mouses() {
        let mut hand = Hand::new();
        let ids = [0, 1, 2, usize::MAX].map(|finger| {
            hand.finger(0, Pressed, finger, 10.0);
            let cancelled = left(&mut hand, 0, finger).expect("a cancel");
            cancelled.pointer_id.expect("an id")
        });
        assert!(ids.is_sorted_by(|a, b| a < b), "{ids:?}");
        assert!(ids[0] > PointerId::PRIMARY, "{ids:?}");
    }

    #[test]
    fn a_finger_that_is_released_only_leaves_while_another_is_down() {
        let mut hand = Hand::new();
        hand.finger(0, Pressed, 2, 10.0);
        hand.finger(0, Pressed, 3, 200.0);
        hand.finger(10, Released, 2, 10.0);
        assert_eq!(left(&mut hand, 10, 2), None);
    }

    #[test]
    fn one_finger_of_two_is_cancelled() {
        let mut hand = Hand::new();
        hand.finger(0, Pressed, 2, 10.0);
        hand.finger(0, Pressed, 3, 200.0);
        let cancelled = left(&mut hand, 10, 2).expect("a cancel");
        assert_eq!(cancelled.pointer_id, PointerId::new(4));
        assert_eq!(hand.finger_moves(20, 3, 210.0), 1, "still down");
        hand.finger(30, Released, 3, 210.0);
        assert_eq!(left(&mut hand, 30, 3), None);
    }

    #[test]
    fn a_cancelled_finger_loses_its_count_and_the_others_keep_theirs() {
        let mut hand = Hand::new();
        hand.finger(0, Pressed, 1, 10.0);
        hand.finger(10, Released, 1, 10.0);
        hand.finger(20, Pressed, 2, 200.0);
        assert_eq!(hand.finger_moves(30, 2, 200.0), 1);
        hand.does(30, &finger_leaves(2));
        assert_eq!(hand.finger_moves(40, 2, 200.0), 0);
        assert_eq!(hand.finger(50, Pressed, 3, 10.0), 2);
    }

    #[test]
    fn two_fingers_down_at_once_have_counts_of_their_own() {
        let mut hand = Hand::new();
        for (at, finger, x) in [(0, 1, 10.0), (0, 2, 200.0)] {
            assert_eq!(hand.finger(at, Pressed, finger, x), 1);
        }
        hand.finger(10, Released, 1, 10.0);
        hand.finger(10, Released, 2, 200.0);
        assert_eq!(hand.finger(20, Pressed, 3, 10.0), 2);
        assert_eq!(
            hand.finger(20, Pressed, 4, 12.0),
            1,
            "beside a finger still down"
        );
        assert_eq!(hand.finger(30, Pressed, 5, 200.0), 2, "the other's place");
        assert_eq!(hand.finger_moves(40, 3, 10.0), 2);
        assert_eq!(hand.finger_moves(40, 4, 12.0), 1);
        assert_eq!(hand.finger(50, Released, 3, 10.0), 2);
        assert_eq!(hand.finger(50, Released, 4, 12.0), 1);
        assert_eq!(hand.finger(50, Released, 5, 200.0), 2);
    }

    #[test]
    fn two_places_tapped_in_turn_count_up_whatever_the_ids_of_the_fingers() {
        let mut hand = Hand::new();
        for (at, finger, x, count) in [
            (0, 1, 10.0, 1),
            (10, 2, 200.0, 1),
            (20, 1, 200.0, 2),
            (30, 1, 10.0, 2),
        ] {
            assert_eq!(hand.finger(at, Pressed, finger, x), count, "{x} at {at} ms");
            assert_eq!(
                hand.finger(at, Released, finger, x),
                count,
                "{x} at {at} ms"
            );
        }
    }

    #[test]
    fn a_tap_and_a_click_do_not_count_up() {
        let mut hand = Hand::new();
        assert_eq!(hand.finger(0, Pressed, 1, 10.0), 1);
        assert_eq!(hand.finger(10, Released, 1, 10.0), 1);
        assert_eq!(hand.clicks(20, 10.0, Left), nth(1));
        assert_eq!(hand.finger(30, Pressed, 1, 10.0), 2, "the tap goes on");

        let mut hand = Hand::new();
        hand.clicks(0, 10.0, Left);
        assert_eq!(hand.clicks(10, 10.0, Left), nth(2));
        assert_eq!(hand.finger(20, Pressed, 1, 10.0), 1, "a tap after clicks");
    }

    fn pen_event(
        hand: &mut Hand,
        at: u64,
        x: f64,
        button: Option<(ElementState, TabletToolButton)>,
        data: TabletToolData,
    ) -> Option<PointerEvent> {
        let position = (x, 10.0).into();
        let kind = TabletToolKind::Pen;
        let event = match button {
            Some((state, button)) => WindowEvent::PointerButton {
                device_id: None,
                state,
                position,
                primary: true,
                button: ButtonSource::TabletTool { kind, button, data },
                is_macos_activation_click: false,
            },
            None => WindowEvent::PointerMoved {
                device_id: None,
                position,
                primary: true,
                source: PointerSource::TabletTool { kind, data },
            },
        };
        let at = hand.start + Duration::from_millis(at);
        match hand.reducer.reduce_at(1.0, &event, at) {
            Some(WindowEventTranslation::Pointer(event)) => Some(event),
            other => {
                assert!(other.is_none(), "{other:?}");
                None
            }
        }
    }

    /// What a press or a release with `button` is told as: whether it is a press, the button, the
    /// buttons held, the place and the count.
    fn pen(
        hand: &mut Hand,
        at: u64,
        x: f64,
        state: ElementState,
        button: TabletToolButton,
    ) -> Option<(bool, PointerButton, Vec<PointerButton>, f64, u8)> {
        let event = pen_event(
            hand,
            at,
            x,
            Some((state, button)),
            TabletToolData::default(),
        )?;
        let (is_press, event) = match event {
            PointerEvent::Down(event) => (true, event),
            PointerEvent::Up(event) => (false, event),
            other => panic!("not a press or a release: {other:?}"),
        };
        assert_eq!(event.pointer.pointer_type, PointerType::Pen);
        let held = [PointerButton::Primary, PointerButton::Secondary]
            .into_iter()
            .filter(|button| event.state.buttons.contains(*button))
            .collect();
        let state = event.state;
        Some((is_press, event.button?, held, state.position.x, state.count))
    }

    #[test]
    fn the_tip_of_a_pen_is_the_first_button_and_its_barrel_the_second() {
        use PointerButton::{Primary, Secondary};
        let mut hand = Hand::new();
        for (button, is) in [(Contact, Primary), (Barrel, Secondary)] {
            let down = pen(&mut hand, 0, 10.0, Pressed, button);
            assert_eq!(down, Some((true, is, vec![is], 10.0, 1)));
            let up = pen(&mut hand, 10, 11.0, Released, button);
            assert_eq!(up, Some((false, is, vec![], 11.0, 1)));
        }
        assert_eq!(pen(&mut hand, 20, 10.0, Pressed, Other(9)), None);
        assert_eq!(pen(&mut hand, 20, 10.0, Released, Other(9)), None);
    }

    #[test]
    fn each_button_of_a_pen_has_its_own_release_while_both_are_down() {
        use PointerButton::{Primary, Secondary};
        for (first, second) in [
            ((Contact, Primary), (Barrel, Secondary)),
            ((Barrel, Secondary), (Contact, Primary)),
        ] {
            let mut hand = Hand::new();
            pen(&mut hand, 0, 10.0, Pressed, first.0);
            pen(&mut hand, 10, 10.0, Pressed, second.0);
            let up = pen(&mut hand, 20, 10.0, Released, second.0).expect("a release");
            assert_eq!((up.1, up.2), (second.1, vec![first.1]));
            let up = pen(&mut hand, 30, 10.0, Released, first.0).expect("a release");
            assert_eq!((up.1, up.2), (first.1, vec![]));
        }
    }

    /// Windows sends a pen's enter before each press and its leave after each release.
    #[test]
    fn two_taps_of_a_pen_count_up_in_time_alone() {
        let kind = PointerKind::TabletTool(TabletToolKind::Pen);
        for (again, count) in [(300, 2), (700, 1)] {
            let mut hand = Hand::new();
            let mut tap = |at: u64| {
                hand.does(
                    at,
                    &WindowEvent::PointerEntered {
                        device_id: None,
                        primary: true,
                        position: (10.0, 10.0).into(),
                        kind,
                    },
                );
                let down = pen(&mut hand, at, 10.0, Pressed, Contact).expect("a press");
                let up = pen(&mut hand, at + 50, 10.0, Released, Contact).expect("a release");
                hand.does(
                    at + 50,
                    &WindowEvent::PointerLeft {
                        device_id: None,
                        primary: true,
                        position: None,
                        kind,
                    },
                );
                (down.4, up.4)
            };
            assert_eq!(tap(0), (1, 1));
            assert_eq!(tap(again), (count, count), "after {again} ms");
        }
    }

    #[test]
    fn a_pen_has_the_keyboards_modifiers() {
        let mut hand = Hand::new();
        let shift = winit::event::Modifiers::new(ModifiersState::SHIFT, Default::default());
        let changed = WindowEvent::ModifiersChanged(shift);
        assert!(hand.reducer.reduce(1.0, &changed).is_none());
        let moved = pen_event(&mut hand, 0, 10.0, None, TabletToolData::default());
        let Some(PointerEvent::Move(update)) = moved else {
            panic!("no move")
        };
        assert!(update.current.modifiers.shift());
    }

    /// On Wayland winit names the first button of a pen's barrel as it names its tip.
    #[test]
    fn a_pens_button_that_is_down_is_not_pressed_again() {
        use PointerButton::Primary;
        let mut hand = Hand::new();
        for start in [0, 1000] {
            let mut pen = |at: u64, state| pen(&mut hand, start + at, 10.0, state, Contact);
            assert_eq!(
                pen(0, Pressed),
                Some((true, Primary, vec![Primary], 10.0, 1))
            );
            assert_eq!(pen(10, Pressed), None);
            assert_eq!(pen(20, Released), None);
            assert_eq!(pen(30, Released), Some((false, Primary, vec![], 10.0, 1)));
        }

        // The pen is taken away with both down, and comes back.
        pen(&mut hand, 2000, 10.0, Pressed, Contact);
        pen(&mut hand, 2010, 10.0, Pressed, Contact);
        let kind = PointerKind::TabletTool(TabletToolKind::Pen);
        let left = WindowEvent::PointerLeft {
            device_id: None,
            primary: true,
            position: None,
            kind,
        };
        hand.does(2020, &left);
        assert!(pen(&mut hand, 3000, 10.0, Pressed, Contact).is_some());
        assert!(pen(&mut hand, 3010, 10.0, Released, Contact).is_some());
    }

    /// On Windows a window that is dragged by the pen takes its release.
    #[test]
    fn a_pen_that_comes_again_has_no_button_down() {
        let mut hand = Hand::new();
        let entered = WindowEvent::PointerEntered {
            device_id: None,
            primary: true,
            position: (10.0, 10.0).into(),
            kind: PointerKind::TabletTool(TabletToolKind::Pen),
        };
        for start in [0, 1000] {
            hand.does(start, &entered);
            assert!(pen(&mut hand, start, 10.0, Pressed, Contact).is_some());
        }
        assert!(pen(&mut hand, 1010, 10.0, Released, Contact).is_some());
    }

    /// Windows' flag for the eraser is 4, which is a mouse's button to go forward.
    #[test]
    fn the_eraser_of_a_pen_is_told_as_that() {
        use PointerButton::PenEraser;
        // The second with the barrel's button down as it is lifted.
        for released in [Other(4), Barrel] {
            let mut hand = Hand::new();
            let down = pen(&mut hand, 0, 10.0, Pressed, Other(4));
            assert_eq!(down, Some((true, PenEraser, vec![], 10.0, 1)));
            let up = pen(&mut hand, 10, 10.0, Released, released);
            assert_eq!(up, Some((false, PenEraser, vec![], 10.0, 1)));
            assert!(hand.reducer.pen_buttons.is_empty());
        }

        // The web has a number of its own for it, and Wayland a tool that touches.
        for (kind, button) in [
            (TabletToolKind::Pen, Other(5)),
            (TabletToolKind::Eraser, Contact),
        ] {
            let event = |state| WindowEvent::PointerButton {
                device_id: None,
                state,
                position: (10.0, 10.0).into(),
                primary: true,
                button: ButtonSource::TabletTool {
                    kind,
                    button,
                    data: TabletToolData::default(),
                },
                is_macos_activation_click: false,
            };
            let mut hand = Hand::new();
            for state in [Pressed, Released] {
                let told = hand.reducer.reduce(1.0, &event(state));
                let Some(WindowEventTranslation::Pointer(
                    PointerEvent::Down(told) | PointerEvent::Up(told),
                )) = told
                else {
                    panic!("{state:?} is {told:?}")
                };
                assert_eq!(told.button, Some(PenEraser));
            }
        }
    }

    #[test]
    fn a_pen_that_is_lifted_releases_what_it_pressed() {
        // The barrel's button held from before the tip came down until after it went up, and
        // pressed in between.
        for (pressed, released) in [(Barrel, Contact), (Contact, Barrel)] {
            let mut hand = Hand::new();
            let down = pen(&mut hand, 0, 10.0, Pressed, pressed).expect("a press");
            let up = pen(&mut hand, 10, 10.0, Released, released).expect("a release");
            assert_eq!((up.1, up.2, up.4), (down.1, vec![], 1), "{pressed:?}");
        }
    }

    #[test]
    fn a_pen_moves_as_itself_and_leaves_the_mouse_where_it_is() {
        let mut hand = Hand::new();
        hand.does(0, &move_to(500.0));
        hand.mouse(0, Pressed, Left);
        let data = TabletToolData {
            force: Some(Force::Normalized(0.25)),
            tangential_force: Some(0.5),
            angle: Some(TabletToolAngle {
                altitude: 1.0,
                azimuth: 2.0,
            }),
            ..Default::default()
        };
        let Some(PointerEvent::Move(update)) = pen_event(&mut hand, 10, 20.0, None, data) else {
            panic!("no move");
        };
        assert_eq!(update.pointer.pointer_type, PointerType::Pen);
        let state = update.current;
        assert_eq!((state.position.x, state.count), (20.0, 0));
        assert_eq!(
            state.buttons,
            PointerButtons::new(),
            "the mouse's is not its"
        );
        assert_eq!((state.pressure, state.tangential_pressure), (0.25, 0.5));
        let orientation = state.orientation;
        assert_eq!((orientation.altitude, orientation.azimuth), (1.0, 2.0));

        let wheel = WindowEvent::MouseWheel {
            device_id: None,
            delta: MouseScrollDelta::LineDelta(0.0, 1.0),
            phase: TouchPhase::Moved,
            source: ScrollSource::Wheel,
        };
        match hand.reducer.reduce(1.0, &wheel) {
            Some(WindowEventTranslation::Pointer(PointerEvent::Scroll(event))) => {
                assert_eq!(event.state.position.x, 500.0);
            }
            other => panic!("no scroll: {other:?}"),
        }
    }

    #[test]
    fn a_pen_that_tells_no_force_presses_with_half_of_it() {
        let mut hand = Hand::new();
        let mut force =
            |button| match pen_event(&mut hand, 0, 10.0, button, TabletToolData::default()) {
                Some(PointerEvent::Down(event) | PointerEvent::Up(event)) => event.state.pressure,
                Some(PointerEvent::Move(update)) => update.current.pressure,
                other => panic!("{other:?}"),
            };
        assert_eq!(force(None), 0.0);
        assert_eq!(force(Some((Pressed, Contact))), 0.5);
        assert_eq!(force(None), 0.5);
        assert_eq!(force(Some((Released, Contact))), 0.0);
    }

    #[test]
    fn a_pen_has_an_id_of_its_own_and_is_cancelled_when_it_leaves_while_it_is_down() {
        let enters = WindowEvent::PointerEntered {
            device_id: None,
            primary: true,
            position: (10.0, 10.0).into(),
            kind: PointerKind::TabletTool(TabletToolKind::Pen),
        };
        let leaves = WindowEvent::PointerLeft {
            device_id: None,
            primary: true,
            position: None,
            kind: PointerKind::TabletTool(TabletToolKind::Pen),
        };
        let mut hand = Hand::new();
        let mut told = |event| match hand.reducer.reduce(1.0, event) {
            Some(WindowEventTranslation::Pointer(event)) => event,
            other => panic!("not of a pointer: {other:?}"),
        };
        let PointerEvent::Enter(info) = told(&enters) else {
            panic!("no enter")
        };
        assert_eq!(info.pointer_type, PointerType::Pen);
        assert_ne!(info.pointer_id, Some(PointerId::PRIMARY));
        for finger in [0, 1, 1 << 32] {
            assert_ne!(
                info.pointer_id,
                super::finger(FingerId::from_raw(finger)).pointer_id
            );
        }
        assert!(matches!(told(&leaves), PointerEvent::Leave(left) if left == info));

        pen(&mut hand, 0, 10.0, Pressed, Contact);
        let mut told = |event| hand.reducer.reduce(1.0, event);
        let cancelled = told(&leaves);
        assert!(
            matches!(
                cancelled,
                Some(WindowEventTranslation::Pointer(PointerEvent::Cancel(left))) if left == info
            ),
            "{cancelled:?}"
        );
        let after = pen_event(&mut hand, 10, 10.0, None, TabletToolData::default());
        let Some(PointerEvent::Move(update)) = after else {
            panic!("no move")
        };
        assert_eq!(update.current.buttons, PointerButtons::new());
    }

    #[test]
    fn a_pen_counts_as_a_mouse_does_with_more_room() {
        let mut counter = TapCounter::default();
        let mut taps = |at: u64, x: f64| {
            let event = PointerButtonEvent {
                button: Some(PointerButton::Primary),
                pointer: PointerInfo {
                    pointer_id: PointerId::new(7),
                    persistent_device_id: None,
                    pointer_type: PointerType::Pen,
                },
                state: PointerState {
                    time: at * 1_000_000,
                    position: (x, 10.0).into(),
                    ..Default::default()
                },
            };
            [PointerEvent::Down(event.clone()), PointerEvent::Up(event)].map(|event| match counter
                .attach_count(1.0, event)
            {
                PointerEvent::Down(event) | PointerEvent::Up(event) => event.state.count,
                other => panic!("not a press or a release: {other:?}"),
            })
        };
        // The limit is 6 by 6 pixels: 8.49.
        let run = [
            (0, 10.0, 1),
            (100, 18.4, 2),
            (200, 27.0, 1),
            (300, 27.0, 2),
            (900, 27.0, 1),
        ];
        for (at, x, count) in run {
            assert_eq!(taps(at, x), [count; 2], "{x} at {at} ms");
        }
    }
}
