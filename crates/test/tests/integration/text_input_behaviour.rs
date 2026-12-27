//! What a `TextInput` does with its keys, its pointer and an input method, asked from outside.

use std::{cell::RefCell, rc::Rc};

use floem::event::{Event, ImeEvent, listener};
use floem::kurbo::{Rect, Shape};
use floem::paint::PaintEntry;
use floem::peniko::{Brush, Color};
use floem::prelude::*;
use floem::style::{SelectionColor, Style};
use floem::text::Alignment;
use floem::views::PlaceholderTextClass;
use floem_test::prelude::*;
use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
use ui_events::pointer::{
    PointerButtonEvent, PointerEvent, PointerId, PointerInfo, PointerState, PointerType,
    PointerUpdate,
};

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
    let input = TextInput::new_rw(held).style(plain).style(style);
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
    let inputs = held.map(|held| TextInput::new_rw(held).style(plain));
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
fn escape_goes_on_and_leaves_the_focus() {
    let (mut harness, ids, held, keys) = two_inputs();
    harness.click(199.0, 20.0);
    assert!(harness.is_focused(ids[0]));
    press(&mut harness, NamedKey::Escape, Code::Escape);
    assert_eq!(*keys.borrow(), [Key::Named(NamedKey::Escape)]);
    assert!(harness.is_focused(ids[0]));
    type_x(&mut harness);
    assert_eq!(held[0].get_untracked(), "onex");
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
fn a_right_press_moves_the_caret_and_not_a_selection_it_is_on() {
    let (mut harness, _, held) = input("HHHH", |s| s);
    click(&mut harness, 199.0);
    harness.advance_clock(std::time::Duration::from_secs(1));
    harness.secondary_click(1.0, 20.0);
    type_x(&mut harness);
    assert_eq!(held.get_untracked(), "xHHHH");
    harness.double_click(1.0, 20.0);
    harness.secondary_click(1.0, 20.0);
    type_x(&mut harness);
    assert_eq!(held.get_untracked(), "x");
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

/// What the system's shortcuts are held with.
const SHORTCUT: Modifiers = if cfg!(target_os = "macos") {
    Modifiers::META
} else {
    Modifiers::CONTROL
};

fn shortcut(harness: &mut HeadlessHarness, letter: &str, code: Code) {
    harness.key_press(Key::Character(letter.into()), code, SHORTCUT);
}

fn undo(harness: &mut HeadlessHarness) {
    shortcut(harness, "z", Code::KeyZ);
}

/// An input that is made by `make`, has the focus and tells its text by Enter.
struct Shown {
    harness: HeadlessHarness,
    id: ViewId,
    entered: RwSignal<Option<String>>,
}

impl Shown {
    fn new(make: impl FnOnce() -> TextInput) -> Self {
        let root = TestRoot::new();
        let entered = RwSignal::new(None);
        let input = make()
            .on_enter(move |text| entered.set(Some(text)))
            .style(plain);
        let id = input.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, input, 200.0, 40.0);
        harness.rebuild();
        harness.click(199.0, 20.0);
        Self {
            harness,
            id,
            entered,
        }
    }

    fn type_text(&mut self, text: &str) {
        for letter in text.chars() {
            let key = Key::Character(letter.to_string());
            self.harness.key_press(key, Code::Unidentified, NONE);
        }
    }

    #[track_caller]
    fn shows(&mut self, text: &str) {
        press(&mut self.harness, NamedKey::Enter, Code::Enter);
        assert_eq!(self.entered.get_untracked().as_deref(), Some(text));
    }

    fn preedit(&mut self, text: &str) {
        self.harness.dispatch_event(Event::Ime(ImeEvent::Preedit {
            text: text.into(),
            cursor: None,
        }));
    }
}

#[test]
fn a_text_that_the_app_does_nothing_with_stays_as_typed() {
    let held = RwSignal::new("a".to_string());
    let mut input = Shown::new(|| TextInput::new(move || held.get()));
    input.type_text("bc");
    input.shows("abc");
    assert_eq!(held.get_untracked(), "a");

    let mut input = Shown::new(|| TextInput::new("fixed"));
    input.type_text("!");
    input.shows("fixed!");
}

#[test]
fn an_app_refuses_a_change_by_setting_the_text_it_has() {
    let held = RwSignal::new("12".to_string());
    let mut input = Shown::new(|| {
        TextInput::new(move || held.get()).on_change(move |text| {
            let digits = text.chars().all(|c| c.is_ascii_digit());
            let text = if digits { text } else { held.get_untracked() };
            held.set(text);
        })
    });
    input.type_text("a3b");
    input.shows("123");
    press(&mut input.harness, NamedKey::Backspace, Code::Backspace);
    input.shows("12");
}

#[test]
fn a_text_changed_in_answer_is_undone_with_what_it_answers() {
    let held = RwSignal::new(String::new());
    let mut input = Shown::new(|| {
        TextInput::new(move || held.get()).on_change(move |text| held.set(text.to_uppercase()))
    });
    input.type_text("hello");
    input.shows("HELLO");
    undo(&mut input.harness);
    input.shows("");
    input.harness.key_press(
        Key::Character("z".into()),
        Code::KeyZ,
        SHORTCUT | Modifiers::SHIFT,
    );
    input.shows("HELLO");
}

#[test]
fn a_text_that_no_change_asked_for_empties_the_history() {
    let held = RwSignal::new(String::new());
    let mut input = Shown::new(|| TextInput::new_rw(held));
    input.type_text("one");
    held.set("another record".into());
    input.harness.rebuild();
    input.shows("another record");
    undo(&mut input.harness);
    input.shows("another record");

    // An answer that comes later is none.
    input.type_text("!");
    floem::Timer::after(std::time::Duration::from_millis(5), move || {
        held.set("from a server".into())
    });
    input
        .harness
        .advance_clock(std::time::Duration::from_millis(10));
    input.harness.rebuild();
    input.shows("from a server");
    undo(&mut input.harness);
    input.shows("from a server");
}

#[test]
fn a_text_set_by_the_app_is_not_told_as_a_change() {
    let held = RwSignal::new("a".to_string());
    let told = Rc::new(RefCell::new(Vec::new()));
    let log = told.clone();
    let mut input = Shown::new(|| {
        TextInput::new(move || held.get()).on_change(move |text| log.borrow_mut().push(text))
    });
    held.set("b".into());
    input.harness.rebuild();
    assert_eq!(*told.borrow(), [""; 0]);
    input.type_text("c");
    assert_eq!(*told.borrow(), ["bc"]);
}

#[test]
fn a_preedit_is_told_once_it_is_committed_and_stays_when_the_app_sets_the_text() {
    let held = RwSignal::new("one".to_string());
    let mut input = Shown::new(|| TextInput::new_rw(held));
    input.preedit("ni");
    assert_eq!(held.get_untracked(), "one");
    held.set("one, two".into());
    input.harness.rebuild();
    assert_eq!(
        glyphs(&mut input.harness, input.id).len(),
        "oneni, two".len()
    );
    input
        .harness
        .dispatch_event(Event::Ime(ImeEvent::Commit("你".into())));
    assert_eq!(held.get_untracked(), "one你, two");
}

#[test]
fn enter_and_escape_in_a_preedit_are_the_input_methods() {
    let root = TestRoot::new();
    let keys = Rc::new(RefCell::new(Vec::new()));
    let (heard, entered) = (keys.clone(), RwSignal::new(false));
    let input = TextInput::new("one")
        .on_enter(move |_| entered.set(true))
        .style(plain);
    let id = input.view_id();
    let view = Stack::vertical()
        .children((input,))
        .on_event_cont(listener::KeyDown, move |_, event| {
            heard.borrow_mut().push(event.key.clone())
        });
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 40.0);
    harness.rebuild();
    harness.click(199.0, 20.0);
    harness.dispatch_event(Event::Ime(ImeEvent::Preedit {
        text: "ni".into(),
        cursor: None,
    }));

    press(&mut harness, NamedKey::Enter, Code::Enter);
    assert!(!entered.get_untracked());
    assert_eq!(glyphs(&mut harness, id).len(), 5, "it is still shown");

    press(&mut harness, NamedKey::Escape, Code::Escape);
    assert_eq!(glyphs(&mut harness, id).len(), 3, "it is dropped");
    assert!(harness.is_focused(id));
    assert_eq!(*keys.borrow(), []);

    press(&mut harness, NamedKey::Escape, Code::Escape);
    assert_eq!(*keys.borrow(), [Key::Named(NamedKey::Escape)]);
}

#[test]
fn a_preedit_is_committed_where_the_input_loses_the_focus() {
    let (mut harness, ids, held, _) = two_inputs();
    harness.click(199.0, 20.0);
    harness.dispatch_event(Event::Ime(ImeEvent::Preedit {
        text: "ni".into(),
        cursor: None,
    }));
    harness.click(199.0, 60.0);
    assert!(harness.is_focused(ids[1]));
    assert_eq!(held[0].get_untracked(), "oneni");
}

#[test]
fn a_letter_typed_over_a_selection_takes_its_place() {
    // A space did not on 0.2: the letter behind the selection went ahead of it.
    for (key, expected) in [(" ", "one   three"), ("x", "one x three")] {
        let (mut harness, _, held) = input("one two three", |s| s);
        harness.click(199.0, 20.0);
        for _ in 0..6 {
            press(&mut harness, NamedKey::ArrowLeft, Code::ArrowLeft);
        }
        for _ in 0..3 {
            harness.key_press(
                Key::Named(NamedKey::ArrowLeft),
                Code::ArrowLeft,
                Modifiers::SHIFT,
            );
        }
        harness.key_press(Key::Character(key.into()), Code::Unidentified, NONE);
        assert_eq!(held.get_untracked(), expected);
        type_x(&mut harness);
        assert_eq!(held.get_untracked(), expected.replace(" three", "x three"));
    }
}

#[test]
fn breaks_at_the_ends_of_a_text_go_and_each_between_is_a_space() {
    let (mut harness, _, held) = input("", |s| s);
    harness.click(5.0, 20.0);
    floem::Clipboard::set_contents("\none\r\ntwo\n".into()).unwrap();
    shortcut(&mut harness, "v", Code::KeyV);
    assert_eq!(held.get_untracked(), "one two");

    let mut input = Shown::new(|| TextInput::new("one\ntwo\n"));
    input.shows("one two");
}

/// The x a quarter into each letter but the last.
fn letters(harness: &mut HeadlessHarness, id: ViewId) -> Vec<f64> {
    let starts = glyphs(harness, id);
    let pairs = starts.windows(2);
    pairs
        .map(|pair| pair[0] + (pair[1] - pair[0]) / 4.0)
        .collect()
}

#[test]
fn a_tap_of_a_finger_does_what_a_click_does() {
    for (taps, expected) in [(1, "one txwo"), (2, "one x"), (3, "x")] {
        let (mut harness, id, held) = input("one two", |s| s);
        let last = letters(&mut harness, id)[5];
        for _ in 0..taps {
            harness.touch_down(last, 20.0);
            harness.touch_up(last, 20.0);
        }
        type_x(&mut harness);
        assert_eq!(held.get_untracked(), expected, "{taps}");
    }
}

#[test]
fn a_finger_that_moves_selects_nothing_and_leaves_the_caret() {
    let (mut harness, id, held) = input("one two", |s| s);
    let at = letters(&mut harness, id);
    click(&mut harness, at[3]);
    harness.advance_clock(std::time::Duration::from_secs(1));
    harness.touch_down(at[5], 20.0);
    harness.touch_move(at[4], 20.0);
    harness.touch_move(at[0], 20.0);
    harness.touch_up(at[0], 20.0);
    type_x(&mut harness);
    assert_eq!(held.get_untracked(), "onex two");
}

#[test]
fn a_drag_beyond_the_edge_scrolls_the_text() {
    let text = "a text that is a good deal wider than its input";
    let (mut harness, id, held) = input(text, |s| s);
    let first = glyphs(&mut harness, id)[0];
    harness.pointer_down(1.0, 20.0);
    for _ in 0..text.len() {
        harness.pointer_move(260.0, 20.0);
    }
    assert!(
        glyphs(&mut harness, id)[0] < first - 100.0,
        "it is scrolled"
    );
    harness.pointer_up(260.0, 20.0);
    type_x(&mut harness);
    assert_eq!(held.get_untracked(), "x");
    assert_eq!(glyphs(&mut harness, id)[0], first, "it is scrolled back");
}

#[test]
fn a_placeholder_follows_its_closure() {
    let hint = RwSignal::new("Name".to_string());
    let mut input = Shown::new(|| TextInput::new("").placeholder(move || hint.get()));
    assert_eq!(glyphs(&mut input.harness, input.id).len(), 4);
    hint.set("Surname".into());
    input.harness.rebuild();
    assert_eq!(glyphs(&mut input.harness, input.id).len(), 7);
    input.type_text("ab");
    assert_eq!(glyphs(&mut input.harness, input.id).len(), 2);
}

struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % end as u64) as usize
    }

    fn one<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len())]
    }
}

/// A text as a list of letters, with a selection: what the input is held against.
#[derive(Default)]
struct Plain {
    letters: Vec<&'static str>,
    anchor: usize,
    head: usize,
}

impl Plain {
    fn text(&self) -> String {
        self.letters.concat()
    }

    fn replace(&mut self, new: &[&'static str]) {
        let range = self.anchor.min(self.head)..self.anchor.max(self.head);
        self.anchor = range.start + new.len();
        self.head = self.anchor;
        self.letters.splice(range, new.iter().copied());
    }

    fn go(&mut self, head: usize, select: bool) {
        self.head = head;
        if !select {
            self.anchor = head;
        }
    }
}

#[test]
fn an_input_does_what_a_plain_string_does_at_random() {
    const LETTERS: [&str; 6] = ["a", " ", "é", "語", "👩‍👩‍👧", "w"];
    let seeds = std::env::var("SEEDS").map_or(12, |seeds| seeds.parse().unwrap());
    for seed in 1..=seeds {
        let mut random = Random(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(seed));
        let (mut harness, id, held) = input("", |s| s);
        harness.click(5.0, 20.0);
        let mut plain = Plain::default();
        // Each text there was since the history was last emptied.
        let mut past = vec![String::new()];
        for step in 0..150 {
            let select = random.below(3) == 0;
            let modifiers = if select { Modifiers::SHIFT } else { NONE };
            let go = |harness: &mut HeadlessHarness, key, code| {
                harness.key_press(Key::Named(key), code, modifiers);
            };
            let did = random.below(13);
            match did {
                0..=4 => {
                    let letter = random.one(&LETTERS);
                    harness.key_press(Key::Character(letter.into()), Code::Unidentified, NONE);
                    plain.replace(&[letter]);
                }
                5 | 6 => {
                    let left = did == 5;
                    let (low, high) = (plain.anchor.min(plain.head), plain.anchor.max(plain.head));
                    let to = match (left, select || low == high) {
                        (true, true) => plain.head.saturating_sub(1),
                        (false, true) => (plain.head + 1).min(plain.letters.len()),
                        (true, false) => low,
                        (false, false) => high,
                    };
                    if left {
                        go(&mut harness, NamedKey::ArrowLeft, Code::ArrowLeft);
                    } else {
                        go(&mut harness, NamedKey::ArrowRight, Code::ArrowRight);
                    }
                    plain.go(to, select);
                }
                7 => {
                    go(&mut harness, NamedKey::Home, Code::Home);
                    plain.go(0, select);
                }
                8 => {
                    go(&mut harness, NamedKey::End, Code::End);
                    plain.go(plain.letters.len(), select);
                }
                9 => {
                    press(&mut harness, NamedKey::Backspace, Code::Backspace);
                    if plain.anchor == plain.head {
                        plain.anchor = plain.head.saturating_sub(1);
                    }
                    plain.replace(&[]);
                }
                10 => {
                    let preedit = |text: &str| {
                        Event::Ime(ImeEvent::Preedit {
                            text: text.into(),
                            cursor: None,
                        })
                    };
                    harness.dispatch_event(preedit("ni"));
                    plain.replace(&[]);
                    past.push(plain.text());
                    harness.dispatch_event(preedit(""));
                    if random.below(2) == 0 {
                        harness.dispatch_event(Event::Ime(ImeEvent::Commit("你".into())));
                        plain.replace(&["你"]);
                    }
                }
                11 => {
                    // What the app sets: another end.
                    if random.below(4) == 0 && !plain.text().is_empty() {
                        plain.letters.push("!");
                        held.set(plain.text());
                        harness.rebuild();
                        past = vec![plain.text()];
                    }
                }
                _ => {
                    // Lets go of Shift, which the click would have too.
                    press(&mut harness, NamedKey::F5, Code::F5);
                    click(&mut harness, 199.0);
                    let scrolled = caret(&mut harness, id);
                    assert!((0.0..=202.0).contains(&scrolled), "{seed}, {step}");
                    // A click at the edge is behind the last letter that shows.
                    press(&mut harness, NamedKey::End, Code::End);
                    plain.go(plain.letters.len(), false);
                }
            }
            let text = plain.text();
            assert_eq!(held.get_untracked(), text, "{seed}, {step}: {did}");
            if past.last() != Some(&text) {
                past.push(text);
            }
            if plain.anchor == plain.head {
                let x = caret(&mut harness, id);
                assert!((0.0..=202.0).contains(&x), "{seed}, {step}: {x}");
            }
        }
        for _ in 0..past.len() + 1 {
            undo(&mut harness);
            let text = held.get_untracked();
            assert!(past.contains(&text), "{seed}: {text:?} never was");
        }
        assert_eq!(held.get_untracked(), past[0], "{seed}");
    }
}

#[test]
fn a_press_near_the_edge_leaves_the_letter_under_the_pointer() {
    let text = "a text that is a good deal wider than its input";
    let (mut harness, _, held) = input(text, |s| s);
    harness.pointer_down(197.0, 20.0);
    harness.pointer_move(197.5, 20.0);
    harness.pointer_up(197.5, 20.0);
    type_x(&mut harness);
    assert_eq!(
        held.get_untracked().len(),
        text.len() + 1,
        "nothing was selected"
    );
}

#[test]
fn a_click_with_shift_selects_up_to_it() {
    let (mut harness, id, held) = input("one two", |s| s);
    let at = letters(&mut harness, id);
    click(&mut harness, at[1]);
    harness.advance_clock(std::time::Duration::from_secs(1));
    harness.key_down(
        Key::Named(NamedKey::Shift),
        Code::ShiftLeft,
        Modifiers::SHIFT,
    );
    harness.click(at[5], 20.0);
    harness.key_up(Key::Named(NamedKey::Shift), Code::ShiftLeft, NONE);
    type_x(&mut harness);
    assert_eq!(held.get_untracked(), "oxwo");
}

#[test]
fn a_view_around_an_input_hears_the_pointer_that_selects_in_it() {
    let root = TestRoot::new();
    let moves = RwSignal::new(0);
    let view = Stack::vertical()
        .children((TextInput::new("one two").style(plain),))
        .on_event_cont(listener::PointerMove, move |_, _| moves.update(|n| *n += 1));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 40.0);
    harness.rebuild();
    harness.pointer_down(1.0, 20.0);
    let before = moves.get_untracked();
    harness.pointer_move(50.0, 20.0);
    harness.pointer_move(90.0, 20.0);
    assert_eq!(moves.get_untracked(), before + 2);
}

#[test]
fn an_input_that_grows_shows_the_start_of_its_text_again() {
    let width = RwSignal::new(100.0);
    let (mut harness, id, _) = input("a text wider than that", move |s| {
        s.width(width.get()).flex_shrink(0.0)
    });
    let start = glyphs(&mut harness, id)[0];
    harness.click(50.0, 20.0);
    press(&mut harness, NamedKey::End, Code::End);
    assert!(glyphs(&mut harness, id)[0] < start - 50.0, "it is scrolled");
    width.set(400.0);
    harness.rebuild();
    assert_eq!(glyphs(&mut harness, id)[0], start);
}

#[test]
fn right_to_left_text_with_no_alignment_starts_at_the_left() {
    let (mut harness, id, _) = input(HEBREW, |s| s);
    assert_eq!(glyphs(&mut harness, id)[0], 0.0);
    let (mut harness, id, _) = input(HEBREW, |s| s.text_align(Alignment::Start));
    assert!(glyphs(&mut harness, id)[0] > 100.0);
}

#[test]
fn a_placeholder_has_an_alignment_of_its_own() {
    let end = |s: Style| s.class(PlaceholderTextClass, |s| s.text_align(Alignment::End));
    let first = |text: &'static str| {
        let root = TestRoot::new();
        let input = TextInput::new(text)
            .placeholder("Name")
            .style(plain)
            .style(end);
        let id = input.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, input, 200.0, 40.0);
        harness.rebuild();
        glyphs(&mut harness, id)[0]
    };
    assert!(first("") > 100.0);
    assert_eq!(first("Ada"), 0.0);
}

#[test]
fn an_input_tells_when_its_text_stops_fitting() {
    let told = Rc::new(RefCell::new(Vec::new()));
    let log = told.clone();
    let root = TestRoot::new();
    let input = TextInput::new("")
        .style(plain)
        .on_event_cont(listener::TextOverflowChanged, move |_, event| {
            log.borrow_mut().push(event.is_overflowing)
        });
    let mut harness = HeadlessHarness::new_with_size(root, input, 200.0, 40.0);
    harness.rebuild();
    harness.click(5.0, 20.0);
    for _ in 0..40 {
        type_x(&mut harness);
    }
    for _ in 0..40 {
        press(&mut harness, NamedKey::Backspace, Code::Backspace);
    }
    assert_eq!(*told.borrow(), [false, true, false]);
}

#[test]
fn an_empty_preedit_where_there_is_none_goes_on_to_the_parent() {
    let root = TestRoot::new();
    let heard = RwSignal::new(0);
    let view = Stack::vertical()
        .children((TextInput::new("one").style(plain),))
        .on_event_cont(listener::ImePreedit, move |_, _| heard.update(|n| *n += 1));
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 40.0);
    harness.rebuild();
    harness.click(5.0, 20.0);
    for (text, expected) in [("", 1), ("ni", 1), ("", 1), ("", 2)] {
        harness.dispatch_event(Event::Ime(ImeEvent::Preedit {
            text: text.into(),
            cursor: None,
        }));
        assert_eq!(heard.get_untracked(), expected, "{text:?}");
    }
}

#[test]
fn the_caret_stays_in_an_input_that_the_app_changes() {
    #[track_caller]
    fn is_inside(harness: &mut HeadlessHarness, id: ViewId, width: f64, what: &str) {
        // Behind the last letter it begins at the edge.
        let at = caret(harness, id);
        assert!((0.0..=width + 1.0).contains(&at), "{what}: {at} of {width}");
    }
    type Answer = fn(String) -> String;
    let answers: [(&str, Answer); 3] = [
        ("capitals", |text| text.to_uppercase()),
        ("groups of three", |text| {
            let letters: Vec<char> = text.chars().filter(|c| *c != '-').collect();
            let groups: Vec<String> = letters.chunks(3).map(|c| c.iter().collect()).collect();
            groups.join("-")
        }),
        ("wide letters", |text| text.replace('i', "W")),
    ];
    for (what, answer) in answers {
        let held = RwSignal::new(String::new());
        let make =
            || TextInput::new(move || held.get()).on_change(move |text| held.set(answer(text)));
        let mut input = Shown::new(make);
        for _ in 0..30 {
            input.type_text("i");
            is_inside(&mut input.harness, input.id, 200.0, what);
        }
    }

    let look = RwSignal::new((200.0, 20.0));
    let text = "some letters";
    let (mut harness, id, held) = input(text, move |s| {
        let (width, size) = look.get();
        s.width(width).font_size(size)
    });
    harness.click(199.0, 20.0);
    held.set(format!("{} {text}", "W".repeat(35)));
    harness.rebuild();
    is_inside(&mut harness, id, 200.0, "a text set");
    look.set((200.0, 32.0));
    harness.rebuild();
    is_inside(&mut harness, id, 200.0, "a larger font");
    look.set((90.0, 32.0));
    harness.rebuild();
    is_inside(&mut harness, id, 90.0, "a narrower input");

    // Without the focus there is no caret to show.
    let (mut harness, id, held) = input("a", |s| s);
    harness.click(199.0, 20.0);
    id.clear_focus();
    harness.rebuild();
    held.set(format!("{}a", "W".repeat(35)));
    harness.rebuild();
    assert_eq!(glyphs(&mut harness, id)[0], 0.0);
}

/// The boxes that `id` fills with a color.
fn filled(harness: &mut HeadlessHarness, id: ViewId, color: Color) -> Vec<Rect> {
    let record = harness.paint_record();
    record
        .draws_of(id)
        .filter_map(|entry| match entry {
            PaintEntry::Fill { path, brush, .. } if *brush == Brush::Solid(color) => {
                Some(path.bounding_box())
            }
            _ => None,
        })
        .collect()
}

const INK: Color = Color::from_rgb8(4, 5, 6);

fn preedit(text: &str, cursor: Option<(usize, usize)>) -> Event {
    Event::Ime(ImeEvent::Preedit {
        text: text.into(),
        cursor,
    })
}

#[test]
fn the_line_under_a_preedit_is_below_the_feet_of_its_letters() {
    for size in [10.0, 14.0, 20.0, 32.0] {
        let (mut harness, id, _) = input("", move |s| s.font_size(size).color(INK));
        harness.click(10.0, 20.0);
        harness.dispatch_event(preedit("ni", None));
        let record = harness.paint_record();
        let feet = record.draws_of(id).find_map(|entry| match entry {
            PaintEntry::Glyphs { glyphs, .. } => glyphs.first().map(|glyph| glyph.baseline.y),
            _ => None,
        });
        let feet = feet.expect("letters");
        let line = filled(&mut harness, id, INK)[0];
        // A small font can leave one pixel below them, and the line takes it.
        let is_below = line.y0 > feet || (size == 10.0 && line.y0 == feet);
        assert!(is_below, "{size}: {feet} and {line:?}");
    }
}

#[test]
fn the_line_under_a_preedit_is_inside_of_an_input_as_tall_as_its_text() {
    for size in [10.0, 12.0, 13.0, 14.0, 16.0, 20.0, 21.5, 32.0] {
        let root = TestRoot::new();
        let input = TextInput::new("")
            .style(plain)
            .style(move |s| s.font_size(size).color(INK).height(floem::unit::Auto));
        let id = input.view_id();
        let view = Stack::vertical()
            .children((input,))
            .style(|s| s.size(200.0, 100.0));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);
        harness.rebuild();
        harness.click(10.0, 2.0);
        harness.dispatch_event(preedit("ni", None));
        let line = filled(&mut harness, id, INK)[0];
        let height = harness.size(id).unwrap().height;
        assert!(
            line.y0 > 0.0 && line.y1 <= height,
            "{size}: {line:?} in {height}"
        );
    }
}

#[test]
fn what_is_marked_is_at_its_letters_in_an_input_with_a_padding() {
    const MARKED: Color = Color::from_rgb8(7, 8, 9);
    let (mut harness, id, _) = input("one", |s| {
        s.padding_left(30.0)
            .color(INK)
            .set(SelectionColor, Brush::Solid(MARKED))
    });
    harness.click(199.0, 20.0);
    harness.dispatch_event(preedit("two", Some((0, 3))));
    let begins = glyphs(&mut harness, id)[3];
    assert!(begins > 50.0, "{begins}");
    for color in [MARKED, INK] {
        let marked = filled(&mut harness, id, color)[0];
        assert!((marked.x0 - begins).abs() < 1.5, "{marked:?} at {begins}");
    }
    harness.dispatch_event(preedit("", None));
    shortcut(&mut harness, "a", Code::KeyA);
    let marked = filled(&mut harness, id, MARKED)[0];
    assert!((marked.x0 - 30.0).abs() < 1.5, "{marked:?}");
}

#[test]
fn a_font_size_or_a_color_alone_shows() {
    let look = RwSignal::new((14.0, INK, INK));
    let root = TestRoot::new();
    let held = RwSignal::new("one two".to_string());
    let input = TextInput::new_rw(held)
        .placeholder("a name")
        .style(plain)
        .style(move |s| {
            let (size, color, hint) = look.get();
            s.font_size(size)
                .color(color)
                .class(PlaceholderTextClass, move |s| s.color(hint))
        });
    let id = input.view_id();
    let mut harness = HeadlessHarness::new_with_size(root, input, 200.0, 40.0);
    harness.rebuild();
    let end = |harness: &mut HeadlessHarness| *glyphs(harness, id).last().unwrap();
    let small = end(&mut harness);
    look.set((20.0, INK, INK));
    harness.rebuild();
    assert!(end(&mut harness) > small * 1.2);

    let letters = |harness: &mut HeadlessHarness| {
        let record = harness.paint_record();
        record.draws_of(id).find_map(|entry| match entry {
            PaintEntry::Glyphs { brush, .. } => Some(brush.clone()),
            _ => None,
        })
    };
    const NEW: Color = Color::from_rgb8(10, 11, 12);
    for (text, new) in [("one two", (20.0, NEW, INK)), ("", (20.0, INK, NEW))] {
        held.set(text.into());
        look.set((20.0, INK, INK));
        harness.rebuild();
        harness.paint();
        harness.clear_paint_request();
        look.set(new);
        harness.process_update_no_paint();
        assert!(harness.paint_requested(), "{text:?}");
        assert_eq!(letters(&mut harness), Some(Brush::Solid(NEW)), "{text:?}");
    }
}

#[test]
fn a_caret_moved_by_a_key_keeps_away_from_the_edge() {
    let text = "a text that is a good deal wider than its input";
    let (mut harness, id, _) = input(text, |s| s);
    harness.click(199.0, 20.0);
    press(&mut harness, NamedKey::End, Code::End);
    for _ in 0..text.len() - 4 {
        press(&mut harness, NamedKey::ArrowLeft, Code::ArrowLeft);
        let at = caret(&mut harness, id);
        assert!(at >= 10.0, "{at}");
    }
}

#[test]
fn a_caret_that_moves_within_what_is_shown_scrolls_nothing() {
    let text = "a text that is a good deal wider than its input";
    let (mut harness, id, _) = input(text, |s| s);
    harness.click(199.0, 20.0);
    press(&mut harness, NamedKey::Home, Code::Home);
    let (mut stayed, mut scrolled) = (0, 0);
    for (key, code) in [
        (NamedKey::ArrowRight, Code::ArrowRight),
        (NamedKey::ArrowLeft, Code::ArrowLeft),
    ] {
        // The last letters of each way come nearer to the edge, as the text ends there.
        for _ in 0..text.len() - 4 {
            let (from, place) = (caret(&mut harness, id), glyphs(&mut harness, id)[0]);
            press(&mut harness, key, code);
            let (to, now) = (caret(&mut harness, id), glyphs(&mut harness, id)[0]);
            // Where the caret would be if nothing scrolled.
            let there = to - (now - place);
            if (11.0..=189.0).contains(&there) {
                assert_eq!(now, place, "{key:?} from {from} to {to}");
                stayed += 1;
            } else if there > 191.0 {
                assert!((to - 190.0).abs() < 1.0, "{to}");
                scrolled += 1;
            } else if there < 10.0 && now < 0.0 {
                assert!((to - 10.0).abs() < 1.0, "{to}");
                scrolled += 1;
            }
        }
    }
    assert!(stayed > 20 && scrolled > 5, "{stayed} and {scrolled}");
}

fn touch(id: u64) -> PointerInfo {
    PointerInfo {
        pointer_id: PointerId::new(id),
        persistent_device_id: None,
        pointer_type: PointerType::Touch,
    }
}

fn pointer_at(x: f64) -> PointerState {
    let mut state = PointerState {
        count: 1,
        ..Default::default()
    };
    (state.position.x, state.position.y) = (x, 20.0);
    state
}

fn finger(id: u64, x: f64, down: bool) -> Event {
    let event = PointerButtonEvent {
        button: None,
        pointer: touch(id),
        state: pointer_at(x),
    };
    Event::Pointer(match down {
        true => PointerEvent::Down(event),
        false => PointerEvent::Up(event),
    })
}

fn finger_moves(id: u64, x: f64) -> Event {
    Event::Pointer(PointerEvent::Move(PointerUpdate {
        pointer: touch(id),
        current: pointer_at(x),
        coalesced: Vec::new(),
        predicted: Vec::new(),
    }))
}

#[test]
fn a_finger_lifted_is_no_tap_of_another() {
    let (mut harness, id, held) = input("one two", |s| s);
    let at = letters(&mut harness, id);
    click(&mut harness, at[0]);
    harness.advance_clock(std::time::Duration::from_secs(1));
    harness.dispatch_event(finger(5, at[2], true));
    harness.dispatch_event(finger(6, at[5], true));
    harness.dispatch_event(finger(5, at[2], false));
    type_x(&mut harness);
    assert_eq!(held.get_untracked(), "xone two");
    harness.dispatch_event(finger(6, at[5], false));
    type_x(&mut harness);
    assert_eq!(held.get_untracked(), "xone xtwo");

    // Nor is one that the system takes away the end of another.
    harness.dispatch_event(finger(8, 90.0, true));
    harness.dispatch_event(finger(7, 1.0, true));
    harness.dispatch_event(Event::Pointer(PointerEvent::Cancel(touch(8))));
    harness.dispatch_event(finger(7, 1.0, false));
    type_x(&mut harness);
    assert_eq!(held.get_untracked(), "xxone xtwo");
}

#[test]
fn a_tap_may_slip_and_the_move_of_another_pointer_is_not_its_own() {
    let (mut harness, id, held) = input("one two", |s| s);
    let at = letters(&mut harness, id);
    click(&mut harness, at[0]);
    harness.advance_clock(std::time::Duration::from_secs(1));
    harness.dispatch_event(finger(5, at[5], true));
    harness.dispatch_event(finger_moves(5, at[5] + 3.0));
    harness.dispatch_event(finger_moves(6, 190.0));
    harness.dispatch_event(finger(5, at[5] + 3.0, false));
    type_x(&mut harness);
    assert_eq!(held.get_untracked(), "one txwo");
}

#[test]
fn a_drag_is_of_the_pointer_that_pressed() {
    let (mut harness, id, held) = input("one two", |s| s);
    let at = letters(&mut harness, id);
    harness.pointer_down(at[1], 20.0);
    harness.dispatch_event(finger_moves(6, at[5]));
    type_x(&mut harness);
    assert_eq!(held.get_untracked(), "oxne two");
}

#[test]
fn a_text_cut_is_told_to_the_app() {
    let (mut harness, _, held) = input("one two", |s| s);
    harness.click(199.0, 20.0);
    shortcut(&mut harness, "a", Code::KeyA);
    shortcut(&mut harness, "x", Code::KeyX);
    assert_eq!(held.get_untracked(), "");
}

/// What an app makes of what is typed.
#[derive(Clone, Copy, Debug)]
enum App {
    TakesAll,
    RefusesLetters,
    UpperCase,
    AtMostSix,
    /// Upper case, set by an effect that follows the text.
    ByAnEffect,
    /// Shown through a memo.
    ByAMemo,
    /// As a chat: Enter sends the text and empties the input.
    EnterEmpties,
}

const APPS: [App; 7] = [
    App::TakesAll,
    App::RefusesLetters,
    App::UpperCase,
    App::AtMostSix,
    App::ByAnEffect,
    App::ByAMemo,
    App::EnterEmpties,
];

#[derive(Clone, Copy, Debug)]
enum Does {
    Types(&'static str),
    Key(NamedKey, Code, Modifiers),
    Undoes,
    Redoes,
    Composes,
    Commits(&'static str),
    Clicks(f64),
    Drags(f64, f64),
    /// Presses a button that empties the input.
    Empties,
}

/// An input in an app, a button below it, and all that the app was told.
struct InApp {
    harness: HeadlessHarness,
    id: ViewId,
    told: Rc<RefCell<Vec<String>>>,
    held: RwSignal<String>,
}

impl InApp {
    fn new(app: App) -> Self {
        let root = TestRoot::new();
        let held = RwSignal::new(String::new());
        let told = Rc::new(RefCell::new(Vec::new()));
        let shown = Memo::new(move |_| held.get());
        if let App::ByAnEffect = app {
            Effect::new(move |_| {
                let upper = held.get().to_uppercase();
                if held.get_untracked() != upper {
                    held.set(upper);
                }
            });
        }
        let input = match app {
            App::ByAMemo => TextInput::new(move || shown.get()),
            _ => TextInput::new(move || held.get()),
        };
        let (changes, enters) = (told.clone(), told.clone());
        let input = input
            .on_change(move |text| {
                changes.borrow_mut().push(text.clone());
                held.set(match app {
                    App::RefusesLetters if !text.chars().all(|c| c.is_ascii_digit()) => {
                        held.get_untracked()
                    }
                    App::AtMostSix if text.chars().count() > 6 => held.get_untracked(),
                    App::UpperCase => text.to_uppercase(),
                    _ => text,
                });
            })
            .on_enter(move |text| {
                enters.borrow_mut().push(format!("entered {text}"));
                if let App::EnterEmpties = app {
                    held.set(String::new());
                }
            })
            .style(plain);
        let id = input.view_id();
        let button = Empty::new()
            .style(|s| s.size(200.0, 40.0))
            .on_event_stop(listener::Click, move |_, _| held.set(String::new()));
        let view = Stack::vertical().children((input, button));
        let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 80.0);
        harness.rebuild();
        harness.click(199.0, 20.0);
        Self {
            harness,
            id,
            told,
            held,
        }
    }

    fn does(&mut self, what: Does) {
        let harness = &mut self.harness;
        let z = Key::Character("z".into());
        match what {
            Does::Types(text) => {
                harness.key_press(Key::Character(text.into()), Code::Unidentified, NONE);
            }
            Does::Key(key, code, modifiers) => {
                harness.key_press(Key::Named(key), code, modifiers);
            }
            Does::Undoes => undo(harness),
            Does::Redoes => {
                harness.key_press(z, Code::KeyZ, SHORTCUT | Modifiers::SHIFT);
            }
            Does::Composes => {
                harness.dispatch_event(preedit("ni", None));
            }
            Does::Commits(text) => {
                harness.type_text(text);
            }
            Does::Clicks(x) => click(harness, x),
            Does::Drags(from, to) => {
                harness.pointer_down(from, 20.0);
                harness.pointer_move(to, 20.0);
                harness.pointer_up(to, 20.0);
            }
            Does::Empties => {
                harness.click(100.0, 60.0);
                click(harness, 199.0);
            }
        }
    }

    /// All that was told, what is held, where the caret and the letters are, and what each step
    /// of undo gives.
    fn end(mut self) -> (Vec<String>, String, Vec<Rect>, Vec<f64>) {
        self.harness.queue_events(false);
        self.harness.rebuild();
        let held = self.held.get_untracked();
        let caret = filled(&mut self.harness, self.id, CARET);
        let letters = glyphs(&mut self.harness, self.id);
        self.does(Does::Types("7"));
        for _ in 0..20 {
            self.does(Does::Undoes);
        }
        for _ in 0..20 {
            self.does(Does::Redoes);
        }
        (self.told.take(), held, caret, letters)
    }
}

/// What comes of `steps` with an update after each event, and after each of `batches`.
#[track_caller]
fn same_in_batches(app: App, steps: &[Does], batches: &[usize]) {
    let mut slow = InApp::new(app);
    for step in steps {
        slow.does(*step);
    }
    let mut fast = InApp::new(app);
    let mut left = steps;
    for batch in batches {
        fast.harness.queue_events(true);
        let (now, later) = left.split_at((*batch).min(left.len()));
        for step in now {
            fast.does(*step);
        }
        left = later;
        fast.harness.queue_events(false);
        fast.harness.rebuild();
    }
    for step in left {
        fast.does(*step);
    }
    assert_eq!(fast.end(), slow.end(), "{app:?}, {batches:?}: {steps:?}");
}

#[test]
fn keys_that_come_together_are_typed_one_after_the_other() {
    use Does::*;
    let types = ["1", "2", "3", "4", "5"].map(Types);
    same_in_batches(App::TakesAll, &types, &[2, 3]);
    same_in_batches(
        App::RefusesLetters,
        &["1", "2", "4", "a", "5", "6"].map(Types),
        &[2, 3],
    );
}

#[test]
fn what_enter_sends_does_not_come_back() {
    use Does::*;
    let enter = Key(NamedKey::Enter, Code::Enter, NONE);
    let steps = [
        Types("h"),
        Key(NamedKey::ArrowLeft, Code::ArrowLeft, NONE),
        Types("i"),
        enter,
        Undoes,
        Types("a"),
        enter,
        Types("b"),
    ];
    same_in_batches(App::EnterEmpties, &steps, &[steps.len()]);
    same_in_batches(
        App::TakesAll,
        &[Types("a"), enter, Types("b"), Empties, Undoes],
        &[5],
    );
}

#[test]
fn an_input_does_the_same_in_a_burst_at_random() {
    let seeds = std::env::var("SEEDS").map_or(35, |seeds| seeds.parse().unwrap());
    for seed in 1..=seeds {
        let mut random = Random(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(seed));
        let app = APPS[seed as usize % APPS.len()];
        let key = |random: &mut Random, key, code| {
            let modifiers = [NONE, Modifiers::SHIFT][random.below(2)];
            Does::Key(key, code, modifiers)
        };
        let steps: Vec<Does> = (0..30)
            .map(|_| match random.below(16) {
                0..=4 => Does::Types(random.one(&["a", "1", "2", "é", "你"])),
                5 => Does::Key(NamedKey::Backspace, Code::Backspace, NONE),
                6 => key(&mut random, NamedKey::ArrowLeft, Code::ArrowLeft),
                7 => key(&mut random, NamedKey::ArrowRight, Code::ArrowRight),
                8 => key(&mut random, NamedKey::Home, Code::Home),
                9 => Does::Key(NamedKey::Enter, Code::Enter, NONE),
                10 => Does::Undoes,
                11 => Does::Redoes,
                12 => Does::Composes,
                13 => Does::Commits(random.one(&["你", "3"])),
                14 => match random.below(2) {
                    0 => Does::Clicks(random.below(100) as f64),
                    _ => Does::Drags(random.below(100) as f64, random.below(100) as f64),
                },
                _ => Does::Empties,
            })
            .collect();
        let batches: Vec<usize> = (0..steps.len()).map(|_| 1 + random.below(6)).collect();
        same_in_batches(app, &steps, &batches);
    }
}
