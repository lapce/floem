//! View constructors take their data as a value, shown as given, or as a closure, shown and
//! followed when what it read changes.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use floem::text::{Attrs, AttrsList};
use floem::unit::Pct;
use floem::views::dropdown::Dropdown;
use floem::views::slider::Slider;
use floem::views::{Checkbox, Img, Label, RadioButton, RichText, Tab, ToggleButton};
use floem_test::accesskit::{Role, Toggled};
use floem_test::kittest::Queryable;
use floem_test::prelude::*;
use floem_test::{AccessibilityExt, TestRoot};
use image::{ColorType, ImageEncoder, RgbaImage, codecs::png::PngEncoder};
use serial_test::serial;

const CHECK_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"/>"#;

fn harness(root: TestRoot, view: impl IntoView + 'static) -> HeadlessHarness {
    HeadlessHarness::new_with_size(root, view, 400.0, 400.0)
}

fn label_values(harness: &HeadlessHarness) -> Vec<Option<String>> {
    let tree = harness.accessibility_tree();
    tree.get_all_by_role(Role::Label)
        .map(|n| n.value().map(|v| v.to_string()))
        .collect()
}

fn toggled(harness: &HeadlessHarness, role: Role) -> Vec<Option<Toggled>> {
    let tree = harness.accessibility_tree();
    tree.get_all_by_role(role).map(|n| n.toggled()).collect()
}

fn slider_values(harness: &HeadlessHarness) -> Vec<Option<f64>> {
    let tree = harness.accessibility_tree();
    tree.get_all_by_role(Role::Slider)
        .map(|n| n.data().numeric_value())
        .collect()
}

fn combo_values(harness: &HeadlessHarness) -> Vec<Option<String>> {
    let tree = harness.accessibility_tree();
    tree.get_all_by_role(Role::ComboBox)
        .map(|n| n.value().map(|v| v.to_string()))
        .collect()
}

fn s(text: &str) -> Option<String> {
    Some(text.to_string())
}

// Label

#[test]
#[serial]
fn label_new_shows_a_value_and_follows_a_closure() {
    let root = TestRoot::new();
    let text = RwSignal::new("one".to_string());
    let view = Stack::new().children((
        Label::new("fixed"),
        Label::new(42),
        Label::new(move || text.get()),
    ));
    let mut harness = harness(root, view);
    assert_eq!(label_values(&harness), vec![s("fixed"), s("42"), s("one")]);

    text.set("two".to_string());
    harness.rebuild();
    assert_eq!(label_values(&harness), vec![s("fixed"), s("42"), s("two")]);
}

#[test]
#[serial]
#[allow(deprecated)]
fn label_with_id_shows_a_value_and_follows_a_closure() {
    let root = TestRoot::new();
    let text = RwSignal::new(1);
    let view = Stack::new().children((
        Label::with_id(ViewId::new(), "fixed"),
        Label::with_id(ViewId::new(), move || text.get()),
    ));
    let mut harness = harness(root, view);
    assert_eq!(label_values(&harness), vec![s("fixed"), s("1")]);

    text.set(2);
    harness.rebuild();
    assert_eq!(label_values(&harness), vec![s("fixed"), s("2")]);
}

#[test]
#[serial]
#[allow(deprecated)]
fn label_derived_builds_what_label_new_with_the_closure_builds() {
    let root = TestRoot::new();
    let text = RwSignal::new("one".to_string());
    let view = Stack::new().children((
        Label::new(move || text.get()),
        Label::derived(move || text.get()),
    ));
    let mut harness = harness(root, view);
    assert_eq!(label_values(&harness), vec![s("one"), s("one")]);

    text.set("two".to_string());
    harness.rebuild();
    assert_eq!(label_values(&harness), vec![s("two"), s("two")]);
}

// Checkbox

#[test]
#[serial]
fn checkbox_checked_is_a_value_or_a_followed_closure() {
    use Toggled::{False, True};
    let root = TestRoot::new();
    let on = RwSignal::new(false);
    let view = Stack::new().children((
        Checkbox::new(true),
        Checkbox::new(move || on.get()),
        Checkbox::new_custom(true, CHECK_SVG),
        Checkbox::new_custom(move || on.get(), CHECK_SVG),
        Checkbox::labeled(true, "a"),
        Checkbox::labeled(move || on.get(), "b"),
        Checkbox::custom_labeled(true, "c", CHECK_SVG),
        Checkbox::custom_labeled(move || on.get(), "d", CHECK_SVG),
    ));
    let mut harness = harness(root, view);
    let expect = |b: Toggled| -> Vec<Option<Toggled>> {
        [True, b, True, b, True, b, True, b]
            .into_iter()
            .map(Some)
            .collect()
    };
    assert_eq!(toggled(&harness, Role::CheckBox), expect(False));

    on.set(true);
    harness.rebuild();
    assert_eq!(toggled(&harness, Role::CheckBox), expect(True));
}

#[test]
#[serial]
fn checkbox_label_is_a_value_or_a_followed_closure() {
    let root = TestRoot::new();
    let text = RwSignal::new("one".to_string());
    let rw = RwSignal::new(false);
    let view = Stack::new().children((
        Checkbox::labeled(false, "a"),
        Checkbox::labeled(false, move || text.get()),
        Checkbox::custom_labeled(false, "b", CHECK_SVG),
        Checkbox::custom_labeled(false, move || text.get(), CHECK_SVG),
        Checkbox::labeled_rw(rw, "c"),
        Checkbox::labeled_rw(rw, move || text.get()),
        Checkbox::custom_labeled_rw(rw, "d", CHECK_SVG),
        Checkbox::custom_labeled_rw(rw, move || text.get(), CHECK_SVG),
    ));
    let mut harness = harness(root, view);
    let expect = |t: &str| vec![s("a"), s(t), s("b"), s(t), s("c"), s(t), s("d"), s(t)];
    assert_eq!(label_values(&harness), expect("one"));

    text.set("two".to_string());
    harness.rebuild();
    assert_eq!(label_values(&harness), expect("two"));
}

// Radio button

#[test]
#[serial]
fn radio_button_actual_value_is_a_value_or_a_followed_closure() {
    use Toggled::{False, True};
    let root = TestRoot::new();
    let actual = RwSignal::new(2);
    let view = Stack::new().children((
        RadioButton::new(1, 1),
        RadioButton::new(1, move || actual.get()),
        RadioButton::new_labeled(1, 2, "a"),
        RadioButton::new_labeled(1, move || actual.get(), "b"),
    ));
    let mut harness = harness(root, view);
    assert_eq!(
        toggled(&harness, Role::RadioButton),
        vec![Some(True), Some(False), Some(False), Some(False)]
    );

    actual.set(1);
    harness.rebuild();
    assert_eq!(
        toggled(&harness, Role::RadioButton),
        vec![Some(True), Some(True), Some(False), Some(True)]
    );
}

#[test]
#[serial]
fn radio_button_label_is_a_value_or_a_followed_closure() {
    let root = TestRoot::new();
    let text = RwSignal::new("one".to_string());
    let value = RwSignal::new(1);
    let view = Stack::new().children((
        RadioButton::new_labeled(1, 1, "a"),
        RadioButton::new_labeled(1, 1, move || text.get()),
        RadioButton::new_labeled_get(1, value, "b"),
        RadioButton::new_labeled_get(1, value, move || text.get()),
        RadioButton::new_labeled_rw(1, value, "c"),
        RadioButton::new_labeled_rw(1, value, move || text.get()),
    ));
    let mut harness = harness(root, view);
    let expect = |t: &str| vec![s("a"), s(t), s("b"), s(t), s("c"), s(t)];
    assert_eq!(label_values(&harness), expect("one"));

    text.set("two".to_string());
    harness.rebuild();
    assert_eq!(label_values(&harness), expect("two"));
}

// Toggle button

#[test]
#[serial]
fn toggle_button_state_is_a_value_or_a_followed_closure() {
    use Toggled::{False, True};
    let root = TestRoot::new();
    let on = RwSignal::new(false);
    let view =
        Stack::new().children((ToggleButton::new(true), ToggleButton::new(move || on.get())));
    let mut harness = harness(root, view);
    assert_eq!(
        toggled(&harness, Role::Switch),
        vec![Some(True), Some(False)]
    );

    on.set(true);
    harness.rebuild();
    assert_eq!(
        toggled(&harness, Role::Switch),
        vec![Some(True), Some(True)]
    );
}

// Slider

fn sliders(views: impl IntoViewIter + 'static) -> impl IntoView {
    Stack::vertical().children(views).style(|s| s.width(200.0))
}

#[test]
#[serial]
fn slider_new_takes_a_percent_as_a_pct_f32_f64_or_i32() {
    let root = TestRoot::new();
    let view = sliders((
        Slider::new(Pct(10.0)),
        Slider::new(20.0f32),
        Slider::new(30.0f64),
        Slider::new(40i32),
    ));
    let harness = harness(root, view);
    assert_eq!(
        slider_values(&harness),
        vec![Some(10.0), Some(20.0), Some(30.0), Some(40.0)]
    );
}

#[test]
#[serial]
fn slider_new_follows_a_closure_returning_a_pct_f32_f64_or_i32() {
    let root = TestRoot::new();
    let percent = RwSignal::new(10.0f64);
    let view = sliders((
        Slider::new(move || Pct(percent.get())),
        Slider::new(move || percent.get() as f32),
        Slider::new(move || percent.get()),
        Slider::new(move || percent.get() as i32),
    ));
    let mut harness = harness(root, view);
    assert_eq!(slider_values(&harness), vec![Some(10.0); 4]);

    percent.set(60.0);
    harness.rebuild();
    assert_eq!(slider_values(&harness), vec![Some(60.0); 4]);
}

#[test]
#[serial]
fn slider_new_ranged_value_is_a_value_or_a_followed_closure() {
    let root = TestRoot::new();
    let value = RwSignal::new(5.0);
    let view = sliders((
        Slider::new_ranged(20.0, 0.0..=50.0),
        Slider::new_ranged(move || value.get(), 0.0..=50.0),
    ));
    let mut harness = harness(root, view);
    assert_eq!(slider_values(&harness), vec![Some(20.0), Some(5.0)]);

    value.set(35.0);
    harness.rebuild();
    assert_eq!(slider_values(&harness), vec![Some(20.0), Some(35.0)]);
}

// Dropdown

const FRUIT: [&str; 3] = ["apple", "banana", "cherry"];

#[test]
#[serial]
fn dropdown_new_active_item_is_a_value_or_a_followed_closure() {
    let root = TestRoot::new();
    let active = RwSignal::new("apple");
    let view = Stack::new().children((
        Dropdown::new("banana", FRUIT),
        Dropdown::new(move || active.get(), FRUIT),
    ));
    let mut harness = harness(root, view);
    assert_eq!(combo_values(&harness), vec![s("banana"), s("apple")]);

    active.set("cherry");
    harness.rebuild();
    assert_eq!(combo_values(&harness), vec![s("banana"), s("cherry")]);
}

#[test]
#[serial]
fn dropdown_custom_active_item_is_a_value_or_a_followed_closure() {
    let root = TestRoot::new();
    let active = RwSignal::new(1);
    let fixed_shown = Rc::new(RefCell::new(Vec::new()));
    let closure_shown = Rc::new(RefCell::new(Vec::new()));
    let main_view = |shown: Rc<RefCell<Vec<i32>>>| {
        move |item: i32| {
            shown.borrow_mut().push(item);
            Label::new(item).into_any()
        }
    };
    let list_item = |item: &i32| Label::new(*item).into_any();
    let view = Stack::new().children((
        Dropdown::custom(2, main_view(fixed_shown.clone()), [1, 2, 3], list_item),
        Dropdown::custom(
            move || active.get(),
            main_view(closure_shown.clone()),
            [1, 2, 3],
            list_item,
        ),
    ));
    let mut harness = harness(root, view);
    assert_eq!(fixed_shown.borrow().last(), Some(&2));
    assert_eq!(closure_shown.borrow().last(), Some(&1));

    active.set(3);
    harness.rebuild();
    assert_eq!(fixed_shown.borrow().last(), Some(&2));
    assert_eq!(closure_shown.borrow().last(), Some(&3));
}

// Tab

/// A tab view over three children of heights 10, 20 and 30, with the ids of the children built.
fn tab<M>(
    active: impl floem::view::IntoValue<Option<usize>, M>,
    ids: Rc<RefCell<Vec<ViewId>>>,
) -> impl IntoView {
    Tab::new(
        active,
        || vec![1.0, 2.0, 3.0],
        |h: &f64| *h as i32,
        move |h: f64| {
            let view = Empty::new().style(move |s| s.width(10.0).height(h * 10.0));
            ids.borrow_mut().push(view.view_id());
            view
        },
    )
}

fn shown_heights(ids: &Rc<RefCell<Vec<ViewId>>>) -> Vec<f64> {
    ids.borrow()
        .iter()
        .filter_map(|id| id.get_layout())
        .map(|layout| layout.size.height as f64)
        .filter(|h| *h > 0.0)
        .collect()
}

#[test]
#[serial]
fn tab_active_index_is_a_value_or_a_followed_closure() {
    let root = TestRoot::new();
    let active = RwSignal::new(Some(0));
    let fixed_ids = Rc::new(RefCell::new(Vec::new()));
    let closure_ids = Rc::new(RefCell::new(Vec::new()));
    let view = Stack::new().children((
        tab(Some(1), fixed_ids.clone()),
        tab(move || active.get(), closure_ids.clone()),
    ));
    let mut harness = harness(root, view);
    harness.rebuild();
    assert_eq!(shown_heights(&fixed_ids), vec![20.0]);
    assert_eq!(shown_heights(&closure_ids), vec![10.0]);

    active.set(Some(2));
    harness.rebuild();
    assert_eq!(shown_heights(&fixed_ids), vec![20.0]);
    assert_eq!(shown_heights(&closure_ids), vec![30.0]);
}

// Img

fn png(width: u32, height: u32) -> Vec<u8> {
    let image = RgbaImage::from_fn(width, height, |_x, _y| [0, 0, 0, 255].into());
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(image.as_raw(), width, height, ColorType::Rgba8.into())
        .unwrap();
    bytes
}

fn img_size(root: TestRoot, img: Img) -> (f64, f64) {
    let img_id = img.view_id();
    let view = Stack::new()
        .children(img)
        .style(|s| s.items_start().size(200.0, 200.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    harness.rebuild();
    let rect = img_id.get_content_rect_local();
    (rect.width(), rect.height())
}

#[test]
#[serial]
fn img_new_takes_the_image_bytes_as_a_value() {
    let root = TestRoot::new();
    assert_eq!(img_size(root, Img::new(png(7, 5))), (7.0, 5.0));
}

#[test]
#[serial]
fn img_from_path_takes_the_path_as_a_value() {
    let path = std::env::temp_dir().join(format!("floem-img-value-{}.png", std::process::id()));
    std::fs::write(&path, png(7, 5)).unwrap();
    let root = TestRoot::new();
    let size = img_size(root, Img::from_path(path.clone()));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(size, (7.0, 5.0));
}

// Rich text

#[test]
#[serial]
fn rich_text_new_shows_a_value_and_follows_a_closure() {
    let root = TestRoot::new();
    let attrs = || AttrsList::new(Attrs::new());
    let text = RwSignal::new("one".to_string());
    let view = Stack::new().children((
        RichText::new(("fixed".to_string(), attrs())),
        RichText::new(move || (text.get(), attrs())),
    ));
    let mut harness = harness(root, view);
    assert_eq!(label_values(&harness), vec![s("fixed"), s("one")]);

    text.set("two".to_string());
    harness.rebuild();
    assert_eq!(label_values(&harness), vec![s("fixed"), s("two")]);
}

// Closures whose bodies take their type from the parameter

#[test]
#[serial]
#[allow(
    clippy::useless_conversion,
    clippy::redundant_closure,
    clippy::iter_cloned_collect
)]
fn closures_whose_type_comes_from_the_parameter_compile() {
    let root = TestRoot::new();
    let fruit = String::from("apple");
    let bytes = png(1, 1);
    let view = Stack::new().children((
        Stack::new().children((
            Checkbox::new(|| Default::default()),
            Checkbox::new(|| "true".parse().unwrap()),
            Checkbox::new(move || true.into()),
            ToggleButton::new(|| Default::default()),
            ToggleButton::new(|| "false".parse().unwrap()),
        )),
        Stack::new().children((
            Slider::new_ranged(|| Default::default(), 0.0..=1.0),
            Slider::new_ranged(|| "0.5".parse().unwrap(), 0.0..=1.0),
            Slider::new_ranged(|| 0.5f32.into(), 0.0..=1.0),
        )),
        Stack::new().children((
            RadioButton::new(String::new(), || Default::default()),
            RadioButton::new(String::new(), || "a".parse().unwrap()),
            RadioButton::new(String::new(), || "a".into()),
            RadioButton::new(String::new(), || ['a'].into_iter().collect()),
            Dropdown::new(|| Default::default(), [fruit.clone()]),
            Dropdown::new(|| "apple".parse().unwrap(), [fruit.clone()]),
            Dropdown::new(|| "apple".into(), [fruit.clone()]),
            Dropdown::new(|| ['a'].into_iter().collect(), [fruit]),
        )),
        Stack::new().children((
            tab(|| Default::default(), Rc::default()),
            tab(|| "1".parse().ok(), Rc::default()),
            tab(|| 1usize.into(), Rc::default()),
        )),
        Stack::new().children((
            Img::new(|| Default::default()),
            Img::new(move || bytes.iter().copied().collect()),
            Img::new(|| "".into()),
            Img::from_path(|| Default::default()),
            Img::from_path(|| "none.png".parse().unwrap()),
            Img::from_path(|| "none.png".into()),
            Img::from_path(|| ["none.png"].into_iter().collect()),
        )),
    ));
    let _harness = harness(root, view);
}

#[test]
#[serial]
fn a_path_buf_value_and_a_str_value_both_name_the_file() {
    let path = std::env::temp_dir().join(format!("floem-img-str-{}.png", std::process::id()));
    std::fs::write(&path, png(3, 2)).unwrap();
    let as_str = path.to_str().unwrap().to_string();
    let root = TestRoot::new();
    let size = img_size(root, Img::from_path(PathBuf::from(&as_str)));
    let root = TestRoot::new();
    let str_size = img_size(root, Img::from_path(as_str.as_str()));
    std::fs::remove_file(&path).unwrap();
    assert_eq!((size, str_size), ((3.0, 2.0), (3.0, 2.0)));
}
