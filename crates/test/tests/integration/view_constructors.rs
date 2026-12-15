//! Views whose constructors no other test builds: each set up as its function set it up.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use floem::HasViewId;
use floem::ParentView;
use floem::headless::{HeadlessHarness, TestRoot};
use floem::kurbo::Size;
use floem::prelude::*;
use floem::views::editor::command::CommandExecuted;
use floem::views::{
    Canvas, Decorators, Empty, Img, Label, Stack, TextEditor, Tooltip, TooltipContainerClass,
    ValueContainer,
};
use image::{ColorType, ImageEncoder, RgbaImage, codecs::png::PngEncoder};
use serial_test::serial;
use ui_events::keyboard::{Code, Key, Modifiers};

fn sized(w: f64, h: f64) -> Empty {
    Empty::new().style(move |s| s.size(w, h))
}

#[test]
fn canvas_new_paints_with_its_laid_out_size() {
    let root = TestRoot::new();
    let painted = Rc::new(Cell::new(None::<Size>));
    let seen = painted.clone();
    let canvas = Canvas::new(move |_cx, size| seen.set(Some(size))).style(|s| s.size(40.0, 30.0));
    let view = Stack::new()
        .children(canvas)
        .style(|s| s.items_start().size(200.0, 200.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);

    harness.paint_record();

    assert_eq!(painted.get(), Some(Size::new(40.0, 30.0)));
}

#[test]
fn img_from_path_lays_out_at_the_size_of_the_image_in_the_file() {
    let image = RgbaImage::from_fn(6, 4, |_x, _y| [0, 0, 0, 255].into());
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(image.as_raw(), 6, 4, ColorType::Rgba8.into())
        .unwrap();
    let path = std::env::temp_dir().join(format!("floem-img-from-path-{}.png", std::process::id()));
    std::fs::write(&path, bytes).unwrap();

    let root = TestRoot::new();
    let file = path.clone();
    let img = Img::from_path(move || file.clone());
    let img_id = img.view_id();
    let view = Stack::new()
        .children(img)
        .style(|s| s.items_start().size(200.0, 200.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    std::fs::remove_file(&path).unwrap();

    let rect = img_id.get_content_rect_local();
    assert_eq!((rect.width(), rect.height()), (6.0, 4.0));
}

#[test]
fn value_container_new_holds_its_child_and_reports_source_changes_to_on_update() {
    let root = TestRoot::new();
    let source = RwSignal::new(1);
    let reported = Rc::new(RefCell::new(Vec::new()));
    let sink = reported.clone();
    let container = ValueContainer::new(sized(30.0, 20.0), move || source.get())
        .on_update(move |v| sink.borrow_mut().push(v));
    let container_id = container.view_id();
    let view = Stack::new()
        .children(container)
        .style(|s| s.items_start().size(200.0, 200.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);

    assert_eq!(container_id.children().len(), 1);
    let rect = harness.get_layout_rect(container_id);
    assert_eq!((rect.width(), rect.height()), (30.0, 20.0));

    source.set(2);
    harness.rebuild();
    assert_eq!(*reported.borrow(), vec![2]);
}

#[test]
fn tooltip_new_holds_its_child_and_has_the_container_class() {
    let root = TestRoot::new();
    let tooltip = Tooltip::new(sized(50.0, 50.0), || Label::new("tip"));
    let tooltip_id = tooltip.view_id();
    let view = Stack::new().children(tooltip).style(|s| {
        s.items_start()
            .size(200.0, 200.0)
            .class(TooltipContainerClass, |s| s.padding(5.0))
    });
    let harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);

    assert_eq!(tooltip_id.children().len(), 1);
    let rect = harness.get_layout_rect(tooltip_id);
    assert_eq!((rect.width(), rect.height()), (60.0, 60.0));
}

#[test]
#[serial]
fn text_editor_with_key_handler_sends_key_presses_to_the_handler() {
    let root = TestRoot::new();
    let handled = Rc::new(RefCell::new(Vec::new()));
    let sink = handled.clone();
    let editor = TextEditor::with_key_handler("abc", move |_editor, keypress| {
        sink.borrow_mut().push(format!("{:?}", keypress.key));
        CommandExecuted::Yes
    })
    .style(|s| s.size(200.0, 100.0));
    let mut harness = HeadlessHarness::new_with_size(root, editor, 200.0, 100.0);

    harness.click(100.0, 50.0);
    harness.rebuild();
    harness.key_press(Key::Character("x".into()), Code::KeyX, Modifiers::default());

    assert!(
        handled.borrow().iter().any(|k| k.contains('x')),
        "handler saw {:?}",
        handled.borrow()
    );
}
