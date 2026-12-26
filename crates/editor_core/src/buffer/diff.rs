use std::{
    borrow::Cow,
    collections::HashMap,
    ops::Range,
    sync::{
        Arc,
        atomic::{self, AtomicU64},
    },
};

use lapce_xi_rope::{DeltaBuilder, Rope, RopeDelta};
use memchr::{memchr, memrchr};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffResult<T> {
    Left(T),
    Both(T, T),
    Right(T),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffBothInfo {
    pub left: Range<usize>,
    pub right: Range<usize>,
    pub skip: Option<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffLines {
    Left(Range<usize>),
    Both(DiffBothInfo),
    Right(Range<usize>),
}

pub enum DiffExpand {
    Up(usize),
    Down(usize),
    All,
}

pub fn expand_diff_lines(
    diff_lines: &mut [DiffLines],
    line: usize,
    expand: DiffExpand,
    is_right: bool,
) {
    for diff_line in diff_lines.iter_mut() {
        if let DiffLines::Both(info) = diff_line
            && ((is_right && info.right.start == line) || (!is_right && info.left.start == line))
        {
            match expand {
                DiffExpand::All => {
                    info.skip = None;
                }
                DiffExpand::Up(n) => {
                    if let Some(skip) = &mut info.skip {
                        if n >= skip.len() {
                            info.skip = None;
                        } else {
                            skip.start += n;
                        }
                    }
                }
                DiffExpand::Down(n) => {
                    if let Some(skip) = &mut info.skip {
                        if n >= skip.len() {
                            info.skip = None;
                        } else {
                            skip.end -= n;
                        }
                    }
                }
            }
            break;
        }
    }
}

/// The longest common subsequence takes a table of the lines on one side times those on the other,
/// four bytes each: at most 16 MB.
const LARGEST_TABLE: usize = 4 * 1024 * 1024;

/// How often a stretch is split at the lines that are there once, each time in linear time.
const SPLITS: usize = 16;

/// The lines that differ, and with `context_lines` how many of the others to hide. `None` once
/// `atomic_rev` is no longer `rev`.
///
/// It takes at most 16 MB beside the texts. Up to some 2,000 changed lines on each side the lines
/// that stay are as many as can be. Past that a stretch in which no line is there exactly once on
/// both sides counts as changed.
pub fn rope_diff(
    left_rope: Rope,
    right_rope: Rope,
    rev: u64,
    atomic_rev: Arc<AtomicU64>,
    context_lines: Option<usize>,
) -> Option<Vec<DiffLines>> {
    let is_old = || atomic_rev.load(atomic::Ordering::Acquire) != rev;
    let mut changes = diff(&left_rope, &right_rope, LARGEST_TABLE, &is_old)?;
    if let Some(context_lines) = context_lines
        && !changes.is_empty()
    {
        let changes_last = changes.len() - 1;
        for (i, change) in changes.iter_mut().enumerate() {
            if let DiffLines::Both(info) = change {
                if i == 0 || i == changes_last {
                    if info.right.len() > context_lines {
                        if i == 0 {
                            info.skip = Some(0..info.right.len() - context_lines);
                        } else {
                            info.skip = Some(context_lines..info.right.len());
                        }
                    }
                } else if info.right.len() > context_lines * 2 {
                    info.skip = Some(context_lines..info.right.len() - context_lines);
                }
            }
        }
    }

    Some(changes)
}

fn diff(
    left: &Rope,
    right: &Rope,
    largest_table: usize,
    is_old: &dyn Fn() -> bool,
) -> Option<Vec<DiffLines>> {
    let mut numbers: HashMap<Cow<str>, u32> = HashMap::new();
    let [left, right] = [left, right].map(|text| {
        text.lines(..)
            .map(|line| {
                let next = numbers.len() as u32;
                *numbers.entry(line).or_insert(next)
            })
            .collect::<Vec<u32>>()
    });

    let same = same_lines(&left, &right, numbers.len(), largest_table, is_old)?;
    Some(changes(&same, left.len(), right.len()))
}

/// The lines that stay, in order. Each line is given as its number, below `numbers`.
fn same_lines(
    left: &[u32],
    right: &[u32],
    numbers: usize,
    largest_table: usize,
    is_old: &dyn Fn() -> bool,
) -> Option<Vec<Same>> {
    let mut comparison = Comparison {
        is_old,
        largest_table,
        seen: vec![Seen::default(); numbers],
        same: Vec::new(),
    };
    comparison.compare(0..left.len(), 0..right.len(), left, right, SPLITS)?;
    Some(comparison.same)
}

/// Lines that are the same on both sides.
#[derive(Clone, Copy)]
struct Same {
    left: usize,
    right: usize,
    lines: usize,
}

/// How often a line is in the stretch on each side, and where on the right.
#[derive(Clone, Copy, Default)]
struct Seen {
    left: u32,
    right: u32,
    at: usize,
}

struct Comparison<'a> {
    is_old: &'a dyn Fn() -> bool,
    largest_table: usize,
    /// By the number of the line. All zero between two stretches.
    seen: Vec<Seen>,
    same: Vec<Same>,
}

impl Comparison<'_> {
    fn add(&mut self, left: usize, right: usize, lines: usize) {
        match self.same.last_mut() {
            Some(last) if last.left + last.lines == left && last.right + last.lines == right => {
                last.lines += lines
            }
            _ if lines > 0 => self.same.push(Same { left, right, lines }),
            _ => {}
        }
    }

    fn compare(
        &mut self,
        mut l: Range<usize>,
        mut r: Range<usize>,
        left: &[u32],
        right: &[u32],
        splits: usize,
    ) -> Option<()> {
        if (self.is_old)() {
            return None;
        }

        let head = left[l.clone()]
            .iter()
            .zip(&right[r.clone()])
            .take_while(|(l, r)| l == r)
            .count();
        self.add(l.start, r.start, head);
        l.start += head;
        r.start += head;
        let tail = left[l.clone()]
            .iter()
            .rev()
            .zip(right[r.clone()].iter().rev())
            .take_while(|(l, r)| l == r)
            .count();
        l.end -= tail;
        r.end -= tail;

        if !l.is_empty() && !r.is_empty() {
            if (l.len() + 1).saturating_mul(r.len() + 1) <= self.largest_table {
                self.by_table(l.clone(), r.clone(), left, right)?;
            } else if splits > 0 {
                let (mut from_left, mut from_right) = (l.start, r.start);
                for (at_left, at_right) in self.there_once(l.clone(), r.clone(), left, right) {
                    self.compare(
                        from_left..at_left,
                        from_right..at_right,
                        left,
                        right,
                        splits - 1,
                    )?;
                    self.add(at_left, at_right, 1);
                    (from_left, from_right) = (at_left + 1, at_right + 1);
                }
                if from_left > l.start {
                    self.compare(from_left..l.end, from_right..r.end, left, right, splits - 1)?;
                }
            }
        }

        self.add(l.end, r.end, tail);
        Some(())
    }

    /// The longest run in the same order of the lines that are in both stretches, once in each.
    fn there_once(
        &mut self,
        l: Range<usize>,
        r: Range<usize>,
        left: &[u32],
        right: &[u32],
    ) -> Vec<(usize, usize)> {
        for line in &left[l.clone()] {
            self.seen[*line as usize].left += 1;
        }
        for at in r.clone() {
            let seen = &mut self.seen[right[at] as usize];
            seen.right += 1;
            seen.at = at;
        }
        let pairs: Vec<(usize, usize)> = l
            .clone()
            .filter_map(|at| {
                let seen = self.seen[left[at] as usize];
                (seen.left == 1 && seen.right == 1).then_some((at, seen.at))
            })
            .collect();
        for line in left[l].iter().chain(&right[r]) {
            self.seen[*line as usize] = Seen::default();
        }

        // `ends[n]` is the pair with the lowest place on the right that ends a run of n + 1.
        let mut ends: Vec<usize> = Vec::new();
        let mut before: Vec<Option<usize>> = Vec::with_capacity(pairs.len());
        for (i, pair) in pairs.iter().enumerate() {
            let n = ends.partition_point(|end| pairs[*end].1 < pair.1);
            before.push(n.checked_sub(1).map(|n| ends[n]));
            if n == ends.len() {
                ends.push(i);
            } else {
                ends[n] = i;
            }
        }
        let mut run: Vec<_> = std::iter::successors(ends.last().copied(), |i| before[*i])
            .map(|i| pairs[i])
            .collect();
        run.reverse();
        run
    }

    /// The longest common subsequence.
    fn by_table(
        &mut self,
        l: Range<usize>,
        r: Range<usize>,
        left: &[u32],
        right: &[u32],
    ) -> Option<()> {
        let width = r.len() + 1;
        let mut table = vec![0u32; (l.len() + 1) * width];
        for (i, line) in left[l.clone()].iter().enumerate() {
            if (self.is_old)() {
                return None;
            }
            let (above, row) = table[i * width..].split_at_mut(width);
            for (j, other) in right[r.clone()].iter().enumerate() {
                row[j + 1] = if line == other {
                    above[j] + 1
                } else {
                    above[j + 1].max(row[j])
                };
            }
        }

        let (mut i, mut j) = (l.len(), r.len());
        let mut pairs = Vec::with_capacity(table[i * width + j] as usize);
        while i > 0 && j > 0 {
            let common = table[i * width + j];
            if common == table[i * width + j - 1] {
                j -= 1;
            } else if common == table[(i - 1) * width + j] {
                i -= 1;
            } else {
                i -= 1;
                j -= 1;
                pairs.push((l.start + i, r.start + j));
            }
        }
        for (left, right) in pairs.into_iter().rev() {
            self.add(left, right, 1);
        }
        Some(())
    }
}

fn changes(same: &[Same], left_count: usize, right_count: usize) -> Vec<DiffLines> {
    let mut changes = Vec::new();
    let (mut left, mut right) = (0, 0);
    let end = Same {
        left: left_count,
        right: right_count,
        lines: 0,
    };
    for same in same.iter().chain([&end]) {
        if same.left > left {
            changes.push(DiffLines::Left(left..same.left));
        }
        if same.right > right {
            changes.push(DiffLines::Right(right..same.right));
        }
        left = same.left + same.lines;
        right = same.right + same.lines;
        if same.lines > 0 {
            changes.push(DiffLines::Both(DiffBothInfo {
                left: same.left..left,
                right: same.right..right,
                skip: None,
            }));
        }
    }
    changes
}

/// A `reload` runs on the UI thread: at most 64 lines by 64, so that its time stays linear.
const LARGEST_TABLE_OF_AN_EDIT: usize = 64 * 64;

/// Whatever is moved by a delta walks all of its edits.
const MOST_EDITS: usize = 1000;

/// The delta that makes `new` of `old`, and leaves alone the lines that are in both.
pub(super) fn line_delta(old: &Rope, new: &Rope) -> RopeDelta {
    let (old_text, new_text) = (old.slice_to_cow(..), new.slice_to_cow(..));
    let mut edits = line_edits(&old_text, &new_text);
    join_nearest(&mut edits, MOST_EDITS);

    let mut builder = DeltaBuilder::new(old.len());
    for (from, to) in edits {
        builder.replace(from, new.slice(to));
    }
    builder.build()
}

/// What is replaced in `old`, and by what of `new`.
type TextEdit = (Range<usize>, Range<usize>);

fn line_edits(old: &str, new: &str) -> Vec<TextEdit> {
    let head = common_start(old.as_bytes(), new.as_bytes());
    let head = memrchr(b'\n', &old.as_bytes()[..head]).map_or(0, |at| at + 1);
    let (old_rest, new_rest) = (&old.as_bytes()[head..], &new.as_bytes()[head..]);
    let tail = common_end(old_rest, new_rest);
    let tail = memchr(b'\n', &old_rest[old_rest.len() - tail..]).map_or(0, |at| tail - at - 1);

    let mut numbers: HashMap<&str, u32> = HashMap::new();
    let [(old_lines, old_starts), (new_lines, new_starts)] = [old, new].map(|text| {
        let mut start = head;
        let mut starts = vec![start];
        let lines: Vec<u32> = text[head..text.len() - tail]
            .split_inclusive('\n')
            .map(|line| {
                start += line.len();
                starts.push(start);
                let next = numbers.len() as u32;
                *numbers.entry(line).or_insert(next)
            })
            .collect();
        (lines, starts)
    });
    let same = same_lines(
        &old_lines,
        &new_lines,
        numbers.len(),
        LARGEST_TABLE_OF_AN_EDIT,
        &|| false,
    )
    .unwrap_or_default();

    let mut edits = Vec::new();
    let mut add = |from: Range<usize>, to: Range<usize>| {
        let edit = trim(
            old,
            new,
            old_starts[from.start]..old_starts[from.end],
            new_starts[to.start]..new_starts[to.end],
        );
        if !edit.0.is_empty() || !edit.1.is_empty() {
            edits.push(edit);
        }
    };
    let (mut from, mut to) = (0, 0);
    let end = Same {
        left: old_lines.len(),
        right: new_lines.len(),
        lines: 0,
    };
    for same in same.iter().chain([&end]) {
        if same.left - from == same.right - to {
            for (from, to) in (from..same.left).zip(to..same.right) {
                add(from..from + 1, to..to + 1);
            }
        } else {
            add(from..same.left, to..same.right);
        }
        (from, to) = (same.left + same.lines, same.right + same.lines);
    }
    edits
}

/// Takes off what both ends have in common, in whole characters.
fn trim(old: &str, new: &str, mut from: Range<usize>, mut to: Range<usize>) -> TextEdit {
    let mut head = common_start(&old.as_bytes()[from.clone()], &new.as_bytes()[to.clone()]);
    while !old.is_char_boundary(from.start + head) {
        head -= 1;
    }
    from.start += head;
    to.start += head;

    let mut tail = common_end(&old.as_bytes()[from.clone()], &new.as_bytes()[to.clone()]);
    while !old.is_char_boundary(from.end - tail) {
        tail -= 1;
    }
    from.end -= tail;
    to.end -= tail;
    (from, to)
}

fn common_start(a: &[u8], b: &[u8]) -> usize {
    let blocks = a.chunks(4096).zip(b.chunks(4096));
    let start: usize = blocks
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len())
        .sum();
    let rest = a[start..].iter().zip(&b[start..]);
    start + rest.take_while(|(a, b)| a == b).count()
}

fn common_end(a: &[u8], b: &[u8]) -> usize {
    let blocks = a.rchunks(4096).zip(b.rchunks(4096));
    let end: usize = blocks
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len())
        .sum();
    let (a, b) = (&a[..a.len() - end], &b[..b.len() - end]);
    let rest = a.iter().rev().zip(b.iter().rev());
    end + rest.take_while(|(a, b)| a == b).count()
}

/// Joins the edits with the least text between them until there are `most`.
fn join_nearest(edits: &mut Vec<TextEdit>, most: usize) {
    if edits.len() <= most {
        return;
    }
    let joins = edits.len() - most;
    let mut gaps: Vec<(usize, usize)> = edits
        .windows(2)
        .enumerate()
        .map(|(i, pair)| (pair[1].0.start - pair[0].0.end, i + 1))
        .collect();
    if joins < gaps.len() {
        gaps.select_nth_unstable(joins);
        gaps.truncate(joins);
    }
    let mut to_the_one_before = vec![false; edits.len()];
    for (_, i) in gaps {
        to_the_one_before[i] = true;
    }

    let mut joined: Vec<TextEdit> = Vec::with_capacity(most);
    for (edit, join) in edits.drain(..).zip(to_the_one_before) {
        match joined.last_mut() {
            Some(last) if join => {
                last.0.end = edit.0.end;
                last.1.end = edit.1.end;
            }
            _ => joined.push(edit),
        }
    }
    *edits = joined;
}

#[cfg(test)]
mod tests {
    use lapce_xi_rope::DeltaElement;

    use super::*;
    use crate::buffer::{Buffer, rope_text::RopeText};

    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 20) as usize % n
        }

        fn line(&mut self, kinds: usize) -> String {
            let word = ["", "a", "é", "è", "}", "🦀 b"][self.below(6)];
            let end = ["\n", "\n", "\n", "\r\n"][self.below(4)];
            format!("{word}{}{end}", self.below(kinds))
        }

        /// A text of up to `lines` lines, and the same with some of it changed.
        fn texts(&mut self, lines: usize, kinds: usize) -> [String; 2] {
            let left: Vec<String> = (0..self.below(lines + 1))
                .map(|_| self.line(kinds))
                .collect();
            let mut right = left.clone();
            for _ in 0..self.below(8) {
                let start = self.below(right.len() + 1);
                let end = (start + self.below(5)).min(right.len());
                let new: Vec<_> = (0..self.below(5)).map(|_| self.line(kinds)).collect();
                right.splice(start..end, new);
            }
            [left, right].map(|lines| {
                let mut text = lines.concat();
                if self.below(3) == 0 {
                    text.truncate(text.trim_end().len());
                }
                text
            })
        }
    }

    fn lines(text: &str) -> Vec<String> {
        Rope::from(text).lines(..).map(String::from).collect()
    }

    /// The numbers of the lines that are said to be the same. Each line has to be told once on its
    /// side, in order, and those said to be the same have to be.
    fn same(left: &str, right: &str, changes: &[DiffLines]) -> Vec<(usize, usize)> {
        let (left, right) = (lines(left), lines(right));
        let mut same = Vec::new();
        let (mut l, mut r) = (0, 0);
        for change in changes {
            match change {
                DiffLines::Left(lines) => {
                    assert_eq!(l, lines.start);
                    l = lines.end;
                }
                DiffLines::Right(lines) => {
                    assert_eq!(r, lines.start);
                    r = lines.end;
                }
                DiffLines::Both(info) => {
                    assert_eq!((l, r), (info.left.start, info.right.start));
                    assert_eq!(left[info.left.clone()], right[info.right.clone()]);
                    same.extend(info.left.clone().zip(info.right.clone()));
                    (l, r) = (info.left.end, info.right.end);
                }
            }
        }
        assert_eq!((l, r), (left.len(), right.len()));
        same
    }

    fn rope_diff_of(left: &str, right: &str, context: Option<usize>) -> Vec<DiffLines> {
        let rev = Arc::new(AtomicU64::new(1));
        rope_diff(left.into(), right.into(), 1, rev, context).unwrap()
    }

    fn most_in_common(left: &[String], right: &[String]) -> usize {
        let mut above = vec![0; right.len() + 1];
        for l in left {
            let mut row = vec![0];
            for (j, r) in right.iter().enumerate() {
                row.push(if l == r {
                    above[j] + 1
                } else {
                    above[j + 1].max(row[j])
                });
            }
            above = row;
        }
        above[right.len()]
    }

    #[test]
    fn a_small_diff_keeps_as_many_lines_as_can_be() {
        let mut random = Random(88172645463325252);
        for round in 0..3000 {
            let [left, right] = random.texts(40, [1, 5, 40][round % 3]);
            let same = same(&left, &right, &rope_diff_of(&left, &right, None));
            assert_eq!(
                most_in_common(&lines(&left), &lines(&right)),
                same.len(),
                "{left:?} and {right:?}"
            );
        }
    }

    #[test]
    fn a_diff_past_the_largest_table_tells_each_line_once() {
        let mut random = Random(1234567);
        for round in 0..3000 {
            let [left, right] = random.texts(60, [1, 5, 40, 1000][round % 4]);
            let largest_table = [0, 20, 100][random.below(3)];
            let changes = diff(
                &left.as_str().into(),
                &right.as_str().into(),
                largest_table,
                &|| false,
            );
            same(&left, &right, &changes.unwrap());
        }
    }

    #[test]
    fn past_the_largest_table_a_line_counts_where_it_is_there_once() {
        let same = |left: &str, right: &str| {
            let [left, right] = [left, right].map(|text| text.replace(' ', "\n"));
            let changes = diff(&left.as_str().into(), &right.as_str().into(), 0, &|| false);
            same(&left, &right, &changes.unwrap())
        };
        assert_eq!([(1, 1)], *same("a x b", "c x d"));
        assert!(same("a x b", "c x d x e").is_empty());
        assert!(same("a x b x c", "d x e").is_empty());
        // `x` is there twice, but once on each side of `y`.
        assert_eq!(
            [(1, 1), (3, 3), (5, 5)],
            *same("a x b y c x d", "e x f y g x h")
        );
    }

    #[test]
    fn a_diff_of_many_changed_lines_tells_them_one_by_one() {
        let text = |changed: &str| {
            (0..60_000)
                .map(|i| match i % 3 {
                    0 => format!("{changed} {i}\n"),
                    1 => format!("line {i}\n"),
                    _ => "}\n".to_string(),
                })
                .collect::<String>()
        };
        let (left, right) = (text("old"), text("new"));
        let same = same(&left, &right, &rope_diff_of(&left, &right, None));
        assert_eq!(40_000, same.len());
        assert!(same.iter().all(|(l, r)| l == r && l % 3 != 0));
    }

    #[test]
    fn a_diff_hides_what_is_far_from_a_change() {
        let text = |a: &str, b: &str| {
            let mut lines: Vec<String> = (0..30).map(|i| i.to_string()).collect();
            lines[10] = a.to_string();
            lines[20] = b.to_string();
            lines.join("\n")
        };
        let hidden: Vec<_> = rope_diff_of(&text("a", "b"), &text("c", "d"), Some(3))
            .into_iter()
            .filter_map(|change| match change {
                DiffLines::Both(info) => Some(info.skip),
                _ => None,
            })
            .collect();
        assert_eq!([Some(0..7), Some(3..6), Some(3..9)], *hidden);
    }

    #[test]
    fn a_diff_of_an_older_text_ends() {
        let rev = Arc::new(AtomicU64::new(2));
        assert_eq!(None, rope_diff("a\n".into(), "b\n".into(), 1, rev, None));
    }

    /// Takes another text and gives the delta, which has to hold there and back.
    fn reload(old: &str, new: &str) -> RopeDelta {
        let mut buffer = Buffer::new(old);
        let old = buffer.text().clone();
        let new = buffer.line_ending().normalize_limited(&new.into());
        let same = |a: &Rope, b: &Rope| assert_eq!(String::from(a), String::from(b));

        let (before, delta, _) = buffer.reload(new.clone(), true);
        same(&old, &before);
        same(&new, buffer.text());
        same(&new, &delta.apply(&old));
        assert!(buffer.is_pristine());

        let (_, undo, ..) = buffer.do_undo().unwrap();
        same(&old, buffer.text());
        same(&old, &undo.apply(&new));
        assert!(buffer.do_undo().is_none());
        let (_, redo, ..) = buffer.do_redo().unwrap();
        same(&new, buffer.text());
        same(&new, &redo.apply(&old));
        delta
    }

    fn kept(delta: &RopeDelta) -> Vec<Range<usize>> {
        let kept = delta.els.iter().filter_map(|part| match part {
            DeltaElement::Copy(start, end) => Some(*start..*end),
            DeltaElement::Insert(_) => None,
        });
        kept.collect()
    }

    #[test]
    fn a_reload_gives_the_new_text_and_undo_the_old() {
        let mut random = Random(7654321);
        for round in 0..3000 {
            let [old, new] = random.texts(60, [1, 5, 1000][round % 3]);
            reload(&old, &new);
        }
    }

    #[test]
    fn a_reload_does_not_touch_the_lines_that_stay() {
        let mut random = Random(24681357);
        for _ in 0..1000 {
            let old: Vec<String> = (0..80).map(|i| format!("line {i}\n")).collect();
            let mut new = String::new();
            let mut staying = Vec::new();
            let mut at = 0;
            for line in &old {
                match random.below(8) {
                    0 => {}
                    1 => new.push_str(&format!("{} in place of it\n", random.0)),
                    2 => new.push_str(&format!("{} before it\n{line}", random.0)),
                    _ => new.push_str(line),
                }
                if new.ends_with(line.as_str()) {
                    staying.push(at..at + line.len());
                }
                at += line.len();
            }
            let kept = kept(&reload(&old.concat(), &new));
            for line in staying {
                assert!(
                    kept.iter()
                        .any(|kept| kept.start <= line.start && line.end <= kept.end),
                    "{line:?} is not in {kept:?}"
                );
            }
        }
    }

    #[test]
    fn a_reload_changes_only_the_letters_that_differ() {
        let changed = |old: &str, new: &str| -> Vec<(Range<usize>, String)> {
            reload(old, new);
            let edits = line_edits(old, new);
            let edits = edits
                .into_iter()
                .map(|(from, to)| (from, new[to].to_string()));
            edits.collect()
        };
        assert_eq!(
            [(8..11, "two".to_string())],
            *changed("a\nlet x one;\nb\n", "a\nlet x two;\nb\n").as_slice()
        );
        // Lines that all changed, as many as before, are taken one by one.
        assert_eq!(
            [(0..0, "  ".to_string()), (4..4, "  ".to_string())],
            *changed("one\ntwo\n", "  one\n  two\n").as_slice()
        );
        // Of the two letters the first byte is the same, or the last.
        assert_eq!([(1..3, "è".to_string())], *changed("xéy", "xèy").as_slice());
        assert_eq!([(1..3, "ĩ".to_string())], *changed("xéy", "xĩy").as_slice());
        assert!(changed("a\nb", "a\nb").is_empty());
    }

    #[test]
    fn a_reload_is_never_more_than_a_thousand_edits() {
        let text = |word: &str| {
            (0..100_000)
                .map(|i| format!("{i} {word} {i}\n"))
                .collect::<String>()
        };
        let (old, new) = (text("old"), text("new"));
        assert_eq!(100_000, line_edits(&old, &new).len());
        assert_eq!(1001, kept(&reload(&old, &new)).len());

        let mut random = Random(1357911);
        let mut few_kinds = || (0..100_000).map(|_| random.line(2)).collect::<String>();
        let (old, new) = (few_kinds(), few_kinds());
        assert!(line_edits(&old, &new).len() > 1000);
        assert!(kept(&reload(&old, &new)).len() <= 1001);
    }

    #[test]
    fn the_edits_nearest_to_each_other_are_joined() {
        let mut edits = vec![(0..1, 0..2), (5..6, 6..6), (7..8, 7..9), (20..21, 21..22)];
        join_nearest(&mut edits, 4);
        assert_eq!(4, edits.len());
        join_nearest(&mut edits, 3);
        assert_eq!(
            [(0..1, 0..2), (5..8, 6..9), (20..21, 21..22)],
            *edits.as_slice()
        );
        join_nearest(&mut edits, 2);
        assert_eq!([(0..8, 0..9), (20..21, 21..22)], *edits.as_slice());
        join_nearest(&mut edits, 1);
        assert_eq!([(0..21, 0..22)], *edits.as_slice());
    }
}
