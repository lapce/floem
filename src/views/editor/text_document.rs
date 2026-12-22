use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::Rc,
};

use floem_editor_core::{
    buffer::{Buffer, InvalLines, rope_text::RopeText},
    command::EditCommand,
    cursor::Cursor,
    editor::{Action, EditConf, EditType},
    mode::{Mode, MotionMode},
    register::Register,
    selection::Selection,
    word::WordCursor,
};
use floem_reactive::{Effect, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith};
use lapce_xi_rope::{Rope, RopeDelta};
use smallvec::{SmallVec, smallvec};
use ui_events::keyboard::Modifiers;

use super::{
    Editor, EditorStyle,
    actions::{CommonAction, handle_command_default},
    command::{Command, CommandExecuted},
    id::EditorId,
    phantom_text::{PhantomText, PhantomTextKind, PhantomTextLine},
    text::{Document, DocumentPhantom, PreeditData, SystemClipboard},
};

type PreCommandFn = Box<dyn Fn(PreCommand) -> CommandExecuted>;
#[derive(Debug, Clone)]
pub struct PreCommand<'a> {
    pub editor: &'a Editor,
    pub cmd: &'a Command,
    pub count: Option<usize>,
    pub mods: Modifiers,
}

type OnUpdateFn = Box<dyn Fn(OnUpdate)>;
#[derive(Debug, Clone)]
pub struct OnUpdate<'a> {
    /// Optional because the document can be edited from outside any editor views
    pub editor: Option<&'a Editor>,
    deltas: &'a [(Rope, RopeDelta, InvalLines)],
}
impl<'a> OnUpdate<'a> {
    pub fn deltas(&self) -> impl Iterator<Item = &'a RopeDelta> {
        self.deltas.iter().map(|(_, delta, _)| delta)
    }
}

/// A simple text document that holds content in a rope.
///
/// This can be used as a base structure for common operations.
#[derive(Clone)]
pub struct TextDocument {
    buffer: RwSignal<Buffer>,
    cache_rev: RwSignal<u64>,
    preedit: PreeditData,

    /// Whether to keep the indent of the previous line when inserting a new line
    pub keep_indent: Cell<bool>,
    /// Whether to automatically indent the new line via heuristics
    pub auto_indent: Cell<bool>,

    pub placeholders: RwSignal<HashMap<EditorId, String>>,

    // (cmd: &Command, count: Option<usize>, modifiers: ModifierState)
    /// Ran before a command is executed. If it says that it executed the command, then handlers
    /// after it will not be called.
    pre_command: Rc<RefCell<HashMap<EditorId, SmallVec<[PreCommandFn; 1]>>>>,

    on_updates: Rc<RefCell<SmallVec<[OnUpdateFn; 1]>>>,
}
impl TextDocument {
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(cx: Scope, text: impl Into<Rope>) -> TextDocument {
        let text = text.into();
        let buffer = Buffer::new(text);
        let preedit = PreeditData {
            preedit: cx.create_rw_signal(None),
        };
        let cache_rev = cx.create_rw_signal(0);

        let placeholders = cx.create_rw_signal(HashMap::new());

        // Whenever the placeholders change, update the cache rev
        Effect::new(move |_| {
            placeholders.track();
            cache_rev.try_update(|cache_rev| {
                *cache_rev += 1;
            });
        });

        TextDocument {
            buffer: cx.create_rw_signal(buffer),
            cache_rev,
            preedit,
            keep_indent: Cell::new(true),
            auto_indent: Cell::new(false),
            placeholders,
            pre_command: Rc::new(RefCell::new(HashMap::new())),
            on_updates: Rc::new(RefCell::new(SmallVec::new())),
        }
    }

    fn update_cache_rev(&self) {
        self.cache_rev.try_update(|cache_rev| {
            *cache_rev += 1;
        });
    }

    fn on_update(&self, ed: Option<&Editor>, deltas: &[(Rope, RopeDelta, InvalLines)]) {
        let on_updates = self.on_updates.borrow();
        let data = OnUpdate { editor: ed, deltas };
        for on_update in on_updates.iter() {
            on_update(data.clone());
        }
    }

    pub fn add_pre_command(
        &self,
        id: EditorId,
        pre_command: impl Fn(PreCommand) -> CommandExecuted + 'static,
    ) {
        let pre_command: PreCommandFn = Box::new(pre_command);
        self.pre_command
            .borrow_mut()
            .insert(id, smallvec![pre_command]);
    }

    pub fn clear_pre_commands(&self) {
        self.pre_command.borrow_mut().clear();
    }

    pub fn add_on_update(&self, on_update: impl Fn(OnUpdate) + 'static) {
        self.on_updates.borrow_mut().push(Box::new(on_update));
    }

    pub fn clear_on_updates(&self) {
        self.on_updates.borrow_mut().clear();
    }

    pub fn add_placeholder(&self, editor_id: EditorId, placeholder: String) {
        self.placeholders.update(|placeholders| {
            placeholders.insert(editor_id, placeholder);
        });
    }

    fn placeholder(&self, editor_id: EditorId) -> Option<String> {
        self.placeholders
            .with_untracked(|placeholders| placeholders.get(&editor_id).cloned())
    }
}
impl Document for TextDocument {
    fn text(&self) -> Rope {
        self.buffer.with_untracked(|buffer| buffer.text().clone())
    }

    fn cache_rev(&self) -> RwSignal<u64> {
        self.cache_rev
    }

    fn preedit(&self) -> PreeditData {
        self.preedit.clone()
    }

    fn run_command(
        &self,
        ed: &Editor,
        cmd: &Command,
        count: Option<usize>,
        modifiers: Modifiers,
    ) -> CommandExecuted {
        let pre_commands = self.pre_command.borrow();
        let pre_commands = pre_commands.get(&ed.id());
        let pre_commands = pre_commands.iter().flat_map(|c| c.iter());
        let data = PreCommand {
            editor: ed,
            cmd,
            count,
            mods: modifiers,
        };

        for pre_command in pre_commands {
            if pre_command(data.clone()) == CommandExecuted::Yes {
                return CommandExecuted::Yes;
            }
        }

        handle_command_default(ed, self, cmd, count, modifiers)
    }

    fn receive_char(&self, ed: &Editor, c: &str) {
        if ed.read_only.get_untracked() {
            return;
        }

        let mode = ed.cursor.with_untracked(|c| c.get_mode());
        if mode == Mode::Insert {
            let mut cursor = ed.cursor.get_untracked();
            {
                let old_cursor_mode = cursor.mode.clone();
                let deltas = self
                    .buffer
                    .try_update(|buffer| {
                        Action::insert(
                            &mut cursor,
                            buffer,
                            c,
                            &|_, c, offset| {
                                WordCursor::new(&self.text(), offset).previous_unmatched(c)
                            },
                            // TODO: ?
                            false,
                            false,
                        )
                    })
                    .unwrap();
                self.buffer.update(|buffer| {
                    buffer.set_cursor_before(old_cursor_mode);
                    buffer.set_cursor_after(cursor.mode.clone());
                });
                // TODO: line specific invalidation
                self.update_cache_rev();
                self.on_update(Some(ed), &deltas);
            }
            ed.cursor.set(cursor);
        }
    }

    fn edit(&self, iter: &mut dyn Iterator<Item = (Selection, &str)>, edit_type: EditType) {
        let deltas = self
            .buffer
            .try_update(|buffer| buffer.edit(iter, edit_type));
        let deltas = deltas.map(|x| [x]);
        let deltas = deltas.as_ref().map(|x| x as &[_]).unwrap_or(&[]);

        self.update_cache_rev();
        self.on_update(None, deltas);
    }
}
impl DocumentPhantom for TextDocument {
    fn phantom_text(&self, edid: EditorId, styling: &EditorStyle, line: usize) -> PhantomTextLine {
        let mut text = SmallVec::new();

        if self.buffer.with_untracked(Buffer::is_empty)
            && self.preedit.preedit.with_untracked(|p| p.is_none())
            && let Some(placeholder) = self.placeholder(edid)
        {
            text.push(PhantomText {
                kind: PhantomTextKind::Placeholder,
                col: 0,
                affinity: None,
                text: placeholder,
                font_size: None,
                fg: Some(styling.placeholder_color()),
                bg: None,
                under_line: None,
            });
        }

        if let Some(preedit) = self.preedit_phantom(Some(styling.preedit_underline_color()), line) {
            text.push(preedit);
        }

        PhantomTextLine { text }
    }

    fn has_multiline_phantom(&self, edid: EditorId, _styling: &EditorStyle) -> bool {
        if !self.buffer.with_untracked(Buffer::is_empty) {
            return false;
        }

        let placeholder_ml = self.placeholders.with_untracked(|placeholder| {
            let Some(placeholder) = placeholder.get(&edid) else {
                return false;
            };

            placeholder.lines().count() > 1
        });

        if placeholder_ml {
            return true;
        }

        self.preedit.preedit.with_untracked(|preedit| {
            let Some(preedit) = preedit else {
                return false;
            };

            preedit.text.lines().count() > 1
        })
    }
}
impl CommonAction for TextDocument {
    fn exec_motion_mode(
        &self,
        _ed: &Editor,
        cursor: &mut Cursor,
        motion_mode: MotionMode,
        range: Range<usize>,
        is_vertical: bool,
        register: &mut Register,
    ) {
        self.buffer.try_update(move |buffer| {
            Action::execute_motion_mode(cursor, buffer, motion_mode, range, is_vertical, register)
        });
    }

    fn do_edit(
        &self,
        ed: &Editor,
        cursor: &mut Cursor,
        cmd: &EditCommand,
        modal: bool,
        register: &mut Register,
        smart_tab: bool,
    ) -> bool {
        if ed.read_only.get_untracked() && !cmd.not_changing_buffer() {
            return false;
        }

        let mut clipboard = SystemClipboard::new();
        let old_cursor = cursor.mode.clone();
        // TODO: configurable comment token
        let deltas = self
            .buffer
            .try_update(|buffer| {
                Action::do_edit(
                    cursor,
                    buffer,
                    cmd,
                    &mut clipboard,
                    register,
                    EditConf {
                        modal,
                        comment_token: "",
                        smart_tab,
                        keep_indent: self.keep_indent.get(),
                        auto_indent: self.auto_indent.get(),
                    },
                )
            })
            .unwrap();

        if !deltas.is_empty() {
            self.buffer.update(|buffer| {
                buffer.set_cursor_before(old_cursor);
                buffer.set_cursor_after(cursor.mode.clone());
            });

            self.update_cache_rev();
            self.on_update(Some(ed), &deltas);
        }

        !deltas.is_empty()
    }
}

impl std::fmt::Debug for TextDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut s = f.debug_struct("TextDocument");
        s.field("text", &self.text());
        s.finish()
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, cell::RefCell, rc::Rc, time::Instant};

    use floem_editor_core::{
        command::{EditCommand, MotionModeCommand, MoveCommand, MultiSelectionCommand},
        cursor::{Cursor, CursorAffinity, CursorMode},
        editor::EditType,
        mode::VisualMode,
        selection::{SelRegion, Selection},
    };
    use floem_reactive::{Scope, SignalGet, SignalUpdate, SignalWith};
    use lapce_xi_rope::{DeltaElement, Rope, RopeDelta};
    use peniko::kurbo::{Rect, Size};
    use ui_events::keyboard::Modifiers;

    use super::TextDocument;
    use crate::{
        headless::TestRoot,
        style::Style,
        views::editor::{
            Editor, Modal,
            command::{Command, CommandExecuted},
            text::{Document, ExtCmdDocument, Preedit, SimpleStyling},
        },
    };

    const BACKWARD: CursorAffinity = CursorAffinity::Backward;

    fn editor(cx: Scope, doc: Rc<dyn Document>, modal: bool) -> Editor {
        let ed = Editor::new(cx, doc, Rc::new(SimpleStyling::new()), modal);
        ed.viewport
            .set(Rect::ZERO.with_size(Size::new(f64::MAX, f64::MAX)));
        ed.es.update(|es| {
            es.read_explicit(&Style::new().set(Modal, modal), &Instant::now(), &mut false);
        });
        ed
    }

    /// `doc` inside two command wrappers.
    fn wrapped(doc: &TextDocument) -> Rc<dyn Document> {
        let inner = ExtCmdDocument::new(doc.clone(), |_: &Editor, _: &Command, _, _| {
            CommandExecuted::No
        });
        Rc::new(ExtCmdDocument::new(
            inner,
            |_: &Editor, _: &Command, _, _| CommandExecuted::No,
        ))
    }

    /// Two editors on one document, the second through wrappers.
    fn two(text: &str, modal: bool) -> (TextDocument, Editor, Editor) {
        let cx = Scope::new();
        let doc = TextDocument::new(cx, text);
        let first = editor(cx, Rc::new(doc.clone()), modal);
        let second = editor(cx, wrapped(&doc), modal);
        (doc, first, second)
    }

    fn run(ed: &Editor, cmd: Command) {
        ed.doc().run_command(ed, &cmd, None, Modifiers::empty());
    }

    fn insert(start: usize, end: usize) -> CursorMode {
        CursorMode::Insert(Selection::region(start, end, BACKWARD))
    }

    fn normal(offset: usize) -> CursorMode {
        CursorMode::Normal {
            offset,
            affinity: BACKWARD,
        }
    }

    fn put(ed: &Editor, mode: CursorMode) {
        ed.cursor.update(|c| c.mode = mode);
    }

    fn mode(ed: &Editor) -> CursorMode {
        ed.cursor.with_untracked(|c| c.mode.clone())
    }

    fn offset(ed: &Editor) -> usize {
        ed.cursor.with_untracked(|c| c.offset())
    }

    fn replace(doc: &TextDocument, start: usize, end: usize, with: &str) {
        doc.edit_single(
            Selection::region(start, end, BACKWARD),
            with,
            EditType::Other,
        );
    }

    /// Where `delta` moves `at`: the bytes kept before it, and those put in before it. What is
    /// put in right at it counts when it stays `after`.
    fn moved(delta: &RopeDelta, at: usize, after: bool) -> usize {
        let (mut new, mut kept_to) = (0, 0);
        for el in &delta.els {
            match el {
                DeltaElement::Copy(start, end) => {
                    new += at.clamp(*start, *end) - start;
                    kept_to = *end;
                }
                DeltaElement::Insert(text) => {
                    if at > kept_to || (at == kept_to && after) {
                        new += text.len();
                    }
                }
            }
        }
        new
    }

    fn moved_selection(delta: &RopeDelta, selection: &Selection) -> Selection {
        let mut new = Selection::new();
        for r in selection.regions() {
            let (start, end) = (moved(delta, r.start, true), moved(delta, r.end, true));
            new.add_region(SelRegion::new(start, end, r.affinity, None));
        }
        new
    }

    fn moved_mode(delta: &RopeDelta, mode: &CursorMode) -> CursorMode {
        match mode.clone() {
            CursorMode::Normal { offset, affinity } => CursorMode::Normal {
                offset: moved(delta, offset, true),
                affinity,
            },
            CursorMode::Visual {
                start,
                end,
                mode,
                affinity,
            } => CursorMode::Visual {
                start: moved(delta, start, false),
                end: moved(delta, end, true),
                mode,
                affinity,
            },
            CursorMode::Insert(selection) => CursorMode::Insert(moved_selection(delta, &selection)),
        }
    }

    fn offsets(cursor: &Cursor) -> Vec<usize> {
        let mut all = match &cursor.mode {
            CursorMode::Normal { offset, .. } => vec![*offset],
            CursorMode::Visual { start, end, .. } => vec![*start, *end],
            CursorMode::Insert(_) => vec![],
        };
        let current = match &cursor.mode {
            CursorMode::Insert(selection) => Some(selection),
            _ => None,
        };
        for selection in current.into_iter().chain(&cursor.history_selections) {
            all.extend(selection.regions().iter().flat_map(|r| [r.start, r.end]));
        }
        all
    }

    fn assert_inside(ed: &Editor, text: &str, what: &str) {
        for offset in offsets(&ed.cursor.get_untracked()) {
            assert!(
                text.is_char_boundary(offset),
                "{what}: {offset} in {text:?}, {:?}",
                ed.cursor.get_untracked()
            );
        }
    }

    /// The deltas `doc` reports from now on.
    fn reported(doc: &TextDocument) -> Rc<RefCell<Vec<RopeDelta>>> {
        let deltas = Rc::new(RefCell::new(Vec::new()));
        let to = deltas.clone();
        doc.add_on_update(move |update| to.borrow_mut().extend(update.deltas().cloned()));
        deltas
    }

    fn preedit(doc: &TextDocument, offset: usize) {
        doc.preedit().preedit.set(Some(Preedit {
            text: "ime".to_string(),
            cursor: None,
            offset,
        }));
    }

    fn preedit_offset(doc: &TextDocument) -> Option<usize> {
        doc.preedit()
            .preedit
            .with_untracked(|p| p.as_ref().map(|p| p.offset))
    }

    #[test]
    fn deleting_everything_in_one_editor_leaves_the_other_able_to_type() {
        let _root = TestRoot::new();
        let (doc, first, second) = two("Hello world", false);
        put(&first, insert(11, 11));
        run(
            &second,
            Command::MultiSelection(MultiSelectionCommand::SelectAll),
        );
        run(&second, Command::Edit(EditCommand::DeleteForward));
        first.receive_char("x");
        assert_eq!(doc.text().to_string(), "x");
        assert_eq!((offset(&first), offset(&second)), (1, 1));
    }

    #[test]
    fn a_character_of_several_bytes_typed_in_one_editor_moves_the_others_cursor() {
        let _root = TestRoot::new();
        let (doc, first, second) = two("a", false);
        put(&first, insert(1, 1));
        second.receive_char("あ");
        first.receive_char(" ");
        assert_eq!(doc.text().to_string(), "あa ");
        assert_eq!((offset(&first), offset(&second)), (5, 3));
    }

    #[test]
    fn an_edit_by_the_app_moves_the_only_editors_cursor() {
        let _root = TestRoot::new();
        let (doc, first, _) = two("Hello world", false);
        put(&first, insert(11, 11));
        replace(&doc, 0, 11, "");
        first.receive_char("x");
        assert_eq!(doc.text().to_string(), "x");
    }

    #[test]
    fn an_edit_anywhere_about_a_selection_moves_it_in_every_mode() {
        let _root = TestRoot::new();
        let text = "aあ\nbé";
        let at: Vec<usize> = (0..=text.len())
            .filter(|&i| text.is_char_boundary(i))
            .collect();
        let pairs: Vec<(usize, usize)> = at
            .iter()
            .flat_map(|&a| at.iter().map(move |&b| (a, b)))
            .collect();
        for &(start, end) in &pairs {
            let visual = CursorMode::Visual {
                start,
                end,
                mode: VisualMode::Normal,
                affinity: BACKWARD,
            };
            for before in [insert(start, end), visual, normal(end)] {
                for &(from, to) in pairs.iter().filter(|(from, to)| from <= to) {
                    for with in ["", "うx"] {
                        let (doc, first, second) = two(text, false);
                        let deltas = reported(&doc);
                        put(&first, before.clone());
                        put(&second, before.clone());
                        replace(&doc, from, to, with);
                        let expected = moved_mode(&deltas.borrow()[0], &before);
                        let what = format!("{before:?}, {from}..{to} to {with:?}");
                        assert_eq!(mode(&first), expected, "{what}");
                        assert_eq!(mode(&second), expected, "wrapped, {what}");
                        assert_inside(&first, &doc.text().to_string(), &what);
                    }
                }
            }
        }
    }

    #[test]
    fn an_operator_with_a_motion_moves_the_other_editors_cursor_and_is_reported() {
        let _root = TestRoot::new();
        for (operator, text) in [
            (MotionModeCommand::MotionModeDelete, "あい うえ\nb"),
            (MotionModeCommand::MotionModeIndent, "あい うえ\nb"),
            (MotionModeCommand::MotionModeOutdent, "    あい うえ\nb"),
        ] {
            let (doc, first, second) = two(text, true);
            let deltas = reported(&doc);
            let end = text.len();
            put(&second, normal(end));
            run(&first, Command::MotionMode(operator.clone()));
            run(&first, Command::Move(MoveCommand::WordForward));
            let deltas = deltas.borrow();
            assert_eq!(deltas.len(), 1, "{operator:?} is reported once");
            assert_ne!(doc.text().len(), end, "{operator:?} edits");
            assert_eq!(offset(&second), doc.text().len(), "{operator:?}");
            assert_eq!(
                first.cursor.with_untracked(|c| c.motion_mode.clone()),
                None,
                "{operator:?} is done"
            );
        }
    }

    #[test]
    fn indent_and_outdent_with_a_motion_leave_the_cursor_on_its_text() {
        let _root = TestRoot::new();
        for (operator, text, at, expected) in [
            (MotionModeCommand::MotionModeOutdent, "    あい", 7, 3),
            (MotionModeCommand::MotionModeIndent, "あい", 3, 7),
        ] {
            let (doc, first, _) = two(text, true);
            put(&first, normal(at));
            run(&first, Command::MotionMode(operator.clone()));
            run(&first, Command::MotionMode(operator.clone()));
            assert_inside(&first, &doc.text().to_string(), "after the operator");
            assert_eq!(offset(&first), expected, "{operator:?}");
        }
    }

    #[test]
    fn select_undo_after_an_edit_gives_a_selection_inside_the_text() {
        let _root = TestRoot::new();
        for editing in 0..2 {
            let (doc, first, second) = two("あいう", false);
            for ed in [&first, &second] {
                ed.cursor.update(|c| {
                    c.mode = insert(3, 9);
                    c.set_insert(Selection::region(0, 9, BACKWARD));
                });
            }
            let edits = [&first, &second][editing];
            run(edits, Command::Edit(EditCommand::DeleteBackward));
            assert_eq!(doc.text().to_string(), "");
            for ed in [&first, &second] {
                run(
                    ed,
                    Command::MultiSelection(MultiSelectionCommand::SelectUndo),
                );
                assert_eq!(mode(ed), insert(0, 0));
                ed.receive_char("x");
            }
            assert_eq!(doc.text().to_string(), "xx");
        }
    }

    #[test]
    fn composed_text_moves_with_an_edit_before_it() {
        let _root = TestRoot::new();
        let (doc, first, _) = two("aあb", false);
        put(&first, insert(4, 4));
        first.set_preedit("ime".to_string(), None, 4);
        replace(&doc, 0, 1, "");
        assert_eq!(preedit_offset(&doc), Some(3));
        first.commit_preedit();
        assert_eq!(doc.text().to_string(), "あimeb");
        assert_eq!(preedit_offset(&doc), None);
    }

    #[test]
    fn a_handler_that_edits_finds_every_cursor_moved_and_moves_them_again() {
        let _root = TestRoot::new();
        for handler_first in [true, false] {
            for motion in [false, true] {
                let cx = Scope::new();
                let doc = TextDocument::new(cx, "abc def");
                let seen = Rc::new(RefCell::new(Vec::new()));
                let editors: Rc<RefCell<Vec<Editor>>> = Rc::default();
                let handle = || {
                    let (to, seen, editors) = (doc.clone(), seen.clone(), editors.clone());
                    let nested = Cell::new(false);
                    doc.add_on_update(move |_| {
                        if !nested.replace(true) {
                            *seen.borrow_mut() = editors.borrow().iter().map(offset).collect();
                            replace(&to, 0, 0, "あ");
                        }
                    });
                };
                if handler_first {
                    handle();
                }
                let first = editor(cx, Rc::new(doc.clone()), motion);
                let second = editor(cx, wrapped(&doc), motion);
                editors.borrow_mut().extend([first.clone(), second.clone()]);
                if !handler_first {
                    handle();
                }
                let what = format!("handler first: {handler_first}, motion: {motion}");
                if motion {
                    put(&first, normal(4));
                    put(&second, normal(7));
                    run(
                        &first,
                        Command::MotionMode(MotionModeCommand::MotionModeDelete),
                    );
                    run(&first, Command::Move(MoveCommand::WordBackward));
                    assert_eq!(doc.text().to_string(), "あdef", "{what}");
                    assert_eq!(*seen.borrow(), [0, 3], "{what}");
                    assert_eq!((offset(&first), offset(&second)), (3, 6), "{what}");
                } else {
                    put(&first, insert(1, 1));
                    put(&second, insert(7, 7));
                    first.receive_char("x");
                    assert_eq!(doc.text().to_string(), "あaxbc def", "{what}");
                    assert_eq!(*seen.borrow(), [2, 8], "{what}");
                    assert_eq!((offset(&first), offset(&second)), (5, 11), "{what}");
                }
            }
        }
    }

    #[test]
    fn clearing_the_apps_handlers_does_not_stop_the_cursors() {
        let _root = TestRoot::new();
        let (doc, first, second) = two("abc", false);
        let deltas = reported(&doc);
        doc.clear_on_updates();
        put(&second, insert(3, 3));
        first.receive_char("x");
        assert_eq!(offset(&second), 4);
        assert!(deltas.borrow().is_empty());
    }

    #[test]
    fn another_document_keeps_the_cursor_inside_its_text() {
        let _root = TestRoot::new();
        for (text, expected) in [("ab", 2), ("aあい", 4), ("abcdef", 5)] {
            let cx = Scope::new();
            let old = TextDocument::new(cx, "abcdef");
            let ed = editor(cx, Rc::new(old.clone()), false);
            put(&ed, insert(5, 5));
            ed.cursor
                .update(|c| c.history_selections = vec![Selection::caret(6, BACKWARD)]);
            let new = TextDocument::new(cx, text);
            ed.update_doc(wrapped(&new), None);
            assert_eq!(offset(&ed), expected, "in {text:?}");
            assert_eq!(
                ed.cursor.with_untracked(|c| c.history_selections.len()),
                0,
                "earlier selections"
            );
            replace(&old, 0, 3, "");
            assert_eq!(offset(&ed), expected, "after an edit to the old document");
            replace(&new, 0, 1, "xy");
            assert_eq!(offset(&ed), expected + 1, "after an edit to the new one");
        }
    }

    /// The commands the random edits pick from: those that change the text or the mode, without
    /// the ones on the system's clipboard.
    fn edit_commands() -> Vec<EditCommand> {
        use EditCommand::*;
        vec![
            MoveLineUp,
            MoveLineDown,
            InsertNewLine,
            InsertTab,
            NewLineAbove,
            NewLineBelow,
            DeleteBackward,
            DeleteForward,
            DeleteSelection,
            DeleteLine,
            DeleteForwardAndInsert,
            DeleteWordAndInsert,
            DeleteLineAndInsert,
            DeleteWordForward,
            DeleteWordBackward,
            DeleteToBeginningOfLine,
            DeleteToEndOfLine,
            DeleteToEndOfLineAndInsert,
            JoinLines,
            IndentLine,
            OutdentLine,
            ToggleLineComment,
            Undo,
            Undo,
            Undo,
            Redo,
            Redo,
            Yank,
            Paste,
            PasteBefore,
            NormalMode,
            InsertMode,
            Append,
            ToggleVisualMode,
            ToggleLinewiseVisualMode,
            ToggleBlockwiseVisualMode,
            DuplicateLineUp,
            DuplicateLineDown,
            NormalizeLineEndings,
        ]
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 16) as usize % n
        }

        fn pick<T: Clone>(&mut self, from: &[T]) -> T {
            from[self.below(from.len())].clone()
        }

        fn text(&mut self, len: usize) -> String {
            let parts = ["a", "b ", " ", "\n", "\n    ", "あ", "é", "(", ")", "\t"];
            (0..self.below(len)).map(|_| self.pick(&parts)).collect()
        }

        fn boundary(&mut self, text: &str) -> usize {
            let mut at = self.below(text.len() + 1);
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            at
        }

        fn mode(&mut self, text: &str, modal: bool) -> CursorMode {
            let (start, end) = (self.boundary(text), self.boundary(text));
            match self.below(if modal { 4 } else { 2 }) {
                0 => insert(end, end),
                1 => insert(start, end),
                2 => normal(end),
                _ => CursorMode::Visual {
                    start,
                    end,
                    mode: self.pick(&[VisualMode::Normal, VisualMode::Linewise]),
                    affinity: BACKWARD,
                },
            }
        }
    }

    #[test]
    fn random_edits_move_what_each_editor_keeps_by_their_deltas_once() {
        let _root = TestRoot::new();
        let commands = edit_commands();
        let motions = [
            MoveCommand::WordForward,
            MoveCommand::WordBackward,
            MoveCommand::Down,
            MoveCommand::Up,
            MoveCommand::LineEnd,
            MoveCommand::Right,
            MoveCommand::DocumentEnd,
        ];
        let operators = [
            MotionModeCommand::MotionModeDelete,
            MotionModeCommand::MotionModeIndent,
            MotionModeCommand::MotionModeOutdent,
            MotionModeCommand::MotionModeYank,
        ];
        for seed in 1..=400 {
            let mut random = Random(seed * 0x9E37_79B9_7F4A_7C15);
            let modal = random.below(2) == 1;
            let (doc, first, second) = two(&random.text(20), modal);
            let deltas = reported(&doc);
            let editors = [first, second];
            let mut log = Vec::new();
            for _ in 0..25 {
                let text = doc.text().to_string();
                if random.below(3) == 0 {
                    let mode = random.mode(&text, modal);
                    editors[random.below(2)].cursor.update(|c| c.set_mode(mode));
                }
                if random.below(4) == 0 {
                    preedit(&doc, random.boundary(&text));
                }
                let before = editors.each_ref().map(|ed| ed.cursor.get_untracked());
                let composed = preedit_offset(&doc);
                let by = random.below(2);
                let ed = &editors[by];
                let edits = match random.below(5) {
                    0 => {
                        let (a, b) = (random.boundary(&text), random.boundary(&text));
                        let with = random.text(4);
                        log.push(format!("app {a}..{b} {with:?}"));
                        replace(&doc, a.min(b), a.max(b), &with);
                        None
                    }
                    1 => {
                        let typed = random.pick(&["x", "あ", "(", "ab"]);
                        log.push(format!("{by} types {typed:?}"));
                        ed.receive_char(typed);
                        Some(by)
                    }
                    2 if matches!(before[by].mode, CursorMode::Normal { .. }) => {
                        let operator = random.pick(&operators);
                        run(ed, Command::MotionMode(operator.clone()));
                        let then = match random.below(3) {
                            0 => Command::MotionMode(operator.clone()),
                            _ => Command::Move(random.pick(&motions)),
                        };
                        log.push(format!("{by} {operator:?} {then:?}"));
                        run(ed, then);
                        Some(by)
                    }
                    _ => {
                        let cmd = random.pick(&commands);
                        log.push(format!("{by} {cmd:?}"));
                        run(ed, Command::Edit(cmd));
                        Some(by)
                    }
                };

                let deltas = std::mem::take(&mut *deltas.borrow_mut());
                let what = format!(
                    "seed {seed}, modal {modal}, from {text:?} with {before:?}, last of {log:?}"
                );
                let now = doc.text().to_string();
                let applied = deltas
                    .iter()
                    .fold(Rope::from(&text), |text, delta| delta.apply(&text));
                assert_eq!(applied.to_string(), now, "the deltas make the text: {what}");
                for (i, ed) in editors.iter().enumerate() {
                    assert_inside(ed, &now, &what);
                    let history = deltas
                        .iter()
                        .fold(before[i].history_selections.clone(), |all, delta| {
                            all.iter().map(|s| moved_selection(delta, s)).collect()
                        });
                    let cursor = ed.cursor.get_untracked();
                    assert_eq!(cursor.history_selections, history, "editor {i}: {what}");
                    if edits != Some(i) {
                        let mode = deltas
                            .iter()
                            .fold(before[i].mode.clone(), |mode, d| moved_mode(d, &mode));
                        assert_eq!(cursor.mode, mode, "editor {i}: {what}");
                    }
                }
                let composed =
                    composed.map(|at| deltas.iter().fold(at, |at, delta| moved(delta, at, true)));
                assert_eq!(preedit_offset(&doc), composed, "composed text: {what}");
            }
        }
    }
}
