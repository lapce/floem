//! The wheel event, the same on every system.

use peniko::kurbo::{Size, Vec2};
pub use ui_events::ScrollDelta;
use ui_events::keyboard::Modifiers;
use ui_events::pointer::{PointerInfo, PointerScrollEvent, PointerState};

/// A turn of a wheel, or fingers that scroll on a touchpad.
///
/// [`scroll_delta`](Self::scroll_delta) is how far it scrolls.
#[derive(Clone, Debug)]
pub struct PointerWheelEvent {
    /// The pointer the wheel belongs to.
    pub pointer: PointerInfo,
    /// Where the pointer is, and which keys are held.
    pub state: PointerState,
    /// How far, as the system told it: in physical pixels, lines or pages.
    ///
    /// The sign is the system's: positive moves the content down and right, to show what is above
    /// and to the left. That is the opposite of [`scroll_delta`](Self::scroll_delta).
    pub delta: ScrollDelta,
    /// Where in a gesture it is.
    pub phase: ScrollPhase,
    /// What scrolls.
    pub source: ScrollSource,
}

/// Where in a gesture a [`PointerWheelEvent`] is. [`Moved`](Self::Moved) where the system does not
/// tell, as on X11, Windows and the web, and for a mouse's wheel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScrollPhase {
    /// The first event of a gesture.
    Started,
    /// The content moves on.
    Moved,
    /// The gesture is over, as when the fingers leave the touchpad.
    Ended,
    /// The system broke the gesture off.
    Cancelled,
}

/// What scrolls in a [`PointerWheelEvent`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScrollSource {
    /// A wheel, as on a mouse.
    ///
    /// X11 and Windows often do not tell what scrolls. An event of whole notches is taken for a
    /// wheel's there, which a touchpad can happen to give too.
    Wheel,
    /// Fingers on a touchpad.
    Touchpad,
    /// The system, which goes on for a while after the fingers have left the touchpad.
    Momentum,
    /// The system does not tell, as on the web, and on X11 and Windows for a part of a notch: a
    /// touchpad or a fine wheel.
    Unknown,
}

/// How far a page goes for a view that gives no size of one, in logical pixels.
pub(crate) const DEFAULT_PAGE: f64 = 200.0;

/// How far a line goes for a view that gives no size of one, in logical pixels.
pub(crate) fn default_line() -> f64 {
    line_on(
        cfg!(target_os = "windows"),
        crate::app::headless_app_runs_here(),
    )
}

/// As in Chrome: a notch is 3 lines, and goes 100 pixels on Windows and 120 on Linux.
fn line_on(windows: bool, headless: bool) -> f64 {
    if windows && !headless {
        100.0 / 3.0
    } else {
        40.0
    }
}

impl PointerWheelEvent {
    /// The event of winit's `scroll`, `phase` and `source`. Its lines are notches where there is a
    /// `notch`.
    pub(crate) fn of_winit(
        mut scroll: PointerScrollEvent,
        phase: winit::event::TouchPhase,
        source: winit::event::ScrollSource,
        notch: Option<Notch>,
    ) -> Self {
        let mut source = source.into();
        if let Some(notch) = notch {
            if source == ScrollSource::Unknown && is_of_whole_notches(scroll.delta) {
                source = ScrollSource::Wheel;
            }
            scroll.delta = notch.scrolls(scroll.delta);
        }
        Self::new(scroll, phase.into(), source)
    }

    /// The event of `scroll`. Shift turns a wheel sideways.
    pub(crate) fn new(
        scroll: PointerScrollEvent,
        phase: ScrollPhase,
        source: ScrollSource,
    ) -> Self {
        let PointerScrollEvent {
            pointer,
            state,
            delta,
        } = scroll;
        let turns = matches!(source, ScrollSource::Wheel | ScrollSource::Unknown)
            && state.modifiers.contains(Modifiers::SHIFT);
        Self {
            pointer,
            state,
            delta: if turns { sideways(delta) } else { delta },
            phase,
            source,
        }
    }

    /// How far this scrolls, in logical pixels: positive moves the view down and right over its
    /// content. It is what [`Scroll::scroll_delta`](crate::views::Scroll::scroll_delta) takes, and
    /// has the opposite sign of [`delta`](Self::delta).
    ///
    /// `line_size` is how far a line goes and `page_size` how far a page does, for a delta in
    /// those. Without a line size a line goes 40 pixels, on Windows 100 / 3, and 40 on every system
    /// in a headless window. Without a page size a page goes 200.
    pub fn scroll_delta(&self, line_size: Option<Size>, page_size: Option<Size>) -> Vec2 {
        let of = |x: f32, y: f32, unit: Size| {
            Vec2::new(f64::from(x) * unit.width, f64::from(y) * unit.height)
        };
        let told = match self.delta {
            ScrollDelta::PixelDelta(delta) => {
                let delta = delta.to_logical::<f64>(self.state.scale_factor);
                Vec2::new(delta.x, delta.y)
            }
            ScrollDelta::LineDelta(x, y) => {
                let line = default_line();
                of(x, y, line_size.unwrap_or(Size::new(line, line)))
            }
            ScrollDelta::PageDelta(x, y) => {
                let page = Size::new(DEFAULT_PAGE, DEFAULT_PAGE);
                of(x, y, page_size.unwrap_or(page))
            }
        };
        Vec2::ZERO - told
    }
}

/// Whether `delta`, whose lines are notches, is one or more of them and no part of one.
fn is_of_whole_notches(delta: ScrollDelta) -> bool {
    let ScrollDelta::LineDelta(x, y) = delta else {
        return false;
    };
    // X11's come from a division, so they can be off by a little.
    let is_whole = |notches: f32| (notches - notches.round()).abs() < 1e-3;
    is_whole(x) && is_whole(y) && (x.round() != 0.0 || y.round() != 0.0)
}

/// `delta` turned sideways, unless it goes sideways already.
fn sideways(delta: ScrollDelta) -> ScrollDelta {
    match delta {
        ScrollDelta::PixelDelta(mut delta) if delta.x == 0.0 => {
            delta.x = std::mem::take(&mut delta.y);
            ScrollDelta::PixelDelta(delta)
        }
        ScrollDelta::LineDelta(0.0, y) => ScrollDelta::LineDelta(y, 0.0),
        ScrollDelta::PageDelta(0.0, y) => ScrollDelta::PageDelta(y, 0.0),
        delta => delta,
    }
}

/// How far the user has set one notch of a wheel to scroll, where the system leaves it to the app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Notch {
    down: Step,
    sideways: Step,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Lines(u32),
    Page,
}

impl Notch {
    /// `None` where the system tells lines and not notches.
    pub(crate) fn of_system() -> Option<Self> {
        #[cfg(target_os = "windows")]
        return Some(Self::of_windows(windows_setting()));
        #[cfg(not(target_os = "windows"))]
        if cfg!(all(unix, not(target_vendor = "apple"))) {
            Some(Self::OF_LINUX)
        } else {
            None
        }
    }

    /// X11 and Wayland have no setting for it.
    #[cfg(any(test, not(target_os = "windows")))]
    const OF_LINUX: Self = Self {
        down: Step::Lines(3),
        sideways: Step::Lines(3),
    };

    /// From the settings `SPI_GETWHEELSCROLLLINES` and `SPI_GETWHEELSCROLLCHARS`.
    #[cfg(any(test, target_os = "windows"))]
    fn of_windows((lines, chars): (u32, u32)) -> Self {
        let step = |setting| match setting {
            // WHEEL_PAGESCROLL
            u32::MAX => Step::Page,
            lines => Step::Lines(lines),
        };
        Self {
            down: step(lines),
            sideways: step(chars),
        }
    }

    /// What `delta` scrolls, if its lines are notches.
    fn scrolls(self, delta: ScrollDelta) -> ScrollDelta {
        let ScrollDelta::LineDelta(x, y) = delta else {
            return delta;
        };
        // Windows tells of one direction at a time, so pages and lines do not come in one event.
        if self.down == Step::Page && y != 0.0 || self.sideways == Step::Page && x != 0.0 {
            return ScrollDelta::PageDelta(x, y);
        }
        let lines = |step| match step {
            Step::Lines(lines) => lines as f32,
            Step::Page => 0.0,
        };
        ScrollDelta::LineDelta(x * lines(self.sideways), y * lines(self.down))
    }
}

/// How many lines a notch scrolls, and how many characters one sideways.
#[cfg(target_os = "windows")]
fn windows_setting() -> (u32, u32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETWHEELSCROLLCHARS, SPI_GETWHEELSCROLLLINES, SystemParametersInfoW,
    };

    let read = |setting| {
        let mut value = 3_u32;
        // SAFETY: both settings are written to a `u32`.
        let read = unsafe { SystemParametersInfoW(setting, 0, (&raw mut value).cast(), 0) };
        if read == 0 { 3 } else { value }
    };
    (read(SPI_GETWHEELSCROLLLINES), read(SPI_GETWHEELSCROLLCHARS))
}

impl From<winit::event::TouchPhase> for ScrollPhase {
    fn from(phase: winit::event::TouchPhase) -> Self {
        use winit::event::TouchPhase;
        match phase {
            TouchPhase::Started => Self::Started,
            TouchPhase::Moved => Self::Moved,
            TouchPhase::Ended => Self::Ended,
            TouchPhase::Cancelled => Self::Cancelled,
        }
    }
}

impl From<winit::event::ScrollSource> for ScrollSource {
    fn from(source: winit::event::ScrollSource) -> Self {
        use winit::event::ScrollSource;
        match source {
            ScrollSource::Wheel => Self::Wheel,
            ScrollSource::Finger => Self::Touchpad,
            ScrollSource::Momentum => Self::Momentum,
            _ => Self::Unknown,
        }
    }
}

#[cfg(test)]
mod tests {
    use dpi::PhysicalPosition;
    use ui_events::pointer::{PointerId, PointerType};
    use winit::event::ScrollSource as Raw;
    use winit::event::TouchPhase;

    use super::ScrollDelta::{LineDelta, PageDelta, PixelDelta};
    use super::*;

    fn pixels(x: f64, y: f64) -> ScrollDelta {
        PixelDelta(PhysicalPosition::new(x, y))
    }

    fn scroll(delta: ScrollDelta, modifiers: Modifiers) -> PointerScrollEvent {
        PointerScrollEvent {
            pointer: PointerInfo {
                pointer_id: Some(PointerId::PRIMARY),
                persistent_device_id: None,
                pointer_type: PointerType::Mouse,
            },
            delta,
            state: PointerState {
                modifiers,
                scale_factor: 2.0,
                ..Default::default()
            },
        }
    }

    const LINUX: Option<Notch> = Some(Notch::OF_LINUX);

    fn windows(lines: u32, chars: u32) -> Option<Notch> {
        Some(Notch::of_windows((lines, chars)))
    }

    /// What winit sends for a wheel and a touchpad on each system, and what a listener gets.
    #[test]
    fn a_wheel_is_told_alike_on_every_system() {
        use ScrollPhase as P;
        use ScrollSource as S;
        const PAGE: u32 = u32::MAX;
        let told = [
            // X11 names no source for a device it knows, whose whole notches are a wheel's, and `Wheel`
            // for a button 4 to 7.
            (
                LINUX,
                LineDelta(0.0, -1.0),
                TouchPhase::Moved,
                Raw::Unknown,
                LineDelta(0.0, -3.0),
                P::Moved,
                S::Wheel,
            ),
            (
                LINUX,
                LineDelta(1.0, 0.0),
                TouchPhase::Moved,
                Raw::Wheel,
                LineDelta(3.0, 0.0),
                P::Moved,
                S::Wheel,
            ),
            // Wayland gives an eighth of a notch for a fine wheel, and the pixels of a finger.
            (
                LINUX,
                LineDelta(0.0, 0.125),
                TouchPhase::Moved,
                Raw::Wheel,
                LineDelta(0.0, 0.375),
                P::Moved,
                S::Wheel,
            ),
            (
                LINUX,
                pixels(0.0, -9.0),
                TouchPhase::Started,
                Raw::Finger,
                pixels(0.0, -9.0),
                P::Started,
                S::Touchpad,
            ),
            (
                LINUX,
                pixels(0.0, 0.0),
                TouchPhase::Ended,
                Raw::Finger,
                pixels(0.0, 0.0),
                P::Ended,
                S::Touchpad,
            ),
            // Windows, as it is set out of the box, to 5 lines and 2 characters, to a page, to none.
            (
                windows(3, 3),
                LineDelta(0.0, 1.0),
                TouchPhase::Moved,
                Raw::Unknown,
                LineDelta(0.0, 3.0),
                P::Moved,
                S::Wheel,
            ),
            (
                windows(5, 2),
                LineDelta(0.0, -1.0),
                TouchPhase::Moved,
                Raw::Unknown,
                LineDelta(0.0, -5.0),
                P::Moved,
                S::Wheel,
            ),
            (
                windows(5, 2),
                LineDelta(-1.0, 0.0),
                TouchPhase::Moved,
                Raw::Unknown,
                LineDelta(-2.0, 0.0),
                P::Moved,
                S::Wheel,
            ),
            (
                windows(PAGE, 3),
                LineDelta(0.0, -1.0),
                TouchPhase::Moved,
                Raw::Unknown,
                PageDelta(0.0, -1.0),
                P::Moved,
                S::Wheel,
            ),
            (
                windows(PAGE, 3),
                LineDelta(1.0, 0.0),
                TouchPhase::Moved,
                Raw::Unknown,
                LineDelta(3.0, 0.0),
                P::Moved,
                S::Wheel,
            ),
            (
                windows(3, PAGE),
                LineDelta(1.0, 0.0),
                TouchPhase::Moved,
                Raw::Unknown,
                PageDelta(1.0, 0.0),
                P::Moved,
                S::Wheel,
            ),
            (
                windows(0, 3),
                LineDelta(0.0, 1.0),
                TouchPhase::Moved,
                Raw::Unknown,
                LineDelta(0.0, 0.0),
                P::Moved,
                S::Wheel,
            ),
            // macOS tells lines, sped up with the wheel, and the fingers' gesture and its momentum.
            (
                None,
                LineDelta(0.0, -4.0),
                TouchPhase::Moved,
                Raw::Wheel,
                LineDelta(0.0, -4.0),
                P::Moved,
                S::Wheel,
            ),
            (
                None,
                pixels(3.0, -8.0),
                TouchPhase::Moved,
                Raw::Finger,
                pixels(3.0, -8.0),
                P::Moved,
                S::Touchpad,
            ),
            (
                None,
                pixels(0.0, -8.0),
                TouchPhase::Started,
                Raw::Momentum,
                pixels(0.0, -8.0),
                P::Started,
                S::Momentum,
            ),
            (
                None,
                pixels(0.0, 0.0),
                TouchPhase::Cancelled,
                Raw::Finger,
                pixels(0.0, 0.0),
                P::Cancelled,
                S::Touchpad,
            ),
            // A browser tells pixels, or lines and not notches.
            (
                None,
                pixels(0.0, -240.0),
                TouchPhase::Moved,
                Raw::Unknown,
                pixels(0.0, -240.0),
                P::Moved,
                S::Unknown,
            ),
            (
                None,
                LineDelta(0.0, -3.0),
                TouchPhase::Moved,
                Raw::Unknown,
                LineDelta(0.0, -3.0),
                P::Moved,
                S::Unknown,
            ),
        ];
        for (notch, raw, raw_phase, raw_source, delta, phase, source) in told {
            let raw_event = scroll(raw, Modifiers::empty());
            let event = PointerWheelEvent::of_winit(raw_event, raw_phase, raw_source, notch);
            let line = format!("{notch:?} {raw:?} {raw_phase:?} {raw_source:?}");
            assert_eq!(event.delta, delta, "{line}");
            assert_eq!((event.phase, event.source), (phase, source), "{line}");
        }
    }

    /// Notches as winit counts them: an increment of X11's valuator, 120 of Windows' units.
    #[test]
    fn whole_notches_of_an_unnamed_source_are_a_wheels() {
        use ScrollSource::*;
        // The settings do not matter: a third of a notch is one of 3 lines.
        let odd = windows(5, 2);
        for (notch, x, y, raw, source) in [
            (LINUX, 0.0, -1.0, Raw::Unknown, Wheel),
            (LINUX, 0.0, -1.0 / 3.0, Raw::Unknown, Unknown),
            (LINUX, 0.0, 2.0, Raw::Unknown, Wheel),
            (LINUX, 0.0, 0.99999, Raw::Unknown, Wheel),
            (LINUX, 1.0, 0.5, Raw::Unknown, Unknown),
            (LINUX, 0.0, 0.0, Raw::Unknown, Unknown),
            (odd, 0.0, 120.0 / 120.0, Raw::Unknown, Wheel),
            (odd, 0.0, 40.0 / 120.0, Raw::Unknown, Unknown),
            (odd, 0.0, 240.0 / 120.0, Raw::Unknown, Wheel),
            (odd, -1.0, 0.0, Raw::Unknown, Wheel),
            (odd, 0.5, 0.0, Raw::Unknown, Unknown),
            (windows(u32::MAX, 3), 0.0, 1.0, Raw::Unknown, Wheel),
            (windows(u32::MAX, 3), 0.0, 0.5, Raw::Unknown, Unknown),
            // A browser's lines are no notches, and a name the system gives stays.
            (None, 0.0, -3.0, Raw::Unknown, Unknown),
            (LINUX, 0.0, -1.0, Raw::Finger, Touchpad),
        ] {
            for modifiers in [Modifiers::empty(), Modifiers::SHIFT] {
                let scroll = scroll(LineDelta(x, y), modifiers);
                let event = PointerWheelEvent::of_winit(scroll, TouchPhase::Moved, raw, notch);
                assert_eq!(event.source, source, "{notch:?} {x} {y} {raw:?}");
            }
        }
    }

    #[test]
    fn shift_turns_a_wheel_sideways_and_no_touchpad() {
        use ScrollSource::*;
        for (source, before, after) in [
            (Wheel, LineDelta(0.0, -3.0), LineDelta(-3.0, 0.0)),
            (Unknown, LineDelta(0.0, 3.0), LineDelta(3.0, 0.0)),
            (Unknown, PageDelta(0.0, -1.0), PageDelta(-1.0, 0.0)),
            (Unknown, pixels(0.0, -240.0), pixels(-240.0, 0.0)),
            // What macOS has turned by itself, and a wheel that goes both ways.
            (Wheel, LineDelta(-3.0, 0.0), LineDelta(-3.0, 0.0)),
            (Unknown, pixels(-5.0, 7.0), pixels(-5.0, 7.0)),
            (Touchpad, pixels(0.0, -9.0), pixels(0.0, -9.0)),
            (Momentum, pixels(0.0, -9.0), pixels(0.0, -9.0)),
        ] {
            for (modifiers, delta) in [
                (Modifiers::SHIFT, after),
                (Modifiers::SHIFT | Modifiers::CONTROL, after),
                (Modifiers::CONTROL, before),
            ] {
                let scroll = scroll(before, modifiers);
                let event = PointerWheelEvent::new(scroll, ScrollPhase::Moved, source);
                assert_eq!(event.delta, delta, "{source:?} {before:?} {modifiers:?}");
            }
        }
    }

    #[test]
    fn a_wheel_scrolls_the_other_way_than_its_delta_by_the_views_lines_and_pages() {
        let (line, page) = (Some(Size::new(8.0, 18.0)), Some(Size::new(300.0, 500.0)));
        for (delta, line, page, by) in [
            // The window's scale is 2.
            (pixels(6.0, -20.0), line, page, (-3.0, 10.0)),
            (LineDelta(1.0, -3.0), line, page, (-8.0, 54.0)),
            (PageDelta(-1.0, 0.5), line, page, (300.0, -250.0)),
            (PageDelta(0.0, -1.0), None, None, (0.0, 200.0)),
        ] {
            let scroll = scroll(delta, Modifiers::empty());
            let event = PointerWheelEvent::new(scroll, ScrollPhase::Moved, ScrollSource::Wheel);
            assert_eq!(event.scroll_delta(line, page), Vec2::from(by), "{delta:?}");
        }
    }

    /// Chrome scrolls 100 pixels a notch on Windows, 120 on Linux and 40 a line on macOS.
    #[test]
    fn a_line_is_as_long_as_in_chrome_and_40_in_a_headless_window() {
        assert_eq!((line_on(true, false) * 3.0).round(), 100.0);
        assert_eq!(line_on(false, false) * 3.0, 120.0);
        assert_eq!((line_on(true, true), line_on(false, true)), (40.0, 40.0));
    }
}
