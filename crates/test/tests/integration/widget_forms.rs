//! `label` and `icon` on a checkbox and a radio button, wherever they come in the chain, against
//! the same widgets put together by hand from a box, a label and one listener.

use std::cell::RefCell;
use std::rc::Rc;
use std::thread;

use floem::AnyView;
use floem::context::EventCx;
use floem::kurbo::Size;
use floem::peniko::color::palette::css;
use floem::prelude::*;
use floem::style::{DesignSystem, theme::Theme};
use floem::views::{
    Checkbox, CheckboxClass, Empty, LabeledCheckboxClass, LabeledRadioButtonClass, RadioButton,
    RadioButtonClass, RadioButtonDotClass, Svg, SvgClass,
};
use floem_test::AccessibilityExt;
use floem_test::accesskit::{Node, Role, Toggled};
use floem_test::prelude::*;
use futures::executor::block_on;
use serial_test::serial;
use ui_events::keyboard::{Code, Key, Modifiers};

const CHECK: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 8"><path d="M1 1h14v6h-14z"/></svg>"#;

floem::style_class!(OurClass);

type Told = Rc<RefCell<Vec<bool>>>;
type Step<W> = (&'static str, fn(W) -> W);

/// Everything the two are compared by.
#[derive(PartialEq)]
struct Seen {
    pictures: Vec<(String, Vec<u8>)>,
    size: Size,
    semantics: String,
    /// The points a click counts at, and whether Enter and Space do.
    clicks: Vec<(i32, i32)>,
    keys: Vec<bool>,
}

fn picture(harness: &mut HeadlessHarness) -> Vec<u8> {
    let id = harness.window_id();
    let handle = harness.automation_handle();
    let worker = thread::spawn(move || block_on(handle.screenshot(id)));
    while !worker.is_finished() {
        harness.serve_automation();
        thread::yield_now();
    }
    let shot = worker
        .join()
        .expect("the worker ends")
        .expect("a screenshot");
    shot.data.to_vec()
}

fn harness(dark: bool, make: impl FnOnce() -> AnyView) -> (HeadlessHarness, ViewId) {
    let mut id = None;
    let mut harness = HeadlessHarness::open(
        |_| {
            let view = make();
            id = Some(view.id());
            Stack::new().children(view).style(move |s| {
                s.items_start()
                    .size(160, 60)
                    .set(
                        Theme,
                        if dark {
                            DesignSystem::dark()
                        } else {
                            DesignSystem::light()
                        },
                    )
                    .with_theme(|s, t| s.background(t.bg_base()).color(t.text()))
                    .font_size(24)
                    .class(OurClass, |s| s.padding_left(9).border_color(css::RED))
                    .class(SvgClass, |s| s.border_color(css::BLUE).margin_left(4))
            })
        },
        Size::new(160.0, 60.0),
    );
    harness.rebuild();
    (harness, id.expect("the view was made"))
}

/// What a widget that `make` builds looks like and answers to; it tells `told` of each change.
fn seen(make: impl Fn(Told) -> AnyView) -> Seen {
    let mut pictures = Vec::new();
    let mut size = Size::ZERO;
    let mut semantics = String::new();
    for dark in [false, true] {
        let (mut h, id) = harness(dark, || make(Told::default()));
        size = h.get_size(id).expect("a size");
        semantics = format!("{:?}", h.accessibility_tree())
            .split(", ")
            .filter(|part| !part.contains("id: ") && !part.starts_with('#'))
            .collect::<Vec<_>>()
            .join(", ");
        let settled = |h: &mut HeadlessHarness, state: &str| {
            h.advance_clock(std::time::Duration::from_secs(2));
            h.rebuild();
            (format!("{state}, dark: {dark}"), picture(h))
        };
        pictures.push(settled(&mut h, "at rest"));
        h.pointer_move(8.0, 8.0);
        pictures.push(settled(&mut h, "under the pointer"));
        h.pointer_down(8.0, 8.0);
        pictures.push(settled(&mut h, "pressed"));
        h.pointer_up(8.0, 8.0);
        pictures.push(settled(&mut h, "clicked"));
        h.pointer_leave();
        id.request_focus();
        pictures.push(settled(&mut h, "focused"));

        let (mut h, _) = harness(dark, || {
            make(Told::default())
                .style(|s| s.set_disabled(true))
                .into_any()
        });
        pictures.push(settled(&mut h, "disabled"));
    }

    let mut clicks = Vec::new();
    for x in (1..160).step_by(14) {
        for y in (1..60).step_by(8) {
            let told = Told::default();
            let (mut h, _) = harness(false, || make(told.clone()));
            h.click(x.into(), y.into());
            assert!(told.borrow().len() < 2, "one click tells once");
            if !told.borrow().is_empty() {
                clicks.push((x, y));
            }
        }
    }
    let keys = [
        (
            Key::Named(ui_events::keyboard::NamedKey::Enter),
            Code::Enter,
        ),
        (Key::Character(" ".into()), Code::Space),
    ]
    .map(|(key, code)| {
        let told = Told::default();
        let (mut h, id) = harness(false, || make(told.clone()));
        id.request_focus();
        h.rebuild();
        h.key_press(key, code, Modifiers::empty());
        let told = told.borrow().len();
        assert!(told < 2, "one press tells once");
        told == 1
    });
    Seen {
        pictures,
        size,
        semantics,
        clicks,
        keys: keys.to_vec(),
    }
}

fn same(name: &str, new: &Seen, by_hand: &Seen) {
    assert_eq!(new.size, by_hand.size, "{name}: size");
    assert_eq!(new.semantics, by_hand.semantics, "{name}: semantics");
    assert_eq!(new.clicks, by_hand.clicks, "{name}: where a click counts");
    assert_eq!(new.keys, by_hand.keys, "{name}: Enter and Space");
    for ((state, new), (_, by_hand)) in new.pictures.iter().zip(&by_hand.pictures) {
        assert!(new == by_hand, "{name}: the picture {state}");
    }
}

/// Every order of `steps`, applied to what `start` makes, named by their order.
fn orders<W: 'static>(steps: &[Step<W>]) -> Vec<Vec<Step<W>>> {
    if steps.is_empty() {
        return vec![Vec::new()];
    }
    let mut all = Vec::new();
    for i in 0..steps.len() {
        let mut rest = steps.to_vec();
        let first = rest.remove(i);
        for mut order in orders(&rest) {
            order.insert(0, first);
            all.push(order);
        }
    }
    all
}

fn name<W>(order: &[Step<W>]) -> String {
    let names: Vec<_> = order.iter().map(|(name, _)| *name).collect();
    names.join(", ")
}

fn dress<V: Decorators>(view: V) -> V::Intermediate
where
    V::Intermediate: Decorators<Intermediate = V::Intermediate>,
{
    view.style(|s| s.margin_top(3).padding_right(5).border(1))
        .class(OurClass)
}

fn checkbox_by_hand(checked: bool, labeled: bool, icon: &'static str, told: Told) -> AnyView {
    let state = RwSignal::new(checked);
    let mark = Svg::new(icon)
        .update_value(move || if state.get() { icon } else { "" })
        .class(CheckboxClass);
    let flip = move |_: &mut EventCx<'_>| {
        state.update(|on| *on = !*on);
        told.borrow_mut().push(state.get_untracked());
    };
    let semantics = move |node: &mut Node| {
        node.set_role(Role::CheckBox);
        node.set_toggled(if state.get() {
            Toggled::True
        } else {
            Toggled::False
        });
    };
    if labeled {
        dress(
            Stack::horizontal()
                .children((mark, Label::new("Agree")))
                .class(LabeledCheckboxClass)
                .style(|s| s.items_center()),
        )
        .on_click(flip)
        .semantics(semantics)
        .into_any()
    } else {
        dress(mark).on_click(flip).semantics(semantics).into_any()
    }
}

#[test]
#[serial]
fn a_checkbox_takes_its_label_and_icon_anywhere_in_the_chain() {
    let label: Step<Checkbox> = ("label", |c| c.label("Agree"));
    let icon: Step<Checkbox> = ("icon", |c| c.icon(CHECK));
    let dressed: Step<Checkbox> = ("decorators", |c| dress(c));
    let default = floem::views::DEFAULT_CHECKBOX_SVG;
    for (steps, labeled, mark) in [
        (vec![dressed], false, default),
        (vec![dressed, icon], false, CHECK),
        (vec![dressed, label], true, default),
        (vec![dressed, label, icon], true, CHECK),
    ] {
        for checked in [false, true] {
            let by_hand = seen(|told| checkbox_by_hand(checked, labeled, mark, told));
            assert!(!by_hand.clicks.is_empty() && by_hand.keys == [true, true]);
            for order in orders(&steps) {
                let new = seen(|told| {
                    let checkbox = Checkbox::new(checked)
                        .on_change(move |checked| told.borrow_mut().push(checked));
                    order
                        .iter()
                        .fold(checkbox, |c, (_, step)| step(c))
                        .into_any()
                });
                same(&format!("{} of {checked}", name(&order)), &new, &by_hand);
            }
        }
    }
}

fn radio_by_hand(selected: bool, labeled: bool, told: Told) -> AnyView {
    let state = RwSignal::new(selected);
    let circle = Stack::new()
        .children(
            Empty::new()
                .class(RadioButtonDotClass)
                .style(move |s| s.apply_if(!state.get(), |s| s.hide())),
        )
        .class(RadioButtonClass);
    let select = move |_: &mut EventCx<'_>| {
        if !state.get_untracked() {
            state.set(true);
            told.borrow_mut().push(true);
        }
    };
    let semantics = move |node: &mut Node| {
        node.set_role(Role::RadioButton);
        node.set_toggled(if state.get() {
            Toggled::True
        } else {
            Toggled::False
        });
    };
    let shown = move |s: floem::style::Style| {
        s.keyboard_navigable()
            .apply_if(state.get(), |s| s.set_selected(true))
    };
    if labeled {
        dress(
            Stack::horizontal()
                .children((circle, Label::new("One")))
                .class(LabeledRadioButtonClass)
                .style(move |s| shown(s.items_center())),
        )
        .on_click(select)
        .semantics(semantics)
        .into_any()
    } else {
        dress(circle.style(shown))
            .on_click(select)
            .semantics(semantics)
            .into_any()
    }
}

#[test]
#[serial]
fn a_radio_button_takes_its_label_anywhere_in_the_chain() {
    let label: Step<RadioButton<i32>> = ("label", |r| r.label("One"));
    let dressed: Step<RadioButton<i32>> = ("decorators", |r| dress(r));
    for (steps, labeled) in [(vec![dressed], false), (vec![dressed, label], true)] {
        for selected in [0, 1] {
            let by_hand = seen(|told| radio_by_hand(selected == 1, labeled, told));
            assert_eq!(by_hand.clicks.is_empty(), selected == 1);
            for order in orders(&steps) {
                let new = seen(|told| {
                    let radio = RadioButton::new(1, selected)
                        .on_change(move |value| told.borrow_mut().push(value == 1));
                    order.iter().fold(radio, |r, (_, step)| step(r)).into_any()
                });
                same(&format!("{} of {selected}", name(&order)), &new, &by_hand);
            }
        }
    }
}
