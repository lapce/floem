//! Editors on one document, in a window.

use floem::kurbo::Vec2;
use floem::reactive::{SignalGet, SignalUpdate, SignalWith};
use floem::views::editor::{
    Editor,
    core::{cursor::CursorAffinity, editor::EditType, selection::Selection},
};
use floem::views::{TextEditor, text_editor};
use floem_test::prelude::*;
use serial_test::serial;

/// Two short editors on 200 lines, each with its caret at `carets`, the second scrolled to the
/// middle of the text.
fn window(carets: (usize, usize)) -> (HeadlessHarness, Editor, Editor) {
    let root = TestRoot::new();
    let sized = |editor: TextEditor| editor.style(|s| s.size(300.0, 150.0));
    let first = text_editor(text());
    let second = first.shared_editor();
    let (a, b) = (first.editor().clone(), second.editor().clone());
    let view = Stack::new().children((sized(first), sized(second)));
    let mut harness = HeadlessHarness::new_with_size(root, view.into_any(), 700.0, 200.0);
    harness.settle().unwrap();
    for (editor, at) in [(&a, carets.0), (&b, carets.1)] {
        editor
            .cursor
            .update(|c| c.set_offset(at, CursorAffinity::Backward, false, false));
    }
    harness.settle().unwrap();
    b.scroll_to.set(Some(Vec2::new(0.0, 1500.0)));
    harness.settle().unwrap();
    assert_eq!(top(&b), 1500.0);
    (harness, a, b)
}

fn text() -> String {
    (0..200).map(|n| format!("line {n}\n")).collect()
}

fn top(editor: &Editor) -> f64 {
    editor.viewport.with_untracked(|v| v.y0)
}

#[test]
#[serial]
fn an_edit_made_elsewhere_does_not_scroll_an_editor_to_its_caret() {
    let end = text().len();
    for caret in [0, end] {
        for at in [0, end / 2, end] {
            let (mut harness, a, b) = window((at, caret));
            for _ in 0..2 {
                a.receive_char("x");
                harness.settle().unwrap();
                assert_eq!(top(&b), 1500.0, "typed at {at}, caret at {caret}");
            }
            a.doc().edit_single(
                Selection::caret(at, CursorAffinity::Backward),
                "y",
                EditType::Other,
            );
            harness.settle().unwrap();
            assert_eq!(top(&b), 1500.0, "app's edit at {at}, caret at {caret}");
        }
    }
}

#[test]
#[serial]
fn an_editors_own_edit_scrolls_it_to_its_caret_after_one_made_elsewhere() {
    let (mut harness, a, b) = window((0, 0));
    a.receive_char("x");
    b.receive_char("y");
    harness.settle().unwrap();
    assert_eq!(top(&b), 0.0);
    assert_eq!(b.cursor.with_untracked(|c| c.offset()), 2);
}
