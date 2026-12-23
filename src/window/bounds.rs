//! Where a window's frame and its content are, on the screen and to each other.
//!
//! winit gives the frame's position on the screen and the content's position in the frame, and
//! takes the frame's position with the content's size.
use peniko::kurbo::{Point, Rect, Size};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::window::Window;

/// A window's frame and the content in it, on the screen, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct WindowBounds {
    pub(crate) frame: Rect,
    pub(crate) content: Rect,
}

impl WindowBounds {
    fn new(
        frame_position: PhysicalPosition<i32>,
        frame_size: PhysicalSize<u32>,
        content_in_frame: PhysicalPosition<i32>,
        content_size: PhysicalSize<u32>,
    ) -> Self {
        let size = |size: PhysicalSize<u32>| Size::new(size.width.into(), size.height.into());
        let origin = Point::new(frame_position.x.into(), frame_position.y.into());
        let content = (content_in_frame.x.into(), content_in_frame.y.into());
        Self {
            frame: Rect::from_origin_size(origin, size(frame_size)),
            content: Rect::from_origin_size(origin + content, size(content_size)),
        }
    }

    fn with_frame_at(window: &dyn Window, position: PhysicalPosition<i32>) -> Self {
        Self::new(
            position,
            window.outer_size(),
            content_in_frame(window),
            window.surface_size(),
        )
    }

    /// `None` where the platform does not say where its windows are, as Wayland and Android.
    pub(crate) fn on_screen(window: &dyn Window) -> Option<Self> {
        let position = window.outer_position().ok()?;
        Some(Self::with_frame_at(window, position))
    }

    /// As if the frame were at the screen's corner, where the platform does not say.
    pub(crate) fn on_screen_or_corner(window: &dyn Window) -> Self {
        Self::with_frame_at(window, window.outer_position().unwrap_or_default())
    }

    pub(crate) fn to_logical(self, scale: f64) -> Self {
        Self {
            frame: self.frame.scale_from_origin(1.0 / scale),
            content: self.content.scale_from_origin(1.0 / scale),
        }
    }

    /// Where to put the frame and how large to make the content, for the frame to be `target`.
    pub(crate) fn placing_frame(&self, target: Rect) -> (Point, Size) {
        let around = self.frame.size() - self.content.size();
        let size = target.size() - around;
        (target.origin(), size.max(Size::ZERO))
    }

    /// Where to put the frame and how large to make the content, for the content to be `target`.
    pub(crate) fn placing_content(&self, target: Rect) -> (Point, Size) {
        let content_in_frame = self.content.origin() - self.frame.origin();
        (target.origin() - content_in_frame, target.size())
    }
}

#[cfg(not(target_os = "windows"))]
fn content_in_frame(window: &dyn Window) -> PhysicalPosition<i32> {
    window.surface_position()
}

/// winit's `surface_position` is always (0, 0) for a window of its own here.
#[cfg(target_os = "windows")]
fn content_in_frame(window: &dyn Window) -> PhysicalPosition<i32> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect;

    let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|handle| handle.as_raw())
    else {
        return window.surface_position();
    };
    let hwnd = handle.hwnd.get() as _;
    let mut frame = RECT::default();
    let mut content = POINT::default();
    // SAFETY: `window` keeps its native window alive, and both are written to locals.
    if unsafe { GetWindowRect(hwnd, &mut frame) == 0 || ClientToScreen(hwnd, &mut content) == 0 } {
        return PhysicalPosition::default();
    }
    PhysicalPosition::new(content.x - frame.left, content.y - frame.top)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window whose frame is `left`, `top`, `right` and `bottom` physical pixels wide, once
    /// winit has rounded where it was put and how large its content was made.
    fn placed((at, size): (Point, Size), scale: f64, frame: [u32; 4]) -> WindowBounds {
        let [left, top, right, bottom] = frame;
        let content = PhysicalSize::new(
            (size.width * scale).round() as u32,
            (size.height * scale).round() as u32,
        );
        WindowBounds::new(
            PhysicalPosition::new((at.x * scale).round() as i32, (at.y * scale).round() as i32),
            PhysicalSize::new(content.width + left + right, content.height + top + bottom),
            PhysicalPosition::new(left as i32, top as i32),
            content,
        )
        .to_logical(scale)
    }

    fn assert_near(got: Rect, asked: Rect, scale: f64, what: &str) {
        let off = [
            got.x0 - asked.x0,
            got.y0 - asked.y0,
            got.x1 - asked.x1,
            got.y1 - asked.y1,
        ];
        assert!(
            off.iter().all(|off| off.abs() * scale <= 1.0),
            "{what} at scale {scale}: {got:?} for {asked:?}"
        );
    }

    #[test]
    fn a_windows_bounds_read_back_as_they_were_set_whatever_its_frame() {
        let asked = Rect::new(200.0, 150.0, 601.0, 453.0);
        for scale in [1.0, 1.25, 2.0] {
            for frame in [[0; 4], [3, 31, 5, 7], [0, 28, 0, 0]] {
                let before = placed(
                    (Point::new(17.0, 9.0), Size::new(300.0, 200.0)),
                    scale,
                    frame,
                );
                let after = placed(before.placing_frame(asked), scale, frame);
                assert_near(after.frame, asked, scale, "the frame");
                let after = placed(before.placing_content(asked), scale, frame);
                assert_near(after.content, asked, scale, "the content");
            }
        }
    }

    #[test]
    fn a_frame_smaller_than_its_borders_has_no_content() {
        let before = placed((Point::ZERO, Size::new(300.0, 200.0)), 1.0, [3, 31, 5, 7]);
        let (at, size) = before.placing_frame(Rect::new(10.0, 20.0, 14.0, 24.0));
        assert_eq!((at, size), (Point::new(10.0, 20.0), Size::ZERO));
    }
}
