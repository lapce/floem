use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::{Rc, Weak},
};

use floem_editor_core::{
    buffer::{Buffer, InvalLines, rope_text::RopeText},
    command::EditCommand,
    cursor::{Cursor, CursorMode},
    editor::{Action, EditConf, EditType},
    mode::{Mode, MotionMode},
    register::Register,
    selection::{SelRegion, Selection},
    word::WordCursor,
};
use floem_reactive::{
    Effect, Runtime, RwSignal, Scope, SignalGet, SignalTrack, SignalUpdate, SignalWith,
};
use lapce_xi_rope::{Rope, RopeDelta, Transformer};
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

type PreCommandFn = Rc<dyn Fn(PreCommand) -> CommandExecuted>;
type PreCommands = RefCell<HashMap<EditorId, SmallVec<[PreCommandFn; 1]>>>;
#[derive(Debug, Clone)]
pub struct PreCommand<'a> {
    pub editor: &'a Editor,
    pub cmd: &'a Command,
    pub count: Option<usize>,
    pub mods: Modifiers,
}

type Deltas = [(Rope, RopeDelta, InvalLines)];

type OnUpdateFn = Box<dyn Fn(OnUpdate)>;
#[derive(Debug, Clone)]
pub struct OnUpdate<'a> {
    /// Optional because the document can be edited from outside any editor views
    pub editor: Option<&'a Editor>,
    deltas: &'a Deltas,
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

    /// The placeholder of each editor that has one. It goes with its editor.
    pub placeholders: RwSignal<HashMap<EditorId, String>>,

    // (cmd: &Command, count: Option<usize>, modifiers: ModifierState)
    /// Ran before a command is executed. If it says that it executed the command, then handlers
    /// after it will not be called. They go with their editor.
    pre_command: Rc<PreCommands>,

    on_updates: Rc<RefCell<SmallVec<[OnUpdateFn; 1]>>>,

    followers: Rc<Followers>,
}

/// The editors whose cursors a [`TextDocument`] moves with its text.
type Followers = RefCell<Vec<Rc<Follower>>>;

/// What a [`TextDocument`] keeps by the id of an editor.
struct KeptById {
    followers: Weak<Followers>,
    placeholders: RwSignal<HashMap<EditorId, String>>,
    pre_command: Weak<PreCommands>,
}

impl KeptById {
    /// Drops what the document keeps for `id`, unless another editor on it has the same id.
    fn forget(&self, id: EditorId) {
        let Some(followers) = self.followers.upgrade() else {
            return;
        };
        if followers.borrow().iter().any(|f| f.id == id) {
            return;
        }
        // Dropped once the map is free again: the closures can hold anything.
        let _pre_commands = self
            .pre_command
            .upgrade()
            .and_then(|pre_command| pre_command.borrow_mut().remove(&id));
        // Nothing reads the placeholders any more when the thread ends.
        if !Runtime::is_alive() {
            return;
        }
        // The other editors lay out again when the placeholders change, so only when they do.
        let has_placeholder = self
            .placeholders
            .try_with_untracked(|p| p.is_some_and(|p| p.contains_key(&id)));
        if has_placeholder {
            self.placeholders.try_update(|p| p.remove(&id));
        }
    }
}

/// An editor's side of following the [`TextDocument`] it is on.
pub(crate) struct Follower {
    id: EditorId,
    cursor: Cell<RwSignal<Cursor>>,
    doc: RwSignal<Rc<dyn Document>>,
    following: RefCell<Weak<Followers>>,
    /// Every document the editor has been on. Each can keep a placeholder and pre-commands for it.
    been_on: RefCell<Vec<KeptById>>,
    /// How many times an edit made elsewhere has moved the cursor, and where the last put it.
    moves: Cell<u64>,
    moved_to: RefCell<Option<Cursor>>,
}

impl Follower {
    #[cfg_attr(debug_assertions, track_caller)]
    pub(crate) fn new(
        cx: Scope,
        id: EditorId,
        cursor: RwSignal<Cursor>,
        doc: RwSignal<Rc<dyn Document>>,
    ) -> Rc<Self> {
        let follower = Rc::new(Follower {
            id,
            cursor: Cell::new(cursor),
            doc,
            following: RefCell::default(),
            been_on: RefCell::default(),
            moves: Cell::new(0),
            moved_to: RefCell::new(None),
        });
        cx.create_rw_signal(FollowsUntilDropped(follower.clone()));
        follower
    }

    /// Follows `doc` with `cursor`, and no other document.
    pub(crate) fn follow(self: &Rc<Self>, cursor: RwSignal<Cursor>, doc: Option<&TextDocument>) {
        self.unfollow();
        self.cursor.set(cursor);
        if let Some(doc) = doc {
            doc.followers.borrow_mut().push(self.clone());
            let followers = Rc::downgrade(&doc.followers);
            let mut been_on = self.been_on.borrow_mut();
            been_on.retain(|kept| kept.followers.strong_count() > 0);
            if !been_on.iter().any(|kept| kept.followers.ptr_eq(&followers)) {
                been_on.push(KeptById {
                    followers: followers.clone(),
                    placeholders: doc.placeholders,
                    pre_command: Rc::downgrade(&doc.pre_command),
                });
            }
            *self.following.borrow_mut() = followers;
        }
    }

    fn unfollow(&self) {
        if let Some(followers) = self.following.take().upgrade() {
            followers.borrow_mut().retain(|f| !std::ptr::eq(&**f, self));
        }
    }

    /// Whether the editor still shows the document of `followers`: an app can set its document
    /// signal itself.
    fn is_on(&self, followers: &Rc<Followers>) -> bool {
        self.doc.try_get_untracked().is_some_and(|doc| {
            doc.text_document()
                .is_some_and(|doc| Rc::ptr_eq(&doc.followers, followers))
        })
    }

    /// Whether `cursor` is where an edit made elsewhere put it since `seen` was last given here.
    pub(crate) fn moved_since(&self, seen: &Cell<Option<u64>>, cursor: &Cursor) -> bool {
        let moves = self.moves.get();
        seen.replace(Some(moves)).is_some_and(|seen| seen != moves)
            && self.moved_to.borrow().as_ref() == Some(cursor)
    }
}

/// Kept in the editor's scope, whose end drops it.
struct FollowsUntilDropped(Rc<Follower>);

impl Drop for FollowsUntilDropped {
    fn drop(&mut self) {
        self.0.unfollow();
        for kept in self.0.been_on.take() {
            kept.forget(self.0.id);
        }
    }
}

/// `mode` with every offset past the end of `text`, or inside a character, at the nearest one
/// before it that is not.
pub(crate) fn cursor_inside(mode: &CursorMode, text: &Rope) -> CursorMode {
    let inside = |offset: usize| {
        let offset = offset.min(text.len());
        text.at_or_prev_codepoint_boundary(offset).unwrap_or(0)
    };
    match mode {
        &CursorMode::Normal { offset, affinity } => CursorMode::Normal {
            offset: inside(offset),
            affinity,
        },
        &CursorMode::Visual {
            start,
            end,
            mode,
            affinity,
        } => CursorMode::Visual {
            start: inside(start),
            end: inside(end),
            mode,
            affinity,
        },
        CursorMode::Insert(selection) => {
            if selection
                .regions()
                .iter()
                .all(|r| inside(r.start) == r.start && inside(r.end) == r.end)
            {
                return mode.clone();
            }
            let mut moved = Selection::new();
            for r in selection.regions() {
                moved.add_region(SelRegion::new(
                    inside(r.start),
                    inside(r.end),
                    r.affinity,
                    None,
                ));
            }
            CursorMode::Insert(moved)
        }
    }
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
            followers: Rc::default(),
        }
    }

    fn update_cache_rev(&self) {
        self.cache_rev.try_update(|cache_rev| {
            *cache_rev += 1;
        });
    }

    /// Puts what an edit of `ed`'s left in `cursor` in order, given the cursor `before` it.
    /// `placed` is whether the edit gave the cursor a place.
    fn settle_cursor(
        &self,
        cursor: &mut Cursor,
        mut before: Cursor,
        placed: bool,
        deltas: &Deltas,
    ) {
        for (_, delta, _) in deltas {
            before.apply_delta(delta);
        }
        if !placed {
            cursor.mode = before.mode;
            cursor.horiz = None;
        }
        cursor.mode = cursor_inside(&cursor.mode, &self.text());
        cursor.history_selections = before.history_selections;
    }

    /// Tells everything that depends on the text about `deltas`: the composed text, the editors
    /// on this document, and then the app's handlers. `by` is the editor that made the edit and
    /// the cursor the edit gave it, which is left as the handlers' own edits moved it.
    fn edited(&self, mut by: Option<(&Editor, &mut Cursor)>, deltas: &Deltas) {
        Effect::batch(|| {
            self.update_cache_rev();
            if let Some(mut preedit) = self.preedit.preedit.get_untracked() {
                for (_, delta, _) in deltas {
                    preedit.offset = Transformer::new(delta).transform(preedit.offset, true);
                }
                self.preedit.preedit.set(Some(preedit));
            }
            if let Some((ed, cursor)) = &by {
                ed.cursor.set((*cursor).clone());
            }
            self.move_followers(by.as_ref().map(|(ed, _)| *ed), deltas);
        });
        self.on_update(by.as_ref().map(|(ed, _)| *ed), deltas);
        if let Some((ed, cursor)) = &mut by {
            **cursor = ed.cursor.get_untracked();
            // Its own edit moved it last, even if a handler's edit did too.
            ed.follower.moved_to.take();
        }
    }

    /// Moves the cursor of every editor on this document but `by`.
    fn move_followers(&self, by: Option<&Editor>, deltas: &Deltas) {
        // Two editors can share a cursor signal, which moves once.
        let mut moved: SmallVec<[_; 4]> = SmallVec::new();
        moved.extend(by.map(|ed| SignalGet::id(&ed.cursor)));
        let followers = self.followers.borrow().clone();
        for follower in followers {
            if by.is_some_and(|ed| Rc::ptr_eq(&ed.follower, &follower))
                || !follower.is_on(&self.followers)
            {
                continue;
            }
            let signal = follower.cursor.get();
            let Some(mut cursor) = signal.try_get_untracked() else {
                continue;
            };
            let id = SignalGet::id(&signal);
            let shared = moved.contains(&id);
            if !shared {
                moved.push(id);
                for (_, delta, _) in deltas {
                    cursor.apply_delta(delta);
                }
            }
            follower.moves.set(follower.moves.get() + 1);
            *follower.moved_to.borrow_mut() = Some(cursor.clone());
            if !shared {
                signal.set(cursor);
            }
        }
    }

    fn on_update(&self, ed: Option<&Editor>, deltas: &Deltas) {
        let on_updates = self.on_updates.borrow();
        let data = OnUpdate { editor: ed, deltas };
        for on_update in on_updates.iter() {
            on_update(data.clone());
        }
    }

    /// Runs `pre_command` before each command of the editor `id`, in place of the one it had. It
    /// is dropped with the editor.
    pub fn add_pre_command(
        &self,
        id: EditorId,
        pre_command: impl Fn(PreCommand) -> CommandExecuted + 'static,
    ) {
        let pre_command: PreCommandFn = Rc::new(pre_command);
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

    /// Shows `placeholder` in the editor `editor_id` while the document is empty. It is dropped
    /// with the editor.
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
        // Cloned, since a pre-command can close its editor, which takes them out.
        let pre_commands = self.pre_command.borrow().get(&ed.id()).cloned();
        let data = PreCommand {
            editor: ed,
            cmd,
            count,
            mods: modifiers,
        };

        for pre_command in pre_commands.into_iter().flatten() {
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
            let before = ed.cursor.get_untracked();
            let mut cursor = before.clone();
            let before_mode = before.mode.clone();
            let deltas = self
                .buffer
                .try_update(|buffer| {
                    Action::insert(
                        &mut cursor,
                        buffer,
                        c,
                        &|_, c, offset| WordCursor::new(&self.text(), offset).previous_unmatched(c),
                        // TODO: ?
                        false,
                        false,
                    )
                })
                .unwrap();
            self.settle_cursor(&mut cursor, before, true, &deltas);
            self.buffer.update(|buffer| {
                buffer.set_cursor_before(before_mode);
                buffer.set_cursor_after(cursor.mode.clone());
            });
            // TODO: line specific invalidation
            self.edited(Some((ed, &mut cursor)), &deltas);
        }
    }

    fn edit(&self, iter: &mut dyn Iterator<Item = (Selection, &str)>, edit_type: EditType) {
        let deltas = self
            .buffer
            .try_update(|buffer| buffer.edit(iter, edit_type));
        let deltas = deltas.map(|x| [x]);
        let deltas = deltas.as_ref().map(|x| x as &[_]).unwrap_or(&[]);

        self.edited(None, deltas);
    }

    fn text_document(&self) -> Option<&TextDocument> {
        Some(self)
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
        ed: &Editor,
        cursor: &mut Cursor,
        motion_mode: MotionMode,
        range: Range<usize>,
        is_vertical: bool,
        register: &mut Register,
    ) {
        if ed.read_only.get_untracked() && !matches!(motion_mode, MotionMode::Yank { .. }) {
            return;
        }

        let placed = matches!(motion_mode, MotionMode::Delete { .. });
        let before = cursor.clone();
        let deltas = self
            .buffer
            .try_update(|buffer| {
                Action::execute_motion_mode(
                    cursor,
                    buffer,
                    motion_mode,
                    range,
                    is_vertical,
                    register,
                )
            })
            .unwrap_or_default();
        if !deltas.is_empty() {
            self.settle_cursor(cursor, before, placed, &deltas);
            // Done, for a handler that runs a command of its own.
            cursor.motion_mode = None;
            self.edited(Some((ed, cursor)), &deltas);
        }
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
        let before = cursor.clone();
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
            let before_mode = before.mode.clone();
            self.settle_cursor(cursor, before, true, &deltas);
            self.buffer.update(|buffer| {
                buffer.set_cursor_before(before_mode);
                buffer.set_cursor_after(cursor.mode.clone());
            });

            self.edited(Some((ed, cursor)), &deltas);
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
        register::{RegisterData, RegisterKind},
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
            text::{Document, ExtCmdDocument, SimpleStyling},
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
    fn a_cursor_signal_put_in_place_of_an_editors_moves_with_an_edit() {
        let _root = TestRoot::new();
        let cx = Scope::new();
        let doc = TextDocument::new(cx, "hello world");
        let mut ed = editor(cx, Rc::new(doc.clone()), false);
        ed.cursor = cx.create_rw_signal(ed.cursor.get_untracked());
        ed.recreate_view_effects();
        put(&ed, insert(6, 6));
        replace(&doc, 0, 5, "");
        assert_eq!(mode(&ed), insert(1, 1));
    }

    #[test]
    fn a_handler_that_moves_the_caret_does_not_run_the_operator_again() {
        let _root = TestRoot::new();
        let (doc, ed, _) = two("one two three four", true);
        put(&ed, normal(0));
        let moves = Cell::new(0);
        doc.add_on_update(move |update| {
            if let Some(ed) = update.editor
                && moves.replace(moves.get() + 1) == 0
            {
                run(ed, Command::Move(MoveCommand::WordForward));
            }
        });
        run(
            &ed,
            Command::MotionMode(MotionModeCommand::MotionModeDelete),
        );
        run(&ed, Command::Move(MoveCommand::WordForward));
        assert_eq!(doc.text().to_string(), "two three four");
    }

    #[test]
    fn down_after_an_indent_keeps_to_the_column_the_indent_left() {
        let _root = TestRoot::new();
        let (doc, ed, _) = two("abcdefgh\nabcdefgh\n    abcdefgh", true);
        put(&ed, normal(2));
        run(&ed, Command::Move(MoveCommand::Down));
        for _ in 0..2 {
            run(
                &ed,
                Command::MotionMode(MotionModeCommand::MotionModeIndent),
            );
        }
        let column = |line: usize| offset(&ed) - doc.text().offset_of_line(line);
        assert_eq!(column(1), 6);
        run(&ed, Command::Move(MoveCommand::Down));
        assert_eq!(column(2), 6);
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
            }
            first.receive_char("x");
            second.receive_char("x");
            assert_eq!(doc.text().to_string(), "xx");
        }
    }

    #[test]
    fn select_undo_goes_back_the_last_hundred_selections_newest_first() {
        let _root = TestRoot::new();
        let (_doc, editor, _) = two(&"a".repeat(1001), false);
        put(&editor, insert(0, 0));
        for _ in 0..1000 {
            run(&editor, Command::Move(MoveCommand::Right));
        }
        let undo = || {
            run(
                &editor,
                Command::MultiSelection(MultiSelectionCommand::SelectUndo),
            );
            offset(&editor)
        };
        assert_eq!(offset(&editor), 1000);
        for back in 1..=100 {
            assert_eq!(undo(), 1000 - back);
        }
        assert_eq!(undo(), 900, "no further");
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
    fn a_document_keeps_nothing_of_an_editor_whose_scope_is_gone() {
        let _root = TestRoot::new();
        let doc = TextDocument::new(Scope::new(), "abc");
        let cx = Scope::new();
        let first = editor(cx, Rc::new(doc.clone()), false);
        let second = editor(cx, wrapped(&doc), false);
        second.recreate_view_effects();
        assert_eq!(doc.followers.borrow().len(), 2);
        let kept = Rc::downgrade(&second.follower);
        cx.dispose();
        drop((first, second));
        assert_eq!(doc.followers.borrow().len(), 0);
        assert!(kept.upgrade().is_none());
        replace(&doc, 0, 1, "");
    }

    /// Gives `ed` a placeholder and a pre-command on `doc`. The pre-command holds the result.
    fn give_both(doc: &TextDocument, ed: &Editor) -> Rc<()> {
        let held = Rc::new(());
        let hold = held.clone();
        doc.add_placeholder(ed.id(), "type here".into());
        doc.add_pre_command(ed.id(), move |_| {
            let _hold = &hold;
            CommandExecuted::No
        });
        held
    }

    fn kept(doc: &TextDocument) -> (usize, usize) {
        let placeholders = doc.placeholders.with_untracked(|p| p.len());
        (placeholders, doc.pre_command.borrow().len())
    }

    #[test]
    fn a_placeholder_and_pre_commands_go_with_their_editor() {
        let _root = TestRoot::new();
        let doc = TextDocument::new(Scope::new(), "");
        let stays = editor(Scope::new(), Rc::new(doc.clone()), false);
        let _held = give_both(&doc, &stays);
        for wrap in [false, true] {
            let cx = Scope::new();
            let on = if wrap {
                wrapped(&doc)
            } else {
                Rc::new(doc.clone())
            };
            let goes = editor(cx, on, false);
            let held = give_both(&doc, &goes);
            assert_eq!(kept(&doc), (2, 2));
            cx.dispose();
            assert_eq!(kept(&doc), (1, 1));
            assert_eq!(Rc::strong_count(&held), 1, "the closure is dropped");
        }
        assert!(doc.placeholder(stays.id()).is_some());
        assert!(doc.pre_command.borrow().contains_key(&stays.id()));
    }

    #[test]
    fn every_document_an_editor_was_on_forgets_it() {
        let _root = TestRoot::new();
        let first = TextDocument::new(Scope::new(), "");
        let second = TextDocument::new(Scope::new(), "");
        let cx = Scope::new();
        let ed = editor(cx, Rc::new(first.clone()), false);
        give_both(&first, &ed);
        ed.update_doc(Rc::new(second.clone()), None);
        give_both(&second, &ed);
        assert_eq!(kept(&first), (1, 1), "the editor can come back to it");
        cx.dispose();
        assert_eq!((kept(&first), kept(&second)), ((0, 0), (0, 0)));
    }

    #[test]
    fn an_editor_leaves_what_another_with_its_id_has() {
        let _root = TestRoot::new();
        let doc = TextDocument::new(Scope::new(), "");
        let (cx, other_cx) = (Scope::new(), Scope::new());
        let ed = editor(cx, Rc::new(doc.clone()), false);
        let _other = Editor::new_id(
            other_cx,
            ed.id(),
            Rc::new(doc.clone()),
            Rc::new(SimpleStyling::new()),
            false,
        );
        give_both(&doc, &ed);
        cx.dispose();
        assert_eq!(kept(&doc), (1, 1));
        other_cx.dispose();
        assert_eq!(kept(&doc), (0, 0));
    }

    #[test]
    fn a_pre_command_can_close_its_editor() {
        let _root = TestRoot::new();
        let doc = TextDocument::new(Scope::new(), "");
        let cx = Scope::new();
        let ed = editor(cx, Rc::new(doc.clone()), false);
        doc.add_pre_command(ed.id(), move |_| {
            cx.dispose();
            CommandExecuted::Yes
        });
        let on = ed.doc();
        let executed = on.run_command(
            &ed,
            &Command::Move(MoveCommand::Right),
            None,
            Modifiers::empty(),
        );
        assert_eq!(executed, CommandExecuted::Yes);
        assert_eq!(kept(&doc), (0, 0));
    }

    #[test]
    fn an_editor_can_outlive_the_scope_of_its_document() {
        let _root = TestRoot::new();
        let (doc_cx, cx) = (Scope::new(), Scope::new());
        let doc = TextDocument::new(doc_cx, "");
        let ed = editor(cx, Rc::new(doc.clone()), false);
        give_both(&doc, &ed);
        doc_cx.dispose();
        cx.dispose();
        assert_eq!(doc.pre_command.borrow().len(), 0);
    }

    #[test]
    fn two_editors_with_one_cursor_signal_move_it_once() {
        let _root = TestRoot::new();
        let (doc, first, mut second) = two("abc", false);
        second.cursor = first.cursor;
        second.recreate_view_effects();
        put(&first, insert(1, 1));
        replace(&doc, 0, 0, "xy");
        assert_eq!(offset(&first), 3);
        second.receive_char("z");
        assert_eq!(
            (offset(&first), doc.text().to_string()),
            (4, "xyazbc".to_string())
        );
    }

    #[test]
    fn an_editor_whose_document_signal_was_set_no_longer_follows_the_old_one() {
        let _root = TestRoot::new();
        let (doc, first, _) = two("abc", false);
        put(&first, insert(3, 3));
        let other: Rc<dyn Document> = Rc::new(TextDocument::new(Scope::new(), "abc"));
        first.doc_signal().set(other);
        replace(&doc, 0, 3, "");
        assert_eq!(offset(&first), 3);
    }

    #[test]
    fn joining_lines_leaves_the_cursor_and_pasting_before_puts_it_on_the_pasted_line() {
        let _root = TestRoot::new();
        let linewise = |content: &str| RegisterData {
            content: content.to_string(),
            mode: VisualMode::Linewise,
        };
        for (cmd, text, at, pasted, after, expected) in [
            (EditCommand::JoinLines, "ab\ncd", 2, "", "ab cd", 2),
            (EditCommand::PasteBefore, "abcd", 2, "x\n", "x\nabcd", 0),
            (EditCommand::PasteBefore, "aあb", 1, "あ\n", "あ\naあb", 0),
        ] {
            let (doc, first, second) = two(text, true);
            for ed in [&first, &second] {
                put(ed, normal(at));
            }
            first
                .register
                .update(|r| r.add(RegisterKind::Yank, linewise(pasted)));
            run(&first, Command::Edit(cmd.clone()));
            assert_eq!(doc.text().to_string(), after, "{cmd:?}");
            assert_eq!(offset(&first), expected, "{cmd:?} in {text:?}");
            assert_inside(&second, after, "the other editor");
        }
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
            DeleteLineAndInsert,
            DeleteForwardAndInsert,
            DeleteWordAndInsert,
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

    /// What a seed did so far, printed when a panic of floem's own ends the test.
    struct Log(u64, Vec<String>);

    impl Drop for Log {
        fn drop(&mut self) {
            if std::thread::panicking() {
                eprintln!("seed {}: {:?}", self.0, self.1);
            }
        }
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
            let mut random = Random(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
            let modal = random.below(2) == 1;
            let (doc, first, second) = two(&random.text(20), modal);
            let deltas = reported(&doc);
            let editors = [first, second];
            let mut log = Log(seed, Vec::new());
            for _ in 0..25 {
                let text = doc.text().to_string();
                if random.below(3) == 0 {
                    let mode = random.mode(&text, modal);
                    editors[random.below(2)].cursor.update(|c| c.set_mode(mode));
                }
                if random.below(4) == 0 {
                    let at = random.boundary(&text);
                    editors[random.below(2)].set_preedit("ime".to_string(), None, at);
                }
                let before = editors.each_ref().map(|ed| ed.cursor.get_untracked());
                let composed = preedit_offset(&doc);
                let by = random.below(2);
                let ed = &editors[by];
                let edits = match random.below(5) {
                    0 => {
                        let (a, b) = (random.boundary(&text), random.boundary(&text));
                        let with = random.text(4);
                        log.1.push(format!("app {a}..{b} {with:?}"));
                        replace(&doc, a.min(b), a.max(b), &with);
                        None
                    }
                    1 => {
                        let typed = random.pick(&["x", "あ", "(", "ab"]);
                        log.1.push(format!("{by} types {typed:?}"));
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
                        log.1.push(format!("{by} {operator:?} {then:?}"));
                        run(ed, then);
                        Some(by)
                    }
                    _ => {
                        let cmd = random.pick(&commands);
                        log.1.push(format!("{by} {cmd:?}"));
                        run(ed, Command::Edit(cmd));
                        Some(by)
                    }
                };

                let deltas = std::mem::take(&mut *deltas.borrow_mut());
                let what = format!(
                    "seed {seed}, modal {modal}, from {text:?} with {before:?}, last of {:?}",
                    log.1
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

    fn draw(ed: &Editor) {
        ed.screen_lines.with_untracked(|_| ());
    }

    #[test]
    fn a_move_straight_after_an_edit_reads_the_text_as_it_is() {
        let _root = TestRoot::new();
        for (modal, expected) in [(true, 3), (false, 6)] {
            let (doc, ed, _) = two("\né あ", modal);
            put(&ed, if modal { normal(0) } else { insert(0, 0) });
            draw(&ed);
            replace(&doc, 0, 4, "あ");
            put(&ed, if modal { normal(0) } else { insert(0, 0) });
            run(&ed, Command::Move(MoveCommand::LineEnd));
            assert_eq!(offset(&ed), expected);
        }
    }

    #[test]
    fn a_double_or_triple_click_in_normal_mode_ends_on_a_whole_character() {
        use ui_events::pointer::PointerState;
        let _root = TestRoot::new();
        let visual = |start, end| CursorMode::Visual {
            start,
            end,
            mode: VisualMode::Normal,
            affinity: BACKWARD,
        };
        for (text, count, expected) in [
            ("abあ b", 2, visual(0, 2)),
            ("abあ", 3, visual(0, 2)),
            ("abe\u{301}\nb", 3, visual(0, 5)),
            ("", 2, visual(0, 0)),
            ("", 3, visual(0, 0)),
        ] {
            let (_doc, ed, _) = two(text, true);
            put(&ed, normal(0));
            draw(&ed);
            ed.left_click(&PointerState {
                position: dpi::PhysicalPosition::new(2.0, 5.0),
                scale_factor: 1.0,
                count,
                ..Default::default()
            });
            assert_eq!(mode(&ed), expected, "{text:?}, {count} clicks");
        }
    }

    #[test]
    fn a_move_to_an_offset_goes_to_the_character_there_or_the_end() {
        use crate::views::editor::{core::movement::Movement, movement::move_offset};
        let _root = TestRoot::new();
        let (_doc, ed, _) = two("aあe\u{301}b", false);
        for (to, expected) in [
            (0, 0),
            (1, 1),
            (2, 1),
            (4, 4),
            (5, 4),
            (7, 7),
            (8, 8),
            (20, 8),
        ] {
            let mut affinity = BACKWARD;
            let movement = Movement::Offset(to);
            let mode = floem_editor_core::mode::Mode::Insert;
            let (at, _) = move_offset(&ed, 0, None, &mut affinity, 1, &movement, mode);
            assert_eq!(at, expected, "to {to}");
        }
    }

    #[test]
    fn an_operator_that_edits_does_nothing_in_a_read_only_editor() {
        let _root = TestRoot::new();
        for operator in [
            MotionModeCommand::MotionModeDelete,
            MotionModeCommand::MotionModeIndent,
            MotionModeCommand::MotionModeOutdent,
        ] {
            let (doc, ed, _) = two("    ab cd", true);
            ed.read_only.set(true);
            put(&ed, normal(4));
            let register = ed.register.get_untracked();
            for then in [
                Command::MotionMode(operator.clone()),
                Command::Move(MoveCommand::WordForward),
            ] {
                run(&ed, Command::MotionMode(operator.clone()));
                run(&ed, then);
                assert_eq!(doc.text().to_string(), "    ab cd", "{operator:?}");
                assert_eq!(mode(&ed), normal(4), "{operator:?}");
                let now = ed.register.get_untracked();
                assert_eq!(
                    now.unnamed.content, register.unnamed.content,
                    "{operator:?}"
                );
            }
            run(&ed, Command::MotionMode(MotionModeCommand::MotionModeYank));
            run(&ed, Command::Move(MoveCommand::WordForward));
            assert_eq!(ed.register.get_untracked().unnamed.content, "ab ");
        }
    }

    #[test]
    fn random_commands_keep_the_cursor_on_the_text_and_need_no_draw() {
        use crate::views::editor::{WrapProp, text::WrapMethod};
        use floem_editor_core::command::MultiSelectionCommand::*;

        let _root = TestRoot::new();
        let edits = edit_commands();
        let moves: Vec<MoveCommand> = {
            use MoveCommand::*;
            vec![
                Down,
                Down,
                Down,
                Up,
                Up,
                Up,
                Left,
                Right,
                WordBackward,
                WordForward,
                WordEndForward,
                DocumentStart,
                DocumentEnd,
                LineEnd,
                LineEnd,
                LineStart,
                LineStartNonBlank,
                GotoLineDefaultLast,
                GotoLineDefaultFirst,
                MatchPairs,
                NextUnmatchedRightBracket,
                PreviousUnmatchedLeftBracket,
                NextUnmatchedRightCurlyBracket,
                PreviousUnmatchedLeftCurlyBracket,
                ParagraphForward,
                ParagraphBackward,
            ]
        };
        let selections = [
            SelectUndo,
            InsertCursorAbove,
            InsertCursorBelow,
            InsertCursorEndOfLine,
            SelectCurrentLine,
            SelectAll,
        ];
        let operators = [
            MotionModeCommand::MotionModeDelete,
            MotionModeCommand::MotionModeIndent,
            MotionModeCommand::MotionModeOutdent,
            MotionModeCommand::MotionModeYank,
        ];
        let seeds = std::env::var("SEEDS").map_or(400, |seeds| seeds.parse().unwrap());
        for seed in 1..=seeds {
            let mut random = Random(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
            let modal = random.below(2) == 1;
            let wrap = random.below(2) == 1;
            let ending = random.pick(&["\n", "\r\n", "\r"]);
            let parts = [
                "a",
                "b ",
                " ",
                ending,
                ending,
                "あ",
                "é",
                "😀",
                "e\u{301}",
                "\u{a0}",
                "(",
                ")",
                "\t",
                "long wrapped words ",
            ];
            let text = |random: &mut Random, len: usize| -> String {
                (0..random.below(len))
                    .map(|_| random.pick(&parts))
                    .collect()
            };
            let start = text(&mut random, 20);
            // The second is never drawn.
            let twins = [(); 2].map(|_| {
                let (doc, ed, _) = two(&start, modal);
                ed.viewport.set(Rect::new(0.0, 0.0, 90.0, 200.0));
                ed.es.update(|es| {
                    let style = Style::new().set(Modal, modal).set(
                        WrapProp,
                        if wrap {
                            WrapMethod::EditorWidth
                        } else {
                            WrapMethod::None
                        },
                    );
                    es.read_explicit(&style, &Instant::now(), &mut false);
                });
                (doc, ed)
            });
            let mut log = Log(seed, Vec::new());
            for _ in 0..30 {
                let before = twins[0].0.text().to_string();
                if random.below(3) == 0 {
                    let mode = match random.below(4) {
                        0 => {
                            let mut selection = Selection::new();
                            for _ in 0..3 {
                                let at = random.boundary(&before);
                                let end = [at, random.boundary(&before)][random.below(2)];
                                selection.add_region(SelRegion::new(at, end, BACKWARD, None));
                            }
                            CursorMode::Insert(selection)
                        }
                        1 if modal => CursorMode::Visual {
                            start: random.boundary(&before),
                            end: random.boundary(&before),
                            mode: VisualMode::Blockwise,
                            affinity: BACKWARD,
                        },
                        _ => random.mode(&before, modal),
                    };
                    log.1.push(format!("{mode:?}"));
                    for (_, ed) in &twins {
                        ed.cursor.update(|c| c.set_mode(mode.clone()));
                    }
                }
                draw(&twins[0].1);
                let what = random.below(6);
                let (a, b) = (random.boundary(&before), random.boundary(&before));
                let with = text(&mut random, 4);
                let typed = random.pick(&["x", "あ", "(", "ab"]);
                let commands = match what {
                    2 => vec![
                        Command::MotionMode(random.pick(&operators)),
                        Command::Move(random.pick(&moves)),
                    ],
                    3 => vec![Command::MultiSelection(random.pick(&selections))],
                    4 => vec![Command::Move(random.pick(&moves))],
                    _ => vec![Command::Edit(random.pick(&edits))],
                };
                log.1.push(match what {
                    0 => format!("app {a}..{b} {with:?}"),
                    1 => format!("types {typed:?}"),
                    _ => format!("{commands:?}"),
                });
                for (doc, ed) in &twins {
                    match what {
                        0 => replace(doc, a.min(b), a.max(b), &with),
                        1 => ed.receive_char(typed),
                        _ => commands.iter().for_each(|cmd| run(ed, cmd.clone())),
                    }
                }
                let what = format!(
                    "seed {seed}, wrap {wrap}, from {before:?}, last of {:?}",
                    log.1
                );
                let now = twins.each_ref().map(|(doc, _)| doc.text().to_string());
                assert_eq!(now[0], now[1], "the text: {what}");
                assert_inside(&twins[0].1, &now[0], &what);
                let modes = twins.each_ref().map(|(_, ed)| mode(ed));
                assert_eq!(modes[0], modes[1], "drawn and not drawn: {what}");
            }
        }
    }
}
