//! What floem's built-in views report in the semantics tree, and the actions they take.

use std::time::Duration;

use floem::event::{ScrollDelta, ScrollPhase, ScrollSource};
use floem::text::{Attrs, AttrsList};
use floem::unit::Pct;
use floem::views::dropdown::Dropdown;
use floem::views::slider::{Slider, SliderChanged, SliderState};
use floem::views::{
    Button, Checkbox, Img, Label, RadioButton, RichText, Svg, TextArea, TextEditor, TextInput,
    ToggleButton, VirtualStack,
};
use floem_test::accesskit::{
    Action, ActionData, ActionRequest, Point, Role, ScrollUnit, Toggled, TreeId,
};
use floem_test::kittest::Queryable;
use floem_test::prelude::*;
use floem_test::{AccessibilityExt, AccessibilityNode, TestRoot};
use serial_test::serial;
use ui_events::keyboard::{Code, Key, Modifiers};

fn act(harness: &mut HeadlessHarness, node: &AccessibilityNode<'_>, action: Action) -> bool {
    act_with(harness, node, action, None)
}

fn act_with(
    harness: &mut HeadlessHarness,
    node: &AccessibilityNode<'_>,
    action: Action,
    data: Option<ActionData>,
) -> bool {
    let request = ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: node.locate().0,
        data,
    };
    harness.perform_action(request)
}

/// Sends `action` to the single node with `role`.
fn act_on_role(
    harness: &mut HeadlessHarness,
    role: Role,
    action: Action,
    data: Option<ActionData>,
) {
    let target = harness.accessibility_tree().get_by_role(role).locate().0;
    let delivered = harness.perform_action(ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: target,
        data,
    });
    assert!(delivered, "{action:?} on {role:?} delivered");
}

fn toggled(harness: &HeadlessHarness, role: Role) -> Vec<Option<Toggled>> {
    let tree = harness.accessibility_tree();
    tree.get_all_by_role(role).map(|n| n.toggled()).collect()
}

// Text

#[test]
#[serial]
fn a_label_reports_its_full_text_as_its_value() {
    let root = TestRoot::new();
    let label =
        Label::new("A long label that will not fit").style(|s| s.width(30.0).text_ellipsis());
    let harness = HeadlessHarness::new_with_size(root, label, 400.0, 400.0);

    let tree = harness.accessibility_tree();
    let node = tree.get_by_role(Role::Label);
    assert_eq!(
        node.value().as_deref(),
        Some("A long label that will not fit")
    );
}

#[test]
#[serial]
fn a_label_follows_its_text() {
    let root = TestRoot::new();
    let text = RwSignal::new("one".to_string());
    let mut harness =
        HeadlessHarness::new_with_size(root, Label::new(move || text.get()), 400.0, 400.0);

    text.set("two".to_string());
    harness.rebuild();
    let tree = harness.accessibility_tree();
    assert_eq!(
        tree.get_by_role(Role::Label).value().as_deref(),
        Some("two")
    );
}

#[test]
#[serial]
fn rich_text_reports_its_plain_text_as_its_value() {
    let root = TestRoot::new();
    let attrs = || AttrsList::new(Attrs::new());
    let view = RichText::new(move || ("Rich words".to_string(), attrs()));
    let harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);

    let tree = harness.accessibility_tree();
    assert_eq!(
        tree.get_by_role(Role::Label).value().as_deref(),
        Some("Rich words")
    );
}

// Buttons and toggles

#[test]
#[serial]
fn a_button_is_named_by_its_label() {
    let root = TestRoot::new();
    let harness =
        HeadlessHarness::new_with_size(root, Button::new().children("Save"), 400.0, 400.0);

    let tree = harness.accessibility_tree();
    let button = tree.get_by_role_and_label(Role::Button, "Save");
    assert_eq!(
        button.data().label(),
        None,
        "the name is not copied onto the button"
    );
}

#[test]
#[serial]
fn every_checkbox_constructor_reports_its_checked_state() {
    let root = TestRoot::new();
    let rw = RwSignal::new(true);
    let labeled_rw = RwSignal::new(false);
    let view = Stack::new().children((
        Checkbox::new(|| true),
        Checkbox::new_rw(rw),
        Checkbox::new(|| false).label(|| "Closure"),
        Checkbox::new_rw(labeled_rw).label(|| "Signal"),
    ));
    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);

    use Toggled::{False, True};
    assert_eq!(
        toggled(&harness, Role::CheckBox),
        vec![Some(True), Some(True), Some(False), Some(False)]
    );

    rw.set(false);
    labeled_rw.set(true);
    harness.rebuild();
    assert_eq!(
        toggled(&harness, Role::CheckBox),
        vec![Some(True), Some(False), Some(False), Some(True)]
    );
}

#[test]
#[serial]
fn a_checkbox_node_is_the_one_that_takes_focus() {
    let root = TestRoot::new();
    let view = Stack::new().children((
        Checkbox::new_rw(RwSignal::new(false)),
        Checkbox::new_rw(RwSignal::new(false)).label(|| "Wrap"),
    ));
    let harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);

    let tree = harness.accessibility_tree();
    for node in tree.get_all_by_role(Role::CheckBox) {
        assert!(node.data().supports_action(Action::Focus), "{node:?}");
    }
    assert_eq!(
        tree.get_by_role_and_label(Role::CheckBox, "Wrap")
            .data()
            .label(),
        None,
        "named by its label child"
    );
}

#[test]
#[serial]
fn click_on_a_checkbox_toggles_it() {
    let root = TestRoot::new();
    let checked = RwSignal::new(false);
    let mut harness = HeadlessHarness::new_with_size(
        root,
        Checkbox::new_rw(checked).label(|| "Wrap"),
        400.0,
        400.0,
    );

    act_on_role(&mut harness, Role::CheckBox, Action::Click, None);
    assert!(checked.get_untracked());
    assert_eq!(toggled(&harness, Role::CheckBox), vec![Some(Toggled::True)]);
}

#[test]
#[serial]
fn an_apps_label_on_an_unlabelled_checkbox_names_it_and_changes_nothing_else() {
    let root = TestRoot::new();
    let checked = RwSignal::new(true);
    let view = Checkbox::new_rw(checked).accessible_label("Wrap lines");
    let harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);

    let tree = harness.accessibility_tree();
    let node = tree.get_by_role_and_label(Role::CheckBox, "Wrap lines");
    assert_eq!(node.toggled(), Some(Toggled::True));
}

#[test]
#[serial]
fn a_radio_button_reports_whether_it_is_selected() {
    let root = TestRoot::new();
    let rw = RwSignal::new(2);
    let view = Stack::new().children((
        RadioButton::new(1, || 1),
        RadioButton::new(1, move || rw.get()),
        RadioButton::new_rw(2, rw),
        RadioButton::new(1, || 2).label(|| "Closure"),
        RadioButton::new(2, move || rw.get()).label(|| "Get"),
        RadioButton::new_rw(3, rw).label(|| "Signal"),
    ));
    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);

    use Toggled::{False, True};
    assert_eq!(
        toggled(&harness, Role::RadioButton),
        vec![
            Some(True),
            Some(False),
            Some(True),
            Some(False),
            Some(True),
            Some(False)
        ]
    );

    rw.set(3);
    harness.rebuild();
    assert_eq!(
        toggled(&harness, Role::RadioButton),
        vec![
            Some(True),
            Some(False),
            Some(False),
            Some(False),
            Some(False),
            Some(True)
        ]
    );
}

#[test]
#[serial]
fn a_labelled_radio_button_is_named_by_its_label_and_click_selects_it() {
    let root = TestRoot::new();
    let value = RwSignal::new(1);
    let view = Stack::new().children((
        RadioButton::new_rw(1, value).label(|| "One"),
        RadioButton::new_rw(2, value).label(|| "Two"),
    ));
    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);

    let tree = harness.accessibility_tree();
    let two = tree.get_by_role_and_label(Role::RadioButton, "Two");
    assert!(two.data().supports_action(Action::Focus));
    assert!(act(&mut harness, &two, Action::Click));
    assert_eq!(value.get_untracked(), 2);
    let tree = harness.accessibility_tree();
    assert_eq!(
        tree.get_by_role_and_label(Role::RadioButton, "Two")
            .toggled(),
        Some(Toggled::True)
    );
}

#[test]
#[serial]
fn a_toggle_button_is_a_switch_and_click_toggles_it() {
    let root = TestRoot::new();
    let on = RwSignal::new(false);
    let mut harness = HeadlessHarness::new_with_size(root, ToggleButton::new_rw(on), 400.0, 400.0);

    let tree = harness.accessibility_tree();
    let switch = tree.get_by_role(Role::Switch);
    assert_eq!(switch.toggled(), Some(Toggled::False));
    assert!(switch.data().supports_action(Action::Click));

    act_on_role(&mut harness, Role::Switch, Action::Click, None);
    assert!(on.get_untracked());
    assert_eq!(toggled(&harness, Role::Switch), vec![Some(Toggled::True)]);

    on.set(false);
    harness.rebuild();
    assert_eq!(toggled(&harness, Role::Switch), vec![Some(Toggled::False)]);
}

// Slider

fn slider(value: RwSignal<f64>, step: Option<f64>) -> impl IntoView {
    let slider = Slider::new_ranged(move || value.get(), 0.0..=50.0)
        .on_event_stop(SliderChanged::listener(), move |_, state: &SliderState| {
            value.set(state.value)
        })
        .style(|s| s.width(200.0));
    match step {
        Some(step) => slider.step(step),
        None => slider,
    }
}

/// Value, minimum, maximum, step and jump.
type SliderNumbers = (
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
);

fn slider_numbers(harness: &HeadlessHarness) -> SliderNumbers {
    let tree = harness.accessibility_tree();
    let node = tree.get_by_role(Role::Slider);
    let data = node.data();
    (
        data.numeric_value(),
        data.min_numeric_value(),
        data.max_numeric_value(),
        data.numeric_value_step(),
        data.numeric_value_jump(),
    )
}

#[test]
#[serial]
fn a_slider_reports_its_value_range_step_and_jump() {
    let root = TestRoot::new();
    let value = RwSignal::new(10.0);
    let mut harness = HeadlessHarness::new_with_size(root, slider(value, None), 400.0, 400.0);

    assert_eq!(
        slider_numbers(&harness),
        (Some(10.0), Some(0.0), Some(50.0), Some(5.0), Some(5.0)),
        "step and jump are a tenth of the range"
    );

    value.set(20.0);
    harness.rebuild();
    assert_eq!(slider_numbers(&harness).0, Some(20.0));
}

#[test]
#[serial]
fn increment_and_decrement_move_a_slider_by_its_reported_step() {
    let root = TestRoot::new();
    let value = RwSignal::new(10.0);
    let mut harness = HeadlessHarness::new_with_size(root, slider(value, None), 400.0, 400.0);

    act_on_role(&mut harness, Role::Slider, Action::Increment, None);
    assert_eq!(value.get_untracked(), 15.0);
    act_on_role(&mut harness, Role::Slider, Action::Decrement, None);
    act_on_role(&mut harness, Role::Slider, Action::Decrement, None);
    assert_eq!(value.get_untracked(), 5.0);
    act_on_role(&mut harness, Role::Slider, Action::Decrement, None);
    act_on_role(&mut harness, Role::Slider, Action::Decrement, None);
    assert_eq!(value.get_untracked(), 0.0, "clamped at the minimum");
    assert_eq!(slider_numbers(&harness).0, Some(0.0));
}

#[test]
#[serial]
fn a_slider_with_a_step_moves_and_snaps_by_it() {
    let root = TestRoot::new();
    let value = RwSignal::new(10.0);
    let mut harness = HeadlessHarness::new_with_size(root, slider(value, Some(2.0)), 400.0, 400.0);

    assert_eq!(slider_numbers(&harness).3, Some(2.0), "the reported step");
    assert_eq!(
        slider_numbers(&harness).4,
        Some(5.0),
        "the jump stays a tenth"
    );
    act_on_role(&mut harness, Role::Slider, Action::Increment, None);
    assert_eq!(value.get_untracked(), 12.0);

    act_on_role(
        &mut harness,
        Role::Slider,
        Action::SetValue,
        Some(ActionData::NumericValue(13.3)),
    );
    assert_eq!(value.get_untracked(), 14.0, "snapped to the step");

    act_on_role(
        &mut harness,
        Role::Slider,
        Action::SetValue,
        Some(ActionData::NumericValue(49.5)),
    );
    act_on_role(&mut harness, Role::Slider, Action::Increment, None);
    assert_eq!(value.get_untracked(), 50.0, "clamped at the maximum");
}

#[test]
#[serial]
fn set_value_on_a_slider_clamps_to_its_range() {
    let root = TestRoot::new();
    let value = RwSignal::new(10.0);
    let mut harness = HeadlessHarness::new_with_size(root, slider(value, None), 400.0, 400.0);

    act_on_role(
        &mut harness,
        Role::Slider,
        Action::SetValue,
        Some(ActionData::NumericValue(33.0)),
    );
    assert_eq!(value.get_untracked(), 33.0);
    act_on_role(
        &mut harness,
        Role::Slider,
        Action::SetValue,
        Some(ActionData::NumericValue(80.0)),
    );
    assert_eq!(value.get_untracked(), 50.0);
    act_on_role(
        &mut harness,
        Role::Slider,
        Action::SetValue,
        Some(ActionData::NumericValue(-3.0)),
    );
    assert_eq!(value.get_untracked(), 0.0);
    assert_eq!(slider_numbers(&harness).0, Some(0.0));
}

#[test]
#[serial]
fn a_slider_off_zero_reports_and_moves_within_its_range() {
    let root = TestRoot::new();
    let value = RwSignal::new(20.0);
    let percent = RwSignal::new(Pct(0.0));
    let view = Slider::new_ranged(move || value.get(), 10.0..=60.0)
        .on_event_stop(SliderChanged::listener(), move |_, state: &SliderState| {
            value.set(state.value);
            percent.set(state.pct);
        })
        .style(|s| s.width(200.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);

    assert_eq!(
        slider_numbers(&harness),
        (Some(20.0), Some(10.0), Some(60.0), Some(5.0), Some(5.0))
    );
    act_on_role(&mut harness, Role::Slider, Action::Increment, None);
    assert_eq!(value.get_untracked(), 25.0);
    assert_eq!(slider_numbers(&harness).0, Some(25.0));
    assert_eq!(
        percent.get_untracked(),
        Pct(30.0),
        "the emitted state's percent"
    );
    act_on_role(
        &mut harness,
        Role::Slider,
        Action::SetValue,
        Some(ActionData::NumericValue(5.0)),
    );
    assert_eq!(value.get_untracked(), 10.0, "clamped at the minimum");
}

#[test]
#[serial]
fn an_action_on_a_percent_slider_moves_its_percent() {
    let root = TestRoot::new();
    let percent = RwSignal::new(Pct(30.0));
    let view = Slider::new_rw(percent).style(|s| s.width(200.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);

    act_on_role(&mut harness, Role::Slider, Action::Increment, None);
    assert_eq!(percent.get_untracked(), Pct(40.0));
    assert_eq!(slider_numbers(&harness).0, Some(40.0));
}

// Text input and editor

#[test]
#[serial]
fn a_text_input_reports_its_text_and_placeholder() {
    let root = TestRoot::new();
    let text = RwSignal::new(String::new());
    let input = TextInput::new_rw(text)
        .placeholder("Name")
        .style(|s| s.width(200.0));
    let mut harness = HeadlessHarness::new_with_size(root, input, 400.0, 400.0);

    let tree = harness.accessibility_tree();
    let node = tree.get_by_role(Role::TextInput);
    assert_eq!(node.value().as_deref(), Some(""));
    assert_eq!(node.data().placeholder(), Some("Name"));

    text.set("Ada".to_string());
    harness.rebuild();
    let tree = harness.accessibility_tree();
    assert_eq!(
        tree.get_by_role(Role::TextInput).value().as_deref(),
        Some("Ada")
    );
}

#[test]
#[serial]
fn set_value_and_replace_selected_text_write_a_text_inputs_signal() {
    let root = TestRoot::new();
    let text = RwSignal::new("old".to_string());
    let input = TextInput::new_rw(text).style(|s| s.width(200.0));
    let mut harness = HeadlessHarness::new_with_size(root, input, 400.0, 400.0);

    act_on_role(
        &mut harness,
        Role::TextInput,
        Action::SetValue,
        Some(ActionData::Value("new".into())),
    );
    assert_eq!(text.get_untracked(), "new");
    act_on_role(
        &mut harness,
        Role::TextInput,
        Action::ReplaceSelectedText,
        Some(ActionData::Value("er".into())),
    );
    assert_eq!(
        text.get_untracked(),
        "newer",
        "inserted at the caret, which SetValue left at the end"
    );
    act_on_role(
        &mut harness,
        Role::TextInput,
        Action::ReplaceSelectedText,
        Some(ActionData::Value("st".into())),
    );
    assert_eq!(
        text.get_untracked(),
        "newerst",
        "the caret moved past the inserted text"
    );
    let tree = harness.accessibility_tree();
    assert_eq!(
        tree.get_by_role(Role::TextInput).value().as_deref(),
        Some("newerst")
    );
}

#[test]
#[serial]
fn replace_selected_text_leaves_the_caret_after_the_inserted_text() {
    let root = TestRoot::new();
    let text = RwSignal::new(String::new());
    let input = TextInput::new_rw(text).style(|s| s.width(200.0));
    let mut harness = HeadlessHarness::new_with_size(root, input, 400.0, 400.0);

    for piece in ["ab", "cd"] {
        act_on_role(
            &mut harness,
            Role::TextInput,
            Action::ReplaceSelectedText,
            Some(ActionData::Value(piece.into())),
        );
    }
    assert_eq!(text.get_untracked(), "abcd");
}

#[test]
#[serial]
fn replace_selected_text_replaces_the_selection() {
    let root = TestRoot::new();
    let text = RwSignal::new("abc".to_string());
    let input = TextInput::new_rw(text).style(|s| s.width(200.0).keyboard_navigable());
    let id = input.id();
    let mut harness = HeadlessHarness::new_with_size(root, input, 400.0, 400.0);
    id.request_focus();
    harness.rebuild();
    harness.key_press(
        Key::Character("a".into()),
        Code::KeyA,
        if cfg!(target_os = "macos") {
            Modifiers::META
        } else {
            Modifiers::CONTROL
        },
    );

    act_on_role(
        &mut harness,
        Role::TextInput,
        Action::ReplaceSelectedText,
        Some(ActionData::Value("xyz".into())),
    );
    assert_eq!(text.get_untracked(), "xyz");

    harness.key_press(
        Key::Named(NamedKey::ArrowLeft),
        Code::ArrowLeft,
        Modifiers::SHIFT,
    );
    act_on_role(
        &mut harness,
        Role::TextInput,
        Action::ReplaceSelectedText,
        Some(ActionData::Value("".into())),
    );
    assert_eq!(text.get_untracked(), "xy");
}

#[test]
#[serial]
fn a_text_area_is_one_node_that_reports_its_text_and_takes_another() {
    let root = TestRoot::new();
    let text = RwSignal::new(String::new());
    // The text scrolls, and the scroll view in the area is hidden from a screen reader.
    let area = TextArea::new_rw(text)
        .placeholder("Message")
        .style(|s| s.width(200.0).max_height(60.0));
    let mut harness = HeadlessHarness::new_with_size(root, area, 400.0, 400.0);

    let tree = harness.accessibility_tree();
    let node = tree.get_by_role(Role::MultilineTextInput);
    assert_eq!(node.value().as_deref(), Some(""));
    assert_eq!(node.data().placeholder(), Some("Message"));

    let long = "a line\n".repeat(20);
    act_on_role(
        &mut harness,
        Role::MultilineTextInput,
        Action::SetValue,
        Some(ActionData::Value(long.as_str().into())),
    );
    assert_eq!(text.get_untracked(), long);
    act_on_role(
        &mut harness,
        Role::MultilineTextInput,
        Action::ReplaceSelectedText,
        Some(ActionData::Value("the\nend".into())),
    );
    assert_eq!(text.get_untracked(), format!("{long}the\nend"));

    let tree = harness.accessibility_tree();
    let node = tree.get_by_role(Role::MultilineTextInput);
    assert_eq!(node.value(), Some(text.get_untracked()));
    assert!(node.children().all(|inside| inside.data().is_hidden()));
}

#[test]
#[serial]
fn a_text_editor_reports_its_document_on_the_node_that_takes_focus() {
    let root = TestRoot::new();
    let editor = TextEditor::new("first line\nsecond line").style(|s| s.size(300.0, 200.0));
    let harness = HeadlessHarness::new_with_size(root, editor, 400.0, 400.0);

    let tree = harness.accessibility_tree();
    let nodes: Vec<_> = tree.get_all_by_role(Role::MultilineTextInput).collect();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].value().as_deref(), Some("first line\nsecond line"));
}

// Dropdown and lists

fn dropdown(value: RwSignal<&'static str>) -> impl IntoView {
    Dropdown::new_rw(value, vec!["apple", "banana", "cherry"]).style(|s| s.width(150.0))
}

#[test]
#[serial]
fn a_dropdown_is_a_combo_box_that_expand_and_collapse_open_and_close() {
    let root = TestRoot::new();
    let value = RwSignal::new("apple");
    let mut harness = HeadlessHarness::new_with_size(root, dropdown(value), 400.0, 400.0);

    let tree = harness.accessibility_tree();
    let combo = tree.get_by_role(Role::ComboBox);
    assert_eq!(combo.value().as_deref(), Some("apple"));
    assert_eq!(combo.data().is_expanded(), Some(false));
    assert!(combo.data().controls().is_empty());

    act_on_role(&mut harness, Role::ComboBox, Action::Expand, None);
    let tree = harness.accessibility_tree();
    let combo = tree.get_by_role(Role::ComboBox);
    assert_eq!(combo.data().is_expanded(), Some(true));
    let list = tree.get_by_role(Role::ListBox);
    assert_eq!(
        combo.data().controls(),
        &[list.locate().0],
        "controls names the open list"
    );

    act_on_role(&mut harness, Role::ComboBox, Action::Collapse, None);
    let tree = harness.accessibility_tree();
    assert_eq!(
        tree.get_by_role(Role::ComboBox).data().is_expanded(),
        Some(false)
    );
    assert!(
        tree.query_by_role(Role::ListBox).is_none(),
        "the list is gone"
    );
}

#[test]
#[serial]
fn click_toggles_a_dropdown_and_a_row_click_picks_its_item() {
    let root = TestRoot::new();
    let value = RwSignal::new("apple");
    let mut harness = HeadlessHarness::new_with_size(root, dropdown(value), 400.0, 400.0);

    act_on_role(&mut harness, Role::ComboBox, Action::Click, None);
    let tree = harness.accessibility_tree();
    assert_eq!(
        tree.get_by_role(Role::ComboBox).data().is_expanded(),
        Some(true)
    );
    let rows: Vec<_> = tree.get_all_by_role(Role::ListBoxOption).collect();
    assert_eq!(rows.len(), 3);
    let banana = rows[1].locate().0;
    drop(tree);

    assert!(harness.perform_action(ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: banana,
        data: None,
    }));
    assert_eq!(value.get_untracked(), "banana");
    let tree = harness.accessibility_tree();
    assert_eq!(
        tree.get_by_role(Role::ComboBox).value().as_deref(),
        Some("banana")
    );
}

// Scroll

fn scroll_view() -> impl IntoView {
    Scroll::new(Empty::new().style(|s| s.min_size(300.0, 400.0))).style(|s| s.size(100.0, 100.0))
}

fn offsets(harness: &HeadlessHarness) -> (Option<f64>, Option<f64>) {
    let tree = harness.accessibility_tree();
    let node = tree.get_by_role(Role::ScrollView);
    (node.data().scroll_x(), node.data().scroll_y())
}

#[test]
#[serial]
fn a_step_in_a_wheels_glide_counts_from_where_the_glide_ends() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(root, scroll_view(), 400.0, 400.0);
    let (delta, source) = (ScrollDelta::LineDelta(0.0, -5.0), ScrollSource::Wheel);
    harness.wheel(50.0, 50.0, delta, ScrollPhase::Moved, source);
    harness.advance_clock(Duration::from_millis(1));
    let at = offsets(&harness).1.unwrap();
    assert!((1.0..199.0).contains(&at), "it is on its way: {at}");
    act_on_role(&mut harness, Role::ScrollView, Action::ScrollDown, None);
    assert_eq!(offsets(&harness), (Some(0.0), Some(240.0)));
    act_on_role(&mut harness, Role::ScrollView, Action::ScrollUp, None);
    harness.advance_clock(Duration::from_secs(1));
    assert_eq!(offsets(&harness), (Some(0.0), Some(200.0)));
}

#[test]
#[serial]
fn a_scroll_reports_its_offset_and_range() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(root, scroll_view(), 400.0, 400.0);

    let tree = harness.accessibility_tree();
    let node = tree.get_by_role(Role::ScrollView);
    let data = node.data();
    assert_eq!(
        (
            data.scroll_x_min(),
            data.scroll_x_max(),
            data.scroll_y_min(),
            data.scroll_y_max()
        ),
        (Some(0.0), Some(200.0), Some(0.0), Some(300.0))
    );
    drop(tree);
    assert_eq!(offsets(&harness), (Some(0.0), Some(0.0)));

    harness.scroll_down(50.0, 50.0, 30.0);
    assert!(offsets(&harness).1.unwrap() > 0.0, "a wheel scroll shows");
}

#[test]
#[serial]
fn scroll_actions_move_by_a_line_or_a_page_and_clamp() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(root, scroll_view(), 400.0, 400.0);
    let page = Some(ActionData::ScrollUnit(ScrollUnit::Page));

    act_on_role(&mut harness, Role::ScrollView, Action::ScrollDown, None);
    assert_eq!(offsets(&harness), (Some(0.0), Some(40.0)), "a wheel line");
    act_on_role(
        &mut harness,
        Role::ScrollView,
        Action::ScrollDown,
        page.clone(),
    );
    assert_eq!(offsets(&harness), (Some(0.0), Some(140.0)), "a viewport");
    act_on_role(
        &mut harness,
        Role::ScrollView,
        Action::ScrollRight,
        Some(ActionData::ScrollUnit(ScrollUnit::Item)),
    );
    assert_eq!(offsets(&harness), (Some(40.0), Some(140.0)));
    act_on_role(
        &mut harness,
        Role::ScrollView,
        Action::ScrollRight,
        page.clone(),
    );
    act_on_role(
        &mut harness,
        Role::ScrollView,
        Action::ScrollRight,
        page.clone(),
    );
    assert_eq!(
        offsets(&harness),
        (Some(200.0), Some(140.0)),
        "clamped at the right"
    );
    act_on_role(
        &mut harness,
        Role::ScrollView,
        Action::ScrollUp,
        page.clone(),
    );
    act_on_role(
        &mut harness,
        Role::ScrollView,
        Action::ScrollUp,
        page.clone(),
    );
    assert_eq!(
        offsets(&harness),
        (Some(200.0), Some(0.0)),
        "clamped at the top"
    );
    act_on_role(&mut harness, Role::ScrollView, Action::ScrollLeft, None);
    assert_eq!(offsets(&harness), (Some(160.0), Some(0.0)));
}

#[test]
#[serial]
fn set_scroll_offset_sets_a_scrolls_offset_clamped() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(root, scroll_view(), 400.0, 400.0);

    act_on_role(
        &mut harness,
        Role::ScrollView,
        Action::SetScrollOffset,
        Some(ActionData::SetScrollOffset(Point::new(50.0, 70.0))),
    );
    assert_eq!(offsets(&harness), (Some(50.0), Some(70.0)));
    act_on_role(
        &mut harness,
        Role::ScrollView,
        Action::SetScrollOffset,
        Some(ActionData::SetScrollOffset(Point::new(900.0, 900.0))),
    );
    assert_eq!(offsets(&harness), (Some(200.0), Some(300.0)));
    act_on_role(
        &mut harness,
        Role::ScrollView,
        Action::SetScrollOffset,
        Some(ActionData::SetScrollOffset(Point::new(-5.0, -5.0))),
    );
    assert_eq!(offsets(&harness), (Some(0.0), Some(0.0)));
}

// Images

#[test]
#[serial]
fn images_and_svgs_are_unnamed_images() {
    let root = TestRoot::new();
    let view = Stack::new().children((
        Img::new(Vec::new).style(|s| s.size(10.0, 10.0)),
        Svg::new(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"/>"#)
            .style(|s| s.size(10.0, 10.0)),
        Svg::new(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"/>"#)
            .style(|s| s.size(10.0, 10.0))
            .accessible_label("Logo"),
    ));
    let harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);

    let tree = harness.accessibility_tree();
    let labels: Vec<_> = tree
        .get_all_by_role(Role::Image)
        .map(|n| n.label())
        .collect();
    assert_eq!(labels, vec![None, None, Some("Logo".to_string())]);
}

/// The id of the first child, in the full tree, of the single node with `role`.
fn first_child_of(harness: &HeadlessHarness, role: Role) -> floem_test::accesskit::NodeId {
    let tree = harness.accessibility_tree();
    tree.get_by_role(role).data().children()[0]
}

#[test]
#[serial]
fn a_scroll_ignores_a_scroll_action_aimed_at_its_content() {
    let root = TestRoot::new();
    let mut harness = HeadlessHarness::new_with_size(root, scroll_view(), 400.0, 400.0);
    let content = first_child_of(&harness, Role::ScrollView);

    assert!(harness.perform_action(ActionRequest {
        action: Action::SetScrollOffset,
        target_tree: TreeId::ROOT,
        target_node: content,
        data: Some(ActionData::SetScrollOffset(Point::new(50.0, 70.0))),
    }));
    assert_eq!(offsets(&harness), (Some(0.0), Some(0.0)));
}

#[test]
#[serial]
fn a_dropdown_ignores_a_click_aimed_at_its_preview() {
    let root = TestRoot::new();
    let value = RwSignal::new("apple");
    let mut harness = HeadlessHarness::new_with_size(root, dropdown(value), 400.0, 400.0);
    let preview = first_child_of(&harness, Role::ComboBox);

    assert!(harness.perform_action(ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: preview,
        data: None,
    }));
    let tree = harness.accessibility_tree();
    assert_eq!(
        tree.get_by_role(Role::ComboBox).data().is_expanded(),
        Some(false)
    );
}

#[test]
#[serial]
fn a_plain_virtual_stack_reports_no_list() {
    let root = TestRoot::new();
    let stack = VirtualStack::with_view(|| 0..4usize, |i| Label::new(i).style(|s| s.height(20.0)));
    let view = Scroll::new(stack.style(|s| s.flex_col())).style(|s| s.size(100.0, 200.0));
    let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
    harness.rebuild();

    let tree = harness.accessibility_tree();
    assert_eq!(
        tree.query_all_by_role(Role::Label).count(),
        4,
        "the rows are built"
    );
    assert!(tree.query_by_role(Role::ListBox).is_none());
    assert_eq!(tree.query_all_by_role(Role::ListBoxOption).count(), 0);
}
