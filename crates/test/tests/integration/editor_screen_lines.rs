//! How often the editor recomputes its screen lines when a text layout is created. Each test
//! runs one ignored test of this file in a child process with `FLOEM_MEMO_COUNTS_DIR` set, since
//! the variable is read once per process.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use floem::kurbo::Rect;
use floem::reactive::{Scope, SignalGet, SignalUpdate, debug::memo_counts};
use floem::style::Style;
use floem::views::editor::{
    Editor, WrapProp,
    text::{SimpleStyling, WrapMethod},
    text_document::TextDocument,
};
use floem_test::prelude::*;

/// Whether this build counts memo computes: only builds with debug assertions do.
const COUNTS: bool = cfg!(debug_assertions);

fn run_child(test: &str) {
    let dir = std::env::temp_dir().join(format!(
        "floem-editor-screen-lines-{}-{test}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("editor_screen_lines::{test}"),
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("FLOEM_MEMO_COUNTS_DIR", &dir)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Reads the screen lines, which nothing in these tests observes, so a stale value computes at
/// the read, and returns the computes so far.
fn computes_after_a_read(ed: &Editor) -> u64 {
    ed.screen_lines.with_untracked(|_| ());
    screen_line_computes()
}

/// Computes so far of the memos floem's editor module creates.
fn screen_line_computes() -> u64 {
    memo_counts()
        .iter()
        .filter(|count| {
            Path::new(count.site.file()).ends_with(PathBuf::from("src/views/editor/mod.rs"))
        })
        .map(|count| count.computes)
        .sum()
}

fn apply_style(ed: &Editor, style: Style) {
    ed.es.update(|es| {
        es.read_explicit(&style, &std::time::Instant::now(), &mut false);
    });
}

/// An editor of 300 lines, every seventh long enough to wrap, scrolled to the middle.
fn scrolled_editor() -> Editor {
    let text = (0..300)
        .map(|i| {
            if i % 7 == 3 {
                format!("{i} {}", "wrapping words ".repeat(12))
            } else {
                format!("line {i}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    let cx = Scope::new();
    let ed = Editor::new(
        cx,
        Rc::new(TextDocument::new(cx, text)),
        Rc::new(SimpleStyling::new()),
        false,
    );
    ed.viewport.set(Rect::new(0.0, 1200.0, 300.0, 1400.0));
    ed
}

#[test]
#[ignore = "run by a_created_layout_recomputes_the_screen_lines_only_when_it_moves_them in a child process"]
fn child_creates_layouts_above_below_and_on_screen() {
    let _root = TestRoot::new();
    let ed = scrolled_editor();
    let lines = || ed.screen_lines.get_untracked().lines;
    let (first, last) = (lines()[0].line, lines().last().unwrap().line);
    let computes = screen_line_computes();
    if !COUNTS {
        assert_eq!(computes, 0, "{:?}", memo_counts());
        return;
    }
    assert!(
        computes > 0,
        "the screen lines are counted: {:?}",
        memo_counts()
    );

    let above = (0..first).rev().find(|line| line % 7 == 3).unwrap();
    ed.text_layout_trigger(above - 1, true);
    assert_eq!(
        computes_after_a_read(&ed),
        computes,
        "a layout of one row created above"
    );
    let viewport = ed.viewport.get_untracked();
    ed.text_layout_trigger(above, true);
    assert_eq!(ed.viewport.get_untracked(), viewport);
    let computes = computes + 1;
    assert_eq!(
        computes_after_a_read(&ed),
        computes,
        "a layout of several rows created above, which moves the text down"
    );

    ed.text_layout_trigger(last + 50, true);
    assert_eq!(
        computes_after_a_read(&ed),
        computes,
        "a layout created below"
    );

    ed.lines().clear_unchanged();
    ed.text_layout_trigger((first + last) / 2, true);
    assert_eq!(
        computes_after_a_read(&ed),
        computes + 1,
        "a layout created on screen"
    );

    apply_style(&ed, Style::new());
    assert_eq!(
        computes_after_a_read(&ed),
        computes + 1,
        "a style pass that changes nothing"
    );

    apply_style(
        &ed,
        Style::new().color(floem::peniko::color::palette::css::RED),
    );
    assert_eq!(
        computes_after_a_read(&ed),
        computes + 1,
        "a style change of colours only"
    );

    apply_style(&ed, Style::new().set(WrapProp, WrapMethod::None));
    assert_eq!(
        computes_after_a_read(&ed),
        computes + 2,
        "a style change that changes the wrap"
    );
}

#[test]
fn a_created_layout_recomputes_the_screen_lines_only_when_it_moves_them() {
    run_child("child_creates_layouts_above_below_and_on_screen");
}

#[test]
#[ignore = "run by making_or_remaking_an_editor_computes_its_screen_lines_once in a child process"]
fn child_makes_and_remakes_an_editor() {
    let _root = TestRoot::new();
    let cx = Scope::new();
    let ed = Editor::new(
        cx,
        Rc::new(TextDocument::new(cx, "one\ntwo")),
        Rc::new(SimpleStyling::new()),
        false,
    );
    if !COUNTS {
        assert_eq!(computes_after_a_read(&ed), 0, "{:?}", memo_counts());
        return;
    }
    assert_eq!(
        screen_line_computes(),
        1,
        "the empty compute at creation; making the view effects leaves it stale"
    );
    assert_eq!(computes_after_a_read(&ed), 2, "one compute at the read");
    ed.update_doc(Rc::new(TextDocument::new(cx, "three")), None);
    assert_eq!(computes_after_a_read(&ed), 3, "a new document");
    ed.recreate_view_effects();
    assert_eq!(computes_after_a_read(&ed), 4, "remade view effects");
}

#[test]
fn making_or_remaking_an_editor_computes_its_screen_lines_once() {
    run_child("child_makes_and_remakes_an_editor");
}
