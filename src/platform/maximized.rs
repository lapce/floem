//! Whether a window is maximized.

use winit::window::Window;

pub(crate) fn is_maximized(window: &dyn Window) -> bool {
    // On macOS winit resizes a window without a title bar to find out: asked at a resize, for ever.
    #[cfg(target_os = "macos")]
    if let Some(fills) = fills_its_screen(window) {
        return fills;
    }
    window.is_maximized()
}

/// Whether `window` fills what the menu bar and the Dock leave of its screen. `None` for one with
/// a title bar that can be resized, whose style winit leaves alone.
#[cfg(target_os = "macos")]
fn fills_its_screen(window: &dyn Window) -> Option<bool> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSView, NSWindowStyleMask};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    MainThreadMarker::new()?;
    let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    // SAFETY: the handle holds the view of `window`, which is alive, and this is the main thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let window = view.window()?;
    let left_alone = NSWindowStyleMask::Titled | NSWindowStyleMask::Resizable;
    if window.styleMask().contains(left_alone) {
        return None;
    }
    let Some(screen) = window.screen() else {
        return Some(false);
    };
    let (frame, free) = (window.frame(), screen.visibleFrame());
    let alike = |a: f64, b: f64| (a - b).abs() <= 1.0;
    Some(
        alike(frame.origin.x, free.origin.x)
            && alike(frame.origin.y, free.origin.y)
            && alike(frame.size.width, free.size.width)
            && alike(frame.size.height, free.size.height),
    )
}
