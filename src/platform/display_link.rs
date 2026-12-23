//! A window's ticks from its display, by the display link of its `NSView`.
//!
//! Its tests need the main thread, which libtest gives to none: they are `tests/display_link.rs`.

use std::rc::Rc;
use std::time::{Duration, Instant};

use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, NSObjectProtocol, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::NSView;
use objc2_foundation::{NSObject, NSRunLoop, NSRunLoopCommonModes};
use objc2_quartz_core::{CACurrentMediaTime, CADisplayLink};

/// Who is told of a display's ticks.
pub(crate) trait DisplayTicks {
    /// The display showed a frame at `timestamp`, a little before now.
    fn tick(&self, timestamp: Instant);
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Rc<dyn DisplayTicks>]
    struct Target;

    impl Target {
        #[unsafe(method(tick:))]
        fn tick(&self, link: &CADisplayLink) {
            // SAFETY: the call can drop the `DisplayLink`, and with it the last other hold on this
            // target. Nothing promises that the system holds the target during the call.
            let this = self.retain();
            this.ivars().tick(instant_of(
                link.timestamp(),
                CACurrentMediaTime(),
                Instant::now(),
            ));
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker, ticks: Rc<dyn DisplayTicks>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ticks);
        // SAFETY: `init` of `NSObject` takes nothing and returns the object.
        unsafe { msg_send![super(this), init] }
    }
}

/// The instant of `timestamp`, in seconds of the clock that read `media_now` at `now`.
pub(crate) fn instant_of(timestamp: f64, media_now: f64, now: Instant) -> Instant {
    let ago = Duration::try_from_secs_f64(media_now - timestamp).unwrap_or_default();
    now.checked_sub(ago).unwrap_or(now)
}

/// The display link of a view, paused until [`Self::start`] and ended when dropped. It keeps
/// neither the view nor its window alive.
#[derive(Debug)]
pub(crate) struct DisplayLink {
    link: Retained<CADisplayLink>,
    view: Weak<NSView>,
}

impl DisplayLink {
    /// `None` before macOS 14, whose views have no display link.
    pub(crate) fn new(view: &NSView, ticks: Rc<dyn DisplayTicks>) -> Option<Self> {
        if !view.respondsToSelector(sel!(displayLinkWithTarget:selector:)) {
            return None;
        }
        Some(Self::from_link(view, ticks, |target, selector| {
            // SAFETY: `selector` is a method of `target` that takes a display link.
            unsafe { view.displayLinkWithTarget_selector(target, selector) }
        }))
    }

    /// With the link that `link` makes for a target and its method.
    pub(crate) fn from_link(
        view: &NSView,
        ticks: Rc<dyn DisplayTicks>,
        link: impl FnOnce(&AnyObject, Sel) -> Retained<CADisplayLink>,
    ) -> Self {
        let target = Target::new(view.mtm(), ticks);
        let link = link(&target, sel!(tick:));
        link.setPaused(true);
        // SAFETY: a view is of the main thread, so this is the main run loop, on its own thread.
        // The common modes hold a live resize's and an open menu's.
        unsafe { link.addToRunLoop_forMode(&NSRunLoop::currentRunLoop(), NSRunLoopCommonModes) };
        Self {
            link,
            view: Weak::new(view),
        }
    }

    /// Ticks from the display's next frame on, which can come at once or a whole frame later.
    pub(crate) fn start(&self) {
        self.link.setPaused(false);
    }

    pub(crate) fn pause(&self) {
        self.link.setPaused(true);
    }

    /// The time between two ticks. Until the first one it is that of the screen's highest rate,
    /// and `None` while the window is on no screen.
    pub(crate) fn frame_length(&self) -> Option<Duration> {
        // 0 until the first tick.
        let ticked = self.link.duration();
        if ticked > 0.0 {
            return Duration::try_from_secs_f64(ticked).ok();
        }
        let screen = self.view.load()?.window()?.screen()?;
        let rate = u32::try_from(screen.maximumFramesPerSecond()).ok()?;
        (rate > 0).then(|| Duration::from_secs(1) / rate)
    }
}

impl Drop for DisplayLink {
    fn drop(&mut self) {
        // The run loop holds the link and the link its target, until this.
        self.link.invalidate();
    }
}
