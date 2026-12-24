//! The wheel event, and what a view does with one that was meant for another.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use floem::ElementId;
use floem::context::EventCx;
use floem::dpi::PhysicalPosition;
use floem::event::listener::{self, EventListenerTrait};
use floem::event::{
    EventCallbackConfig, EventPropagation, Phases, PointerWheelEvent, ScrollDelta, ScrollPhase,
    ScrollSource,
};
use floem::kurbo::{Point, Vec2};
use floem::prelude::*;
use floem::ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
use floem::views::TextEditor;
use floem_test::prelude::*;

type Log = Rc<RefCell<Vec<&'static str>>>;

const DOWN: ScrollDelta = ScrollDelta::LineDelta(0.0, -1.0);

/// Turns the wheel and lets its glide end.
fn turn(harness: &mut HeadlessHarness, x: f64, y: f64, delta: ScrollDelta) {
    harness.wheel(x, y, delta, ScrollPhase::Moved, ScrollSource::Wheel);
    harness.rebuild();
    harness.advance_clock(Duration::from_secs(1));
}

/// A box 50 by 50 that logs `name` for a wheel and gives back `answer`.
fn heard(name: &'static str, log: &Log, answer: EventPropagation) -> impl IntoView + use<> {
    let log = log.clone();
    Empty::new()
        .on_event(listener::PointerWheel, move |_, _| {
            log.borrow_mut().push(name);
            answer
        })
        .style(|s| s.size(50.0, 50.0))
}

#[test]
fn a_listener_gets_the_wheel_as_the_harness_sends_it() {
    let seen = Rc::new(RefCell::new(None::<PointerWheelEvent>));
    let see = seen.clone();
    let mut harness = HeadlessHarness::open(
        |_| {
            let inner = Empty::new()
                .on_event_stop(listener::PointerWheel, move |_, wheel| {
                    *see.borrow_mut() = Some(wheel.clone());
                })
                .style(|s| s.size(50.0, 50.0));
            Stack::new().children(inner).style(|s| s.padding(20.0))
        },
        (100.0, 100.0),
    );
    harness.settle().unwrap();
    let page = ScrollDelta::PageDelta(0.0, -1.0);
    harness.wheel(
        30.0,
        45.0,
        page,
        ScrollPhase::Started,
        ScrollSource::Touchpad,
    );
    let wheel = seen.take().expect("a wheel event");
    assert_eq!(wheel.delta, page);
    assert_eq!(wheel.phase, ScrollPhase::Started);
    assert_eq!(wheel.source, ScrollSource::Touchpad);
    assert_eq!(wheel.state.logical_point(), Point::new(10.0, 25.0));

    let shift = Key::Named(NamedKey::Shift);
    harness.key_down(shift, Code::ShiftLeft, Modifiers::SHIFT);
    harness.wheel(30.0, 45.0, DOWN, ScrollPhase::Moved, ScrollSource::Wheel);
    let wheel = seen.take().expect("a wheel event");
    assert_eq!(wheel.delta, ScrollDelta::LineDelta(-1.0, 0.0));
    assert_eq!(wheel.scroll_delta(None, None), Vec2::new(40.0, 0.0));
}

#[test]
fn any_pointer_neither_hears_a_wheel_nor_keeps_it_away() {
    let log = Log::default();
    let (wheel, any) = (log.clone(), log.clone());
    let mut id = None;
    let mut harness = HeadlessHarness::open(
        |_| {
            let view = Empty::new()
                .on_event_cont(listener::PointerWheel, move |_, _| {
                    wheel.borrow_mut().push("wheel");
                })
                .on_event_cont(listener::AnyPointer, move |_, event| {
                    if !matches!(event, PointerEvent::Move(_) | PointerEvent::Enter(_)) {
                        any.borrow_mut().push("any");
                    }
                })
                .style(|s| s.size(50.0, 50.0));
            id = Some(view.view_id());
            view
        },
        (100.0, 100.0),
    );
    harness.settle().unwrap();
    turn(&mut harness, 10.0, 10.0, DOWN);
    assert_eq!(log.take(), ["wheel"]);
    let any_pointer = listener::AnyPointer::listener_key();
    id.unwrap().disable_default_event(any_pointer);
    turn(&mut harness, 10.0, 10.0, DOWN);
    assert_eq!(log.take(), ["wheel"], "with every pointer event disabled");
}

/// A bar beside a `Scroll` of 100 by 100 over 400, in a `Scroll` over 1000. The bar hands the
/// wheel to the inner one.
struct Beside {
    harness: HeadlessHarness,
    inner: ViewId,
    outer: ViewId,
    points: Rc<Cell<Option<Point>>>,
}

fn beside() -> Beside {
    let points = Rc::new(Cell::new(None));
    let see = points.clone();
    let mut ids = None;
    let mut harness = HeadlessHarness::open(
        |_| {
            let tall = Empty::new().style(|s| s.size(100.0, 400.0).flex_shrink(0.0));
            let inner = Scroll::new(tall)
                .on_event_cont(listener::PointerWheel, move |_, wheel| {
                    see.set(Some(wheel.state.logical_point()));
                })
                .style(|s| s.size(100.0, 100.0).flex_shrink(0.0));
            let inner_id = inner.view_id();
            let bar = Empty::new()
                .on_event(listener::PointerWheel, move |cx, _| cx.pass_to(inner_id))
                .style(|s| s.size(30.0, 100.0));
            let row = Stack::horizontal().children((bar, inner));
            let rest = Empty::new().style(|s| s.size(100.0, 900.0).flex_shrink(0.0));
            let outer = Scroll::new(Stack::vertical().children((row, rest)))
                .style(|s| s.size(200.0, 200.0));
            ids = Some((inner_id, outer.view_id()));
            outer
        },
        (200.0, 200.0),
    );
    harness.settle().unwrap();
    let (inner, outer) = ids.unwrap();
    Beside {
        harness,
        inner,
        outer,
        points,
    }
}

impl Beside {
    fn offsets(&self) -> [f64; 2] {
        [self.inner, self.outer].map(|id| id.child_translation().y)
    }
}

#[test]
fn a_wheel_passed_to_a_scroll_moves_it_and_at_its_end_the_view_around() {
    let mut window = beside();
    turn(&mut window.harness, 10.0, 20.0, DOWN);
    assert_eq!(window.offsets(), [40.0, 0.0]);
    let at = window.points.get();
    assert_eq!(at, Some(Point::new(-20.0, 20.0)), "in its own coordinates");
    let far = ScrollDelta::LineDelta(0.0, -10.0);
    turn(&mut window.harness, 10.0, 20.0, far);
    assert_eq!(window.offsets(), [300.0, 0.0]);
    turn(&mut window.harness, 10.0, 20.0, DOWN);
    assert_eq!(
        window.offsets(),
        [300.0, 40.0],
        "the inner one is at its end"
    );
}

#[test]
fn a_disabled_or_removed_view_lets_what_is_passed_to_it_go_on() {
    let mut window = beside();
    window
        .inner
        .disable_default_event(listener::PointerWheel::listener_key());
    turn(&mut window.harness, 10.0, 20.0, DOWN);
    assert_eq!(window.offsets(), [0.0, 40.0]);

    let removed = ViewId::new();
    removed.remove();
    for elsewhere in [removed, ViewId::new()] {
        let answer = Rc::new(Cell::new(None));
        let see = answer.clone();
        let bar = move || {
            Empty::new()
                .on_event_cont(listener::PointerWheel, move |cx, _| {
                    see.set(Some(cx.pass_to(elsewhere)));
                })
                .style(|s| s.size(50.0, 50.0))
        };
        let mut harness = HeadlessHarness::open(|_| bar(), (100.0, 100.0));
        harness.settle().unwrap();
        turn(&mut harness, 10.0, 10.0, DOWN);
        assert_eq!(answer.get(), Some(EventPropagation::Continue));
    }
}

#[test]
fn a_view_of_another_window_is_not_passed_an_event() {
    let log = Log::default();
    let mut elsewhere = None;
    let mut other = HeadlessHarness::open(
        |_| {
            let view = heard("the other window's", &log, EventPropagation::Stop).into_any();
            elsewhere = Some(view.view_id());
            view
        },
        (100.0, 100.0),
    );
    other.settle().unwrap();
    let elsewhere = elsewhere.unwrap();
    let answer = Rc::new(Cell::new(None));
    let see = answer.clone();
    let mut harness = HeadlessHarness::open(
        |_| {
            Empty::new()
                .on_event_cont(listener::PointerWheel, move |cx, _| {
                    see.set(Some(cx.pass_to(elsewhere)));
                })
                .style(|s| s.size(50.0, 50.0))
        },
        (100.0, 100.0),
    );
    harness.settle().unwrap();
    turn(&mut harness, 10.0, 10.0, DOWN);
    assert_eq!(answer.get(), Some(EventPropagation::Continue));
    assert_eq!(log.take(), [""; 0]);
    turn(&mut other, 10.0, 10.0, DOWN);
    assert_eq!(log.take(), ["the other window's"], "it hears its own");
}

#[test]
fn a_wheel_goes_to_the_view_that_has_captured_the_pointer() {
    let log = Log::default();
    let mut harness = HeadlessHarness::open(
        |_| {
            let hear = log.clone();
            let captor = Empty::new()
                .on_event_cont(listener::PointerDown, |cx, press| {
                    cx.request_pointer_capture(press.pointer.pointer_id.unwrap());
                })
                .on_event_stop(listener::PointerWheel, move |_, _| {
                    hear.borrow_mut().push("captor")
                })
                .style(|s| s.size(50.0, 50.0));
            let under = heard("under", &log, EventPropagation::Stop);
            Stack::horizontal().children((captor.into_any(), under.into_any()))
        },
        (100.0, 100.0),
    );
    harness.settle().unwrap();
    harness.pointer_down(10.0, 10.0);
    turn(&mut harness, 70.0, 10.0, DOWN);
    let while_captured = log.take();
    harness.pointer_up(70.0, 10.0);
    turn(&mut harness, 70.0, 10.0, DOWN);
    assert_eq!(
        (while_captured, log.take()),
        (vec!["captor"], vec!["under"])
    );
}

/// Boxes side by side, 50 wide, each of which logs its name and passes the wheel on to `to`.
fn passing(names: &'static [(&'static str, &'static [usize])], log: &Log) -> HeadlessHarness {
    let mut harness = HeadlessHarness::open(
        |_| {
            let ids = Rc::new(RefCell::new(Vec::new()));
            let boxes: Vec<_> = names
                .iter()
                .map(|(name, to)| {
                    let (made, log) = (ids.clone(), log.clone());
                    let view = Empty::new()
                        .on_event(listener::PointerWheel, move |cx, _| {
                            log.borrow_mut().push(name);
                            let stops = to
                                .iter()
                                .any(|to| cx.pass_to(made.borrow()[*to]) == EventPropagation::Stop);
                            if stops {
                                EventPropagation::Stop
                            } else {
                                EventPropagation::Continue
                            }
                        })
                        .style(|s| s.size(50.0, 50.0));
                    ids.borrow_mut().push(view.view_id());
                    view
                })
                .collect();
            Stack::horizontal().children(boxes)
        },
        (200.0, 100.0),
    );
    harness.settle().unwrap();
    harness
}

#[test]
fn a_view_gets_an_event_once_however_it_is_passed() {
    type Boxes = &'static [(&'static str, &'static [usize])];
    let log = Log::default();
    let cases: [(Boxes, &[&str]); 4] = [
        (&[("self", &[0])], &["self"]),
        (&[("a", &[1]), ("b", &[0])], &["a", "b"]),
        (
            &[("a", &[1]), ("b", &[2]), ("c", &[0, 1])],
            &["a", "b", "c"],
        ),
        (
            &[("a", &[1, 1, 2]), ("b", &[]), ("c", &[1])],
            &["a", "b", "c"],
        ),
    ];
    for (names, expected) in cases {
        let mut harness = passing(names, &log);
        turn(&mut harness, 10.0, 10.0, DOWN);
        assert_eq!(log.take(), expected, "{names:?}");
    }
}

#[test]
fn the_view_around_does_not_get_again_what_was_passed_to_it() {
    let log = Log::default();
    let mut harness = HeadlessHarness::open(
        |_| {
            let note = |name| {
                let log = log.clone();
                move || log.borrow_mut().push(name)
            };
            let (inner, outer) = (note("inner"), note("outer"));
            let around = Rc::new(Cell::new(None));
            let to = around.clone();
            let child = Empty::new()
                .on_event(listener::PointerWheel, move |cx, _| {
                    inner();
                    cx.pass_to(to.get().unwrap())
                })
                .style(|s| s.size(50.0, 50.0));
            let view = Stack::new()
                .children(child)
                .on_event_cont(listener::PointerWheel, move |_, _| outer());
            around.set(Some(view.view_id()));
            view
        },
        (100.0, 100.0),
    );
    harness.settle().unwrap();
    turn(&mut harness, 10.0, 10.0, DOWN);
    assert_eq!(log.take(), ["inner", "outer"]);
}

/// A box in a view around it. `pass` runs in the listener of the view around, with the ids of both,
/// in `phases`.
fn around(
    log: &Log,
    phases: Phases,
    pass: impl Fn(&mut EventCx, [ViewId; 2]) + 'static,
) -> HeadlessHarness {
    let mut harness = HeadlessHarness::open(
        |_| {
            let child = heard("inner", log, EventPropagation::Continue).into_any();
            let inner = child.view_id();
            let view = Stack::new().children(child);
            let outer = view.view_id();
            let log = log.clone();
            let config = EventCallbackConfig { phases };
            view.on_event_with_config(listener::PointerWheel, config, move |cx, _| {
                log.borrow_mut().push("outer");
                pass(cx, [inner, outer]);
                EventPropagation::Continue
            })
        },
        (100.0, 100.0),
    );
    harness.settle().unwrap();
    harness
}

#[test]
fn a_view_that_had_the_event_does_not_get_it_from_the_one_around() {
    let log = Log::default();
    let mut harness = around(&log, Phases::BUBBLE, |cx, [inner, _]| {
        cx.pass_to(inner);
    });
    turn(&mut harness, 10.0, 10.0, DOWN);
    assert_eq!(log.take(), ["inner", "outer"]);
}

#[test]
fn a_view_that_passes_to_itself_on_the_way_down_is_not_entered_again() {
    let log = Log::default();
    let mut harness = around(&log, Phases::STANDARD, |cx, [_, outer]| {
        cx.pass_to(outer);
    });
    turn(&mut harness, 10.0, 10.0, DOWN);
    assert_eq!(log.take(), ["outer", "inner", "outer"], "down, then up");
}

/// A view with a part that takes the keys, which passes a key from there to `to`.
struct Parts {
    id: ViewId,
    part: ElementId,
    to: Rc<Cell<Option<ViewId>>>,
    log: Log,
}

impl View for Parts {
    fn id(&self) -> ViewId {
        self.id
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        if listener::KeyDown::extract(&cx.event).is_some() {
            if cx.target == self.part {
                self.log.borrow_mut().push("part");
                return cx.pass_to(self.to.get().unwrap());
            }
            self.log.borrow_mut().push("view");
        }
        EventPropagation::Continue
    }
}

/// Who passes a key on the part of a [`Parts`] to that view.
#[derive(Clone, Copy, PartialEq)]
enum From {
    /// The part itself.
    Part,
    /// A view beside it, which got it from the part.
    Beside,
    /// The view around it, on the key's way down.
    Above,
}

/// Who hears a key on the part of a [`Parts`], in order.
fn key_on_a_part(from: From) -> Vec<&'static str> {
    let log = Log::default();
    let mut focus = None;
    let mut harness = HeadlessHarness::open(
        |_| {
            let id = ViewId::new();
            let part = id.create_child_element_id(1);
            focus = Some((id, part));
            let to = Rc::new(Cell::new(None));
            let parts = Parts {
                id,
                part,
                to: to.clone(),
                log: log.clone(),
            };
            let (beside, above) = (log.clone(), log.clone());
            let other = Empty::new().on_event(listener::KeyDown, move |cx, _| {
                beside.borrow_mut().push("beside");
                cx.pass_to(id)
            });
            let is_from_part = from == From::Part;
            to.set(Some(if is_from_part { id } else { other.view_id() }));
            let config = EventCallbackConfig {
                phases: Phases::CAPTURE,
            };
            let view = Stack::new().children((parts, other));
            view.on_event_with_config(listener::KeyDown, config, move |cx, _| {
                if from == From::Above {
                    above.borrow_mut().push("above");
                    cx.pass_to(id);
                }
                EventPropagation::Continue
            })
        },
        (100.0, 100.0),
    );
    let (id, part) = focus.unwrap();
    id.set_keyboard_navigable_for_element(part, true);
    harness.settle().unwrap();
    harness.key_down(Key::Named(NamedKey::Tab), Code::Tab, Modifiers::empty());
    log.take();
    harness.key_down(Key::Character("a".into()), Code::KeyA, Modifiers::empty());
    log.take()
}

#[test]
fn a_view_that_passes_to_itself_from_a_part_of_it_is_not_entered_again() {
    assert_eq!(key_on_a_part(From::Part), ["part", "view"]);
}

#[test]
fn a_view_is_not_entered_again_from_the_one_a_part_of_it_passed_to() {
    assert_eq!(key_on_a_part(From::Beside), ["part", "beside", "view"]);
}

#[test]
fn a_view_that_was_passed_an_event_does_not_get_it_again_at_a_part_of_it() {
    assert_eq!(key_on_a_part(From::Above), ["above", "view"]);
}

#[test]
fn a_press_and_a_release_passed_to_a_button_are_heard_and_make_no_click() {
    let log = Log::default();
    let mut id = None;
    let mut harness = HeadlessHarness::open(
        |_| {
            let (down, clicked) = (log.clone(), log.clone());
            let button = Button::new()
                .children("press")
                .on_event_cont(listener::PointerDown, move |_, _| {
                    down.borrow_mut().push("down");
                })
                .on_click(move |_| clicked.borrow_mut().push("click"));
            let to = button.view_id();
            id = Some(to);
            let bar = Empty::new()
                .on_event(listener::PointerDown, move |cx, _| cx.pass_to(to))
                .on_event(listener::PointerUp, move |cx, _| cx.pass_to(to))
                .style(|s| s.size(50.0, 50.0));
            Stack::horizontal().children((bar, button))
        },
        (200.0, 100.0),
    );
    harness.settle().unwrap();
    harness.click(10.0, 10.0);
    assert_eq!(log.take(), ["down"]);
    assert!(!harness.is_focused(id.unwrap()));
}

#[test]
fn a_second_pass_gets_the_first_ones_answer() {
    for answer in [EventPropagation::Stop, EventPropagation::Continue] {
        let log = Log::default();
        let answers = Rc::new(RefCell::new(Vec::new()));
        let see = answers.clone();
        let mut harness = HeadlessHarness::open(
            |_| {
                let target = heard("target", &log, answer).into_any();
                let id = target.view_id();
                let bar = Empty::new()
                    .on_event(listener::PointerWheel, move |cx, _| {
                        see.borrow_mut().extend([cx.pass_to(id), cx.pass_to(id)]);
                        answer
                    })
                    .style(|s| s.size(50.0, 50.0));
                Stack::horizontal().children((bar, target))
            },
            (100.0, 100.0),
        );
        harness.settle().unwrap();
        turn(&mut harness, 10.0, 10.0, DOWN);
        assert_eq!(log.take(), ["target"]);
        assert_eq!(answers.take(), [answer, answer]);
    }
}

/// How far the text of an editor and the view around it are scrolled after each wheel in turn, at
/// `x`, and in each of the first frames of the first one.
fn editor_offsets(x: f64, wheels: &[ScrollDelta]) -> (Vec<[f64; 2]>, Vec<f64>) {
    let lines: String = (0..60).map(|line| format!("line {line}\n")).collect();
    let mut parts = None;
    let mut harness = HeadlessHarness::open(
        |_| {
            let text = TextEditor::new(lines).style(|s| s.size(300.0, 200.0).flex_shrink(0.0));
            let editor = text.editor().clone();
            let rest = Empty::new().style(|s| s.size(100.0, 900.0).flex_shrink(0.0));
            let outer = Scroll::new(Stack::vertical().children((text, rest)))
                .style(|s| s.size(300.0, 300.0));
            parts = Some((editor, outer.view_id()));
            outer
        },
        (300.0, 300.0),
    );
    // An editor always has an update pending, so it does not settle.
    let update = |harness: &mut HeadlessHarness| (0..4).for_each(|_| harness.rebuild());
    update(&mut harness);
    let (editor, outer) = parts.unwrap();
    let text = editor.editor_view_id.get_untracked().unwrap();
    let scroll = text.parent().unwrap();
    let (phase, source) = (ScrollPhase::Moved, ScrollSource::Wheel);
    harness.wheel(x, 50.0, wheels[0], phase, source);
    let frames = (0..20).map(|_| {
        harness.advance_clock(Duration::from_micros(16_667));
        scroll.child_translation().y
    });
    let frames = frames.collect();
    let mut offsets = vec![[scroll, outer].map(|id| id.child_translation().y)];
    offsets.extend(wheels[1..].iter().map(|delta| {
        turn(&mut harness, x, 50.0, *delta);
        update(&mut harness);
        [scroll, outer].map(|id| id.child_translation().y)
    }));
    (offsets, frames)
}

#[test]
fn the_wheel_over_an_editors_gutter_does_what_it_does_over_its_text() {
    let pixels = |y| ScrollDelta::PixelDelta(PhysicalPosition::new(0.0, y));
    let wheels = [
        DOWN,
        pixels(-25.0),
        ScrollDelta::PageDelta(0.0, -1.0),
        pixels(10.0),
        ScrollDelta::PageDelta(0.0, -100.0),
        DOWN,
        pixels(-7.0),
    ];
    let (text, frames) = editor_offsets(150.0, &wheels);
    assert!(frames[0] > 0.0 && frames[0] < 40.0, "it glides: {frames:?}");
    assert_eq!(
        text[..4],
        [[40.0, 0.0], [65.0, 0.0], [265.0, 0.0], [255.0, 0.0]]
    );
    let end = text[4][0];
    assert!(end > 300.0, "{text:?}");
    assert_eq!(
        text[5..],
        [[end, 40.0], [end, 47.0]],
        "the view around moves"
    );
    assert_eq!(editor_offsets(5.0, &wheels), (text, frames));
}
