//! A text as laid-out lines, in a balanced tree.
//!
//! An entry of the tree is a line of the text with its layout, and every node holds the sums of
//! what is below it, so a line is found by its offset, its row or its height down one path. The
//! line's layout answers what is asked inside of it.
//!
//! Offsets are bytes of the text. Heights start at the first line's top. A row is what wrapping
//! makes of a line: every line has at least one.

use std::cell::RefCell;
use std::ops::{Add, Range};
use std::rc::Rc;

use floem_rope::tree::{Cursor, Leaf, Node, NodeInfo, TreeBuilder, UnitAffinity, UnitConverter};
use floem_rope::{DeltaElement, Interval, Rope, RopeDelta};
use peniko::Color;
use peniko::kurbo::{Point, Rect, Size};
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};

use super::{Affinity, Alignment, AttrsList, LineMetrics, OverflowWrap, TextBoxEdge, TextLayout};
use crate::paint::Renderer;

const MIN_LEAF: usize = 16;
const MAX_LEAF: usize = 32;

/// How each line is laid out.
#[derive(Clone)]
pub(crate) struct LineStyle {
    pub attrs: AttrsList,
    pub align: Option<Alignment>,
    /// A tab's width in spaces.
    pub tab_width: usize,
    pub center_edge: TextBoxEdge,
}

/// One line of the text. A clone shares its layout.
#[derive(Clone)]
struct Line {
    /// Its break counted in.
    bytes: usize,
    rows: usize,
    height: f64,
    width: f64,
    /// Holds the line's text without its break.
    layout: Rc<RefCell<TextLayout>>,
}

impl Line {
    fn new(bytes: usize, layout: Rc<RefCell<TextLayout>>) -> Self {
        let (size, rows) = {
            let layout = layout.borrow();
            (layout.size(), layout.visual_line_count())
        };
        Self {
            bytes,
            rows,
            height: size.height,
            width: size.width,
            layout,
        }
    }
}

#[derive(Clone, Default)]
struct LineLeaf(Vec<Line>);

/// What a run of lines comes to.
///
/// A line's height is an `f32` that parley gives, and sums of those are exact in an `f64`: a
/// line's top is the same number whichever way it is summed. A line stands at the whole pixel
/// nearest to it, as in one layout of many lines.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Sums {
    lines: usize,
    bytes: usize,
    rows: usize,
    height: f64,
    /// The widest row.
    width: f64,
}

impl Sums {
    fn of(lines: &[Line]) -> Self {
        lines.iter().fold(Self::default(), |sums, line| {
            sums + Self {
                lines: 1,
                bytes: line.bytes,
                rows: line.rows,
                height: line.height,
                width: line.width,
            }
        })
    }
}

impl Add for Sums {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            lines: self.lines + other.lines,
            bytes: self.bytes + other.bytes,
            rows: self.rows + other.rows,
            height: self.height + other.height,
            width: self.width.max(other.width),
        }
    }
}

impl NodeInfo for Sums {
    type L = LineLeaf;

    fn accumulate(&mut self, other: &Self) {
        *self = *self + *other;
    }

    fn compute_info(leaf: &LineLeaf) -> Self {
        Self::of(&leaf.0)
    }
}

impl Leaf for LineLeaf {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn is_ok_child(&self) -> bool {
        self.0.len() >= MIN_LEAF
    }

    fn push_maybe_split(&mut self, other: &Self, iv: Interval) -> Option<Self> {
        let (start, end) = iv.start_end();
        self.0.extend_from_slice(&other.0[start..end]);
        if self.0.len() <= MAX_LEAF {
            return None;
        }
        let at = MAX_LEAF.min(self.0.len() - MIN_LEAF);
        Some(Self(self.0.split_off(at)))
    }
}

#[cfg(test)]
thread_local! {
    static NODES_LOOKED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static LINES_SHAPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The index of the line an amount falls in.
macro_rules! index_by {
    ($name:ident, $unit:ty, $field:ident) => {
        struct $name;

        impl UnitConverter<Sums, $unit> for $name {
            fn count(leaf: &LineLeaf, mut amount: $unit) -> usize {
                for (index, line) in leaf.0.iter().enumerate() {
                    if amount < line.$field {
                        return index;
                    }
                    amount -= line.$field;
                }
                leaf.0.len()
            }

            fn measure(leaf: &LineLeaf, lines: usize) -> $unit {
                Sums::of(&leaf.0[..lines]).$field
            }

            fn base(sums: &Sums) -> usize {
                sums.lines
            }

            fn node_measured(sums: &Sums) -> $unit {
                #[cfg(test)]
                NODES_LOOKED_AT.set(NODES_LOOKED_AT.get() + 1);
                sums.$field
            }

            fn count_affinity() -> UnitAffinity {
                UnitAffinity::After
            }

            fn measure_affinity() -> UnitAffinity {
                UnitAffinity::After
            }
        }
    };
}

index_by!(ByBytes, usize, bytes);
index_by!(ByRows, usize, rows);
index_by!(ByHeight, f64, height);

/// The sums of the lines before one.
struct Before;

impl UnitConverter<Sums, Sums> for Before {
    fn count(_: &LineLeaf, sums: Sums) -> usize {
        sums.lines
    }

    fn measure(leaf: &LineLeaf, lines: usize) -> Sums {
        Sums::of(&leaf.0[..lines])
    }

    fn base(sums: &Sums) -> usize {
        #[cfg(test)]
        NODES_LOOKED_AT.set(NODES_LOOKED_AT.get() + 1);
        sums.lines
    }

    fn node_measured(sums: &Sums) -> Sums {
        *sums
    }

    fn count_affinity() -> UnitAffinity {
        UnitAffinity::After
    }

    fn measure_affinity() -> UnitAffinity {
        UnitAffinity::After
    }
}

/// A line and what comes before it.
#[derive(Clone, Copy)]
struct Found<'a> {
    before: Sums,
    line: &'a Line,
}

impl Found<'_> {
    /// Where the line stands.
    fn top(&self) -> f64 {
        self.before.height.round()
    }

    /// The top and the bottom of one of its rows. Parley rounds both, and a bottom can come out
    /// below the next row's top. Here it is that top.
    fn row(&self, layout: &TextLayout, nth: usize) -> (f64, f64) {
        let bottom = if nth + 1 < self.line.rows {
            self.top() + row_top(layout, nth + 1)
        } else {
            (self.before.height + self.line.height).round()
        };
        (self.top() + row_top(layout, nth), bottom)
    }
}

/// Where a caret stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Caret {
    pub row: usize,
    pub x: f64,
    /// The top of the row's box.
    pub top: f64,
    pub bottom: f64,
    pub baseline: f64,
    pub ascent: f64,
    pub descent: f64,
}

/// A row of the text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    /// Its text without a break. The end of a row that is wrapped is the next row's start: the
    /// place behind its last letter has the affinity `Upstream`.
    pub text: Range<usize>,
    pub top: f64,
    pub bottom: f64,
}

/// Lines to be laid out anew.
struct Changed {
    lines: Range<usize>,
    /// Their text after the change.
    text: Range<usize>,
}

/// The laid-out lines of a text.
///
/// A line break is `"\n"`, or `"\r\n"`. There is always a last line, which is empty in an empty
/// text and after a break at the text's end.
pub(crate) struct TextLines {
    tree: Node<Sums>,
    style: LineStyle,
    width: Option<f32>,
}

impl TextLines {
    /// Lays out `text`, its lines wrapped to `width` if there is one.
    pub fn new(text: &Rope, style: LineStyle, width: Option<f32>) -> Self {
        let mut lines = Self {
            tree: Node::default(),
            style,
            width,
        };
        lines.set_text(text);
        lines
    }

    pub fn set_text(&mut self, text: &Rope) {
        self.tree = self.lay_out(text, 0..text.len(), true);
    }

    /// Takes over a change, which makes the text into `text`. Lays out the lines it touches.
    pub fn edit(&mut self, delta: &RopeDelta, text: &Rope) {
        debug_assert_eq!(delta.base_len, self.len());
        let count = self.line_count();
        for changed in self.changed_lines(delta, text).into_iter().rev() {
            let to_the_end = changed.lines.end == count;
            let new = self.lay_out(text, changed.text, to_the_end);
            self.tree
                .edit(Interval::new(changed.lines.start, changed.lines.end), new);
        }
        debug_assert_eq!(text.len(), self.len());
    }

    pub fn set_style(&mut self, style: LineStyle) {
        self.style = style;
        self.tree = self.each_line(|line| {
            let layout = self.shape(line.layout.borrow().text());
            Line::new(line.bytes, Rc::new(RefCell::new(layout)))
        });
    }

    /// Wraps the lines to another width. Shapes none.
    pub fn set_width(&mut self, width: Option<f32>) {
        if self.width == width {
            return;
        }
        self.width = width;
        self.tree = self.each_line(|line| {
            set_width(&mut line.layout.borrow_mut(), width);
            Line::new(line.bytes, line.layout.clone())
        });
    }

    /// The width that the lines are wrapped to.
    pub fn width(&self) -> Option<f32> {
        self.width
    }

    #[cfg(test)]
    pub fn with_layout<O>(&self, line: usize, with: impl FnOnce(&TextLayout) -> O) -> O {
        with(&self.found(line).line.layout.borrow())
    }

    /// The text's length.
    pub fn len(&self) -> usize {
        self.tree.info().bytes
    }

    pub fn line_count(&self) -> usize {
        self.tree.info().lines
    }

    pub fn row_count(&self) -> usize {
        self.tree.info().rows
    }

    pub fn size(&self) -> Size {
        let sums = self.tree.info();
        Size::new(sums.width, sums.height)
    }

    /// The top and height of the box that `edge` gives, from the first line to the last.
    pub fn text_box_at(&self, edge: TextBoxEdge) -> (f32, f32) {
        let (first, last) = (self.found(0), self.found(self.line_count() - 1));
        let top = first.line.layout.borrow().text_box_at(edge).0;
        let (last_top, height) = last.line.layout.borrow().text_box_at(edge);
        (top, last.top() as f32 + last_top + height - top)
    }

    /// The height of a row of the style's own font.
    pub fn row_height(&self) -> f64 {
        self.shape("").size().height
    }

    /// The width of a text that is not one of the lines, in one row.
    pub fn width_of(&self, text: &str) -> f64 {
        let mut layout = self.shape(text);
        layout.clear_size();
        layout.size().width
    }

    /// The line `offset` is in, by its number. The text's end is in the last one.
    pub fn line_of_offset(&self, offset: usize) -> usize {
        self.index::<_, ByBytes>(offset)
    }

    /// A line's text without its break.
    pub fn line_text(&self, line: usize) -> Range<usize> {
        let found = self.found(line);
        let start = found.before.bytes;
        start..start + found.line.layout.borrow().text().len()
    }

    /// The row a height is in. A row's bottom is the next row's top.
    pub fn row_at_height(&self, y: f64) -> usize {
        // `max` first: it makes a NaN 0.
        let y = y.max(0.0);
        let (_, found) = self.line_at_height(y);
        found.before.rows + row_at(&found.line.layout.borrow(), y - found.top())
    }

    pub fn row(&self, row: usize) -> Row {
        let (found, nth) = self.found_row(row);
        let layout = found.line.layout.borrow();
        let text = row_text(&layout, nth);
        let (top, bottom) = found.row(&layout, nth);
        Row {
            text: found.before.bytes + text.start..found.before.bytes + text.end,
            top,
            bottom,
        }
    }

    /// Where the caret at `offset` stands. At the place where a line is wrapped, `affinity`
    /// says whether that is behind the row's last letter or at the next row's start.
    pub fn caret(&self, offset: usize, affinity: Affinity) -> Caret {
        let found = self.found(self.line_of_offset(offset));
        let layout = found.line.layout.borrow();
        let inside = (offset - found.before.bytes).min(layout.text().len());
        let (row, x) = layout.caret(inside, affinity);
        let metrics = metrics_of(&layout, row);
        let (top, bottom) = found.row(&layout, row);
        Caret {
            row: found.before.rows + row,
            x,
            top,
            bottom,
            baseline: found.top() + f64::from(metrics.baseline),
            ascent: metrics.ascent.into(),
            descent: metrics.descent.into(),
        }
    }

    /// The place between two letters that is nearest to `point`, in the row at its height.
    pub fn hit(&self, point: Point) -> (usize, Affinity) {
        self.hit_row(self.row_at_height(point.y), point.x)
    }

    /// The start of the letter that is under `point`, or nearest to it in the row at its height.
    pub fn letter_at(&self, point: Point) -> usize {
        let (found, nth) = self.found_row(self.row_at_height(point.y));
        let layout = found.line.layout.borrow();
        let metrics = metrics_of(&layout, nth);
        let middle = f64::from((metrics.top + metrics.bottom) / 2.0);
        let row = row_text(&layout, nth);
        let inside = layout.letter_at(Point::new(point.x, middle));
        let inside = match inside {
            Some(inside) if inside < row.end => inside,
            // What ends the row is no letter of it.
            _ => {
                let text = &layout.text()[row.clone()];
                let last = text.grapheme_indices(true).next_back();
                row.start + last.map_or(0, |(at, _)| at)
            }
        };
        let letter = around_letter(layout.text(), inside).map_or(inside, |letter| letter.start);
        found.before.bytes + letter
    }

    /// The place between two letters of a row that is nearest to `x`.
    pub fn hit_row(&self, row: usize, x: f64) -> (usize, Affinity) {
        let (found, nth) = self.found_row(row);
        let layout = found.line.layout.borrow();
        let metrics = metrics_of(&layout, nth);
        let middle = f64::from((metrics.top + metrics.bottom) / 2.0);
        let cursor = layout
            .hit_test(Point::new(x, middle))
            .expect("a place in the line");
        let inside = layout.cursor_to_byte_index(&cursor);
        let row = row_text(&layout, nth);
        let (inside, affinity) = if inside > row.end {
            // Behind a break is the next row.
            (row.end, Affinity::Downstream)
        } else {
            match around_letter(layout.text(), inside) {
                None => (inside, cursor.affinity()),
                Some(letter) if letter.start >= row.start => (letter.start, Affinity::Downstream),
                Some(letter) => (letter.end, Affinity::Upstream),
            }
        };
        (found.before.bytes + inside, affinity)
    }

    /// The boxes of a selection, for the lines within `shown`. A break that is selected is a
    /// narrow box to the right of its line, also where the text runs to the left, as parley has it.
    pub fn selection_boxes(
        &self,
        selected: Range<usize>,
        shown: Range<f64>,
        mut each: impl FnMut(Rect),
    ) {
        if selected.is_empty() {
            return;
        }
        let first = self
            .line_of_offset(selected.start)
            .max(self.line_at_height(shown.start.max(0.0)).0);
        for found in self.lines_from(first) {
            let Found { before, line } = found;
            if before.bytes >= selected.end || found.top() >= shown.end {
                break;
            }
            let layout = line.layout.borrow();
            let len = layout.text().len();
            let start = selected.start.saturating_sub(before.bytes).min(len);
            let end = (selected.end - before.bytes).min(len);
            if start < end {
                layout.selection_geometry_with_line_metrics(
                    &layout.selection_from_byte_range(start, end),
                    |x0, y0, x1, y1| {
                        let (top, bottom) = found.row(&layout, row_at(&layout, (y0 + y1) / 2.0));
                        each(Rect::new(x0, top, x1, bottom));
                    },
                );
            }
            if selected.end > before.bytes + len && line.bytes > len {
                let row = line.rows - 1;
                let metrics = metrics_of(&layout, row);
                let width = f64::from(metrics.ascent + metrics.descent) * BREAK_WIDTH;
                let left = row_right(&layout, row);
                let (top, bottom) = found.row(&layout, row);
                each(Rect::new(left, top, left + width, bottom));
            }
        }
    }

    /// Draws the lines within `shown`, with the first line's top left at `origin`.
    pub fn draw(&self, renderer: &mut Renderer, origin: Point, shown: Range<f64>, color: Color) {
        for found in self.lines_from(self.line_at_height(shown.start.max(0.0)).0) {
            if found.top() >= shown.end {
                break;
            }
            let origin = Point::new(origin.x, origin.y + found.top());
            found
                .line
                .layout
                .borrow()
                .draw_in_color(renderer, origin, Some(color));
        }
    }

    fn index<U, C>(&self, amount: U) -> usize
    where
        U: PartialOrd + std::ops::Sub<Output = U>,
        C: UnitConverter<Sums, U>,
    {
        // The whole amount, or more, gives the number of the lines.
        self.tree
            .count_unit::<U, C>(amount)
            .min(self.line_count() - 1)
    }

    /// The line that a height is in, by where the lines stand.
    fn line_at_height(&self, y: f64) -> (usize, Found<'_>) {
        // A line stands at a whole pixel up to `y` if its top is less than a half past it.
        let past = y.floor() + 0.5;
        let index = self.index::<_, ByHeight>(past);
        let found = self.found(index);
        if found.before.height == past {
            (index - 1, self.found(index - 1))
        } else {
            (index, found)
        }
    }

    fn found(&self, index: usize) -> Found<'_> {
        self.lines_from(index).next().expect("a line of the text")
    }

    /// The line a row is in, and which of the line's rows it is.
    fn found_row(&self, row: usize) -> (Found<'_>, usize) {
        let row = row.min(self.row_count() - 1);
        let found = self.found(self.index::<_, ByRows>(row));
        (found, row - found.before.rows)
    }

    fn lines_from(&self, index: usize) -> impl Iterator<Item = Found<'_>> {
        let mut before = self.tree.measure_unit::<Sums, Before>(index);
        let mut cursor = Cursor::new(&self.tree, index);
        let mut leaf = cursor.get_leaf();
        std::iter::from_fn(move || {
            loop {
                let (lines, at) = leaf?;
                if let Some(line) = lines.0.get(at) {
                    let found = Found { before, line };
                    before = before + Sums::of(std::slice::from_ref(line));
                    leaf = Some((lines, at + 1));
                    return Some(found);
                }
                leaf = cursor.next_leaf();
            }
        })
    }

    fn each_line(&self, new: impl Fn(&Line) -> Line) -> Node<Sums> {
        tree_of(self.lines_from(0).map(|found| new(found.line)))
    }

    /// Whole lines that take in all of what `delta` changes, in order.
    fn changed_lines(&self, delta: &RopeDelta, text: &Rope) -> Vec<Changed> {
        let mut changed: Vec<Changed> = Vec::new();
        for (old, new) in pieces(delta) {
            let first = self.line_of_offset(old.start);
            let last = self.line_of_offset(old.end);
            let last_line = self.found(last);
            let last_start = last_line.before.bytes;
            // What follows the piece was a line of its own before, and is one after.
            let ends_with_a_line = last_start == old.end
                && text.offset_of_line(text.line_of_offset(new.end)) == new.end;
            let (end_line, end) = if ends_with_a_line {
                (last, new.end)
            } else {
                let rest = last_start + last_line.line.bytes - old.end;
                (last + 1, new.end + rest)
            };
            match changed.last_mut() {
                Some(before) if first < before.lines.end => {
                    before.lines.end = end_line;
                    before.text.end = end;
                }
                _ => {
                    let ahead = old.start - self.found(first).before.bytes;
                    changed.push(Changed {
                        lines: first..end_line,
                        text: new.start - ahead..end,
                    });
                }
            }
        }
        changed
    }

    /// The lines of a piece of the text that starts and ends with a line.
    fn lay_out(&self, text: &Rope, range: Range<usize>, to_the_end: bool) -> Node<Sums> {
        let mut ends_with_break = true;
        let mut lines = Vec::new();
        for raw in text.lines_raw(range) {
            let line = raw.strip_suffix('\n');
            ends_with_break = line.is_some();
            let line = line.map_or(&*raw, |line| line.strip_suffix('\r').unwrap_or(line));
            lines.push(self.line(raw.len(), line));
        }
        if to_the_end && ends_with_break {
            lines.push(self.line(0, ""));
        }
        tree_of(lines.into_iter())
    }

    fn line(&self, bytes: usize, text: &str) -> Line {
        Line::new(bytes, Rc::new(RefCell::new(self.shape(text))))
    }

    fn shape(&self, text: &str) -> TextLayout {
        #[cfg(test)]
        LINES_SHAPED.set(LINES_SHAPED.get() + 1);
        let mut layout = TextLayout::new();
        layout.set_overflow_wrap(OverflowWrap::BreakWord);
        layout.set_tab_width(self.style.tab_width);
        layout.set_text_center_edge(self.style.center_edge);
        set_width(&mut layout, self.width);
        layout.set_text(text, self.style.attrs.clone(), self.style.align);
        layout
    }
}

/// The width of a selected break, to the ascent and descent of its row: as parley has it.
const BREAK_WIDTH: f64 = 0.25;

/// What ends a row, "\n" aside, which is in no line's layout.
fn is_break(c: char) -> bool {
    matches!(c, '\r' | '\u{2028}' | '\u{2029}')
}

/// The letter that `offset` is inside of. Parley can take a letter apart where the direction or
/// the font changes.
fn around_letter(text: &str, offset: usize) -> Option<Range<usize>> {
    let mut cursor = GraphemeCursor::new(offset, text.len(), true);
    if cursor.is_boundary(text, 0) == Ok(true) {
        return None;
    }
    let start = cursor.prev_boundary(text, 0).ok().flatten()?;
    let mut cursor = GraphemeCursor::new(start, text.len(), true);
    let end = cursor.next_boundary(text, 0).ok().flatten()?;
    Some(start..end)
}

/// The text of a line's row, without what ends the row.
fn row_text(layout: &TextLayout, row: usize) -> Range<usize> {
    let mut text = layout.visual_line_text_range(row).unwrap_or_default();
    if let Some(shown) = layout.text()[text.clone()].strip_suffix(is_break) {
        text.end = text.start + shown.len();
    }
    text
}

/// The row of a line that a height in it is in.
fn row_at(layout: &TextLayout, y: f64) -> usize {
    let (mut first, mut last) = (0, layout.visual_line_count() - 1);
    while first < last {
        let middle = (first + last) / 2;
        if y < row_top(layout, middle + 1) {
            last = middle;
        } else {
            first = middle + 1;
        }
    }
    first
}

fn row_top(layout: &TextLayout, row: usize) -> f64 {
    metrics_of(layout, row).top.into()
}

/// The right edge of a row's letters and spaces.
fn row_right(layout: &TextLayout, row: usize) -> f64 {
    let line = layout.parley_layout().get(row).expect("a row of the line");
    let metrics = line.metrics();
    f64::from(metrics.offset + metrics.inline_min_coord + metrics.advance)
}

fn metrics_of(layout: &TextLayout, row: usize) -> LineMetrics {
    layout.visual_line_metrics(row).expect("a row of the line")
}

fn set_width(layout: &mut TextLayout, width: Option<f32>) {
    match width {
        Some(width) => layout.set_size(width, f32::MAX),
        None => layout.clear_size(),
    }
}

fn tree_of(mut lines: impl Iterator<Item = Line>) -> Node<Sums> {
    let mut tree = TreeBuilder::new();
    loop {
        let leaf: Vec<Line> = lines.by_ref().take(MAX_LEAF).collect();
        if leaf.is_empty() {
            return tree.build();
        }
        tree.push_leaf(LineLeaf(leaf));
    }
}

/// The pieces a delta replaces: where each was, and where what replaces it is.
fn pieces(delta: &RopeDelta) -> Vec<(Range<usize>, Range<usize>)> {
    let mut pieces = Vec::new();
    // The ends of what was last copied, and of what is put in since.
    let (mut old, mut new, mut new_end) = (0, 0, 0);
    let mut copied = |start: usize, end: usize, new_end: &mut usize| {
        if start > old || *new_end > new {
            pieces.push((old..start, new..*new_end));
        }
        *new_end += end - start;
        (old, new) = (end, *new_end);
    };
    for element in &delta.els {
        match element {
            DeltaElement::Copy(start, end) => copied(*start, *end, &mut new_end),
            DeltaElement::Insert(text) => new_end += text.len(),
        }
    }
    copied(delta.base_len, delta.base_len, &mut new_end);
    pieces
}

#[cfg(test)]
pub(super) mod tests {
    use floem_renderer::text::{Attrs, FamilyOwned, LineHeightValue};
    use floem_rope::DeltaBuilder;

    use super::*;
    use crate::paint::{PaintEntry, PaintRecord};
    use crate::prelude::css;
    use crate::text::FONT_CONTEXT;
    use peniko::Brush;

    const FIRA_SANS: &[u8] = include_bytes!("../../examples/webgpu/fonts/FiraSans-Medium.ttf");

    pub(crate) fn style(align: Option<Alignment>) -> LineStyle {
        // Each time it is registered it is one font more.
        static REGISTERED: std::sync::Once = std::sync::Once::new();
        REGISTERED.call_once(|| {
            let mut fonts = FONT_CONTEXT.lock();
            fonts
                .collection
                .register_fonts(FIRA_SANS.to_vec().into(), None);
        });
        let family = [
            FamilyOwned::Name("Fira Sans".into()),
            FamilyOwned::Name("sans-serif".into()),
        ];
        LineStyle {
            attrs: AttrsList::new(Attrs::new().family(&family).font_size(14.0)),
            align,
            tab_width: 8,
            center_edge: TextBoxEdge::LineBox,
        }
    }

    fn sized(font_size: f32, line_height: f32) -> LineStyle {
        let mut style = style(None);
        let defaults = style.attrs.defaults();
        let attrs = defaults
            .font_size(font_size)
            .line_height(LineHeightValue::Normal(line_height));
        style.attrs = AttrsList::new(attrs);
        style
    }

    fn lines(text: &str, width: Option<f32>) -> TextLines {
        TextLines::new(&Rope::from(text), style(None), width)
    }

    /// The slow answer: each line's layout in a list, asked one by one.
    struct Plain {
        lines: Vec<PlainLine>,
    }

    struct PlainLine {
        start: usize,
        bytes: usize,
        first_row: usize,
        top: f64,
        layout: TextLayout,
    }

    impl PlainLine {
        fn stands(&self) -> f64 {
            self.top.round()
        }
    }

    impl Plain {
        fn new(text: &str, style: &LineStyle, width: Option<f32>) -> Self {
            let mut raws: Vec<&str> = text.split_inclusive('\n').collect();
            if text.is_empty() || text.ends_with('\n') {
                raws.push("");
            }
            let (mut start, mut first_row, mut top) = (0, 0, 0.0);
            let mut lines = Vec::new();
            for raw in raws {
                let shown = raw
                    .strip_suffix("\r\n")
                    .or(raw.strip_suffix('\n'))
                    .unwrap_or(raw);
                let mut layout = TextLayout::new();
                layout.set_text(shown, style.attrs.clone(), style.align);
                layout.set_tab_width(style.tab_width);
                layout.set_text_center_edge(style.center_edge);
                layout.set_overflow_wrap(OverflowWrap::BreakWord);
                if let Some(width) = width {
                    layout.set_size(width, 0.0);
                }
                let (rows, height) = (layout.visual_line_count(), layout.size().height);
                lines.push(PlainLine {
                    start,
                    bytes: raw.len(),
                    first_row,
                    top,
                    layout,
                });
                start += raw.len();
                first_row += rows;
                top += height;
            }
            Self { lines }
        }

        fn line(&self, offset: usize) -> &PlainLine {
            self.lines
                .iter()
                .rfind(|line| line.start <= offset)
                .unwrap()
        }

        fn rows(&self) -> impl Iterator<Item = (usize, &PlainLine, usize)> {
            self.lines.iter().flat_map(|line| {
                (0..line.layout.visual_line_count())
                    .map(move |nth| (line.first_row + nth, line, nth))
            })
        }

        fn width(&self) -> f64 {
            let widths = self.lines.iter().map(|line| line.layout.size().width);
            widths.fold(0.0, f64::max)
        }

        fn height(&self) -> f64 {
            let last = self.lines.last().unwrap();
            last.top + last.layout.size().height
        }
    }

    /// Asks everything of `lines` that `text` laid out line by line can answer.
    fn assert_answers(lines: &TextLines, text: &str, random: &mut Random, what: &str) {
        let plain = Plain::new(text, &lines.style, lines.width);
        let last = plain.lines.last().unwrap();
        let rope = Rope::from(text);

        assert_eq!(lines.len(), text.len(), "{what}: length");
        assert_eq!(lines.line_count(), plain.lines.len(), "{what}: lines");
        assert_eq!(
            lines.size(),
            Size::new(plain.width(), plain.height()),
            "{what}: size"
        );
        assert_eq!(
            lines.row_count(),
            last.first_row + last.layout.visual_line_count(),
            "{what}: rows"
        );
        for (found, line) in lines.lines_from(0).zip(&plain.lines) {
            assert_eq!(
                (found.before.bytes, found.before.rows, found.before.height),
                (line.start, line.first_row, line.top),
                "{what}: the sums before a line"
            );
            assert_eq!(found.line.bytes, line.bytes, "{what}: a line's bytes");
        }

        for (nth, line) in plain.lines.iter().enumerate() {
            let shown = line.start..line.start + line.layout.text().len();
            assert_eq!(lines.line_text(nth), shown, "{what}: line {nth}");
            assert_eq!(
                lines.line_of_offset(line.start),
                nth,
                "{what}: first offset"
            );
            let last_offset = (line.start + line.bytes).saturating_sub(1).max(line.start);
            assert_eq!(
                lines.line_of_offset(last_offset),
                nth,
                "{what}: last offset"
            );
        }

        let mut tops: Vec<f64> = plain
            .rows()
            .map(|(_, line, nth)| {
                let metrics = line.layout.visual_line_metrics(nth).unwrap();
                line.stands() + f64::from(metrics.top)
            })
            .collect();
        tops.push(plain.height().round());
        for (row, _, _) in plain.rows() {
            let answer = lines.row(row);
            assert_eq!(
                (answer.top, answer.bottom),
                (tops[row], tops[row + 1]),
                "{what}: row {row}"
            );
            assert_eq!(answer.top, answer.top.round(), "{what}: a whole pixel");
            assert_eq!(lines.row_at_height(answer.top), row, "{what}: a row's top");
            let above = answer.bottom - 0.01;
            assert_eq!(
                lines.row_at_height(above),
                row,
                "{what}: above a row's bottom"
            );
            let below = (row + 1).min(lines.row_count() - 1);
            assert_eq!(
                lines.row_at_height(answer.bottom),
                below,
                "{what}: a row's bottom"
            );
            assert_eq!(
                lines.caret(answer.text.start, Affinity::Downstream).row,
                row,
                "{what}: the row of its start {:?}",
                answer.text
            );
            if !answer.text.is_empty() {
                assert_eq!(
                    lines.caret(answer.text.end, Affinity::Upstream).row,
                    row,
                    "{what}: the row of its end {:?}",
                    answer.text
                );
            }
        }

        for _ in 0..40 {
            let offset = random.boundary(text);
            let line = plain.line(offset);
            let inside = (offset - line.start).min(line.layout.text().len());
            for affinity in [Affinity::Upstream, Affinity::Downstream] {
                let caret = lines.caret(offset, affinity);
                if !line.layout.text().is_empty() {
                    let point = line.layout.cursor_point(inside, affinity);
                    assert_eq!(
                        (caret.x, caret.baseline),
                        (point.x, line.stands() + point.y),
                        "{what}: caret at {offset}"
                    );
                }
                let row = lines.row(caret.row);
                assert_eq!((row.top, row.bottom), (caret.top, caret.bottom), "{what}");
                // A tab is laid out as spaces, and what joins a letter goes onto the last one.
                // Where the paragraph runs to the left, parley takes a hit behind the rightmost letter
                // of a row that a separator ends for one before it.
                let ends_with_a_separator =
                    text[row.text.end..].starts_with(['\u{2028}', '\u{2029}']);
                if is_letter_boundary(&rope, offset)
                    && !ends_with_a_separator
                    && !["\t\u{301}", "\t\u{200d}"]
                        .iter()
                        .any(|pair| text.contains(pair))
                {
                    let (again, side) = lines.hit_row(caret.row, caret.x);
                    let x = lines.caret(again, side).x;
                    assert!(
                        (x - caret.x).abs() < 0.51,
                        "{what}: {offset} {affinity:?} is at {caret:?}, {again} {side:?} at {x} {:?}",
                        line.layout.text()
                    );
                }
            }

            let point = Point::new(
                random.below(400) as f64 - 50.0,
                random.below(plain.height() as usize + 60) as f64 - 30.0,
            );
            let (hit, affinity) = lines.hit(point);
            // Parley's rows can overlap by a pixel, so it is asked at the row's middle.
            let row = tops[..tops.len() - 1]
                .iter()
                .rposition(|top| *top <= point.y);
            let row = row.unwrap_or(0);
            let (_, line, nth) = plain.rows().nth(row).unwrap();
            let metrics = line.layout.visual_line_metrics(nth).unwrap();
            let middle = f64::from((metrics.top + metrics.bottom) / 2.0);
            let cursor = line.layout.hit_test(Point::new(point.x, middle)).unwrap();
            let inside = line.layout.cursor_to_byte_index(&cursor);
            // Behind a break is the next row.
            let ahead = &line.layout.text()[..inside];
            let shown = ahead.strip_suffix(is_break).unwrap_or(ahead);
            let expected = (line.start + shown.len()).max(lines.row(row).text.start);
            if is_letter_boundary(&rope, expected) {
                assert_eq!(hit, expected, "{what}: hit at {point:?}");
            }
            assert!(
                is_letter_boundary(&rope, hit),
                "{what}: {hit} is inside a letter {:?} {:?}",
                &text[text.floor_char_boundary(hit.saturating_sub(12))..hit],
                &text[hit..text.ceil_char_boundary((hit + 12).min(text.len()))]
            );
            assert_eq!(
                lines.caret(hit, affinity).row,
                lines.row_at_height(point.y),
                "{what}: the row of a hit at {point:?}"
            );
        }

        let (a, b) = (random.boundary(text), random.boundary(text));
        let selected = a.min(b)..a.max(b);
        let mut boxes = Vec::new();
        lines.selection_boxes(selected.clone(), 0.0..f64::MAX, |rect| boxes.push(rect));
        let mut expected = Vec::new();
        for line in &plain.lines {
            let len = line.layout.text().len();
            let start = selected.start.max(line.start).min(line.start + len);
            let end = selected.end.min(line.start + len).max(start);
            if start < end {
                let selection = line
                    .layout
                    .selection_from_byte_range(start - line.start, end - line.start);
                line.layout
                    .selection_geometry_with_line_metrics(&selection, |x0, y0, x1, _| {
                        let top = line.stands() + y0;
                        let row = tops.iter().rposition(|at| *at <= top).unwrap();
                        expected.push(Rect::new(x0, tops[row], x1, tops[row + 1]));
                    });
            }
            let break_at = line.start + len;
            let has_break = line.bytes > len;
            if has_break && selected.start < line.start + line.bytes && selected.end > break_at {
                // Behind all of the last row's letters, and a quarter of their height wide.
                let nth = line.layout.visual_line_count() - 1;
                let row = line.first_row + nth;
                let metrics = line.layout.visual_line_metrics(nth).unwrap();
                let parleys = line.layout.parley_layout().get(nth).unwrap();
                let run = parleys.metrics();
                let left = f64::from(run.offset + run.advance);
                let width = f64::from(metrics.ascent + metrics.descent) / 4.0;
                expected.push(Rect::new(left, tops[row], left + width, tops[row + 1]));
            }
        }
        assert_eq!(boxes, expected, "{what}: the boxes of {selected:?}");
    }

    fn is_letter_boundary(text: &Rope, offset: usize) -> bool {
        text.next_grapheme_offset(offset)
            .is_none_or(|next| text.prev_grapheme_offset(next) == Some(offset))
    }

    pub(crate) struct Random(pub u64);

    impl Random {
        pub fn below(&mut self, end: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as usize % end
        }

        pub fn boundary(&mut self, text: &str) -> usize {
            text.floor_char_boundary(self.below(text.len() + 1))
        }

        pub fn text(&mut self, pieces: usize) -> String {
            const PIECES: &[&str] = &[
                "a",
                "word ",
                "two words",
                " ",
                "\n",
                "\n",
                "\n\n",
                "\r\n",
                "\u{2028}",
                "\u{2029}",
                "\u{b}",
                "\t",
                "\u{6f22}\u{5b57}",
                "\u{5e9}\u{5dc}\u{5d5}\u{5dd} ",
                "\u{645}\u{631}\u{62d}\u{628}\u{627} ",
                "office ffi",
                "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
                "e\u{301}",
                "Donaudampfschifffahrtsgesellschaftskapitaensmuetze",
            ];
            let mut text = String::new();
            for _ in 0..self.below(pieces + 1) {
                text.push_str(PIECES[self.below(PIECES.len())]);
            }
            if self.below(12) == 0 {
                text.push_str(&"a long line of words ".repeat(60));
            }
            text
        }

        fn style(&mut self) -> LineStyle {
            let sizes = [(14.0, 1.0), (13.5, 1.0), (13.0, 1.5), (14.0, 1.4)];
            let (font_size, line_height) = sizes[self.below(sizes.len())];
            let edges = [TextBoxEdge::LineBox, TextBoxEdge::Cap, TextBoxEdge::XHeight];
            LineStyle {
                align: [None, Some(Alignment::Center), Some(Alignment::End)][self.below(3)],
                center_edge: edges[self.below(edges.len())],
                ..sized(font_size, line_height)
            }
        }

        pub fn width(&mut self) -> Option<f32> {
            [None, Some(60.0), Some(133.3), Some(320.0)][self.below(4)]
        }
    }

    #[test]
    fn the_lines_answer_as_their_layouts_do_after_edits_at_random() {
        for seed in [
            0x9e37_79b9_7f4a_7c15_u64,
            0xdead_beef_cafe_1234,
            0x1234_5678_90ab_cdef,
        ] {
            let mut random = Random(seed);
            let mut text = random.text(60);
            let style = random.style();
            let mut lines = TextLines::new(&Rope::from(&text), style, random.width());
            for step in 0..40 {
                let what = match random.below(10) {
                    0 => {
                        lines.set_width(random.width());
                        "width"
                    }
                    1 => {
                        text = random.text(200);
                        lines.set_text(&Rope::from(&text));
                        "text"
                    }
                    2 => {
                        lines.set_style(random.style());
                        "style"
                    }
                    _ => {
                        let mut delta = DeltaBuilder::new(text.len());
                        let mut edited = String::new();
                        let mut from = 0;
                        for _ in 0..1 + random.below(4) {
                            let start = random.boundary(&text).max(from);
                            let len = [0, 0, 1, 5, 80][random.below(5)];
                            let end = text.floor_char_boundary((start + len).min(text.len()));
                            let new = random.text(3);
                            edited.push_str(&text[from..start]);
                            edited.push_str(&new);
                            delta.replace(start..end, Rope::from(new));
                            from = end.max(start);
                            if from == text.len() {
                                break;
                            }
                            from = text.ceil_char_boundary(from + 1);
                            edited.push_str(&text[end.max(start)..from]);
                        }
                        edited.push_str(&text[from..]);
                        text = edited;
                        lines.edit(&delta.build(), &Rope::from(&text));
                        "edit"
                    }
                };
                let what = format!("seed {seed:x}, step {step}, {what}");
                // Parley takes a mark onto a separator before it and then finds no break there.
                let is_mark = |rest: &str| rest.starts_with(['\u{301}', '\u{200d}']);
                if !text.split(['\u{2028}', '\u{2029}']).skip(1).any(is_mark) {
                    assert_answers(&lines, &text, &mut random, &what);
                }
            }
        }
    }

    #[test]
    fn an_empty_text_has_one_row_with_a_caret() {
        let lines = lines("", Some(100.0));
        assert_eq!((lines.line_count(), lines.row_count()), (1, 1));
        let caret = lines.caret(0, Affinity::Downstream);
        assert_eq!((caret.row, caret.x, caret.top), (0, 0.0, 0.0));
        assert_eq!(caret.bottom, lines.size().height);
        assert!(caret.bottom > 0.0 && caret.baseline > 0.0, "{caret:?}");
        assert_eq!(lines.hit(Point::new(40.0, 400.0)).0, 0);
    }

    #[test]
    fn an_empty_line_is_as_tall_as_one_with_letters() {
        let empty = lines("a\n\nb", None);
        let full = lines("a\nc\nb", None);
        assert_eq!(empty.size().height, full.size().height);
        assert_eq!(
            empty.row(1),
            Row {
                text: 2..2,
                ..full.row(1)
            }
        );
    }

    #[test]
    fn a_break_at_the_end_has_a_row_after_it() {
        for text in ["one\n", "one\r\n"] {
            let lines = lines(text, None);
            assert_eq!(lines.row_count(), 2);
            assert_eq!(lines.caret(text.len(), Affinity::Upstream).row, 1);
            assert_eq!(lines.hit(Point::new(400.0, 1.0)).0, 3);
        }
    }

    #[test]
    fn the_caret_of_an_empty_line_stands_where_the_text_is_aligned() {
        let caret = |align| {
            TextLines::new(&Rope::from("a\n\nb"), style(Some(align)), Some(200.0))
                .caret(2, Affinity::Downstream)
                .x
        };
        assert_eq!(caret(Alignment::Start), 0.0);
        assert_eq!(caret(Alignment::Center), 100.0);
        assert_eq!(caret(Alignment::End), 200.0);
    }

    #[test]
    fn a_wrapped_rows_end_and_the_next_rows_start_are_two_places() {
        let lines = lines("one two three four five six", Some(80.0));
        let (first, second) = (lines.row(0), lines.row(1));
        assert_eq!(first.text.end, second.text.start);
        let behind = lines.caret(first.text.end, Affinity::Upstream);
        let before = lines.caret(first.text.end, Affinity::Downstream);
        assert_eq!((behind.row, before.row), (0, 1));
        assert!(behind.x > before.x, "{behind:?} {before:?}");
        let end = (first.text.end, Affinity::Upstream);
        assert_eq!(lines.hit_row(0, 400.0), end);
    }

    #[test]
    fn a_letter_too_many_for_the_row_breaks_the_word() {
        let lines = lines(&"m".repeat(40), Some(80.0));
        assert!(lines.row_count() > 4);
        assert!(lines.size().width <= 80.0);
    }

    #[test]
    fn lines_stand_where_one_layout_has_them() {
        let text = "a\nb\nc\nd\ne\nf\ng";
        for (font_size, line_height) in [(13.0, 1.5), (14.0, 1.4), (13.5, 1.0), (14.0, 1.0)] {
            let style = sized(font_size, line_height);
            let lines = TextLines::new(&Rope::from(text), style.clone(), None);
            let mut layout = TextLayout::new();
            layout.set_text(text, style.attrs, None);
            for row in 0..7 {
                let metrics = layout.visual_line_metrics(row).unwrap();
                let caret = lines.caret(row * 2, Affinity::Downstream);
                assert_eq!(
                    (caret.top, caret.baseline),
                    (metrics.top.into(), metrics.baseline.into()),
                    "row {row} of {font_size} px at {line_height}"
                );
                if row < 6 {
                    assert_eq!(caret.bottom, lines.row(row + 1).top);
                }
            }
        }
    }

    #[test]
    fn another_style_lays_the_lines_out_anew() {
        let mut lines = lines("one\ntwo", None);
        let before = lines.size();
        lines.set_style(sized(28.0, 1.0));
        assert_eq!(lines.size().height, before.height * 2.0);
        let len = lines.len();
        let mut delta = DeltaBuilder::new(len);
        delta.replace(len..len, Rope::from("\nthree"));
        lines.edit(&delta.build(), &Rope::from("one\ntwo\nthree"));
        assert_eq!(lines.size().height, before.height * 3.0);
    }

    /// The baselines and the colours that are drawn, for the lines within `shown`.
    fn drawn(lines: &TextLines, origin: Point, shown: Range<f64>) -> (Vec<f64>, Vec<Brush>) {
        let record = PaintRecord::new(Size::new(400.0, 400.0), 1.0);
        let mut renderer = Renderer::Recording(record);
        lines.draw(&mut renderer, origin, shown, css::RED);
        let Renderer::Recording(record) = renderer else {
            unreachable!()
        };
        let (mut baselines, mut brushes) = (Vec::new(), Vec::new());
        for entry in record.entries() {
            if let PaintEntry::Glyphs { glyphs, brush, .. } = entry {
                baselines.extend(glyphs.iter().map(|glyph| glyph.baseline.y));
                brushes.push(brush.clone());
            }
        }
        baselines.dedup();
        brushes.dedup();
        (baselines, brushes)
    }

    #[test]
    fn the_lines_in_view_are_drawn_where_they_stand() {
        let text = "a\nb\nc\nd\ne\nf\ng";
        let lines = TextLines::new(&Rope::from(text), sized(13.0, 1.5), None);
        let origin = Point::new(5.0, -30.0);
        let baseline = |row: usize| -30.0 + lines.caret(row * 2, Affinity::Upstream).baseline;
        for (shown, rows) in [
            (0.0..f64::MAX, 0..7),
            (0.0..1.0, 0..1),
            (0.0..20.0, 0..1),
            (0.0..20.5, 0..2),
            // The second line stands at 20, half a pixel below the sum of the heights.
            (19.7..20.0, 0..1),
            (20.0..60.0, 1..4),
        ] {
            let (baselines, brushes) = drawn(&lines, origin, shown.clone());
            let expected: Vec<f64> = rows.map(baseline).collect();
            assert_eq!(baselines, expected, "{shown:?}");
            assert_eq!(brushes, [Brush::Solid(css::RED)]);
        }
    }

    #[test]
    fn a_selected_break_has_a_box_behind_all_of_its_line() {
        for text in [
            "abc \u{5e9}\u{5dc}\n",
            "\u{5e9}\u{5dc} abc\n",
            "\u{5e9}\u{5dc}\n",
        ] {
            let lines = lines(text, None);
            let mut boxes = Vec::new();
            lines.selection_boxes(0..text.len(), 0.0..f64::MAX, |rect| boxes.push(rect));
            let line_break = boxes.pop().expect("a box");
            for letters in boxes {
                assert!(
                    letters.x1 < line_break.x0 + 2.0,
                    "{letters:?} {line_break:?}"
                );
            }
        }
    }

    #[test]
    fn a_selected_break_has_a_box_behind_its_line() {
        let lines = lines("one\n\ntwo", None);
        let mut boxes = Vec::new();
        lines.selection_boxes(1..6, 0.0..f64::MAX, |rect| boxes.push(rect));
        assert_eq!(boxes.len(), 4, "{boxes:?}");
        assert_eq!(boxes[1].x0, lines.caret(3, Affinity::Upstream).x);
        assert_eq!(boxes[2].x0, 0.0);
        assert!(boxes[2].width() > 2.0);
    }

    #[test]
    fn only_the_boxes_in_view_are_given() {
        let lines = lines(&"line\n".repeat(1000), None);
        let height = lines.row(0).bottom;
        let mut boxes = 0;
        lines.selection_boxes(0..5000, height * 500.5..height * 503.5, |_| boxes += 1);
        assert_eq!(boxes, 2 * 4);
    }

    fn shaped(change: impl FnOnce()) -> usize {
        let before = LINES_SHAPED.get();
        change();
        LINES_SHAPED.get() - before
    }

    #[test]
    fn an_edit_shapes_the_lines_it_touches() {
        let text = Rope::from("a line of it\n".repeat(5000));
        let mut lines = TextLines::new(&text, style(None), Some(200.0));
        let whole = lines.tree.clone();
        let len = text.len();
        for (what, pieces, count) in [
            ("a letter", vec![(6500..6500, "x")], 1),
            ("a break in a line", vec![(6503..6503, "\n")], 2),
            ("a break at a line's start", vec![(6500..6500, "\n")], 1),
            ("a line taken out", vec![(6500..6513, "")], 0),
            ("two lines joined", vec![(6512..6513, "")], 1),
            ("a letter at the end", vec![(len..len, "x")], 1),
            (
                "the second line and the last but one",
                vec![(14..15, "x"), (len - 25..len - 24, "y")],
                2,
            ),
            (
                "one line twice",
                vec![(6501..6502, "x"), (6505..6506, "y")],
                1,
            ),
        ] {
            let mut delta = DeltaBuilder::new(text.len());
            for (range, new) in pieces {
                delta.replace(range, Rope::from(new));
            }
            let delta = delta.build();
            let edited = delta.apply(&text);
            assert_eq!(shaped(|| lines.edit(&delta, &edited)), count, "{what}");
            assert_eq!(lines.len(), edited.len(), "{what}");
            lines.tree = whole.clone();
        }
    }

    #[test]
    fn a_new_width_shapes_nothing() {
        let mut lines = lines(&"some words to wrap\n".repeat(100), Some(300.0));
        let rows = lines.row_count();
        assert_eq!(shaped(|| lines.set_width(Some(60.0))), 0);
        assert!(lines.row_count() > rows);
    }

    #[test]
    fn a_question_looks_at_a_few_nodes_whatever_the_texts_length() {
        let line = lines("line", None).found(0).line.clone();
        let line = Line { bytes: 5, ..line };
        for (count, most) in [(1_000, 30), (100_000, 70)] {
            let lines = TextLines {
                tree: tree_of(std::iter::repeat_n(line.clone(), count)),
                style: style(None),
                width: None,
            };
            let mut worst = 0;
            for nth in (0..count).step_by(count / 100) {
                NODES_LOOKED_AT.set(0);
                assert_eq!(lines.row_at_height(nth as f64 * line.height), nth);
                worst = worst.max(NODES_LOOKED_AT.get());
                NODES_LOOKED_AT.set(0);
                assert_eq!(lines.caret(nth * 5, Affinity::Downstream).row, nth);
                worst = worst.max(NODES_LOOKED_AT.get());
            }
            assert!(worst <= most, "{worst} nodes of {count} lines");
        }
    }

    #[test]
    fn the_letter_under_a_point_is_a_whole_one_in_its_row() {
        // A flag, a family, accents, Hebrew with points, and two that the layout takes apart.
        let text = "one \u{1f1ec}\u{1f1e7} two \u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} \
                    e\u{301}\u{323} \u{5e9}\u{5c1}\u{5b8}\u{5dc} x\u{903} a\u{e33} three four";
        for center_edge in [TextBoxEdge::LineBox, TextBoxEdge::XHeight] {
            let mut style = sized(14.0, 3.0);
            style.center_edge = center_edge;
            let lines = TextLines::new(&Rope::from(text), style, Some(60.0));
            assert!(lines.row_count() > 3);
            let mut boxes = Vec::new();
            for (start, letter) in text.grapheme_indices(true) {
                let of_letter = start..start + letter.len();
                lines.selection_boxes(of_letter, 0.0..f64::INFINITY, |rect| {
                    boxes.push((start, rect));
                });
            }
            let mut asked = std::collections::BTreeSet::new();
            // A space at a row's end has no box in the row.
            for (start, rect) in boxes.iter().filter(|(_, rect)| rect.width() > 1.0) {
                for share in [0.2, 0.5, 0.8] {
                    let x = rect.x0 + rect.width() * share;
                    let point = Point::new(x, rect.center().y);
                    // The accents of some fonts reach over the letter before.
                    let is_of_two = boxes
                        .iter()
                        .any(|(other, rect)| other != start && rect.contains(point));
                    if !is_of_two {
                        asked.insert(start);
                        let found = lines.letter_at(point);
                        assert_eq!(found, *start, "at {share}, {center_edge:?}");
                    }
                }
            }
            assert!(asked.len() > 20, "{asked:?}");
        }
    }

    #[test]
    fn the_letter_behind_a_row_is_its_last_and_not_its_break() {
        for text in ["one\ntwo", "one\u{2028}two"] {
            let lines = TextLines::new(&Rope::from(text), style(None), None);
            for (row, letter) in [(0, 2), (1, text.len() - 1)] {
                let row = lines.row(row);
                let behind = Point::new(500.0, (row.top + row.bottom) / 2.0);
                assert_eq!(lines.letter_at(behind), letter, "{text:?}");
            }
        }
    }
}
