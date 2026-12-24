//! `TextEditor`'s callback for a change of the text, its themes, and the names it had in 0.2.0.
#![allow(deprecated)]

use std::cell::RefCell;
use std::rc::Rc;
use std::thread;

use floem::prelude::*;
use floem::text::FontWidth;
use floem::views::editor::{
    command::Command,
    core::{
        command::EditCommand, cursor::CursorAffinity, editor::EditType, selection::Selection,
        xi_rope::Rope,
    },
    id::EditorId,
    text::{SimpleStyling, Styling, default_dark_color, default_light_theme},
};
use floem::views::{EditorCustomStyle, TextEditor};
use floem_test::prelude::*;
use futures::executor::block_on;
use serial_test::serial;
use ui_events::keyboard::Modifiers;

/// A window with a `TextEditor` always has an update pending, so it is not one to settle.
fn update(harness: &mut HeadlessHarness) {
    for _ in 0..4 {
        harness.rebuild();
    }
}

/// The text a second copy has by the deltas alone, after each call.
type Copies = Rc<RefCell<(Rope, Vec<String>)>>;

fn edited(listen: impl FnOnce(TextEditor, Copies) -> TextEditor) {
    let root = TestRoot::new();
    let copies = Copies::default();
    copies.borrow_mut().0 = Rope::from("one two");
    let view = listen(TextEditor::new("one two"), copies.clone());
    let editor = view.editor().clone();
    let doc = view.doc();
    let mut harness =
        HeadlessHarness::new_with_size(root, view.style(|s| s.size(200.0, 100.0)), 200.0, 100.0);
    update(&mut harness);
    let calls = |what: &str, texts: &[&str]| {
        assert_eq!(copies.borrow_mut().1.split_off(0), texts, "{what}");
        assert_eq!(doc.text().to_string(), *texts.last().unwrap(), "{what}");
    };

    harness.click(150.0, 5.0);
    harness.type_text("a");
    harness.type_text("b");
    calls("typing", &["one twoa", "one twoab"]);
    let run = |command: EditCommand| {
        doc.run_command(&editor, &Command::Edit(command), None, Modifiers::empty());
    };
    run(EditCommand::DeleteBackward);
    calls("a command", &["one twoa"]);
    run(EditCommand::Undo);
    calls("undo", &["one twoab"]);
    run(EditCommand::Redo);
    calls("redo", &["one twoa"]);
    doc.edit_single(
        Selection::region(0, 3, CursorAffinity::Backward),
        "1",
        EditType::InsertChars,
    );
    calls("the app's edit", &["1 twoa"]);
    let mut ends = [(0, 0), (6, 6)]
        .into_iter()
        .map(|(start, end)| (Selection::region(start, end, CursorAffinity::Backward), "-"));
    doc.edit(&mut ends, EditType::InsertChars);
    calls("the app's edit in two places", &["-1 twoa-"]);
}

fn follow(copies: Copies) -> impl Fn(floem::views::editor::text_document::OnUpdate<'_>) {
    move |change| {
        let mut copies = copies.borrow_mut();
        for delta in change.deltas() {
            copies.0 = delta.apply(&copies.0);
        }
        let text = copies.0.to_string();
        copies.1.push(text);
    }
}

#[test]
#[serial]
fn on_update_runs_once_for_each_change_with_its_deltas() {
    edited(|editor, copies| editor.on_update(follow(copies)));
}

#[test]
#[serial]
fn update_is_on_update() {
    edited(|editor, copies| editor.update(follow(copies)));
}

fn picture(style: impl Fn(EditorCustomStyle) -> EditorCustomStyle + 'static) -> Vec<u8> {
    let root = TestRoot::new();
    let view = TextEditor::new("fn main() {\n    \tone two\n}\n")
        .editor_style(style)
        .style(|s| s.size(200.0, 100.0));
    let editor = view.editor().clone();
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 100.0);
    update(&mut harness);
    editor
        .cursor
        .update(|c| c.set_offset(5, CursorAffinity::Backward, false, false));
    editor
        .cursor
        .update(|c| c.set_offset(9, CursorAffinity::Backward, true, false));
    update(&mut harness);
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

#[test]
#[serial]
fn a_theme_is_the_picture_its_old_function_gives_at_its_place_in_the_chain() {
    let red = floem::peniko::Color::from_rgb8(200, 0, 0);
    let plain = picture(|s| s);
    let dark = picture(|s| s.dark_theme());
    let light = picture(|s| s.light_theme());
    assert!(plain != dark && plain != light && dark != light);
    assert!(dark == picture(default_dark_color), "dark");
    assert!(light == picture(default_light_theme), "light");

    let after = picture(move |s| s.dark_theme().selection_color(red));
    assert!(after != dark, "a color after the theme is used");
    assert!(after == picture(move |s| default_dark_color(s).selection_color(red)));
    assert!(dark == picture(move |s| s.selection_color(red).dark_theme()));
}

#[test]
fn set_stretch_is_set_font_width() {
    let mut new = SimpleStyling::new();
    let mut old = SimpleStyling::new();
    new.set_font_width(FontWidth::CONDENSED);
    old.set_stretch(FontWidth::CONDENSED);
    let width = |styling: SimpleStyling| styling.font_width(EditorId::next(), 0);
    assert_eq!(width(new), FontWidth::CONDENSED);
    assert_eq!(width(old), FontWidth::CONDENSED);
}
