use winit::event::{ElementState, WindowEvent};

/// Drops the click that activates an inactive macOS window when the window does not accept
/// first mouse: the tagged press, pointer moves while it is held, and its tagged release.
#[derive(Debug)]
pub(crate) struct ActivationClicks {
    accept_first_mouse: bool,
    suppressing: bool,
}

impl ActivationClicks {
    pub(crate) fn new(accept_first_mouse: bool) -> Self {
        Self {
            accept_first_mouse,
            suppressing: false,
        }
    }

    /// Whether the event reaches floem's pointer handling.
    pub(crate) fn admit(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::PointerButton {
                state: ElementState::Pressed,
                is_macos_activation_click: true,
                ..
            } if !self.accept_first_mouse => {
                self.suppressing = true;
                false
            }
            WindowEvent::PointerButton {
                state: ElementState::Released,
                is_macos_activation_click: true,
                ..
            } if !self.accept_first_mouse => {
                self.suppressing = false;
                false
            }
            WindowEvent::PointerButton { .. } => {
                self.suppressing = false;
                true
            }
            WindowEvent::PointerMoved { .. } => !self.suppressing,
            _ => true,
        }
    }
}

impl Default for ActivationClicks {
    fn default() -> Self {
        Self::new(true)
    }
}

#[cfg(test)]
mod tests {
    use winit::event::{ButtonSource, MouseButton, PointerSource};

    use super::*;

    fn button(state: ElementState, activation: bool) -> WindowEvent {
        mouse(MouseButton::Left, state, activation)
    }

    fn mouse(button: MouseButton, state: ElementState, activation: bool) -> WindowEvent {
        WindowEvent::PointerButton {
            device_id: None,
            state,
            position: (10.0, 10.0).into(),
            primary: true,
            button: ButtonSource::Mouse(button),
            is_macos_activation_click: activation,
        }
    }

    fn moved() -> WindowEvent {
        WindowEvent::PointerMoved {
            device_id: None,
            position: (12.0, 12.0).into(),
            primary: true,
            source: PointerSource::Mouse,
        }
    }

    fn activation_gesture() -> Vec<WindowEvent> {
        vec![
            button(ElementState::Pressed, true),
            moved(),
            moved(),
            button(ElementState::Released, true),
        ]
    }

    #[test]
    fn without_first_mouse_the_activation_click_is_dropped() {
        let mut clicks = ActivationClicks::new(false);
        for (i, event) in activation_gesture().iter().enumerate() {
            assert!(!clicks.admit(event), "event {i} of the activation gesture");
        }
        assert!(clicks.admit(&moved()), "a move after the release");
        assert!(clicks.admit(&button(ElementState::Pressed, false)));
        assert!(clicks.admit(&button(ElementState::Released, false)));
    }

    #[test]
    fn with_first_mouse_the_activation_click_arrives() {
        let mut clicks = ActivationClicks::new(true);
        for (i, event) in activation_gesture().iter().enumerate() {
            assert!(clicks.admit(event), "event {i} of the activation gesture");
        }
    }

    #[test]
    fn a_lost_activation_release_ends_at_the_next_click() {
        let mut clicks = ActivationClicks::new(false);
        assert!(!clicks.admit(&button(ElementState::Pressed, true)));
        assert!(clicks.admit(&button(ElementState::Pressed, false)));
        assert!(clicks.admit(&moved()), "a move after the untagged press");
    }

    #[test]
    fn the_activation_release_is_dropped_after_another_button_is_pressed() {
        let mut clicks = ActivationClicks::new(false);
        assert!(!clicks.admit(&button(ElementState::Pressed, true)));
        assert!(clicks.admit(&mouse(MouseButton::Right, ElementState::Pressed, false)));
        assert!(
            !clicks.admit(&button(ElementState::Released, true)),
            "the release of a dropped press"
        );
    }

    #[test]
    fn untagged_clicks_always_arrive() {
        let mut clicks = ActivationClicks::new(false);
        for event in [
            moved(),
            button(ElementState::Pressed, false),
            moved(),
            button(ElementState::Released, false),
        ] {
            assert!(clicks.admit(&event), "{event:?}");
        }
    }
}
