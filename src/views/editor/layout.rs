use crate::{
    peniko::Color,
    text::{LayoutLine, TextLayout},
};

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

impl TextLayoutLine {
    /// The number of line breaks in the text layout. Always at least `1`.
    pub fn line_count(&self) -> usize {
        self.relevant_layouts().count().max(1)
    }

    /// Iterate over all the layouts that are nonempty.
    /// Note that this may be empty if the line is completely empty, like the last line
    pub fn relevant_layouts(&self) -> impl Iterator<Item = &'_ LayoutLine> + '_ {
        // Even though we only have one hard line (and thus only one `lines` entry) typically, for
        // normal buffer lines, we can have more than one due to multiline phantom text. So we have
        // to sum over all of the entries line counts.
        self.text
            .lines()
            .iter()
            .flat_map(|l| l.layout_opt())
            .flat_map(|ls| ls.iter())
            .filter(|l| !l.glyphs.is_empty())
    }

    /// Iterator over the (start, end) columns of the relevant layouts.
    pub fn layout_cols<'a>(
        &'a self,
        _text_prov: impl TextLayoutProvider + 'a,
        _line: usize,
    ) -> impl Iterator<Item = (usize, usize)> + 'a {
        let mut prefix = None;
        // Include an entry if there is nothing
        if self.text.lines().len() == 1 {
            let line_start = self.text.lines_range()[0].start;
            if let Some(layouts) = self.text.lines()[0].layout_opt() {
                // Do we need to require !layouts.is_empty()?
                if !layouts.is_empty() && layouts.iter().all(|l| l.glyphs.is_empty()) {
                    // We assume the implicit glyph start is zero
                    prefix = Some((line_start, line_start));
                }
            }
        }

        let iter = self
            .text
            .lines()
            .iter()
            .zip(self.text.lines_range().iter())
            .filter_map(|(tl_line, line_range)| {
                tl_line.layout_opt().map(|ls| (tl_line, line_range, ls))
            })
            .flat_map(|(tl_line, line_range, ls)| {
                let line_start = line_range.start;
                let line_text = tl_line.text();
                ls.iter()
                    .enumerate()
                    .filter(|(_, l)| !l.glyphs.is_empty())
                    .map(move |(idx, l)| {
                        tl_line.align();

                        let local_start = l.glyphs[0].start;
                        let local_end = l.glyphs.last().unwrap().end;
                        // Extend across trailing whitespace dropped at a soft-wrap boundary without
                        // reading the backing rope; keep the final visual line's end untouched so
                        // synthetic trailing spaces representing line endings are not counted.
                        let ws_len: usize = ls[idx + 1..]
                            .iter()
                            .find(|next| !next.glyphs.is_empty())
                            .map_or(0, |next| {
                                let upper_bound = next.glyphs[0].start.min(line_text.len());
                                line_text
                                    .get(local_end..upper_bound)
                                    .into_iter()
                                    .flat_map(str::chars)
                                    .take_while(|c| c.is_whitespace())
                                    .map(char::len_utf8)
                                    .sum()
                            });

                        (line_start + local_start, line_start + local_end + ws_len)
                    })
            });

        prefix.into_iter().chain(iter)
    }

    /// Iterator over the start columns of the relevant layouts
    pub fn start_layout_cols<'a>(
        &'a self,
        text_prov: impl TextLayoutProvider + 'a,
        line: usize,
    ) -> impl Iterator<Item = usize> + 'a {
        self.layout_cols(text_prov, line).map(|(start, _)| start)
    }

    /// Get the top y position of the given line index
    pub fn get_layout_y(&self, nth: usize) -> Option<f32> {
        self.text.layout_runs().nth(nth).map(|run| run.line_y)
    }

    /// Get the (start x, end x) positions of the given line index
    pub fn get_layout_x(&self, nth: usize) -> Option<(f32, f32)> {
        self.text.layout_runs().nth(nth).map(|run| {
            (
                run.glyphs.first().map(|g| g.x).unwrap_or(0.0),
                run.glyphs.last().map(|g| g.x + g.w).unwrap_or(0.0),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use floem_editor_core::buffer::rope_text::RopeTextVal;
    use floem_renderer::text::{Attrs, AttrsList, FamilyOwned, TextLayout, Wrap};
    use lapce_xi_rope::Rope;

    use super::{
        super::visual_line::{ResolvedWrap, TextLayoutProvider},
        PhantomTextLine, TextLayoutLine,
    };

    struct PanicRopeProvider;

    impl TextLayoutProvider for PanicRopeProvider {
        fn text(&self) -> Rope {
            panic!("layout_cols must not query backing rope text")
        }

        fn rope_text(&self) -> RopeTextVal {
            panic!("layout_cols must not construct RopeTextVal")
        }

        fn new_text_layout(
            &self,
            _line: usize,
            _font_size: usize,
            _wrap: ResolvedWrap,
        ) -> Arc<TextLayoutLine> {
            unreachable!()
        }

        fn before_phantom_col(&self, _line: usize, _col: usize) -> usize {
            panic!("layout_cols must not translate phantom columns")
        }

        fn has_multiline_phantom(&self) -> bool {
            false
        }
    }

    fn make_wrapped_layout(text: &str, width: f32) -> TextLayoutLine {
        let mut layout = TextLayout::new();
        layout.set_wrap(Wrap::Word);
        layout.set_size(width, f32::MAX);
        #[cfg(not(target_os = "windows"))]
        let family = [FamilyOwned::SansSerif];
        #[cfg(target_os = "windows")]
        let family = [FamilyOwned::Name("Arial".to_string())];
        let attrs = Attrs::new().font_size(14.0).family(&family);
        layout.set_text(text, AttrsList::new(attrs), None);
        TextLayoutLine {
            extra_style: Vec::new(),
            text: layout,
            whitespaces: None,
            indent: 0.0,
            phantom_text: PhantomTextLine::default(),
        }
    }

    #[test]
    fn layout_cols_extends_wrapped_whitespace_without_reading_rope() {
        let text = "é🙂漢 \t word\t  end";
        let layout = make_wrapped_layout(text, 24.0);
        let cols: Vec<_> = layout.layout_cols(&PanicRopeProvider, 0).collect();

        assert!(
            cols.len() >= 2,
            "expected wrapped visual lines, got {cols:?}"
        );
        assert_eq!(cols[0].0, 0);
        assert_eq!(cols.last().unwrap().1, text.len());
        for pair in cols.windows(2) {
            assert_eq!(
                pair[0].1, pair[1].0,
                "wrapped whitespace gap left uncovered: {cols:?}"
            );
        }
    }

    #[test]
    fn layout_cols_empty_and_whitespace_only_lines_do_not_read_rope() {
        let empty = make_wrapped_layout("", 200.0);
        assert_eq!(
            empty.layout_cols(&PanicRopeProvider, 0).collect::<Vec<_>>(),
            vec![(0, 0)]
        );

        let spaces = make_wrapped_layout("   ", 200.0);
        assert_eq!(
            spaces
                .layout_cols(&PanicRopeProvider, 0)
                .collect::<Vec<_>>(),
            vec![(0, 3)]
        );
    }
}
