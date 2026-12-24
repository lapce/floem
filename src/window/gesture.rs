//! What belongs together among a window's wheel events, and who gets it.
//!
//! The events of a gesture take the path they took at its start, and one scroll view of the path
//! has it, whatever comes under the pointer meanwhile. Where the system sends no momentum after a
//! swipe on a touchpad, this makes it.

use std::collections::VecDeque;
use std::rc::Rc;

use peniko::kurbo::{Point, Vec2};
use smallvec::SmallVec;
use ui_events::keyboard::Modifiers;
use winit::window::Window;

use crate::event::{PointerWheelEvent, ScrollDelta, ScrollPhase, ScrollSource, default_line};
use crate::platform::{Duration, Instant};
use crate::view::VIEW_STORAGE;
use crate::{ElementId, ViewId};

/// How long a wheel rests, and how far the pointer goes in logical pixels, before its next turn is
/// another gesture. As in Chrome's mouse_wheel_phase_handler.
const WHEEL_REST: Duration = Duration::from_millis(500);
const WHEEL_ROOM: f64 = 10.0;

/// A swipe that goes this many times as far along one axis as along the other in its first
/// `AXIS_ROOM` logical pixels stays on that axis.
const AXIS_RATIO: f64 = 2.0;
const AXIS_ROOM: f64 = 8.0;

/// Momentum takes on the speed of the last part of a swipe, this long.
const SPEED_OVER: Duration = Duration::from_millis(100);
/// A swipe counts as at least this long. One that waited for a busy app comes all at once, and no
/// event has a time.
const LEAST_TIME: Duration = Duration::from_millis(40);
/// Below this speed, in logical pixels a second, a swipe has no momentum.
const LEAST_SPEED: f64 = 50.0;
/// What slows momentum, in 1 / s: GTK's `DECELERATION_FRICTION`.
const FRICTION: f64 = 4.0;

/// Whether the system leaves the momentum of a touchpad to the app. Only Wayland both tells when
/// the fingers leave and sends none.
pub(crate) fn wants_momentum(window: &dyn Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = window.window_handle().map(|handle| handle.as_raw());
    matches!(handle, Ok(RawWindowHandle::Wayland(_)))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// With phases, and the momentum after it.
    Touchpad,
    /// Without phases.
    Wheel,
}

impl Kind {
    fn of(source: ScrollSource) -> Self {
        match source {
            ScrollSource::Touchpad | ScrollSource::Momentum => Self::Touchpad,
            ScrollSource::Wheel | ScrollSource::Unknown => Self::Wheel,
        }
    }
}

/// The path of an event, from the element it is for to the root.
pub(crate) type Path = Rc<[ElementId]>;

#[derive(Debug)]
struct Gesture {
    /// None until its first event has been routed.
    path: Option<Path>,
    /// The scroll view that has it, which can be gone.
    scroll: Option<ViewId>,
    /// Where the pointer was at its first event, and which keys were held.
    at: Point,
    modifiers: Modifiers,
    start: Instant,
    last: Instant,
    /// The fingers have left the touchpad.
    is_over: bool,
    axis: AxisLock,
    /// When it moved, by how much, for the last [`SPEED_OVER`].
    moves: VecDeque<(Instant, Vec2)>,
}

/// Whether a swipe stays on one axis. Distances are in logical pixels, with the system's sign.
#[derive(Clone, Copy, Debug, PartialEq)]
enum AxisLock {
    /// How far the swipe went, and how much of that its events have told.
    Open {
        went: Vec2,
        told: Vec2,
    },
    Free,
    X,
    Y,
}

/// Goes on where a swipe left off. In logical pixels, with the system's sign.
#[derive(Debug)]
struct Momentum {
    speed: Vec2,
    since: Instant,
    told: Vec2,
    has_begun: bool,
    /// The swipe's last event.
    event: PointerWheelEvent,
}

#[derive(Debug, Default)]
pub(crate) struct Gestures {
    touchpad: Option<Gesture>,
    wheel: Option<Gesture>,
    /// The gesture of the event that is handled now.
    now: Option<Kind>,
    /// Whether the event that is handled now moved the scroll view that has its gesture.
    has_moved: bool,
    momentum: Option<Momentum>,
}

fn is_gone(view: ViewId, root: ViewId) -> bool {
    !view.is_valid()
        || view.root() != root
        || VIEW_STORAGE.with_borrow(|storage| storage.is_leaving(view))
}

impl Gesture {
    fn new(event: &PointerWheelEvent, now: Instant) -> Self {
        Self {
            path: None,
            scroll: None,
            at: event.state.logical_point(),
            modifiers: event.state.modifiers,
            start: now,
            last: now,
            is_over: false,
            axis: AxisLock::Open {
                went: Vec2::ZERO,
                told: Vec2::ZERO,
            },
            moves: VecDeque::new(),
        }
    }

    /// Whether the scroll view that has it is gone, or hidden.
    fn has_lost_its_scroll(&self, root: ViewId) -> bool {
        self.scroll
            .is_some_and(|view| is_gone(view, root) || view.local_rect().area() <= 0.0)
    }

    /// Whether `event` is another turn of the wheel this is of. The pointer's moves come to
    /// [`Gestures::pointer_moved`].
    fn goes_on_with(&self, event: &PointerWheelEvent, now: Instant, root: ViewId) -> bool {
        now.saturating_duration_since(self.last) < WHEEL_REST
            && event.state.modifiers == self.modifiers
            && !self.has_lost_its_scroll(root)
    }

    /// The speed of its last moves, in logical pixels a second.
    fn speed(&self, now: Instant) -> Vec2 {
        let took = now.saturating_duration_since(self.start);
        let over = took.clamp(LEAST_TIME, SPEED_OVER);
        let recent = self.moves.iter();
        let recent = recent.filter(|(at, _)| now.saturating_duration_since(*at) < SPEED_OVER);
        let way = recent.fold(Vec2::ZERO, |way, (_, by)| way + *by);
        self.axis.along(way) / over.as_secs_f64()
    }

    fn note_move(&mut self, by: Vec2, now: Instant) {
        self.moves.push_back((now, by));
        while let Some((at, _)) = self.moves.front()
            && now.saturating_duration_since(*at) >= SPEED_OVER
        {
            self.moves.pop_front();
        }
    }
}

impl AxisLock {
    /// What a lock leaves of `way`.
    fn along(self, way: Vec2) -> Vec2 {
        match self {
            Self::Open { .. } | Self::Free => way,
            Self::X => Vec2::new(way.x, 0.0),
            Self::Y => Vec2::new(0.0, way.y),
        }
    }

    /// Takes a move of the fingers, and returns what of it, and of what waited, is told now. The
    /// swipe `ends` with it.
    fn moved(&mut self, by: Vec2, ends: bool) -> Vec2 {
        let Self::Open { went, told } = self else {
            return self.along(by);
        };
        *went += by;
        let (went, before) = (*went, *told);
        let leads_x = went.x.abs() > went.y.abs();
        let (lead, other) = if leads_x {
            (went.x.abs(), went.y.abs())
        } else {
            (went.y.abs(), went.x.abs())
        };
        let axis = if leads_x { Self::X } else { Self::Y };
        if went.hypot() >= AXIS_ROOM || ends {
            *self = if lead >= AXIS_RATIO * other {
                axis
            } else {
                Self::Free
            };
            return self.along(went - before);
        }
        let now = axis.along(went - before);
        *told += now;
        now
    }
}

/// How many logical pixels one of `delta`'s units is, along each axis.
fn unit_of(event: &PointerWheelEvent) -> f64 {
    match event.delta {
        ScrollDelta::PixelDelta(_) => 1.0 / event.state.scale_factor,
        ScrollDelta::LineDelta(..) => default_line(),
        ScrollDelta::PageDelta(..) => crate::event::DEFAULT_PAGE,
    }
}

/// `event`'s delta in logical pixels, with its own sign.
fn way_of(event: &PointerWheelEvent) -> Vec2 {
    Vec2::ZERO - event.scroll_delta(None, None)
}

fn set_way(event: &mut PointerWheelEvent, way: Vec2) {
    let way = way / unit_of(event);
    event.delta = match event.delta {
        ScrollDelta::PixelDelta(_) => ScrollDelta::PixelDelta((way.x, way.y).into()),
        ScrollDelta::LineDelta(..) => ScrollDelta::LineDelta(way.x as f32, way.y as f32),
        ScrollDelta::PageDelta(..) => ScrollDelta::PageDelta(way.x as f32, way.y as f32),
    };
}

impl Gestures {
    fn slot(&mut self, kind: Kind) -> &mut Option<Gesture> {
        match kind {
            Kind::Touchpad => &mut self.touchpad,
            Kind::Wheel => &mut self.wheel,
        }
    }

    fn current(&self) -> Option<&Gesture> {
        match self.now? {
            Kind::Touchpad => self.touchpad.as_ref(),
            Kind::Wheel => self.wheel.as_ref(),
        }
    }

    fn current_mut(&mut self) -> Option<&mut Gesture> {
        self.slot(self.now?).as_mut()
    }

    /// Takes `event`, which the window `root` is about to route, into its gesture, the one that runs
    /// or another. A swipe that stays on one axis loses the rest of the event's delta.
    pub(crate) fn begin(&mut self, event: &mut PointerWheelEvent, now: Instant, root: ViewId) {
        let kind = Kind::of(event.source);
        let goes_on = |gesture: &Gesture| match (kind, event.source, event.phase) {
            (Kind::Wheel, ..) => gesture.goes_on_with(event, now, root),
            (_, ScrollSource::Momentum, _) => true,
            (_, _, ScrollPhase::Started) => false,
            _ => !gesture.is_over,
        };
        let slot = self.slot(kind);
        let gesture = match slot.take().filter(goes_on) {
            Some(gesture) => slot.insert(gesture),
            None => slot.insert(Gesture::new(event, now)),
        };
        gesture.last = now;
        if kind == Kind::Touchpad {
            let way = way_of(event);
            let ends = matches!(event.phase, ScrollPhase::Ended | ScrollPhase::Cancelled);
            let tells = gesture.axis.moved(way, ends);
            if tells != way {
                set_way(event, tells);
            }
            if event.source == ScrollSource::Touchpad {
                gesture.note_move(way, now);
                gesture.is_over = ends;
            }
        }
        self.now = Some(kind);
        self.has_moved = false;
    }

    /// The event given to [`Self::begin`] has been routed.
    pub(crate) fn end(&mut self) {
        self.now = None;
    }

    /// The path of the gesture whose event is routed. None if it has not taken one. An event does
    /// nothing at a view of it that is gone.
    pub(crate) fn path(&self) -> Option<SmallVec<[ElementId; 64]>> {
        Some(self.current()?.path.as_deref()?.into())
    }

    /// Whether the event that is routed belongs to a gesture.
    pub(crate) fn is_routing(&self) -> bool {
        self.now.is_some()
    }

    pub(crate) fn set_path(&mut self, path: &[ElementId]) {
        if let Some(gesture) = self.current_mut() {
            gesture.path = Some(path.into());
        }
    }

    /// The scroll view that has the gesture whose event is routed, if it is still there.
    pub(crate) fn scroll(&self, root: ViewId) -> Option<ViewId> {
        let gesture = self.current()?;
        gesture
            .scroll
            .filter(|_| !gesture.has_lost_its_scroll(root))
    }

    /// Whether the event that is handled can move the scroll view `view`: none has its gesture yet,
    /// or this one does.
    pub(crate) fn is_open_to(&self, view: ViewId) -> bool {
        let scroll = self.current().and_then(|gesture| gesture.scroll);
        scroll.is_none_or(|scroll| scroll == view)
    }

    /// Gives the gesture of the event that is handled to the scroll view `view`, which it `moved`.
    pub(crate) fn hold(&mut self, view: ViewId, moved: bool) {
        self.has_moved |= moved;
        if let Some(gesture) = self.current_mut() {
            gesture.scroll.get_or_insert(view);
        }
    }

    /// The pointer went to `point`.
    pub(crate) fn pointer_moved(&mut self, point: Point) {
        self.wheel
            .take_if(|wheel| wheel.at.distance(point) >= WHEEL_ROOM);
    }

    /// The swipe that `event` ended goes on by itself, if it was fast enough.
    pub(crate) fn begin_momentum(&mut self, event: PointerWheelEvent, now: Instant) {
        let Some(swipe) = &self.touchpad else {
            return;
        };
        let speed = swipe.speed(now);
        if speed.hypot() >= LEAST_SPEED {
            self.momentum = Some(Momentum {
                speed,
                since: now,
                told: Vec2::ZERO,
                has_begun: false,
                event,
            });
        }
    }

    pub(crate) fn has_momentum(&self) -> bool {
        self.momentum.is_some()
    }

    /// The event of momentum for the frame at `now`, with the pointer at `pointer`.
    pub(crate) fn momentum_at(
        &mut self,
        now: Instant,
        pointer: Point,
    ) -> Option<PointerWheelEvent> {
        let momentum = self.momentum.as_mut()?;
        let way = momentum.speed / FRICTION;
        let time = now.saturating_duration_since(momentum.since).as_secs_f64();
        let left = way * (-FRICTION * time).exp();
        let scale = momentum.event.state.scale_factor;
        let is_last = momentum.has_begun && left.hypot() * scale < 0.5;
        let went = if is_last { way } else { way - left };
        let by = (went - momentum.told) * scale;
        momentum.told = went;
        let mut event = momentum.event_of(ScrollDelta::PixelDelta((by.x, by.y).into()));
        event.phase = match (momentum.has_begun, is_last) {
            (false, _) => ScrollPhase::Started,
            (true, false) => ScrollPhase::Moved,
            (true, true) => ScrollPhase::Ended,
        };
        event.state.position = (pointer.x * scale, pointer.y * scale).into();
        momentum.event.state.position = event.state.position;
        momentum.has_begun = true;
        if is_last {
            self.momentum = None;
        }
        Some(event)
    }

    /// Whether momentum has nothing more to move, once its last event has been routed: the scroll
    /// view that has it is at its end or gone. Where none has it, the view it goes to is gone.
    pub(crate) fn momentum_is_spent(&self, root: ViewId) -> bool {
        let (Some(momentum), Some(swipe)) = (&self.momentum, &self.touchpad) else {
            return true;
        };
        if swipe.scroll.is_some() {
            return !self.has_moved && momentum.told != Vec2::ZERO;
        }
        let target = swipe.path.as_ref().and_then(|path| path.first());
        target.is_none_or(|target| is_gone(target.owning_id(), root))
    }

    /// Ends momentum, and returns the event that says so if one said that it began.
    pub(crate) fn stop_momentum(&mut self) -> Option<PointerWheelEvent> {
        let momentum = self.momentum.take()?;
        let mut event = momentum.event_of(ScrollDelta::PixelDelta((0.0, 0.0).into()));
        event.phase = ScrollPhase::Ended;
        momentum.has_begun.then_some(event)
    }
}

impl Momentum {
    fn event_of(&self, delta: ScrollDelta) -> PointerWheelEvent {
        PointerWheelEvent {
            delta,
            source: ScrollSource::Momentum,
            ..self.event.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::event::{EventPropagation, listener};
    use crate::headless::HeadlessHarness;
    use crate::prelude::*;

    const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60);

    /// A window of 200 by 200 that the tests swipe in.
    struct Window {
        harness: HeadlessHarness,
        at: (f64, f64),
    }

    impl Window {
        fn open<V: IntoView + 'static>(view: impl FnOnce() -> V) -> Self {
            let mut harness = HeadlessHarness::open(|_| view(), (200.0, 200.0));
            harness.settle().unwrap();
            Self {
                harness,
                at: (50.0, 50.0),
            }
        }

        /// Sends an event that scrolls by `by` logical pixels, down and right.
        fn event(&mut self, source: ScrollSource, phase: ScrollPhase, by: (f64, f64)) {
            let delta = ScrollDelta::PixelDelta((-by.0, -by.1).into());
            self.harness
                .wheel(self.at.0, self.at.1, delta, phase, source);
        }

        fn touch(&mut self, phase: ScrollPhase, by: (f64, f64)) {
            self.event(ScrollSource::Touchpad, phase, by);
        }

        /// Fingers that move by each of `moves`, 10 ms apart, and leave.
        fn swipe(&mut self, moves: &[(f64, f64)]) {
            self.touch(ScrollPhase::Started, (0.0, 0.0));
            for by in moves {
                self.pass(Duration::from_millis(10));
                self.touch(ScrollPhase::Moved, *by);
            }
            self.touch(ScrollPhase::Ended, (0.0, 0.0));
        }

        /// One turn of a wheel by `by` logical pixels, which jump.
        fn turn(&mut self, by: f64) {
            self.event(ScrollSource::Wheel, ScrollPhase::Moved, (0.0, by));
        }

        fn pass(&mut self, time: Duration) {
            self.harness.advance_clock(time);
        }

        fn update(&mut self) {
            self.harness.settle().unwrap();
        }
    }

    fn y(view: ViewId) -> f64 {
        view.child_translation().y
    }

    fn tall(height: f64) -> Empty {
        Empty::new().style(move |s| s.size(100.0, height).flex_shrink(0.0))
    }

    /// A scroll view of 100 by 100 over 300, in one of 200 by 200 over 1100, and their ids.
    fn nested(inner: impl FnOnce(Scroll) -> Scroll) -> (Window, ViewId, ViewId) {
        let mut ids = None;
        let window = Window::open(|| {
            let view = Scroll::new(tall(300.0));
            let view = inner(view.style(|s| s.size(100.0, 100.0).flex_shrink(0.0)));
            let id = view.view_id();
            let content = Stack::vertical().children((view, tall(1000.0)));
            let outer = Scroll::new(content).style(|s| s.size(200.0, 200.0));
            ids = Some((id, outer.view_id()));
            outer
        });
        let (inner, outer) = ids.unwrap();
        (window, inner, outer)
    }

    // Who has a gesture.

    #[test]
    fn a_swipe_past_the_end_of_an_inner_view_moves_the_outer_one_with_the_next_swipe() {
        let (mut window, inner, outer) = nested(|s| s);
        window.swipe(&[(0.0, 150.0), (0.0, 150.0), (0.0, 150.0)]);
        assert_eq!((y(inner), y(outer)), (200.0, 0.0));
        window.swipe(&[(0.0, 30.0), (0.0, 30.0)]);
        assert_eq!((y(inner), y(outer)), (200.0, 60.0));
    }

    #[test]
    fn the_system_s_momentum_belongs_to_the_swipe_before_it_however_late() {
        let (mut window, inner, outer) = nested(|s| s);
        window.swipe(&[(0.0, 250.0)]);
        window.pass(Duration::from_secs(3));
        for phase in [ScrollPhase::Started, ScrollPhase::Moved, ScrollPhase::Ended] {
            window.event(ScrollSource::Momentum, phase, (0.0, 40.0));
        }
        assert_eq!((y(inner), y(outer)), (200.0, 0.0));
        assert!(!window.harness.with_window(|w| w.next_tick().is_some()));
    }

    #[test]
    fn a_wheel_starts_anew_after_a_rest_a_way_of_the_pointer_or_another_key() {
        type Change = fn(&mut Window);
        let nothing: Change = |_| {};
        let changes: [(&str, Change, bool); 7] = [
            ("nothing", nothing, false),
            ("499 ms", |w| w.pass(Duration::from_millis(499)), false),
            ("500 ms", |w| w.pass(Duration::from_millis(500)), true),
            ("9 pixels", |w| w.at.0 += 9.0, false),
            ("10 pixels", |w| w.at.0 += 10.0, true),
            (
                "10 pixels and back",
                |w| {
                    w.harness.pointer_move(60.0, 50.0);
                },
                true,
            ),
            (
                "a key",
                |w| {
                    let control = Key::Named(ui_events::keyboard::NamedKey::Control);
                    let code = ui_events::keyboard::Code::ControlLeft;
                    w.harness.key_down(control, code, Modifiers::CONTROL);
                },
                true,
            ),
        ];
        for (name, change, anew) in changes {
            let (mut window, inner, outer) = nested(|s| s);
            window.turn(250.0);
            assert_eq!((y(inner), y(outer)), (200.0, 0.0));
            change(&mut window);
            window.turn(30.0);
            let moved = if anew { 30.0 } else { 0.0 };
            assert_eq!((y(inner), y(outer)), (200.0, moved), "{name}");
        }
    }

    #[test]
    fn a_wheel_that_keeps_turning_is_one_gesture_however_long() {
        let (mut window, inner, outer) = nested(|s| s);
        window.turn(250.0);
        for _ in 0..5 {
            window.pass(Duration::from_millis(400));
            window.turn(30.0);
        }
        assert_eq!((y(inner), y(outer)), (200.0, 0.0));
    }

    #[test]
    fn moves_after_the_end_of_a_swipe_are_another_though_no_event_says_that_it_began() {
        let (mut window, inner, outer) = nested(|s| s);
        window.swipe(&[(0.0, 250.0)]);
        window.touch(ScrollPhase::Moved, (0.0, 30.0));
        assert_eq!((y(inner), y(outer)), (200.0, 30.0));
    }

    /// Fingers that come down on a list which glides stop it. That is no way for it to go yet.
    #[test]
    fn a_swipe_that_stops_a_glide_is_given_away_by_its_first_way() {
        let (mut window, inner, outer) = nested(|s| s);
        window.harness.scroll_down(50.0, 150.0, 60.0);
        window.at = (50.0, 20.0);
        let line = ScrollDelta::LineDelta(0.0, -1.0);
        let (phase, source) = (ScrollPhase::Moved, ScrollSource::Wheel);
        window.harness.wheel(50.0, 20.0, line, phase, source);
        window.swipe(&[(0.0, -30.0)]);
        assert_eq!((y(inner), y(outer)), (0.0, 30.0));
    }

    /// The first event that moves decides, not one that only says that fingers came.
    #[test]
    fn the_first_view_from_the_inside_that_can_move_has_a_gesture_to_its_end() {
        let (mut window, inner, outer) = nested(|s| s);
        window.swipe(&[(0.0, 250.0)]);
        window.swipe(&[(0.0, 30.0), (0.0, -50.0)]);
        assert_eq!((y(inner), y(outer)), (200.0, 0.0), "the outer one had it");
        window.swipe(&[(0.0, -50.0), (0.0, 80.0)]);
        assert_eq!((y(inner), y(outer)), (200.0, 0.0), "the inner one had it");
    }

    #[test]
    fn a_view_that_lets_no_wheel_out_has_a_gesture_it_cannot_move_by() {
        let (mut window, inner, outer) =
            nested(|s| s.scroll_style(|s| s.propagate_pointer_wheel(false)));
        window.swipe(&[(0.0, 250.0)]);
        for _ in 0..2 {
            window.swipe(&[(0.0, 30.0)]);
            window.pass(Duration::from_secs(1));
            window.turn(30.0);
        }
        assert_eq!((y(inner), y(outer)), (200.0, 0.0));
    }

    /// A page of 100 high parts: a plain one, a scroll view, and a gutter that hands the wheel to
    /// the scroll view and stops it.
    #[test]
    fn a_page_goes_on_over_what_comes_under_the_pointer() {
        for touchpad in [true, false] {
            let mut ids = None;
            let heard = Rc::new(RefCell::new(0));
            let hear = heard.clone();
            let mut window = Window::open(|| {
                let inner = Scroll::new(tall(500.0));
                let inner = inner.style(|s| s.size(100.0, 100.0).flex_shrink(0.0));
                let id = inner.view_id();
                let gutter = tall(100.0).on_event_stop(listener::PointerWheel, move |cx, _| {
                    *hear.borrow_mut() += 1;
                    cx.pass_to(id);
                });
                let page = Stack::vertical().children((tall(100.0), inner, gutter, tall(1000.0)));
                let page = Scroll::new(page).style(|s| s.size(200.0, 200.0));
                ids = Some((id, page.view_id()));
                page
            });
            let (inner, page) = ids.unwrap();
            if touchpad {
                window.touch(ScrollPhase::Started, (0.0, 0.0));
            }
            for turn in 1..=10 {
                if touchpad {
                    window.touch(ScrollPhase::Moved, (0.0, 30.0));
                } else {
                    window.turn(30.0);
                }
                window.update();
                assert_eq!((y(page), y(inner)), (f64::from(turn) * 30.0, 0.0));
            }
            assert_eq!(*heard.borrow(), 0);
        }
    }

    #[test]
    fn a_gesture_over_a_view_that_passes_it_on_is_the_other_view_s() {
        let mut ids = None;
        let mut window = Window::open(|| {
            let text = Scroll::new(tall(300.0)).style(|s| s.size(100.0, 100.0));
            let id = text.view_id();
            let gutter = tall(100.0).on_event(listener::PointerWheel, move |cx, _| cx.pass_to(id));
            let row = Stack::horizontal().children((gutter, text));
            let page = Stack::vertical().children((row, tall(1000.0)));
            let page = Scroll::new(page).style(|s| s.size(200.0, 200.0));
            ids = Some((id, page.view_id()));
            page
        });
        let (text, page) = ids.unwrap();
        window.swipe(&[(0.0, 150.0), (0.0, 150.0)]);
        assert_eq!((y(text), y(page)), (200.0, 0.0));
        window.swipe(&[(0.0, 30.0)]);
        assert_eq!((y(text), y(page)), (200.0, 30.0));
    }

    #[test]
    fn a_scroll_view_at_its_end_gets_each_event_of_its_gesture_once() {
        let heard = Rc::new(RefCell::new(0));
        let hear = heard.clone();
        let (mut window, inner, _) = nested(|scroll| {
            scroll.on_event_cont(listener::PointerWheel, move |_, _| *hear.borrow_mut() += 1)
        });
        window.swipe(&[(0.0, 250.0), (0.0, 30.0), (0.0, 30.0)]);
        assert_eq!((y(inner), *heard.borrow()), (200.0, 5), "with its two ends");
    }

    /// A bar over a text hands its wheel to the text. Once it has scrolled out it hides, or is gone.
    /// The view around both `stops` the wheel, or lets it go on.
    fn over_a_bar(source: ScrollSource, goes: bool, stops: bool) -> f64 {
        let mut id = None;
        let mut window = Window::open(|| {
            let at = RwSignal::new(0.0);
            let text = Scroll::new(tall(5000.0))
                .on_scroll(move |shown| at.set(shown.y0))
                .style(|s| s.size(100.0, 100.0));
            let text_id = text.view_id();
            id = Some(text_id);
            let is_out = Memo::new(move |_| at.get() > 60.0);
            let bar = move || {
                Empty::new()
                    .on_event(listener::PointerWheel, move |cx, _| cx.pass_to(text_id))
                    .style(move |s| {
                        if is_out.get() {
                            return s.hide();
                        }
                        let s = s.absolute().size(100.0, 20.0).pointer_events_auto();
                        s.margin_top(40.0 - at.get())
                    })
            };
            let bars = Stack::new()
                .children(move || {
                    if goes && is_out.get() {
                        Empty::new().style(|s| s.hide()).into_any()
                    } else {
                        bar().into_any()
                    }
                })
                .style(|s| s.absolute().size_full().pointer_events_none());
            let around = Stack::new().children((text, bars));
            around.on_event(listener::PointerWheel, move |_, _| {
                if stops {
                    EventPropagation::Stop
                } else {
                    EventPropagation::Continue
                }
            })
        });
        if source == ScrollSource::Touchpad {
            window.touch(ScrollPhase::Started, (0.0, 0.0));
        }
        for _ in 0..4 {
            window.event(source, ScrollPhase::Moved, (0.0, 30.0));
            window.update();
        }
        y(id.unwrap())
    }

    #[test]
    fn a_gesture_reaches_its_scroll_view_when_the_view_that_handed_it_on_is_gone_or_hidden() {
        for (stops, right) in [(false, 120.0), (true, 90.0)] {
            for source in [ScrollSource::Wheel, ScrollSource::Touchpad] {
                for goes in [true, false] {
                    let went = over_a_bar(source, goes, stops);
                    assert_eq!(went, right, "{source:?}, goes: {goes}, stops: {stops}");
                }
            }
        }
    }

    /// A scroll view and a listener around it, in a scroll view, each of which can be taken away.
    struct Removable {
        window: Window,
        inner_shows: RwSignal<bool>,
        inner: Rc<RefCell<Option<ViewId>>>,
        outer: ViewId,
        heard: Rc<RefCell<usize>>,
    }

    fn removable() -> Removable {
        let mut parts = None;
        let (inner, heard) = (Rc::new(RefCell::new(None)), Rc::new(RefCell::new(0)));
        let (made, hear) = (inner.clone(), heard.clone());
        let window = Window::open(|| {
            let shows = RwSignal::new(true);
            let popup = Stack::new().children(move || {
                if !shows.get() {
                    return tall(100.0).into_any();
                }
                let scroll = Scroll::new(tall(300.0));
                let scroll = scroll.style(|s| s.size(100.0, 100.0).flex_shrink(0.0));
                *made.borrow_mut() = Some(scroll.view_id());
                scroll.into_any()
            });
            let around = Stack::new()
                .children(popup)
                .style(|s| s.flex_shrink(0.0))
                .on_event_cont(listener::PointerWheel, move |_, _| {
                    *hear.borrow_mut() += 1;
                });
            let content = Stack::vertical().children((around, tall(1000.0)));
            let outer = Scroll::new(content).style(|s| s.size(200.0, 200.0));
            parts = Some((shows, outer.view_id()));
            outer
        });
        let (inner_shows, outer) = parts.unwrap();
        Removable {
            window,
            inner_shows,
            inner,
            outer,
            heard,
        }
    }

    #[test]
    fn a_swipe_whose_scroll_view_goes_moves_no_other_and_the_rest_of_its_path_hears_it() {
        let mut view = removable();
        view.window.touch(ScrollPhase::Started, (0.0, 0.0));
        view.window.touch(ScrollPhase::Moved, (0.0, 30.0));
        assert_eq!(y(view.inner.borrow().unwrap()), 30.0);
        view.inner_shows.set(false);
        view.window.update();
        view.heard.take();
        view.window.touch(ScrollPhase::Moved, (0.0, 30.0));
        assert_eq!((y(view.outer), view.heard.take()), (0.0, 1));
        view.window.swipe(&[(0.0, 30.0)]);
        assert_eq!(y(view.outer), 30.0, "the next one");
    }

    #[test]
    fn a_wheel_whose_scroll_view_goes_works_on_with_its_next_turn() {
        let mut view = removable();
        view.window.turn(30.0);
        assert_eq!(y(view.inner.borrow().unwrap()), 30.0);
        view.inner_shows.set(false);
        view.window.update();
        view.window.turn(30.0);
        assert_eq!(y(view.outer), 30.0);
    }

    #[test]
    fn a_wheel_whose_scroll_view_is_hidden_works_on_with_its_next_turn() {
        let hidden = RwSignal::new(false);
        let (mut window, inner, outer) =
            nested(|s| s.style(move |s| s.apply_if(hidden.get(), |s| s.hide())));
        window.turn(30.0);
        assert_eq!((y(inner), y(outer)), (30.0, 0.0));
        hidden.set(true);
        window.update();
        window.turn(30.0);
        assert_eq!(y(outer), 30.0);
    }

    #[test]
    fn a_listener_that_goes_is_left_out_of_a_swipe() {
        let mut parts = None;
        let mut window = Window::open(|| {
            let shows = RwSignal::new(true);
            let first = Stack::new().children(move || {
                shows.track();
                tall(100.0).on_event(listener::PointerWheel, |_, _| EventPropagation::Continue)
            });
            let content = Stack::vertical().children((first, tall(1000.0)));
            let page = Scroll::new(content).style(|s| s.size(200.0, 200.0));
            parts = Some((shows, page.view_id()));
            page
        });
        let (shows, page) = parts.unwrap();
        window.touch(ScrollPhase::Started, (0.0, 0.0));
        window.touch(ScrollPhase::Moved, (0.0, 30.0));
        shows.set(false);
        window.update();
        window.touch(ScrollPhase::Moved, (0.0, 30.0));
        assert_eq!(y(page), 60.0);
    }

    #[test]
    fn each_scroll_of_the_harness_is_a_gesture_of_its_own() {
        let (mut window, inner, outer) = nested(|s| s);
        window.harness.scroll_down(50.0, 50.0, 1000.0);
        window.harness.scroll_down(50.0, 50.0, 30.0);
        assert_eq!((y(inner), y(outer)), (200.0, 30.0));
        window.turn(30.0);
        assert_eq!(y(outer), 60.0);
        window.harness.scroll_lines(50.0, 20.0, 0.0, 10.0);
        assert_eq!(y(inner), 0.0);
    }

    // The axis.

    /// A window with a scroll view over content of 1000 by 1000, and its id.
    fn both_ways() -> (Window, ViewId) {
        let mut id = None;
        let window = Window::open(|| {
            let content = Empty::new().style(|s| s.size(1000.0, 1000.0).flex_shrink(0.0));
            let scroll = Scroll::new(content).style(|s| s.size(200.0, 200.0));
            id = Some(scroll.view_id());
            scroll
        });
        (window, id.unwrap())
    }

    /// Moves of one pixel at `degrees` from the axis down.
    fn slanted(degrees: f64, moves: usize) -> Vec<(f64, f64)> {
        let (x, y) = degrees.to_radians().sin_cos();
        vec![(x, y); moves]
    }

    #[test]
    fn a_swipe_near_an_axis_stays_on_it_and_a_slanted_one_goes_both_ways() {
        for (degrees, x, y) in [
            (0.0, false, true),
            (20.0, false, true),
            (35.0, true, true),
            (55.0, true, true),
            (70.0, true, false),
            (90.0, true, false),
        ] {
            let (mut window, id) = both_ways();
            let moves = slanted(degrees, 100);
            window.swipe(&moves);
            let went = id.child_translation();
            let right = |moves_on: bool, by: f64| if moves_on { by * 100.0 } else { 0.0 };
            let (dx, dy) = moves[0];
            assert!((went.x - right(x, dx)).abs() <= 0.5, "{degrees}: {went:?}");
            assert!((went.y - right(y, dy)).abs() <= 0.5, "{degrees}: {went:?}");
            // The lock ends with the swipe.
            window.swipe(&[(50.0, 0.0), (0.0, 50.0)]);
            let then = id.child_translation();
            assert_eq!(then.x - went.x, 50.0, "{degrees}: a second swipe");
        }
    }

    #[test]
    fn the_leading_axis_moves_from_the_first_pixel_and_the_other_gets_what_it_waited_for() {
        let (mut window, id) = both_ways();
        window.touch(ScrollPhase::Started, (0.0, 0.0));
        window.touch(ScrollPhase::Moved, (1.0, 2.0));
        assert_eq!(id.child_translation(), Vec2::new(0.0, 2.0));
        window.touch(ScrollPhase::Moved, (3.0, 3.0));
        assert_eq!(id.child_translation(), Vec2::new(0.0, 5.0));
        window.touch(ScrollPhase::Moved, (2.0, 2.0));
        assert_eq!(id.child_translation(), Vec2::new(6.0, 7.0), "9.2 pixels");
    }

    #[test]
    fn a_short_slanted_swipe_gets_what_waited_as_it_ends() {
        let (mut window, id) = both_ways();
        window.swipe(&[(2.0, 3.0)]);
        assert_eq!(id.child_translation(), Vec2::new(2.0, 3.0));
        window.swipe(&[(1.0, 3.0)]);
        assert_eq!(id.child_translation(), Vec2::new(2.0, 6.0), "near an axis");
    }

    #[test]
    fn the_system_s_momentum_stays_on_the_axis_and_a_wheel_is_on_none() {
        let (mut window, id) = both_ways();
        window.swipe(&slanted(10.0, 50));
        let before = id.child_translation();
        window.event(ScrollSource::Momentum, ScrollPhase::Started, (20.0, 40.0));
        let after = id.child_translation() - before;
        assert_eq!((after.x, after.y.round()), (0.0, 40.0));
        for _ in 0..10 {
            window.event(ScrollSource::Wheel, ScrollPhase::Moved, (1.0, 10.0));
        }
        assert_eq!(id.child_translation().x, 10.0);
    }

    // Momentum of floem's own.

    /// What a listener hears of momentum: the time since the fingers left, the phase and the way.
    type Heard = Rc<RefCell<Vec<(f64, ScrollPhase, f64)>>>;

    /// A window that makes momentum, with a listener under a scroll view over `height`.
    fn with_momentum(height: f64) -> (Window, ViewId, Heard) {
        let heard = Heard::default();
        let hear = heard.clone();
        let mut id = None;
        let window = Window::open(|| {
            let content = tall(height);
            let at = content.view_id();
            let start = at.now();
            let content = content.on_event_cont(listener::PointerWheel, move |_, wheel| {
                if wheel.source == ScrollSource::Momentum {
                    let time = (at.now() - start).as_secs_f64();
                    let by = wheel.scroll_delta(None, None).y;
                    hear.borrow_mut().push((time, wheel.phase, by));
                }
            });
            let scroll = Scroll::new(content).style(|s| s.size(100.0, 100.0));
            id = Some(scroll.view_id());
            scroll
        });
        window.harness.with_window(|w| w.makes_momentum = true);
        (window, id.unwrap(), heard)
    }

    /// A swipe of 200 ms down at `speed`, in pixels a second.
    fn swipe_at(window: &mut Window, speed: f64) {
        window.swipe(&[(0.0, speed / 100.0); 20]);
    }

    fn goes_on(window: &Window) -> bool {
        window
            .harness
            .with_window(|w| w.window_state.gestures.has_momentum())
    }

    #[test]
    fn momentum_goes_a_quarter_of_the_speed_and_slows_as_gtk_s_does() {
        let (mut window, id, heard) = with_momentum(5000.0);
        swipe_at(&mut window, 800.0);
        let lifted = 0.2;
        assert_eq!(y(id), 160.0);
        window.pass(Duration::from_secs(3));
        let heard = heard.take();
        let (first, rest) = heard.split_first().unwrap();
        assert_eq!((first.1, first.2), (ScrollPhase::Started, 0.0));
        let (last, middle) = rest.split_last().unwrap();
        assert!(
            middle
                .iter()
                .all(|(_, phase, _)| *phase == ScrollPhase::Moved)
        );
        let mut went = 0.0;
        for (time, _, by) in middle {
            went += by;
            let right = 800.0 / 4.0 * (1.0 - (-4.0 * (time - lifted)).exp());
            assert!((went - right).abs() < 1e-3, "{time}: {went} {right}");
        }
        // 0.5 of 200 is left after 1.498 s.
        assert_eq!(last.1, ScrollPhase::Ended);
        assert!((1.498..1.515).contains(&(last.0 - lifted)), "{last:?}");
        assert!((went + last.2 - 200.0).abs() < 1e-9);
        assert_eq!(y(id), 360.0);
        assert!(!window.harness.with_window(|w| w.next_tick().is_some()));
    }

    #[test]
    fn a_slow_swipe_one_that_rested_and_one_the_system_broke_off_have_no_momentum() {
        for (speed, goes) in [(49.0, false), (51.0, true)] {
            let (mut window, ..) = with_momentum(5000.0);
            swipe_at(&mut window, speed);
            assert_eq!(goes_on(&window), goes, "{speed}");
        }
        for (phase, rest, goes) in [
            (ScrollPhase::Ended, 0, true),
            (ScrollPhase::Ended, 100, false),
            (ScrollPhase::Cancelled, 0, false),
        ] {
            let (mut window, ..) = with_momentum(5000.0);
            window.touch(ScrollPhase::Started, (0.0, 0.0));
            for _ in 0..20 {
                window.pass(Duration::from_millis(10));
                window.touch(ScrollPhase::Moved, (0.0, 8.0));
            }
            window.pass(Duration::from_millis(rest));
            window.touch(phase, (0.0, 0.0));
            assert_eq!(goes_on(&window), goes, "{phase:?} after {rest} ms");
        }
    }

    #[test]
    fn a_system_with_momentum_of_its_own_gets_none_from_floem() {
        let (mut window, id, heard) = with_momentum(5000.0);
        window.harness.with_window(|w| w.makes_momentum = false);
        swipe_at(&mut window, 800.0);
        for phase in [ScrollPhase::Started, ScrollPhase::Moved, ScrollPhase::Ended] {
            window.event(ScrollSource::Momentum, phase, (0.0, 10.0));
        }
        window.pass(Duration::from_secs(1));
        assert_eq!((y(id), heard.borrow().len()), (190.0, 3));
        swipe_at(&mut window, 800.0);
        assert!(!goes_on(&window));
    }

    #[test]
    fn a_finger_a_press_a_key_and_a_wheel_end_momentum_and_a_listener_hears_that() {
        type End = fn(&mut Window);
        let ends: [(&str, End, bool); 5] = [
            ("nothing", |_| {}, false),
            (
                "a finger",
                |w| w.touch(ScrollPhase::Started, (0.0, 0.0)),
                true,
            ),
            (
                "a press",
                |w| {
                    w.harness.pointer_down(50.0, 50.0);
                },
                true,
            ),
            (
                "a key",
                |w| {
                    let key = Key::Character("a".into());
                    w.harness.key_down(key, Code::KeyA, Modifiers::empty());
                },
                true,
            ),
            ("a wheel", |w| w.turn(1.0), true),
        ];
        for (name, end, ended) in ends {
            let (mut window, _, heard) = with_momentum(5000.0);
            swipe_at(&mut window, 800.0);
            window.pass(FRAME * 5);
            end(&mut window);
            assert_eq!(goes_on(&window), !ended, "{name}");
            let last = heard.borrow().last().unwrap().1;
            assert_eq!(last == ScrollPhase::Ended, ended, "{name}");
        }
    }

    #[test]
    fn momentum_ends_at_the_end_of_its_scroll_view_and_with_its_path() {
        let (mut window, id, heard) = with_momentum(300.0);
        swipe_at(&mut window, 800.0);
        window.pass(Duration::from_millis(500));
        assert_eq!(y(id), 200.0);
        assert!(!goes_on(&window));
        assert_eq!(heard.borrow().last().unwrap().1, ScrollPhase::Ended);

        for lets_out in [true, false] {
            let (mut window, inner, outer) =
                nested(|s| s.scroll_style(move |s| s.propagate_pointer_wheel(lets_out)));
            window.harness.with_window(|w| w.makes_momentum = true);
            swipe_at(&mut window, 800.0);
            window.pass(Duration::from_secs(1));
            assert_eq!((y(inner), y(outer)), (200.0, 0.0), "it is not handed on");
            assert!(!goes_on(&window));
        }
        // One that cannot move at all, but keeps the wheel.
        let (mut window, inner, _) =
            nested(|s| s.scroll_style(|s| s.propagate_pointer_wheel(false)));
        window.harness.scroll_down(50.0, 50.0, 1000.0);
        window.harness.with_window(|w| w.makes_momentum = true);
        swipe_at(&mut window, 800.0);
        window.pass(FRAME * 3);
        assert_eq!((y(inner), goes_on(&window)), (200.0, false));

        let mut view = removable();
        let harness = &view.window.harness;
        harness.with_window(|w| w.makes_momentum = true);
        swipe_at(&mut view.window, 300.0);
        view.window.pass(FRAME * 3);
        assert!(goes_on(&view.window));
        view.inner_shows.set(false);
        view.window.update();
        view.window.pass(FRAME);
        assert_eq!((y(view.outer), goes_on(&view.window)), (0.0, false));
    }

    /// A view that takes the wheel by itself, as a terminal does, hears all of it.
    #[test]
    fn momentum_goes_to_a_listener_with_no_scroll_view() {
        let went = Rc::new(RefCell::new(0.0));
        let add = went.clone();
        let mut window = Window::open(|| {
            tall(100.0).on_event_stop(listener::PointerWheel, move |_, wheel| {
                *add.borrow_mut() += wheel.scroll_delta(None, None).y;
            })
        });
        window.harness.with_window(|w| w.makes_momentum = true);
        swipe_at(&mut window, 800.0);
        window.pass(Duration::from_secs(3));
        assert!((*went.borrow() - 360.0).abs() < 1e-6, "{}", went.borrow());
    }

    /// A swipe scrolls the row it began on out of a virtual list, which drops it.
    #[test]
    fn momentum_goes_on_when_a_virtual_list_drops_the_row_it_began_on() {
        let mut id = None;
        let mut window = Window::open(|| {
            let row = |row| Label::new(row).style(|s| s.size(100.0, 20.0));
            let rows = VirtualStack::with_view(|| 0..10_000_usize, row).item_size_fixed(|| 20.0);
            let scroll = Scroll::new(rows.style(|s| s.flex_col()));
            let scroll = scroll.style(|s| s.size(100.0, 100.0));
            id = Some(scroll.view_id());
            scroll
        });
        window.harness.with_window(|w| w.makes_momentum = true);
        swipe_at(&mut window, 800.0);
        for _ in 0..180 {
            window.pass(FRAME);
            window.update();
        }
        assert_eq!(y(id.unwrap()), 360.0);
    }

    /// An app that was busy gets a whole swipe at once, and the system tells no times.
    #[test]
    fn a_swipe_that_comes_all_at_once_does_not_fly() {
        let (mut window, id, _) = with_momentum(20_000.0);
        window.touch(ScrollPhase::Started, (0.0, 0.0));
        for _ in 0..6 {
            window.touch(ScrollPhase::Moved, (0.0, 12.0));
        }
        window.pass(Duration::from_millis(1));
        window.touch(ScrollPhase::Ended, (0.0, 0.0));
        window.pass(Duration::from_secs(5));
        // 72 pixels in the least time, 40 ms, are 1800 a second, and a quarter of that is 450.
        assert_eq!(y(id), 72.0 + 450.0);
    }

    #[test]
    fn momentum_ends_with_the_listener_it_went_to() {
        let mut shows = None;
        let mut window = Window::open(|| {
            let is_there = *shows.insert(RwSignal::new(true));
            Stack::new().children(move || {
                is_there.track();
                tall(100.0).on_event_stop(listener::PointerWheel, |_, _| {})
            })
        });
        window.harness.with_window(|w| w.makes_momentum = true);
        swipe_at(&mut window, 800.0);
        window.pass(FRAME * 3);
        assert!(goes_on(&window));
        shows.unwrap().set(false);
        window.update();
        window.pass(FRAME);
        assert!(!goes_on(&window));
    }
}
