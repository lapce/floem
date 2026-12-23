//! An event a view has disabled goes past it, and floem does nothing for it there.

use std::cell::RefCell;
use std::rc::Rc;

use floem::context::EventCx;
use floem::custom_event;
use floem::event::listener::{self, EventListenerKey, EventListenerTrait};
use floem::event::{Event, EventPropagation, FiredBy, Phases, RouteKind};
use floem::kurbo::Size;
use floem::prelude::*;
use floem::ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
use floem::views::slider::Slider;
use floem_test::prelude::*;

#[derive(Clone, Debug)]
struct Told;
custom_event!(Told);

type Log = Rc<RefCell<Vec<&'static str>>>;

/// Notes the events with the key `of` that its own methods get.
struct Counts {
    id: ViewId,
    of: EventListenerKey,
    log: Log,
}

impl Counts {
    fn note(&self, cx: &EventCx, name: &'static str) {
        if cx.event.listener_keys().contains(&self.of) {
            self.log.borrow_mut().push(name);
        }
    }
}

impl View for Counts {
    fn id(&self) -> ViewId {
        self.id
    }

    fn event_capture(&mut self, cx: &mut EventCx) -> EventPropagation {
        self.note(cx, "capture");
        EventPropagation::Continue
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        self.note(cx, "event");
        EventPropagation::Continue
    }
}

impl ParentView for Counts {}

/// `act` with `L` disabled on a view between a parent and a child, and then not.
#[track_caller]
fn goes_past<L>(
    listener: L,
    disabled_as: Option<EventListenerKey>,
    act: impl Fn(&mut HeadlessHarness, ViewId),
) where
    L: EventListenerTrait + FiredBy<Counts> + FiredBy<Empty> + FiredBy<Stack>,
    L::EventData: Clone + Sized,
{
    let log = Log::default();
    let note = |name: &'static str| {
        let log = log.clone();
        move |_: &mut EventCx, _: &L::EventData| log.borrow_mut().push(name)
    };
    let mut ids = None;
    let mut harness = HeadlessHarness::open(
        |_| {
            let child = Empty::new()
                .on_event_cont(listener, note("child"))
                .style(|s| s.size(50.0, 50.0).focusable());
            let child_id = child.view_id();
            let view = Counts {
                id: ViewId::new(),
                of: L::listener_key(),
                log: log.clone(),
            };
            let id = view.id;
            ids = Some((id, child_id));
            let view = view
                .children(child)
                .on_event_cont(listener, note("listener"));
            Stack::new()
                .children(view)
                .on_event_cont(listener, note("parent"))
        },
        Size::new(100.0, 100.0),
    );
    harness.settle().unwrap();
    let (id, child) = ids.unwrap();
    child.request_focus();
    harness.settle().unwrap();
    log.take();
    let key = disabled_as.unwrap_or(L::listener_key());

    let all = ["capture", "child", "event", "listener", "parent"];
    act(&mut harness, child);
    assert_eq!(log.take(), all, "enabled");
    id.disable_default_event(key);
    act(&mut harness, child);
    assert_eq!(log.take(), ["child", "parent"], "disabled");
    id.remove_disable_default_event(key);
    act(&mut harness, child);
    assert_eq!(log.take(), all, "enabled again");
}

#[test]
fn a_disabled_event_goes_past_the_view_to_those_above_and_below_it() {
    let any_pointer = listener::AnyPointer::listener_key;
    for by in [None, Some(any_pointer())] {
        goes_past(listener::PointerDown, by, |harness, _| {
            harness.click(10.0, 10.0);
        });
        goes_past(listener::PointerWheel, by, |harness, _| {
            harness.scroll_down(10.0, 10.0, 5.0);
        });
    }
    for by in [None, Some(listener::AnyKey::listener_key())] {
        goes_past(listener::KeyDown, by, |harness, _| {
            harness.key_press(Key::Character("a".into()), Code::KeyA, Modifiers::empty());
        });
    }
    goes_past(Told::listener(), None, |harness, child| {
        let target = child.element_id();
        let phases = Phases::STANDARD;
        child.route_event(
            Event::new_custom(Told),
            RouteKind::Directed { target, phases },
        );
        harness.settle().unwrap();
    });
}

#[test]
fn a_click_is_disabled_by_its_own_name_alone() {
    let down = Some(listener::Click::listener_key());
    goes_past(listener::Click, down, |harness, _| {
        harness.click(10.0, 10.0);
    });

    let clicks = Rc::new(RefCell::new(0));
    let mut harness = HeadlessHarness::open(
        |_| {
            let clicks = clicks.clone();
            Empty::new()
                .on_event_cont(listener::Click, move |_, _| *clicks.borrow_mut() += 1)
                .disable_default_event(listener::PointerDown, || true)
                .disable_default_event(listener::PointerUp, || true)
                .style(|s| s.size(50.0, 50.0))
        },
        Size::new(100.0, 100.0),
    );
    harness.settle().unwrap();
    harness.click(10.0, 10.0);
    assert_eq!(*clicks.borrow(), 1);
}

/// `view` with `disable` read from the signal, in a window of 200 by 200.
fn with_switch<V: IntoView + 'static>(
    make: impl FnOnce(RwSignal<bool>) -> V,
) -> (HeadlessHarness, RwSignal<bool>) {
    let mut switch = None;
    let mut harness = HeadlessHarness::open(
        |_| make(*switch.insert(RwSignal::new(true))),
        Size::new(200.0, 200.0),
    );
    harness.settle().unwrap();
    (harness, switch.unwrap())
}

#[test]
fn a_disabled_press_gives_a_text_input_neither_the_caret_nor_the_focus() {
    let mut input = None;
    let (mut harness, disabled) = with_switch(|disabled| {
        let text = TextInput::new(RwSignal::new("some words".to_string()))
            .disable_default_event(listener::PointerDown, move || disabled.get())
            .style(|s| s.width(150.0));
        input = Some(text.view_id());
        Stack::new().children(text).style(|s| s.items_start())
    });
    let input = input.unwrap();
    harness.click(20.0, 10.0);
    assert!(!harness.is_focused(input), "disabled");
    disabled.set(false);
    harness.settle().unwrap();
    harness.click(20.0, 10.0);
    assert!(harness.is_focused(input), "enabled");
}

#[test]
fn a_press_disabled_on_a_view_focuses_the_focusable_view_above_it() {
    let mut ids = None;
    let (mut harness, disabled) = with_switch(|disabled| {
        // The press is on a view that has it on, in the one that has it off.
        let hit = Empty::new().style(|s| s.size(50.0, 50.0));
        let inner = Stack::new()
            .children(hit)
            .disable_default_event(listener::PointerDown, move || disabled.get())
            .style(|s| s.focusable());
        let inner_id = inner.view_id();
        let outer = Stack::new().children(inner).style(|s| s.focusable());
        ids = Some((inner_id, outer.view_id()));
        outer
    });
    let (inner, outer) = ids.unwrap();
    harness.click(10.0, 10.0);
    assert!(harness.is_focused(outer), "disabled");
    disabled.set(false);
    harness.settle().unwrap();
    harness.click(10.0, 10.0);
    assert!(harness.is_focused(inner), "enabled");
    disabled.set(true);
    harness.settle().unwrap();
    outer.request_focus();
    harness.settle().unwrap();
    inner.request_focus();
    harness.settle().unwrap();
    assert!(
        harness.is_focused(inner),
        "an app can still give it the focus"
    );
}

#[test]
fn a_press_disabled_by_its_group_focuses_the_focusable_view_above_it() {
    let mut ids = None;
    let (mut harness, disabled) = with_switch(|disabled| {
        let inner = Empty::new()
            .disable_default_event(listener::AnyPointer, move || disabled.get())
            .style(|s| s.size(50.0, 50.0).focusable());
        let inner_id = inner.view_id();
        let outer = Stack::new().children(inner).style(|s| s.focusable());
        ids = Some((inner_id, outer.view_id()));
        outer
    });
    let (inner, outer) = ids.unwrap();
    harness.click(10.0, 10.0);
    assert!(harness.is_focused(outer), "disabled");
    disabled.set(false);
    harness.settle().unwrap();
    harness.click(10.0, 10.0);
    assert!(harness.is_focused(inner), "enabled");
}

#[test]
fn a_press_disabled_on_a_view_with_none_to_focus_above_it_takes_the_focus_away() {
    let mut ids = None;
    let (mut harness, _) = with_switch(|disabled| {
        let [off, other] = [0, 1].map(|_| Empty::new().style(|s| s.size(50.0, 50.0).focusable()));
        ids = Some((off.view_id(), other.view_id()));
        let off = off.disable_default_event(listener::PointerDown, move || disabled.get());
        Stack::horizontal().children((off, other))
    });
    let (off, other) = ids.unwrap();
    harness.click(60.0, 10.0);
    assert!(harness.is_focused(other));
    harness.click(10.0, 10.0);
    assert!(!harness.is_focused(other) && !harness.is_focused(off));
}

/// A slider of 100 by 20 at 50 %, with what it told.
fn slider(disabled: impl Fn(Slider) -> Slider) -> (Slider, Rc<RefCell<Vec<f64>>>) {
    let told = Rc::new(RefCell::new(Vec::new()));
    let log = told.clone();
    let slider = Slider::new(50.pct())
        .on_change(move |state| log.borrow_mut().push(state.pct.0.round()))
        .style(|s| s.size(100.0, 20.0));
    (disabled(slider), told)
}

#[test]
fn a_disabled_press_and_key_do_not_move_a_slider() {
    let mut told = None;
    let (mut harness, disabled) = with_switch(|disabled| {
        let (slider, log) = slider(|slider| {
            slider
                .disable_default_event(listener::PointerDown, move || disabled.get())
                .disable_default_event(listener::KeyDown, move || disabled.get())
        });
        told = Some((log, slider.view_id()));
        Stack::new().children(slider).style(|s| s.items_start())
    });
    let (told, id) = told.unwrap();
    let mut act = || {
        harness.settle().unwrap();
        harness.click(80.0, 10.0);
        id.request_focus();
        harness.settle().unwrap();
        let key = Key::Named(NamedKey::ArrowLeft);
        harness.key_press(key, Code::ArrowLeft, Modifiers::empty());
        harness.settle().unwrap();
        told.take().len()
    };
    assert_eq!(act(), 0);
    disabled.set(false);
    assert!(act() >= 2, "a press and a key");
}

#[test]
fn a_slider_whose_release_is_disabled_is_let_go_all_the_same() {
    let mut told = None;
    let (mut harness, disabled) = with_switch(|disabled| {
        disabled.set(false);
        let (slider, log) = slider(|slider| {
            slider.disable_default_event(listener::PointerUp, move || disabled.get())
        });
        told = Some(log);
        Stack::new().children(slider).style(|s| s.items_start())
    });
    let told = told.unwrap();
    harness.pointer_down(50.0, 10.0);
    harness.pointer_move(70.0, 10.0);
    harness.settle().unwrap();
    assert!(!told.take().is_empty());
    disabled.set(true);
    harness.settle().unwrap();
    harness.pointer_up(70.0, 10.0);
    harness.settle().unwrap();
    told.take();
    disabled.set(false);
    harness.settle().unwrap();
    harness.pointer_move(20.0, 10.0);
    harness.settle().unwrap();
    assert_eq!(told.take(), [0.0; 0], "no button is held");
}

#[test]
fn a_disabled_wheel_scrolls_the_view_around() {
    let mut ids = None;
    let (mut harness, disabled) = with_switch(|disabled| {
        let tall = || Empty::new().style(|s| s.size(100.0, 400.0).flex_shrink(0.0_f32));
        let inner = Scroll::new(tall())
            .disable_default_event(listener::PointerWheel, move || disabled.get())
            .style(|s| s.size(100.0, 100.0).flex_shrink(0.0_f32));
        let inner_id = inner.view_id();
        let content = Stack::vertical().children((inner, tall()));
        let outer = Scroll::new(content).style(|s| s.size(100.0, 150.0));
        ids = Some((inner_id, outer.view_id()));
        outer
    });
    let (inner, outer) = ids.unwrap();
    let mut scrolled = || {
        harness.settle().unwrap();
        harness.scroll_down(10.0, 10.0, 30.0);
        harness.settle().unwrap();
        [inner, outer].map(|id| id.child_translation().y)
    };
    assert_eq!(scrolled(), [0.0, 30.0]);
    disabled.set(false);
    assert_eq!(scrolled(), [30.0, 30.0]);
}

/// A `Scroll` of 100 by 100 over 400, with a bar at its right edge.
#[test]
fn a_disabled_press_does_not_reach_the_bar_of_a_scroll_view() {
    let mut id = None;
    let (mut harness, disabled) = with_switch(|disabled| {
        let tall = Empty::new().style(|s| s.size(100.0, 400.0).flex_shrink(0.0_f32));
        let scroll = Scroll::new(tall)
            .disable_default_event(listener::PointerDown, move || disabled.get())
            .style(|s| s.size(100.0, 100.0));
        id = Some(scroll.view_id());
        Stack::new().children(scroll).style(|s| s.items_start())
    });
    let id = id.unwrap();
    let mut dragged = || {
        harness.settle().unwrap();
        harness.pointer_down(97.0, 10.0);
        harness.pointer_move(97.0, 20.0);
        harness.pointer_move(97.0, 40.0);
        harness.pointer_up(97.0, 40.0);
        harness.settle().unwrap();
        id.child_translation().y
    };
    assert_eq!(dragged(), 0.0);
    disabled.set(false);
    assert!(dragged() > 0.0);
}

/// Clicks and keys on a checkbox with the event of the key `off` disabled.
#[test]
fn a_checkbox_changes_on_a_click_until_the_click_is_disabled() {
    let click = listener::Click::listener_key();
    let (down, key) = (
        listener::PointerDown::listener_key(),
        listener::KeyDown::listener_key(),
    );
    for (off, by_click, by_key) in [(down, 1, 1), (key, 1, 1), (click, 0, 0)] {
        let changes = Rc::new(RefCell::new(0));
        let mut id = None;
        let mut harness = HeadlessHarness::open(
            |_| {
                let changes = changes.clone();
                let checkbox = Checkbox::new_rw(RwSignal::new(false))
                    .on_change(move |_| *changes.borrow_mut() += 1)
                    .style(|s| s.size(20.0, 20.0));
                id = Some(checkbox.view_id());
                checkbox.view_id().disable_default_event(off);
                Stack::new().children(checkbox)
            },
            Size::new(100.0, 100.0),
        );
        harness.settle().unwrap();
        harness.click(10.0, 10.0);
        harness.settle().unwrap();
        assert_eq!(changes.take(), by_click, "a click with {off:?} disabled");
        id.unwrap().request_focus();
        harness.settle().unwrap();
        harness.key_press(Key::Named(NamedKey::Enter), Code::Enter, Modifiers::empty());
        harness.settle().unwrap();
        assert_eq!(changes.take(), by_key, "Enter with {off:?} disabled");
    }
}

#[test]
fn a_toggle_button_takes_every_click_whatever_its_last_press_did() {
    type Press = fn(&mut HeadlessHarness);
    let presses: [(&str, Press); 3] = [
        ("a press on the track", |harness| {
            harness.click(55.0, 10.0);
        }),
        ("a drag", |harness| {
            harness.pointer_down(10.0, 10.0);
            harness.pointer_move(30.0, 10.0);
            harness.pointer_move(55.0, 10.0);
            harness.pointer_up(55.0, 10.0);
        }),
        ("a drag that ends outside", |harness| {
            harness.pointer_down(10.0, 10.0);
            harness.pointer_move(55.0, 10.0);
            harness.pointer_move(55.0, 90.0);
            harness.pointer_up(55.0, 90.0);
        }),
    ];
    for (name, press) in presses {
        let changes = Rc::new(RefCell::new(Vec::new()));
        let (mut harness, disabled) = with_switch(|disabled| {
            disabled.set(false);
            let changes = changes.clone();
            let toggle = ToggleButton::new(|| false)
                .on_change(move |on| changes.borrow_mut().push(on))
                .disable_default_event(listener::PointerDown, move || disabled.get())
                .style(|s| s.size(60.0, 20.0));
            Stack::new().children(toggle).style(|s| s.items_start())
        });
        press(&mut harness);
        harness.settle().unwrap();
        assert_eq!(changes.take(), [true], "{name}");
        disabled.set(true);
        harness.settle().unwrap();
        for on in [false, true, false] {
            harness.click(55.0, 10.0);
            harness.settle().unwrap();
            assert_eq!(changes.take(), [on], "a click after {name}");
        }
    }
}

/// The row of a task in the todo-complex example: a click selects it, a double click edits it.
#[test]
fn a_text_that_is_edited_by_a_double_click_is_not_by_one_click() {
    let mut made = None;
    let mut harness = HeadlessHarness::open(
        |_| {
            let (selected, active) = (RwSignal::new(false), RwSignal::new(false));
            made = Some((selected, active));
            let input = TextInput::new(RwSignal::new("buy milk".to_string())).into_view();
            let input_id = input.view_id();
            let input = input
                .disable_default_event(listener::PointerDown, move || !active.get())
                .style(|s| s.width_full())
                .on_event_stop(listener::PointerDown, move |_, _| selected.set(true))
                .on_event_stop(listener::DoubleClick, move |_, _| {
                    active.set(true);
                    input_id.request_focus();
                })
                .on_event_stop(listener::FocusGained, move |_, _| active.set(true));
            Stack::new()
                .children(input)
                .on_event_stop(listener::DoubleClick, move |_, _| active.set(true))
                .on_click(move |_| selected.set(true))
                .style(|s| s.width(150.0))
        },
        Size::new(200.0, 100.0),
    );
    let (selected, active) = made.unwrap();
    let shown = move || (selected.get_untracked(), active.get_untracked());
    harness.settle().unwrap();
    harness.click(20.0, 10.0);
    harness.settle().unwrap();
    assert_eq!(shown(), (true, false), "one click");
    harness.click(20.0, 10.0);
    harness.settle().unwrap();
    assert_eq!(shown(), (true, true), "a double click");
}
