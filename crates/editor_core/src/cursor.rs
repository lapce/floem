use lapce_xi_rope::{RopeDelta, Transformer};
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use crate::{
    buffer::{Buffer, rope_text::RopeText},
    mode::{Mode, MotionMode, VisualMode},
    register::RegisterData,
    selection::{InsertDrift, SelRegion, Selection},
};

#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ColPosition {
    FirstNonBlank,
    Start,
    End,
    Col(f64),
}

/// How many earlier selections a cursor keeps for `SelectUndo`.
const MAX_HISTORY: usize = 100;

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct Cursor {
    pub mode: CursorMode,
    pub horiz: Option<ColPosition>,
    pub motion_mode: Option<MotionMode>,
    pub history_selections: Vec<Selection>,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum CursorMode {
    Normal {
        offset: usize,
        affinity: CursorAffinity,
    },
    Visual {
        start: usize,
        end: usize,
        mode: VisualMode,
        affinity: CursorAffinity,
    },
    Insert(Selection),
}

struct RegionsIter<'c> {
    cursor_mode: &'c CursorMode,
    idx: usize,
}

impl Iterator for RegionsIter<'_> {
    type Item = (usize, usize, CursorAffinity);

    fn next(&mut self) -> Option<Self::Item> {
        match self.cursor_mode {
            &CursorMode::Normal { offset, affinity } => (self.idx == 0).then(|| {
                self.idx = 1;
                (offset, offset, affinity)
            }),
            &CursorMode::Visual {
                start,
                end,
                affinity,
                ..
            } => (self.idx == 0).then(|| {
                self.idx = 1;
                (start, end, affinity)
            }),
            CursorMode::Insert(selection) => {
                let next = selection.regions().get(self.idx).map(
                    |&SelRegion {
                         start,
                         end,
                         affinity,
                         ..
                     }| (start, end, affinity),
                );

                if next.is_some() {
                    self.idx += 1;
                }

                next
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let total_len = match self.cursor_mode {
            CursorMode::Normal { .. } | CursorMode::Visual { .. } => 1,
            CursorMode::Insert(selection) => selection.len(),
        };
        let len = total_len - self.idx;

        (len, Some(len))
    }
}

impl ExactSizeIterator for RegionsIter<'_> {}

impl CursorMode {
    pub fn offset(&self) -> usize {
        match &self {
            CursorMode::Normal { offset, .. } => *offset,
            CursorMode::Visual { end, .. } => *end,
            CursorMode::Insert(selection) => selection.get_cursor_offset(),
        }
    }

    pub fn start_offset(&self) -> usize {
        match &self {
            CursorMode::Normal { offset, .. } => *offset,
            CursorMode::Visual { start, .. } => *start,
            CursorMode::Insert(selection) => selection.first().map(|s| s.start).unwrap_or(0),
        }
    }

    pub fn affinity(&self) -> CursorAffinity {
        match &self {
            CursorMode::Normal { affinity, .. } => *affinity,
            CursorMode::Visual { affinity, .. } => *affinity,
            CursorMode::Insert(selection) => selection.get_cursor_affinity(),
        }
    }

    pub fn regions_iter(
        &self,
    ) -> impl ExactSizeIterator<Item = (usize, usize, CursorAffinity)> + '_ {
        RegionsIter {
            cursor_mode: self,
            idx: 0,
        }
    }
}

/// Decides how the cursor should be placed around special areas of text.
///
/// Ex:
/// ```rust,ignore
/// let j =            // soft linewrap
/// 1 + 2 + 3;
/// ```
/// where `let j = ` has the issue that there's two positions you might want your cursor to be:
/// `let j = |` or `|1 + 2 + 3;`
///
/// These are the same offset in the text, but it feels more natural to have it move in a certain
/// way.
/// If you're at `let j =| ` and you press the right-arrow key, then it uses your backwards
/// affinity to keep you on the line at `let j = |`.
///
/// If you're at `1| + 2 + 3;` and you press the left-arrow key, then it uses your forwards affinity
/// to keep you on the line at `|1 + 2 + 3;`.
///
/// For other special text, like inlay hints, this can also apply.
///
/// ```rust,ignore
/// let j<: String> = ...
/// ```
/// where `<: String>` is our inlay hint, then
///
/// `let |j<: String> =` and you press the right-arrow key, then it uses your backwards affinity to
/// keep you on the same side of the hint, `let j|<: String>`.
///
/// `let j<: String> |=` and you press the right-arrow key, then it uses your forwards affinity to
/// keep you on the same side of the hint, `let j<: String>| =`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum CursorAffinity {
    /// `<: String>|`
    Forward,
    /// `|<: String>`
    Backward,
}
impl CursorAffinity {
    pub fn invert(&self) -> Self {
        match self {
            CursorAffinity::Forward => CursorAffinity::Backward,
            CursorAffinity::Backward => CursorAffinity::Forward,
        }
    }
}

impl Cursor {
    pub fn new(
        mode: CursorMode,
        horiz: Option<ColPosition>,
        motion_mode: Option<MotionMode>,
    ) -> Self {
        Self {
            mode,
            horiz,
            motion_mode,
            history_selections: Vec::new(),
        }
    }

    pub fn origin(modal: bool) -> Self {
        Self::new(
            if modal {
                CursorMode::Normal {
                    offset: 0,
                    affinity: CursorAffinity::Backward,
                }
            } else {
                CursorMode::Insert(Selection::caret(0, CursorAffinity::Backward))
            },
            None,
            None,
        )
    }

    pub fn offset(&self) -> usize {
        self.mode.offset()
    }

    pub fn start_offset(&self) -> usize {
        self.mode.start_offset()
    }

    pub fn affinity(&self) -> CursorAffinity {
        self.mode.affinity()
    }

    pub fn set_latest_affinity(&mut self, affinity: CursorAffinity) {
        match &mut self.mode {
            CursorMode::Normal { affinity: aff, .. } => {
                *aff = affinity;
            }
            CursorMode::Visual { affinity: aff, .. } => {
                *aff = affinity;
            }
            CursorMode::Insert(selection) => {
                if let Some(region) = selection.last_inserted_mut() {
                    region.affinity = affinity;
                }
            }
        }
    }

    pub fn regions_iter(
        &self,
    ) -> impl ExactSizeIterator<Item = (usize, usize, CursorAffinity)> + '_ {
        self.mode.regions_iter()
    }

    pub fn is_normal(&self) -> bool {
        matches!(&self.mode, CursorMode::Normal { .. })
    }

    pub fn is_insert(&self) -> bool {
        matches!(&self.mode, CursorMode::Insert(_))
    }

    pub fn is_visual(&self) -> bool {
        matches!(&self.mode, CursorMode::Visual { .. })
    }

    pub fn get_mode(&self) -> Mode {
        match &self.mode {
            CursorMode::Normal { .. } => Mode::Normal,
            CursorMode::Visual { mode, .. } => Mode::Visual(*mode),
            CursorMode::Insert(_) => Mode::Insert,
        }
    }

    /// Sets the mode. Leaving a selection in insert mode adds it to `history_selections`, which
    /// keeps the last 100.
    pub fn set_mode(&mut self, mode: CursorMode) {
        if let CursorMode::Insert(selection) = &self.mode {
            self.history_selections.push(selection.clone());
            let too_many = self.history_selections.len().saturating_sub(MAX_HISTORY);
            self.history_selections.drain(..too_many);
        }
        self.mode = mode;
    }

    pub fn set_insert(&mut self, selection: Selection) {
        self.set_mode(CursorMode::Insert(selection));
    }

    pub fn update_selection(&mut self, buffer: &Buffer, selection: Selection) {
        match self.mode {
            CursorMode::Normal { .. } | CursorMode::Visual { .. } => {
                let offset = selection.min_offset();
                let offset = buffer.offset_line_end(offset, false).min(offset);
                self.mode = CursorMode::Normal {
                    offset,
                    affinity: CursorAffinity::Forward,
                };
            }
            CursorMode::Insert(_) => {
                self.mode = CursorMode::Insert(selection);
            }
        }
    }

    /// The lines and the first and last columns of a blockwise selection. An end inside a line
    /// ending is at the end of its line, so there is always a line that reaches the first column.
    fn block(
        text: &impl RopeText,
        start: usize,
        end: usize,
    ) -> (std::ops::RangeInclusive<usize>, usize, usize) {
        let [(first, a), (last, b)] = [start.min(end), start.max(end)].map(|offset| {
            let (line, col) = text.offset_to_line_col(offset);
            (line, col.min(text.line_end_col(line, true)))
        });
        (first..=last, a.min(b), a.max(b))
    }

    /// Where a blockwise selection whose last column is `right` ends on `line`: after the
    /// character at that column, or at the end of the line.
    fn block_end(&self, text: &impl RopeText, line: usize, right: usize) -> usize {
        let line_end = text.line_end_offset(line, true);
        match self.horiz {
            Some(ColPosition::End) => line_end,
            _ => text.next_grapheme_offset(text.offset_of_line_col(line, right), 1, line_end),
        }
    }

    pub fn edit_selection(&self, text: &impl RopeText) -> Selection {
        match &self.mode {
            CursorMode::Insert(selection) => selection.clone(),
            CursorMode::Normal { offset, .. } => {
                // On an empty line there is no character under the cursor.
                let line_end = text.offset_line_end(*offset, true);
                Selection::region(
                    *offset,
                    text.next_grapheme_offset(*offset, 1, line_end.max(*offset)),
                    CursorAffinity::Backward,
                )
            }
            CursorMode::Visual {
                start, end, mode, ..
            } => match mode {
                VisualMode::Normal => Selection::region(
                    *start.min(end),
                    text.next_grapheme_offset(*start.max(end), 1, text.len()),
                    CursorAffinity::Backward,
                ),
                VisualMode::Linewise => {
                    let start_offset = text.offset_of_line(text.line_of_offset(*start.min(end)));
                    let end_offset = text.offset_of_line(text.line_of_offset(*start.max(end)) + 1);
                    Selection::region(start_offset, end_offset, CursorAffinity::Backward)
                }
                VisualMode::Blockwise => {
                    let mut selection = Selection::new();
                    let (block_lines, left, right) = Self::block(text, *start, *end);
                    for line in block_lines {
                        let max_col = text.line_end_col(line, true);
                        if left > max_col {
                            continue;
                        }
                        let left = text.offset_of_line_col(line, left);
                        let right = self.block_end(text, line, right);
                        selection.add_region(SelRegion::new(
                            left,
                            right,
                            CursorAffinity::Backward,
                            None,
                        ));
                    }
                    selection
                }
            },
        }
    }

    /// Moves the cursor, and the earlier selections it keeps, to where `delta` moved the text
    /// they stand at.
    pub fn apply_delta(&mut self, delta: &RopeDelta) {
        self.transform(delta, true);
    }

    /// [`Self::apply_delta`], with what stands where text was put in before that text unless
    /// `after`.
    pub(crate) fn transform(&mut self, delta: &RopeDelta, after: bool) {
        for selection in &mut self.history_selections {
            *selection = selection.apply_delta(delta, after, InsertDrift::Default);
        }
        match &self.mode {
            CursorMode::Normal { offset, affinity } => {
                let mut transformer = Transformer::new(delta);
                let new_offset = transformer.transform(*offset, after);
                self.mode = CursorMode::Normal {
                    offset: new_offset,
                    affinity: *affinity,
                };
            }
            CursorMode::Visual {
                start,
                end,
                mode,
                affinity,
            } => {
                let mut transformer = Transformer::new(delta);
                let start = transformer.transform(*start, false);
                let end = transformer.transform(*end, after);
                self.mode = CursorMode::Visual {
                    start,
                    end,
                    mode: *mode,
                    affinity: *affinity,
                };
            }
            CursorMode::Insert(selection) => {
                let selection = selection.apply_delta(delta, after, InsertDrift::Default);
                self.mode = CursorMode::Insert(selection);
            }
        }
        self.horiz = None;
    }

    pub fn yank(&self, text: &impl RopeText) -> RegisterData {
        let (content, mode) = match &self.mode {
            CursorMode::Insert(selection) => {
                let mode = match selection.regions().iter().any(|r| r.is_caret()) {
                    true => VisualMode::Linewise,
                    false => VisualMode::Normal,
                };
                let mut content = "".to_string();
                for region in selection.with_whole_lines(text).regions() {
                    let region_content = text.slice_to_cow(region.min()..region.max());
                    if content.is_empty() {
                        content = region_content.to_string();
                    } else if content.ends_with('\n') {
                        content += &region_content;
                    } else {
                        content += "\n";
                        content += &region_content;
                    }
                }
                (content, mode)
            }
            CursorMode::Normal { .. } => {
                let under = self.edit_selection(text);
                (
                    text.slice_to_cow(under.min_offset()..under.max_offset())
                        .to_string(),
                    VisualMode::Normal,
                )
            }
            CursorMode::Visual {
                start, end, mode, ..
            } => match mode {
                VisualMode::Normal => (
                    text.slice_to_cow(
                        *start.min(end)..text.next_grapheme_offset(*start.max(end), 1, text.len()),
                    )
                    .to_string(),
                    VisualMode::Normal,
                ),
                VisualMode::Linewise => {
                    let start_offset = text.offset_of_line(text.line_of_offset(*start.min(end)));
                    let end_offset = text.offset_of_line(text.line_of_offset(*start.max(end)) + 1);
                    (
                        text.slice_to_cow(start_offset..end_offset).to_string(),
                        VisualMode::Linewise,
                    )
                }
                VisualMode::Blockwise => {
                    let mut lines = Vec::new();
                    let (block_lines, left, right) = Self::block(text, *start, *end);
                    for line in block_lines {
                        let max_col = text.line_end_col(line, true);
                        if left > max_col {
                            lines.push("".to_string());
                        } else {
                            let left = text.offset_of_line_col(line, left);
                            let right = self.block_end(text, line, right);
                            lines.push(text.slice_to_cow(left..right).to_string());
                        }
                    }
                    (lines.join("\n") + "\n", VisualMode::Blockwise)
                }
            },
        };
        RegisterData { content, mode }
    }

    /// Return the current selection start and end position for a
    /// Single cursor selection
    pub fn get_selection(&self) -> Option<(usize, usize)> {
        match &self.mode {
            CursorMode::Visual { start, end, .. } => Some((*start, *end)),
            CursorMode::Insert(selection) => selection
                .regions()
                .first()
                .map(|region| (region.start, region.end)),
            _ => None,
        }
    }

    pub fn get_line_col_char(&self, buffer: &Buffer) -> Option<(usize, usize, usize)> {
        match &self.mode {
            CursorMode::Normal { offset, .. } => {
                let ln_col = buffer.offset_to_line_col(*offset);
                Some((ln_col.0, ln_col.1, *offset))
            }
            CursorMode::Visual { start, end, .. } => {
                let v = buffer.offset_to_line_col(*start.min(end));
                Some((v.0, v.1, *start))
            }
            CursorMode::Insert(selection) => {
                if selection.regions().len() > 1 {
                    return None;
                }

                let x = selection.regions().first().unwrap();
                let v = buffer.offset_to_line_col(x.start);

                Some((v.0, v.1, x.start))
            }
        }
    }

    pub fn get_selection_count(&self) -> usize {
        match &self.mode {
            CursorMode::Insert(selection) => selection.regions().len(),
            _ => 0,
        }
    }

    pub fn set_offset(
        &mut self,
        offset: usize,
        affinity: CursorAffinity,
        modify: bool,
        new_cursor: bool,
    ) {
        match &self.mode {
            CursorMode::Normal {
                offset: old_offset, ..
            } => {
                if modify && *old_offset != offset {
                    self.mode = CursorMode::Visual {
                        start: *old_offset,
                        end: offset,
                        mode: VisualMode::Normal,
                        affinity,
                    };
                } else {
                    self.mode = CursorMode::Normal { offset, affinity };
                }
            }
            CursorMode::Visual { start, .. } => {
                if modify {
                    self.mode = CursorMode::Visual {
                        start: *start,
                        end: offset,
                        mode: VisualMode::Normal,
                        affinity,
                    };
                } else {
                    self.mode = CursorMode::Normal { offset, affinity };
                }
            }
            CursorMode::Insert(selection) => {
                if new_cursor {
                    let mut new_selection = selection.clone();

                    let delete_overlapping_carets =
                        |selection: &mut Selection, region: &SelRegion| {
                            let left = region.min().saturating_sub(1);
                            let right = region.max() + 1;
                            let neighbors = selection.regions_in_range(left, right);
                            let left_has_caret = neighbors.first().is_some_and(|r| r.is_caret());
                            let right_has_caret = neighbors.last().is_some_and(|r| r.is_caret());

                            if region.is_caret() || left_has_caret {
                                selection.delete_range(left, left + 2);
                            }

                            if region.is_caret() || right_has_caret {
                                selection.delete_range(left + 1, right);
                            }
                        };

                    if let (Some(mut region), true) =
                        (new_selection.last_inserted().cloned(), modify)
                    {
                        region.end = offset;
                        region.affinity = affinity;

                        // remove overlapping selections
                        new_selection.delete_range(region.min(), region.max());

                        // remove carets on the edges
                        delete_overlapping_carets(&mut new_selection, &region);

                        new_selection.add_region(region);
                    } else {
                        // add or remove a caret
                        let region = SelRegion::caret(offset, affinity);

                        delete_overlapping_carets(&mut new_selection, &region);

                        // add a caret only if no carets were removed or we have no selections
                        let prev_len = selection.regions().len();
                        let new_len = new_selection.regions().len();

                        if new_len == prev_len || new_len == 0 {
                            new_selection.add_region(region);
                        }
                    }

                    self.set_insert(new_selection);
                } else if modify {
                    let mut new_selection = Selection::new();
                    if let Some(region) = selection.first() {
                        let new_region = SelRegion::new(region.start, offset, affinity, None);
                        new_selection.add_region(new_region);
                    } else {
                        new_selection.add_region(SelRegion::new(offset, offset, affinity, None));
                    }
                    self.set_insert(new_selection);
                } else {
                    self.set_insert(Selection::caret(offset, affinity));
                }
            }
        }
    }

    pub fn add_region(
        &mut self,
        start: usize,
        end: usize,
        affinity: CursorAffinity,
        modify: bool,
        new_cursor: bool,
    ) {
        match &self.mode {
            CursorMode::Normal { .. } => {
                self.mode = CursorMode::Visual {
                    start,
                    end: end - 1,
                    mode: VisualMode::Normal,
                    affinity,
                };
            }
            CursorMode::Visual {
                start: old_start,
                end: old_end,
                ..
            } => {
                let forward = old_end >= old_start;
                let new_start = (*old_start).min(*old_end).min(start).min(end - 1);
                let new_end = (*old_start).max(*old_end).max(start).max(end - 1);
                let (new_start, new_end) = if forward {
                    (new_start, new_end)
                } else {
                    (new_end, new_start)
                };
                self.mode = CursorMode::Visual {
                    start: new_start,
                    end: new_end,
                    mode: VisualMode::Normal,
                    affinity,
                };
            }
            CursorMode::Insert(selection) => {
                let new_selection = if new_cursor {
                    let mut new_selection = selection.clone();
                    if modify {
                        let new_region = if let Some(last_inserted) = selection.last_inserted() {
                            last_inserted.merge_with(SelRegion::new(start, end, affinity, None))
                        } else {
                            SelRegion::new(start, end, affinity, None)
                        };
                        new_selection.replace_last_inserted_region(new_region);
                    } else {
                        new_selection.add_region(SelRegion::new(start, end, affinity, None));
                    }
                    new_selection
                } else if modify {
                    let mut new_selection = selection.clone();
                    new_selection.add_region(SelRegion::new(start, end, affinity, None));
                    new_selection
                } else {
                    Selection::region(start, end, affinity)
                };
                self.mode = CursorMode::Insert(new_selection);
            }
        }
    }
}

pub fn get_first_selection_after(
    cursor: &Cursor,
    buffer: &Buffer,
    delta: &RopeDelta,
) -> Option<Cursor> {
    let mut transformer = Transformer::new(delta);

    let offset = cursor.offset();
    let offset = transformer.transform(offset, false);
    let (ins, del) = delta.clone().factor();
    let ins = ins.transform_shrink(&del);
    for el in ins.els.iter() {
        match el {
            lapce_xi_rope::DeltaElement::Copy(b, e) => {
                // if b == e, ins.inserted_subset() will panic
                if b == e {
                    return None;
                }
            }
            lapce_xi_rope::DeltaElement::Insert(_) => {}
        }
    }

    // TODO it's silly to store the whole thing in memory, we only need the first element.
    let mut positions = ins
        .inserted_subset()
        .complement_iter()
        .map(|s| s.1)
        .collect::<Vec<usize>>();
    positions.append(
        &mut del
            .complement_iter()
            .map(|s| transformer.transform(s.1, false))
            .collect::<Vec<usize>>(),
    );
    positions.sort_by_key(|p| {
        let p = *p as i32 - offset as i32;
        if p > 0 { p as usize } else { -p as usize }
    });

    positions
        .first()
        .cloned()
        .map(|offset| Selection::caret(offset, CursorAffinity::Forward))
        .map(|selection| {
            let cursor_mode = match cursor.mode {
                CursorMode::Normal { .. } | CursorMode::Visual { .. } => {
                    let offset = selection.min_offset();
                    let offset = buffer.offset_line_end(offset, false).min(offset);
                    CursorMode::Normal {
                        offset,
                        affinity: CursorAffinity::Backward,
                    }
                }
                CursorMode::Insert(_) => CursorMode::Insert(selection),
            };

            Cursor::new(cursor_mode, None, None)
        })
}
