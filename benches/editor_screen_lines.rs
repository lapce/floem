//! A benchmark of an editor's screen lines over a scripted session: size, scroll, narrow, wrap
//! off and on, edits above and on screen, a styling change, and text layouts created above,
//! below and on screen, reading the screen lines after each step.
//!
//! The measured body is an `#[inline(never)]` function named `measured_*` that defines no
//! closures, so callgrind can count only the measured work with
//! `--toggle-collect='*measured_*'`. The bench checks once, before it is measured, that the
//! screen lines after the script equal the document's computation.

use std::rc::Rc;
use std::time::Instant;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use floem::headless::TestRoot;
use floem::kurbo::Rect;
use floem::reactive::{Scope, SignalGet, SignalUpdate};
use floem::style::Style;
use floem::views::editor::core::{
    buffer::rope_text::RopeText, cursor::CursorAffinity, editor::EditType, selection::Selection,
};
use floem::views::editor::{
    Editor, WrapProp,
    text::{SimpleStyling, WrapMethod},
    text_document::TextDocument,
};

fn text() -> String {
    (0..300)
        .map(|i| {
            if i % 7 == 3 {
                format!("{i} {}", "wrapping words ".repeat(12))
            } else {
                format!("line {i}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn editor() -> Editor {
    let cx = Scope::new();
    Editor::new(
        cx,
        Rc::new(TextDocument::new(cx, text())),
        Rc::new(SimpleStyling::new()),
        false,
    )
}

/// An editor whose screen lines have been read once, as a shown editor's have, so the measured
/// script starts from computed screen lines and text layouts.
fn shown_editor() -> Editor {
    let ed = editor();
    read(&ed);
    ed
}

fn set_wrap(ed: &Editor, wrap: WrapMethod) {
    ed.es.update(|es| {
        es.read_explicit(
            &Style::new().set(WrapProp, wrap),
            &Instant::now(),
            &mut false,
        );
    });
}

fn read(ed: &Editor) -> usize {
    std::hint::black_box(ed.screen_lines.get_untracked().lines.len())
}

fn first_line(ed: &Editor) -> usize {
    ed.screen_lines.get_untracked().lines[0].line
}

fn last_line(ed: &Editor) -> usize {
    ed.screen_lines.get_untracked().lines.last().unwrap().line
}

fn edit_at_line(ed: &Editor, line: usize, text: &str) {
    let offset = ed.rope_text().offset_of_line(line);
    ed.doc().edit_single(
        Selection::caret(offset, CursorAffinity::Backward),
        text,
        EditType::InsertChars,
    );
}

fn larger_styling(ed: &Editor) {
    let mut larger = SimpleStyling::new();
    larger.set_font_size(20);
    ed.update_styling(Rc::new(larger));
}

fn wrapping_line_above(ed: &Editor) -> usize {
    (0..first_line(ed))
        .rev()
        .find(|line| line % 7 == 3)
        .unwrap()
}

#[inline(never)]
fn measured_script(ed: &Editor) {
    ed.viewport.set(Rect::new(0.0, 0.0, 300.0, 200.0));
    read(ed);
    ed.viewport.set(Rect::new(0.0, 1200.0, 300.0, 1400.0));
    read(ed);
    ed.viewport.set(Rect::new(0.0, 1200.0, 180.0, 1400.0));
    read(ed);
    set_wrap(ed, WrapMethod::None);
    read(ed);
    set_wrap(ed, WrapMethod::EditorWidth);
    read(ed);
    edit_at_line(ed, 0, "inserted above\n");
    read(ed);
    edit_at_line(
        ed,
        first_line(ed) + 2,
        "long words on screen long words on screen ",
    );
    read(ed);
    larger_styling(ed);
    read(ed);
    ed.text_layout_trigger(wrapping_line_above(ed), true);
    read(ed);
    ed.text_layout_trigger(last_line(ed) + 50, true);
    read(ed);
    ed.lines().clear_unchanged();
    ed.text_layout_trigger((first_line(ed) + last_line(ed)) / 2, true);
    read(ed);
}

fn bench_script(c: &mut Criterion) {
    let _root = TestRoot::new();
    let mut checked = false;
    c.bench_function("editor_screen_lines_script", |b| {
        if !checked {
            let ed = shown_editor();
            measured_script(&ed);
            let shown = ed.screen_lines.get_untracked();
            let computed = ed.doc().compute_screen_lines(&ed, shown.base);
            assert!(
                shown == computed && !shown.lines.is_empty(),
                "the screen lines after the script equal the document's computation"
            );
            checked = true;
        }
        b.iter_batched(
            shown_editor,
            |ed| measured_script(&ed),
            BatchSize::SmallInput,
        );
    });
}

criterion_group!(benches, bench_script);
criterion_main!(benches);
