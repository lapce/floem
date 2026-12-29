//! What a text field holds and does, without a view: the text, its undo, one selection, what an
//! input method shows, and the commands of the keys.

use std::ops::Range;

use floem_editor_core::buffer::rope_text::RopeText;
use floem_editor_core::buffer::{Buffer, InvalLines};
use floem_editor_core::cursor::{CursorAffinity, CursorMode};
use floem_editor_core::editor::EditType;
use floem_editor_core::selection::{SelRegion, Selection};
use floem_rope::{DeltaBuilder, Rope, RopeDelta};
use peniko::kurbo::{Point, Rect};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use super::Affinity;
use super::lines::{Caret, LineStyle, TextLines};

/// A way to go from the caret.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Up,
    Down,
    /// Up by a height.
    PageUp(f64),
    PageDown(f64),
    RowStart,
    RowEnd,
    /// The start of the line, over all the rows it is wrapped onto.
    LineStart,
    LineEnd,
    TextStart,
    TextEnd,
}

/// The two ends of what is selected. The head is where the caret is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Selected {
    pub anchor: usize,
    pub head: usize,
}

impl Selected {
    fn caret(offset: usize) -> Self {
        Self {
            anchor: offset,
            head: offset,
        }
    }

    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_caret(self) -> bool {
        self.anchor == self.head
    }
}

/// Text that an input method shows at the caret and has not committed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Preedit {
    pub text: String,
    /// The part of it that the input method marks, or its caret.
    pub cursor: Option<(usize, usize)>,
}

/// What the buffer gives for a step that is undone or redone.
type Step = (Rope, RopeDelta, InvalLines, Option<CursorMode>);

/// A text that is edited.
///
/// Offsets are bytes of the text, without the preedit. The caret is between two letters, or behind
/// what an edit put in where that joins the letter after it.
pub(crate) struct TextField {
    buffer: Buffer,
    /// The text as it is shown, with the preedit in it.
    lines: TextLines,
    one_line: bool,
    selected: Selected,
    /// Which of its two places the caret has where a line is wrapped.
    affinity: Affinity,
    preedit: Option<Preedit>,
    /// The x that `Up` and `Down` keep to.
    column: Option<f64>,
    /// What was selected went for a preedit. What the input method commits is one step of undo
    /// with that, and what is typed in its place is not.
    made_room: bool,
}

impl TextField {
    pub fn new(text: &str, one_line: bool, style: LineStyle, width: Option<f32>) -> Self {
        let text = Rope::from(cleaned(text, one_line));
        Self {
            lines: TextLines::new(&text, style, width),
            buffer: Buffer::new(text),
            one_line,
            selected: Selected::default(),
            affinity: Affinity::Upstream,
            preedit: None,
            column: None,
            made_room: false,
        }
    }

    pub fn text(&self) -> String {
        self.buffer.text().to_string()
    }

    pub fn is_empty(&self) -> bool {
        self.buffer.is_empty()
    }

    pub fn selected(&self) -> Selected {
        self.selected
    }

    pub fn selected_text(&self) -> String {
        self.buffer.slice_to_cow(self.selected.range()).into_owned()
    }

    pub fn preedit(&self) -> Option<&Preedit> {
        self.preedit.as_ref()
    }

    pub fn lines(&self) -> &TextLines {
        &self.lines
    }

    pub fn set_style(&mut self, style: LineStyle) {
        self.lines.set_style(style);
        self.column = None;
    }

    pub fn set_width(&mut self, width: Option<f32>) {
        self.lines.set_width(width);
        self.column = None;
    }

    // -- The value --

    /// Takes over a value from the app. Returns whether it differs from the text.
    ///
    /// The caret stays with what is alike at the start and at the end. A value that `answers`
    /// what was just told joins that step of undo, and any other empties the history.
    pub fn set_value(&mut self, value: &str, answers: bool) -> bool {
        let value = cleaned(value, self.one_line);
        let text = self.text();
        if value == text {
            return false;
        }
        let (old, new) = replaced(&text, &value);
        self.replace_shown_preedit("");
        self.edit_lines(old.clone(), &value[new.clone()]);
        if answers {
            let before = self.cursor();
            self.buffer.amend([(
                Selection::region(old.start, old.end, CursorAffinity::Backward),
                &value[new.clone()],
            )]);
            self.buffer.set_cursor_before(before);
        } else {
            self.buffer = Buffer::new(value.as_str());
        }
        let moved = |offset: usize| {
            let at = if offset <= old.start {
                offset
            } else if offset >= old.end {
                offset - old.end + new.end
            } else {
                (new.start + offset - old.start).min(new.end)
            };
            letter_start(&value, at)
        };
        self.selected = Selected {
            anchor: moved(self.selected.anchor),
            head: moved(self.selected.head),
        };
        if answers {
            self.buffer.set_cursor_after(self.cursor());
        }
        self.column = None;
        if let Some(text) = self.preedit.as_ref().map(|preedit| preedit.text.clone()) {
            self.replace_shown_preedit_from("", &text);
        }
        true
    }

    // -- Editing: each returns whether the text changed --

    /// Puts in what is typed.
    pub fn type_text(&mut self, text: &str) -> bool {
        let committed = self.commit_preedit();
        if std::mem::take(&mut self.made_room) {
            self.end_undo_step();
        }
        self.put_in(text, EditType::InsertChars) || committed
    }

    pub fn paste(&mut self, text: &str) -> bool {
        self.put_in(text, EditType::Paste)
    }

    pub fn insert_break(&mut self) -> bool {
        self.replace_selected("\n", EditType::InsertNewline)
    }

    /// Replaces the whole text by an edit of the person's.
    pub fn replace_all(&mut self, text: &str) -> bool {
        self.select_all();
        self.replace_selected(text, EditType::Other)
    }

    pub fn delete_selected(&mut self, edit_type: EditType) -> bool {
        self.edit(self.selected.range(), "", edit_type)
    }

    /// Deletes what is selected, or else from the caret to where `motion` leads.
    pub fn delete(&mut self, motion: Motion) -> bool {
        self.commit_preedit();
        if !self.selected.is_caret() {
            return self.delete_selected(EditType::DeleteSelection);
        }
        let caret = self.selected.head;
        let (to, _) = self.after(motion);
        let edit_type = match motion {
            Motion::Left | Motion::Right => EditType::Delete,
            Motion::WordLeft | Motion::WordRight => EditType::DeleteWord,
            _ => EditType::DeleteToBeginningOfLine,
        };
        self.edit(caret.min(to)..caret.max(to), "", edit_type)
    }

    pub fn undo(&mut self) -> bool {
        self.go_in_history(Buffer::do_undo)
    }

    pub fn redo(&mut self) -> bool {
        self.go_in_history(Buffer::do_redo)
    }

    /// Goes past the steps that leave the text as it is: an app took back what they did.
    fn go_in_history(&mut self, step: fn(&mut Buffer) -> Option<Step>) -> bool {
        self.commit_preedit();
        let text = self.text();
        let selected = self.selected;
        while let Some((_, delta, _, cursor)) = step(&mut self.buffer) {
            self.take_step(&delta, cursor);
            if self.text() != text {
                return true;
            }
        }
        self.selected = selected;
        false
    }

    fn take_step(&mut self, delta: &RopeDelta, cursor: Option<CursorMode>) {
        self.lines.edit(delta, self.buffer.text());
        self.selected = match cursor {
            Some(CursorMode::Insert(selection)) => {
                let region = selection.regions()[0];
                Selected {
                    anchor: region.start.min(self.buffer.len()),
                    head: region.end.min(self.buffer.len()),
                }
            }
            _ => Selected::caret(self.selected.head.min(self.buffer.len())),
        };
        self.place_caret();
    }

    /// Ends the step of undo that typing goes on with.
    pub fn end_undo_step(&mut self) {
        self.buffer.reset_edit_type();
    }

    // -- An input method --

    /// Shows an input method's text at the caret, in place of what is selected. Returns whether
    /// the text without it changed.
    pub fn set_preedit(&mut self, preedit: Option<Preedit>) -> bool {
        let preedit = preedit.filter(|preedit| !preedit.text.is_empty());
        let changed = preedit.is_some() && !self.selected.is_caret();
        if changed {
            self.end_undo_step();
            self.delete_selected(EditType::InsertChars);
            self.made_room = true;
        }
        self.replace_shown_preedit(preedit.as_ref().map_or("", |preedit| &preedit.text));
        self.preedit = preedit;
        changed
    }

    /// Makes the text that an input method shows part of the text.
    pub fn commit_preedit(&mut self) -> bool {
        match self.take_preedit() {
            Some(preedit) => {
                self.made_room = false;
                self.edit(self.selected.range(), &preedit.text, EditType::InsertChars)
            }
            None => false,
        }
    }

    /// Puts in what an input method commits, in place of what it showed.
    pub fn commit(&mut self, text: &str) -> bool {
        self.take_preedit();
        self.made_room = false;
        self.put_in(text, EditType::InsertChars)
    }

    /// Deletes what is selected, and around the caret what an input method asks for, in bytes. A
    /// letter that a count ends inside of goes too.
    pub fn delete_around(&mut self, before: usize, after: usize) -> bool {
        self.take_preedit();
        let deleted = !self.selected.is_caret() && self.delete_selected(EditType::Delete);
        let caret = self.selected.head;
        let text = self.buffer.text();
        let start = caret.saturating_sub(before);
        let start = text.at_or_prev_codepoint_boundary(start).unwrap_or(0);
        let end = (caret + after).min(text.len());
        let end = text.at_or_next_codepoint_boundary(end).unwrap_or(end);
        self.edit(start..end, "", EditType::Delete) || deleted
    }

    fn take_preedit(&mut self) -> Option<Preedit> {
        let preedit = self.preedit.take()?;
        self.replace_shown_preedit_from(&preedit.text, "");
        Some(preedit)
    }

    /// Changes the lines alone.
    fn replace_shown_preedit(&mut self, new: &str) {
        let old = self
            .preedit
            .as_ref()
            .map(|preedit| preedit.text.clone())
            .unwrap_or_default();
        self.replace_shown_preedit_from(&old, new);
    }

    fn replace_shown_preedit_from(&mut self, old: &str, new: &str) {
        if old == new {
            return;
        }
        let at = self.selected.head;
        let mut shown = self.buffer.text().clone();
        shown.edit(at..at, Rope::from(old));
        let mut delta = DeltaBuilder::new(shown.len());
        delta.replace(at..at + old.len(), Rope::from(new));
        let delta = delta.build();
        self.lines.edit(&delta, &delta.apply(&shown));
    }

    // -- The caret and the selection --

    pub fn go(&mut self, motion: Motion, select: bool) {
        self.commit_preedit();
        let selected = self.selected;
        // An arrow leaves a selection at its end.
        let collapse = !select && !selected.is_caret();
        let (head, affinity) = match motion {
            Motion::Left if collapse => (selected.range().start, self.resting()),
            Motion::Right if collapse => (selected.range().end, self.resting()),
            _ => self.after(motion),
        };
        let column = matches!(
            motion,
            Motion::Up | Motion::Down | Motion::PageUp(_) | Motion::PageDown(_)
        )
        .then(|| self.column.unwrap_or_else(|| self.own_caret().x));
        self.place(head, affinity, select);
        self.column = column;
    }

    /// Where `range` of the text is once the preedit is committed. One that begins or ends at the
    /// preedit does not take it in, and an empty one there is behind it.
    pub fn with_preedit(&self, range: Range<usize>) -> Range<usize> {
        let caret = self.selected.head;
        let len = self.preedit.as_ref().map_or(0, |it| it.text.len());
        let end = range.end.min(self.buffer.len());
        let start = range.start.min(end);
        let behind = |at, is_behind| if is_behind { at + len } else { at };
        let end_is_behind = end > caret || start == caret;
        behind(start, start >= caret)..behind(end, end_is_behind)
    }

    /// Selects `range`, as far as it is in the text and with the whole of each letter that it
    /// begins or ends in. The caret is at its end.
    pub fn select(&mut self, range: Range<usize>) {
        self.commit_preedit();
        let text = self.text();
        let end = range.end.min(text.len());
        let start = letter_start(&text, range.start.min(end));
        let end = match letter_start(&text, end) {
            whole if whole == end || range.is_empty() => whole,
            letter => self.buffer.next_grapheme_offset(letter, 1, text.len()),
        };
        self.place(start, self.resting(), false);
        self.place(end, self.resting(), true);
    }

    pub fn select_all(&mut self) {
        self.commit_preedit();
        self.place(0, self.resting(), false);
        self.place(self.buffer.len(), self.resting(), true);
    }

    /// Puts the caret at a point, `count` presses on end there: two select a word, three a line.
    pub fn press(&mut self, point: Point, count: u8, select: bool) {
        self.commit_preedit();
        let (offset, affinity) = self.lines.hit(point);
        let range = match count {
            2 => self.word_at(self.lines.letter_at(point)),
            3 => {
                let line = self.lines.line_of_offset(offset);
                let end = self.lines.line_text(line).end;
                let end = self.buffer.next_grapheme_offset(end, 1, self.buffer.len());
                self.lines.line_text(line).start..end
            }
            _ => return self.place(offset, affinity, select),
        };
        self.place(range.start, self.resting(), false);
        self.place(range.end, self.resting(), true);
    }

    /// Whether the letter at a point is selected.
    pub fn selects_at(&self, point: Point) -> bool {
        let range = self.selected.range();
        !range.is_empty() && range.contains(&self.lines.letter_at(point))
    }

    /// Selects up to a point.
    pub fn drag(&mut self, point: Point) {
        self.commit_preedit();
        let (offset, affinity) = self.lines.hit(point);
        self.place(offset, affinity, true);
    }

    /// Where the caret is drawn, in the preedit if there is one.
    pub fn caret(&self) -> Caret {
        match &self.preedit {
            Some(preedit) => {
                let inside = preedit.cursor.map_or(preedit.text.len(), |cursor| cursor.0);
                self.lines
                    .caret(self.selected.head + inside, Affinity::Upstream)
            }
            None => self.own_caret(),
        }
    }

    /// The boxes of what is selected, or of what the input method marks.
    pub fn selection_boxes(&self, shown: Range<f64>, each: impl FnMut(Rect)) {
        let range = match &self.preedit {
            Some(preedit) => {
                let (start, end) = preedit.cursor.unwrap_or_default();
                self.selected.head + start..self.selected.head + end
            }
            None => self.selected.range(),
        };
        self.lines.selection_boxes(range, shown, each);
    }

    /// Where the preedit is in the lines.
    pub fn preedit_range(&self) -> Option<Range<usize>> {
        let preedit = self.preedit.as_ref()?;
        Some(self.selected.head..self.selected.head + preedit.text.len())
    }

    fn own_caret(&self) -> Caret {
        self.lines.caret(self.selected.head, self.affinity)
    }

    /// The affinity of a caret that nothing puts at a row's end.
    fn resting(&self) -> Affinity {
        if self.one_line {
            Affinity::Upstream
        } else {
            Affinity::Downstream
        }
    }

    /// Moves the head, and the anchor with it unless it is to `select`.
    fn place(&mut self, head: usize, affinity: Affinity, select: bool) {
        self.selected.head = head;
        if !select {
            self.selected.anchor = head;
        }
        self.affinity = affinity;
        self.column = None;
        self.end_undo_step();
    }

    /// After an edit.
    fn place_caret(&mut self) {
        self.affinity = self.resting();
        self.column = None;
    }

    /// Where a motion leads from the caret.
    fn after(&self, motion: Motion) -> (usize, Affinity) {
        let head = self.selected.head;
        let len = self.buffer.len();
        let resting = self.resting();
        match motion {
            Motion::Left => (self.buffer.prev_grapheme_offset(head, 1, 0), resting),
            Motion::Right => (self.buffer.next_grapheme_offset(head, 1, len), resting),
            Motion::WordLeft => (self.word_left(head), resting),
            Motion::WordRight => (self.word_right(head), resting),
            Motion::TextStart => (0, resting),
            Motion::TextEnd => (len, resting),
            Motion::LineStart => {
                let line = self.lines.line_of_offset(head);
                (self.lines.line_text(line).start, resting)
            }
            Motion::LineEnd => {
                let line = self.lines.line_of_offset(head);
                (self.lines.line_text(line).end, resting)
            }
            Motion::RowStart => {
                let row = self.lines.row(self.own_caret().row);
                (row.text.start, Affinity::Downstream)
            }
            Motion::RowEnd => {
                let row = self.lines.row(self.own_caret().row);
                (row.text.end, Affinity::Upstream)
            }
            Motion::Up => self.rows_away(-1, 0.0),
            Motion::Down => self.rows_away(1, 0.0),
            Motion::PageUp(height) => self.rows_away(-1, -height),
            Motion::PageDown(height) => self.rows_away(1, height),
        }
    }

    /// The place in the caret's column a height away, at least `rows`. Past the first and the
    /// last row it is the text's start or end.
    fn rows_away(&self, rows: isize, height: f64) -> (usize, Affinity) {
        let caret = self.own_caret();
        let next = caret.row.checked_add_signed(rows);
        let Some(next) = next.filter(|&next| next < self.lines.row_count()) else {
            let end = if rows < 0 { 0 } else { self.buffer.len() };
            return (end, self.resting());
        };
        let middle = (caret.top + caret.bottom) / 2.0;
        let there = self.lines.row_at_height(middle + height);
        let row = if rows < 0 {
            there.min(next)
        } else {
            there.max(next)
        };
        self.lines.hit_row(row, self.column.unwrap_or(caret.x))
    }

    /// The start of the word before a place, or the text's start.
    fn word_left(&self, from: usize) -> usize {
        for line in (0..=self.lines.line_of_offset(from)).rev() {
            let range = self.lines.line_text(line);
            let text = self.buffer.slice_to_cow(range.clone());
            let mut words = text.unicode_word_indices().map(|(at, _)| range.start + at);
            if let Some(start) = words.rfind(|&start| start < from) {
                return start;
            }
        }
        0
    }

    /// The end of the word after a place, or the text's end.
    fn word_right(&self, from: usize) -> usize {
        for line in self.lines.line_of_offset(from)..self.lines.line_count() {
            let range = self.lines.line_text(line);
            let text = self.buffer.slice_to_cow(range.clone());
            let mut ends = text
                .unicode_word_indices()
                .map(|(at, word)| range.start + at + word.len());
            if let Some(end) = ends.find(|&end| end > from) {
                return end;
            }
        }
        self.buffer.len()
    }

    /// The word that a letter is in, or what is between two words, within its line.
    fn word_at(&self, letter: usize) -> Range<usize> {
        let line = self.lines.line_text(self.lines.line_of_offset(letter));
        let text = self.buffer.slice_to_cow(line.clone());
        let at = letter - line.start;
        let mut between = 0;
        for (start, word) in text.unicode_word_indices() {
            let end = start + word.len();
            if at < start {
                return line.start + between..line.start + start;
            }
            if at < end {
                return line.start + start..line.start + end;
            }
            between = end;
        }
        line.start + between..line.end
    }

    // -- The buffer --

    /// Puts text in place of what is selected. Nothing for it is no edit.
    fn put_in(&mut self, text: &str, edit_type: EditType) -> bool {
        !cleaned(text, self.one_line).is_empty() && self.replace_selected(text, edit_type)
    }

    fn replace_selected(&mut self, text: &str, edit_type: EditType) -> bool {
        self.commit_preedit();
        let text = cleaned(text, self.one_line);
        self.edit(self.selected.range(), &text, edit_type)
    }

    /// Replaces a range, with the caret behind what is new. Nothing for nothing is no edit.
    fn edit(&mut self, range: Range<usize>, new: &str, edit_type: EditType) -> bool {
        if range.is_empty() && new.is_empty() {
            return false;
        }
        let before = self.cursor();
        self.edit_lines(range.clone(), new);
        self.buffer.edit(
            [(
                Selection::region(range.start, range.end, CursorAffinity::Backward),
                new,
            )],
            edit_type,
        );
        self.selected = Selected::caret(range.start + new.len());
        self.place_caret();
        self.buffer.set_cursor_before(before);
        self.buffer.set_cursor_after(self.cursor());
        true
    }

    /// Changes the lines as the text is about to change, with no preedit in them.
    fn edit_lines(&mut self, range: Range<usize>, new: &str) {
        let mut delta = DeltaBuilder::new(self.buffer.len());
        delta.replace(range, Rope::from(new));
        let delta = delta.build();
        self.lines.edit(&delta, &delta.apply(self.buffer.text()));
    }

    fn cursor(&self) -> CursorMode {
        CursorMode::Insert(Selection::sel_region(SelRegion::new(
            self.selected.anchor,
            self.selected.head,
            CursorAffinity::Backward,
            None,
        )))
    }
}

/// The text with `"\n"` for each `"\r\n"` and `"\r"`. In one line the breaks at its ends go, with
/// those of Unicode, which start a row too, and each one between is a space.
pub(crate) fn cleaned(text: &str, one_line: bool) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if one_line {
        let is_break = |c| matches!(c, '\n' | '\u{2028}' | '\u{2029}');
        text.trim_matches(is_break).replace(is_break, " ")
    } else {
        text
    }
}

/// The piece of `old` that is not in `new`, and what is in its place.
fn replaced(old: &str, new: &str) -> (Range<usize>, Range<usize>) {
    let alike = |pairs: &mut dyn Iterator<Item = (char, char)>| {
        pairs
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| a.len_utf8())
            .sum::<usize>()
    };
    let start = alike(&mut old.chars().zip(new.chars()));
    let (old_rest, new_rest) = (&old[start..], &new[start..]);
    let end = alike(&mut old_rest.chars().rev().zip(new_rest.chars().rev()));
    (start..old.len() - end, start..new.len() - end)
}

/// The start of the letter that a place is inside of, or the place itself.
fn letter_start(text: &str, offset: usize) -> usize {
    let offset = text.floor_char_boundary(offset);
    let mut cursor = GraphemeCursor::new(offset, text.len(), true);
    if cursor.is_boundary(text, 0) == Ok(true) {
        return offset;
    }
    cursor.prev_boundary(text, 0).ok().flatten().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::super::lines::tests::{Random, style};
    use super::*;

    fn field_of(text: &str, one_line: bool, width: Option<f32>) -> TextField {
        TextField::new(text, one_line, style(None), width)
    }

    /// A field of several lines with the text of `shown`, in which `|` is the caret and `<` the
    /// other end of the selection, if there is one.
    fn field(shown: &str) -> TextField {
        wrapped(shown, None)
    }

    fn wrapped(shown: &str, width: Option<f32>) -> TextField {
        let bare = |text: &str| text.replace(['|', '<'], "").len();
        let place = |mark| shown.find(mark).map(|at| bare(&shown[..at]));
        let mut field = field_of(&shown.replace(['|', '<'], ""), false, width);
        let head = place('|').expect("a caret");
        let anchor = place('<').unwrap_or(head);
        field.selected = Selected { anchor, head };
        field.place_caret();
        field
    }

    /// The other way round, with the preedit in brackets.
    fn shown(field: &TextField) -> String {
        let Selected { anchor, head } = field.selected();
        let mut text = field.text();
        let mark = match field.preedit() {
            Some(preedit) => format!("[{}]|", preedit.text),
            None => "|".into(),
        };
        if anchor > head {
            text.insert(anchor, '<');
        }
        text.insert_str(head, &mark);
        if anchor < head {
            text.insert(anchor, '<');
        }
        text
    }

    fn preedit(text: &str) -> Option<Preedit> {
        Some(Preedit {
            text: text.into(),
            cursor: None,
        })
    }

    #[test]
    fn a_break_is_one_letter_and_a_space_in_one_line() {
        let text = "\r\none\r\ntwo\rthree\n\nfour\n";
        assert_eq!(cleaned(text, false), "\none\ntwo\nthree\n\nfour\n");
        assert_eq!(cleaned(text, true), "one two three  four");
        assert_eq!(cleaned("\n one \n", true), " one ");
        let text = "\u{2028}one\u{2028}two\u{2029}\u{2028}";
        assert_eq!(cleaned(text, true), "one two");
        assert_eq!(cleaned(text, false), text);

        for (one_line, expected) in [(false, "a\nb\n|"), (true, "a b|")] {
            let mut field = field_of("", one_line, None);
            field.paste("a\r\nb\r\n");
            assert_eq!(shown(&field), expected);
            assert!(!field.set_value("a\r\nb\r\n", false), "the same");
            assert_eq!(field_of("a\r\nb\r\n", one_line, None).text(), field.text());
        }
    }

    #[test]
    fn what_is_typed_replaces_the_selection() {
        for (before, typed, after) in [
            ("one <two| three", " ", "one  | three"),
            ("one |two< three", "2", "one 2| three"),
            ("|", "a", "a|"),
        ] {
            let mut field = field(before);
            assert!(field.type_text(typed));
            assert_eq!(shown(&field), after);
            assert!(field.undo());
            assert_eq!(shown(&field), before);
            assert!(field.redo());
            assert_eq!(shown(&field), after);
        }
    }

    #[test]
    fn letters_typed_on_end_are_one_step() {
        let typed = |between: fn(&mut TextField)| {
            let mut field = field("|");
            field.type_text("a");
            field.type_text("b");
            between(&mut field);
            field.type_text("c");
            field.undo();
            field.text()
        };
        assert_eq!(typed(|_| {}), "");
        assert_eq!(typed(|field| field.go(Motion::Left, false)), "ab");
        assert_eq!(typed(|field| field.press(Point::ZERO, 1, false)), "ab");
        assert_eq!(typed(|field| field.end_undo_step()), "ab");
        assert_eq!(typed(|field| assert!(field.paste("x"))), "abx");
    }

    #[test]
    fn a_motion_deletes_what_it_goes_over() {
        let family = "\u{1f468}\u{200d}\u{1f469}";
        let after_family = format!("{family}|");
        let accent = "e\u{301}|x";
        for (before, motion, after) in [
            ("ab|c", Motion::Left, "a|c"),
            ("ab|c", Motion::Right, "ab|"),
            (after_family.as_str(), Motion::Left, "|"),
            (accent, Motion::Left, "|x"),
            ("one two| three", Motion::WordLeft, "one | three"),
            ("one tw|o three", Motion::WordRight, "one tw| three"),
            ("one\ntwo thr|ee\nx", Motion::RowStart, "one\n|ee\nx"),
            ("one\ntw|o three\nx", Motion::LineEnd, "one\ntw|\nx"),
            ("one\n|two", Motion::Left, "one|two"),
            ("one <two| three", Motion::Left, "one | three"),
            ("one <two| three", Motion::WordRight, "one | three"),
        ] {
            let mut field = field(before);
            assert!(field.delete(motion), "{before:?} {motion:?}");
            assert_eq!(shown(&field), after, "{before:?} {motion:?}");
            field.undo();
            assert_eq!(shown(&field), before, "{before:?} {motion:?}, undone");
        }
        for (at_the_end, motion) in [("|ab", Motion::Left), ("ab|", Motion::WordRight)] {
            let mut field = field(at_the_end);
            assert!(!field.delete(motion));
            assert!(!field.undo());
        }
    }

    #[test]
    fn a_letter_deleted_is_no_step_with_a_word_or_a_selection() {
        for (before, motion, after) in [
            ("one <two|", Motion::Left, "one |"),
            ("one two|", Motion::WordLeft, "one |"),
        ] {
            let mut field = field(before);
            field.delete(motion);
            field.delete(Motion::Left);
            assert_eq!(shown(&field), "one|");
            field.undo();
            assert_eq!(shown(&field), after, "{motion:?}");
            field.undo();
            assert_eq!(shown(&field), before, "{motion:?}");
        }
    }

    #[test]
    fn the_whole_text_is_replaced_in_one_step() {
        let mut field = field("one <two| three");
        assert!(field.replace_all("a\r\nb"));
        assert_eq!(shown(&field), "a\nb|");
        assert!(field.undo());
        assert_eq!(shown(&field), "<one two three|");
        field.replace_all("a");
        field.type_text("b");
        assert!(field.undo());
        assert_eq!(shown(&field), "a|", "what is typed next is its own step");
        assert!(field.replace_all(""));
        assert_eq!(shown(&field), "|");
        assert!(!field.replace_all(""));
    }

    #[test]
    fn words_are_unicodes() {
        let text = "one, two  \u{6f22}\u{5b57}\n\ndon't.";
        let stops = |motion, from: usize| {
            let mut field = field_of(text, false, None);
            field.place(from, Affinity::Downstream, false);
            let mut stops = Vec::new();
            for _ in 0..12 {
                field.go(motion, false);
                stops.push(field.selected().head);
            }
            stops.dedup();
            stops
        };
        assert_eq!(stops(Motion::WordRight, 0), [3, 8, 13, 16, 23, 24]);
        assert_eq!(stops(Motion::WordLeft, text.len()), [18, 13, 10, 5, 0]);
    }

    #[test]
    fn an_arrow_leaves_a_selection_at_its_end() {
        for before in ["a<bc|d", "a|bc<d"] {
            for (motion, after) in [
                (Motion::Left, "a|bcd"),
                (Motion::Right, "abc|d"),
                (Motion::TextEnd, "abcd|"),
            ] {
                let mut field = field(before);
                field.go(motion, false);
                assert_eq!(shown(&field), after, "{before} {motion:?}");
            }
        }
        let mut field = field("ab|cd");
        field.go(Motion::Right, true);
        assert_eq!(shown(&field), "ab<c|d");
        field.go(Motion::TextStart, true);
        assert_eq!(shown(&field), "|ab<cd");
    }

    #[test]
    fn up_and_down_keep_to_the_column() {
        // A page goes by a row at least.
        for (down, up) in [
            (Motion::Down, Motion::Up),
            (Motion::PageDown(1.0), Motion::PageUp(1.0)),
        ] {
            let mut field = field("wwwwww|\ni\n\nwwwwwwww");
            for after in [
                "wwwwww\ni|\n\nwwwwwwww",
                "wwwwww\ni\n|\nwwwwwwww",
                "wwwwww\ni\n\nwwwwww|ww",
                "wwwwww\ni\n\nwwwwwwww|",
            ] {
                field.go(down, false);
                assert_eq!(shown(&field), after, "{down:?}");
            }
            for after in [
                "wwwwww\ni\n|\nwwwwwwww",
                "wwwwww\ni|\n\nwwwwwwww",
                "wwwwww|\ni\n\nwwwwwwww",
                "|wwwwww\ni\n\nwwwwwwww",
            ] {
                field.go(up, false);
                assert_eq!(shown(&field), after, "{up:?}");
            }
        }
    }

    #[test]
    fn the_column_is_forgotten_by_what_moves_the_letters() {
        let text = "wwwwww|\ni\nwwwwwwww";
        let mut down = field(text);
        down.type_text("w");
        down.go(Motion::Down, false);
        down.undo();
        assert_eq!(shown(&down), text);
        down.go(Motion::Down, false);
        down.go(Motion::Down, false);
        assert_eq!(shown(&down), "wwwwww\ni\nwwwwww|ww");

        for changes in [
            (|field| field.set_width(Some(500.0))) as fn(&mut TextField),
            |field| field.set_style(style(None)),
            |field| assert!(field.set_value("w\ni\nwwwwwwww", false)),
            |field| assert!(field.set_value("w\ni\nwwwwwwww", true)),
        ] {
            let mut down = field(text);
            down.go(Motion::Down, false);
            changes(&mut down);
            down.go(Motion::Down, false);
            assert!(shown(&down).ends_with("\ni\n|wwwwwwww"));
        }
    }

    #[test]
    fn between_two_directions_the_caret_is_the_letters_before_in_one_line() {
        let text = "ab\u{5e9}\u{5dc}\u{5d5}\u{5dd}";
        for (one_line, affinity) in [(true, Affinity::Upstream), (false, Affinity::Downstream)] {
            let mut field = field_of(text, one_line, None);
            field.go(Motion::Right, false);
            field.go(Motion::Right, false);
            assert_eq!(field.caret(), field.lines().caret(2, affinity));
        }
        let lines = field_of(text, true, None).lines;
        let both = [Affinity::Upstream, Affinity::Downstream].map(|at| lines.caret(2, at).x);
        assert_ne!(both[0], both[1]);
    }

    #[test]
    fn a_page_goes_by_its_height_and_at_least_a_row() {
        let text = "row\n".repeat(20);
        let row = |field: &TextField| field.caret().row;
        let mut field = field_of(&text, false, None);
        let height = field.lines().row(0).bottom;
        field.go(Motion::PageDown(height * 5.0), false);
        assert_eq!(row(&field), 5);
        field.go(Motion::PageDown(1.0), false);
        assert_eq!(row(&field), 6);
        field.go(Motion::PageUp(height * 4.0), false);
        assert_eq!(row(&field), 2);
        field.go(Motion::PageUp(height * 4.0), false);
        assert_eq!(row(&field), 0);
        field.go(Motion::PageUp(height * 4.0), false);
        assert_eq!(shown(&field), format!("|{text}"));
        field.go(Motion::PageDown(height * 100.0), false);
        assert_eq!(row(&field), 20);
    }

    #[test]
    fn a_wrapped_rows_end_is_behind_its_last_letter() {
        let mut field = wrapped("one| two three four five six", Some(80.0));
        assert!(field.lines().row_count() > 1);
        let row = field.lines().row(0);
        field.go(Motion::RowEnd, false);
        assert_eq!(
            (field.selected().head, field.caret().row),
            (row.text.end, 0)
        );
        field.go(Motion::RowEnd, false);
        assert_eq!(field.caret().row, 0, "again");
        field.go(Motion::RowStart, false);
        assert_eq!(field.selected().head, 0);
        field.go(Motion::RowEnd, false);
        field.go(Motion::Down, false);
        assert_eq!(field.caret().row, 1);
        field.go(Motion::RowStart, false);
        assert_eq!(
            (field.selected().head, field.caret().row),
            (row.text.end, 1)
        );
        field.go(Motion::LineEnd, false);
        assert_eq!(field.selected().head, field.text().len());
        field.go(Motion::LineStart, false);
        assert_eq!(field.selected().head, 0);

        field.go(Motion::RowEnd, false);
        field.type_text("x");
        let head = field.selected().head;
        assert_eq!(head, row.text.end + 1, "typed at the row's end");
    }

    #[test]
    fn a_press_and_a_drag_behind_a_wrapped_row_stay_in_it() {
        for goes in [
            (|field, at| field.press(at, 1, false)) as fn(&mut TextField, Point),
            |field, at| field.drag(at),
        ] {
            let mut field = wrapped("|one two three four five six", Some(80.0));
            let row = field.lines().row(0);
            goes(&mut field, Point::new(500.0, (row.top + row.bottom) / 2.0));
            let caret = (field.selected().head, field.caret().row);
            assert_eq!(caret, (row.text.end, 0));

            field.go(Motion::RowEnd, false);
            field.type_text(" ");
            let head = field.selected().head;
            let [end, start] = [Affinity::Upstream, Affinity::Downstream]
                .map(|affinity| field.lines().caret(head, affinity));
            assert_ne!(end, start, "between two rows");
            assert_eq!(field.caret(), start);
        }
    }

    #[test]
    fn two_presses_select_a_word_and_three_a_line() {
        let text = "one two, three\nfour\n";
        let pressed = |x: usize, line: usize, count| {
            let mut field = field_of(text, false, None);
            let start = field.lines().line_text(line).start;
            let caret = field.lines().caret(start + x, Affinity::Upstream);
            let point = Point::new(caret.x + 0.5, (caret.top + caret.bottom) / 2.0);
            field.press(point, count, false);
            (shown(&field), field.selected_text())
        };
        assert_eq!(pressed(5, 0, 1).0, "one t|wo, three\nfour\n");
        assert_eq!(pressed(5, 0, 2).0, "one <two|, three\nfour\n");
        assert_eq!(pressed(5, 0, 3).0, "<one two, three\n|four\n");
        for (x, line, count, selected) in [
            (5, 0, 2, "two"),
            (0, 0, 2, "one"),
            (14, 0, 2, "three"),
            (7, 0, 2, ", "),
            (3, 0, 2, " "),
            (5, 0, 3, "one two, three\n"),
            (0, 1, 3, "four\n"),
            (0, 2, 2, ""),
            (0, 2, 3, ""),
            (5, 0, 4, ""),
        ] {
            let found = pressed(x, line, count).1;
            assert_eq!(found, selected, "{x} in line {line}, {count} presses");
        }
    }

    #[test]
    fn two_presses_select_a_word_with_the_letter_pressed_on() {
        for (text, width) in [
            ("one two, three", None),
            ("\u{4f60}\u{597d} ab\tc", None),
            ("one two three four five six", Some(80.0)),
            ("\u{5e9}\u{5dc}\u{5d5}\u{5dd} abc", None),
            ("e\u{301}a, \u{1f468}\u{200d}\u{1f469}b", None),
        ] {
            for (start, letter) in text.grapheme_indices(true) {
                let of_letter = start..start + letter.len();
                let field = || field_of(text, false, width);
                let mut boxes = Vec::new();
                let shown = 0.0..f64::INFINITY;
                field()
                    .lines()
                    .selection_boxes(of_letter.clone(), shown, |rect| boxes.push(rect));
                // A space at a row's end has no box in the row.
                for rect in boxes.iter().filter(|rect| rect.width() > 1.0) {
                    for share in [0.1, 0.45, 0.55, 0.9] {
                        let mut field = field();
                        let x = rect.x0 + rect.width() * share;
                        field.press(Point::new(x, rect.center().y), 2, false);
                        let selected = field.selected().range();
                        assert!(
                            selected.start <= of_letter.start && of_letter.end <= selected.end,
                            "{text:?}: {selected:?} at {share} of {of_letter:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn two_presses_behind_a_row_select_in_that_row() {
        let mut field = field_of("one two three four five six", false, Some(80.0));
        let row = field.lines().row(0);
        field.press(Point::new(500.0, (row.top + row.bottom) / 2.0), 2, false);
        let selected = field.selected().range();
        assert!(
            selected.start < row.text.end && selected.end >= row.text.end,
            "{selected:?} for {row:?}"
        );
    }

    #[test]
    fn a_drag_and_a_press_that_selects_move_the_head_alone() {
        let mut field = field("one two three|");
        let at = |field: &TextField, offset| {
            let caret = field.lines().caret(offset, Affinity::Upstream);
            Point::new(caret.x, caret.top + 1.0)
        };
        field.press(at(&field, 4), 1, false);
        field.drag(at(&field, 7));
        assert_eq!(shown(&field), "one <two| three");
        field.press(at(&field, 1), 1, true);
        assert_eq!(shown(&field), "o|ne <two three");
        field.drag(Point::new(-50.0, -500.0));
        assert_eq!(shown(&field), "|one <two three");
        field.select_all();
        assert_eq!(shown(&field), "<one two three|");
    }

    #[test]
    fn the_caret_stays_with_what_is_alike_when_the_app_sets_a_value() {
        for (before, value, after) in [
            ("one| two", "one two", "one| two"),
            ("one| two", "one 2", "one| 2"),
            ("one two|", "1 two", "1 two|"),
            ("one tw|o", "ONE TWO", "ONE TW|O"),
            ("one three|", "one", "one|"),
            ("one th<ree| x", "one 3 x", "one 3<| x"),
            ("|", "new", "|new"),
            ("a|", "", "|"),
            ("a|x", "bcdx", "bcd|x"),
            // Inside of a letter that the value has there.
            (
                "ab|cde",
                "a\u{1f468}\u{200d}\u{1f469}e",
                "a|\u{1f468}\u{200d}\u{1f469}e",
            ),
            (
                "a1234|5e",
                "a\u{1f468}\u{200d}\u{1f469}e",
                "a|\u{1f468}\u{200d}\u{1f469}e",
            ),
        ] {
            let mut field = field(before);
            field.set_value(value, false);
            let after = after.replace("<|", "|");
            assert_eq!(shown(&field), after, "{before:?} to {value:?}");
        }
    }

    #[test]
    fn a_value_from_outside_empties_the_history() {
        let mut field = field("|");
        field.type_text("one");
        assert!(!field.set_value("one", false));
        assert!(field.set_value("two", false));
        assert!(!field.undo());
        field.type_text("!");
        assert!(field.undo());
        assert_eq!(field.text(), "two");
        assert!(!field.undo());
    }

    #[test]
    fn a_value_that_answers_what_was_typed_is_undone_with_it() {
        let mut field = field("|");
        for letter in ["h", "e", "l", "l", "o"] {
            field.type_text(letter);
            let answer = field.text().to_uppercase();
            assert!(field.set_value(&answer, true));
        }
        assert_eq!(shown(&field), "HELLO|");
        assert!(field.undo());
        assert_eq!(shown(&field), "|");
        assert!(!field.undo());
        assert!(field.redo());
        assert_eq!(shown(&field), "HELLO|");

        // With no step to join it is one of its own.
        let mut own = wrapped("a|b", None);
        own.set_value("xxab", true);
        assert_eq!(shown(&own), "xxa|b");
        assert!(own.undo());
        assert_eq!(shown(&own), "a|b");

        // The form of a phone number puts a letter in behind the caret's.
        field.go(Motion::TextEnd, false);
        field.type_text("5");
        field.set_value("HELLO-5", true);
        assert_eq!(shown(&field), "HELLO-5|");
        field.undo();
        assert_eq!(shown(&field), "HELLO|");
        field.redo();
        assert_eq!(shown(&field), "HELLO-5|");
    }

    #[test]
    fn a_preedit_is_shown_and_no_part_of_the_text() {
        let mut field = field("a |b");
        assert!(!field.set_preedit(preedit("ni")));
        assert_eq!(shown(&field), "a [ni]|b");
        assert_eq!(field.lines().len(), 5);
        assert_eq!(field.preedit_range(), Some(2..4));
        assert_eq!(field.caret(), field.lines().caret(4, Affinity::Upstream));
        field.undo();
        assert_eq!(shown(&field), "a |b", "undo takes it away");
        field.set_preedit(preedit("ni"));

        assert!(field.commit("\u{4f60}"));
        assert_eq!(shown(&field), "a \u{4f60}|b");
        field.set_preedit(preedit("hao"));
        field.set_preedit(None);
        assert_eq!(shown(&field), "a \u{4f60}|b");
        assert_eq!(field.lines().len(), field.text().len());
        field.undo();
        assert_eq!(shown(&field), "a |b");
    }

    #[test]
    fn a_preedit_takes_the_place_of_the_selection() {
        let mut field = field("one <two| three");
        assert!(!field.set_preedit(preedit("")), "none");
        assert_eq!(shown(&field), "one <two| three");
        assert!(field.set_preedit(preedit("er")));
        assert_eq!(shown(&field), "one [er]| three");
        field.set_preedit(None);
        assert_eq!(shown(&field), "one | three");
    }

    #[test]
    fn what_is_composed_over_a_selection_is_one_step_with_it() {
        let before = "one <two| three";
        for composes in [
            (|field| {
                // As winit has it.
                field.set_preedit(None);
                field.commit("\u{4f60}");
            }) as fn(&mut TextField),
            |field| {
                field.commit("\u{4f60}");
                field.commit("\u{597d}");
            },
            |field| field.go(Motion::Left, false),
            |field| {
                // With the preedit still shown.
                field.type_text("x");
            },
        ] {
            let mut field = field(before);
            field.set_preedit(preedit("ni"));
            composes(&mut field);
            assert!(field.undo());
            assert_eq!(shown(&field), before);
        }

        // What is typed behind it goes on with that step.
        let mut goes_on = field(before);
        goes_on.set_preedit(preedit("ni"));
        goes_on.commit("\u{4f60}");
        goes_on.type_text("x");
        assert_eq!(shown(&goes_on), "one \u{4f60}x| three");
        goes_on.undo();
        assert_eq!(shown(&goes_on), before);

        let mut given_up = field(before);
        given_up.set_preedit(preedit("ni"));
        given_up.set_preedit(None);
        given_up.type_text("x");
        given_up.undo();
        assert_eq!(shown(&given_up), "one | three");
        given_up.undo();
        assert_eq!(shown(&given_up), before);
    }

    #[test]
    fn nothing_put_in_leaves_the_selection() {
        for puts_in in [
            (|field| field.paste("")) as fn(&mut TextField) -> bool,
            |field| field.paste("\n"),
            |field| field.type_text(""),
            |field| field.commit(""),
        ] {
            let mut field = field_of("one", true, None);
            field.select_all();
            assert!(!puts_in(&mut field));
            assert_eq!(shown(&field), "<one|");
        }
    }

    #[test]
    fn nothing_typed_commits_a_preedit() {
        let mut field = field("a |b");
        assert!(!field.type_text(""));
        field.set_preedit(preedit("ni"));
        assert!(field.type_text(""), "the text changed");
        assert_eq!(shown(&field), "a ni|b");
        assert_eq!(field.preedit(), None);
    }

    #[test]
    fn an_undo_goes_past_what_the_app_took_back() {
        let mut field = field("1|");
        field.type_text("2");
        field.go(Motion::Left, false);
        field.type_text("a");
        assert!(field.set_value("12", true));
        assert!(field.undo());
        assert_eq!(field.text(), "1");
        assert!(field.redo());
        assert_eq!(field.text(), "12");
        let selected = field.selected();
        assert!(!field.redo());
        assert_eq!((field.text(), field.selected()), ("12".into(), selected));
    }

    #[test]
    fn a_preedit_is_committed_by_what_the_person_does_elsewhere() {
        for (does, after) in [
            (
                (|field| field.go(Motion::TextStart, false)) as fn(&mut TextField),
                "|a xyb",
            ),
            (|field| field.press(Point::ZERO, 1, false), "|a xyb"),
            (|field| field.drag(Point::ZERO), "|a xy<b"),
            (|field| assert!(field.type_text("!")), "a xy!|b"),
            (|field| assert!(field.paste("!")), "a xy!|b"),
            (|field| assert!(field.delete(Motion::Left)), "a x|b"),
            (|field| field.select_all(), "<a xyb|"),
        ] {
            let mut field = field("a |b");
            field.set_preedit(preedit("xy"));
            does(&mut field);
            assert_eq!(shown(&field), after);
        }
    }

    #[test]
    fn a_value_from_outside_leaves_a_preedit_at_the_caret() {
        let mut field = field("one |two");
        field.set_preedit(preedit("ni"));
        assert!(field.set_value("1 two", false));
        assert_eq!(shown(&field), "1 [ni]|two");
        assert_eq!(field.lines().len(), 7);
        field.commit("n");
        assert_eq!(shown(&field), "1 n|two");
    }

    #[test]
    fn an_input_method_marks_a_part_of_its_text() {
        let mut field = field("a |b");
        field.set_preedit(Some(Preedit {
            text: "nihao".into(),
            cursor: Some((2, 5)),
        }));
        assert_eq!(field.caret(), field.lines().caret(4, Affinity::Upstream));
        let (mut marked, mut expected) = (Vec::new(), Vec::new());
        field.selection_boxes(0.0..f64::MAX, |rect| marked.push(rect));
        let lines = field.lines();
        lines.selection_boxes(4..7, 0.0..f64::MAX, |rect| expected.push(rect));
        assert_eq!(marked, expected);
    }

    #[test]
    fn an_input_method_deletes_around_the_caret() {
        for (before, counts, after) in [
            ("abc|def", (1, 2), "ab|f"),
            ("abc|def", (0, 0), "abc|def"),
            ("abc|def", (99, 99), "|"),
            // A count that ends inside of a letter.
            ("\u{4f60}\u{4f60}|\u{4f60}b", (4, 1), "|b"),
            ("a<b|c", (1, 0), "|c"),
            ("a<b|c", (0, 0), "a|c"),
        ] {
            let mut field = field(before);
            let changed = field.delete_around(counts.0, counts.1);
            assert_eq!(shown(&field), after, "{before} {counts:?}");
            assert_eq!(changed, before != after, "{before} {counts:?}");
        }
        let mut field = field("ab|cd");
        field.set_preedit(preedit("ni"));
        assert!(field.delete_around(1, 1));
        assert_eq!(shown(&field), "a|d");
        assert_eq!(field.lines().len(), 2);
    }

    /// The slow answer: the text of each step, and what the next edit would have to be to join.
    struct Plain {
        text: String,
        steps: Vec<String>,
        at: usize,
        last: Last,
        /// A selection went for a preedit, and nothing is committed or typed since.
        made_room: bool,
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Last {
        Typed,
        Deleted,
        Undone,
        Other,
    }

    impl Plain {
        fn edit(&mut self, range: Range<usize>, new: &str, as_a: Last) {
            if range.is_empty() && new.is_empty() {
                return;
            }
            self.text.replace_range(range, new);
            let joins = as_a == self.last && matches!(as_a, Last::Typed | Last::Deleted);
            self.step(joins);
            self.last = as_a;
        }

        fn answer(&mut self, value: &str) {
            let is_undone = self.last == Last::Undone || self.at + 1 < self.steps.len();
            let joins = self.at > 0 && !is_undone;
            self.text = value.into();
            self.step(joins);
            if !joins {
                self.last = Last::Other;
            }
        }

        fn step(&mut self, joins: bool) {
            if !joins {
                self.steps.truncate(self.at + 1);
                self.steps.push(String::new());
                self.at += 1;
            }
            self.steps[self.at] = self.text.clone();
        }

        fn go_to_step(&mut self, by: isize) -> bool {
            let before = self.text.clone();
            while self.text == before {
                let to = self.at.checked_add_signed(by);
                let Some(to) = to.filter(|&to| to < self.steps.len()) else {
                    return false;
                };
                self.at = to;
                self.text = self.steps[to].clone();
                self.last = Last::Undone;
            }
            true
        }
    }

    /// Where a motion leads in the plain text. The rows are asked of the lines, which have a
    /// random test of their own.
    fn led_to(field: &TextField, text: &str, head: usize, motion: Motion) -> usize {
        let letters = || text.grapheme_indices(true).map(|(at, _)| at);
        let words = || text.unicode_word_indices();
        let row = field.lines().row(field.caret().row).text;
        match motion {
            Motion::Left => letters().rfind(|&at| at < head).unwrap_or(0),
            Motion::Right => letters().find(|&at| at > head).unwrap_or(text.len()),
            Motion::WordLeft => words()
                .map(|(at, _)| at)
                .rfind(|&at| at < head)
                .unwrap_or(0),
            Motion::WordRight => words()
                .map(|(at, word)| at + word.len())
                .find(|&end| end > head)
                .unwrap_or(text.len()),
            Motion::LineStart => text[..head].rfind('\n').map_or(0, |at| at + 1),
            Motion::LineEnd => text[head..].find('\n').map_or(text.len(), |at| head + at),
            Motion::RowStart => row.start,
            Motion::RowEnd => row.end,
            _ => unreachable!("{motion:?}"),
        }
    }

    #[test]
    fn a_field_does_what_a_plain_string_does_at_random() {
        for (seed, one_line) in [
            (0x78dd_e6e5_fd29_f055_u64, false),
            (0xdead_beef_cafe_1234, true),
            (0x1234_5678_90ab_cdef, false),
        ] {
            at_random(seed, one_line);
        }
    }

    fn at_random(seed: u64, one_line: bool) {
        const MOTIONS: [Motion; 8] = [
            Motion::Left,
            Motion::Right,
            Motion::WordLeft,
            Motion::WordRight,
            Motion::LineStart,
            Motion::LineEnd,
            Motion::RowStart,
            Motion::RowEnd,
        ];
        const TYPED: [&str; 7] = ["a", "b", " ", "\u{4f60}", "\u{301}", "\u{5e9}", "W"];
        let mut random = Random(seed);
        let first = cleaned(&random.text(12), one_line);
        let width = |random: &mut Random| if one_line { None } else { random.width() };
        let mut field = field_of(&first, one_line, width(&mut random));
        let mut plain = Plain {
            text: first.clone(),
            steps: vec![first],
            at: 0,
            last: Last::Other,
            made_room: false,
        };
        for step in 0..250 {
            let what = random.below(20);
            let context = format!("seed {seed:x}, step {step}, {what}");
            let held = field.preedit().map(|preedit| preedit.text.clone());
            let mut selected = field.selected();
            let motion = MOTIONS[random.below(MOTIONS.len())];
            if matches!(what, 0..=11 | 16..=18)
                && let Some(text) = &held
            {
                plain.made_room = false;
                plain.edit(selected.range(), text, Last::Typed);
                selected = Selected::caret(selected.head + text.len());
                // The row is asked of the field, which has the caret inside of the preedit.
                if matches!(motion, Motion::RowStart | Motion::RowEnd) {
                    assert!(field.commit_preedit(), "{context}");
                }
            }
            let range = selected.range();
            match what {
                0..=3 => {
                    let typed = TYPED[random.below(TYPED.len())];
                    if std::mem::take(&mut plain.made_room) {
                        plain.last = Last::Other;
                    }
                    plain.edit(range, typed, Last::Typed);
                    field.type_text(typed);
                }
                4 => {
                    let pasted = random.text(3);
                    let new = cleaned(&pasted, one_line);
                    if new.is_empty() {
                        // No edit, so it leaves the preedit.
                        field.commit_preedit();
                    } else {
                        plain.edit(range, &new, Last::Other);
                    }
                    field.paste(&pasted);
                }
                5 if !one_line => {
                    plain.edit(range, "\n", Last::Other);
                    field.insert_break();
                }
                5..=7 => {
                    let is_letter = matches!(motion, Motion::Left | Motion::Right);
                    if selected.is_caret() {
                        let to = led_to(&field, &plain.text, selected.head, motion);
                        let range = selected.head.min(to)..selected.head.max(to);
                        let as_a = if is_letter {
                            Last::Deleted
                        } else {
                            Last::Other
                        };
                        plain.edit(range, "", as_a);
                    } else {
                        plain.edit(range, "", Last::Other);
                    }
                    field.delete(motion);
                }
                8 | 9 => {
                    let select = random.below(2) == 0;
                    let collapses = !select && !selected.is_caret();
                    let head = match motion {
                        Motion::Left if collapses => range.start,
                        Motion::Right if collapses => range.end,
                        _ => led_to(&field, &plain.text, selected.head, motion),
                    };
                    let anchor = if select { selected.anchor } else { head };
                    field.go(motion, select);
                    assert_eq!(field.selected(), Selected { anchor, head }, "{context}");
                    plain.last = Last::Other;
                }
                10 | 11 => {
                    let size = field.lines().size();
                    let mut any = |end: f64| random.below(end as usize + 40) as f64 - 20.0;
                    let point = Point::new(any(size.width), any(size.height));
                    if what == 10 {
                        field.press(point, 1 + (step % 3) as u8, false);
                    } else {
                        field.drag(point);
                    }
                    plain.last = Last::Other;
                }
                12 | 13 => {
                    let text = ["", "n", "ni", "\u{4f60}h"][random.below(4)];
                    if !text.is_empty() && !range.is_empty() {
                        plain.last = Last::Other;
                        plain.edit(range, "", Last::Typed);
                        plain.made_room = true;
                    }
                    field.set_preedit(preedit(text));
                }
                14 => {
                    let text = TYPED[random.below(TYPED.len())];
                    plain.made_room = false;
                    plain.edit(range, text, Last::Typed);
                    field.commit(text);
                }
                15 => {
                    let value = match random.below(3) {
                        0 => cleaned(&random.text(8), one_line),
                        1 => plain.text.to_uppercase(),
                        _ => format!("{}!", plain.text),
                    };
                    let answers = random.below(3) > 0;
                    if value != plain.text {
                        if answers {
                            plain.answer(&value);
                        } else {
                            plain.text = value.clone();
                            plain.steps = vec![value.clone()];
                            (plain.at, plain.last) = (0, Last::Other);
                        }
                    }
                    field.set_value(&value, answers);
                }
                16 | 17 => {
                    let undone = plain.go_to_step(-1);
                    assert_eq!(field.undo(), undone, "{context}");
                }
                18 => {
                    let redone = plain.go_to_step(1);
                    assert_eq!(field.redo(), redone, "{context}");
                }
                _ => {
                    let width = width(&mut random);
                    field.set_width(width);
                }
            }

            assert_eq!(field.text(), plain.text, "{context}");
            let Selected { anchor, head } = field.selected();
            assert!(plain.text.is_char_boundary(anchor), "{context}");
            assert!(plain.text.is_char_boundary(head), "{context}");
            let mut whole = plain.text.clone();
            if let Some(preedit) = field.preedit() {
                assert_eq!(anchor, head, "{context}");
                whole.insert_str(head, &preedit.text);
            }
            let lines = field.lines();
            let anew = TextLines::new(&Rope::from(&whole), style(None), field_width(&field));
            assert_eq!(lines.len(), anew.len(), "{context}");
            assert_eq!(lines.line_count(), anew.line_count(), "{context}");
            assert_eq!(lines.row_count(), anew.row_count(), "{context}");
            assert_eq!(lines.size(), anew.size(), "{context}");
            let affinity = Affinity::Downstream;
            assert_eq!(
                lines.caret(head, affinity),
                anew.caret(head, affinity),
                "{context}"
            );
        }
    }

    fn field_width(field: &TextField) -> Option<f32> {
        field.lines().width()
    }
}
