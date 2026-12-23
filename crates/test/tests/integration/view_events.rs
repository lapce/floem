//! The events floem tells a view about itself, and an app's own events.

use std::cell::RefCell;
use std::rc::Rc;

use floem::accesskit::{Action, ActionRequest, TreeId};
use floem::custom_event;
use floem::event::listener::{self, EventListenerTrait};
use floem::event::{
    AccessibilityAction, CustomEvent, DragEvent, DragSourceEvent, DragTargetEvent, Event,
    EventCallbackConfig, EventPropagation, FiredBy, LayoutChanged, Phases, RouteKind, ScrollTo,
    TextOverflowChanged, VisualChanged,
};
use floem::kurbo::{Point, Rect, Size};
use floem::prelude::*;
use floem::unit::Pct;
use floem_test::prelude::*;

type Log<T> = Rc<RefCell<Vec<(&'static str, T)>>>;

/// `view` with `listener` in every form there is.
fn heard<
    V: IntoView,
    L: EventListenerTrait<EventData = E> + FiredBy<V::Intermediate>,
    E: Clone + 'static,
>(
    view: V,
    listener: L,
    log: &Log<E>,
) -> V::Intermediate {
    let log = |form: &'static str| {
        let log = log.clone();
        move |event: &E| log.borrow_mut().push((form, event.clone()))
    };
    let config = EventCallbackConfig::default();
    let [a, b, c] = [log("on_event"), log("cont"), log("stop")];
    let d = log("config");
    // A stop does not keep the event from the view's other listeners.
    view.on_event(listener, move |_, event| {
        a(event);
        EventPropagation::Continue
    })
    .on_event_cont(listener, move |_, event| b(event))
    .on_event_stop(listener, move |_, event| c(event))
    .on_event_with_config(listener, config, move |_, event| {
        d(event);
        EventPropagation::Continue
    })
}

/// What every form heard, which has to be the same.
#[track_caller]
fn all_heard<E: std::fmt::Debug>(log: &Log<E>) -> E {
    let mut log = log.take();
    let forms: Vec<_> = log.iter().map(|(form, _)| *form).collect();
    let all = ["on_event", "cont", "stop", "config"];
    assert_eq!(forms, all, "{log:?}");
    let said: Vec<_> = log.iter().map(|(_, event)| format!("{event:?}")).collect();
    assert!(said.iter().all(|event| *event == said[0]), "{said:?}");
    log.pop().unwrap().1
}

/// Checks that `$event::listener()` is `listener::$event`, and gives both listeners' logs.
macro_rules! both_ways {
    ($event:ident, $view:expr) => {{
        assert_eq!($event::listener_key(), listener::$event::listener_key());
        let (named, own) = (Log::<$event>::default(), Log::<$event>::default());
        let view = heard($view, listener::$event, &named);
        (heard(view, $event::listener(), &own), named, own)
    }};
}

#[test]
fn a_change_of_size_and_a_move_are_told_to_the_view() {
    let root = TestRoot::new();
    let (width, moved) = (RwSignal::new(20.0), RwSignal::new(0.0));
    let view = Empty::new().style(move |s| s.size(width.get(), 10.0).translate_x(moved.get()));
    let (view, layout, layout_own) = both_ways!(LayoutChanged, view);
    let (view, visual, visual_own) = both_ways!(VisualChanged, view);
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.settle().unwrap();
    for log in [&layout, &layout_own] {
        log.borrow_mut().clear();
    }
    width.set(30.0);
    harness.settle().unwrap();
    for log in [&layout, &layout_own] {
        assert_eq!(all_heard(log).new_box.size(), Size::new(30.0, 10.0));
    }
    for log in [&visual, &visual_own] {
        log.borrow_mut().clear();
    }
    moved.set(7.0);
    harness.settle().unwrap();
    for log in [&visual, &visual_own] {
        assert_eq!(all_heard(log).visual_window_origin(), Point::new(7.0, 0.0));
    }
}

#[test]
fn a_view_asking_to_be_scrolled_to_tells_those_above_it() {
    let root = TestRoot::new();
    let child = Empty::new().style(|s| s.size(10.0, 10.0));
    let id = child.view_id();
    let (view, named, own) = both_ways!(ScrollTo, Stack::new().children(child));
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.settle().unwrap();
    id.scroll_to(None);
    harness.settle().unwrap();
    for log in [&named, &own] {
        assert_eq!(all_heard(log).id, id.get_element_id());
    }
}

#[test]
fn text_that_no_longer_fits_tells_its_view() {
    let root = TestRoot::new();
    let width = RwSignal::new(500.0);
    let label = Label::new("Text that takes some room")
        .style(move |s| s.width(width.get()).text_ellipsis());
    let (view, named, own) = both_ways!(TextOverflowChanged, label);
    let mut harness = HeadlessHarness::new_with_size(root, view, 600.0, 100.0);
    harness.settle().unwrap();
    named.borrow_mut().clear();
    own.borrow_mut().clear();
    width.set(20.0);
    harness.settle().unwrap();
    for log in [&named, &own] {
        assert!(all_heard(log).is_overflowing);
    }
}

#[test]
fn what_assistive_technology_asks_reaches_the_view() {
    let root = TestRoot::new();
    let view = Empty::new().style(|s| s.size(10.0, 10.0));
    let id = view.view_id();
    let (view, named, own) = both_ways!(AccessibilityAction, view);
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    let request = ActionRequest {
        action: Action::Expand,
        target_tree: TreeId::ROOT,
        target_node: id.accesskit_id(),
        data: None,
    };
    assert!(floem::accessibility::perform_action(id, request));
    harness.settle().unwrap();
    for log in [&named, &own] {
        assert_eq!(all_heard(log).request.action, Action::Expand);
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Saved(&'static str);
custom_event!(Saved);

#[derive(Clone, Debug, PartialEq)]
struct Picked<T: Clone + 'static> {
    value: T,
}
custom_event!(Picked<T>);

#[derive(Clone, Debug, PartialEq)]
struct Paired<K, V>(K, V);
custom_event!(Paired<K, V>);

/// What a library's crate would make public.
pub mod library {
    use super::*;

    #[derive(Clone, Debug)]
    pub struct Pinned {
        pub at: Point,
        pub allowed: bool,
    }
    custom_event!(
        Pinned,
        Point,
        |pinned| &pinned.at,
        transform = |pinned, by| pinned.at = by * pinned.at,
        allow_disabled = |pinned| pinned.allowed,
        debug_fmt = |pinned, f| write!(f, "pinned at {}", pinned.at)
    );
}
use library::Pinned;

fn tell(id: ViewId, event: impl CustomEvent) {
    let target = id.get_element_id();
    id.route_event(
        Event::new_custom(event),
        RouteKind::Directed {
            target,
            phases: Phases::TARGET,
        },
    );
}

#[test]
fn an_apps_own_events_reach_the_listeners_of_their_type_alone() {
    let root = TestRoot::new();
    let log = Rc::new(RefCell::new(Vec::new()));
    let hear = |what: &'static str| {
        let log = log.clone();
        move |event: &dyn std::fmt::Debug| log.borrow_mut().push(format!("{what} {event:?}"))
    };
    let [saved, number, text, pair, other_pair] = [
        hear("saved"),
        hear("number"),
        hear("text"),
        hear("pair"),
        hear("other pair"),
    ];
    let pinned = hear("pinned");
    let view = Empty::new()
        .on_event_stop(Saved::listener(), move |_, event: &Saved| saved(event))
        .on_event_stop(Picked::<i32>::listener(), move |_, event| number(event))
        .on_event_stop(Picked::<&str>::listener(), move |_, event| text(event))
        .on_event_stop(Paired::<u8, char>::listener(), move |_, event| pair(event))
        .on_event_stop(Paired::<char, u8>::listener(), move |_, event| {
            other_pair(event)
        })
        .on_event_stop(Pinned::listener(), move |_, at: &Point| pinned(at))
        .style(|s| s.absolute().inset_left(10.0).inset_top(20.0).size(5.0, 5.0));
    let id = view.view_id();
    let view = Stack::new().children(view).style(|s| s.size_full());
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.settle().unwrap();
    tell(id, Saved("a.txt"));
    tell(id, Picked { value: 7 });
    tell(id, Picked { value: "seven" });
    tell(id, Paired(1_u8, 'x'));
    let at = Point::new(12.0, 23.0);
    tell(id, Pinned { at, allowed: true });
    harness.settle().unwrap();
    let expected = [
        "saved Saved(\"a.txt\")",
        "number Picked { value: 7 }",
        "text Picked { value: \"seven\" }",
        "pair Paired(1, 'x')",
        "pinned (2.0, 3.0)",
    ];
    assert_eq!(log.take(), expected);
}

#[test]
fn a_disabled_view_hears_the_events_that_allow_it() {
    let root = TestRoot::new();
    let heard = Rc::new(RefCell::new(Vec::new()));
    let (saved, pinned) = (heard.clone(), heard.clone());
    let own = Rc::new(RefCell::new(Vec::new()));
    let (laid_out, shown) = (own.clone(), own.clone());
    let view = Empty::new()
        .on_event_stop(listener::LayoutChanged, move |_, _| {
            laid_out.borrow_mut().push("laid out")
        })
        .on_event_stop(listener::VisualChanged, move |_, _| {
            shown.borrow_mut().push("shown")
        })
        .on_event_stop(Saved::listener(), move |_, _| {
            saved.borrow_mut().push("saved")
        })
        .on_event_stop(Pinned::listener(), move |_, _| {
            pinned.borrow_mut().push("pinned")
        })
        .style(|s| s.size(5.0, 5.0).set_disabled(true));
    let id = view.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.settle().unwrap();
    own.borrow_mut().sort();
    assert_eq!(*own.borrow(), ["laid out", "shown"]);
    let at = Point::ZERO;
    tell(id, Saved("a.txt"));
    tell(id, Pinned { at, allowed: false });
    harness.settle().unwrap();
    assert!(heard.borrow().is_empty());
    tell(id, Pinned { at, allowed: true });
    harness.settle().unwrap();
    assert_eq!(*heard.borrow(), ["pinned"]);
}

#[test]
fn an_event_of_an_app_is_told_from_the_others_and_prints_what_it_says() {
    let at = Point::new(1.0, 2.0);
    let pinned = Event::new_custom(Pinned { at, allowed: true });
    assert_eq!(Pinned::extract(&pinned), Some(&at));
    assert_eq!(Saved::extract(&pinned), None);
    let pinned_key = Pinned::listener_key();
    let part = pinned_key.extract(&pinned).unwrap();
    assert_eq!(part.downcast_ref(), Some(&at));
    assert!(Saved::listener_key().extract(&pinned).is_none());
    assert!(
        format!("{pinned:?}").contains("pinned at (1, 2)"),
        "{pinned:?}"
    );
    let picked = Event::new_custom(Picked { value: 7 });
    assert_eq!(Picked::<i32>::extract(&picked), Some(&Picked { value: 7 }));
    assert_eq!(Picked::<u32>::extract(&picked), None);
    assert!(format!("{picked:?}").contains("Picked<i32>"), "{picked:?}");
    assert_ne!(Picked::<i32>::listener_key(), Picked::<u32>::listener_key());
}

/// Every way a view's box or its place in the window changes, and which event tells of each.
#[test]
fn a_layout_event_is_of_the_views_own_box_and_a_visual_one_of_where_it_shows() {
    let root = TestRoot::new();
    let number = || RwSignal::new(0.0);
    let (size, place, padding) = (number(), number(), number());
    let (own_move, own_scale, own_turn) = (number(), number(), number());
    let (move_above, scale_above, turn_above) = (number(), number(), number());
    let above = number();

    let (layouts, visuals) = (Log::<LayoutChanged>::default(), Log::default());
    let (hear_layout, hear_visual) = (layouts.clone(), visuals.clone());
    let changed = |x: f64| Pct(100.0 + x);
    let watched = Empty::new()
        .style(move |s| {
            s.size(40.0 + size.get(), 40.0)
                .padding(padding.get())
                .translate_x(own_move.get())
                .scale(changed(own_scale.get()))
                .rotate(own_turn.get().deg())
        })
        .on_event_cont(listener::LayoutChanged, move |_, event| {
            hear_layout.borrow_mut().push(("", *event))
        })
        .on_event_cont(listener::VisualChanged, move |_, event| {
            hear_visual.borrow_mut().push(("", *event))
        });
    let spacer = |height: RwSignal<f64>| Empty::new().style(move |s| s.height(height.get()));
    let parent = Stack::vertical()
        .children((spacer(place), watched))
        .style(move |s| {
            s.items_start()
                .size(200.0, 200.0)
                .flex_shrink(0.0_f32)
                .translate_x(move_above.get())
                .scale(changed(scale_above.get()))
                .rotate(turn_above.get().deg())
        });
    let end = Empty::new().style(|s| s.size(10.0, 1000.0).flex_shrink(0.0_f32));
    let column = Stack::vertical().children((spacer(above), parent, end));

    let view = Scroll::new(column).style(|s| s.size_full());
    let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
    harness.settle().unwrap();
    let heard = || (layouts.take(), visuals.take().len());
    let (first, shown) = heard();
    assert_eq!(first.len(), 1, "the first layout: {first:?}");
    assert_eq!(first[0].1.new_box, Rect::new(0.0, 0.0, 40.0, 40.0));
    assert_eq!(shown, 1, "the first layout");

    let boxes = |x0, y0, x1, y1, inset: f64| {
        let new_box = Rect::new(x0, y0, x1, y1);
        Some((new_box, new_box.inset(-inset)))
    };
    let steps = [
        ("a size", size, boxes(0.0, 0.0, 45.0, 40.0, 0.0), 1),
        (
            "a place in the parent",
            place,
            boxes(0.0, 5.0, 45.0, 45.0, 0.0),
            1,
        ),
        ("a padding", padding, boxes(0.0, 5.0, 45.0, 45.0, 5.0), 0),
        ("a translate", own_move, None, 1),
        ("a scale", own_scale, None, 1),
        ("a rotation", own_turn, None, 1),
        ("a parent's translate", move_above, None, 1),
        ("a parent's scale", scale_above, None, 1),
        ("a parent's rotation", turn_above, None, 1),
        ("a parent that moves", above, None, 1),
    ];
    for (what, value, own_box, visual) in steps {
        value.set(5.0);
        harness.settle().unwrap();
        let (layout, shown) = heard();
        let told: Vec<_> = layout
            .iter()
            .map(|(_, event)| (event.new_box, event.new_content_box))
            .collect();
        assert_eq!(told, Vec::from_iter(own_box), "{what}");
        assert_eq!(shown, visual, "{what}: VisualChanged");
    }
    harness.scroll_down(150.0, 150.0, 40.0);
    harness.settle().unwrap();
    let (layout, shown) = heard();
    assert!(layout.is_empty(), "a scroll: {layout:?}");
    assert_eq!(shown, 1, "a scroll: VisualChanged");
}

/// `new_visual_aabb` stops at what clips the view, and the transform does not.
#[test]
fn a_view_scrolled_half_out_is_told_what_shows_and_where_its_corner_is() {
    let root = TestRoot::new();
    let visual = Log::<VisualChanged>::default();
    let hear = visual.clone();
    let watched = Empty::new()
        .style(|s| s.size(40.0, 40.0).flex_shrink(0.0_f32))
        .on_event_cont(listener::VisualChanged, move |_, event| {
            hear.borrow_mut().push(("", *event))
        });
    let end = Empty::new().style(|s| s.size(10.0, 1000.0).flex_shrink(0.0_f32));
    let view = Scroll::new(Stack::vertical().children((watched, end))).style(|s| s.size_full());
    let mut harness = HeadlessHarness::new_with_size(root, view, 100.0, 100.0);
    harness.settle().unwrap();
    visual.borrow_mut().clear();
    harness.scroll_down(50.0, 50.0, 30.0);
    harness.settle().unwrap();
    let (_, event) = visual.borrow_mut().pop().unwrap();
    assert_eq!(event.new_visual_aabb, Rect::new(0.0, 0.0, 40.0, 10.0));
    assert_eq!(event.visual_window_origin(), Point::ZERO);
    assert_eq!(event.local_to_window(Point::ZERO), Point::new(0.0, -30.0));
}

#[test]
fn a_listener_hears_no_event_that_is_disabled_until_it_is_enabled() {
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let mut disabled = None;
    let mut harness = HeadlessHarness::open(
        |_| {
            let disabled = *disabled.insert(RwSignal::new(true));
            let log = |name: &'static str| {
                let clicks = clicks.clone();
                move |_: &mut floem::context::EventCx, _: &_| clicks.borrow_mut().push(name)
            };
            let view = Empty::new()
                .on_event_cont(listener::Click, log("listener"))
                .disable_default_event(listener::Click, move || disabled.get())
                .style(|s| s.size(50.0, 50.0));
            Stack::new()
                .children(view)
                .on_event_cont(listener::Click, log("parent"))
        },
        Size::new(100.0, 100.0),
    );
    let disabled = disabled.unwrap();
    for (off, heard) in [
        (true, vec!["parent"]),
        (false, vec!["listener", "parent"]),
        (true, vec!["parent"]),
    ] {
        disabled.set(off);
        harness.settle().unwrap();
        harness.click(10.0, 10.0);
        assert_eq!(clicks.take(), heard, "disabled: {off}");
    }
}

#[test]
fn a_listener_for_any_drag_event_hears_each_once() {
    type Heard = Rc<RefCell<Vec<(&'static str, String)>>>;
    let heard = Heard::default();
    let note = |by: &'static str| {
        let heard = heard.clone();
        move |event: String| heard.borrow_mut().push((by, event))
    };
    /// `view` with a listener for each kind of drag event, and those for any.
    fn listening(view: Empty, note: impl Fn(&'static str) -> Box<dyn Fn(String)>) -> Empty {
        let [any, source, target] = ["any", "source", "target"].map(&note);
        let [a, b, c, d, i] = [(); 5].map(|_| note("own source"));
        let [e, f, g, h] = [(); 4].map(|_| note("own target"));
        view.on_event_cont(listener::AnyDrag, move |_, event| any(kind(event)))
            .on_event_cont(listener::AnyDragSource, move |_, event| {
                source(kind(&DragEvent::Source(event.clone())))
            })
            .on_event_cont(listener::AnyDragTarget, move |_, event| {
                target(kind(&DragEvent::Target(event.clone())))
            })
            .on_event_cont(listener::DragStart, move |_, _| a("source start".into()))
            .on_event_cont(listener::DragMove, move |_, _| b("source move".into()))
            .on_event_cont(listener::DragSourceEnter, move |_, _| {
                c("source enter".into())
            })
            .on_event_cont(listener::DragSourceLeave, move |_, _| {
                i("source leave".into())
            })
            .on_event_cont(listener::DragEnd, move |_, _| d("source end".into()))
            .on_event_cont(listener::DragTargetEnter, move |_, _| {
                e("target enter".into())
            })
            .on_event_cont(
                listener::DragTargetMove,
                move |_, _| f("target move".into()),
            )
            .on_event_cont(listener::DragTargetLeave, move |_, _| {
                g("target leave".into())
            })
            .on_event_cont(
                listener::DragTargetDrop,
                move |_, _| h("target drop".into()),
            )
            .style(|s| s.size(50.0, 50.0))
    }
    fn kind(event: &DragEvent) -> String {
        match event {
            DragEvent::Source(DragSourceEvent::Start(..)) => "source start",
            DragEvent::Source(DragSourceEvent::Move(..)) => "source move",
            DragEvent::Source(DragSourceEvent::Enter(..)) => "source enter",
            DragEvent::Source(DragSourceEvent::Leave(..)) => "source leave",
            DragEvent::Source(DragSourceEvent::End(..)) => "source end",
            DragEvent::Source(DragSourceEvent::Cancel(..)) => "source cancel",
            DragEvent::Target(DragTargetEvent::Enter(..)) => "target enter",
            DragEvent::Target(DragTargetEvent::Move(..)) => "target move",
            DragEvent::Target(DragTargetEvent::Leave(..)) => "target leave",
            DragEvent::Target(DragTargetEvent::Drop(..)) => "target drop",
        }
        .into()
    }
    let mut harness = HeadlessHarness::open(
        |_| {
            let note = |by| Box::new(note(by)) as Box<dyn Fn(String)>;
            let from = listening(Empty::new(), note).draggable();
            let to = listening(Empty::new(), note);
            Stack::horizontal().children((from, to))
        },
        Size::new(200.0, 100.0),
    );
    harness.settle().unwrap();
    harness.pointer_down(10.0, 10.0);
    for x in [20.0, 40.0, 60.0, 80.0] {
        harness.pointer_move(x, 10.0);
    }
    harness.pointer_up(80.0, 10.0);
    harness.settle().unwrap();

    let heard = heard.take();
    let by = |by: &str| -> Vec<&str> {
        let heard = heard.iter().filter(|(name, _)| *name == by);
        heard.map(|(_, event)| event.as_str()).collect()
    };
    for event in ["source start", "source move", "source end"] {
        assert!(by("own source").contains(&event), "{event}: {heard:?}");
    }
    assert!(by("own target").contains(&"target drop"), "{heard:?}");
    assert_eq!(by("source"), by("own source"));
    assert_eq!(by("target"), by("own target"));
    let any = by("any").into_iter();
    let (source, target): (Vec<_>, Vec<_>) = any.partition(|event| event.starts_with("source"));
    assert_eq!(source, by("own source"));
    assert_eq!(target, by("own target"));
}
