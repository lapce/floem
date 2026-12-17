//! Tests for window close request interception via `handle_default_behaviors`.
//!
//! These tests verify that:
//! - An unhandled `CloseRequested` event closes the window
//! - A handler calling `cx.prevent_default()` prevents the close
//! - `on_event_stop` (stop propagation only) does NOT prevent the close
//! - Close prevention on one window does not affect another

use std::cell::Cell;
use std::rc::Rc;

use floem::event::{Event, WindowEvent};
use floem_test::prelude::*;
use serial_test::serial;

/// A flag set when the window's view is torn down, which closing the window does.
fn closed() -> (Rc<Cell<bool>>, impl Fn() + 'static) {
    let flag = Rc::new(Cell::new(false));
    let set = flag.clone();
    (flag, move || set.set(true))
}

#[test]
#[serial]
fn close_requested_defaults_to_closing() {
    let (closed, on_cleanup) = closed();
    let root = TestRoot::new();
    let view = Empty::new()
        .style(|s| s.size(100.0, 100.0))
        .on_cleanup(on_cleanup);
    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);

    harness.dispatch_event(Event::Window(WindowEvent::CloseRequested));

    assert!(
        closed.get(),
        "Unhandled CloseRequested should close the window"
    );
}

#[test]
#[serial]
fn close_requested_can_be_prevented() {
    let (closed, on_cleanup) = closed();
    let root = TestRoot::new();
    let view = Empty::new()
        .style(|s| s.size(100.0, 100.0))
        .on_event_cont(floem::event::listener::WindowCloseRequested, |cx, _| {
            cx.prevent_default();
        })
        .on_cleanup(on_cleanup);
    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);

    harness.dispatch_event(Event::Window(WindowEvent::CloseRequested));

    assert!(
        !closed.get(),
        "prevent_default() should keep the window open"
    );
}

#[test]
#[serial]
fn stop_propagation_without_prevent_default_still_closes() {
    let (closed, on_cleanup) = closed();
    let root = TestRoot::new();
    let view = Empty::new()
        .style(|s| s.size(100.0, 100.0))
        .on_event_stop(floem::event::listener::WindowCloseRequested, |_cx, _| {})
        .on_cleanup(on_cleanup);
    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);

    harness.dispatch_event(Event::Window(WindowEvent::CloseRequested));

    assert!(
        closed.get(),
        "on_event_stop without prevent_default should still close the window"
    );
}

#[test]
#[serial]
fn preventing_one_window_close_does_not_affect_another() {
    // Window 1: has prevent_default handler
    let (closed1, on_cleanup1) = closed();
    let root1 = TestRoot::new();
    let view1 = Empty::new()
        .style(|s| s.size(100.0, 100.0))
        .on_event_cont(floem::event::listener::WindowCloseRequested, |cx, _| {
            cx.prevent_default();
        })
        .on_cleanup(on_cleanup1);
    let mut harness1 = HeadlessHarness::new_with_size(root1, view1, 400.0, 300.0);

    // Window 2: no handler
    let (closed2, on_cleanup2) = closed();
    let root2 = TestRoot::new();
    let view2 = Empty::new()
        .style(|s| s.size(100.0, 100.0))
        .on_cleanup(on_cleanup2);
    let mut harness2 = HeadlessHarness::new_with_size(root2, view2, 400.0, 300.0);

    // Close request on prevented window
    harness1.dispatch_event(Event::Window(WindowEvent::CloseRequested));
    assert!(!closed1.get(), "Prevented window should stay open");

    // Close request on plain window
    harness2.dispatch_event(Event::Window(WindowEvent::CloseRequested));
    assert!(closed2.get(), "Plain window should close");
    assert!(!closed1.get(), "Prevented window should still be open");
}
