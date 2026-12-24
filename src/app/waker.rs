//! Wakes the event loop from any thread for what was sent to the app.

#[cfg(not(target_os = "macos"))]
pub(crate) type Waker = winit::event_loop::EventLoopProxy;

/// winit's proxy calls the app from a source of the run loop, also from a loop that runs inside a
/// handler, as that of a dialog that blocks. The app is in use there, and winit panics. So this
/// only has the run loop take a turn. The app looks for what was sent when the loop is about to
/// wait, and before each input, where winit calls it only if no handler runs.
#[cfg(target_os = "macos")]
pub(crate) struct Waker;

#[cfg(target_os = "macos")]
static WOKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "macos")]
impl Waker {
    /// Call it after what it wakes for is sent.
    pub(crate) fn wake_up(&self) {
        WOKEN.store(true, std::sync::atomic::Ordering::Release);
        Self::take_a_turn();
    }

    /// Whether the app looks for what was sent before `event`. Inputs wait in a queue, and the loop
    /// comes to no wait while one is there. A redraw or another size comes from inside a call of
    /// AppKit: a renderer that arrives there has its first paint wait a second for the screen.
    pub(crate) fn comes_before(event: &winit::event::WindowEvent) -> bool {
        use winit::event::WindowEvent::*;
        matches!(
            event,
            PointerMoved { .. }
                | PointerButton { .. }
                | MouseWheel { .. }
                | KeyboardInput { .. }
                | PinchGesture { .. }
                | PanGesture { .. }
                | RotationGesture { .. }
                | TouchpadPressure { .. }
        )
    }

    /// Whether it was woken since the last call. Ask before looking at what was sent.
    pub(crate) fn was_woken() -> bool {
        WOKEN.swap(false, std::sync::atomic::Ordering::AcqRel)
    }

    /// A loop inside a handler uses up the wakes that come in it. Wakes the outer one again if it
    /// was woken since [`Self::was_woken`].
    pub(crate) fn wake_again_if_woken() {
        if WOKEN.load(std::sync::atomic::Ordering::Acquire) {
            Self::take_a_turn();
        }
    }

    fn take_a_turn() {
        if let Some(main) = objc2_core_foundation::CFRunLoop::main() {
            main.wake_up();
        }
    }
}
