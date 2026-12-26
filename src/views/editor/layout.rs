use std::ops::Range;

use crate::{
    peniko::Color,
    text::{Affinity, TextLayout, paragraph_ranges},
};
use floem_editor_core::buffer::rope_text::RopeText;

use super::{phantom_text::PhantomTextLine, visual_line::TextLayoutProvider};

#[derive(Clone, Debug)]
pub struct LineExtraStyle {
    pub x: f64,
    pub y: f64,
    pub width: Option<f64>,
    pub height: f64,
    pub bg_color: Option<Color>,
    pub under_line: Option<Color>,
    pub wave_line: Option<Color>,
}

#[derive(Clone)]
pub struct TextLayoutLine {
    /// Extra styling that should be applied to the text
    /// (x0, x1 or line display end, style)
    pub extra_style: Vec<LineExtraStyle>,
    pub text: TextLayout,
    pub whitespaces: Option<Vec<(char, (f64, f64))>>,
    pub indent: f64,
    pub phantom_text: PhantomTextLine,
}

/// Check if a text range within `full_text` contains non-whitespace characters.
/// Returns false for out-of-bounds or empty ranges.
fn has_visible_content(full_text: &str, range: &Range<usize>) -> bool {
    if range.end > full_text.len() || range.start >= range.end {
        return false;
    }
    full_text.as_bytes()[range.start..range.end]
        .iter()
        .any(|&b| !b.is_ascii_whitespace())
}

impl TextLayoutLine {
    /// How many rows the line takes on screen, wrapped as it is. Always at least `1`.
    pub fn line_count(&self) -> usize {
        self.relevant_layout_count().max(1)
    }

    /// How far right a caret can go in the line. The spaces that a row ends with can stand beyond
    /// the width it wraps at. After the last of them the caret is at the start of the next row.
    pub(super) fn width(&self) -> f64 {
        let mut lines = self.text.parley_layout().lines().rev();
        let end = |line: &parley::Line<'_, _>| line.metrics().offset + line.metrics().advance;
        let last = lines.next().map_or(0.0, |line| end(&line));
        let others = lines.map(|line| {
            let last_run = line.runs().max_by_key(|run| run.text_range().end);
            let last_space = last_run
                .and_then(|run| run.clusters().last())
                .filter(|cluster| cluster.is_space_or_nbsp());
            end(&line) - last_space.map_or(0.0, |space| space.advance())
        });
        f64::from(others.fold(last, f32::max))
    }

    /// The number of rows up to the last with something other than whitespace on it.
    ///
    /// A row of whitespace before that one counts, as it takes its place on screen: the
    /// indent, where the first word is too long to follow it.
    pub fn relevant_layout_count(&self) -> usize {
        let count = self.text.visual_line_count();
        let full_text = self.text.text();
        (0..count)
            .rev()
            .find(|&i| {
                self.text
                    .visual_line_text_range(i)
                    .is_some_and(|r| has_visible_content(full_text, &r))
            })
            .map_or(0, |last| last + 1)
    }

    /// The text of each row that [`Self::relevant_layout_count`] counts, or where the line
    /// starts if it has nothing but whitespace.
    fn rows(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        let count = self.relevant_layout_count();
        let blank = (count == 0 && self.text.visual_line_count() > 0)
            .then(|| {
                let mut paragraphs = paragraph_ranges(self.text.text());
                let start = paragraphs.next().map_or(0, |range| range.start);
                paragraphs.next().is_none().then_some(start..start)
            })
            .flatten();
        let rows = (0..count).map(|row| self.text.visual_line_text_range(row).unwrap_or_default());
        blank.into_iter().chain(rows)
    }

    /// Where the text of a row ends for the caret: before the whitespace after its last word,
    /// or, on a row of whitespace alone, before its line ending.
    fn row_text_end(&self, row: &Range<usize>) -> usize {
        let full_text = self.text.text();
        let text = &full_text[row.start..row.end.min(full_text.len())];
        let words = text.trim_end_matches([' ', '\t', '\n', '\r']);
        let shown = if words.is_empty() {
            text.trim_end_matches(['\n', '\r'])
        } else {
            words
        };
        row.start + shown.len()
    }

    /// Iterator over the (start, end) columns of the relevant layouts.
    pub fn layout_cols<'a>(
        &'a self,
        text_prov: impl TextLayoutProvider + 'a,
        line: usize,
    ) -> impl Iterator<Item = (usize, usize)> + 'a {
        let text = text_prov.rope_text();
        let line_offset = text.offset_of_line(line);
        // The next line's start serves as this one's end, since a line ending has no space.
        let next_line = text.offset_of_line(line + 1);
        let is_space =
            move |offset: usize| offset < next_line && text.text().byte_at(offset) == b' ';

        self.rows().map(move |row| {
            let end = self.row_text_end(&row);
            if !has_visible_content(self.text.text(), &(row.start..end)) {
                return (row.start, end);
            }
            let pre_end = line_offset + text_prov.before_phantom_col(line, end);
            let lone_space = is_space(pre_end) && !is_space(pre_end + 1);

            (row.start, end + usize::from(lone_space))
        })
    }

    /// Iterator over only the start columns of the relevant layouts.
    /// Cheaper than `layout_cols`: it skips the end-column adjustment, which
    /// resolves phantom text and reads two bytes of the rope per row.
    pub fn start_layout_cols(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows().map(|row| row.start)
    }

    /// Get the baseline y position of the given visual line index
    pub fn get_layout_y(&self, nth: usize) -> Option<f32> {
        self.text.visual_line_y(nth)
    }

    /// Get the (start x, end x) positions of the given visual line index
    pub fn get_layout_x(&self, nth: usize) -> Option<(f32, f32)> {
        let text_range = self.text.visual_line_text_range(nth)?;
        let full_text = self.text.text();

        if text_range.is_empty() || text_range.end > full_text.len() {
            return Some((0.0, 0.0));
        }

        let start_x = self
            .text
            .cursor_point(text_range.start, Affinity::Upstream)
            .x;
        let end_byte = self.row_text_end(&text_range);
        if end_byte == text_range.start {
            return Some((0.0, 0.0));
        }
        let end_x = self.text.cursor_point(end_byte, Affinity::Upstream).x;

        Some((start_x as f32, end_x as f32))
    }
}
