//! Movement logic for the editor.

use floem_editor_core::{
    buffer::rope_text::{RopeText, RopeTextVal},
    command::MultiSelectionCommand,
    cursor::{ColPosition, Cursor, CursorAffinity, CursorMode},
    mode::{Mode, MotionMode, VisualMode},
    movement::{LinePosition, Movement},
    register::Register,
    selection::{SelRegion, Selection},
    soft_tab::{SnapDirection, snap_to_soft_tab},
};

use super::{
    Editor,
    actions::CommonAction,
    visual_line::{RVLine, ResolvedWrap, VLineInfo},
};

/// Move a selection region by a given movement.
///
/// Much of the time, this will just be a matter of moving the cursor, but
/// some movements may depend on the current selection.
fn move_region(
    view: &Editor,
    region: &SelRegion,
    count: usize,
    modify: bool,
    movement: &Movement,
    mode: Mode,
) -> SelRegion {
    let (count, region) = if count >= 1 && !modify && !region.is_caret() {
        // If we're not a caret, and we are moving left/up or right/down, we want to move
        // the cursor to the left or right side of the selection.
        // Ex: `|abc|` -> left/up arrow key -> `|abc`
        // Ex: `|abc|` -> right/down arrow key -> `abc|`
        // and it doesn't matter which direction the selection is going, so we use min/max
        match movement {
            Movement::Left | Movement::Up => {
                let leftmost = region.min();
                (
                    count - 1,
                    SelRegion::new(leftmost, leftmost, region.affinity, region.horiz),
                )
            }
            Movement::Right | Movement::Down => {
                let rightmost = region.max();
                (
                    count - 1,
                    SelRegion::new(rightmost, rightmost, region.affinity, region.horiz),
                )
            }
            _ => (count, *region),
        }
    } else {
        (count, *region)
    };

    let mut affinity = region.affinity;

    let (end, horiz) = move_offset(
        view,
        region.end,
        region.horiz.as_ref(),
        &mut affinity,
        count,
        movement,
        mode,
    );
    let start = match modify {
        true => region.start,
        false => end,
    };
    SelRegion::new(start, end, affinity, horiz)
}

pub fn move_selection(
    view: &Editor,
    selection: &Selection,
    count: usize,
    modify: bool,
    movement: &Movement,
    mode: Mode,
) -> Selection {
    let mut new_selection = Selection::new();
    for region in selection.regions() {
        new_selection.add_region(move_region(view, region, count, modify, movement, mode));
    }
    new_selection
}

// TODO: It would probably fit the overall logic better if affinity was immutable and it just returned the new affinity!
pub fn move_offset(
    view: &Editor,
    offset: usize,
    horiz: Option<&ColPosition>,
    affinity: &mut CursorAffinity,
    count: usize,
    movement: &Movement,
    mode: Mode,
) -> (usize, Option<ColPosition>) {
    let (new_offset, horiz) = match movement {
        Movement::Left => {
            let new_offset = move_left(view, offset, affinity, mode, count);

            (new_offset, None)
        }
        Movement::Right => {
            let new_offset = move_right(view, offset, affinity, mode, count);

            (new_offset, None)
        }
        Movement::Up => {
            let (new_offset, horiz) = move_up(view, offset, affinity, horiz.cloned(), mode, count);

            (new_offset, Some(horiz))
        }
        Movement::Down => {
            let (new_offset, horiz) =
                move_down(view, offset, affinity, horiz.cloned(), mode, count);

            (new_offset, Some(horiz))
        }
        Movement::DocumentStart => {
            // Put it before any inlay hints at the very start
            *affinity = CursorAffinity::Backward;
            (0, Some(ColPosition::Start))
        }
        Movement::DocumentEnd => {
            let (new_offset, horiz) = document_end(view.rope_text(), affinity, mode);

            (new_offset, Some(horiz))
        }
        Movement::FirstNonBlank => {
            let (new_offset, horiz) = first_non_blank(view, affinity, offset);

            (new_offset, Some(horiz))
        }
        Movement::StartOfLine => {
            let (new_offset, horiz) = start_of_line(view, affinity, offset);

            (new_offset, Some(horiz))
        }
        Movement::EndOfLine => {
            let (new_offset, horiz) = end_of_line(view, affinity, offset, mode);

            (new_offset, Some(horiz))
        }
        Movement::Line(position) => {
            let (new_offset, horiz) = to_line(view, offset, horiz.cloned(), mode, position);

            (new_offset, Some(horiz))
        }
        Movement::Offset(offset) => {
            let text = view.text();
            let new_offset = if *offset < text.len() {
                text.prev_grapheme_offset(*offset + 1).unwrap()
            } else {
                text.len()
            };
            (new_offset, None)
        }
        Movement::WordEndForward => {
            let new_offset =
                view.rope_text()
                    .move_n_wordends_forward(offset, count, mode == Mode::Insert);
            (new_offset, None)
        }
        Movement::WordForward => {
            let new_offset = view.rope_text().move_n_words_forward(offset, count);
            (new_offset, None)
        }
        Movement::WordBackward => {
            let new_offset = view.rope_text().move_n_words_backward(offset, count, mode);
            (new_offset, None)
        }
        Movement::NextUnmatched(char) => {
            let new_offset = view.doc().find_unmatched(offset, false, *char);

            (new_offset, None)
        }
        Movement::PreviousUnmatched(char) => {
            let new_offset = view.doc().find_unmatched(offset, true, *char);

            (new_offset, None)
        }
        Movement::MatchPairs => {
            let new_offset = view.doc().find_matching_pair(offset);

            (new_offset, None)
        }
        Movement::ParagraphForward => {
            let new_offset = view.rope_text().move_n_paragraphs_forward(offset, count);

            (new_offset, None)
        }
        Movement::ParagraphBackward => {
            let new_offset = view.rope_text().move_n_paragraphs_backward(offset, count);

            (new_offset, None)
        }
    };

    let new_offset = correct_crlf(&view.rope_text(), new_offset);

    (new_offset, horiz)
}

/// If the offset is at `\r|\n` then move it back.
fn correct_crlf(text: &RopeTextVal, offset: usize) -> usize {
    if offset == 0 || offset == text.len() {
        return offset;
    }

    let mut cursor = floem_rope::Cursor::new(text.text(), offset);
    if cursor.peek_next_codepoint() == Some('\n') && cursor.prev_codepoint() == Some('\r') {
        return offset - 1;
    }

    offset
}

fn atomic_soft_tab_width_for_offset(ed: &Editor, offset: usize) -> Option<usize> {
    let line = ed.line_of_offset(offset);
    let style = ed.style();
    if style.atomic_soft_tabs(ed.id(), line) {
        Some(style.tab_width(ed.id(), line))
    } else {
        None
    }
}

/// Move the offset to the left by `count` amount.
///
/// If `soft_tab_width` is `Some` (and greater than 1) then the offset will snap to the soft tab.
fn move_left(
    ed: &Editor,
    offset: usize,
    affinity: &mut CursorAffinity,
    mode: Mode,
    count: usize,
) -> usize {
    let rope_text = ed.rope_text();
    let mut new_offset = rope_text.move_left(offset, mode, count);

    if let Some(soft_tab_width) = atomic_soft_tab_width_for_offset(ed, offset)
        && soft_tab_width > 1
    {
        new_offset = snap_to_soft_tab(
            rope_text.text(),
            new_offset,
            SnapDirection::Left,
            soft_tab_width,
        );
    }

    *affinity = CursorAffinity::Forward;

    new_offset
}

/// Move the offset to the right by `count` amount.
/// If `soft_tab_width` is `Some` (and greater than 1) then the offset will snap to the soft tab.
fn move_right(
    view: &Editor,
    offset: usize,
    affinity: &mut CursorAffinity,
    mode: Mode,
    count: usize,
) -> usize {
    let rope_text = view.rope_text();
    let mut new_offset = rope_text.move_right(offset, mode, count);

    if let Some(soft_tab_width) = atomic_soft_tab_width_for_offset(view, offset)
        && soft_tab_width > 1
    {
        new_offset = snap_to_soft_tab(
            rope_text.text(),
            new_offset,
            SnapDirection::Right,
            soft_tab_width,
        );
    }

    *affinity = CursorAffinity::Backward;

    new_offset
}

/// Lays out `line` if it can have several rows. One that is not laid out counts as one row.
fn lay_out_rows(view: &Editor, line: usize) {
    let has_rows = || {
        let separators = ['\u{2028}', '\u{2029}'];
        let phantom = view.phantom_text(line).text;
        view.rope_text().line_content(line).contains(separators)
            || phantom
                .iter()
                .any(|p| p.text.contains(['\n', '\r']) || p.text.contains(separators))
    };
    let wraps = view.current_lines().wrap() != ResolvedWrap::None;
    if line <= view.last_line() && (wraps || has_rows()) {
        view.text_layout(line);
    }
}

fn find_prev_rvline(view: &Editor, start: RVLine, count: usize) -> Option<RVLine> {
    if count == 0 {
        return Some(start);
    }

    // We can't just directly subtract count because of multi-line phantom text.
    // As just subtracting count wouldn't properly skip over the phantom lines.
    // So we have to search backwards for the previous line that has real content.
    let mut info = None;
    let mut found_count = 0;
    let mut line = start.line;
    let mut rows = view.iter_rvlines(true, start).skip(1);
    loop {
        lay_out_rows(view, line.saturating_sub(1));
        let Some(prev_info) = rows.next() else {
            break;
        };
        line = prev_info.rvline.line;
        if prev_info.is_empty_phantom() {
            // We skip any phantom text lines in our consideration
            continue;
        }

        // Otherwise we found a real line.
        found_count += 1;

        if found_count == count {
            // If we've completed all the count instances then we're done
            info = Some(prev_info);
            break;
        }
        // Otherwise we continue on to find the previous line with content before that.
    }

    info.map(|info| info.rvline)
}

/// Move the offset up by `count` amount.
///
/// `count` may be zero, because moving up in a selection just jumps to the start of the selection.
fn move_up(
    view: &Editor,
    offset: usize,
    affinity: &mut CursorAffinity,
    horiz: Option<ColPosition>,
    mode: Mode,
    count: usize,
) -> (usize, ColPosition) {
    view.text_layout(view.line_of_offset(offset));
    let rvline = view.rvline_of_offset(offset, *affinity);
    if rvline.line == 0 && rvline.line_index == 0 {
        // Zeroth line
        let horiz = horiz
            .unwrap_or_else(|| ColPosition::Col(view.line_point_of_offset(offset, *affinity).x));

        *affinity = CursorAffinity::Backward;

        return (0, horiz);
    }

    let Some(rvline) = find_prev_rvline(view, rvline, count) else {
        // Zeroth line
        let horiz = horiz
            .unwrap_or_else(|| ColPosition::Col(view.line_point_of_offset(offset, *affinity).x));

        *affinity = CursorAffinity::Backward;

        return (0, horiz);
    };

    let horiz =
        horiz.unwrap_or_else(|| ColPosition::Col(view.line_point_of_offset(offset, *affinity).x));
    let col = view.rvline_horiz_col(rvline, &horiz, mode != Mode::Normal);
    let new_offset = view.offset_of_line_col(rvline.line, col);

    let info = view.rvline_info(rvline);

    *affinity = if new_offset == info.interval.start {
        CursorAffinity::Forward
    } else {
        CursorAffinity::Backward
    };

    (new_offset, horiz)
}

/// Move down for when the cursor is on the last visual line.
fn move_down_last_rvline(
    view: &Editor,
    offset: usize,
    affinity: &mut CursorAffinity,
    horiz: Option<ColPosition>,
    mode: Mode,
) -> (usize, ColPosition) {
    let rope_text = view.rope_text();

    let last_line = rope_text.last_line();
    let new_offset = rope_text.line_end_offset(last_line, mode != Mode::Normal);

    // We should appear after any phantom text at the very end of the line.
    *affinity = CursorAffinity::Forward;

    let horiz =
        horiz.unwrap_or_else(|| ColPosition::Col(view.line_point_of_offset(offset, *affinity).x));

    (new_offset, horiz)
}

fn find_next_rvline_info(
    view: &Editor,
    offset: usize,
    start: RVLine,
    count: usize,
) -> Option<VLineInfo<()>> {
    // We can't just directly add count because of multi-line phantom text.
    // These lines are 'not there' and also don't have any position that can be moved into
    // (unlike phantom text that is mixed with real text)
    // So we have to search forward for the next line that has real content.
    // The typical iteration count for this is 1, and even after that it is usually only a handful.
    let mut found_count = 0;
    let mut rows = view.iter_rvlines(false, start);
    let mut line = start.line;
    loop {
        lay_out_rows(view, line + 1);
        let next_info = rows.next()?;
        line = next_info.rvline.line;
        if count == 0 {
            return Some(next_info);
        }

        if next_info.is_empty_phantom() {
            // We skip any phantom text lines in our consideration
            // TODO: Would this skip over an empty line?
            continue;
        }

        if next_info.interval.start < offset || next_info.rvline == start {
            // If we're on or before our current visual line then we skip it
            continue;
        }

        // Otherwise we found a real line.
        found_count += 1;

        if found_count == count {
            // If we've completed all the count instances then we're done
            return Some(next_info);
        }
        // Otherwise we continue on to find the next line with content after that.
    }
}

/// Move the offset down by `count` amount.
///
/// `count` may be zero, because moving down in a selection just jumps to the end of the selection.
fn move_down(
    view: &Editor,
    offset: usize,
    affinity: &mut CursorAffinity,
    horiz: Option<ColPosition>,
    mode: Mode,
    count: usize,
) -> (usize, ColPosition) {
    view.text_layout(view.line_of_offset(offset));
    let rvline = view.rvline_of_offset(offset, *affinity);

    let Some(info) = find_next_rvline_info(view, offset, rvline, count) else {
        // There was no next entry, this typically means that we would go past the end if we went
        // further
        return move_down_last_rvline(view, offset, affinity, horiz, mode);
    };

    // TODO(minor): is this the right affinity?
    let horiz =
        horiz.unwrap_or_else(|| ColPosition::Col(view.line_point_of_offset(offset, *affinity).x));

    let col = view.rvline_horiz_col(info.rvline, &horiz, mode != Mode::Normal);

    let new_offset = view.offset_of_line_col(info.rvline.line, col);

    *affinity = if new_offset == info.interval.start {
        // The column was zero so we shift it to be at the line itself.
        // This lets us move down to an empty - for example - next line and appear at the
        // start of that line without coinciding with the offset at the end of the previous line.
        CursorAffinity::Forward
    } else {
        CursorAffinity::Backward
    };

    (new_offset, horiz)
}

fn document_end(
    rope_text: impl RopeText,
    affinity: &mut CursorAffinity,
    mode: Mode,
) -> (usize, ColPosition) {
    let last_offset = rope_text.offset_line_end(rope_text.len(), mode != Mode::Normal);

    // Put it past any inlay hints directly at the end
    *affinity = CursorAffinity::Forward;

    (last_offset, ColPosition::End)
}

fn first_non_blank(
    view: &Editor,
    affinity: &mut CursorAffinity,
    offset: usize,
) -> (usize, ColPosition) {
    view.text_layout(view.line_of_offset(offset));
    let info = view.rvline_info_of_offset(offset, *affinity);
    let non_blank_offset = info.first_non_blank_character(&view.text_prov());
    let start_line_offset = info.interval.start;
    // TODO: is this always the correct affinity? It might be desirable for the very first character on a wrapped line?
    *affinity = CursorAffinity::Forward;

    if offset > non_blank_offset {
        // Jump to the first non-whitespace character if we're strictly after it
        (non_blank_offset, ColPosition::FirstNonBlank)
    } else {
        // If we're at the start of the line, also jump to the first not blank
        if start_line_offset == offset {
            (non_blank_offset, ColPosition::FirstNonBlank)
        } else {
            // Otherwise, jump to the start of the line
            (start_line_offset, ColPosition::Start)
        }
    }
}

fn start_of_line(
    view: &Editor,
    affinity: &mut CursorAffinity,
    offset: usize,
) -> (usize, ColPosition) {
    view.text_layout(view.line_of_offset(offset));
    let rvline = view.rvline_of_offset(offset, *affinity);
    let new_offset = view.offset_of_rvline(rvline);
    // TODO(minor): if the line has zero characters, it should probably be forward affinity but
    // other cases might be better as backwards?
    *affinity = CursorAffinity::Forward;

    (new_offset, ColPosition::Start)
}

fn end_of_line(
    view: &Editor,
    affinity: &mut CursorAffinity,
    offset: usize,
    mode: Mode,
) -> (usize, ColPosition) {
    view.text_layout(view.line_of_offset(offset));
    let info = view.rvline_info_of_offset(offset, *affinity);
    let new_col = info.last_col(&view.text_prov(), mode != Mode::Normal);
    *affinity = if new_col == 0 {
        CursorAffinity::Forward
    } else {
        CursorAffinity::Backward
    };

    let new_offset = view.offset_of_line_col(info.rvline.line, new_col);

    (new_offset, ColPosition::End)
}

fn to_line(
    view: &Editor,
    offset: usize,
    horiz: Option<ColPosition>,
    mode: Mode,
    position: &LinePosition,
) -> (usize, ColPosition) {
    let rope_text = view.rope_text();

    // TODO(minor): Should this use rvline?
    let line = match position {
        LinePosition::Line(line) => (line - 1).min(rope_text.last_line()),
        LinePosition::First => 0,
        LinePosition::Last => rope_text.last_line(),
    };
    // TODO(minor): is this the best affinity?
    let horiz = horiz.unwrap_or_else(|| {
        ColPosition::Col(
            view.line_point_of_offset(offset, CursorAffinity::Backward)
                .x,
        )
    });
    let col = view.line_horiz_col(line, &horiz, mode != Mode::Normal);
    let new_offset = rope_text.offset_of_line_col(line, col);

    (new_offset, horiz)
}

/// Move the current cursor.
///
/// This will signal-update the document for some motion modes.
pub fn move_cursor(
    ed: &Editor,
    action: &dyn CommonAction,
    cursor: &mut Cursor,
    movement: &Movement,
    count: usize,
    modify: bool,
    register: &mut Register,
) {
    match cursor.mode {
        CursorMode::Normal {
            offset,
            mut affinity,
        } => {
            let count = if let Some(motion_mode) = cursor.motion_mode.as_ref() {
                count.max(motion_mode.count())
            } else {
                count
            };
            let (new_offset, horiz) = move_offset(
                ed,
                offset,
                cursor.horiz.as_ref(),
                &mut affinity,
                count,
                movement,
                Mode::Normal,
            );
            if let Some(motion_mode) = cursor.motion_mode.clone() {
                let (moved_new_offset, _) = move_offset(
                    ed,
                    new_offset,
                    None,
                    &mut affinity,
                    1,
                    &Movement::Right,
                    Mode::Insert,
                );
                let range = match movement {
                    Movement::EndOfLine | Movement::WordEndForward => offset..moved_new_offset,
                    Movement::MatchPairs => {
                        if new_offset > offset {
                            offset..moved_new_offset
                        } else {
                            moved_new_offset..new_offset
                        }
                    }
                    _ => offset..new_offset,
                };
                action.exec_motion_mode(
                    ed,
                    cursor,
                    motion_mode,
                    range,
                    movement.is_vertical(),
                    register,
                );
                cursor.motion_mode = None;
            } else {
                cursor.mode = CursorMode::Normal {
                    offset: new_offset,
                    affinity,
                };
                cursor.horiz = horiz;
            }
        }
        CursorMode::Visual {
            start,
            end,
            mode,
            mut affinity,
        } => {
            let (new_offset, horiz) = move_offset(
                ed,
                end,
                cursor.horiz.as_ref(),
                &mut affinity,
                count,
                movement,
                Mode::Visual(VisualMode::Normal),
            );
            cursor.mode = CursorMode::Visual {
                start,
                end: new_offset,
                mode,
                affinity,
            };
            cursor.horiz = horiz;
        }
        CursorMode::Insert(ref selection) => {
            let selection = move_selection(ed, selection, count, modify, movement, Mode::Insert);
            cursor.set_insert(selection);
        }
    }
}

pub fn do_multi_selection(view: &Editor, cursor: &mut Cursor, cmd: &MultiSelectionCommand) {
    use MultiSelectionCommand::*;
    let rope_text = view.rope_text();

    match cmd {
        SelectUndo => {
            if let CursorMode::Insert(_) = cursor.mode.clone() {
                if let Some(selection) = cursor.history_selections.last().cloned() {
                    cursor.mode = CursorMode::Insert(selection);
                }
                cursor.history_selections.pop();
            }
        }
        InsertCursorAbove => {
            if let CursorMode::Insert(mut selection) = cursor.mode.clone() {
                let (offset, mut affinity) = selection
                    .first()
                    .map(|s| (s.end, s.affinity))
                    .unwrap_or((0, CursorAffinity::Backward));

                let (new_offset, _) = move_offset(
                    view,
                    offset,
                    cursor.horiz.as_ref(),
                    &mut affinity,
                    1,
                    &Movement::Up,
                    Mode::Insert,
                );
                if new_offset != offset {
                    selection.add_region(SelRegion::new(new_offset, new_offset, affinity, None));
                }
                cursor.set_insert(selection);
            }
        }
        InsertCursorBelow => {
            if let CursorMode::Insert(mut selection) = cursor.mode.clone() {
                let (offset, mut affinity) = selection
                    .last()
                    .map(|s| (s.end, s.affinity))
                    .unwrap_or((0, CursorAffinity::Backward));

                let (new_offset, _) = move_offset(
                    view,
                    offset,
                    cursor.horiz.as_ref(),
                    &mut affinity,
                    1,
                    &Movement::Down,
                    Mode::Insert,
                );
                if new_offset != offset {
                    selection.add_region(SelRegion::new(new_offset, new_offset, affinity, None));
                }
                cursor.set_insert(selection);
            }
        }
        InsertCursorEndOfLine => {
            if let CursorMode::Insert(selection) = cursor.mode.clone() {
                let mut new_selection = Selection::new();
                for region in selection.regions() {
                    let (start_line, _) = rope_text.offset_to_line_col(region.min());
                    let (end_line, end_col) = rope_text.offset_to_line_col(region.max());
                    for line in start_line..end_line + 1 {
                        let offset = if line == end_line {
                            rope_text.offset_of_line_col(line, end_col)
                        } else {
                            rope_text.line_end_offset(line, true)
                        };
                        new_selection.add_region(SelRegion::new(
                            offset,
                            offset,
                            CursorAffinity::Backward,
                            None,
                        ));
                    }
                }
                cursor.set_insert(new_selection);
            }
        }
        SelectCurrentLine => {
            if let CursorMode::Insert(selection) = cursor.mode.clone() {
                let mut new_selection = Selection::new();
                for region in selection.regions() {
                    let start_line = rope_text.line_of_offset(region.min());
                    let start = rope_text.offset_of_line(start_line);
                    let end_line = rope_text.line_of_offset(region.max());
                    let end = rope_text.offset_of_line(end_line + 1);
                    new_selection.add_region(SelRegion::new(
                        start,
                        end,
                        CursorAffinity::Backward,
                        None,
                    ));
                }
                cursor.set_insert(new_selection);
            }
        }
        SelectAllCurrent | SelectNextCurrent | SelectSkipCurrent => {
            // TODO: How should we handle these?
            // The specific common editor behavior is to use the editor's find
            // to do these finds and use it for the selections.
            // However, we haven't included a `find` in floem-editor
        }
        SelectAll => {
            let new_selection = Selection::region(0, rope_text.len(), CursorAffinity::Forward);
            cursor.set_insert(new_selection);
        }
    }
}

pub fn do_motion_mode(
    ed: &Editor,
    action: &dyn CommonAction,
    cursor: &mut Cursor,
    motion_mode: MotionMode,
    register: &mut Register,
) {
    if let Some(cached_motion_mode) = cursor.motion_mode.take() {
        // If it's the same MotionMode discriminant, continue, count is cached in the old motion_mode.
        if core::mem::discriminant(&cached_motion_mode) == core::mem::discriminant(&motion_mode) {
            let offset = cursor.offset();
            action.exec_motion_mode(
                ed,
                cursor,
                cached_motion_mode,
                offset..offset,
                true,
                register,
            );
        }
    } else {
        cursor.motion_mode = Some(motion_mode);
    }
}

#[cfg(test)]
mod tests {
    use std::{ops::Range, rc::Rc};

    use floem_editor_core::{
        buffer::rope_text::{RopeText, RopeTextVal},
        cursor::{ColPosition, CursorAffinity},
        editor::EditType,
        mode::Mode,
        selection::Selection,
    };
    use floem_reactive::{RwSignal, Scope, SignalUpdate, SignalWith};
    use floem_rope::Rope;
    use peniko::kurbo::{Point, Rect, Size};
    use ui_events::keyboard::Modifiers;

    use crate::{
        headless::TestRoot,
        platform::Instant,
        style::Style,
        text::Affinity,
        views::editor::{
            EditorStyle, WrapProp,
            command::{Command, CommandExecuted},
            id::EditorId,
            movement::{
                correct_crlf, end_of_line, first_non_blank, move_down, move_up, start_of_line,
            },
            phantom_text::{PhantomText, PhantomTextKind, PhantomTextLine},
            text::{Document, DocumentPhantom, Preedit, PreeditData, SimpleStyling, WrapMethod},
            text_document::TextDocument,
            view::cursor_caret,
            visual_line::RVLine,
        },
    };

    use super::Editor;

    type Step = fn(
        &Editor,
        usize,
        &mut CursorAffinity,
        Option<ColPosition>,
        Mode,
        usize,
    ) -> (usize, ColPosition);

    fn make_ed(text: &str) -> Editor {
        let cx = Scope::new();
        let doc = Rc::new(TextDocument::new(cx, text));
        let style = Rc::new(SimpleStyling::new());
        let editor = Editor::new(cx, doc, style, false);
        editor
            .viewport
            .set(Rect::ZERO.with_size(Size::new(f64::MAX, f64::MAX)));
        editor
    }

    #[test]
    fn an_unmatched_bracket_is_where_the_caret_goes_and_goes_on_from() {
        let ed = make_ed("\u{5b57}(a (b) c) d) e");
        let find = |offset, previous, bracket| ed.doc().find_unmatched(offset, previous, bracket);
        let text = ed.rope_text().text().to_string();
        let at = |n| text.match_indices(')').nth(n).unwrap().0;
        assert_eq!(find(4, false, ')'), at(1));
        assert_eq!(find(at(1), false, ')'), at(2), "from the one it is on");
        assert_eq!(find(at(0), false, ')'), at(1));
        assert_eq!(find(3, false, ')'), at(1), "from an open one");
        assert_eq!(find(at(2), false, ')'), at(2), "nothing more");
        assert_eq!(find(text.len(), false, ')'), text.len());
        assert_eq!(find(at(1), true, '('), 3);
        assert_eq!(find(3, true, '('), 3);
    }

    // Tests for movement logic.
    // Many of the locations that use affinity are unsure of the specifics, and should only be
    // assumed to be mostly kinda correct.

    #[test]
    fn test_correct_crlf() {
        let text = Rope::from("hello\nworld");
        let text = RopeTextVal::new(text);
        assert_eq!(correct_crlf(&text, 0), 0);
        assert_eq!(correct_crlf(&text, 5), 5);
        assert_eq!(correct_crlf(&text, 6), 6);
        assert_eq!(correct_crlf(&text, text.len()), text.len());

        let text = Rope::from("hello\r\nworld");
        let text = RopeTextVal::new(text);
        assert_eq!(correct_crlf(&text, 0), 0);
        assert_eq!(correct_crlf(&text, 5), 5);
        assert_eq!(correct_crlf(&text, 6), 5);
        assert_eq!(correct_crlf(&text, 7), 7);
        assert_eq!(correct_crlf(&text, text.len()), text.len());
    }

    #[test]
    fn test_end_of_line() {
        let _root = TestRoot::new();
        let ed = make_ed("abc\ndef\nghi");
        let mut aff = CursorAffinity::Backward;
        assert_eq!(end_of_line(&ed, &mut aff, 0, Mode::Insert).0, 3);
        assert_eq!(aff, CursorAffinity::Backward);
        assert_eq!(end_of_line(&ed, &mut aff, 1, Mode::Insert).0, 3);
        assert_eq!(aff, CursorAffinity::Backward);
        assert_eq!(end_of_line(&ed, &mut aff, 3, Mode::Insert).0, 3);
        assert_eq!(aff, CursorAffinity::Backward);

        assert_eq!(end_of_line(&ed, &mut aff, 4, Mode::Insert).0, 7);
        assert_eq!(end_of_line(&ed, &mut aff, 5, Mode::Insert).0, 7);
        assert_eq!(end_of_line(&ed, &mut aff, 7, Mode::Insert).0, 7);

        let ed = make_ed("abc\r\ndef\r\nghi");
        let mut aff = CursorAffinity::Forward;
        assert_eq!(end_of_line(&ed, &mut aff, 0, Mode::Insert).0, 3);
        assert_eq!(aff, CursorAffinity::Backward);

        assert_eq!(end_of_line(&ed, &mut aff, 1, Mode::Insert).0, 3);
        assert_eq!(aff, CursorAffinity::Backward);
        assert_eq!(end_of_line(&ed, &mut aff, 3, Mode::Insert).0, 3);
        assert_eq!(aff, CursorAffinity::Backward);

        assert_eq!(end_of_line(&ed, &mut aff, 5, Mode::Insert).0, 8);
        assert_eq!(end_of_line(&ed, &mut aff, 6, Mode::Insert).0, 8);
        assert_eq!(end_of_line(&ed, &mut aff, 7, Mode::Insert).0, 8);
        assert_eq!(end_of_line(&ed, &mut aff, 8, Mode::Insert).0, 8);

        let ed = make_ed("testing\r\nAbout\r\nblah");
        let mut aff = CursorAffinity::Backward;
        assert_eq!(end_of_line(&ed, &mut aff, 0, Mode::Insert).0, 7);
    }

    #[test]
    fn test_move_down() {
        let _root = TestRoot::new();
        let ed = make_ed("abc\n\n\ndef\n\nghi");

        let mut aff = CursorAffinity::Forward;

        assert_eq!(move_down(&ed, 0, &mut aff, None, Mode::Insert, 1).0, 4);

        let (offset, horiz) = move_down(&ed, 1, &mut aff, None, Mode::Insert, 1);
        assert_eq!(offset, 4);
        assert!(matches!(horiz, ColPosition::Col(_)));
        let (offset, horiz) = move_down(&ed, 4, &mut aff, Some(horiz), Mode::Insert, 1);
        assert_eq!(offset, 5);
        assert!(matches!(horiz, ColPosition::Col(_)));
        let (offset, _) = move_down(&ed, 5, &mut aff, Some(horiz), Mode::Insert, 1);
        // Moving down with a horiz starting from position 1 on first line will put cursor at
        // (approximately) position 1 on the next line with content they arrive at
        assert_eq!(offset, 7);
    }

    #[test]
    fn test_move_up() {
        let _root = TestRoot::new();
        let ed = make_ed("abc\n\n\ndef\n\nghi");

        let mut aff = CursorAffinity::Forward;

        assert_eq!(move_up(&ed, 0, &mut aff, None, Mode::Insert, 1).0, 0);

        let (offset, horiz) = move_up(&ed, 7, &mut aff, None, Mode::Insert, 1);
        assert_eq!(offset, 5);
        assert!(matches!(horiz, ColPosition::Col(_)));
        let (offset, horiz) = move_up(&ed, 5, &mut aff, Some(horiz), Mode::Insert, 1);
        assert_eq!(offset, 4);
        assert!(matches!(horiz, ColPosition::Col(_)));
        let (offset, _) = move_up(&ed, 4, &mut aff, Some(horiz), Mode::Insert, 1);
        // Moving up with a horiz starting from position 1 on first line will put cursor at
        // (approximately) position 1 on the next line with content they arrive at
        assert_eq!(offset, 1);
    }

    /// Lines whose first word goes to the row below the indent at some widths, each with its
    /// phantom text and where that is.
    const INDENTED: [(&str, Option<(usize, &str)>); 5] = [
        (
            "            serde_json::to_value(Response {}).unwrap();",
            None,
        ),
        ("\t\tserde_json::to_value(Response {}).unwrap();", None),
        (
            "            serde_json::to_value(Response {}).unwrap();",
            Some((12, "value: ")),
        ),
        (
            "            serde_json::to_value(Response {}).unwrap();",
            Some((33, "value: ")),
        ),
        (
            "            serde_json::to_value(Response {}).unwrap();   ",
            Some((6, "  ")),
        ),
    ];

    /// Lines with a word that is longer than a row at some widths, each with its phantom text and
    /// where that is.
    fn long_words() -> Vec<(String, Option<(usize, &'static str)>)> {
        vec![
            ("x".repeat(60), None),
            ("ilWm".repeat(15), None),
            (format!("a {} b", "x".repeat(60)), None),
            (format!("    {}  ", "x".repeat(60)), None),
            (format!("{}\t{}", "x".repeat(7), "y".repeat(50)), None),
            ("\u{6f22}\u{5b57}".repeat(20), None),
            ("\u{1f600}".repeat(40), None),
            (
                "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}".repeat(8),
                None,
            ),
            ("e\u{301}".repeat(40), None),
            ("x".repeat(60), Some((30, "value: "))),
            ("x".repeat(60), Some((30, "valuevaluevaluevaluevalue"))),
            ("x".repeat(60), Some((60, " after"))),
        ]
    }

    /// An editor of `line` and a line below it, wrapped at `width`.
    fn make_wrapped(line: &str, phantom: Option<(usize, &str)>, width: f64) -> Editor {
        make_phantom(&format!("{line}\nnext"), 0, phantom, width)
    }

    /// An editor of `text`, wrapped at `width`, with phantom text in the line that starts at
    /// `start`.
    fn make_phantom(
        text: &str,
        start: usize,
        phantom: Option<(usize, &str)>,
        width: f64,
    ) -> Editor {
        let ed = make_ed(text);
        if let Some((offset, text)) = phantom {
            ed.doc().preedit().preedit.set(Some(Preedit {
                text: text.to_string(),
                cursor: None,
                offset: start + offset,
            }));
        }
        if width < f64::MAX {
            let width = width as f32;
            let style = Style::new().set(WrapProp, WrapMethod::WrapWidth { width });
            ed.es.update(|es| {
                es.read_explicit(&style, &Instant::now(), &mut false);
            });
        }
        ed.viewport.set(Rect::new(0.0, 0.0, 500.0, 1000.0));
        ed.text_layout(0);
        ed.text_layout(1);
        ed
    }

    /// The text of each row that `line` is drawn on, up to the last with something to see.
    fn drawn_rows(ed: &Editor, line: usize) -> Vec<Range<usize>> {
        let layout = ed.text_layout(line);
        let text = layout.text.text();
        let last_seen = text.trim_end().len().saturating_sub(1);
        (0..)
            .map_while(|row| layout.text.visual_line_text_range(row))
            .take_while(|row| row.start <= last_seen)
            .collect()
    }

    /// How wide the indent of `line` is, and all of the line, in the font of this machine.
    fn measure(line: &str, phantom: Option<(usize, &str)>) -> (f64, f64) {
        let layout = make_wrapped(line, phantom, f64::MAX).text_layout(0);
        let text = layout.text.text();
        let x_of = |col| layout.text.cursor_point(col, Affinity::Upstream).x;
        (
            x_of(text.len() - text.trim_start().len()),
            x_of(text.trim_end().len()),
        )
    }

    /// Runs `check` on each line of `INDENTED` at each width, with what to call it, how wide its
    /// indent is and the number of rows it is drawn on, and holds that the indent had a row of
    /// its own at some widths.
    ///
    /// The indent is alone at the widths below that of the indent and the first word together: a
    /// step of a quarter of the indent meets some whatever the font.
    fn at_each_width(check: impl Fn(&Editor, &str, f64, usize)) {
        let _root = TestRoot::new();
        for (line, phantom) in INDENTED {
            let mut alone = 0;
            let (indent, whole) = measure(line, phantom);
            let step = indent / 4.0;
            let widths = (2..)
                .map(|n| f64::from(n) * step)
                .take_while(|width| *width < whole + 2.0 * step);
            for width in widths {
                let ed = make_wrapped(line, phantom, width);
                let rows = drawn_rows(&ed, 0);
                let text = ed.text_layout(0).text.text().to_string();
                alone += usize::from(rows.len() > 1 && text[rows[0].clone()].trim().is_empty());
                let what = format!("{text:?} at {width}, rows {rows:?}");
                check(&ed, &what, indent, rows.len());
            }
            assert!(
                alone > 2,
                "{line:?}: the indent is a row of its own at {alone} widths"
            );
        }
        for (line, phantom) in long_words() {
            let mut broken = 0;
            let letter = measure("x", None).1;
            for n in 2..30 {
                let width = letter * (1.3 * f64::from(n) + 0.5);
                let ed = make_wrapped(&line, phantom, width);
                let rows = drawn_rows(&ed, 0);
                let text = ed.text_layout(0).text.text().to_string();
                broken += rows
                    .iter()
                    .filter(|row| !text[..row.end].ends_with([' ', '\t']) && row.end < text.len())
                    .count();
                let what = format!("{text:?} at {width}, rows {rows:?}");
                check(&ed, &what, 4.0 * letter, rows.len());
            }
            assert!(broken > 10, "{line:?}: {broken} rows end inside a word");
        }
    }

    #[test]
    fn a_line_has_the_rows_it_is_drawn_on() {
        at_each_width(|ed, what, _, rows| {
            let layout = ed.text_layout(0);
            assert_eq!(layout.line_count(), rows, "{what}: count");
            assert_eq!(layout.start_layout_cols().count(), rows, "{what}: starts");
            assert_eq!(
                layout.layout_cols(ed.text_prov(), 0).count(),
                rows,
                "{what}: columns"
            );
            let line_height = f64::from(ed.line_height(0));
            let next = ed
                .screen_lines
                .with_untracked(|lines| lines.info(RVLine::new(1, 0)))
                .expect("the next line is on screen");
            assert_eq!(next.vline_y, rows as f64 * line_height, "{what}: next line");
            let next_rows = ed.text_layout(1).line_count();
            assert_eq!(
                ed.last_vline().get() + 1,
                rows + next_rows,
                "{what}: all rows"
            );
        });
    }

    #[test]
    fn the_caret_goes_through_every_row_of_a_wrapped_indented_line() {
        at_each_width(|ed, what, _, rows| {
            let row_of = |offset, affinity| {
                let row = ed.rvline_of_offset(offset, affinity);
                if row.line == 0 {
                    let layout = ed.text_layout(0);
                    let y = ed.line_point_of_offset(offset, affinity).y as f32;
                    let drawn = layout.text.visual_line_y(row.line_index).expect("a row");
                    assert_eq!(
                        y, drawn,
                        "{what}: {offset} {affinity:?} is drawn on its row"
                    );
                }
                (row.line, row.line_index)
            };
            let mut affinity = CursorAffinity::Forward;
            let (mut offset, mut horiz) = (1, None);
            // The caret passes over a row of phantom text alone.
            let mut expected: Vec<_> = (0..rows)
                .filter(|row| !ed.rvline_info(RVLine::new(0, *row)).is_empty_phantom())
                .map(|row| (0, row))
                .collect();
            expected.push((1, 0));
            let mut down = vec![row_of(offset, affinity)];
            for _ in 1..expected.len() {
                let (to, x) = move_down(ed, offset, &mut affinity, horiz, Mode::Insert, 1);
                (offset, horiz) = (to, Some(x));
                down.push(row_of(offset, affinity));
            }
            assert_eq!(down, expected, "{what}: down");

            let mut up = vec![row_of(offset, affinity)];
            for _ in 1..expected.len() {
                let (to, x) = move_up(ed, offset, &mut affinity, horiz, Mode::Insert, 1);
                (offset, horiz) = (to, Some(x));
                up.push(row_of(offset, affinity));
            }
            expected.reverse();
            assert_eq!(up, expected, "{what}: up");
        });
    }

    #[test]
    fn the_caret_goes_through_centred_lines_one_after_another_at_each_width() {
        let _root = TestRoot::new();
        let text = [
            &format!("{}Apache License", " ".repeat(33)),
            &format!("{}Version 2.0, January 2004", " ".repeat(27)),
            &format!("{}http://www.apache.org/licenses/", " ".repeat(24)),
            "",
            "   TERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION",
            "plain",
        ]
        .join("\n");
        let last_line = text.lines().count() - 1;
        let ed = make_ed(&text);
        let line_height = f64::from(ed.line_height(0));
        let mut alone = 0;
        let longest = measure(text.lines().nth(4).unwrap(), None).1;
        // Wider and narrower in turn, so that no row may stay from the width before.
        for part in [1.7, 0.5, 1.1, 0.35, 0.6, 0.27, 0.8, 0.5, 1.7] {
            let width = longest * part;
            ed.viewport.set(Rect::new(0.0, 0.0, width, 2000.0));
            let rows: Vec<_> = (0..=last_line)
                .flat_map(|line| (0..drawn_rows(&ed, line).len()).map(move |row| (line, row)))
                .collect();
            alone += rows
                .iter()
                .filter(|(line, row)| *line < 3 && *row > 0)
                .count();
            assert_eq!(ed.last_vline().get() + 1, rows.len(), "{width}: rows");

            // The row the caret is on, by where it is drawn: in the window and in its line.
            let drawn_on = |offset, affinity| {
                let line = ed.line_of_offset(offset);
                let layout = ed.text_layout(line);
                let y = ed.line_point_of_offset(offset, affinity).y as f32;
                let row = (0..).find(|row| layout.text.visual_line_y(*row) == Some(y));
                let top = ed.points_of_offset(offset, affinity).0.y;
                let row = (line, row.expect("on a row"));
                let expected = rows.iter().position(|shown| *shown == row).expect("a row");
                assert_eq!(top, expected as f64 * line_height, "{width}: {offset}");
                row
            };
            for start in [1, 40] {
                let mut affinity = CursorAffinity::Forward;
                let (mut offset, mut horiz) = (start, None);
                let first = rows
                    .iter()
                    .position(|row| *row == drawn_on(offset, affinity))
                    .unwrap();
                let mut down = vec![drawn_on(offset, affinity)];
                for _ in first + 1..rows.len() {
                    let (to, x) = move_down(&ed, offset, &mut affinity, horiz, Mode::Insert, 1);
                    (offset, horiz) = (to, Some(x));
                    down.push(drawn_on(offset, affinity));
                }
                assert_eq!(down, rows[first..], "{width}: down from {start}");
                let mut up = vec![drawn_on(offset, affinity)];
                for _ in 1..rows.len() {
                    let (to, x) = move_up(&ed, offset, &mut affinity, horiz, Mode::Insert, 1);
                    (offset, horiz) = (to, Some(x));
                    up.push(drawn_on(offset, affinity));
                }
                up.reverse();
                assert_eq!(up, rows, "{width}: up again after {start}");
            }
            // A click on each row finds that row.
            for (at, row) in rows.iter().enumerate() {
                let y = (at as f64 + 0.5) * line_height;
                let (offset, _, affinity) =
                    ed.offset_of_point(Mode::Insert, Point::new(longest * 0.07, y));
                assert_eq!(drawn_on(offset, affinity), *row, "{width}: a click");
            }
        }
        assert!(alone > 0, "the centred lines wrapped");
    }

    #[test]
    fn home_end_and_a_click_stay_on_their_row_of_a_wrapped_indented_line() {
        at_each_width(|ed, what, indent, rows| {
            let line_height = f64::from(ed.line_height(0));
            for row in 0..rows {
                let info = ed.rvline_info(RVLine::new(0, row));
                if info.is_empty_phantom() {
                    continue;
                }
                let y = (row as f64 + 0.5) * line_height;
                for x in [0.0, indent / 4.0, indent * 0.8, indent * 50.0] {
                    let (at, _, affinity) = ed.offset_of_point(Mode::Insert, Point::new(x, y));
                    let on = ed.rvline_of_offset(at, affinity);
                    assert_eq!(on, info.rvline, "{what}: a click at {x} on row {row}");

                    let mut end = affinity;
                    let (to, _) = end_of_line(ed, &mut end, at, Mode::Insert);
                    assert_eq!(to, info.interval.end, "{what}: End on row {row}");
                    assert_eq!(ed.rvline_of_offset(to, end), on, "{what}: End on row {row}");

                    let mut home = affinity;
                    let (to, _) = start_of_line(ed, &mut home, at);
                    assert_eq!(to, info.interval.start, "{what}: Home on row {row}");
                    assert_eq!(
                        ed.rvline_of_offset(to, home),
                        on,
                        "{what}: Home on row {row}"
                    );
                }
            }
        });
    }

    #[test]
    fn end_goes_behind_the_whitespace_a_line_ends_in() {
        let _root = TestRoot::new();
        let lines = [
            "",
            " ",
            "   ",
            "\t",
            "ab",
            "ab ",
            "ab  ",
            "ab    ",
            "ab\t",
            "ab \t ",
            "\u{5d0}\u{5d1}  ",
        ];
        let phantoms = [
            None,
            Some((0, "hint")),
            Some((usize::MAX, "hint")),
            Some((usize::MAX, "hint  ")),
            Some((2, "hint")),
            Some((2, "a\nb")),
        ];
        for line in lines {
            for (phantom, ending) in phantoms
                .iter()
                .flat_map(|p| ["", "\n", "\r\n"].map(|e| (p, e)))
            {
                let phantom = phantom.map(|(at, text)| (line.len().min(at), text));
                for wrap in [10_000.0, f64::MAX] {
                    for laid_out in [true, false] {
                        let ed = make_phantom(&format!("one\n{line}{ending}"), 4, phantom, wrap);
                        if !laid_out {
                            ed.current_lines().clear_unchanged();
                        }
                        let what = format!("{line:?}{ending:?}, {phantom:?}, {wrap}, {laid_out}");
                        let end = |mode, from| {
                            let mut affinity = CursorAffinity::Forward;
                            end_of_line(&ed, &mut affinity, from, mode).0 - 4
                        };
                        assert_eq!(
                            end(Mode::Insert, 4 + line.len()),
                            line.len(),
                            "{what}, there"
                        );
                        if phantom.is_some_and(|(_, text)| text.contains('\n')) {
                            continue;
                        }
                        assert_eq!(end(Mode::Insert, 4), line.len(), "{what}");
                        let last = line.char_indices().last().map_or(0, |(at, _)| at);
                        assert_eq!(end(Mode::Normal, 4), last, "{what}, normal");

                        let mut affinity = CursorAffinity::Backward;
                        let horiz = Some(ColPosition::End);
                        let (to, _) = move_down(&ed, 3, &mut affinity, horiz, Mode::Insert, 1);
                        assert_eq!(to - 4, line.len(), "{what}, down");
                        let behind = Point::new(900.0, 1.5 * f64::from(ed.line_height(0)));
                        let (to, inside, _) = ed.offset_of_point(Mode::Insert, behind);
                        assert_eq!((to - 4, inside), (line.len(), false), "{what}, a click");
                    }
                }
            }
        }
    }

    #[test]
    fn end_goes_behind_the_whitespace_after_the_last_row_alone() {
        let _root = TestRoot::new();
        let letter = measure("x", None).1;
        for line in ["xxx xxx   xxx   ", "xxx xxx   xxx\t", "xxx xxx   xxx "] {
            let ed = make_wrapped(line, None, 4.5 * letter);
            let ends = [0, 1, 2].map(|row| ed.rvline_info(RVLine::new(0, row)).interval.end);
            assert_eq!(ends, [4, 7, line.len()], "{line:?}");
            let mut affinity = CursorAffinity::Forward;
            let (to, _) = end_of_line(&ed, &mut affinity, 11, Mode::Insert);
            assert_eq!(to, line.len(), "{line:?}");
            assert_eq!(ed.rvline_of_offset(to, affinity), RVLine::new(0, 2));
        }
    }

    #[test]
    fn whitespace_at_the_end_of_a_line_has_no_row_of_its_own() {
        let _root = TestRoot::new();
        let spaces = " ".repeat(200);
        let width = 2.0 * measure("word", None).1;
        for (line, rows) in [("", 1), ("   ", 1), (&*spaces, 1), ("\t\t", 1)] {
            let ed = make_wrapped(line, None, width);
            let layout = ed.text_layout(0);
            assert_eq!(layout.line_count(), rows, "{line:?}: count");
            assert_eq!(
                layout.start_layout_cols().collect::<Vec<_>>(),
                vec![0; rows],
                "{line:?}: starts"
            );
        }
        let ed = make_wrapped(&format!("word{spaces}"), None, width);
        assert_eq!(ed.text_layout(0).line_count(), 1, "trailing spaces");
        assert_eq!(ed.last_vline().get(), 1, "trailing spaces");
    }

    /// Lines out of the view are often not laid out, as after a change of width or a jump.
    #[test]
    fn a_move_knows_the_rows_of_a_line_that_was_not_laid_out() {
        let _root = TestRoot::new();
        let in_view = "x\n".repeat(50);
        let line = "a row of words ".repeat(20);
        let text = format!("{in_view}{line}\n{line}");
        let first = in_view.len();
        let second = first + line.len() + 1;
        let go = |ed: &Editor, what, rows| {
            let affinity = &mut CursorAffinity::Backward;
            let mode = Mode::Insert;
            let (to, _) = match what {
                "up in a line" => move_up(ed, second - 2, affinity, None, mode, 1),
                "up from another line" => move_up(ed, second, affinity, None, mode, 1),
                "up over rows" => move_up(ed, second, affinity, None, mode, 3),
                "down in a line" => move_down(ed, first, affinity, None, mode, 1),
                "down from another line" => move_down(ed, first - 1, affinity, None, mode, 2),
                "down over a line" => move_down(ed, first, affinity, None, mode, rows + 3),
                "start of the row" => start_of_line(ed, affinity, second - 2),
                "Home" => first_non_blank(ed, affinity, second - 2),
                "End" => end_of_line(ed, affinity, first, mode),
                _ => unreachable!(),
            };
            to
        };
        for what in [
            "up in a line",
            "up from another line",
            "up over rows",
            "down in a line",
            "down from another line",
            "down over a line",
            "start of the row",
            "Home",
            "End",
        ] {
            let [laid_out, ed] = [true, false].map(|all| {
                let ed = make_phantom(&text, 0, None, 200.0);
                ed.viewport.set(Rect::new(0.0, 0.0, 500.0, 100.0));
                ed.current_lines().clear_unchanged();
                if all {
                    (0..ed.num_lines()).for_each(|line| drop(ed.text_layout(line)));
                }
                ed
            });
            let rows = laid_out.text_layout(50).line_count();
            assert!(rows > 3, "{rows} rows");
            assert_eq!(go(&ed, what, rows), go(&laid_out, what, rows), "{what}");
        }
    }

    #[test]
    fn the_caret_is_drawn_in_its_row_of_a_line_that_was_not_laid_out() {
        let _root = TestRoot::new();
        let line = "a row of words ".repeat(20);
        let affinity = CursorAffinity::Backward;
        let ed = make_wrapped(&line, None, 200.0);
        let last = RVLine::new(0, ed.text_layout(0).line_count() - 1);
        assert!(last.line_index > 3, "{last:?}");
        let at = ed.rvline_info(last).interval.start + 1;
        let of_caret = || cursor_caret(&ed, at, false, affinity).rvline;
        let place = || ed.points_of_offset(at, affinity).0;
        // What the screen shows is read before the layouts go.
        ed.screen_lines.with_untracked(|_| ());
        ed.current_lines().clear_unchanged();
        assert_eq!(of_caret(), last);
        ed.current_lines().clear_unchanged();
        let y = place().y;
        assert_eq!(y, place().y);
        let above = last.line_index as f64 * f64::from(ed.line_height(0));
        assert!(y > above - 1.0, "{y}, {above} above the row");
    }

    #[test]
    fn a_step_lays_out_no_line_but_the_next() {
        let _root = TestRoot::new();
        let line = format!("{}\n", "a row of words ".repeat(5));
        let ed = make_wrapped(&line.repeat(100), None, 200.0);
        ed.viewport.set(Rect::new(0.0, 0.0, 500.0, 0.0));
        ed.current_lines().clear_unchanged();
        let laid_out = || {
            let lines = (0..ed.num_lines()).filter(|line| ed.try_get_text_layout(*line).is_some());
            lines.count()
        };
        for (name, from) in [("down", 50), ("up", 40)] {
            let mut offset = line.len() * from;
            let (mut horiz, mut affinity) = (None, CursorAffinity::Forward);
            ed.text_layout(from);
            for n in 0..60 {
                let before = laid_out();
                let step = if name == "up" { move_up } else { move_down };
                let to = step(&ed, offset, &mut affinity, horiz, Mode::Insert, 1);
                (offset, horiz) = (to.0, Some(to.1));
                let new = laid_out() - before;
                assert!(new <= 1, "{name}, step {n}: {new} lines");
            }
            let passed = ed.line_of_offset(offset).abs_diff(from);
            assert!(passed > 10, "{name}: {passed} lines");
        }
    }

    /// A document with this phantom text in line 60.
    struct Hinted(TextDocument, &'static str);
    impl Document for Hinted {
        fn text(&self) -> Rope {
            self.0.text()
        }
        fn cache_rev(&self) -> RwSignal<u64> {
            self.0.cache_rev()
        }
        fn preedit(&self) -> PreeditData {
            self.0.preedit()
        }
        fn run_command(
            &self,
            ed: &Editor,
            cmd: &Command,
            count: Option<usize>,
            modifiers: Modifiers,
        ) -> CommandExecuted {
            self.0.run_command(ed, cmd, count, modifiers)
        }
        fn receive_char(&self, ed: &Editor, c: &str) {
            self.0.receive_char(ed, c)
        }
        fn edit(&self, iter: &mut dyn Iterator<Item = (Selection, &str)>, edit_type: EditType) {
            self.0.edit(iter, edit_type)
        }
    }
    impl DocumentPhantom for Hinted {
        fn phantom_text(&self, _: EditorId, _: &EditorStyle, line: usize) -> PhantomTextLine {
            let hint = PhantomText {
                kind: PhantomTextKind::InlayHint,
                col: 1,
                affinity: None,
                text: self.1.to_string(),
                font_size: None,
                fg: None,
                bg: None,
                under_line: None,
            };
            let text = (line == 60).then_some(hint).into_iter().collect();
            PhantomTextLine { text }
        }
    }

    #[test]
    fn lines_that_do_not_wrap_are_passed_without_a_layout() {
        let _root = TestRoot::new();
        let mut lines = ["word"; 100];
        lines[62] = "\u{2028}d";
        let text = lines.map(|line| format!("{line}\n")).concat();
        let make = |hint| {
            let cx = Scope::new();
            let doc = Rc::new(Hinted(TextDocument::new(cx, &*text), hint));
            let ed = Editor::new(cx, doc, Rc::new(SimpleStyling::new()), false);
            let style = Style::new().set(WrapProp, WrapMethod::None);
            ed.es.update(|es| {
                es.read_explicit(&style, &Instant::now(), &mut false);
            });
            ed.viewport.set(Rect::new(0.0, 0.0, 500.0, 0.0));
            ed.current_lines().clear_unchanged();
            ed
        };
        let laid_out = |ed: &Editor, line| ed.try_get_text_layout(line).is_some();
        let ways = [(move_down as Step, 50), (move_up, 70)];
        let hints = ["a\nb", "a\rb", "a\u{2028}b", "a\u{2029}b"];
        for ((step, from), hint) in ways.iter().flat_map(|way| hints.map(|hint| (*way, hint))) {
            let to = |ed: &Editor| {
                let affinity = &mut CursorAffinity::Backward;
                step(ed, from * 5, affinity, None, Mode::Insert, 20).0
            };
            let (ed, all) = (make(hint), make(hint));
            (0..100).for_each(|line| drop(all.text_layout(line)));
            let rows = [60, 62].map(|line| all.text_layout(line).line_count());
            assert_eq!(rows, [2, 2], "{hint:?}");
            assert_eq!(to(&ed), to(&all), "from {from}, {hint:?}");
            assert!(laid_out(&ed, 60) && laid_out(&ed, 62));
            let passed = (55..66).filter(|line| ![60, 62].contains(line) && laid_out(&ed, *line));
            assert_eq!(passed.count(), 0, "from {from}");
        }
    }

    /// A letter of phantom text has no offset of its own: a click on it goes to the end of the
    /// text that is nearer.
    #[test]
    fn a_click_in_phantom_text_goes_to_its_nearer_end() {
        let _root = TestRoot::new();
        let line = "x".repeat(60);
        for (hint, width, atomic) in [
            ("value".repeat(12), 100.0, false),
            ("value".repeat(12), 100.0, true),
            ("value".repeat(12), f64::MAX, false),
            (" a hint of words".repeat(4), 100.0, false),
        ] {
            let ed = make_wrapped(&line, Some((30, &hint)), width);
            if atomic {
                let style = SimpleStyling::builder().atomic_soft_tabs(true).build();
                ed.style.set(Rc::new(style));
            }
            ed.screen_lines.with_untracked(|_| ());
            let layout = ed.text_layout(0);
            let height = f64::from(ed.line_height(0));
            let mut sides = Vec::new();
            let rows: Vec<_> = (0..)
                .map_while(|row| layout.text.visual_line_text_range(row))
                .collect();
            for col in 30..30 + hint.len() {
                let row = rows.iter().position(|row| row.contains(&col)).unwrap();
                let from = layout.text.cursor_point(col, Affinity::Downstream).x;
                let to = layout.text.cursor_point(col + 1, Affinity::Upstream).x;
                // A space at the end of a row hangs past it.
                if to < from + 1.0 || to > width {
                    continue;
                }
                for x in [from + 0.2, to - 0.2] {
                    let point = Point::new(x, (row as f64 + 0.5) * height);
                    let (offset, _, affinity) = ed.offset_of_point(Mode::Insert, point);
                    assert_eq!(offset, 30, "{hint:?} at {width}, {col}");
                    sides.push(affinity == CursorAffinity::Forward);
                }
            }
            let what = format!("{hint:?} at {width}, atomic {atomic}: {sides:?}");
            assert!(!sides[0] && sides[sides.len() - 1], "{what}");
            assert!(sides.is_sorted(), "{what}");
        }
    }

    #[test]
    fn a_caret_in_a_blank_line_with_phantom_breaks_alone_is_in_that_line() {
        let _root = TestRoot::new();
        for hint in ["\n", "\n\n", "\r\n"] {
            for width in [90.0, f64::MAX] {
                for (text, start) in [("\nnext\nmore", 0), ("", 0), ("ab\n\nnext", 3)] {
                    let ed = make_phantom(text, start, Some((0, hint)), width);
                    ed.screen_lines.with_untracked(|_| ());
                    let line = ed.line_of_offset(start);
                    let height = f64::from(ed.line_height(0));
                    for affinity in [CursorAffinity::Backward, CursorAffinity::Forward] {
                        let what = format!("{hint:?} at {width} in {text:?}, {affinity:?}");
                        let row = ed.rvline_of_offset(start, affinity);
                        assert_eq!(row, RVLine::new(line, 0), "{what}");
                        let (top, _) = ed.points_of_offset(start, affinity);
                        assert_eq!(top.y, line as f64 * height, "{what}");
                    }
                }
            }
        }
    }
}
