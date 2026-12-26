//! What a `TextInput` does with its keys, its pointer and an input method, asked from outside.

use std::{cell::RefCell, rc::Rc};

use floem::event::{Event, ImeEvent, listener};
use floem::kurbo::Shape;
use floem::paint::PaintEntry;
use floem::peniko::{Brush, Color};
use floem::prelude::*;
use floem::style::Style;
use floem::text::Alignment;
use floem_test::prelude::*;
use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

const NONE: Modifiers = Modifiers::empty();
const CARET: Color = Color::from_rgb8(1, 2, 3);
const HEBREW: &str = "שלום";

/// An input of 200 by 40 at the window's corner, and what it holds.
fn input(
    text: &str,
    style: impl Fn(Style) -> Style + 'static,
) -> (HeadlessHarness, ViewId, RwSignal<String>) {
    let root = TestRoot::new();
    let held = RwSignal::new(text.to_string());
    let input = TextInput::new(held).style(plain).style(style);
    let id = input.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, input, 200.0, 40.0);
    harness.rebuild();
    (harness, id, held)
}

fn plain(s: Style) -> Style {
    s.size(200.0, 40.0)
        .padding(0.0)
        .border(0.0)
        .font_size(20.0)
        .cursor_color(CARET)
}

fn press(harness: &mut HeadlessHarness, key: NamedKey, code: Code) {
    harness.key_press(Key::Named(key), code, NONE);
}

fn type_x(harness: &mut HeadlessHarness) {
    harness.key_press(Key::Character("x".into()), Code::KeyX, NONE);
}

/// Where each glyph starts, from left to right.
fn glyphs(harness: &mut HeadlessHarness, id: ViewId) -> Vec<f64> {
    let record = harness.paint_record();
    let mut glyphs: Vec<f64> = record
        .draws_of(id)
        .filter_map(|entry| match entry {
            PaintEntry::Glyphs { glyphs, .. } => Some(glyphs),
            _ => None,
        })
        .flatten()
        .map(|glyph| glyph.baseline.x)
        .collect();
    glyphs.sort_by(f64::total_cmp);
    glyphs
}

fn caret(harness: &mut HeadlessHarness, id: ViewId) -> f64 {
    let record = harness.paint_record();
    let mut carets = record.draws_of(id).filter_map(|entry| match entry {
        PaintEntry::Fill { path, brush, .. } if *brush == Brush::Solid(CARET) => {
            Some(path.bounding_box().center().x)
        }
        _ => None,
    });
    carets.next().expect("a caret")
}

/// A click that is not the second one of a double click.
fn click(harness: &mut HeadlessHarness, x: f64) {
    harness.advance_clock(std::time::Duration::from_secs(1));
    harness.click(x, 20.0);
}

#[test]
fn a_click_in_right_to_left_text_goes_to_the_letter_there() {
    let (mut harness, id, held) = input(HEBREW, |s| s);
    let glyphs = glyphs(&mut harness, id);
    assert_eq!(glyphs.len(), 4, "a glyph for each letter");
    // The first letter is the rightmost, so its glyph is the last of them.
    for (x, expected) in [
        (199.0, "xשלום"),
        (glyphs[3] + 1.0, "שxלום"),
        (glyphs[1] + 1.0, "שלוxם"),
        (glyphs[0] + 1.0, "שלוםx"),
    ] {
        click(&mut harness, x);
        type_x(&mut harness);
        assert_eq!(held.get_untracked(), expected, "at {x}");
        press(&mut harness, NamedKey::Backspace, Code::Backspace);
        assert_eq!(held.get_untracked(), HEBREW);
    }
}

#[test]
fn the_caret_in_right_to_left_text_goes_left_from_letter_to_letter() {
    let (mut harness, id, _) = input(HEBREW, |s| s);
    let glyphs = glyphs(&mut harness, id);
    click(&mut harness, 199.0);
    let start = caret(&mut harness, id);
    assert!(start > glyphs[3] + 1.0, "{start} and {glyphs:?}");
    for letter in (0..4).rev() {
        press(&mut harness, NamedKey::ArrowRight, Code::ArrowRight);
        let at = caret(&mut harness, id);
        assert!((at - glyphs[letter]).abs() < 1.5, "{at} and {glyphs:?}");
    }
    press(&mut harness, NamedKey::Home, Code::Home);
    assert_eq!(caret(&mut harness, id), start);
}

#[test]
fn a_drag_in_right_to_left_text_selects_from_the_right() {
    let (mut harness, id, held) = input(HEBREW, |s| s);
    let glyphs = glyphs(&mut harness, id);
    harness.pointer_down(199.0, 20.0);
    harness.pointer_move(glyphs[2] + 1.0, 20.0);
    harness.pointer_up(glyphs[2] + 1.0, 20.0);
    type_x(&mut harness);
    assert_eq!(held.get_untracked(), "xום");
}

#[test]
fn text_align_moves_the_text_and_where_a_click_goes() {
    // A click at the middle of the box: before the text, in its middle, behind it.
    for (align, expected) in [
        (Alignment::End, "xHHHH"),
        (Alignment::Center, "HHxHH"),
        (Alignment::Start, "HHHHx"),
    ] {
        let (mut harness, _, held) = input("HHHH", move |s| s.text_align(align));
        click(&mut harness, 100.5);
        type_x(&mut harness);
        assert_eq!(held.get_untracked(), expected, "{align:?}");
    }
}

/// Two inputs, "one" over "two", in a view that notes each key that comes up to it.
#[allow(clippy::type_complexity)]
fn two_inputs() -> (
    HeadlessHarness,
    [ViewId; 2],
    [RwSignal<String>; 2],
    Rc<RefCell<Vec<Key>>>,
) {
    let root = TestRoot::new();
    let held = ["one", "two"].map(|text| RwSignal::new(text.to_string()));
    let inputs = held.map(|held| TextInput::new(held).style(plain));
    let ids = [inputs[0].view_id(), inputs[1].view_id()];
    let keys = Rc::new(RefCell::new(Vec::new()));
    let view = Stack::vertical()
        .children(inputs)
        .on_event_cont(listener::KeyDown, {
            let keys = keys.clone();
            move |_, event| keys.borrow_mut().push(event.key.clone())
        });
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 80.0);
    harness.rebuild();
    (harness, ids, held, keys)
}

#[test]
fn focus_by_tab_selects_all_and_by_a_click_does_not() {
    let (mut harness, ids, held, _) = two_inputs();
    harness.click(199.0, 20.0);
    type_x(&mut harness);
    assert_eq!(held[0].get_untracked(), "onex");

    press(&mut harness, NamedKey::Tab, Code::Tab);
    assert!(harness.is_focused(ids[1]));
    type_x(&mut harness);
    assert_eq!(held[1].get_untracked(), "x");

    harness.key_press(Key::Named(NamedKey::Tab), Code::Tab, Modifiers::SHIFT);
    assert!(harness.is_focused(ids[0]));
    type_x(&mut harness);
    assert_eq!(held[0].get_untracked(), "x");
}

#[test]
fn escape_gives_up_the_focus() {
    let (mut harness, ids, held, keys) = two_inputs();
    harness.click(199.0, 20.0);
    assert!(harness.is_focused(ids[0]));
    press(&mut harness, NamedKey::Escape, Code::Escape);
    assert!(!harness.is_focused(ids[0]));
    assert_eq!(*keys.borrow(), [], "the parent hears nothing of it");
    type_x(&mut harness);
    assert_eq!(held[0].get_untracked(), "one");
}

#[test]
fn a_key_that_does_nothing_goes_on_to_the_parent() {
    let (mut harness, _, held, keys) = two_inputs();
    harness.click(199.0, 20.0);
    press(&mut harness, NamedKey::Home, Code::Home);
    type_x(&mut harness);
    press(&mut harness, NamedKey::Backspace, Code::Backspace);
    assert_eq!(*keys.borrow(), [], "keys that do something");

    let letter = |letter: &str| Key::Character(letter.into());
    let unused = [
        (Key::Named(NamedKey::ArrowLeft), Code::ArrowLeft, NONE),
        (Key::Named(NamedKey::Backspace), Code::Backspace, NONE),
        (Key::Named(NamedKey::ArrowUp), Code::ArrowUp, NONE),
        (Key::Named(NamedKey::PageDown), Code::PageDown, NONE),
        (Key::Named(NamedKey::F5), Code::F5, NONE),
        (letter("n"), Code::KeyN, Modifiers::CONTROL),
        (letter("n"), Code::KeyN, Modifiers::META),
    ];
    for (key, code, modifiers) in unused.clone() {
        harness.key_press(key, code, modifiers);
    }
    let expected = unused.map(|(key, ..)| key);
    assert_eq!(*keys.borrow(), expected);
    assert_eq!(held[0].get_untracked(), "one");
}

#[test]
fn only_the_primary_button_moves_the_caret() {
    let (mut harness, _, held) = input("HHHH", |s| s);
    click(&mut harness, 199.0);
    harness.advance_clock(std::time::Duration::from_secs(1));
    harness.secondary_click(1.0, 20.0);
    type_x(&mut harness);
    assert_eq!(held.get_untracked(), "HHHHx");
}

#[test]
fn an_input_method_deletes_around_the_caret() {
    let delete = |before_bytes, after_bytes| {
        Event::Ime(ImeEvent::DeleteSurrounding {
            before_bytes,
            after_bytes,
        })
    };
    let (mut harness, _, held) = input("abcdef", |s| s);
    click(&mut harness, 1.0);
    for _ in 0..3 {
        press(&mut harness, NamedKey::ArrowRight, Code::ArrowRight);
    }
    harness.dispatch_event(delete(2, 1));
    assert_eq!(held.get_untracked(), "aef");
    type_x(&mut harness);
    assert_eq!(held.get_untracked(), "axef");

    // A place inside a letter takes the whole letter.
    let (mut harness, _, held) = input("é語é", |s| s);
    click(&mut harness, 199.0);
    press(&mut harness, NamedKey::ArrowLeft, Code::ArrowLeft);
    harness.dispatch_event(delete(1, 1));
    assert_eq!(held.get_untracked(), "é");
    harness.dispatch_event(delete(9, 9));
    assert_eq!(held.get_untracked(), "");
}
