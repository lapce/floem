// Copyright 2025 the UI Events Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Support routines for converting pointer data from [`winit`].

use ui_events::pointer::PointerButton;
use winit::event::MouseButton;

/// Try to make a [`PointerButton`] from a [`MouseButton`].
///
/// `Button6` maps to nothing: the sixth [`PointerButton`] is the pen eraser.
/// `Button7` to `Button32` map to `B7` to `B32`.
pub fn try_from_winit_button(b: MouseButton) -> Option<PointerButton> {
    Some(match b {
        MouseButton::Left => PointerButton::Primary,
        MouseButton::Right => PointerButton::Secondary,
        MouseButton::Middle => PointerButton::Auxiliary,
        MouseButton::Back => PointerButton::X1,
        MouseButton::Forward => PointerButton::X2,
        MouseButton::Button6 => return None,
        MouseButton::Button7 => PointerButton::B7,
        MouseButton::Button8 => PointerButton::B8,
        MouseButton::Button9 => PointerButton::B9,
        MouseButton::Button10 => PointerButton::B10,
        MouseButton::Button11 => PointerButton::B11,
        MouseButton::Button12 => PointerButton::B12,
        MouseButton::Button13 => PointerButton::B13,
        MouseButton::Button14 => PointerButton::B14,
        MouseButton::Button15 => PointerButton::B15,
        MouseButton::Button16 => PointerButton::B16,
        MouseButton::Button17 => PointerButton::B17,
        MouseButton::Button18 => PointerButton::B18,
        MouseButton::Button19 => PointerButton::B19,
        MouseButton::Button20 => PointerButton::B20,
        MouseButton::Button21 => PointerButton::B21,
        MouseButton::Button22 => PointerButton::B22,
        MouseButton::Button23 => PointerButton::B23,
        MouseButton::Button24 => PointerButton::B24,
        MouseButton::Button25 => PointerButton::B25,
        MouseButton::Button26 => PointerButton::B26,
        MouseButton::Button27 => PointerButton::B27,
        MouseButton::Button28 => PointerButton::B28,
        MouseButton::Button29 => PointerButton::B29,
        MouseButton::Button30 => PointerButton::B30,
        MouseButton::Button31 => PointerButton::B31,
        MouseButton::Button32 => PointerButton::B32,
    })
}

#[cfg(test)]
mod tests {
    use ui_events::pointer::PointerButton;
    use winit::event::MouseButton;

    use super::try_from_winit_button;

    #[test]
    fn each_winit_button_maps_to_its_pointer_button() {
        let named = [
            (MouseButton::Left, Some(PointerButton::Primary)),
            (MouseButton::Right, Some(PointerButton::Secondary)),
            (MouseButton::Middle, Some(PointerButton::Auxiliary)),
            (MouseButton::Back, Some(PointerButton::X1)),
            (MouseButton::Forward, Some(PointerButton::X2)),
            (MouseButton::Button6, None),
        ];
        for (button, expected) in named {
            assert_eq!(try_from_winit_button(button), expected, "{button:?}");
        }

        let extra = [
            MouseButton::Button7,
            MouseButton::Button8,
            MouseButton::Button9,
            MouseButton::Button10,
            MouseButton::Button11,
            MouseButton::Button12,
            MouseButton::Button13,
            MouseButton::Button14,
            MouseButton::Button15,
            MouseButton::Button16,
            MouseButton::Button17,
            MouseButton::Button18,
            MouseButton::Button19,
            MouseButton::Button20,
            MouseButton::Button21,
            MouseButton::Button22,
            MouseButton::Button23,
            MouseButton::Button24,
            MouseButton::Button25,
            MouseButton::Button26,
            MouseButton::Button27,
            MouseButton::Button28,
            MouseButton::Button29,
            MouseButton::Button30,
            MouseButton::Button31,
            MouseButton::Button32,
        ];
        let expected = [
            PointerButton::B7,
            PointerButton::B8,
            PointerButton::B9,
            PointerButton::B10,
            PointerButton::B11,
            PointerButton::B12,
            PointerButton::B13,
            PointerButton::B14,
            PointerButton::B15,
            PointerButton::B16,
            PointerButton::B17,
            PointerButton::B18,
            PointerButton::B19,
            PointerButton::B20,
            PointerButton::B21,
            PointerButton::B22,
            PointerButton::B23,
            PointerButton::B24,
            PointerButton::B25,
            PointerButton::B26,
            PointerButton::B27,
            PointerButton::B28,
            PointerButton::B29,
            PointerButton::B30,
            PointerButton::B31,
            PointerButton::B32,
        ];
        for (button, expected) in extra.into_iter().zip(expected) {
            assert_eq!(try_from_winit_button(button), Some(expected), "{button:?}");
        }
    }
}
