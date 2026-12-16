//! Each callback floem makes into app code runs as one batch: the effects its writes reach run
//! once, when it returns, with every write applied.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use floem::animate::{AnimStateCommand, Animation};
use floem::event::dropped_file::FileDragDropped;
use floem::event::{Event, FileDragEvent, ImeEvent, WindowEvent, listener};
use floem::headless::TestRoot;
use floem::kurbo::{Point, Size};
use floem::prelude::*;
use floem::reactive::Effect;
use floem::views::{Empty, Stack};
use floem_test::prelude::*;
use serial_test::serial;
use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

/// An effect reading `a` and `b`, and each pair it saw, in order.
fn seen(a: RwSignal<u32>, b: RwSignal<u32>) -> Rc<RefCell<Vec<(u32, u32)>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    let l = log.clone();
    Effect::new(move |_| l.borrow_mut().push((a.get(), b.get())));
    log
}

fn write_both(a: RwSignal<u32>, b: RwSignal<u32>) {
    a.set(1);
    b.set(1);
}

/// The effect's runs after its first: one, seeing both writes.
const ONCE_WITH_BOTH: [(u32, u32); 2] = [(0, 0), (1, 1)];

#[test]
#[serial]
fn a_pointer_handlers_writes_rerun_an_effect_once_with_both() {
    let root = TestRoot::new();
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let log = seen(a, b);
    let view = Empty::new()
        .style(|s| s.size(100.0, 100.0))
        .on_event_stop(listener::Click, move |_, _| write_both(a, b));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    harness.click(50.0, 50.0);
    assert_eq!(*log.borrow(), ONCE_WITH_BOTH);
}

#[test]
#[serial]
fn a_key_handlers_writes_rerun_an_effect_once_with_both() {
    let root = TestRoot::new();
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let log = seen(a, b);
    let view = Empty::new()
        .style(|s| s.size(100.0, 100.0).focusable())
        .on_event_stop(listener::KeyDown, move |_, _| write_both(a, b));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    harness.click(50.0, 50.0);
    harness.rebuild();
    harness.key_down(Key::Named(NamedKey::Enter), Code::Enter, Modifiers::empty());
    assert_eq!(*log.borrow(), ONCE_WITH_BOTH);
}

#[test]
#[serial]
fn a_window_event_handlers_writes_rerun_an_effect_once_with_both() {
    let root = TestRoot::new();
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let log = seen(a, b);
    let view = Empty::new()
        .style(|s| s.size(100.0, 100.0))
        .on_event_stop(listener::WindowResized, move |_, _| write_both(a, b));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    harness.dispatch_event(Event::Window(WindowEvent::Resized(Size::new(300.0, 300.0))));
    assert_eq!(*log.borrow(), ONCE_WITH_BOTH);
}

#[test]
#[serial]
fn an_ime_handlers_writes_rerun_an_effect_once_with_both() {
    let root = TestRoot::new();
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let log = seen(a, b);
    let view = Empty::new()
        .style(|s| s.size(100.0, 100.0).focusable())
        .on_event_stop(listener::ImeCommit, move |_, _| write_both(a, b));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    harness.click(50.0, 50.0);
    harness.rebuild();
    harness.dispatch_event(Event::Ime(ImeEvent::Commit("x".into())));
    assert_eq!(*log.borrow(), ONCE_WITH_BOTH);
}

#[test]
#[serial]
fn a_file_drop_handlers_writes_rerun_an_effect_once_with_both() {
    let root = TestRoot::new();
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let log = seen(a, b);
    let view = Empty::new()
        .style(|s| s.size(100.0, 100.0))
        .on_event_stop(listener::FileDragDrop, move |_, _| write_both(a, b));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    harness.dispatch_event(Event::FileDrag(FileDragEvent::Drop(FileDragDropped {
        paths: vec!["a.txt".into()].into(),
        position: Point::new(50.0, 50.0),
    })));
    assert_eq!(*log.borrow(), ONCE_WITH_BOTH);
}

#[test]
#[serial]
fn a_deferred_set_ups_writes_rerun_an_effect_once_with_both() {
    let root = TestRoot::new();
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let log = seen(a, b);
    let view = Empty::new();
    let id = view.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    id.setup_reactive_children_deferred(move || write_both(a, b));
    harness.rebuild();
    assert_eq!(*log.borrow(), ONCE_WITH_BOTH);
}

#[test]
#[serial]
fn an_animations_completion_reruns_an_effect_once() {
    let root = TestRoot::new();
    let runs = Rc::new(Cell::new(0));
    let done = Rc::new(Cell::new(None));
    let view = Empty::new().style(|s| s.size(100.0, 10.0)).animation({
        let runs = runs.clone();
        move |_| {
            let (done, done_in, runs) = (done.clone(), done.clone(), runs.clone());
            Animation::new()
                .keyframe(0, |f| f.style(|s| s.width(0.0)))
                .keyframe(100, |f| f.style(|s| s.width(100.0)))
                .duration(Duration::from_millis(100))
                .initial_state(AnimStateCommand::Start)
                .on_complete(move |complete| done_in.set(Some(complete)))
                .on_visual_complete(move |visual| {
                    let complete = done.take().expect("on_complete is called first");
                    Effect::new(move |_| {
                        complete.track();
                        visual.track();
                        runs.set(runs.get() + 1);
                    });
                })
        }
    });
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    harness.advance_clock(Duration::from_millis(300));
    harness.rebuild();
    harness.rebuild();
    assert_eq!(runs.get(), 2, "its first run, then one for the completion");
}

/// A list of keys and a map of their fields, the shape Lapce's lists take.
#[derive(Clone, Copy)]
struct Rows {
    keys: RwSignal<Vec<u32>>,
    fields: RwSignal<HashMap<u32, String>>,
}

/// A list whose rows, built by key, record the field their builder saw and the field an effect
/// of theirs indexes; a click pushes key 1 and then fills its field.
fn lapce_shape(
    rows: Rows,
    built: Rc<RefCell<Vec<Option<String>>>>,
    indexed: Rc<RefCell<Vec<String>>>,
) -> impl IntoView {
    let list = Stack::new()
        .style(|s| s.flex_col().size(100.0, 100.0))
        .keyed_children(
            move || rows.keys.get(),
            |k| *k,
            move |k| {
                built
                    .borrow_mut()
                    .push(rows.fields.with_untracked(|f| f.get(&k).cloned()));
                let indexed = indexed.clone();
                Effect::new(move |_| {
                    indexed
                        .borrow_mut()
                        .push(rows.fields.with(|f| f[&k].clone()));
                });
                Empty::new().style(|s| s.size(10.0, 10.0))
            },
        );
    list.on_event_stop(listener::Click, move |_, _| {
        rows.keys.update(|k| k.push(1));
        rows.fields.update(|f| {
            f.insert(1, "filled".into());
        });
    })
}

#[test]
#[serial]
fn a_row_pushed_then_filled_in_one_handler_is_built_from_both() {
    let root = TestRoot::new();
    let rows = Rows {
        keys: RwSignal::new(vec![]),
        fields: RwSignal::new(HashMap::new()),
    };
    let built = Rc::new(RefCell::new(Vec::new()));
    let indexed = Rc::new(RefCell::new(Vec::new()));
    let view = lapce_shape(rows, built.clone(), indexed.clone());
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    harness.click(50.0, 50.0);
    assert_eq!(*built.borrow(), [Some("filled".to_string())], "the builder");
    assert_eq!(*indexed.borrow(), ["filled"], "the row's effect");
}

#[test]
#[serial]
fn views_a_handler_builds_are_in_place_for_the_next_update() {
    let root = TestRoot::new();
    let keys = RwSignal::new(Vec::<u32>::new());
    let list = Stack::new()
        .style(|s| s.flex_col().size(100.0, 100.0))
        .keyed_children(
            move || keys.get(),
            |k| *k,
            |_| Empty::new().style(|s| s.size(10.0, 10.0)),
        )
        .on_event_stop(listener::Click, move |_, _| {
            keys.update(|k| k.push(1));
            keys.update(|k| k.push(2));
        });
    let id = list.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, list, 200.0, 200.0);
    harness.rebuild();
    harness.click(50.0, 50.0);
    harness.process_update_no_paint();
    assert_eq!(id.children().len(), 2);
}

#[test]
#[serial]
fn a_write_outside_any_callback_runs_its_effects_at_once() {
    let _root = TestRoot::new();
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let log = seen(a, b);
    write_both(a, b);
    assert_eq!(*log.borrow(), [(0, 0), (1, 0), (1, 1)]);
}

#[test]
#[serial]
fn flush_in_a_handler_runs_the_effects_queued_so_far() {
    let root = TestRoot::new();
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let log = seen(a, b);
    let at_flush = Rc::new(RefCell::new(Vec::new()));
    let view = Empty::new()
        .style(|s| s.size(100.0, 100.0))
        .on_event_stop(listener::Click, {
            let (log, at_flush) = (log.clone(), at_flush.clone());
            move |_, _| {
                a.set(1);
                Effect::flush();
                *at_flush.borrow_mut() = log.borrow().clone();
                b.set(1);
            }
        });
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    harness.click(50.0, 50.0);
    assert_eq!(*at_flush.borrow(), [(0, 0), (1, 0)], "at the flush");
    assert_eq!(*log.borrow(), [(0, 0), (1, 0), (1, 1)], "after the handler");
}

fn bump_both(a: RwSignal<u32>, b: RwSignal<u32>) {
    a.update(|v| *v += 1);
    b.update(|v| *v += 1);
}

/// The effect reran, and every pair it saw has both writes of a call.
fn assert_each_call_seen_whole(log: &Rc<RefCell<Vec<(u32, u32)>>>) {
    let log = log.borrow();
    assert!(log.len() > 1, "the handler ran: {log:?}");
    assert!(log.iter().all(|(a, b)| a == b), "{log:?}");
}

#[test]
#[serial]
fn a_layout_changed_handlers_writes_rerun_an_effect_once_per_call() {
    let root = TestRoot::new();
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let log = seen(a, b);
    let width = RwSignal::new(50.0);
    let view = Empty::new()
        .style(move |s| s.width(width.get()).height(10.0))
        .on_event_stop(
            floem::context::LayoutChangedListener::default(),
            move |_, _| bump_both(a, b),
        );
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    width.set(80.0);
    harness.rebuild();
    assert_each_call_seen_whole(&log);
}

#[test]
#[serial]
fn a_focus_gained_handlers_writes_rerun_an_effect_once_per_call() {
    let root = TestRoot::new();
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let log = seen(a, b);
    let view = Empty::new()
        .style(|s| s.size(100.0, 100.0).focusable())
        .on_event_stop(listener::FocusGained, move |_, _| bump_both(a, b));
    let id = view.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    id.request_focus();
    harness.rebuild();
    assert_each_call_seen_whole(&log);
}

#[test]
#[serial]
fn a_focus_lost_handlers_writes_rerun_an_effect_once_per_call() {
    let root = TestRoot::new();
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let log = seen(a, b);
    let view = Empty::new()
        .style(|s| s.size(100.0, 100.0).focusable())
        .on_event_stop(listener::FocusLost, move |_, _| bump_both(a, b));
    let id = view.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    id.request_focus();
    harness.rebuild();
    id.clear_focus();
    harness.rebuild();
    assert_each_call_seen_whole(&log);
}

#[test]
#[serial]
fn a_scroll_to_handlers_writes_rerun_an_effect_once_per_call() {
    let root = TestRoot::new();
    let (a, b) = (RwSignal::new(0), RwSignal::new(0));
    let log = seen(a, b);
    let target = Empty::new().style(|s| s.size(50.0, 50.0));
    let id = target.view_id();
    let view = Stack::new()
        .style(|s| s.size(100.0, 100.0))
        .children(target)
        .on_event_stop(floem::event::ScrollToListener::default(), move |_, _| {
            bump_both(a, b)
        });
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    id.scroll_to(None);
    harness.rebuild();
    assert_each_call_seen_whole(&log);
}
