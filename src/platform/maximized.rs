//! Whether a window is maximized.

use winit::window::Window;

pub(crate) fn is_maximized(window: &dyn Window) -> bool {
    // winit#4071: on macOS it resizes a window without a title bar to find out, so asking at each
    // resize never ends.
    #[cfg(target_os = "macos")]
    if let Some(fills) = fills_its_screen(window) {
        return fills;
    }
    window.is_maximized()
}

/// Whether `window` fills what the menu bar and the Dock leave of its screen, or as much of it as
/// its largest size lets it. `None` for one with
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
    let (frame, free, max) = (window.frame(), screen.visibleFrame(), window.maxSize());
    let alike = |a: f64, b: f64| (a - b).abs() <= 1.0;
    // As AppKit has it, a side that may not grow to the whole is maximized at its largest, wherever
    // the window is.
    let fills = |at: f64, length: f64, free_at: f64, free: f64, max: f64| {
        if max < free {
            length >= max - 1.0
        } else {
            alike(at, free_at) && alike(length, free)
        }
    };
    Some(
        fills(
            frame.origin.x,
            frame.size.width,
            free.origin.x,
            free.size.width,
            max.width,
        ) && fills(
            frame.origin.y,
            frame.size.height,
            free.origin.y,
            free.size.height,
            max.height,
        ),
    )
}
