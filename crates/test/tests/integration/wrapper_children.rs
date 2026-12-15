//! Clip, Button, Overlay and the drag areas take their children from `ParentView` calls, and
//! each deprecated way to build them builds the tree its replacement builds.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use floem::event::listener;
use floem::headless::TestRoot;
use floem::kurbo::Rect;
use floem::prelude::*;
use floem::style::Style;
#[allow(deprecated)]
use floem::views::{
    ButtonClass, ButtonExt, Clip, ClipExt, DragResizeWindowArea, DragWindowArea, Empty, Overlay,
    OverlayExt, Scroll, ScrollExt, Stack, drag_resize_window_area, drag_window_area,
};
use floem::window::ResizeDirection;
use floem::{AnyView, ViewId};
use floem_test::AccessibilityExt;
use floem_test::accesskit::Role;
use floem_test::kittest::Queryable;
use floem_test::prelude::*;
use serial_test::serial;

/// `n` empty views, the i-th `10 * (i + 1)` wide, so their rects show their order.
fn sized(n: usize) -> Vec<Empty> {
    (0..n)
        .map(|i| Empty::new().style(move |s| s.size(10.0 * (i + 1) as f64, 10.0)))
        .collect()
}

fn three() -> (Empty, Empty, Empty) {
    let mut views = sized(3).into_iter();
    let mut next = || views.next().unwrap();
    (next(), next(), next())
}

fn one() -> Empty {
    sized(1).pop().unwrap()
}

/// One view, `10 * n` wide.
fn sized_by(n: usize) -> Empty {
    Empty::new().style(move |s| s.size(10.0 * n as f64, 10.0))
}

/// A style's props and their values, by name.
fn style_text(style: &Style) -> BTreeMap<String, String> {
    style
        .style_props()
        .filter_map(|prop| {
            let value = style.get_raw(prop.key)?;
            Some((format!("{:?}", prop.key), prop.info().debug_any(&**value)))
        })
        .collect()
}

/// A view in the tree: its rect, its child count and its computed style.
type Node = (Rect, usize, BTreeMap<String, String>);

/// `id` and its descendants in pre-order.
fn tree(harness: &HeadlessHarness, id: ViewId) -> Vec<Node> {
    let mut out = vec![(
        harness.get_layout_rect(id),
        id.children().len(),
        style_text(&harness.get_computed_style(id)),
    )];
    for child in id.children() {
        out.extend(tree(harness, child));
    }
    out
}

/// The tree `build` makes as the content of a 200 by 200 window, once built and again after
/// its source changes.
fn trees(build: impl FnOnce(RwSignal<usize>) -> AnyView) -> (Vec<Node>, Vec<Node>) {
    let root = TestRoot::new();
    let source = RwSignal::new(2);
    let view = build(source);
    let id = view.id();
    let content = Stack::new()
        .children(view)
        .style(|s| s.size(200.0, 200.0).items_start());
    let mut harness = HeadlessHarness::new_with_size(root, content, 200.0, 200.0);
    harness.rebuild();
    let built = tree(&harness, id);
    source.set(3);
    harness.rebuild();
    (built, tree(&harness, id))
}

/// `deprecated` builds the tree `replacement` builds, and the same tree again after their
/// source changes.
fn assert_same_tree(
    deprecated: impl FnOnce(RwSignal<usize>) -> AnyView,
    replacement: impl FnOnce(RwSignal<usize>) -> AnyView,
) {
    let (deprecated, replacement) = (trees(deprecated), trees(replacement));
    assert!(
        deprecated.0.len() > 1,
        "the tree under test has children: {deprecated:?}"
    );
    assert_eq!(deprecated.0, replacement.0, "built");
    assert_eq!(deprecated.1, replacement.1, "after the source changed");
}

#[test]
#[serial]
fn each_constructor_takes_its_children_from_parent_view_calls_in_call_order() {
    fn check<V: ParentView + IntoView + 'static>(name: &str, build: impl FnOnce() -> V) {
        let root = TestRoot::new();
        let (a, b, c) = three();
        let expected = vec![a.view_id(), b.view_id(), c.view_id()];
        let view = build().children((a, b)).children(c);
        let id = view.view_id();
        let content = Stack::new().children(view).style(|s| s.size(200.0, 200.0));
        let mut harness = HeadlessHarness::new_with_size(root, content, 200.0, 200.0);
        harness.rebuild();
        assert_eq!(id.children(), expected, "{name}");
    }
    check("Clip::new", Clip::new);
    check("Button::new", Button::new);
    check("Overlay::new", Overlay::new);
    check("DragWindowArea::new", DragWindowArea::new);
    check("DragResizeWindowArea::new", || {
        DragResizeWindowArea::new(ResizeDirection::East)
    });
}

#[test]
#[serial]
fn overlay_default_holds_no_child() {
    let root = TestRoot::new();
    let overlay = Overlay::default();
    let id = overlay.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, overlay, 100.0, 100.0);
    harness.rebuild();
    assert_eq!(id.children(), Vec::<ViewId>::new());
}

#[test]
#[serial]
fn button_new_has_the_button_class_takes_keyboard_focus_and_reports_the_button_role() {
    let root = TestRoot::new();
    let button = Button::new().children(Label::new("Save"));
    let id = button.view_id();
    let content = Stack::new()
        .children(button)
        .style(|s| s.size(200.0, 200.0).class(ButtonClass, |s| s.width(77.0)));
    let mut harness = HeadlessHarness::new_with_size(root, content, 200.0, 200.0);
    harness.rebuild();
    assert_eq!(
        harness.get_layout_rect(id).width(),
        77.0,
        "a ButtonClass rule styles the button"
    );
    harness.key_press(Key::Named(NamedKey::Tab), Code::Tab, Modifiers::default());
    assert!(harness.is_focused(id), "Tab focuses the button");
    harness
        .accessibility_tree()
        .get_by_role_and_label(Role::Button, "Save");
}

#[test]
#[serial]
#[allow(deprecated)]
fn overlay_base_builds_what_overlay_new_builds() {
    assert_same_tree(
        |_| Overlay::base().children(three()).into_any(),
        |_| Overlay::new().children(three()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn overlay_new_dyn_builds_what_overlay_new_derived_children_builds() {
    assert_same_tree(
        |n| Overlay::new_dyn(move || sized_by(n.get())).into_any(),
        |n| {
            Overlay::new()
                .derived_children(move || sized_by(n.get()))
                .into_any()
        },
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn the_clip_method_builds_what_clip_new_children_builds() {
    assert_same_tree(
        |_| one().clip().into_any(),
        |_| Clip::new().children(one()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn the_clip_function_builds_what_clip_new_children_builds() {
    assert_same_tree(
        |_| floem::views::clip(one()).into_any(),
        |_| Clip::new().children(one()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn the_button_method_builds_what_button_new_children_builds() {
    assert_same_tree(
        |_| one().button().into_any(),
        |_| Button::new().children(one()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn the_button_function_builds_what_button_new_children_builds() {
    assert_same_tree(
        |_| floem::views::button(one()).into_any(),
        |_| Button::new().children(one()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn the_overlay_method_builds_what_overlay_new_children_builds() {
    assert_same_tree(
        |_| one().overlay().into_any(),
        |_| Overlay::new().children(one()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn the_scroll_method_builds_what_scroll_new_builds() {
    assert_same_tree(
        |_| one().scroll().into_any(),
        |_| Scroll::new(one()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn drag_window_area_builds_what_drag_window_area_new_children_builds() {
    assert_same_tree(
        |_| drag_window_area(one()).into_any(),
        |_| DragWindowArea::new().children(one()).into_any(),
    );
}

#[test]
#[serial]
#[allow(deprecated)]
fn drag_resize_window_area_builds_what_drag_resize_window_area_new_children_builds() {
    assert_same_tree(
        |_| drag_resize_window_area(ResizeDirection::East, one()).into_any(),
        |_| {
            DragResizeWindowArea::new(ResizeDirection::East)
                .children(one())
                .into_any()
        },
    );
}

/// What reaches a parent of the view `build` makes from a primary press, a secondary press and
/// a double click on it: the presses and double clicks the parent saw.
fn passed_to_parent(build: impl FnOnce() -> AnyView) -> (u32, u32) {
    let root = TestRoot::new();
    let presses = Rc::new(Cell::new(0));
    let double_clicks = Rc::new(Cell::new(0));
    let (p, d) = (presses.clone(), double_clicks.clone());
    let area = build();
    let content = Stack::new()
        .children(area)
        .style(|s| s.size(100.0, 100.0))
        .on_event_cont(listener::PointerDown, move |_, _| p.set(p.get() + 1))
        .on_event_cont(listener::DoubleClick, move |_, _| d.set(d.get() + 1));
    let mut harness = HeadlessHarness::new_with_size(root, content, 100.0, 100.0);
    harness.rebuild();
    harness.click(5.0, 5.0);
    harness.secondary_click(5.0, 5.0);
    harness.double_click(5.0, 5.0);
    (presses.get(), double_clicks.get())
}

fn area_content() -> Empty {
    Empty::new().style(|s| s.size(50.0, 50.0))
}

#[test]
#[serial]
#[allow(deprecated)]
fn drag_window_area_and_its_replacement_stop_presses_and_double_clicks() {
    let deprecated = passed_to_parent(|| drag_window_area(area_content()).into_any());
    let replacement =
        passed_to_parent(|| DragWindowArea::new().children(area_content()).into_any());
    assert_eq!(
        deprecated,
        (0, 0),
        "drag_window_area: presses and double clicks seen"
    );
    assert_eq!(replacement, deprecated, "DragWindowArea::new");
}

#[test]
#[serial]
#[allow(deprecated)]
fn drag_resize_window_area_and_its_replacement_stop_presses_and_pass_double_clicks() {
    let deprecated = passed_to_parent(|| {
        drag_resize_window_area(ResizeDirection::East, area_content()).into_any()
    });
    let replacement = passed_to_parent(|| {
        DragResizeWindowArea::new(ResizeDirection::East)
            .children(area_content())
            .into_any()
    });
    assert_eq!(deprecated.0, 0, "drag_resize_window_area: presses seen");
    assert!(
        deprecated.1 > 0,
        "drag_resize_window_area: no double click passed on"
    );
    assert_eq!(replacement, deprecated, "DragResizeWindowArea::new");
}
