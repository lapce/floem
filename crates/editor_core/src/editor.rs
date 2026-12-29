use std::{borrow::Cow, collections::HashSet, iter, ops::Range};

use floem_rope::{DeltaElement, Rope, RopeDelta};

use crate::{
    buffer::{Buffer, InvalLines, rope_text::RopeText},
    command::EditCommand,
    cursor::{Cursor, CursorAffinity, CursorMode, get_first_selection_after},
    line_ending::LineEnding,
    mode::{Mode, MotionMode, VisualMode},
    register::{Clipboard, Register, RegisterData, RegisterKind},
    selection::{InsertDrift, SelRegion, Selection},
    util::{
        has_unmatched_pair, matching_char, matching_pair_direction, str_is_pair_left,
        str_matching_pair,
    },
    word::{CharClassification, get_char_property},
};

fn format_start_end(
    buffer: &Buffer,
    range: Range<usize>,
    is_vertical: bool,
    first_non_blank: bool,
    count: usize,
) -> Range<usize> {
    let start = range.start;
    let end = range.end;

    if is_vertical {
        let start_line = buffer.line_of_offset(start.min(end));
        let end_line = buffer.line_of_offset(end.max(start));
        let start = if first_non_blank {
            buffer.first_non_blank_character_on_line(start_line)
        } else {
            buffer.offset_of_line(start_line)
        };
        let end = buffer.offset_of_line(end_line + count);
        start..end
    } else {
        let s = start.min(end);
        let e = start.max(end);
        s..e
    }
}

/// The first and the last line the cursor, or what it has selected, is on.
fn cursor_lines(cursor: &Cursor, buffer: &Buffer) -> (usize, usize) {
    let (first, last) = match &cursor.mode {
        CursorMode::Normal { offset, .. } => (*offset, *offset),
        CursorMode::Visual { start, end, .. } => (*start.min(end), *start.max(end)),
        CursorMode::Insert(selection) => (selection.min_offset(), selection.max_offset()),
    };
    (buffer.line_of_offset(first), buffer.line_of_offset(last))
}

/// `text` without the line ending it ends in, if any.
fn without_ending(text: &str) -> &str {
    match text.strip_suffix('\n') {
        Some(text) => text.strip_suffix('\r').unwrap_or(text),
        None => text,
    }
}

/// `text`, ending in a line ending.
fn with_ending(text: &str, ending: &str) -> String {
    match text.ends_with('\n') {
        true => text.to_string(),
        false => format!("{text}{ending}"),
    }
}

/// `text` as [`Buffer::edit`] puts it in.
fn normalized(text: &str, ending: LineEnding) -> String {
    ending.normalize(&Rope::from(text)).to_string()
}

/// Lines that are moved or copied as one, and the regions of a selection on them.
struct LineBlock {
    /// The first and the last line.
    lines: (usize, usize),
    /// Where the lines start, and where the last one ends, its line ending included.
    start: usize,
    end: usize,
    regions: Range<usize>,
}

impl LineBlock {
    /// The blocks `selection` stands on, in order. Regions that share a line are on one block, and
    /// with `join_adjacent` those on lines next to each other too.
    fn of(selection: &Selection, buffer: &Buffer, join_adjacent: bool) -> Vec<LineBlock> {
        let mut blocks: Vec<LineBlock> = Vec::new();
        for (index, region) in selection.regions().iter().enumerate() {
            let first = buffer.line_of_offset(region.min());
            let last = buffer.line_of_offset(region.max());
            let end = buffer.offset_of_line(last + 1);
            match blocks.last_mut() {
                Some(block) if first <= block.lines.1 + usize::from(join_adjacent) => {
                    block.lines.1 = block.lines.1.max(last);
                    block.end = block.end.max(end);
                    block.regions.end = index + 1;
                }
                _ => blocks.push(LineBlock {
                    lines: (first, last),
                    start: buffer.offset_of_line(first),
                    end,
                    regions: index..index + 1,
                }),
            }
        }
        blocks
    }

    /// Whether it is only the empty place after the text's last line ending, which is no line to
    /// move or copy.
    fn is_empty(&self) -> bool {
        self.start == self.end
    }

    fn text<'a>(&self, buffer: &'a Buffer) -> Cow<'a, str> {
        buffer.slice_to_cow(self.start..self.end)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditType {
    InsertChars,
    Delete,
    DeleteSelection,
    InsertNewline,
    Cut,
    Paste,
    Indent,
    Outdent,
    ToggleComment,
    MoveLine,
    Completion,
    DeleteWord,
    DeleteToBeginningOfLine,
    DeleteToEndOfLine,
    DeleteToEndOfLineAndInsert,
    MotionDelete,
    NormalizeLineEndings,
    Undo,
    Redo,
    Other,
}

impl EditType {
    /// Checks whether a new undo group should be created between two edits.
    pub fn breaks_undo_group(self, previous: EditType) -> bool {
        !((self == EditType::InsertChars || self == EditType::Delete) && self == previous)
    }
}

pub struct EditConf<'a> {
    pub comment_token: &'a str,
    pub modal: bool,
    pub smart_tab: bool,
    pub keep_indent: bool,
    pub auto_indent: bool,
}

/// Where `region` is after `delta`, which types `len` bytes over each of the regions `from` it on.
/// Those typed over the ones that touch are at one place to the delta.
fn typed_at(region: SelRegion, from: &[SelRegion], delta: &RopeDelta, len: usize) -> SelRegion {
    let behind = from
        .windows(2)
        .take_while(|pair| pair[0].max() == pair[1].min())
        .count();
    let region = region.apply_delta(delta, true, InsertDrift::Default);
    SelRegion {
        start: region.start - behind * len,
        end: region.end - behind * len,
        ..region
    }
}

pub struct Action {}

impl Action {
    pub fn insert(
        cursor: &mut Cursor,
        buffer: &mut Buffer,
        s: &str,
        prev_unmatched: &dyn Fn(&Buffer, char, usize) -> Option<usize>,
        auto_closing_matching_pairs: bool,
        auto_surround: bool,
    ) -> Vec<(Rope, RopeDelta, InvalLines)> {
        buffer.begin_edit_at(cursor);
        let mut deltas = Vec::new();
        if let CursorMode::Insert(selection) = &cursor.mode {
            if s.chars().count() != 1 {
                let (text, delta, inval_lines) =
                    buffer.edit([(selection, s)], EditType::InsertChars);
                let regions = selection.regions();
                let len = delta.inserts_len() / regions.len().max(1);
                let mut left = Selection::new();
                for idx in 0..regions.len() {
                    left.add_region(typed_at(regions[idx], &regions[idx..], &delta, len));
                }
                deltas.push((text, delta, inval_lines));
                buffer.set_cursor_before(cursor.mode.clone());
                buffer.set_cursor_after(CursorMode::Insert(left.clone()));
                cursor.mode = CursorMode::Insert(left);
            } else {
                let c = s.chars().next().unwrap();
                let matching_pair_type = matching_pair_direction(c);

                // The main edit operations
                let mut edits = vec![];

                // "Late edits" - characters to be inserted after particular regions
                let mut edits_after = vec![];
                // The regions that a pair goes around.
                let mut surrounded = vec![];

                let before = selection.clone();
                let before = before.regions();
                let mut selection = selection.clone();
                for (idx, region) in selection.regions_mut().iter_mut().enumerate() {
                    let offset = region.max();
                    // What is next to the region once `c` is typed over the others.
                    let touches = before.get(idx + 1).is_some_and(|next| next.min() == offset);
                    let cursor_char = match touches {
                        true => Some(c),
                        false => buffer.char_at_offset(offset),
                    };
                    let start = region.min();
                    let prev_offset = buffer.move_left(start, Mode::Normal, 1);
                    let prev_cursor_char = if idx > 0 && before[idx - 1].max() == start {
                        Some(c)
                    } else if prev_offset < start {
                        buffer.char_at_offset(prev_offset)
                    } else {
                        None
                    };

                    // when text is selected, and [,{,(,'," is inserted
                    // wrap the text with that char and its corresponding closing pair
                    if region.start != region.end
                        && auto_surround
                        && (matching_pair_type == Some(true) || c == '"' || c == '\'' || c == '`')
                    {
                        edits.push((Selection::imaginary_caret(region.min()), c.to_string()));
                        surrounded.push(idx);
                        edits_after.push((
                            idx,
                            match c {
                                '"' => '"',
                                '\'' => '\'',
                                '`' => '`',
                                _ => matching_char(c).unwrap(),
                            },
                        ));
                        continue;
                    }

                    if auto_closing_matching_pairs {
                        let is_caret = region.is_caret();
                        if is_caret && (c == '"' || c == '\'' || c == '`') && cursor_char == Some(c)
                        {
                            // Skip the closing character
                            let new_offset = buffer.next_grapheme_offset(offset, 1, buffer.len());

                            *region = SelRegion::caret(new_offset, CursorAffinity::Backward);
                            continue;
                        }

                        if matching_pair_type == Some(false) {
                            if is_caret && cursor_char == Some(c) {
                                // Skip the closing character
                                let new_offset =
                                    buffer.next_grapheme_offset(offset, 1, buffer.len());

                                *region = SelRegion::caret(new_offset, CursorAffinity::Backward);
                                continue;
                            }

                            let line = buffer.line_of_offset(start);
                            let line_start = buffer.offset_of_line(line);
                            let is_first = idx == 0 || before[idx - 1].max() < line_start;
                            if is_first && buffer.slice_to_cow(line_start..start).trim() == "" {
                                let opening_character = matching_char(c).unwrap();
                                if let Some(previous_offset) =
                                    prev_unmatched(buffer, opening_character, start)
                                {
                                    // Auto-indent closing character to the same level as the opening.
                                    let previous_line = buffer.line_of_offset(previous_offset);
                                    let line_indent = buffer.indent_on_line(previous_line);

                                    let current_selection = Selection::region(
                                        line_start,
                                        offset,
                                        CursorAffinity::Backward,
                                    );

                                    edits.push((current_selection, format!("{line_indent}{c}")));
                                    continue;
                                }
                            }
                        }

                        if matching_pair_type == Some(true) || c == '"' || c == '\'' || c == '`' {
                            // Create a late edit to insert the closing pair, if allowed.
                            let is_whitespace_or_punct = cursor_char
                                .map(|c| {
                                    let prop = get_char_property(c);
                                    prop == CharClassification::Lf
                                        || prop == CharClassification::Cr
                                        || prop == CharClassification::Space
                                        || prop == CharClassification::Punctuation
                                })
                                .unwrap_or(true);

                            let should_insert_pair = match c {
                                // The text that was selected can have its closing one already.
                                '"' | '\'' | '`' => {
                                    (touches || cursor_char != Some(c))
                                        && is_whitespace_or_punct
                                        && prev_cursor_char
                                            .map(|c| {
                                                let prop = get_char_property(c);
                                                prop == CharClassification::Lf
                                                    || prop == CharClassification::Cr
                                                    || prop == CharClassification::Space
                                                    || prop == CharClassification::Punctuation
                                            })
                                            .unwrap_or(true)
                                }
                                _ => is_whitespace_or_punct,
                            };

                            if should_insert_pair {
                                let insert_after = match c {
                                    '"' => '"',
                                    '\'' => '\'',
                                    '`' => '`',
                                    _ => matching_char(c).unwrap(),
                                };
                                edits_after.push((idx, insert_after));
                            }
                        };
                    }

                    let current_selection = Selection::imaginary_region(region.start, region.end);

                    edits.push((current_selection, c.to_string()));
                }

                // Apply edits to current selection
                let edits = edits
                    .iter()
                    .map(|(selection, content)| (selection, content.as_str()))
                    .collect::<Vec<_>>();

                let (text, delta, inval_lines) = buffer.edit(&edits, EditType::InsertChars);

                buffer.set_cursor_before(cursor.mode.clone());

                // Each region on its own: two that meet are one in a selection, and the late edits
                // tell the regions by their number.
                let mut regions: Vec<SelRegion> = selection
                    .regions()
                    .iter()
                    .enumerate()
                    .map(|(idx, region)| {
                        // What goes around a region, and at its edges around another, is outside.
                        match surrounded.binary_search(&idx).is_ok() {
                            true => region.apply_delta(&delta, true, InsertDrift::Outside),
                            false => typed_at(*region, &before[idx..], &delta, c.len_utf8()),
                        }
                    })
                    .collect();
                deltas.push((text, delta, inval_lines));

                // Apply late edits
                if !edits_after.is_empty() {
                    let edits = edits_after
                        .iter()
                        .map(|(idx, content)| {
                            let place = Selection::imaginary_caret(regions[*idx].max());
                            (place, content.to_string())
                        })
                        .collect::<Vec<_>>();
                    let edits = edits
                        .iter()
                        .map(|(selection, content)| (selection, content.as_str()))
                        .collect::<Vec<_>>();
                    let (text, delta, inval_lines) = buffer.edit(&edits, EditType::InsertChars);
                    for region in &mut regions {
                        *region = region.apply_delta(&delta, false, InsertDrift::Outside);
                    }
                    deltas.push((text, delta, inval_lines));
                }

                let mut selection = Selection::new();
                for region in regions {
                    selection.add_region(SelRegion {
                        affinity: CursorAffinity::Backward,
                        ..region
                    });
                }
                buffer.set_cursor_after(CursorMode::Insert(selection.clone()));

                cursor.mode = CursorMode::Insert(selection);
            }
        }
        deltas
    }

    fn toggle_visual(cursor: &mut Cursor, visual_mode: VisualMode, modal: bool) {
        if !modal {
            return;
        }

        match &cursor.mode {
            CursorMode::Visual {
                start,
                end,
                mode,
                affinity,
            } => {
                if mode != &visual_mode {
                    cursor.mode = CursorMode::Visual {
                        start: *start,
                        end: *end,
                        mode: visual_mode,
                        affinity: *affinity,
                    };
                } else {
                    let affinity = cursor.affinity();
                    cursor.mode = CursorMode::Normal {
                        offset: *end,
                        affinity,
                    };
                };
            }
            _ => {
                let offset = cursor.offset();
                let affinity = cursor.affinity();
                cursor.mode = CursorMode::Visual {
                    start: offset,
                    end: offset,
                    mode: visual_mode,
                    affinity,
                };
            }
        }
    }

    fn insert_new_line(
        buffer: &mut Buffer,
        cursor: &mut Cursor,
        selection: Selection,
        keep_indent: bool,
        auto_indent: bool,
    ) -> Vec<(Rope, RopeDelta, InvalLines)> {
        let mut edits = Vec::with_capacity(selection.regions().len());
        let mut extra_edits = Vec::new();
        let mut shift = 0i32;
        let line_ending = buffer.line_ending().get_chars();
        for region in selection.regions() {
            let offset = region.max();
            let line = buffer.line_of_offset(offset);
            let line_start = buffer.offset_of_line(line);
            let line_end = buffer.line_end_offset(line, true);
            let line_indent = buffer.indent_on_line(line);
            let first_half = buffer.slice_to_cow(line_start..offset);
            let second_half = buffer.slice_to_cow(offset..line_end);
            let second_half_trim = second_half.trim();

            // TODO: this could be done with 1 string
            let new_line_content = {
                let indent_storage;
                let indent = if auto_indent && has_unmatched_pair(&first_half) {
                    indent_storage = format!("{}{}", line_indent, buffer.indent_unit());
                    &indent_storage
                } else if keep_indent
                    && (second_half_trim.is_empty() || !second_half.starts_with(&line_indent))
                {
                    &line_indent
                } else {
                    indent_storage = String::new();
                    &indent_storage
                };
                format!("{line_ending}{indent}")
            };

            let selection = Selection::imaginary_region(region.min(), region.max());

            shift -= (region.max() - region.min()) as i32;
            shift += new_line_content.len() as i32;

            edits.push((selection, new_line_content));

            if let Some(c) = first_half.chars().rev().find(|&c| c != ' ')
                && let Some(true) = matching_pair_direction(c)
                && let Some(c) = matching_char(c)
                && second_half_trim.starts_with(c)
            {
                let selection = Selection::imaginary_caret((region.max() as i32 + shift) as usize);
                let content = format!("{line_ending}{line_indent}",);
                extra_edits.push((selection, content));
            }
        }

        let edits = edits
            .iter()
            .map(|(selection, s)| (selection, s.as_str()))
            .collect::<Vec<_>>();
        let (text, delta, inval_lines) = buffer.edit(&edits, EditType::InsertNewline);
        let mut selection = selection.apply_delta(&delta, true, InsertDrift::Default);

        let mut deltas = vec![(text, delta, inval_lines)];

        if !extra_edits.is_empty() {
            let edits = extra_edits
                .iter()
                .map(|(selection, s)| (selection, s.as_str()))
                .collect::<Vec<_>>();
            let (text, delta, inval_lines) = buffer.edit(&edits, EditType::InsertNewline);
            selection = selection.apply_delta(&delta, false, InsertDrift::Default);
            deltas.push((text, delta, inval_lines));
        }

        cursor.mode = CursorMode::Insert(selection);

        deltas
    }

    pub fn execute_motion_mode(
        cursor: &mut Cursor,
        buffer: &mut Buffer,
        motion_mode: MotionMode,
        range: Range<usize>,
        is_vertical: bool,
        register: &mut Register,
    ) -> Vec<(Rope, RopeDelta, InvalLines)> {
        let mut deltas = Vec::new();
        match motion_mode {
            MotionMode::Delete { .. } => {
                let range = format_start_end(buffer, range, is_vertical, false, 1);
                register.add(
                    RegisterKind::Delete,
                    RegisterData {
                        content: buffer.slice_to_cow(range.clone()).to_string(),
                        mode: if is_vertical {
                            VisualMode::Linewise
                        } else {
                            VisualMode::Normal
                        },
                    },
                );
                let selection = Selection::region(range.start, range.end, CursorAffinity::Forward);
                let (text, delta, inval_lines) =
                    buffer.edit([(&selection, "")], EditType::MotionDelete);
                cursor.apply_delta(&delta);
                deltas.push((text, delta, inval_lines));
            }
            MotionMode::Yank { .. } => {
                let range = format_start_end(buffer, range, is_vertical, false, 1);
                register.add(
                    RegisterKind::Yank,
                    RegisterData {
                        content: buffer.slice_to_cow(range).to_string(),
                        mode: if is_vertical {
                            VisualMode::Linewise
                        } else {
                            VisualMode::Normal
                        },
                    },
                );
            }
            MotionMode::Indent => {
                let selection = Selection::region(range.start, range.end, CursorAffinity::Backward);
                let (text, delta, inval_lines) = Self::do_indent(buffer, selection);
                deltas.push((text, delta, inval_lines));
            }
            MotionMode::Outdent => {
                let selection = Selection::region(range.start, range.end, CursorAffinity::Forward);
                let (text, delta, inval_lines) = Self::do_outdent(buffer, selection);
                deltas.push((text, delta, inval_lines));
            }
        }
        deltas
    }

    /// Compute the result of pasting `content` into `selection`.
    /// If the number of lines to be pasted is divisible by the number of [`SelRegion`]s in
    /// `selection`, partition the content to be pasted into groups of equal numbers of lines and
    /// paste one group at each [`SelRegion`].
    /// The way lines are counted and `content` is partitioned depends on `mode`.
    fn compute_paste_edit(
        buffer: &mut Buffer,
        selection: &Selection,
        content: &str,
        mode: VisualMode,
    ) -> (Rope, RopeDelta, InvalLines) {
        if selection.len() > 1 {
            let line_ends: Vec<_> = content.match_indices('\n').map(|(idx, _)| idx).collect();

            match mode {
                // Consider lines to be separated by the line terminator.
                // The number of lines == number of line terminators + 1.
                // The final line in each group does not include the line terminator.
                VisualMode::Normal if (line_ends.len() + 1) % selection.len() == 0 => {
                    let lines_per_group = (line_ends.len() + 1) / selection.len();
                    let mut start_idx = 0;
                    let last_line_start = line_ends
                        .len()
                        .checked_sub(lines_per_group)
                        .and_then(|line_idx| line_ends.get(line_idx))
                        .map(|line_end| line_end + 1)
                        .unwrap_or(0);

                    let groups = line_ends
                        .iter()
                        .skip(lines_per_group - 1)
                        .step_by(lines_per_group)
                        .map(|&end_idx| {
                            let group = &content[start_idx..end_idx];
                            let group = group.strip_suffix('\r').unwrap_or(group);
                            start_idx = end_idx + 1;

                            group
                        })
                        .chain(iter::once(&content[last_line_start..]));

                    let edits = selection
                        .regions()
                        .iter()
                        .copied()
                        .map(Selection::sel_region)
                        .zip(groups);

                    buffer.edit(edits, EditType::Paste)
                }
                // Consider lines to be terminated by the line terminator.
                // The number of lines == number of line terminators.
                // The final line in each group includes the line terminator.
                VisualMode::Linewise | VisualMode::Blockwise
                    if !line_ends.is_empty() && line_ends.len() % selection.len() == 0 =>
                {
                    let lines_per_group = line_ends.len() / selection.len();
                    let mut start_idx = 0;

                    let groups = line_ends
                        .iter()
                        .skip(lines_per_group - 1)
                        .step_by(lines_per_group)
                        .map(|&end_idx| {
                            let group = &content[start_idx..=end_idx];
                            start_idx = end_idx + 1;

                            group
                        });

                    let edits = selection
                        .regions()
                        .iter()
                        .copied()
                        .map(Selection::sel_region)
                        .zip(groups);

                    buffer.edit(edits, EditType::Paste)
                }
                _ => buffer.edit([(&selection, content)], EditType::Paste),
            }
        } else {
            buffer.edit([(&selection, content)], EditType::Paste)
        }
    }

    pub fn do_paste(
        cursor: &mut Cursor,
        buffer: &mut Buffer,
        data: &RegisterData,
    ) -> Vec<(Rope, RopeDelta, InvalLines)> {
        let mut deltas = Vec::new();
        match data.mode {
            VisualMode::Normal => {
                let selection = match cursor.mode {
                    CursorMode::Normal { offset, affinity } => {
                        let line_end = buffer.offset_line_end(offset, true);
                        let offset = buffer.next_grapheme_offset(offset, 1, line_end);
                        Selection::caret(offset, affinity)
                    }
                    CursorMode::Insert { .. } | CursorMode::Visual { .. } => {
                        cursor.edit_selection(buffer)
                    }
                };
                let after = cursor.is_insert() || !data.content.contains('\n');
                let (text, delta, inval_lines) =
                    Self::compute_paste_edit(buffer, &selection, &data.content, data.mode);
                let selection = selection.apply_delta(&delta, after, InsertDrift::Default);
                deltas.push((text, delta, inval_lines));
                if !after {
                    cursor.update_selection(buffer, selection);
                } else {
                    match cursor.mode {
                        CursorMode::Normal { .. } | CursorMode::Visual { .. } => {
                            let offset = buffer.prev_grapheme_offset(selection.min_offset(), 1, 0);
                            cursor.mode = CursorMode::Normal {
                                offset,
                                affinity: selection.get_cursor_affinity(),
                            };
                        }
                        CursorMode::Insert { .. } => {
                            cursor.mode = CursorMode::Insert(selection);
                        }
                    }
                }
            }
            VisualMode::Linewise | VisualMode::Blockwise => {
                let ending = buffer.line_ending().get_chars();
                // Lines put in at `at`, which starts a line, or ends a last one with no ending.
                // Then the ending goes before them, and `skip` is its length.
                let lines_at = |at: usize| {
                    if buffer.is_empty() {
                        (data.content.clone(), 0)
                    } else if at < buffer.len()
                        || buffer.line_content(buffer.last_line()).is_empty()
                    {
                        (with_ending(&data.content, ending), 0)
                    } else {
                        let content = format!("{ending}{}", without_ending(&data.content));
                        (content, ending.len())
                    }
                };
                let (selection, content, skip) = match &cursor.mode {
                    CursorMode::Normal { offset, .. } => {
                        let line = buffer.line_of_offset(*offset);
                        let offset = buffer.offset_of_line(line + 1);
                        let (content, skip) = lines_at(offset);
                        (
                            Selection::caret(offset, CursorAffinity::Backward),
                            content,
                            skip,
                        )
                    }
                    CursorMode::Insert(selection) => {
                        let mut selection = selection.clone();
                        let mut had_caret = false;
                        // Where the last selection over more than one line ends.
                        let mut over_lines_to = 0;
                        for region in selection.regions_mut() {
                            if region.is_caret() {
                                had_caret = true;
                                let line = buffer.line_of_offset(region.start);
                                let at = buffer.offset_of_line(line).max(over_lines_to);
                                region.start = at;
                                region.end = at;
                            } else if buffer.line_of_offset(region.min())
                                < buffer.line_of_offset(region.max())
                            {
                                over_lines_to = region.max();
                            }
                        }
                        // Over a selection the lines go in as plain text.
                        let as_given = buffer.is_empty() || !had_caret;
                        let content = match as_given {
                            true => data.content.clone(),
                            false => with_ending(&data.content, ending),
                        };
                        (selection, content, 0)
                    }
                    CursorMode::Visual { mode, .. } => {
                        let selection = cursor.edit_selection(buffer);
                        let to_end = selection.max_offset() == buffer.len();
                        let ends = buffer.line_content(buffer.last_line()).is_empty();
                        let lines = match to_end && !ends {
                            true => without_ending(&data.content).to_string(),
                            false => with_ending(&data.content, ending),
                        };
                        match mode {
                            _ if buffer.is_empty() => (selection, data.content.clone(), 0),
                            VisualMode::Linewise => (selection, lines, 0),
                            _ => (selection, format!("{ending}{lines}"), ending.len()),
                        }
                    }
                };
                let (text, delta, inval_lines) =
                    Self::compute_paste_edit(buffer, &selection, &content, data.mode);
                let selection =
                    selection.apply_delta(&delta, cursor.is_insert(), InsertDrift::Default);
                deltas.push((text, delta, inval_lines));
                match cursor.mode {
                    CursorMode::Normal { .. } | CursorMode::Visual { .. } => {
                        let line = buffer.line_of_offset(selection.min_offset() + skip);
                        let offset = buffer.first_non_blank_character_on_line(line);
                        cursor.mode = CursorMode::Normal {
                            offset,
                            affinity: selection.get_cursor_affinity(),
                        };
                    }
                    CursorMode::Insert(_) => {
                        cursor.mode = CursorMode::Insert(selection);
                    }
                }
            }
        }
        deltas
    }

    fn do_indent(buffer: &mut Buffer, selection: Selection) -> (Rope, RopeDelta, InvalLines) {
        let indent = buffer.indent_unit();
        let mut edits = Vec::new();

        let mut lines = HashSet::new();
        for region in selection.regions() {
            let start_line = buffer.line_of_offset(region.min());
            let mut end_line = buffer.line_of_offset(region.max());
            if end_line > start_line {
                let end_line_start = buffer.offset_of_line(end_line);
                if end_line_start == region.max() {
                    end_line -= 1;
                }
            }
            for line in start_line..=end_line {
                if lines.insert(line) {
                    let line_content = buffer.line_content(line);
                    if line_content == "\n" || line_content == "\r\n" {
                        continue;
                    }
                    let nonblank = buffer.first_non_blank_character_on_line(line);
                    let edit = crate::indent::create_edit(buffer, nonblank, indent);
                    edits.push(edit);
                }
            }
        }

        buffer.edit(&edits, EditType::Indent)
    }

    fn do_outdent(buffer: &mut Buffer, selection: Selection) -> (Rope, RopeDelta, InvalLines) {
        let indent = buffer.indent_unit();
        let mut edits = Vec::new();

        let mut lines = HashSet::new();
        for region in selection.regions() {
            let start_line = buffer.line_of_offset(region.min());
            let mut end_line = buffer.line_of_offset(region.max());
            if end_line > start_line {
                let end_line_start = buffer.offset_of_line(end_line);
                if end_line_start == region.max() {
                    end_line -= 1;
                }
            }
            for line in start_line..=end_line {
                if lines.insert(line) {
                    let line_content = buffer.line_content(line);
                    if line_content == "\n" || line_content == "\r\n" {
                        continue;
                    }
                    let nonblank = buffer.first_non_blank_character_on_line(line);
                    if let Some(edit) = crate::indent::create_outdent(buffer, nonblank, indent) {
                        edits.push(edit);
                    }
                }
            }
        }

        buffer.edit(&edits, EditType::Outdent)
    }

    /// Moves the lines the selection is on past the line above or below them. The line passed is
    /// the one taken out and put back, so whatever stands on the moved lines stays on them.
    fn move_lines(
        cursor: &mut Cursor,
        buffer: &mut Buffer,
        up: bool,
    ) -> Vec<(Rope, RopeDelta, InvalLines)> {
        let CursorMode::Insert(selection) = &mut cursor.mode else {
            return vec![];
        };
        let ending = buffer.line_ending();
        let mut edits = vec![];
        // How far the edits so far move what is after them.
        let (mut inserted, mut deleted) = (0, 0);
        for block in LineBlock::of(selection, buffer, true) {
            let (first, last) = block.lines;
            // What is taken out, where the line passed goes, and what is put there.
            let (taken, at, passed, stop) = if up {
                if first == 0 || block.is_empty() {
                    continue;
                }
                let taken = buffer.offset_of_line(first - 1)..block.start;
                let passed = buffer.line_content(first - 1);
                let passed = if block.text(buffer).ends_with('\n') {
                    passed.into_owned()
                } else {
                    format!("{}{}", ending.get_chars(), without_ending(&passed))
                };
                (taken, block.end, passed, block.end)
            } else {
                let passed = buffer.line_content(last + 1);
                if passed.is_empty() {
                    continue;
                }
                let next_end = buffer.offset_of_line(last + 2);
                let start = if passed.ends_with('\n') {
                    block.end
                } else {
                    block.start + without_ending(&block.text(buffer)).len()
                };
                let passed = with_ending(&passed, ending.get_chars());
                (start..next_end, block.start, passed, start)
            };
            let passed = normalized(&passed, ending);
            if up {
                deleted += taken.len();
            } else {
                inserted += passed.len();
            }
            for region in &mut selection.regions_mut()[block.regions] {
                region.start = region.start.min(stop) + inserted - deleted;
                region.end = region.end.min(stop) + inserted - deleted;
            }
            if up {
                inserted += passed.len();
            } else {
                deleted += taken.len();
            }
            edits.push((taken, String::new()));
            edits.push((at..at, passed));
        }
        if edits.is_empty() {
            return vec![];
        }
        let edits: Vec<_> = edits
            .iter()
            .map(|(range, text)| {
                let range = Selection::region(range.start, range.end, CursorAffinity::Backward);
                (range, text.as_str())
            })
            .collect();
        vec![buffer.edit(&edits, EditType::MoveLine)]
    }

    fn duplicate_line(
        cursor: &mut Cursor,
        buffer: &mut Buffer,
        direction: DuplicateDirection,
    ) -> Vec<(Rope, RopeDelta, InvalLines)> {
        // TODO other modes
        let selection = match cursor.mode {
            CursorMode::Insert(ref mut sel) => sel,
            _ => return vec![],
        };

        let ending = buffer.line_ending().get_chars();
        let blocks = LineBlock::of(selection, buffer, false);
        let mut inserted = 0;
        let mut edits = vec![];
        for block in blocks {
            let empty = block.is_empty();
            let content = block.text(buffer);
            let (at, copy) = match direction {
                DuplicateDirection::Up if !content.ends_with('\n') => {
                    (block.end, format!("{ending}{content}"))
                }
                DuplicateDirection::Up => (block.end, content.into_owned()),
                DuplicateDirection::Down => (block.start, with_ending(&content, ending)),
            };
            let copy = match empty {
                true => String::new(),
                false => normalized(&copy, buffer.line_ending()),
            };
            let shift = match direction {
                DuplicateDirection::Up => inserted,
                DuplicateDirection::Down => inserted + copy.len(),
            };
            for region in &mut selection.regions_mut()[block.regions] {
                region.start += shift;
                region.end += shift;
            }
            inserted += copy.len();
            if !empty {
                edits.push((Selection::caret(at, CursorAffinity::Backward), copy));
            }
        }
        if edits.is_empty() {
            return vec![];
        }

        let edits = edits
            .iter()
            .map(|(sel, content)| (sel, content.as_str()))
            .collect::<Vec<_>>();

        let (text, delta, inval_lines) = buffer.edit(&edits, EditType::InsertChars);

        vec![(text, delta, inval_lines)]
    }

    #[allow(clippy::too_many_arguments)]
    pub fn do_edit<T: Clipboard>(
        cursor: &mut Cursor,
        buffer: &mut Buffer,
        cmd: &EditCommand,
        clipboard: &mut T,
        register: &mut Register,
        EditConf {
            comment_token,
            modal,
            smart_tab,
            keep_indent,
            auto_indent,
        }: EditConf,
    ) -> Vec<(Rope, RopeDelta, InvalLines)> {
        use crate::command::EditCommand::*;
        buffer.begin_edit_at(cursor);
        let linewise = matches!(
            cursor.mode,
            CursorMode::Visual {
                mode: VisualMode::Linewise,
                ..
            }
        );
        match cmd {
            MoveLineUp => Self::move_lines(cursor, buffer, true),
            MoveLineDown => Self::move_lines(cursor, buffer, false),
            InsertNewLine => match cursor.mode.clone() {
                CursorMode::Normal { offset, .. } => Self::insert_new_line(
                    buffer,
                    cursor,
                    Selection::imaginary_caret(offset),
                    keep_indent,
                    auto_indent,
                ),
                CursorMode::Insert(selection) => {
                    Self::insert_new_line(buffer, cursor, selection, keep_indent, auto_indent)
                }
                CursorMode::Visual { .. } => {
                    vec![]
                }
            },
            InsertTab => {
                let mut deltas = Vec::new();
                if let CursorMode::Insert(selection) = &cursor.mode {
                    if smart_tab {
                        let indent = buffer.indent_unit();
                        let mut edits = Vec::new();

                        for region in selection.regions() {
                            if region.is_caret() {
                                edits.push(crate::indent::create_edit(buffer, region.start, indent))
                            } else {
                                let start_line = buffer.line_of_offset(region.min());
                                let end_line = buffer.line_of_offset(region.max());
                                for line in start_line..=end_line {
                                    let offset = buffer.first_non_blank_character_on_line(line);
                                    edits.push(crate::indent::create_edit(buffer, offset, indent))
                                }
                            }
                        }

                        let (text, delta, inval_lines) = buffer.edit(&edits, EditType::InsertChars);
                        let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                        deltas.push((text, delta, inval_lines));
                        cursor.mode = CursorMode::Insert(selection);
                    } else {
                        let (text, delta, inval_lines) =
                            buffer.edit([(&selection, "\t")], EditType::InsertChars);
                        let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                        deltas.push((text, delta, inval_lines));
                        cursor.mode = CursorMode::Insert(selection);
                    }
                }
                deltas
            }
            IndentLine => {
                let selection = cursor.edit_selection(buffer);
                let (text, delta, inval_lines) = Self::do_indent(buffer, selection);
                cursor.apply_delta(&delta);
                vec![(text, delta, inval_lines)]
            }
            JoinLines => {
                let offset = cursor.offset();
                let (line, _col) = buffer.offset_to_line_col(offset);
                if line < buffer.last_line() {
                    let start = buffer.line_end_offset(line, true);
                    let end = buffer.first_non_blank_character_on_line(line + 1);
                    let (text, delta, inval_lines) = buffer.edit(
                        [(&Selection::imaginary_region(start, end), " ")],
                        EditType::Other,
                    );
                    cursor.transform(&delta, false);
                    vec![(text, delta, inval_lines)]
                } else {
                    vec![]
                }
            }
            OutdentLine => {
                let selection = cursor.edit_selection(buffer);
                let (text, delta, inval_lines) = Self::do_outdent(buffer, selection);
                cursor.apply_delta(&delta);
                vec![(text, delta, inval_lines)]
            }
            ToggleLineComment => {
                let mut lines = HashSet::new();
                let selection = cursor.edit_selection(buffer);
                let mut had_comment = true;
                let mut smallest_indent = usize::MAX;
                for region in selection.regions() {
                    let mut line = buffer.line_of_offset(region.min());
                    let end_line = buffer.line_of_offset(region.max());
                    let end_line_offset = buffer.offset_of_line(end_line);
                    let end = if end_line > line && region.max() == end_line_offset {
                        end_line_offset
                    } else {
                        buffer.offset_of_line(end_line + 1)
                    };
                    let start = buffer.offset_of_line(line);
                    for content in buffer.text().lines(start..end) {
                        let trimmed_content = content.trim_start();
                        if trimmed_content.is_empty() {
                            line += 1;
                            continue;
                        }
                        let indent = content.len() - trimmed_content.len();
                        if indent < smallest_indent {
                            smallest_indent = indent;
                        }
                        if !trimmed_content.starts_with(comment_token) {
                            had_comment = false;
                            lines.insert((line, indent, 0));
                        } else {
                            let had_space_after_comment =
                                trimmed_content.chars().nth(comment_token.len()) == Some(' ');
                            lines.insert((
                                line,
                                indent,
                                comment_token.len() + usize::from(had_space_after_comment),
                            ));
                        }
                        line += 1;
                    }
                }

                let (text, delta, inval_lines) = if had_comment {
                    let mut selection = Selection::new();
                    for (line, indent, len) in lines.iter() {
                        let start = buffer.offset_of_line(*line) + indent;
                        selection.add_region(SelRegion::imaginary_region(start, start + len))
                    }
                    buffer.edit([(&selection, "")], EditType::ToggleComment)
                } else {
                    let mut selection = Selection::new();
                    for (line, _, _) in lines.iter() {
                        let start = buffer.offset_of_line(*line) + smallest_indent;
                        // Lines can be indented with characters of unlike lengths.
                        let start = buffer.text().at_or_prev_codepoint_boundary(start);
                        let start = start.unwrap_or_default();
                        selection.add_region(SelRegion::imaginary_caret(start))
                    }
                    buffer.edit(
                        [(&selection, format!("{comment_token} ").as_str())],
                        EditType::ToggleComment,
                    )
                };
                cursor.apply_delta(&delta);
                vec![(text, delta, inval_lines)]
            }
            Undo => {
                if let Some((text, delta, inval_lines, cursor_mode)) = buffer.do_undo() {
                    apply_undo_redo(cursor, buffer, modal, text, delta, inval_lines, cursor_mode)
                } else {
                    vec![]
                }
            }
            Redo => {
                if let Some((text, delta, inval_lines, cursor_mode)) = buffer.do_redo() {
                    apply_undo_redo(cursor, buffer, modal, text, delta, inval_lines, cursor_mode)
                } else {
                    vec![]
                }
            }
            ClipboardCopy => {
                let data = cursor.yank(buffer);
                if !data.content.is_empty() {
                    clipboard.put_string(data.content);
                }

                match &cursor.mode {
                    CursorMode::Visual { start, end, .. } => {
                        let offset = *start.min(end);
                        let offset = buffer.offset_line_end(offset, false).min(offset);
                        cursor.mode = CursorMode::Normal {
                            offset,
                            affinity: CursorAffinity::Forward,
                        };
                    }
                    CursorMode::Normal { .. } | CursorMode::Insert(_) => {}
                }
                vec![]
            }
            ClipboardCut => {
                let data = cursor.yank(buffer);
                if !data.content.is_empty() {
                    clipboard.put_string(data.content);
                }

                let selection = match &cursor.mode {
                    CursorMode::Insert(selection) => selection.with_whole_lines(buffer),
                    _ => cursor.edit_selection(buffer),
                };

                let (text, delta, inval_lines) = buffer.edit([(&selection, "")], EditType::Cut);
                let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                cursor.update_selection(buffer, selection);
                vec![(text, delta, inval_lines)]
            }
            ClipboardPaste => {
                if let Some(s) = clipboard.get_string() {
                    let mode = if s.ends_with('\n') {
                        VisualMode::Linewise
                    } else {
                        VisualMode::Normal
                    };
                    let data = RegisterData { content: s, mode };
                    Self::do_paste(cursor, buffer, &data)
                } else {
                    vec![]
                }
            }
            Yank => {
                match &cursor.mode {
                    CursorMode::Visual { start, end, .. } => {
                        let data = cursor.yank(buffer);
                        register.add_yank(data);

                        let offset = *start.min(end);
                        let offset = buffer.offset_line_end(offset, false).min(offset);
                        cursor.mode = CursorMode::Normal {
                            offset,
                            affinity: CursorAffinity::Forward,
                        };
                    }
                    CursorMode::Normal { .. } => {}
                    CursorMode::Insert(_) => {}
                }
                vec![]
            }
            Paste => {
                let data = register.unnamed.clone();
                Self::do_paste(cursor, buffer, &data)
            }
            PasteBefore => {
                let offset = cursor.offset();
                let line = buffer.line_of_offset(offset);
                let data = register.unnamed.clone();
                let mut local_cursor =
                    Cursor::new(CursorMode::Insert(Selection::new()), None, None);
                local_cursor.set_offset(offset, CursorAffinity::Forward, false, false);
                let deltas = Self::do_paste(&mut local_cursor, buffer, &data);
                for (_, delta, _) in &deltas {
                    cursor.apply_delta(delta);
                }
                if let CursorMode::Normal { offset: at, .. } = &mut cursor.mode {
                    // Where a paste after the cursor leaves it.
                    *at = if data.mode != VisualMode::Normal {
                        buffer.first_non_blank_character_on_line(line)
                    } else if data.content.contains('\n') {
                        offset
                    } else {
                        buffer.prev_grapheme_offset(local_cursor.offset(), 1, offset)
                    };
                }
                deltas
            }
            NewLineAbove => {
                let offset = cursor.offset();
                let line = buffer.line_of_offset(offset);
                let offset = if line > 0 {
                    buffer.line_end_offset(line - 1, true)
                } else {
                    buffer.first_non_blank_character_on_line(line)
                };
                let delta = Self::insert_new_line(
                    buffer,
                    cursor,
                    Selection::imaginary_caret(offset),
                    keep_indent,
                    auto_indent,
                );
                if line == 0 {
                    cursor.mode =
                        CursorMode::Insert(Selection::caret(offset, CursorAffinity::Backward));
                }
                delta
            }
            NewLineBelow => {
                let offset = cursor.offset();
                let offset = buffer.offset_line_end(offset, true);
                Self::insert_new_line(
                    buffer,
                    cursor,
                    Selection::imaginary_caret(offset),
                    keep_indent,
                    auto_indent,
                )
            }
            DeleteBackward => {
                let (selection, edit_type) = match cursor.mode {
                    CursorMode::Normal { .. } => (cursor.edit_selection(buffer), EditType::Delete),
                    CursorMode::Visual { .. } => {
                        (cursor.edit_selection(buffer), EditType::DeleteSelection)
                    }
                    CursorMode::Insert(_) => {
                        let selection = cursor.edit_selection(buffer);
                        let edit_type = if selection.is_caret() {
                            EditType::Delete
                        } else {
                            EditType::DeleteSelection
                        };
                        let indent = buffer.indent_unit();
                        let mut new_selection = Selection::new();
                        for region in selection.regions() {
                            let new_region = if region.is_caret() {
                                if indent.starts_with('\t') {
                                    let new_end = buffer.move_left(region.end, Mode::Insert, 1);
                                    SelRegion::new(region.start, new_end, region.affinity, None)
                                } else {
                                    let line = buffer.line_of_offset(region.start);
                                    let nonblank = buffer.first_non_blank_character_on_line(line);
                                    let (_, col) = buffer.offset_to_line_col(region.start);
                                    let count = if region.start <= nonblank && col > 0 {
                                        let r = col % indent.len();
                                        if r == 0 { indent.len() } else { r }
                                    } else {
                                        1
                                    };
                                    let new_end = buffer.move_left(region.end, Mode::Insert, count);
                                    SelRegion::new(region.start, new_end, region.affinity, None)
                                }
                            } else {
                                *region
                            };
                            new_selection.add_region(new_region);
                        }

                        let mut selection = new_selection;
                        if selection.regions().len() == 1 {
                            let delete_str = buffer
                                .slice_to_cow(selection.min_offset()..selection.max_offset())
                                .to_string();
                            if str_is_pair_left(&delete_str)
                                || delete_str == "\""
                                || delete_str == "'"
                                || delete_str == "`"
                            {
                                let matching_char = match delete_str.as_str() {
                                    "\"" => Some('"'),
                                    "'" => Some('\''),
                                    "`" => Some('`'),
                                    _ => str_matching_pair(&delete_str),
                                };
                                if let Some(c) = matching_char {
                                    let offset = selection.max_offset();
                                    let line = buffer.line_of_offset(offset);
                                    let line_end = buffer.line_end_offset(line, true);
                                    let content = buffer.slice_to_cow(offset..line_end).to_string();
                                    if content.trim().starts_with(&c.to_string()) {
                                        let index = content.match_indices(c).next().unwrap().0;
                                        let affinity = selection.get_cursor_affinity();
                                        selection = Selection::region(
                                            selection.min_offset(),
                                            offset + index + 1,
                                            affinity,
                                        );
                                    }
                                }
                            }
                        }
                        (selection, edit_type)
                    }
                };
                let (text, delta, inval_lines) = buffer.edit([(&selection, "")], edit_type);
                let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                cursor.update_selection(buffer, selection);
                vec![(text, delta, inval_lines)]
            }
            DeleteForward => {
                let (selection, edit_type) = match cursor.mode {
                    CursorMode::Normal { .. } => (cursor.edit_selection(buffer), EditType::Delete),
                    CursorMode::Visual { .. } => {
                        (cursor.edit_selection(buffer), EditType::DeleteSelection)
                    }
                    CursorMode::Insert(_) => {
                        let selection = cursor.edit_selection(buffer);
                        let edit_type = if selection.is_caret() {
                            EditType::Delete
                        } else {
                            EditType::DeleteSelection
                        };
                        let mut new_selection = Selection::new();
                        for region in selection.regions() {
                            let new_region = if region.is_caret() {
                                let new_end = buffer.move_right(region.end, Mode::Insert, 1);
                                SelRegion::new(region.start, new_end, region.affinity, None)
                            } else {
                                *region
                            };
                            new_selection.add_region(new_region);
                        }
                        (new_selection, edit_type)
                    }
                };
                let (text, delta, inval_lines) = buffer.edit([(&selection, "")], edit_type);
                let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                cursor.update_selection(buffer, selection);
                vec![(text, delta, inval_lines)]
            }
            DeleteSelection => {
                let selection = match cursor.mode {
                    CursorMode::Normal { .. } => cursor.edit_selection(buffer),
                    CursorMode::Visual { .. } => cursor.edit_selection(buffer),
                    CursorMode::Insert(_) => cursor.edit_selection(buffer),
                };

                if selection.regions().iter().all(|r| r.is_caret()) {
                    return vec![];
                }

                let (text, delta, inval_lines) =
                    buffer.edit([(&selection, "")], EditType::DeleteSelection);
                let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                cursor.update_selection(buffer, selection);
                vec![(text, delta, inval_lines)]
            }
            DeleteLine => {
                let (first, last) = cursor_lines(cursor, buffer);
                let start = buffer.offset_of_line(first);
                let end = buffer.offset_of_line(last + 1);
                let selection = Selection::region(start, end, CursorAffinity::Forward);
                let (text, delta, inval_lines) = buffer.edit([(&selection, "")], EditType::Delete);
                let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                cursor.mode = CursorMode::Insert(selection);
                vec![(text, delta, inval_lines)]
            }
            DeleteWordForward => {
                let selection = match cursor.mode {
                    CursorMode::Normal { .. } | CursorMode::Visual { .. } => {
                        cursor.edit_selection(buffer)
                    }
                    CursorMode::Insert(_) => {
                        let mut new_selection = Selection::new();
                        let selection = cursor.edit_selection(buffer);

                        for region in selection.regions() {
                            let end = buffer.move_word_forward(region.end);
                            let new_region =
                                SelRegion::new(region.start, end, region.affinity, None);
                            new_selection.add_region(new_region);
                        }

                        new_selection
                    }
                };
                let (text, delta, inval_lines) =
                    buffer.edit([(&selection, "")], EditType::DeleteWord);
                let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                cursor.update_selection(buffer, selection);
                vec![(text, delta, inval_lines)]
            }
            DeleteWordBackward => {
                let selection = match cursor.mode {
                    CursorMode::Normal { .. } | CursorMode::Visual { .. } => {
                        cursor.edit_selection(buffer)
                    }
                    CursorMode::Insert(_) => {
                        let mut new_selection = Selection::new();
                        let selection = cursor.edit_selection(buffer);

                        for region in selection.regions() {
                            let end = buffer.move_word_backward_deletion(region.end);
                            let new_region =
                                SelRegion::new(region.start, end, region.affinity, None);
                            new_selection.add_region(new_region);
                        }

                        new_selection
                    }
                };
                let (text, delta, inval_lines) =
                    buffer.edit([(&selection, "")], EditType::DeleteWord);
                let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                cursor.update_selection(buffer, selection);
                vec![(text, delta, inval_lines)]
            }
            DeleteToBeginningOfLine => {
                let selection = match cursor.mode {
                    CursorMode::Normal { .. } | CursorMode::Visual { .. } => {
                        cursor.edit_selection(buffer)
                    }
                    CursorMode::Insert(_) => {
                        let selection = cursor.edit_selection(buffer);

                        let mut new_selection = Selection::new();
                        for region in selection.regions() {
                            let line = buffer.line_of_offset(region.end);
                            let end = buffer.offset_of_line(line);
                            let new_region =
                                SelRegion::new(region.start, end, region.affinity, None);
                            new_selection.add_region(new_region);
                        }

                        new_selection
                    }
                };
                let (text, delta, inval_lines) =
                    buffer.edit([(&selection, "")], EditType::DeleteToBeginningOfLine);
                let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                cursor.update_selection(buffer, selection);
                vec![(text, delta, inval_lines)]
            }
            DeleteToEndOfLine => {
                let selection = match cursor.mode {
                    CursorMode::Normal { .. } | CursorMode::Visual { .. } => {
                        cursor.edit_selection(buffer)
                    }
                    CursorMode::Insert(_) => {
                        let mut selection = cursor.edit_selection(buffer);

                        let cursor_offset = cursor.offset();
                        let line = buffer.line_of_offset(cursor_offset);
                        let end_of_line_offset = buffer.line_end_offset(line, true);
                        let new_region = SelRegion::new(
                            cursor_offset,
                            end_of_line_offset,
                            CursorAffinity::Backward,
                            None,
                        );
                        selection.add_region(new_region);

                        selection
                    }
                };
                let (text, delta, inval_lines) =
                    buffer.edit([(&selection, "")], EditType::DeleteToEndOfLine);
                let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                cursor.update_selection(buffer, selection);
                vec![(text, delta, inval_lines)]
            }
            DeleteForwardAndInsert if !linewise => {
                let selection = cursor.edit_selection(buffer);
                let (text, delta, inval_lines) = buffer.edit([(&selection, "")], EditType::Delete);
                let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                cursor.mode = CursorMode::Insert(selection);
                vec![(text, delta, inval_lines)]
            }
            DeleteWordAndInsert => {
                let selection = {
                    let mut new_selection = Selection::new();
                    let selection = cursor.edit_selection(buffer);

                    // On an empty line in normal mode there is no word to take.
                    let nothing_there = selection.is_caret() && cursor.is_normal();
                    for region in selection.regions() {
                        let end = match nothing_there {
                            true => region.end,
                            false => buffer.move_word_forward(region.end),
                        };
                        let new_region =
                            SelRegion::new(region.start, end, CursorAffinity::Backward, None);
                        new_selection.add_region(new_region);
                    }

                    new_selection
                };
                let (text, delta, inval_lines) =
                    buffer.edit([(&selection, "")], EditType::DeleteWord);
                let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                cursor.mode = CursorMode::Insert(selection);
                vec![(text, delta, inval_lines)]
            }
            DeleteLineAndInsert | DeleteForwardAndInsert => {
                let (first, last) = cursor_lines(cursor, buffer);
                let end = buffer.line_end_offset(last, true);
                let start = buffer.first_non_blank_character_on_line(first).min(end);
                let selection = Selection::region(start, end, CursorAffinity::Backward);
                let (text, delta, inval_lines) = buffer.edit([(&selection, "")], EditType::Delete);
                let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                cursor.mode = CursorMode::Insert(selection);
                vec![(text, delta, inval_lines)]
            }
            DeleteToEndOfLineAndInsert => {
                let mut selection = cursor.edit_selection(buffer);

                let cursor_offset = cursor.offset();
                let line = buffer.line_of_offset(cursor_offset);
                let end_of_line_offset = buffer.line_end_offset(line, true);

                let new_region = SelRegion::new(
                    cursor_offset,
                    end_of_line_offset,
                    CursorAffinity::Backward,
                    None,
                );
                selection.add_region(new_region);

                let (text, delta, inval_lines) = buffer.edit([(&selection, "")], EditType::Delete);
                let selection = selection.apply_delta(&delta, true, InsertDrift::Default);
                cursor.mode = CursorMode::Insert(selection);
                vec![(text, delta, inval_lines)]
            }
            NormalMode => {
                if !modal {
                    if let CursorMode::Insert(selection) = &cursor.mode {
                        match selection.regions().len() {
                            i if i > 1 => {
                                if let Some(region) = selection.last_inserted() {
                                    let new_selection = Selection::region(
                                        region.start,
                                        region.end,
                                        region.affinity,
                                    );
                                    cursor.mode = CursorMode::Insert(new_selection);
                                    return vec![];
                                }
                            }
                            1 => {
                                let region = selection.regions()[0];
                                if !region.is_caret() {
                                    let new_selection =
                                        Selection::caret(region.end, region.affinity);
                                    cursor.mode = CursorMode::Insert(new_selection);
                                    return vec![];
                                }
                            }
                            _ => (),
                        }
                    }

                    return vec![];
                }

                let offset = match &cursor.mode {
                    CursorMode::Insert(selection) => {
                        let offset = selection.min_offset();
                        buffer.prev_grapheme_offset(
                            offset,
                            1,
                            buffer.offset_of_line(buffer.line_of_offset(offset)),
                        )
                    }
                    CursorMode::Visual { end, .. } => buffer.offset_line_end(*end, false).min(*end),
                    CursorMode::Normal { offset, .. } => *offset,
                };
                let affinity = cursor.affinity();

                buffer.reset_edit_type();
                cursor.mode = CursorMode::Normal { offset, affinity };
                cursor.horiz = None;
                vec![]
            }
            InsertMode => {
                cursor.mode =
                    CursorMode::Insert(Selection::caret(cursor.offset(), cursor.affinity()));
                vec![]
            }
            InsertFirstNonBlank => {
                match &cursor.mode {
                    CursorMode::Normal { offset, .. } => {
                        let line = buffer.line_of_offset(*offset);
                        let offset = buffer.first_non_blank_character_on_line(line);
                        cursor.mode =
                            CursorMode::Insert(Selection::caret(offset, CursorAffinity::Forward));
                    }
                    CursorMode::Visual { .. } => {
                        let mut selection = Selection::new();
                        for region in cursor.edit_selection(buffer).regions() {
                            selection.add_region(SelRegion::caret(region.min(), region.affinity));
                        }
                        cursor.mode = CursorMode::Insert(selection);
                    }
                    CursorMode::Insert(_) => {}
                };
                vec![]
            }
            Append => {
                let offset = cursor.offset();
                let line = buffer.line_of_offset(offset);
                let line_len = buffer.line_len(line);
                let count = (line_len > 1 || (buffer.last_line() == line && line_len > 0)) as usize;
                let offset = buffer.move_right(cursor.offset(), Mode::Insert, count);
                cursor.mode =
                    CursorMode::Insert(Selection::caret(offset, CursorAffinity::Backward));
                vec![]
            }
            AppendEndOfLine => {
                let offset = cursor.offset();
                let line = buffer.line_of_offset(offset);
                let offset = buffer.line_end_offset(line, true);
                cursor.mode =
                    CursorMode::Insert(Selection::caret(offset, CursorAffinity::Backward));
                vec![]
            }
            ToggleVisualMode => {
                Self::toggle_visual(cursor, VisualMode::Normal, modal);
                vec![]
            }
            ToggleLinewiseVisualMode => {
                Self::toggle_visual(cursor, VisualMode::Linewise, modal);
                vec![]
            }
            ToggleBlockwiseVisualMode => {
                Self::toggle_visual(cursor, VisualMode::Blockwise, modal);
                vec![]
            }
            DuplicateLineUp => Self::duplicate_line(cursor, buffer, DuplicateDirection::Up),
            DuplicateLineDown => Self::duplicate_line(cursor, buffer, DuplicateDirection::Down),
            NormalizeLineEndings => {
                let Some((text, delta, inval)) = buffer.normalize_line_endings() else {
                    return vec![];
                };

                cursor.apply_delta(&delta);

                vec![(text, delta, inval)]
            }
        }
    }
}

fn apply_undo_redo(
    cursor: &mut Cursor,
    buffer: &mut Buffer,
    modal: bool,
    text: Rope,
    delta: RopeDelta,
    inval_lines: InvalLines,
    cursor_mode: Option<CursorMode>,
) -> Vec<(Rope, RopeDelta, InvalLines)> {
    if let Some(cursor_mode) = cursor_mode {
        cursor.mode = if modal {
            CursorMode::Normal {
                offset: cursor_mode.offset(),
                affinity: cursor_mode.affinity(),
            }
        } else if cursor.is_insert() {
            cursor_mode
        } else {
            CursorMode::Insert(Selection::caret(
                cursor_mode.offset(),
                cursor_mode.affinity(),
            ))
        };
    } else if !delta
        .els
        .iter()
        .any(|el| matches!(el, DeltaElement::Copy(_, _)))
    {
        // if there's no copy that means the whole document was swapped
        // we'd better not moving the cursor
    } else if buffer.is_over_a_reload() {
        cursor.apply_delta(&delta);
    } else if let Some(new_cursor) = get_first_selection_after(cursor, buffer, &delta) {
        *cursor = new_cursor
    }
    vec![(text, delta, inval_lines)]
}

enum DuplicateDirection {
    Up,
    Down,
}

#[cfg(test)]
mod test {
    use floem_rope::RopeDelta;

    use crate::{
        buffer::{Buffer, rope_text::RopeText},
        command::EditCommand,
        cursor::{ColPosition, Cursor, CursorAffinity, CursorMode},
        editor::{Action, DuplicateDirection, EditConf, EditType},
        line_ending::LineEnding,
        mode::VisualMode,
        register::{Clipboard, Register, RegisterData},
        selection::{SelRegion, Selection},
        word::WordCursor,
    };

    fn prev_unmatched(buffer: &Buffer, c: char, offset: usize) -> Option<usize> {
        WordCursor::new(buffer.text(), offset).previous_unmatched(c)
    }

    #[test]
    fn test_insert_simple() {
        let mut buffer = Buffer::new("abc");
        let mut cursor = Cursor::new(
            CursorMode::Insert(Selection::caret(1, CursorAffinity::Backward)),
            None,
            None,
        );

        Action::insert(&mut cursor, &mut buffer, "e", &prev_unmatched, true, true);
        assert_eq!("aebc", buffer.slice_to_cow(0..buffer.len()));
    }

    #[test]
    fn lines_with_unlike_white_space_are_commented_and_back() {
        let text = "  a\n\u{3000}\u{3000}b\n \u{a0}c\n";
        let mut buffer = Buffer::new(text);
        let all = Selection::region(0, buffer.len(), CursorAffinity::Backward);
        let mut cursor = Cursor::new(CursorMode::Insert(all), None, None);
        let mut toggle = || {
            let conf = EditConf {
                comment_token: "//",
                modal: false,
                smart_tab: false,
                keep_indent: false,
                auto_indent: false,
            };
            Action::do_edit(
                &mut cursor,
                &mut buffer,
                &EditCommand::ToggleLineComment,
                &mut NoClipboard,
                &mut Register::default(),
                conf,
            );
            buffer.to_string()
        };
        let commented = "  // a\n// \u{3000}\u{3000}b\n // \u{a0}c\n";
        assert_eq!(toggle(), commented);
        assert_eq!(toggle(), text);
    }

    /// A hundred lines, those of `changed` with a word before and after what they have.
    fn hundred_lines(changed: &[usize]) -> String {
        let line = |line: usize| match changed.contains(&line) {
            true => format!("other {line} words\n"),
            false => format!("{line}\n"),
        };
        (0..100).map(line).collect()
    }

    /// The lines of a caret that was on `line`, after `change`, after its undo and after a redo.
    fn lines_over_an_undo(
        line: usize,
        modal: bool,
        change: impl Fn(&mut Buffer) -> RopeDelta,
    ) -> [usize; 3] {
        let mut buffer = Buffer::new(hundred_lines(&[]));
        let offset = buffer.offset_of_line(line);
        let affinity = CursorAffinity::Backward;
        let mode = match modal {
            true => CursorMode::Normal { offset, affinity },
            false => CursorMode::Insert(Selection::caret(offset, affinity)),
        };
        let mut cursor = Cursor::new(mode, None, None);
        cursor.apply_delta(&change(&mut buffer));
        let changed = buffer.line_of_offset(cursor.offset());
        let [undone, redone] = [EditCommand::Undo, EditCommand::Redo].map(|command| {
            let conf = EditConf {
                comment_token: "",
                modal,
                smart_tab: false,
                keep_indent: false,
                auto_indent: false,
            };
            let mut register = Register::default();
            Action::do_edit(
                &mut cursor,
                &mut buffer,
                &command,
                &mut NoClipboard,
                &mut register,
                conf,
            );
            buffer.line_of_offset(cursor.offset())
        });
        [changed, undone, redone]
    }

    #[test]
    fn a_caret_stays_on_its_line_over_the_undo_of_a_reload() {
        for changed in [&[5][..], &[5, 40, 90], &[0], &[99]] {
            for line in [0, 2, 5, 20, 40, 60, 90, 95, 99] {
                for modal in [false, true] {
                    let lines = lines_over_an_undo(line, modal, |buffer| {
                        buffer.reload(hundred_lines(changed).into(), true).1
                    });
                    assert_eq!([line; 3], lines, "{changed:?}, modal {modal}");
                }
            }
        }
    }

    #[test]
    fn a_caret_goes_to_the_nearest_change_over_an_undo() {
        let edit_of = |lines: &'static [usize]| {
            move |buffer: &mut Buffer| {
                let edits: Vec<_> = lines
                    .iter()
                    .map(|line| {
                        // The line past the last is the text's end.
                        let offset = buffer.offset_of_line(*line);
                        let place = Selection::caret(offset, CursorAffinity::Backward);
                        (place, "new ")
                    })
                    .collect();
                buffer.edit(&edits, EditType::Other).1
            }
        };
        for (changed, line, nearest) in [
            (&[5][..], 2, 5),
            (&[5], 5, 5),
            (&[5], 20, 5),
            (&[5], 60, 5),
            (&[5], 99, 5),
            (&[5, 90], 2, 5),
            (&[5, 90], 20, 5),
            (&[5, 90], 80, 90),
            (&[5, 90], 99, 90),
            (&[0], 60, 0),
            (&[100], 60, 100),
            (&[5, 100], 90, 100),
        ] {
            for modal in [false, true] {
                let lines = lines_over_an_undo(line, modal, edit_of(changed));
                assert_eq!(
                    [line, nearest, nearest],
                    lines,
                    "{changed:?}, modal {modal}"
                );
            }
        }
    }

    #[test]
    fn test_insert_multiple_cursor() {
        let mut buffer = Buffer::new("abc\nefg\n");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::caret(1, CursorAffinity::Backward));
        selection.add_region(SelRegion::caret(5, CursorAffinity::Backward));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);

        Action::insert(&mut cursor, &mut buffer, "i", &prev_unmatched, true, true);
        assert_eq!("aibc\neifg\n", buffer.slice_to_cow(0..buffer.len()));
    }

    #[test]
    fn test_insert_complex() {
        let mut buffer = Buffer::new("abc\nefg\n");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::caret(1, CursorAffinity::Backward));
        selection.add_region(SelRegion::caret(5, CursorAffinity::Backward));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);

        Action::insert(&mut cursor, &mut buffer, "i", &prev_unmatched, true, true);
        assert_eq!("aibc\neifg\n", buffer.slice_to_cow(0..buffer.len()));
        Action::insert(&mut cursor, &mut buffer, "j", &prev_unmatched, true, true);
        assert_eq!("aijbc\neijfg\n", buffer.slice_to_cow(0..buffer.len()));
        Action::insert(&mut cursor, &mut buffer, "{", &prev_unmatched, true, true);
        assert_eq!("aij{bc\neij{fg\n", buffer.slice_to_cow(0..buffer.len()));
        Action::insert(&mut cursor, &mut buffer, " ", &prev_unmatched, true, true);
        assert_eq!("aij{ bc\neij{ fg\n", buffer.slice_to_cow(0..buffer.len()));
    }

    #[test]
    fn test_insert_pair() {
        let mut buffer = Buffer::new("a bc\ne fg\n");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::caret(1, CursorAffinity::Backward));
        selection.add_region(SelRegion::caret(6, CursorAffinity::Backward));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);

        Action::insert(&mut cursor, &mut buffer, "{", &prev_unmatched, true, true);
        assert_eq!("a{} bc\ne{} fg\n", buffer.slice_to_cow(0..buffer.len()));
        Action::insert(&mut cursor, &mut buffer, "}", &prev_unmatched, true, true);
        assert_eq!("a{} bc\ne{} fg\n", buffer.slice_to_cow(0..buffer.len()));
    }

    #[test]
    fn test_insert_pair_with_selection() {
        let mut buffer = Buffer::new("a bc\ne fg\n");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::new(0, 4, CursorAffinity::Backward, None));
        selection.add_region(SelRegion::new(5, 9, CursorAffinity::Backward, None));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);
        Action::insert(&mut cursor, &mut buffer, "{", &prev_unmatched, true, true);
        assert_eq!("{a bc}\n{e fg}\n", buffer.slice_to_cow(0..buffer.len()));
    }

    #[test]
    fn test_insert_pair_without_auto_closing() {
        let mut buffer = Buffer::new("a bc\ne fg\n");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::caret(1, CursorAffinity::Backward));
        selection.add_region(SelRegion::caret(6, CursorAffinity::Backward));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);

        Action::insert(&mut cursor, &mut buffer, "{", &prev_unmatched, false, false);
        assert_eq!("a{ bc\ne{ fg\n", buffer.slice_to_cow(0..buffer.len()));
        Action::insert(&mut cursor, &mut buffer, "}", &prev_unmatched, false, false);
        assert_eq!("a{} bc\ne{} fg\n", buffer.slice_to_cow(0..buffer.len()));
    }

    #[test]
    fn duplicate_down_simple() {
        let mut buffer = Buffer::new("first line\nsecond line\n");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::caret(0, CursorAffinity::Backward));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);

        Action::duplicate_line(&mut cursor, &mut buffer, DuplicateDirection::Down);

        assert_ne!(cursor.offset(), 0);
        assert_eq!(
            "first line\nfirst line\nsecond line\n",
            buffer.slice_to_cow(0..buffer.len())
        );
    }

    #[test]
    fn duplicate_up_simple() {
        let mut buffer = Buffer::new("first line\nsecond line\n");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::caret(0, CursorAffinity::Backward));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);

        Action::duplicate_line(&mut cursor, &mut buffer, DuplicateDirection::Up);

        assert_eq!(cursor.offset(), 0);
        assert_eq!(
            "first line\nfirst line\nsecond line\n",
            buffer.slice_to_cow(0..buffer.len())
        );
    }

    #[test]
    fn duplicate_down_multiple_cursors_in_same_line() {
        let mut buffer = Buffer::new("first line\nsecond line\n");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::caret(0, CursorAffinity::Backward));
        selection.add_region(SelRegion::caret(1, CursorAffinity::Backward));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);

        Action::duplicate_line(&mut cursor, &mut buffer, DuplicateDirection::Down);

        assert_eq!(
            "first line\nfirst line\nsecond line\n",
            buffer.slice_to_cow(0..buffer.len())
        );
    }

    #[test]
    fn duplicate_up_multiple_cursors_in_same_line() {
        let mut buffer = Buffer::new("first line\nsecond line\n");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::caret(0, CursorAffinity::Backward));
        selection.add_region(SelRegion::caret(1, CursorAffinity::Backward));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);

        Action::duplicate_line(&mut cursor, &mut buffer, DuplicateDirection::Up);

        assert_eq!(
            "first line\nfirst line\nsecond line\n",
            buffer.slice_to_cow(0..buffer.len())
        );
    }

    #[test]
    fn duplicate_down_multiple() {
        let mut buffer = Buffer::new("first line\nsecond line\n");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::caret(0, CursorAffinity::Backward));
        selection.add_region(SelRegion::caret(15, CursorAffinity::Backward));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);

        Action::duplicate_line(&mut cursor, &mut buffer, DuplicateDirection::Down);

        assert_eq!(
            "first line\nfirst line\nsecond line\nsecond line\n",
            buffer.slice_to_cow(0..buffer.len())
        );
    }

    #[test]
    fn duplicate_up_multiple() {
        let mut buffer = Buffer::new("first line\nsecond line\n");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::caret(0, CursorAffinity::Backward));
        selection.add_region(SelRegion::caret(15, CursorAffinity::Backward));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);

        Action::duplicate_line(&mut cursor, &mut buffer, DuplicateDirection::Up);

        assert_eq!(
            "first line\nfirst line\nsecond line\nsecond line\n",
            buffer.slice_to_cow(0..buffer.len())
        );
    }

    #[test]
    fn duplicate_down_multiple_with_swapped_cursor_order() {
        let mut buffer = Buffer::new("first line\nsecond line\n");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::caret(15, CursorAffinity::Backward));
        selection.add_region(SelRegion::caret(0, CursorAffinity::Backward));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);

        Action::duplicate_line(&mut cursor, &mut buffer, DuplicateDirection::Down);

        assert_eq!(
            "first line\nfirst line\nsecond line\nsecond line\n",
            buffer.slice_to_cow(0..buffer.len())
        );
    }

    #[test]
    fn duplicate_up_multiple_with_swapped_cursor_order() {
        let mut buffer = Buffer::new("first line\nsecond line\n");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::caret(15, CursorAffinity::Backward));
        selection.add_region(SelRegion::caret(0, CursorAffinity::Backward));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);

        Action::duplicate_line(&mut cursor, &mut buffer, DuplicateDirection::Up);

        assert_eq!(
            "first line\nfirst line\nsecond line\nsecond line\n",
            buffer.slice_to_cow(0..buffer.len())
        );
    }

    #[test]
    fn check_multiple_cursor_match_insertion() {
        let mut buffer = Buffer::new(" 123 567 9ab def");
        let mut selection = Selection::new();
        selection.add_region(SelRegion::caret(0, CursorAffinity::Backward));
        selection.add_region(SelRegion::caret(4, CursorAffinity::Backward));
        selection.add_region(SelRegion::caret(8, CursorAffinity::Backward));
        selection.add_region(SelRegion::caret(12, CursorAffinity::Backward));
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);

        Action::insert(&mut cursor, &mut buffer, "(", &prev_unmatched, true, true);

        assert_eq!(
            "() 123() 567() 9ab() def",
            buffer.slice_to_cow(0..buffer.len())
        );

        let mut end_selection = Selection::new();
        end_selection.add_region(SelRegion::caret(1, CursorAffinity::Backward));
        end_selection.add_region(SelRegion::caret(7, CursorAffinity::Backward));
        end_selection.add_region(SelRegion::caret(13, CursorAffinity::Backward));
        end_selection.add_region(SelRegion::caret(19, CursorAffinity::Backward));
        assert_eq!(cursor.mode, CursorMode::Insert(end_selection));
    }

    /// The regions of a cursor, each as its start and end.
    fn places_of(cursor: &Cursor) -> Vec<(usize, usize)> {
        let CursorMode::Insert(selection) = &cursor.mode else {
            panic!("{cursor:?}");
        };
        let regions = selection.regions().iter();
        regions.map(|region| (region.start, region.end)).collect()
    }

    /// Types `typed` with `selected`, added in that order, and gives the text and the regions it
    /// leaves. An undo leads back to those before, and a redo to the same again.
    fn typed_over(
        text: &str,
        selected: &[(usize, usize)],
        typed: &str,
    ) -> (String, Vec<(usize, usize)>) {
        typed_over_with(text, selected, typed, true)
    }

    fn typed_over_with(
        text: &str,
        selected: &[(usize, usize)],
        typed: &str,
        surround: bool,
    ) -> (String, Vec<(usize, usize)>) {
        let mut buffer = Buffer::new(text);
        let mut selection = Selection::new();
        for (start, end) in selected {
            selection.add_region(SelRegion::new(*start, *end, CursorAffinity::Backward, None));
        }
        let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);
        let before = places_of(&cursor);
        Action::insert(
            &mut cursor,
            &mut buffer,
            typed,
            &prev_unmatched,
            true,
            surround,
        );
        let left = (buffer.to_string(), places_of(&cursor));
        let mut over = |command| {
            let (clipboard, register) = (&mut NoClipboard, &mut Register::default());
            let conf = EditConf {
                modal: false,
                ..CONF
            };
            Action::do_edit(
                &mut cursor,
                &mut buffer,
                &command,
                clipboard,
                register,
                conf,
            );
            (buffer.to_string(), places_of(&cursor))
        };
        let what = format!("{typed} in {text:?} at {selected:?}");
        let undone = over(EditCommand::Undo);
        assert_eq!(undone, (text.to_string(), before), "{what}, undone");
        assert_eq!(over(EditCommand::Redo), left, "{what}, redone");
        left
    }

    #[test]
    fn each_selection_holds_its_text_when_a_pair_goes_around_it() {
        for [open, close] in
            ["()", "[]", "{}", "\"\"", "''", "``"].map(|pair| [&pair[..1], &pair[1..]])
        {
            for text in ["ab ab ab", "ab\u{1f600}ab\u{1f600}ab"] {
                let words: Vec<_> = text
                    .match_indices("ab")
                    .map(|(at, _)| (at, at + 2))
                    .collect();
                let expected = text.replace("ab", &format!("{open}ab{close}"));
                let inside: Vec<_> = expected
                    .match_indices("ab")
                    .map(|(at, _)| (at, at + 2))
                    .collect();
                for order in [[0, 1, 2], [2, 0, 1]] {
                    let made = order.map(|n| words[n]);
                    let left = typed_over(text, &made, open);
                    assert_eq!(
                        left,
                        (expected.clone(), inside.clone()),
                        "{open} in the order {order:?}"
                    );
                    let backward = left.1.iter().map(|(start, end)| (*end, *start)).collect();
                    let left = typed_over(text, &made.map(|(start, end)| (end, start)), open);
                    assert_eq!(left, (expected.clone(), backward), "{open} backward");
                }
            }
        }
    }

    #[test]
    fn a_pair_goes_around_a_selection_beside_another_and_in_at_a_caret() {
        for (text, selected, expected, left) in [
            (
                "abcd",
                vec![(0, 2), (2, 4)],
                "(ab)(cd)",
                vec![(1, 3), (5, 7)],
            ),
            (
                "ab cd",
                vec![(0, 2), (5, 5)],
                "(ab) cd()",
                vec![(1, 3), (8, 8)],
            ),
            (
                " ab cd",
                vec![(0, 0), (1, 3), (4, 6)],
                "() (ab) (cd)",
                vec![(1, 1), (4, 6), (9, 11)],
            ),
        ] {
            assert_eq!(
                typed_over(text, &selected, "("),
                (expected.to_string(), left),
                "{text}"
            );
        }
    }

    #[test]
    fn typing_over_selections_that_touch_leaves_a_caret_at_each() {
        for selected in [[(0, 2), (2, 4), (4, 6)], [(2, 0), (4, 2), (6, 4)]] {
            for surround in [true, false] {
                let left = typed_over_with("abcdef g", &selected, "x", surround);
                assert_eq!(left, ("xxx g".into(), vec![(1, 1), (2, 2), (3, 3)]));
            }
            let mut buffer = Buffer::new("abcdef g");
            let mut selection = Selection::new();
            for (start, end) in selected {
                selection.add_region(SelRegion::new(start, end, CursorAffinity::Backward, None));
            }
            let mut cursor = Cursor::new(CursorMode::Insert(selection), None, None);
            let typed = "\u{e9}t\u{e9}";
            Action::insert(&mut cursor, &mut buffer, typed, &prev_unmatched, true, true);
            assert_eq!(buffer.to_string(), typed.repeat(3) + " g");
            assert_eq!(places_of(&cursor), [(5, 5), (10, 10), (15, 15)]);
            let left = typed_over_with("abcdef g", &selected, "(", false);
            assert_eq!(left, ("()()() g".into(), vec![(1, 1), (3, 3), (5, 5)]));
        }
    }

    #[test]
    fn a_pair_typed_over_a_selection_goes_by_what_is_around_it() {
        for (text, typed, expected) in [
            ("a bc d", "(", "a () d"),
            ("a bcd", "(", "a (d"),
            ("a bc d", "\"", "a \"\" d"),
            ("a  c d", "\"", "a \"\" d"),
            ("abbc d", "\"", "ab\" d"),
        ] {
            for (start, end) in [(2, 4), (4, 2)] {
                let left = typed_over_with(text, &[(start, end)], typed, false);
                assert_eq!(
                    left,
                    (expected.into(), vec![(3, 3)]),
                    "{typed} in {text:?} from {start} to {end}"
                );
            }
        }
    }

    #[test]
    fn a_closing_letter_typed_over_a_selection_takes_its_place() {
        for (text, typed, surround) in [("(ab)", ")", true), ("\"ab\"", "\"", false)] {
            for region in [(1, 3), (3, 1)] {
                let (left, carets) = typed_over_with(text, &[region], typed, surround);
                assert_eq!(left, format!("{}{typed}{typed}", &text[..1]), "{text}");
                assert_eq!(carets, [(2, 2)], "{text}");
            }
        }
    }

    #[test]
    fn typing_a_wide_letter_over_selections_that_touch_leaves_a_caret_at_each() {
        let left = typed_over("abcd e", &[(0, 2), (2, 4)], "\u{e9}");
        assert_eq!(left, ("\u{e9}\u{e9} e".into(), vec![(2, 2), (4, 4)]));
    }

    #[test]
    fn letters_typed_at_once_are_undone_and_done_again_with_their_cursor() {
        for typed in ["x", "\u{4f60}\u{597d}"] {
            let mut buffer = Buffer::new("one two");
            let selected = Selection::region(4, 7, CursorAffinity::Backward);
            let mut cursor = Cursor::new(CursorMode::Insert(selected), None, None);
            let before = cursor.mode.clone();
            Action::insert(&mut cursor, &mut buffer, typed, &prev_unmatched, true, true);
            let undone = buffer.do_undo().unwrap().3;
            assert_eq!(undone, Some(before), "{typed}");
            let done = buffer.do_redo().unwrap().3;
            assert_eq!(done, Some(cursor.mode.clone()), "{typed}");
        }
    }

    /// Types and deletes at `cursor`, as a document does.
    fn type_at(cursor: &mut Cursor, buffer: &mut Buffer, typed: &str) {
        for letter in typed.chars() {
            let before = cursor.mode.clone();
            let command = match letter {
                '<' => EditCommand::DeleteBackward,
                '>' => EditCommand::DeleteForward,
                _ => {
                    let typed = letter.to_string();
                    Action::insert(cursor, buffer, &typed, &prev_unmatched, true, true);
                    buffer.set_cursor_before(before);
                    buffer.set_cursor_after(cursor.mode.clone());
                    continue;
                }
            };
            edit_with(cursor, buffer, &command);
            buffer.set_cursor_before(before);
            buffer.set_cursor_after(cursor.mode.clone());
        }
    }

    fn edit_with(cursor: &mut Cursor, buffer: &mut Buffer, command: &EditCommand) {
        let mut register = Register::default();
        Action::do_edit(
            cursor,
            buffer,
            command,
            &mut NoClipboard,
            &mut register,
            CONF,
        );
    }

    fn carets(at: &[usize]) -> Cursor {
        let mut selection = Selection::new();
        for at in at {
            selection.add_region(SelRegion::caret(*at, CursorAffinity::Backward));
        }
        Cursor::new(CursorMode::Insert(selection), None, None)
    }

    #[test]
    fn an_undo_takes_back_what_was_typed_at_one_place() {
        for (first, second, left) in [
            // The second place, and what an undo leaves.
            ("ab", (7, "cd"), "abone two"),
            ("ab", (0, "cd"), "abone two"),
            (">>", (4, ">>"), "e two"),
            ("ab<", (5, "<"), "aone two"),
        ] {
            let mut buffer = Buffer::new("one two");
            let mut cursor = carets(&[0]);
            type_at(&mut cursor, &mut buffer, first);
            cursor = carets(&[second.0]);
            type_at(&mut cursor, &mut buffer, second.1);
            buffer.do_undo();
            assert_eq!(buffer.to_string(), left, "{first} and {second:?}");
        }
    }

    #[test]
    fn what_is_typed_on_at_one_place_is_undone_at_once() {
        for (at, typed) in [
            (vec![3], "abc"),
            (vec![0, 3, 7], "abc"),
            (vec![7], "<<<"),
            (vec![3, 7], "<<"),
            (vec![0, 4], ">>"),
            // Typed over the bracket that came with the first one.
            (vec![7], " f(a)b"),
        ] {
            let mut buffer = Buffer::new("one two");
            let mut cursor = carets(&at);
            type_at(&mut cursor, &mut buffer, typed);
            assert_ne!(buffer.to_string(), "one two");
            buffer.do_undo();
            assert_eq!(buffer.to_string(), "one two", "{typed} at {at:?}");
        }
    }

    #[test]
    fn an_edit_from_elsewhere_that_moves_the_caret_does_not_end_the_undo_step() {
        let mut buffer = Buffer::new("one two");
        let mut cursor = carets(&[7]);
        type_at(&mut cursor, &mut buffer, "ab");
        // As an app does that answers what is typed.
        let place = Selection::caret(0, CursorAffinity::Backward);
        let (_, delta, _) = buffer.amend([(place, "> ")]);
        cursor.apply_delta(&delta);
        type_at(&mut cursor, &mut buffer, "c");
        assert_eq!(buffer.to_string(), "> one twoabc");
        buffer.do_undo();
        assert_eq!(buffer.to_string(), "one two");
    }

    #[test]
    fn a_selection_made_after_typing_is_an_undo_step_of_its_own() {
        let mut buffer = Buffer::new("one two");
        let mut cursor = carets(&[7]);
        type_at(&mut cursor, &mut buffer, "ab");
        let selected = Selection::region(0, 9, CursorAffinity::Backward);
        cursor.mode = CursorMode::Insert(selected);
        type_at(&mut cursor, &mut buffer, "c");
        buffer.do_undo();
        assert_eq!(buffer.to_string(), "one twoab");
    }

    #[test]
    fn a_closing_bracket_that_is_put_in_line_takes_the_place_of_what_is_selected() {
        for (text, selected, expected, left) in [
            ("{\n    ", vec![(6, 6)], "{\n}", vec![(3, 3)]),
            ("{\na\n  b", vec![(2, 6)], "{\n}b", vec![(3, 3)]),
            ("{\n  a\n  b", vec![(4, 8)], "{\n}b", vec![(3, 3)]),
            ("{\na a\n  b", vec![(4, 8)], "{\na }b", vec![(5, 5)]),
            (
                "{\n    ",
                vec![(3, 3), (5, 5)],
                "{\n}  } ",
                vec![(3, 3), (6, 6)],
            ),
            (
                "{\n  ",
                vec![(2, 2), (4, 4)],
                "{\n}  }",
                vec![(3, 3), (6, 6)],
            ),
            (
                "  {\nab\ncd",
                vec![(4, 7), (7, 9)],
                "  {\n  }}",
                vec![(7, 7), (8, 8)],
            ),
            (
                "{\n  \n  ",
                vec![(4, 4), (7, 7)],
                "{\n}\n}",
                vec![(3, 3), (5, 5)],
            ),
            ("  {\n{\n a", vec![(4, 7)], "  {\n  }a", vec![(7, 7)]),
        ] {
            let backward: Vec<_> = selected.iter().map(|(start, end)| (*end, *start)).collect();
            for selected in [selected, backward] {
                assert_eq!(
                    typed_over(text, &selected, "}"),
                    (expected.to_string(), left.clone()),
                    "{text:?} at {selected:?}"
                );
            }
        }
    }

    /// The first caret goes over the quote, to where the other one is.
    #[test]
    fn two_carets_that_meet_as_a_quote_is_typed_are_one() {
        let (text, left) = typed_over("a\"", &[(1, 1), (2, 2)], "\"");
        assert_eq!((text.as_str(), left), ("a\"\"\"", vec![(3, 3)]));
    }

    /// The plain answer puts the text together from left to right.
    #[test]
    fn typing_a_pair_at_random_does_what_a_plain_text_does() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut below = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 11) % n as u64) as usize
        };
        for round in 0..3000 {
            let letters = ["a", "\u{e9}", "\u{4f60}", "\u{1f600}", " ", "\n"];
            let text: String = (0..below(16)).map(|_| letters[below(6)]).collect();
            let places: Vec<_> = (0..=text.len())
                .filter(|at| text.is_char_boundary(*at))
                .collect();
            let mut selection = Selection::new();
            for _ in 0..1 + below(5) {
                let start = below(places.len());
                let end = (start + below(3)).min(places.len() - 1);
                let [mut start, mut end] = [places[start], places[end]];
                if below(2) == 0 {
                    (start, end) = (end, start);
                }
                selection.add_region(SelRegion::new(start, end, CursorAffinity::Backward, None));
            }
            let pair = ["()", "[]", "{}", "\"\"", "''", "``"][below(6)];
            let (open, close) = pair.split_at(1);
            let is_space = |c: Option<char>| c.is_none_or(char::is_whitespace);
            let surround = below(2) == 0;

            let (mut expected, mut inside, mut done) = (String::new(), Vec::new(), 0);
            let regions = selection.regions();
            for (n, region) in regions.iter().enumerate() {
                let (min, max) = (region.min(), region.max());
                // The letter typed over the one beside it is next to this one.
                let touches = [
                    n > 0 && regions[n - 1].max() == min,
                    regions.get(n + 1).is_some_and(|next| next.min() == max),
                ];
                expected += &text[done..min];
                done = max;
                expected += open;
                let start = expected.len();
                expected += if surround { &text[min..max] } else { "" };
                let end = expected.len();
                let closes = min < max && surround
                    || (touches[1] || is_space(text[max..].chars().next()))
                        && (open != close
                            || touches[0]
                            || is_space(text[..min].chars().next_back()));
                expected += if closes { close } else { "" };
                inside.push(if region.start <= region.end {
                    (start, end)
                } else {
                    (end, start)
                });
            }
            expected += &text[done..];
            let selected: Vec<_> = selection
                .regions()
                .iter()
                .map(|r| (r.start, r.end))
                .collect();
            let left = typed_over_with(&text, &selected, open, surround);
            assert_eq!(
                left,
                (expected, inside),
                "round {round}, {surround}: {open} in {text:?} at {selected:?}"
            );
        }
    }

    fn caret(at: usize) -> Selection {
        Selection::caret(at, CursorAffinity::Backward)
    }

    fn normal(offset: usize) -> CursorMode {
        CursorMode::Normal {
            offset,
            affinity: CursorAffinity::Backward,
        }
    }

    /// Runs `cmd` on `text`, and gives the text and the cursor it leaves.
    fn edited(text: &str, mode: CursorMode, cmd: EditCommand) -> (String, CursorMode) {
        let mut buffer = Buffer::new(text);
        let mut cursor = Cursor::new(mode, None, None);
        run(&mut buffer, &mut cursor, &cmd);
        (buffer.text().to_string(), cursor.mode)
    }

    const CONF: EditConf = EditConf {
        comment_token: "",
        modal: true,
        smart_tab: false,
        keep_indent: true,
        auto_indent: false,
    };

    fn run(buffer: &mut Buffer, cursor: &mut Cursor, cmd: &EditCommand) {
        run_with(buffer, cursor, cmd, &mut NoClipboard);
    }

    fn run_with(
        buffer: &mut Buffer,
        cursor: &mut Cursor,
        cmd: &EditCommand,
        clipboard: &mut impl Clipboard,
    ) {
        let register = &mut Register::default();
        Action::do_edit(cursor, buffer, cmd, clipboard, register, CONF);
    }

    fn pasted(
        text: &str,
        mode: CursorMode,
        content: &str,
        kind: VisualMode,
    ) -> (String, CursorMode) {
        let mut buffer = Buffer::new(text);
        let mut cursor = Cursor::new(mode, None, None);
        let content = content.to_string();
        Action::do_paste(
            &mut cursor,
            &mut buffer,
            &RegisterData {
                content,
                mode: kind,
            },
        );
        (buffer.text().to_string(), cursor.mode)
    }

    struct NoClipboard;

    impl Clipboard for NoClipboard {
        fn get_string(&mut self) -> Option<String> {
            None
        }

        fn put_string(&mut self, _: impl AsRef<str>) {}
    }

    #[test]
    fn a_paste_in_normal_mode_goes_in_after_the_whole_character() {
        for (text, at, after, on) in [
            ("ab", 0, "axb", 1),
            ("あb", 0, "あxb", 3),
            ("e\u{301}b", 0, "e\u{301}xb", 3),
            ("あ\r\nb", 0, "あx\r\nb", 3),
            ("a\n\nb", 2, "a\nx\nb", 2),
            ("", 0, "x", 0),
        ] {
            let result = pasted(text, normal(at), "x", VisualMode::Normal);
            assert_eq!(
                (result.0.as_str(), result.1.offset()),
                (after, on),
                "{text:?}"
            );
        }
    }

    #[test]
    fn delete_line_and_insert_empties_the_line_and_keeps_its_ending_and_indent() {
        for (text, at, after, left_at) in [
            ("ab", 1, "", 0),
            ("aあ", 0, "", 0),
            ("", 0, "", 0),
            ("ab\ncd", 4, "ab\n", 3),
            ("ab\ncd\n", 4, "ab\n\n", 3),
            ("ab\r\ncd", 1, "\r\ncd", 0),
            ("  ab\ncd", 3, "  \ncd", 2),
            ("  \ncd", 0, "  \ncd", 2),
            ("\ncd", 0, "\ncd", 0),
        ] {
            let result = edited(text, normal(at), EditCommand::DeleteLineAndInsert);
            let expected = (after.to_string(), CursorMode::Insert(caret(left_at)));
            assert_eq!(result, expected, "{text:?}");
        }
        let lines = CursorMode::Visual {
            start: 0,
            end: 4,
            mode: VisualMode::Linewise,
            affinity: CursorAffinity::Backward,
        };
        for cmd in [
            EditCommand::DeleteLineAndInsert,
            EditCommand::DeleteForwardAndInsert,
        ] {
            let (text, mode) = edited("ab\ncd\nef", lines.clone(), cmd.clone());
            assert_eq!(text, "\nef", "{cmd:?}");
            assert_eq!(mode, CursorMode::Insert(caret(0)), "{cmd:?}");
        }
    }

    #[test]
    fn an_edit_in_normal_mode_on_an_empty_line_leaves_the_lines_around_it() {
        use EditCommand::*;
        for text in ["a b\n\nab", "a b\r\n\r\nab"] {
            let at = text.find("ab").unwrap() - text.matches('\r').count().min(1) - 1;
            for cmd in [
                ClipboardCut,
                DeleteBackward,
                DeleteForward,
                DeleteForwardAndInsert,
                DeleteLineAndInsert,
                DeleteSelection,
                DeleteToBeginningOfLine,
                DeleteToEndOfLine,
                DeleteToEndOfLineAndInsert,
                DeleteWordAndInsert,
                DeleteWordBackward,
                DeleteWordForward,
            ] {
                let (after, mode) = edited(text, normal(at), cmd.clone());
                assert_eq!((after.as_str(), mode.offset()), (text, at), "{cmd:?}");
            }
            let cursor = Cursor::new(normal(at), None, None);
            assert_eq!(cursor.yank(&Buffer::new(text)).content, "");
        }
    }

    #[test]
    fn delete_line_takes_the_line_and_no_other() {
        for (text, mode, after) in [
            ("ab\n\ncd\nef", normal(3), "ab\ncd\nef"),
            ("ab\ncd\nef", normal(3), "ab\nef"),
            ("ab\ncd\nef", CursorMode::Insert(caret(3)), "ab\nef"),
            (
                "ab\ncd\nef",
                CursorMode::Visual {
                    start: 0,
                    end: 1,
                    mode: VisualMode::Linewise,
                    affinity: CursorAffinity::Backward,
                },
                "cd\nef",
            ),
        ] {
            let (result, _) = edited(text, mode.clone(), EditCommand::DeleteLine);
            assert_eq!(result, after, "{text:?} at {mode:?}");
        }
    }

    #[test]
    fn a_blockwise_selection_takes_the_whole_character_at_its_last_column() {
        let block = |start, end| CursorMode::Visual {
            start,
            end,
            mode: VisualMode::Blockwise,
            affinity: CursorAffinity::Backward,
        };
        for (text, start, end, taken, left) in [
            ("あb\nab", 0, 5, "あ\na\n", "b\nb"),
            ("abあ\nabé", 2, 8, "あ\né\n", "ab\nab"),
            ("ab\r\nab", 0, 5, "ab\nab\n", "\r\n"),
            ("ab\r\nab", 3, 3, "\n", "ab\r\nab"),
            ("ab\r\nab\r\n", 3, 7, "\n\n", "ab\r\nab\r\n"),
        ] {
            let buffer = Buffer::new(text);
            let cursor = Cursor::new(block(start, end), None, None);
            assert_eq!(cursor.yank(&buffer).content, taken, "{text:?}");
            let (after, _) = edited(text, block(start, end), EditCommand::DeleteForward);
            assert_eq!(after, left, "{text:?}");
        }
    }

    #[test]
    fn a_last_line_with_no_ending_stays_a_line_when_moved_or_copied() {
        use EditCommand::*;
        for (cmd, at, after, left_at) in [
            (MoveLineUp, 5, "cd\nab", 2),
            (MoveLineDown, 2, "cd\nab", 5),
            (DuplicateLineUp, 5, "ab\ncd\ncd", 5),
            (DuplicateLineDown, 5, "ab\ncd\ncd", 8),
        ] {
            let (text, mode) = edited("ab\ncd", CursorMode::Insert(caret(at)), cmd.clone());
            assert_eq!((text.as_str(), mode.offset()), (after, left_at), "{cmd:?}");
        }
        for (text, after) in [("ab\r\ncd", "cd\r\nab"), ("ab\ncd\n", "cd\nab\n")] {
            let at = text.find('c').unwrap();
            assert_eq!(
                edited(text, CursorMode::Insert(caret(at)), MoveLineUp).0,
                after
            );
        }
    }

    #[test]
    fn the_empty_line_after_the_last_ending_neither_moves_nor_is_passed() {
        use EditCommand::*;
        for (cmd, at) in [(MoveLineUp, 3), (MoveLineDown, 1), (MoveLineDown, 3)] {
            let mode = CursorMode::Insert(caret(at));
            let expected = ("ab\n".to_string(), mode.clone());
            assert_eq!(
                edited("ab\n", mode, cmd.clone()),
                expected,
                "{cmd:?} at {at}"
            );
        }
        for cmd in [DuplicateLineUp, DuplicateLineDown] {
            let mut buffer = Buffer::new("ab\n");
            let mut cursor = Cursor::new(CursorMode::Insert(caret(3)), None, None);
            run(&mut buffer, &mut cursor, &cmd);
            assert_eq!(buffer.text().to_string(), "ab\n");
            assert!(buffer.do_undo().is_none(), "{cmd:?} left nothing to undo");
        }
    }

    #[test]
    fn a_pasted_line_stays_a_line() {
        let insert = |at: &[usize]| {
            let mut selection = Selection::new();
            for &at in at {
                selection.add_region(SelRegion::caret(at, CursorAffinity::Backward));
            }
            CursorMode::Insert(selection)
        };
        for (text, mode, content, after, left_at) in [
            ("ab\ncd", normal(3), "ab\n", "ab\ncd\nab", 6),
            ("ab\ncd", normal(0), "cd", "ab\ncd\ncd", 3),
            ("ab\ncd\n", normal(3), "ab\n", "ab\ncd\nab\n", 6),
            ("ab\r\ncd", normal(4), "ab\r\n", "ab\r\ncd\r\nab", 8),
            ("ab\ncd", insert(&[4]), "cd", "ab\ncd\ncd", 6),
            ("ab\ncd", insert(&[0, 4]), "x", "x\nab\nx\ncd", 7),
        ] {
            let result = pasted(text, mode.clone(), content, VisualMode::Linewise);
            let result = (result.0.as_str(), result.1.offset());
            assert_eq!(
                result,
                (after, left_at),
                "{content:?} in {text:?}, {mode:?}"
            );
        }
        let lines = CursorMode::Visual {
            start: 3,
            end: 4,
            mode: VisualMode::Linewise,
            affinity: CursorAffinity::Backward,
        };
        let (text, _) = pasted("ab\ncd", lines, "x\n", VisualMode::Linewise);
        assert_eq!(text, "ab\nx");
    }

    #[test]
    fn random_pastes_and_line_deletes_match_a_list_of_lines() {
        let mut seed = 11u64;
        let mut below = |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % n
        };
        for round in 0..20_000 {
            let ending = ["\n", "\r\n"][below(2)];
            let pieces = ["a", "é", "あ", "😀", "e\u{301}", " ", ending, ending];
            let text: String = (0..below(12)).map(|_| pieces[below(8)]).collect();
            let mut buffer = Buffer::new(&text);
            buffer.set_line_ending(match ending {
                "\n" => LineEnding::Lf,
                _ => LineEnding::CrLf,
            });
            // Where a cursor can stand: before a character, a "\r\n" being one, or at the end.
            let stops: Vec<usize> = (0..=text.len())
                .filter(|&at| text.is_char_boundary(at))
                .filter(|&at| !text[at..].starts_with(['\u{301}']))
                .filter(|&at| ending == "\n" || !text[at..].starts_with('\n'))
                .collect();
            let (a, b) = (stops[below(stops.len())], stops[below(stops.len())]);
            let (start, end) = (a.min(b), a.max(b));
            let kind = [VisualMode::Normal, VisualMode::Linewise][below(2)];
            let mode = match below(3) {
                0 => normal(a),
                1 => CursorMode::Insert(caret(a)),
                _ => CursorMode::Visual {
                    start: a,
                    end: b,
                    mode: kind,
                    affinity: CursorAffinity::Backward,
                },
            };
            let pasted_line = ["x", "", "y あ"][below(3)];
            let content = pasted_line.to_string() + ["", ending][below(2)];

            let ends = text.ends_with('\n');
            let old: Vec<&str> = text
                .split_inclusive('\n')
                .map(|line| line.trim_end_matches(['\n', '\r']))
                .collect();
            let line_of = |at: usize| text[..at].matches('\n').count();
            let line_start = |line: usize| {
                let ends = text.match_indices('\n').map(|(at, _)| at + 1);
                std::iter::once(0)
                    .chain(ends)
                    .nth(line)
                    .unwrap_or(text.len())
            };
            let joined = |lines: &[&str]| lines.join(ending) + if ends { ending } else { "" };
            // The first and last line the cursor is on. The place after the last ending is none.
            let (first, last) = match &mode {
                CursorMode::Visual { .. } => (line_of(start), line_of(end)),
                _ => (line_of(a), line_of(a)),
            };
            let in_text = first < old.len();
            let last_in_text = last.min(old.len().saturating_sub(1));
            // The end of the character at `at`, the line ending being none of the line's.
            let after = |at: usize| {
                stops
                    .iter()
                    .copied()
                    .find(|&s| s > at)
                    .unwrap_or(text.len())
            };
            let under = |at: usize| match text[at..].starts_with(['\r', '\n']) {
                true => at,
                false => after(at),
            };

            let what = |did: &str| format!("round {round}: {did} on {text:?} at {mode:?}");
            let mut cursor = Cursor::new(mode.clone(), None, None);
            match below(4) {
                0 => {
                    run(&mut buffer, &mut cursor, &EditCommand::DeleteLine);
                    let from = line_start(first);
                    let expected = format!("{}{}", &text[..from], &text[line_start(last + 1)..]);
                    assert_eq!(
                        buffer.text().to_string(),
                        expected,
                        "{}",
                        what("DeleteLine")
                    );
                }
                1 => {
                    let linewise =
                        matches!(mode, CursorMode::Visual { .. }) && kind == VisualMode::Linewise;
                    let cmd = match linewise && below(2) == 0 {
                        true => EditCommand::DeleteForwardAndInsert,
                        false => EditCommand::DeleteLineAndInsert,
                    };
                    run(&mut buffer, &mut cursor, &cmd);
                    let mut lines = old.clone();
                    let mut expected = text.clone();
                    if in_text {
                        let kept = old[first].len() - old[first].trim_start_matches(' ').len();
                        let to_no_line = last >= old.len();
                        lines.splice(first..=last_in_text, [&old[first][..kept]]);
                        expected = joined(&lines);
                        if to_no_line {
                            // The place after the last ending was selected with it.
                            expected.truncate(expected.len() - ending.len());
                        }
                    }
                    assert_eq!(
                        buffer.text().to_string(),
                        expected,
                        "{}",
                        what(&format!("{cmd:?}"))
                    );
                }
                2 => {
                    let data = RegisterData {
                        content: content.clone(),
                        mode: VisualMode::Linewise,
                    };
                    Action::do_paste(&mut cursor, &mut buffer, &data);
                    let expected = if text.is_empty() {
                        // There is no line to keep apart.
                        content.clone()
                    } else {
                        let mut lines = old.clone();
                        match &mode {
                            CursorMode::Normal { .. } => {
                                lines.insert((first + 1).min(old.len()), pasted_line);
                            }
                            CursorMode::Insert(_) => lines.insert(first, pasted_line),
                            CursorMode::Visual { .. } if kind == VisualMode::Linewise => {
                                let to = (last + 1).min(old.len());
                                lines.splice(first.min(to)..to, [pasted_line]);
                            }
                            CursorMode::Visual { .. } => {
                                let rest = &text[after(end)..];
                                let rest = match rest.is_empty() {
                                    true if ends => ending.to_string(),
                                    true => String::new(),
                                    false => format!("{ending}{rest}"),
                                };
                                let all = format!("{}{ending}{pasted_line}{rest}", &text[..start]);
                                let now = buffer.text().to_string();
                                assert_eq!(now, all, "{}, {content:?}", what("lines over a part"));
                                continue;
                            }
                        }
                        joined(&lines)
                    };
                    let now = buffer.text().to_string();
                    assert_eq!(now, expected, "{}, {content:?}", what("lines"));
                }
                _ => {
                    let data = RegisterData {
                        content: "x".to_string(),
                        mode: VisualMode::Normal,
                    };
                    Action::do_paste(&mut cursor, &mut buffer, &data);
                    let range = match &mode {
                        CursorMode::Normal { .. } => under(a)..under(a),
                        CursorMode::Insert(_) => a..a,
                        CursorMode::Visual { .. } if kind == VisualMode::Linewise => {
                            line_start(first)..line_start(last + 1)
                        }
                        CursorMode::Visual { .. } => start..after(end),
                    };
                    let expected = format!("{}x{}", &text[..range.start], &text[range.end..]);
                    assert_eq!(
                        buffer.text().to_string(),
                        expected,
                        "{}",
                        what("characters")
                    );
                }
            }
            let now = buffer.text().to_string();
            assert!(
                now.is_char_boundary(cursor.offset()),
                "{}",
                what("the cursor")
            );
        }
    }

    #[test]
    fn random_moves_and_copies_of_lines_match_a_list_of_lines() {
        use EditCommand::*;
        let mut seed = 7u64;
        let mut below = |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % n
        };
        for round in 0..20_000 {
            let ending = ["\n", "\r\n"][below(2)];
            let pieces = ["a", "é", "あ", "😀", "e\u{301}", " ", ending, ending];
            let text: String = (0..below(12)).map(|_| pieces[below(8)]).collect();
            let mut buffer = Buffer::new(&text);
            buffer.set_line_ending(match ending {
                "\n" => LineEnding::Lf,
                _ => LineEnding::CrLf,
            });
            let mut stops: Vec<usize> = (0..=text.len())
                .filter(|&at| text.is_char_boundary(at) && !text[at..].starts_with('\n'))
                .collect();
            if ending == "\n" {
                stops.extend(text.match_indices('\n').map(|(at, _)| at));
            }
            let mut selection = Selection::new();
            for _ in 0..=below(3) {
                let start = stops[below(stops.len())];
                let end = [start, stops[below(stops.len())]][below(2)];
                selection.add_region(SelRegion::new(start, end, CursorAffinity::Backward, None));
            }
            let cmd =
                [MoveLineUp, MoveLineDown, DuplicateLineUp, DuplicateLineDown][below(4)].clone();
            let what = format!("round {round}: {cmd:?} on {text:?} at {selection:?}");

            // Each line with the number it had.
            let ends = text.ends_with('\n');
            let before: Vec<_> = text
                .split_inclusive('\n')
                .map(|line| line.trim_end_matches(['\n', '\r']))
                .collect();
            let mut model: Vec<usize> = (0..before.len()).collect();
            let line_of = |at: usize| text[..at].matches('\n').count();
            let mut blocks: Vec<(usize, usize)> = Vec::new();
            let joined = usize::from(matches!(cmd, MoveLineUp | MoveLineDown));
            for region in selection.regions() {
                let (first, last) = (line_of(region.min()), line_of(region.max()));
                match blocks.last_mut() {
                    Some(block) if first <= block.1 + joined => block.1 = block.1.max(last),
                    _ => blocks.push((first, last)),
                }
            }
            let blocks: Vec<_> = blocks
                .into_iter()
                .filter(|block| block.0 < before.len())
                .map(|block| (block.0, block.1.min(before.len() - 1)))
                .collect();
            // Which copy of its line a caret ends on.
            let mut copy = 0;
            match cmd {
                MoveLineUp => {
                    for (first, last) in blocks {
                        if first > 0 {
                            model[first - 1..=last].rotate_left(1);
                        }
                    }
                }
                MoveLineDown => {
                    for (first, last) in blocks.into_iter().rev() {
                        if last + 1 < before.len() {
                            model[first..=last + 1].rotate_right(1);
                        }
                    }
                }
                _ => {
                    copy = usize::from(cmd == DuplicateLineDown);
                    for (first, last) in blocks.into_iter().rev() {
                        model.splice(last + 1..last + 1, first..=last);
                    }
                }
            }

            let mut cursor = Cursor::new(CursorMode::Insert(selection.clone()), None, None);
            run(&mut buffer, &mut cursor, &cmd);
            let after = buffer.text().to_string();
            let expected: Vec<_> = model.iter().map(|&line| before[line]).collect();
            let expected = expected.join(ending) + if ends { ending } else { "" };
            assert_eq!(after, expected, "{what}");

            let CursorMode::Insert(moved) = &cursor.mode else {
                panic!("{what}: {:?}", cursor.mode)
            };
            assert_eq!(moved.len(), selection.len(), "{what}");
            for (old, new) in selection.regions().iter().zip(moved.regions()) {
                for (old, new) in [(old.start, new.start), (old.end, new.end)] {
                    assert!(after.is_char_boundary(new), "{what}: {new} in {after:?}");
                    let line = line_of(old);
                    let column = old - text[..old].rfind('\n').map_or(0, |at| at + 1);
                    let place = after[..new].matches('\n').count();
                    let new_column = new - after[..new].rfind('\n').map_or(0, |at| at + 1);
                    // The end of the text's last ending is on no line.
                    if line < before.len() {
                        let places: Vec<_> =
                            (0..model.len()).filter(|&i| model[i] == line).collect();
                        let expected = places[copy.min(places.len() - 1)];
                        assert_eq!((place, new_column), (expected, column), "{what}: {after:?}");
                    }
                }
            }
        }
    }

    /// The carets and selections of an insert mode cursor.
    fn regions(of: &[(usize, usize)]) -> CursorMode {
        let mut selection = Selection::new();
        for &(start, end) in of {
            selection.add_region(SelRegion::new(start, end, CursorAffinity::Backward, None));
        }
        CursorMode::Insert(selection)
    }

    #[derive(Default)]
    struct Copied(Option<String>);

    impl Clipboard for Copied {
        fn get_string(&mut self) -> Option<String> {
            self.0.clone()
        }

        fn put_string(&mut self, s: impl AsRef<str>) {
            self.0 = Some(s.as_ref().to_string());
        }
    }

    #[test]
    fn a_line_with_several_carets_is_cut_and_copied_once() {
        for (text, on, taken, left, carets) in [
            ("ab ab\ncd\n", &[(2, 2), (5, 5)][..], "ab ab\n", "cd\n", 0),
            ("ab ab\ncd\n", &[(0, 1), (5, 5)], "ab ab\n", "cd\n", 0),
            ("ab ab\ncd\n", &[(1, 1), (3, 7)], "ab ab\nc", "d\n", 0),
            ("ab\ncd\nef", &[(1, 4), (5, 5)], "b\ncd\n", "aef", 1),
            ("ab\ncd\nef", &[(1, 1), (7, 7)], "ab\nef", "cd\n", 0),
            ("ab\ncd\nef", &[(0, 0), (4, 4)], "ab\ncd\n", "ef", 0),
            ("ab\ncd", &[(0, 1), (3, 4)], "a\nc", "b\nd", 0),
            ("abcd", &[(0, 2), (2, 4)], "ab\ncd", "", 0),
            (
                "abcde\nfg\n",
                &[(0, 1), (2, 3), (4, 4)],
                "abcde\n",
                "fg\n",
                0,
            ),
        ] {
            let what = format!("{on:?} in {text:?}");
            let cut = |cmd: EditCommand| {
                let mut buffer = Buffer::new(text);
                let mut cursor = Cursor::new(regions(on), None, None);
                let mut clipboard = Copied::default();
                run_with(&mut buffer, &mut cursor, &cmd, &mut clipboard);
                (buffer.text().to_string(), clipboard.0.unwrap(), cursor.mode)
            };
            let (after, clipboard, mode) = cut(EditCommand::ClipboardCut);
            assert_eq!(
                (clipboard.as_str(), after.as_str()),
                (taken, left),
                "{what}"
            );
            let CursorMode::Insert(selection) = mode else {
                panic!("{what}")
            };
            assert_eq!(selection.min_offset(), carets, "{what}");
            let (after, clipboard, mode) = cut(EditCommand::ClipboardCopy);
            assert_eq!(
                (clipboard.as_str(), after.as_str()),
                (taken, text),
                "{what}"
            );
            assert_eq!(mode, regions(on), "{what}");
        }
    }

    #[test]
    fn a_caret_among_the_selections_copies_whole_lines() {
        for (on, mode) in [
            (&[(0, 1), (3, 3)][..], VisualMode::Linewise),
            (&[(1, 1), (3, 4)], VisualMode::Linewise),
            (&[(0, 1), (3, 4)], VisualMode::Normal),
        ] {
            let cursor = Cursor::new(regions(on), None, None);
            assert_eq!(cursor.yank(&Buffer::new("ab\ncd")).mode, mode, "{on:?}");
        }
    }

    #[test]
    fn copying_or_cutting_nothing_leaves_the_clipboard_as_it_was() {
        for (text, mode) in [("a\n\nb", normal(2)), ("a\n", regions(&[(2, 2)]))] {
            for cmd in [EditCommand::ClipboardCopy, EditCommand::ClipboardCut] {
                let mut buffer = Buffer::new(text);
                let mut cursor = Cursor::new(mode.clone(), None, None);
                let mut clipboard = Copied(Some("kept".to_string()));
                run_with(&mut buffer, &mut cursor, &cmd, &mut clipboard);
                assert_eq!(clipboard.0.as_deref(), Some("kept"), "{cmd:?} in {text:?}");
                assert_eq!(buffer.text().to_string(), text, "{cmd:?}");
            }
        }
    }

    #[test]
    fn lines_pasted_over_part_of_a_line_leave_the_cursor_on_the_first_of_them() {
        for (text, content, after, cursor) in [
            ("ab cd", "x\ny\n", "a\nx\ny\ncd", 2),
            ("ab cd\r\n", "  x\r\n", "a\r\n  x\r\ncd\r\n", 5),
        ] {
            let over = CursorMode::Visual {
                start: 1,
                end: 2,
                mode: VisualMode::Normal,
                affinity: CursorAffinity::Backward,
            };
            let (result, mode) = pasted(text, over, content, VisualMode::Linewise);
            assert_eq!((result.as_str(), mode), (after, normal(cursor)), "{text:?}");
        }
    }

    #[test]
    fn a_line_with_no_ending_goes_over_each_of_several_selections() {
        let over = regions(&[(0, 1), (3, 4)]);
        let (text, _) = pasted("ab cd", over, "x", VisualMode::Linewise);
        assert_eq!(text, "xb xd");
    }

    #[test]
    fn a_blockwise_selection_to_the_line_ends_takes_each_line_to_its_end() {
        let text = "abcd\nab\nabcdef";
        let mode = CursorMode::Visual {
            start: 1,
            end: 9,
            mode: VisualMode::Blockwise,
            affinity: CursorAffinity::Backward,
        };
        let mut buffer = Buffer::new(text);
        let mut cursor = Cursor::new(mode, Some(ColPosition::End), None);
        assert_eq!(cursor.yank(&buffer).content, "bcd\nb\nbcdef\n");
        run(&mut buffer, &mut cursor, &EditCommand::DeleteForward);
        assert_eq!(buffer.text().to_string(), "a\na\na");
    }

    #[test]
    fn a_line_moved_or_copied_takes_the_texts_line_ending() {
        use EditCommand::*;
        for (cmd, at, after, left_at) in [
            (MoveLineDown, 1, "cd\r\nab\r\nef\n", 5),
            (MoveLineUp, 8, "ab\r\nef\ncd\r\n", 5),
            (DuplicateLineDown, 5, "ab\r\ncd\r\ncd\nef\n", 9),
            (DuplicateLineUp, 5, "ab\r\ncd\ncd\r\nef\n", 5),
        ] {
            let mut buffer = Buffer::new("ab\r\ncd\nef\n");
            buffer.set_line_ending(LineEnding::CrLf);
            let mut cursor = Cursor::new(CursorMode::Insert(caret(at)), None, None);
            run(&mut buffer, &mut cursor, &cmd);
            assert_eq!(
                (buffer.text().to_string().as_str(), cursor.offset()),
                (after, left_at),
                "{cmd:?}"
            );
        }
    }

    #[test]
    fn delete_word_and_insert_takes_the_word_after_a_caret() {
        for (at, after) in [(0, "cd"), (3, "ab ")] {
            let mode = CursorMode::Insert(caret(at));
            let (text, _) = edited("ab cd", mode, EditCommand::DeleteWordAndInsert);
            assert_eq!(text, after, "at {at}");
        }
    }

    #[test]
    fn pasted_lines_keep_a_line_with_a_selection_and_a_caret_whole() {
        for (text, on, after) in [
            ("\n(c (", &[(2, 3), (5, 5)][..], "\nq\n(q\n ("),
            ("ab cd", &[(0, 1), (4, 4)], "q\nq\nb cd"),
            ("ab\ncd ef", &[(1, 4), (7, 7)], "aq\nq\nd ef"),
            ("ab\ncd ef", &[(1, 4), (5, 6), (7, 7)], "aq\nq\ndq\nef"),
        ] {
            let (result, _) = pasted(text, regions(on), "q\n", VisualMode::Linewise);
            assert_eq!(result, after, "{on:?} in {text:?}");
        }
    }

    #[test]
    fn a_paste_before_leaves_the_cursor_on_what_it_pasted() {
        use VisualMode::*;
        for (text, mode, content, kind, after, cursor) in [
            (
                "é\nab\n",
                normal(4),
                "é\n",
                Linewise,
                "é\né\nab\n",
                normal(3),
            ),
            ("abcd", normal(2), "x\n", Linewise, "x\nabcd", normal(0)),
            (
                "ab\ncd",
                normal(4),
                "  x\n",
                Linewise,
                "ab\n  x\ncd",
                normal(5),
            ),
            ("abcd", normal(2), "あé", Normal, "abあécd", normal(5)),
            ("abcd", normal(2), "x\ny", Normal, "abx\nycd", normal(2)),
            ("abcd", normal(2), "", Normal, "abcd", normal(2)),
            (
                "abcd",
                regions(&[(1, 3)]),
                "x",
                Normal,
                "abcxd",
                regions(&[(1, 4)]),
            ),
        ] {
            let mut buffer = Buffer::new(text);
            let mut now = Cursor::new(mode, None, None);
            let mut register = Register::default();
            register.add_yank(RegisterData {
                content: content.to_string(),
                mode: kind,
            });
            Action::do_edit(
                &mut now,
                &mut buffer,
                &EditCommand::PasteBefore,
                &mut NoClipboard,
                &mut register,
                CONF,
            );
            let result = (buffer.text().to_string(), now.mode);
            assert_eq!(
                result,
                (after.to_string(), cursor),
                "{content:?} in {text:?}"
            );
        }
    }

    #[test]
    fn joining_lines_keeps_the_cursor_on_the_text_it_was_on() {
        for (text, mode, after, cursor) in [
            ("ab\n  cd", normal(2), "ab cd", normal(2)),
            ("ab\r\ncd", regions(&[(2, 2)]), "ab cd", regions(&[(2, 2)])),
            (
                "c\r\nxb\r\nb",
                regions(&[(8, 1)]),
                "c xb\r\nb",
                regions(&[(7, 1)]),
            ),
            (
                "é\r\né",
                regions(&[(0, 0), (5, 5)]),
                "é\r\né",
                regions(&[(0, 0), (5, 5)]),
            ),
        ] {
            let result = edited(text, mode.clone(), EditCommand::JoinLines);
            assert_eq!(result, (after.to_string(), cursor), "{mode:?} in {text:?}");
        }
    }

    #[test]
    fn every_command_leaves_every_offset_on_the_text() {
        use EditCommand::*;
        let commands = [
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
            Redo,
            ClipboardCopy,
            ClipboardCopy,
            ClipboardCut,
            ClipboardCut,
            ClipboardPaste,
            ClipboardPaste,
            Yank,
            Yank,
            Paste,
            PasteBefore,
            PasteBefore,
            NormalMode,
            InsertMode,
            InsertFirstNonBlank,
            Append,
            AppendEndOfLine,
            ToggleVisualMode,
            ToggleLinewiseVisualMode,
            ToggleBlockwiseVisualMode,
            DuplicateLineUp,
            DuplicateLineDown,
            NormalizeLineEndings,
        ];
        let mut seed = 3u64;
        let mut below = |n: usize| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) as usize) % n
        };
        for round in 0..20_000 {
            let ending = ["\n", "\r\n"][below(2)];
            let pieces = [
                "a", "é", "あ", "😀", "e\u{301}", " ", "\t", "(", ending, ending,
            ];
            let text: String = (0..below(16)).map(|_| pieces[below(10)]).collect();
            let mut buffer = Buffer::new(&text);
            buffer.set_line_ending(match ending {
                "\n" => LineEnding::Lf,
                _ => LineEnding::CrLf,
            });
            let mut cursor = Cursor::new(normal(0), None, None);
            let mut clipboard = Copied::default();
            let mut register = Register::default();
            let mut did = Vec::new();
            for _ in 0..8 {
                let text = buffer.text().to_string();
                if did.is_empty() || below(2) == 0 {
                    let mut stop = || {
                        let at = below(text.len() + 1);
                        let at = (0..=at).rev().find(|&at| text.is_char_boundary(at));
                        let at = at.unwrap();
                        let inside_ending =
                            text[..at].ends_with('\r') && text[at..].starts_with('\n');
                        at - usize::from(inside_ending)
                    };
                    let (a, b, c, d) = (stop(), stop(), stop(), stop());
                    let (e, f) = (stop(), stop());
                    cursor.mode = match below(9) {
                        0 => normal(a),
                        1 => regions(&[(a, a), (b, b), (c, c)]),
                        2 => regions(&[(a, a), (b, c), (d, d)]),
                        3 => regions(&[(a, b), (c, d)]),
                        4 => regions(&[(a, a), (b, c), (d, e)]),
                        5 => regions(&[(a, a), (b, c), (d, e), (f, f)]),
                        6 => regions(&[(a, b), (c, d), (e, f)]),
                        _ => CursorMode::Visual {
                            start: a,
                            end: b,
                            mode: [
                                VisualMode::Normal,
                                VisualMode::Linewise,
                                VisualMode::Blockwise,
                            ][below(3)],
                            affinity: CursorAffinity::Backward,
                        },
                    };
                }
                let cmd = commands[below(commands.len())].clone();
                did.push(format!("{cmd:?} on {text:?} at {:?}", cursor.mode));
                let what = format!("round {round}: {}", did.last().unwrap());
                // What is cut: each selection, and each caret's line, a place in two of them once.
                let cut = match (&cmd, &cursor.mode) {
                    (ClipboardCut, CursorMode::Insert(selection)) => {
                        let mut taken = vec![false; text.len()];
                        for region in selection.regions() {
                            let mut range = region.min()..region.max();
                            if region.is_caret() {
                                range.start =
                                    text[..range.start].rfind('\n').map_or(0, |at| at + 1);
                                range.end += text[range.end..]
                                    .find('\n')
                                    .map_or(text.len() - range.end, |at| at + 1);
                            }
                            taken[range].fill(true);
                        }
                        let left = text.bytes().zip(&taken).filter(|(_, taken)| !**taken);
                        let left = left.map(|(byte, _)| byte).collect();
                        Some(String::from_utf8(left).unwrap())
                    }
                    _ => None,
                };
                let before = cursor.mode.clone();
                let run = std::panic::AssertUnwindSafe(|| {
                    Action::do_edit(
                        &mut cursor,
                        &mut buffer,
                        &cmd,
                        &mut clipboard,
                        &mut register,
                        CONF,
                    )
                });
                let deltas = std::panic::catch_unwind(run);
                assert!(deltas.is_ok(), "{what}");
                if deltas.is_ok_and(|deltas| !deltas.is_empty()) {
                    buffer.set_cursor_before(before);
                    buffer.set_cursor_after(cursor.mode.clone());
                }
                let now = buffer.text().to_string();
                if let Some(left) = cut {
                    assert_eq!(now, left, "{what}");
                }
                for (start, end, _) in cursor.regions_iter() {
                    assert!(
                        now.is_char_boundary(start) && now.is_char_boundary(end),
                        "{what}: {:?} in {now:?}",
                        cursor.mode
                    );
                }
                if let CursorMode::Insert(selection) = &cursor.mode {
                    for pair in selection.regions().windows(2) {
                        assert!(
                            pair[0].max() <= pair[1].min(),
                            "{what}: {selection:?} overlaps"
                        );
                    }
                }
            }
        }
    }

    // TODO(dbuga): add tests duplicating selections (multiple line blocks)
}
