use crate::event::KeyEvent;
use crate::style::PropExtractorExt;
use crate::view::ParentView;
use std::{collections::HashMap, ops::RangeInclusive, rc::Rc};

use crate::{
    Renderer,
    context::{PaintCx, UpdateCx},
    event::{
        EventPropagation, ImeEvent, LayoutChanged, VisualChanged, is_first_button, listener,
        listener::UpdatePhaseBoxTreeCommit,
    },
    kurbo::{BezPath, Line, Point, Rect, Size, Vec2},
    peniko::Color,
    prelude::EventListenerTrait,
    reactive::{Effect, Memo, RwSignal, Scope},
    style::{CursorStyle, Style},
    style_class,
    taffy::tree::NodeId,
    text::{Affinity, Attrs, AttrsList, TextLayout},
    view::{FinalizeFn, IntoView, LayoutNodeCx, MeasureFn, View, ViewId},
    views::{Decorators, Scroll, Stack, editor::keypress::KeypressKey},
};
use floem_editor_core::buffer::rope_text::RopeText;
use floem_editor_core::{
    command::EditCommand,
    cursor::{ColPosition, CursorAffinity, CursorMode},
    mode::{Mode, VisualMode},
};
use floem_reactive::{SignalGet, SignalTrack, SignalUpdate, SignalWith};
use peniko::Brush;
use taffy::Overflow;
use ui_events::{
    keyboard::{Key, KeyboardEvent, Modifiers},
    pointer::PointerButton,
};
use winit::keyboard::NamedKey;

use crate::views::editor::{
    command::CommandExecuted,
    gutter::EditorGutterView,
    layout::LineExtraStyle,
    visual_line::{RVLine, VLineInfo},
};

use super::{CARET_WIDTH, CHAR_WIDTH, Editor, command::Command};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DiffSectionKind {
    NoCode,
    Added,
    Removed,
}

#[derive(Clone, PartialEq)]
pub struct DiffSection {
    /// The y index that the diff section is at.
    ///
    /// This is multiplied by the line height to get the y position.
    ///
    /// So this can roughly be considered as the `VLine` of the start of this diff section, but it
    /// isn't necessarily convertible to a `VLine` due to jumping over empty code sections.
    pub y_idx: usize,
    pub height: usize,
    pub kind: DiffSectionKind,
}

// TODO(minor): We have diff sections in screen lines because Lapce uses them, but
// we don't really have support for diffs in floem-editor! Is there a better design for this?
// Possibly we should just move that out to a separate field on Lapce's editor.
#[derive(Clone, PartialEq)]
pub struct ScreenLines {
    pub lines: Rc<Vec<RVLine>>,
    /// Guaranteed to have an entry for each `VLine` in `lines`
    /// You should likely use accessor functions rather than this directly.
    pub info: Rc<HashMap<RVLine, LineInfo>>,
    pub diff_sections: Option<Rc<Vec<DiffSection>>>,
    /// The base y position that all the y positions inside `info` are relative to.
    /// This exists so that if a text layout is created outside of the view, we don't have to
    /// completely recompute the screen lines (or do somewhat intricate things to update them)
    /// we simply have to update the `base_y`.
    pub base: RwSignal<ScreenLinesBase>,
}
impl ScreenLines {
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(cx: Scope, viewport: Rect) -> ScreenLines {
        ScreenLines {
            lines: Default::default(),
            info: Default::default(),
            diff_sections: Default::default(),
            base: cx.create_rw_signal(ScreenLinesBase {
                active_viewport: viewport,
            }),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn clear(&mut self, viewport: Rect) {
        self.lines = Default::default();
        self.info = Default::default();
        self.diff_sections = Default::default();
        self.base.set(ScreenLinesBase {
            active_viewport: viewport,
        });
    }

    /// Get the line info for the given rvline.
    pub fn info(&self, rvline: RVLine) -> Option<LineInfo> {
        let info = self.info.get(&rvline)?;
        let base = self.base.get();

        Some(info.clone().with_base(base))
    }

    pub fn vline_info(&self, rvline: RVLine) -> Option<VLineInfo<()>> {
        self.info.get(&rvline).map(|info| info.vline_info)
    }

    pub fn rvline_range(&self) -> Option<(RVLine, RVLine)> {
        self.lines.first().copied().zip(self.lines.last().copied())
    }

    /// Iterate over the line info, copying them with the full y positions.
    pub fn iter_line_info(&self) -> impl Iterator<Item = LineInfo> + '_ {
        self.lines.iter().map(|rvline| self.info(*rvline).unwrap())
    }

    /// Iterate over the line info within the range, copying them with the full y positions.
    ///
    /// If the values are out of range, it is clamped to the valid lines within.
    pub fn iter_line_info_r(
        &self,
        r: RangeInclusive<RVLine>,
    ) -> impl Iterator<Item = LineInfo> + '_ {
        // We search for the start/end indices due to not having a good way to iterate over
        // successive rvlines without the view.
        // This should be good enough due to lines being small.
        let start_idx = self.lines.binary_search(r.start()).ok().or_else(|| {
            if self.lines.first().map(|l| r.start() < l).unwrap_or(false) {
                Some(0)
            } else {
                // The start is past the start of our lines
                None
            }
        });

        let end_idx = self.lines.binary_search(r.end()).ok().or_else(|| {
            if self.lines.last().map(|l| r.end() > l).unwrap_or(false) {
                Some(self.lines.len() - 1)
            } else {
                // The end is before the end of our lines but not available
                None
            }
        });

        if let (Some(start_idx), Some(end_idx)) = (start_idx, end_idx) {
            self.lines.get(start_idx..=end_idx)
        } else {
            // Hacky method to get an empty iterator of the same type
            self.lines.get(0..0)
        }
        .into_iter()
        .flatten()
        .copied()
        .map(|rvline| self.info(rvline).unwrap())
    }

    pub fn iter_vline_info(&self) -> impl Iterator<Item = VLineInfo<()>> + '_ {
        self.lines
            .iter()
            .map(|vline| &self.info[vline].vline_info)
            .copied()
    }

    pub fn iter_vline_info_r(
        &self,
        r: RangeInclusive<RVLine>,
    ) -> impl Iterator<Item = VLineInfo<()>> + '_ {
        // TODO(minor): this should probably skip tracking?
        self.iter_line_info_r(r).map(|x| x.vline_info)
    }

    /// Iter the real lines underlying the visual lines on the screen
    pub fn iter_lines(&self) -> impl Iterator<Item = usize> + '_ {
        // We can just assume that the lines stored are contiguous and thus just get the first
        // buffer line and then the last buffer line.
        let start_vline = self.lines.first().copied().unwrap_or_default();
        let end_vline = self.lines.last().copied().unwrap_or_default();

        let start_line = self.info(start_vline).unwrap().vline_info.rvline.line;
        let end_line = self.info(end_vline).unwrap().vline_info.rvline.line;

        start_line..=end_line
    }

    /// Iterate over the real lines underlying the visual lines on the screen with the y position
    /// of their layout.
    ///
    /// (line, y)
    ///
    pub fn iter_lines_y(&self) -> impl Iterator<Item = (usize, f64)> + '_ {
        let mut last_line = None;
        self.lines.iter().filter_map(move |vline| {
            let info = self.info(*vline).unwrap();

            let line = info.vline_info.rvline.line;

            if last_line == Some(line) {
                // We've already considered this line.
                return None;
            }

            last_line = Some(line);

            Some((line, info.y))
        })
    }

    /// Get the earliest line info for a given line.
    pub fn info_for_line(&self, line: usize) -> Option<LineInfo> {
        self.info(self.first_rvline_for_line(line)?)
    }

    /// Get the earliest rvline for the given line
    pub fn first_rvline_for_line(&self, line: usize) -> Option<RVLine> {
        self.lines
            .iter()
            .find(|rvline| rvline.line == line)
            .copied()
    }

    /// Get the latest rvline for the given line
    pub fn last_rvline_for_line(&self, line: usize) -> Option<RVLine> {
        self.lines
            .iter()
            .rfind(|rvline| rvline.line == line)
            .copied()
    }

    /// Asked on [`LayoutEvent::CreatedLayout`](super::visual_line::LayoutEvent::CreatedLayout).
    ///
    /// Returns `true` if [`ScreenLines`] needs to be completely updated in response
    pub fn on_created_layout(&self, ed: &Editor, line: usize) -> bool {
        // The default creation is empty, force an update if we're ever like this since it should
        // not happen.
        if self.is_empty() {
            return true;
        }

        let is_after = self
            .iter_vline_info()
            .last()
            .map(|l| line > l.rvline.line)
            .unwrap_or(false);

        // If the line created was after the current view, we don't need to update the screenlines
        // at all, since the new line is not visible and has no effect on y positions
        if is_after {
            return false;
        }

        // Above the view it moves the text in view down, unless it takes the one row that a line
        // without a layout counts as.
        let is_before = self
            .iter_vline_info()
            .next()
            .is_some_and(|l| line < l.rvline.line);
        !is_before || ed.text_layout_trigger(line, false).line_count() > 1
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScreenLinesBase {
    /// The current/previous viewport.
    ///
    /// Used for determining whether there were any changes, and the `y0` serves as the
    /// base for positioning the lines.
    pub active_viewport: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LineInfo {
    // font_size: usize,
    // line_height: f64,
    // x: f64,
    /// The starting y position of the overall line that this vline
    /// is a part of.
    pub y: f64,
    /// The y position of the visual line
    pub vline_y: f64,
    pub vline_info: VLineInfo<()>,
}

impl LineInfo {
    pub fn with_base(mut self, base: ScreenLinesBase) -> Self {
        self.y += base.active_viewport.y0;
        self.vline_y += base.active_viewport.y0;
        self
    }
}

pub struct EditorView {
    id: ViewId,
    editor: RwSignal<Editor>,
    is_active: Memo<bool>,
    inner_node: Option<NodeId>,
    place: Size,
    /// Whether the editor has set its layout since the last one.
    laid_out: bool,
}

impl EditorView {
    /// Create a taffy layout function for editor content
    fn create_editor_layout_fn(editor: RwSignal<Editor>) -> Box<MeasureFn> {
        Box::new(
            move |known_dimensions, available_space, node_id, _style, measure_ctx| {
                use taffy::*;
                Effect::untrack(|| {
                    // Mark for finalization if needed
                    measure_ctx.needs_finalization(node_id);

                    let editor = editor.get_untracked();
                    let parent_size = editor.parent_size.get_untracked();
                    let screen_lines = editor.screen_lines.get_untracked();

                    // Determine the effective width for layout
                    let width_constraint: Option<f32> =
                        known_dimensions.width.or(match available_space.width {
                            AvailableSpace::Definite(w) => Some(w),
                            AvailableSpace::MinContent => {
                                // Min content: minimal width needed (e.g., for scrollbar or gutter)
                                Some(10.0)
                            }
                            AvailableSpace::MaxContent => {
                                // Max content: as wide as content wants to be
                                None
                            }
                        });

                    // Update viewport width for text layout calculations
                    // editor.viewport.update(|v| {
                    //     *v = v.with_size(peniko::kurbo::Size::new(100000., v.height()))
                    // });

                    // Fill in text layout cache
                    for (line, _) in screen_lines.iter_lines_y() {
                        editor.text_layout(line);
                    }

                    // Calculate dimensions
                    let line_height = f64::from(editor.line_height(0));
                    let max_line_width = widest_row(&editor);

                    let width = if let Some(constraint) = width_constraint {
                        constraint as f64
                    } else {
                        // MaxContent: return actual content width
                        max_line_width.max(parent_size.width())
                    };

                    let last_line_height = line_height * (editor.last_vline().get() + 1) as f64;
                    let height = last_line_height;

                    let margin_bottom =
                        if editor.es.with_untracked(|es| es.scroll_beyond_last_line()) {
                            parent_size.height().min(last_line_height) - line_height
                        } else {
                            0.0
                        };

                    Size {
                        width: width as f32,
                        height: known_dimensions
                            .height
                            .unwrap_or((height + margin_bottom) as f32),
                    }
                })
            },
        )
    }

    fn create_editor_finalize_fn(editor: RwSignal<Editor>, view_id: ViewId) -> Box<FinalizeFn> {
        Box::new(move |_node_id, _layout| {
            let editor = editor.get_untracked();
            // Get parent size
            if let Some(parent) = view_id.parent() {
                let parent_size = parent.local_content_rect();
                if editor.parent_size.with_untracked(|ps| ps != &parent_size) {
                    editor.parent_size.set(parent_size);
                }
            }
        })
    }

    fn set_taffy_layout(&mut self) {
        let taffy_node = self.id.taffy_node();
        let taffy = self.id.taffy();
        let mut taffy = taffy.borrow_mut();

        let editor_node = taffy
            .new_leaf(taffy::Style {
                ..taffy::Style::DEFAULT
            })
            .unwrap();

        let layout_fn = Self::create_editor_layout_fn(self.editor);
        let finalize_fn = Self::create_editor_finalize_fn(self.editor, self.id);

        self.inner_node = Some(editor_node);

        taffy
            .set_node_context(
                editor_node,
                Some(LayoutNodeCx::Custom {
                    measure: layout_fn,
                    finalize: Some(finalize_fn),
                    baseline: None,
                }),
            )
            .unwrap();

        taffy.set_children(taffy_node, &[editor_node]).unwrap();
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_normal_selection(
        cx: &mut PaintCx,
        ed: &Editor,
        color: &Brush,
        screen_lines: &ScreenLines,
        start_offset: usize,
        end_offset: usize,
        affinity: CursorAffinity,
    ) {
        // TODO: selections should have separate start/end affinity
        let (start_rvline, start_col) = ed.rvline_col_of_offset(start_offset, affinity);
        let (end_rvline, end_col) = ed.rvline_col_of_offset(end_offset, affinity);

        for LineInfo {
            vline_y,
            vline_info: info,
            ..
        } in screen_lines.iter_line_info_r(start_rvline..=end_rvline)
        {
            let rvline = info.rvline;
            let line = rvline.line;

            let left_col = if rvline == start_rvline {
                start_col
            } else {
                ed.first_col(info)
            };
            let right_col = if rvline == end_rvline {
                end_col
            } else {
                ed.last_col(info, true)
            };

            let line_height = f64::from(ed.line_height(line));

            // Skip over empty selections within wrapped lines
            if left_col == right_col && info.line_count > 1 && left_col != ed.last_col(info, true) {
                continue;
            }

            // TODO: What affinity should these use?
            let left_affinity = if rvline == start_rvline && left_col == ed.last_col(info, true) {
                CursorAffinity::Backward
            } else {
                CursorAffinity::Forward
            };

            let x0 = ed
                .line_point_of_line_col(line, left_col, left_affinity, true)
                .x;
            let x1 = ed
                .line_point_of_line_col(line, right_col, CursorAffinity::Backward, true)
                .x;

            // Resolving width for displaying the newline character selection
            // TODO(minor): Should this be line != end_line?
            let x1 = if rvline != end_rvline && rvline.line_index + 1 == info.line_count {
                x1 + CHAR_WIDTH
            } else {
                x1
            };

            let (x0, width) = if info.is_empty_phantom() {
                let text_layout = ed.text_layout(line);
                let width = text_layout
                    .get_layout_x(rvline.line_index)
                    .map(|(_, x1)| x1)
                    .unwrap_or(0.0)
                    .into();
                (0.0, width)
            } else {
                (x0, x1.min(ed.wrap_edge()) - x0)
            };

            let rect = Rect::from_origin_size((x0, vline_y), (width, line_height));
            cx.fill(&rect, color, 0.0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint_linewise_selection(
        cx: &mut PaintCx,
        ed: &Editor,
        color: &Brush,
        screen_lines: &ScreenLines,
        start_offset: usize,
        end_offset: usize,
        affinity: CursorAffinity,
    ) {
        let viewport = ed.viewport.get_untracked();

        let (start_rvline, _) = ed.rvline_col_of_offset(start_offset, affinity);
        let (end_rvline, _) = ed.rvline_col_of_offset(end_offset, affinity);
        // Linewise selection is by *line* so we move to the start/end rvlines of the line
        let start_rvline = screen_lines
            .first_rvline_for_line(start_rvline.line)
            .unwrap_or(start_rvline);
        let end_rvline = screen_lines
            .last_rvline_for_line(end_rvline.line)
            .unwrap_or(end_rvline);

        for LineInfo {
            vline_info: info,
            vline_y,
            ..
        } in screen_lines.iter_line_info_r(start_rvline..=end_rvline)
        {
            let rvline = info.rvline;
            let line = rvline.line;

            // The left column is always 0 for linewise selections.
            let right_col = ed.last_col(info, true);

            // TODO: what affinity to use?
            let x1 = ed
                .line_point_of_line_col(line, right_col, CursorAffinity::Backward, true)
                .x
                + CHAR_WIDTH;
            let x1 = x1.min(ed.wrap_edge());

            let line_height = ed.line_height(line);
            let rect = Rect::from_origin_size(
                (viewport.x0, vline_y),
                (x1 - viewport.x0, f64::from(line_height)),
            );
            cx.fill(&rect, color, 0.0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint_blockwise_selection(
        cx: &mut PaintCx,
        ed: &Editor,
        color: &Brush,
        screen_lines: &ScreenLines,
        start_offset: usize,
        end_offset: usize,
        affinity: CursorAffinity,
        horiz: Option<ColPosition>,
    ) {
        let (start_rvline, start_col) = ed.rvline_col_of_offset(start_offset, affinity);
        let (end_rvline, end_col) = ed.rvline_col_of_offset(end_offset, affinity);
        let left_col = start_col.min(end_col);
        let last_col = start_col.max(end_col);
        let text = ed.rope_text();

        let lines = screen_lines
            .iter_line_info_r(start_rvline..=end_rvline)
            .filter_map(|line_info| {
                let max_col = ed.last_col(line_info.vline_info, true);
                (max_col > left_col).then_some((line_info, max_col))
            });

        for (line_info, max_col) in lines {
            let line = line_info.vline_info.rvline.line;
            let right_col = if let Some(ColPosition::End) = horiz {
                max_col
            } else {
                // After the character at the last column, which can be several bytes.
                let start = text.offset_of_line(line);
                let last = text.offset_of_line_col(line, last_col).min(start + max_col);
                text.next_grapheme_offset(last, 1, start + max_col) - start
            };

            // TODO: what affinity to use?
            let x0 = ed
                .line_point_of_line_col(line, left_col, CursorAffinity::Forward, true)
                .x;
            let x1 = ed
                .line_point_of_line_col(line, right_col, CursorAffinity::Backward, true)
                .x;

            let line_height = ed.line_height(line);
            let rect =
                Rect::from_origin_size((x0, line_info.vline_y), (x1 - x0, f64::from(line_height)));
            cx.fill(&rect, color, 0.0);
        }
    }

    fn paint_cursor(cx: &mut PaintCx, ed: &Editor, screen_lines: &ScreenLines) {
        let cursor = ed.cursor;

        let viewport = ed.viewport.get_untracked();

        let current_line_color = ed.es.with_untracked(|es| es.current_line());

        cursor.with_untracked(|cursor| {
            let highlight_current_line = match cursor.mode {
                // TODO: check if shis should be 0 or 1
                CursorMode::Normal { offset: size, .. } => size == 0,
                CursorMode::Insert(ref sel) => sel.is_caret(),
                CursorMode::Visual { .. } => false,
            };

            if let Some(current_line_color) = current_line_color {
                // Highlight the current line
                if highlight_current_line {
                    for (_, end, affinity) in cursor.regions_iter() {
                        // TODO: unsure if this is correct for wrapping lines
                        let rvline = ed.rvline_of_offset(end, affinity);

                        if let Some(info) = screen_lines.info(rvline) {
                            let line_height = ed.line_height(info.vline_info.rvline.line);
                            let rect = Rect::from_origin_size(
                                (viewport.x0, info.vline_y),
                                (viewport.width(), f64::from(line_height)),
                            );

                            cx.fill(&rect, current_line_color, 0.0);
                        }
                    }
                }
            }

            EditorView::paint_selection(cx, ed, screen_lines);
        });
    }

    pub fn paint_selection(cx: &mut PaintCx, ed: &Editor, screen_lines: &ScreenLines) {
        let cursor = ed.cursor;

        let selection_color = ed.es.with_untracked(|es| es.selection());

        cursor.with_untracked(|cursor| match cursor.mode {
            CursorMode::Normal { .. } => {}
            CursorMode::Visual {
                start,
                end,
                mode: VisualMode::Normal,
                affinity,
            } => {
                let start_offset = start.min(end);
                let end_offset = ed.move_right(start.max(end), Mode::Insert, 1);

                EditorView::paint_normal_selection(
                    cx,
                    ed,
                    &selection_color,
                    screen_lines,
                    start_offset,
                    end_offset,
                    affinity,
                );
            }
            CursorMode::Visual {
                start,
                end,
                mode: VisualMode::Linewise,
                affinity,
            } => {
                EditorView::paint_linewise_selection(
                    cx,
                    ed,
                    &selection_color,
                    screen_lines,
                    start.min(end),
                    start.max(end),
                    affinity,
                );
            }
            CursorMode::Visual {
                start,
                end,
                mode: VisualMode::Blockwise,
                affinity,
            } => {
                EditorView::paint_blockwise_selection(
                    cx,
                    ed,
                    &selection_color,
                    screen_lines,
                    start.min(end),
                    start.max(end),
                    affinity,
                    cursor.horiz,
                );
            }
            CursorMode::Insert(_) => {
                for (start, end, affinity) in
                    cursor.regions_iter().filter(|(start, end, _)| start != end)
                {
                    EditorView::paint_normal_selection(
                        cx,
                        ed,
                        &selection_color,
                        screen_lines,
                        start.min(end),
                        start.max(end),
                        affinity,
                    );
                }
            }
        });
    }

    fn paint_cursor_caret(
        cx: &mut PaintCx,
        ed: &Editor,
        is_active: bool,
        screen_lines: &ScreenLines,
    ) {
        let cursor = ed.cursor;
        let hide_cursor = ed.cursor_info.hidden;
        let caret_color = ed.es.with_untracked(|es| es.ed_caret());

        if !is_active || hide_cursor.get_untracked() {
            return;
        }

        cursor.with_untracked(|cursor| {
            let style = ed.style();
            let displaying_placeholder =
                ed.text().is_empty() && ed.preedit().preedit.with_untracked(|p| p.is_none());

            for (_, end, mut affinity) in cursor.regions_iter() {
                if displaying_placeholder {
                    affinity = CursorAffinity::Backward;
                }

                let is_block = match cursor.mode {
                    CursorMode::Normal { .. } | CursorMode::Visual { .. } => true,
                    CursorMode::Insert(_) => false,
                };
                let LineRegion { x, width, rvline } = cursor_caret(ed, end, is_block, affinity);

                if let Some(info) = screen_lines.info(rvline) {
                    if !style.paint_caret(ed.id(), rvline.line) {
                        continue;
                    }

                    let line_height = ed.line_height(info.vline_info.rvline.line);
                    let rect =
                        Rect::from_origin_size((x, info.vline_y), (width, f64::from(line_height)));
                    cx.fill(&rect, &caret_color, 0.0);
                }
            }
        });
    }

    pub fn paint_wave_line(cx: &mut PaintCx, width: f64, point: Point, color: Color) {
        let radius = 2.0;
        let origin = Point::new(point.x, point.y + radius);
        let mut path = BezPath::new();
        path.move_to(origin);

        let mut x = 0.0;
        let mut direction = -1.0;
        while x < width {
            let point = origin + (x, 0.0);
            let p1 = point + (radius, -radius * direction);
            let p2 = point + (radius * 2.0, 0.0);
            path.quad_to(p1, p2);
            x += radius * 2.0;
            direction *= -1.0;
        }

        cx.stroke(&path, color, &peniko::kurbo::Stroke::new(1.));
    }

    pub fn paint_extra_style(
        cx: &mut PaintCx,
        extra_styles: &[LineExtraStyle],
        y: f64,
        viewport: Rect,
    ) {
        for style in extra_styles {
            let height = style.height;
            if let Some(bg) = style.bg_color {
                let width = style.width.unwrap_or_else(|| viewport.width());
                let base = if style.width.is_none() {
                    viewport.x0
                } else {
                    0.0
                };
                let x = style.x + base;
                let y = y + style.y;
                cx.fill(
                    &Rect::ZERO
                        .with_size(Size::new(width, height))
                        .with_origin(Point::new(x, y)),
                    bg,
                    0.0,
                );
            }

            if let Some(color) = style.under_line {
                let width = style.width.unwrap_or_else(|| viewport.width());
                let base = if style.width.is_none() {
                    viewport.x0
                } else {
                    0.0
                };
                let x = style.x + base;
                let y = y + style.y + height;
                cx.stroke(
                    &Line::new(Point::new(x, y), Point::new(x + width, y)),
                    color,
                    &peniko::kurbo::Stroke::new(1.),
                );
            }

            if let Some(color) = style.wave_line {
                let width = style.width.unwrap_or_else(|| viewport.width());
                let y = y + style.y + height;
                EditorView::paint_wave_line(cx, width, Point::new(style.x, y), color);
            }
        }
    }

    pub fn paint_text(
        cx: &mut PaintCx,
        view_id: Option<ViewId>,
        ed: &Editor,
        viewport: Rect,
        is_active: bool,
        screen_lines: &ScreenLines,
    ) {
        let edid = ed.id();
        let style = ed.style();

        // TODO: cache indent text layout width
        let indent_unit = ed.es.with_untracked(|es| es.indent_style()).as_str();
        // TODO: don't assume font family is the same for all lines?
        let family = style.font_family(edid, 0);
        let attrs = Attrs::new()
            .family(&family)
            .font_size(style.font_size(edid, 0) as f32);
        let attrs_list = AttrsList::new(attrs);

        let mut indent_text = TextLayout::new();
        indent_text.set_text(&format!("{indent_unit}a"), attrs_list, None);
        let indent_text_width = indent_text
            .cursor_point(indent_unit.len(), Affinity::Upstream)
            .x;

        if ed.es.with(|s| s.show_indent_guide()) {
            // Cache the indent guide color outside the loop to avoid repeated signal access
            let indent_guide_color = ed.es.with_untracked(|es| es.indent_guide());
            for (line, y) in screen_lines.iter_lines_y() {
                let text_layout = ed.text_layout(line);
                let line_height = f64::from(ed.line_height(line));
                let mut x = 0.0;
                while x + 1.0 < text_layout.indent {
                    cx.stroke(
                        &Line::new(Point::new(x, y), Point::new(x, y + line_height)),
                        indent_guide_color,
                        &peniko::kurbo::Stroke::new(1.),
                    );
                    x += indent_text_width;
                }
            }
        }

        let is_active = if let Some(view_id) = view_id {
            is_active && cx.window_state.is_focused(view_id)
        } else {
            is_active
        };
        Self::paint_cursor_caret(cx, ed, is_active, screen_lines);

        // Pre-create whitespace indicator TextLayouts outside the loop.
        // This avoids creating new TextLayout objects for every line, which is expensive.
        // We use line 0's font properties, consistent with how indent guides are rendered.
        // TODO: consider caching these in the Editor if font properties change frequently.
        let whitespace_color = ed.es.with_untracked(|es| es.visible_whitespace());
        let ws_attrs = Attrs::new()
            .color(whitespace_color)
            .family(&family)
            .font_size(style.font_size(edid, 0) as f32);
        let ws_attrs_list = AttrsList::new(ws_attrs);
        let mut space_text = TextLayout::new();
        space_text.set_text("·", ws_attrs_list.clone(), None);
        let mut tab_text = TextLayout::new();
        tab_text.set_text("→", ws_attrs_list, None);

        for (line, y) in screen_lines.iter_lines_y() {
            let text_layout = ed.text_layout(line);

            EditorView::paint_extra_style(cx, &text_layout.extra_style, y, viewport);

            if let Some(whitespaces) = &text_layout.whitespaces {
                for (c, (x0, _x1)) in whitespaces.iter() {
                    match *c {
                        '\t' => {
                            tab_text.draw(cx, Point::new(*x0, y));
                        }
                        ' ' => {
                            space_text.draw(cx, Point::new(*x0, y));
                        }
                        _ => {}
                    }
                }
            }

            text_layout.text.draw(cx, Point::new(0.0, y));
        }
    }
}

impl View for EditorView {
    fn id(&self) -> ViewId {
        self.id
    }

    fn style_pass(&mut self, cx: &mut crate::context::StyleCx<'_>) {
        self.editor.with_untracked(|ed| {
            ed.es.update(|s| {
                if s.read(cx) {
                    ed.floem_style_id.update(|val| *val += 1);
                    cx.window_state.request_paint(self.id());
                }
            })
        });
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::MultilineTextInput);
        let doc = self.editor.with_untracked(|editor| editor.doc_track());
        doc.cache_rev().get();
        node.set_value(doc.text().to_string());
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Editor View".into()
    }

    fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn std::any::Any>) {
        if state.is::<SetEditorLayout>() {
            let editor = self.editor.get_untracked();

            let parent_size = editor.parent_size.get_untracked();

            if self.inner_node.is_none() {
                self.inner_node = Some(self.id.new_taffy_node());
            }

            let screen_lines = editor.screen_lines.get_untracked();
            for (line, _) in screen_lines.iter_lines_y() {
                // fill in text layout cache so that max width is correct.
                editor.text_layout(line);
            }

            let inner_node = self.inner_node.unwrap();

            // TODO: don't assume there's a constant line height
            let line_height = f64::from(editor.line_height(0));

            let width = widest_row(&editor).max(parent_size.width());
            let last_line_height = line_height * (editor.last_vline().get() + 1) as f64;
            let height = last_line_height.max(parent_size.height());

            let margin_bottom = if editor.es.with_untracked(|es| es.scroll_beyond_last_line()) {
                parent_size.height().min(last_line_height) - line_height
            } else {
                0.0
            };

            let style = Style::new()
                .width(width)
                .height(height)
                .margin_bottom(margin_bottom)
                .to_taffy_style();
            let _ = self.id.taffy().borrow_mut().set_style(inner_node, style);
            self.id.request_layout();
            self.laid_out = true;
        }
    }

    fn event(&mut self, cx: &mut crate::event::EventCx) -> EventPropagation {
        if UpdatePhaseBoxTreeCommit::extract(&cx.event).is_some() {
            let editor = self.editor.get_untracked();
            let visual_rect = self.id.visual_rect();
            let layout_rect = self.id.visual_rect_no_clip();
            let viewport = Rect::from_origin_size(
                (
                    (visual_rect.x0 - layout_rect.x0).max(0.0),
                    (visual_rect.y0 - layout_rect.y0).max(0.0),
                ),
                visual_rect.size(),
            );
            if editor.viewport.with_untracked(|v| v != &viewport) {
                editor.viewport.set(viewport);
            }
            if let Some(parent) = self.id.parent() {
                let parent_size = parent.local_content_rect();
                // A place that wraps the editor grows with it, and following that would never end:
                // so not in the layout after the editor's own. An absolute view stretches none.
                let laid_out = std::mem::take(&mut self.laid_out);
                let stretches = laid_out && {
                    let taffy = self.id.taffy();
                    let taffy = taffy.borrow();
                    let style = taffy.style(self.id.taffy_node());
                    style.is_ok_and(|style| style.position != taffy::Position::Absolute)
                };
                let size = parent_size.size();
                let resized = std::mem::replace(&mut self.place, size) != size;
                if editor.parent_size.with_untracked(|ps| ps != &parent_size) {
                    editor.parent_size.set(parent_size);
                }
                if resized && !stretches {
                    self.id.update_state(SetEditorLayout);
                }
            }
        }
        EventPropagation::Continue
    }

    fn paint(&mut self, cx: &mut PaintCx) {
        let ed = self.editor.get_untracked();
        let viewport = ed.viewport.get_untracked();

        // We repeatedly get the screen lines because we don't currently carefully manage the
        // paint functions to avoid potentially needing to recompute them, which could *maybe*
        // make them invalid.
        // TODO: One way to get around the above issue would be to more careful, since we
        // technically don't need to stop it from *recomputing* just stop any possible changes, but
        // avoiding recomputation seems easiest/clearest.
        // I expect that most/all of the paint functions could restrict themselves to only what is
        // within the active screen lines without issue.
        let screen_lines = ed.screen_lines.get_untracked();
        EditorView::paint_cursor(cx, &ed, &screen_lines);
        let screen_lines = ed.screen_lines.get_untracked();
        EditorView::paint_text(
            cx,
            Some(self.id()),
            &ed,
            viewport,
            self.is_active.get_untracked(),
            &screen_lines,
        );
    }
}

style_class!(pub EditorViewClass);

#[derive(Clone, Copy, Debug)]
struct SetEditorLayout;

impl EditorView {
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(
        editor: RwSignal<Editor>,
        is_active: impl Fn(bool) -> bool + 'static + Copy,
    ) -> Self {
        let id = ViewId::new();
        id.register_listener(UpdatePhaseBoxTreeCommit::listener_key());
        let is_active = Scope::current().create_memo(move |_| is_active(true));

        let ed = editor.get_untracked();

        let doc = ed.doc;
        let style = ed.style;
        let lines = ed.screen_lines;
        Effect::new(move |_| {
            // The spaces at a line's end widen it, and change none of the lines on screen.
            doc.get().cache_rev().track();
            style.track();
            lines.track();
            // This will cause the editor to set the taffy style and request layout.
            id.update_state(SetEditorLayout);
        });

        let hide_cursor = ed.cursor_info.hidden;
        Effect::new(move |_| {
            hide_cursor.track();
            id.request_paint();
        });

        let editor_window_origin = ed.window_origin;
        let cursor = ed.cursor;
        let cursor_memo =
            Scope::current().create_memo(move |_| cursor.with(|c| (c.is_insert(), c.offset())));
        let allows_ime = ed.ime_allowed;
        let editor_viewport = ed.viewport;
        let focused = ed.editor_view_focused_value;
        let prev_ime_area = ed.ime_cursor_area;
        let preedit = ed.preedit().preedit;

        Effect::new(move |_| {
            if !is_active.get() {
                return;
            }

            let (allowing_ime, offset) = cursor_memo.get();
            let focused = focused.get();

            // apply ime state changes
            if allows_ime.get_untracked() != allowing_ime {
                allows_ime.set(allowing_ime);

                if focused {
                    id.window().set_ime_allowed(allowing_ime);
                }
            }

            if !allowing_ime || !focused {
                // avoid resolving cursor area if we don't need it
                return;
            }

            // subscribe to preedit changes, as it affects the CursorAffinity::Forward calculation
            preedit.with(|_| {});

            let (point_above, _) = ed.points_of_offset(offset, CursorAffinity::Backward);
            let (point_above2, point_below) = ed.points_of_offset(offset, CursorAffinity::Forward);

            let viewport = editor_viewport.get();
            let (min_x, max_x);

            if point_above.y != point_above2.y {
                // multiline
                min_x = 0.0;
                max_x = viewport.x1 - viewport.x0;
            } else {
                min_x = point_above.x.min(point_above2.x);
                max_x = point_above.x.max(point_above2.x);
            }

            let window_origin = editor_window_origin.get();
            let pos = window_origin + (min_x - viewport.x0, point_above.y - viewport.y0);
            let size = Size::new(max_x - min_x, point_below.y - point_above.y);

            if prev_ime_area.get_untracked() != Some((pos, size)) {
                id.window().set_ime_cursor_area(pos, size);
                prev_ime_area.set(Some((pos, size)));
            }
        });

        id.state().borrow_mut().edits_text = true;
        let mut ed_view = EditorView {
            id,
            editor,
            is_active,
            inner_node: None,
            place: Size::ZERO,
            laid_out: false,
        };

        ed_view.set_taffy_layout();

        ed_view
            .style(|s| s.keyboard_navigable())
            .on_event_cont(listener::FocusGained, move |_, _| {
                focused.set(true);
                prev_ime_area.set(None);

                if allows_ime.get_untracked() {
                    id.window().set_ime_allowed(true);
                }
            })
            .on_event_cont(listener::FocusLost, move |_, _| {
                focused.set(false);
                editor.with_untracked(|ed| ed.commit_preedit());
                id.window().set_ime_allowed(false);
            })
            .on_event(listener::ImePreedit, move |_, event| {
                if !is_active.get_untracked() || !focused.get_untracked() {
                    return EventPropagation::Continue;
                }

                if let ImeEvent::Preedit { text, cursor } = event {
                    editor.with_untracked(|ed| {
                        if text.is_empty() {
                            ed.clear_preedit();
                        } else {
                            ed.doc.with_untracked(|doc| {
                                doc.run_command(
                                    ed,
                                    &Command::Edit(EditCommand::DeleteSelection),
                                    Some(1),
                                    Modifiers::empty(),
                                );
                            });

                            let offset = ed.cursor.with_untracked(|c| c.offset());

                            // update affinity to display caret after preedit
                            ed.cursor
                                .update(|c| c.set_latest_affinity(CursorAffinity::Forward));

                            ed.set_preedit(text.clone(), *cursor, offset);
                        }
                    });
                }
                EventPropagation::Stop
            })
            .on_event(listener::ImeCommit, move |_cx, text| {
                if !is_active.get_untracked() || !focused.get_untracked() {
                    return EventPropagation::Continue;
                }

                editor.with_untracked(|ed| {
                    ed.clear_preedit();
                    ed.receive_char(text);
                });
                EventPropagation::Stop
            })
            .class(EditorViewClass)
    }
}

/// Use [`EditorView::new`].
#[doc(hidden)]
#[deprecated(since = "0.3.0", note = "use `EditorView::new(..)`")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn editor_view(
    editor: RwSignal<Editor>,
    is_active: impl Fn(bool) -> bool + 'static + Copy,
) -> EditorView {
    EditorView::new(editor, is_active)
}

#[derive(Clone, Debug)]
pub struct LineRegion {
    pub x: f64,
    pub width: f64,
    pub rvline: RVLine,
}

/// The width of the widest line, with the half of a caret at its end that stands past it.
fn widest_row(ed: &Editor) -> f64 {
    let is_wrapped = ed.wrap_edge().is_finite();
    ed.max_line_width() + if is_wrapped { 0.0 } else { CARET_WIDTH / 2.0 }
}

/// Get the render information for a caret cursor at the given `offset`.
///
/// Among the spaces that hang past the edge of wrapped text it stands at that edge, on its inside.
pub fn cursor_caret(
    ed: &Editor,
    offset: usize,
    block: bool,
    affinity: CursorAffinity,
) -> LineRegion {
    ed.text_layout(ed.line_of_offset(offset));
    let info = ed.rvline_info_of_offset(offset, affinity);
    let (_, col) = ed.offset_to_line_col(offset);
    let after_last_char = col == ed.line_end_col(info.rvline.line, true);

    let doc = ed.doc();
    let preedit_start = doc
        .preedit()
        .preedit
        .with_untracked(|preedit| {
            preedit.as_ref().and_then(|preedit| {
                let preedit_line = ed.line_of_offset(preedit.offset);
                preedit.cursor.map(|x| (preedit_line, x))
            })
        })
        .filter(|(preedit_line, _)| *preedit_line == info.rvline.line)
        .map(|(_, (start, _))| start);

    let point = ed.line_point_of_line_col(info.rvline.line, col, affinity, false);

    let rvline = if preedit_start.is_some() {
        // If there's an IME edit, then we need to use the point's y to get the actual y position
        // that the IME cursor is at. Since it could be in the middle of the IME phantom text
        let y = point.y;

        // TODO: I don't think this is handling varying line heights properly
        let line_height = ed.line_height(info.rvline.line);

        let line_index = (y / f64::from(line_height)).floor() as usize;
        RVLine::new(info.rvline.line, line_index)
    } else {
        info.rvline
    };

    let x0 = point.x;
    if block {
        let x0 = ed
            .line_point_of_line_col(info.rvline.line, col, CursorAffinity::Forward, true)
            .x;
        let new_offset = ed.move_right(offset, Mode::Insert, 1);
        let (_, new_col) = ed.offset_to_line_col(new_offset);
        let width = if after_last_char {
            CHAR_WIDTH
        } else {
            let x1 = ed
                .line_point_of_line_col(info.rvline.line, new_col, CursorAffinity::Backward, true)
                .x;
            x1 - x0
        };

        LineRegion {
            x: x0.min(ed.wrap_edge() - width),
            width,
            rvline,
        }
    } else {
        LineRegion {
            x: x0.min(ed.wrap_edge() - CARET_WIDTH / 2.0) - CARET_WIDTH / 2.0,
            width: CARET_WIDTH,
            rvline,
        }
    }
}

#[cfg_attr(debug_assertions, track_caller)]
pub fn editor_container_view(
    editor: RwSignal<Editor>,
    is_active: impl Fn(bool) -> bool + 'static + Copy,
    handle_key_event: impl Fn(KeypressKey) -> CommandExecuted + 'static,
) -> impl IntoView {
    // The effects of the views read the editor's signals, so they have to go before those do.
    let views = Scope::current().create_child();
    let children = views.enter(|| {
        (
            editor_gutter(editor).into_any(),
            editor_content(editor, is_active, handle_key_event).into_any(),
        )
    });
    Stack::new()
        .children(children)
        .style(|s| {
            s.absolute()
                .size_full()
                .overflow_x(Overflow::Clip)
                .overflow_y(Overflow::Clip)
        })
        .on_cleanup(move || {
            // TODO: should we have some way for doc to tell us if we're allowed to cleanup the editor?
            let editor = editor.get_untracked();
            views.dispose();
            editor.cx.get().dispose();
        })
}

/// Default editor gutter
/// Simply shows line numbers
#[cfg_attr(debug_assertions, track_caller)]
pub fn editor_gutter(editor: RwSignal<Editor>) -> impl IntoView {
    let gutter_rect = RwSignal::new(Rect::ZERO);

    EditorGutterView::new(editor)
        .on_event_stop(
            LayoutChanged::listener(),
            move |_cx, LayoutChanged { new_box, .. }| {
                gutter_rect.set(*new_box);
            },
        )
        .on_event(listener::PointerWheel, move |cx, _| {
            // The text is in the scroll that `editor_content` makes.
            let text = editor.get_untracked().editor_view_id.get_untracked();
            match text.and_then(|text| text.parent()) {
                Some(scroll) => cx.pass_to(scroll),
                None => EventPropagation::Continue,
            }
        })
}

#[cfg_attr(debug_assertions, track_caller)]
fn editor_content(
    editor: RwSignal<Editor>,
    is_active: impl Fn(bool) -> bool + 'static + Copy,
    handle_key_event: impl Fn(KeypressKey) -> CommandExecuted + 'static,
) -> impl IntoView {
    let ed = editor.get_untracked();
    let moves_seen = std::cell::Cell::new(None);
    let cursor = ed.cursor;
    let scroll_delta = ed.scroll_delta;
    let scroll_to = ed.scroll_to;
    let window_origin = ed.window_origin;
    let viewport = ed.viewport;

    Scroll::new({
        let editor_content_view = EditorView::new(editor, is_active)
            .style(move |s| s.absolute().cursor(CursorStyle::Text));

        let id = editor_content_view.id();
        ed.editor_view_id.set(Some(id));

        editor_content_view
            .on_event_cont(listener::FocusGained, move |_, _| {
                editor.with_untracked(|ed| ed.editor_view_focused.notify())
            })
            .on_event_cont(listener::FocusLost, move |_, _| {
                editor.with_untracked(|ed| ed.editor_view_focus_lost.notify())
            })
            .on_event_cont(listener::PointerDown, move |cx, press| {
                if let Some(pointer_id) = press.pointer.pointer_id {
                    cx.request_pointer_capture(pointer_id);
                }
                id.request_focus();
                id.request_paint();
                if is_first_button(press) {
                    editor.get_untracked().pointer_down_primary(&press.state);
                } else if press.button == Some(PointerButton::Secondary) {
                    editor.get_untracked().right_click(&press.state);
                }
            })
            .on_event_cont(listener::PointerMove, move |_cx, pu| {
                let editor = editor.get_untracked();
                if editor.active.get_untracked() {
                    id.request_paint();
                }
                editor.pointer_move(&pu.current);
            })
            .on_event_cont(listener::PointerUp, move |_cx, release| {
                if is_first_button(release) {
                    editor.get_untracked().pointer_up(&release.state);
                }
            })
            // A finger that the system takes away has no release.
            .on_event_cont(listener::LostPointerCapture, move |_, _| {
                editor.get_untracked().active.set(false);
            })
            .on_event(
                listener::KeyDown,
                move |cx,
                      KeyEvent {
                          event: KeyboardEvent { key, modifiers, .. },
                          ..
                      }| {
                    if !cx.window_state.is_focused(id) {
                        return EventPropagation::Continue;
                    }
                    if *key == Key::Named(NamedKey::Tab) {
                        cx.prevent_default();
                    }
                    if handle_key_event(KeypressKey {
                        key: key.clone(),
                        modifiers: *modifiers,
                    }) == CommandExecuted::Yes
                    {
                        cx.window_state.request_paint(cx.target);
                    }

                    let mut mods = *modifiers;
                    mods.set(Modifiers::SHIFT, false);
                    mods.set(Modifiers::ALT, false);
                    #[cfg(target_os = "macos")]
                    mods.set(Modifiers::ALT, false);

                    if mods.is_empty()
                        && let Key::Character(c) = &key
                    {
                        cx.window_state.request_paint(cx.target);
                        editor.get_untracked().receive_char(c);
                    }
                    EventPropagation::Stop
                },
            )
            .style(|s| s.min_size_full())
    })
    .on_event_stop(VisualChanged::listener(), move |_cx, change| {
        // TODO: does this need to be the visual window origin or the layout window origin?
        window_origin.set(change.visual_window_origin());
    })
    .scroll_to(move || scroll_to.get().map(Vec2::to_point))
    .scroll_delta(move || scroll_delta.get())
    .ensure_visible_when(move || {
        let editor = editor.get_untracked();
        let cursor = cursor.get();
        let moved_elsewhere = editor.follower.moved_since(&moves_seen, &cursor);
        let offset = cursor.offset();
        editor.doc.track();
        // TODO:?
        // editor.kind.track();

        let known = (editor.last_vline(), editor.max_line_width());
        let LineRegion { x, width, rvline } =
            cursor_caret(&editor, offset, !cursor.is_insert(), cursor.affinity());

        // TODO: don't assume line-height is constant
        let line_height = f64::from(editor.line_height(0));
        let viewport = viewport.get_untracked();
        let surrounding = editor.es.with(|s| s.cursor_surrounding_lines());

        // TODO: is there a good way to avoid the calculation of the vline here?
        let caret = || {
            let y = editor.vline_of_rvline(rvline).get() as f64 * line_height;
            Rect::from_origin_size((x, y), (width, line_height)).inflate(10.0, 0.0)
        };
        let is_far = |rect: Rect| {
            let distances = [
                (viewport.y0 - rect.y0).abs(),
                (viewport.y1 - rect.y0).abs(),
                (viewport.y0 - rect.y1).abs(),
                (viewport.y1 - rect.y1).abs(),
            ];
            let smallest = distances.into_iter().fold(f64::INFINITY, f64::min);
            let biggest = distances.into_iter().fold(0.0, f64::max);
            biggest > viewport.height() && smallest > viewport.height() / 2.0
        };

        // The lines that come into view above the caret have to have their layouts before its place
        // is worked out. One without counts as one row, and pushes the caret out of view once it
        // has more.
        let rect = caret();
        // The end of the text holds the view above the place that the caret asks for.
        let to_end = (editor.last_vline().get() + 1) as f64 * line_height - rect.y1;
        let is_near_end = to_end < viewport.height();
        let rows_above = match is_far(rect) || rect.y1 > viewport.y1 || is_near_end {
            true => (viewport.height() / line_height).ceil() as usize + surrounding,
            false => surrounding,
        };
        let mut rows = rvline.line_index;
        for line in (0..rvline.line).rev() {
            if rows >= rows_above {
                break;
            }
            rows += editor.text_layout(line).line_count();
        }
        // The scroll goes no further than the size it knows.
        if (editor.last_vline(), editor.max_line_width()) != known
            && let Some(view) = editor.editor_view_id.get_untracked()
        {
            view.update_state(SetEditorLayout);
        }

        let rect = caret();
        let around = match is_far(rect) {
            true => viewport.height() / 2.0,
            false => surrounding as f64 * line_height + 1.0,
        };
        // A scroll shows the top of what is higher than itself, which would be the lines above the
        // caret alone. Before the first layout the height is not known.
        let fits = match viewport.height() > 0.0 {
            true => ((viewport.height() - line_height) / 2.0).max(0.0),
            false => f64::INFINITY,
        };
        let rect = rect.inflate(0.0, around.min(fits));
        // Worked out all the same, so that the effect tracks the same signals after each run.
        (!moved_elsewhere).then_some(rect)
    })
    .style(|s| s.size_full())
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        collections::HashMap,
        rc::Rc,
        time::Duration,
    };

    use floem_editor_core::{
        buffer::rope_text::RopeText,
        command::{EditCommand, MoveCommand},
        cursor::{CursorAffinity, CursorMode},
        editor::EditType,
        mode::{Mode, VisualMode},
        selection::Selection,
    };
    use floem_reactive::{RwSignal, Scope, SignalGet, SignalUpdate, SignalWith};
    use peniko::Color;
    use peniko::kurbo::{Point, Rect, Shape, Vec2};
    use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};

    use crate::{
        HasViewId, IntoView, ParentView, View,
        event::listener,
        headless::{HeadlessHarness, TestRoot},
        paint::PaintEntry,
        views::{
            Decorators, Empty, Label, Stack, TextEditor,
            editor::{
                Editor, ScrollBeyondLastLine,
                command::Command,
                text::{SimpleStyling, WrapMethod},
                text_document::TextDocument,
                view::{EditorView, LineInfo, LineRegion, cursor_caret},
                visual_line::{RVLine, ResolvedWrap, VLineInfo},
            },
        },
    };

    use super::{ScreenLines, ScreenLinesBase};

    #[test]
    fn iter_line_info_range() {
        let lines = vec![
            RVLine::new(10, 0),
            RVLine::new(10, 1),
            RVLine::new(10, 2),
            RVLine::new(10, 3),
        ];
        let mut info = HashMap::new();
        for rv in lines.iter() {
            info.insert(
                *rv,
                LineInfo {
                    // The specific values don't really matter
                    y: 0.0,
                    vline_y: 0.0,
                    vline_info: VLineInfo::new(0..0, *rv, 4, ()),
                },
            );
        }
        let sl = ScreenLines {
            lines: Rc::new(lines),
            info: Rc::new(info),
            diff_sections: None,
            base: RwSignal::new(ScreenLinesBase {
                active_viewport: Rect::ZERO,
            }),
        };

        // Completely outside range should be empty
        assert_eq!(
            sl.iter_line_info_r(RVLine::new(0, 0)..=RVLine::new(1, 5))
                .collect::<Vec<_>>(),
            Vec::new()
        );
        // Should include itself
        assert_eq!(
            sl.iter_line_info_r(RVLine::new(10, 0)..=RVLine::new(10, 0))
                .count(),
            1
        );
        // Typical case
        assert_eq!(
            sl.iter_line_info_r(RVLine::new(10, 0)..=RVLine::new(10, 2))
                .count(),
            3
        );
        assert_eq!(
            sl.iter_line_info_r(RVLine::new(10, 0)..=RVLine::new(10, 3))
                .count(),
            4
        );
        // Should only include what is within the interval
        assert_eq!(
            sl.iter_line_info_r(RVLine::new(10, 0)..=RVLine::new(10, 5))
                .count(),
            4
        );
        assert_eq!(
            sl.iter_line_info_r(RVLine::new(0, 0)..=RVLine::new(10, 5))
                .count(),
            4
        );
    }

    #[test]
    fn a_selection_of_a_wrapped_indented_line_paints_each_row_in_its_place() {
        const SELECTED: Color = Color::from_rgb8(1, 2, 3);
        /// All of `text` selected in an editor in a window `width` wide.
        fn selected(text: &str, width: f64) -> (Editor, HeadlessHarness) {
            let root = TestRoot::new();
            let view = TextEditor::new(text)
                .editor_style(|s| s.selection_color(SELECTED))
                .style(|s| s.size_full());
            let ed = view.editor().clone();
            let mut harness = HeadlessHarness::new_with_size(root, view, width, 300.0);
            ed.cursor.update(|cursor| {
                cursor.set_insert(Selection::region(0, text.len(), CursorAffinity::Backward))
            });
            harness.settle().unwrap();
            (ed, harness)
        }
        for indent in ["            ", "\t\t\t"] {
            let line = format!("{indent}serde_json::to_value(Response {{}}).unwrap();");
            let text = format!("{line}\nnext");
            let x_of = |ed: &Editor, col| {
                let affinity = CursorAffinity::Backward;
                ed.line_point_of_line_col(0, col, affinity, true).x
            };
            // `beside` is what the window has beside the text.
            let (indent_width, line_width, beside) = {
                let (ed, _harness) = selected(&text, 10_000.0);
                (
                    x_of(&ed, indent.len()),
                    x_of(&ed, line.len()),
                    10_000.0 - ed.viewport.get_untracked().width(),
                )
            };
            let step = indent_width / 4.0;
            let widths = (2..)
                .map(|n| f64::from(n) * step)
                .take_while(|width| *width < line_width);
            let mut alone = 0;
            for width in widths {
                let (ed, mut harness) = selected(&text, beside + width);
                let layout = ed.text_layout(0);
                let row = |n| layout.text.visual_line_text_range(n).expect("a row");
                if row(0) != (0..indent.len()) {
                    continue;
                }
                alone += 1;
                let painted: Vec<_> = harness
                    .paint_record()
                    .entries()
                    .iter()
                    .filter_map(|entry| match entry {
                        PaintEntry::Fill { path, brush, .. } if *brush == SELECTED.into() => {
                            let rect = path.bounding_box();
                            Some((rect.x0, rect.y0, rect.width()))
                        }
                        _ => None,
                    })
                    .collect();
                let line_height = f64::from(ed.line_height(0));
                let rows = painted.len() - 1;
                assert_eq!(
                    row(rows - 1).end,
                    layout.text.text().len(),
                    "at {width}: {painted:?}"
                );
                let left = painted[0].0;
                for (n, (x, y, painted_width)) in painted.iter().enumerate() {
                    let at = (left, n as f64 * line_height);
                    assert_eq!((*x, *y), at, "row {n} at {width}");
                    if n + 1 < rows {
                        // With some fonts the space that the row ends with is past the edge.
                        let end = x_of(&ed, row(n).end).min(ed.wrap_edge());
                        assert_eq!(*painted_width, end, "row {n} at {width}");
                    }
                }
                assert!(painted[0].2 > 0.0, "the indent is painted: {painted:?}");
            }
            assert!(
                alone > 2,
                "{indent:?} is a row of its own at {alone} widths"
            );
        }
    }

    /// Nothing is scrolled then, so the text moves down by the rows that the line is wrapped onto.
    #[test]
    fn a_line_laid_out_above_the_view_leaves_it_where_it_is_scrolled() {
        let root = TestRoot::new();
        let view = TextEditor::new("some words of a line\n".repeat(200))
            .editor_style(|s| s.wrap_method(WrapMethod::WrapWidth { width: 60.0 }))
            .style(|s| s.size_full());
        let ed = view.editor().clone();
        let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
        harness.settle().unwrap();
        let line_height = f64::from(ed.line_height(0));
        ed.scroll_to.set(Some(Vec2::new(0.0, 150.0 * line_height)));
        harness.settle().unwrap();
        let scrolled = ed.viewport.get_untracked();
        assert_eq!(scrolled.y0, 150.0 * line_height);
        for line in [60, 50, 61] {
            assert!(ed.text_layout(line).line_count() > 1);
            harness.settle().unwrap();
            assert_eq!(ed.viewport.get_untracked(), scrolled, "line {line}");
            let shown = ed.screen_lines.get_untracked();
            let first = shown.iter_line_info().next().unwrap();
            let row = ed.vline_of_rvline(first.vline_info.rvline).get();
            assert_eq!(first.vline_y, row as f64 * line_height, "line {line}");
            let last = shown.iter_line_info().last().unwrap();
            assert!(first.vline_y <= scrolled.y0, "line {line}");
            assert!(last.vline_y + line_height >= scrolled.y1, "line {line}");
        }
    }

    #[test]
    fn the_view_follows_spaces_typed_past_its_edge() {
        for below in ["", "\nmore"] {
            let root = TestRoot::new();
            let view = TextEditor::new(format!("some words{below}"))
                .editor_style(|s| s.wrap_method(WrapMethod::None))
                .style(|s| s.size_full());
            let ed = view.editor().clone();
            let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
            let at = "some words".len();
            let caret = Selection::caret(at, CursorAffinity::Backward);
            ed.cursor.update(|cursor| cursor.set_insert(caret));
            harness.settle().unwrap();
            for n in 1..=80 {
                ed.receive_char(" ");
                harness.settle().unwrap();
                let (offset, affinity) = ed.cursor.with_untracked(|c| (c.offset(), c.affinity()));
                assert_eq!(offset, at + n);
                let x = ed.line_point_of_offset(offset, affinity).x;
                let view = ed.viewport.get_untracked();
                let shows = (view.x0 - 0.01..=view.x1 + 0.01).contains(&x);
                assert!(
                    shows,
                    "{below:?} below, {n} spaces: the caret at {x}, the view {view:?}"
                );
            }
            assert!(ed.viewport.get_untracked().x0 > 100.0, "it has scrolled");
        }
    }

    /// Where the caret is painted, claimed to be in view and to have nothing to scroll to beyond
    /// the edge that the text wraps at.
    #[track_caller]
    fn caret_in_wrapped_text(ed: &Editor, when: &str) -> (f64, f64) {
        let ResolvedWrap::Width(edge) = ed.lines.wrap() else {
            panic!("the text wraps");
        };
        let edge = f64::from(edge);
        let (offset, affinity) = ed.cursor.with_untracked(|c| (c.offset(), c.affinity()));
        let LineRegion { x, width, .. } = cursor_caret(ed, offset, false, affinity);
        let view = ed.viewport.get_untracked();
        // At the end of the widest line half of it is beyond the text, wrapped or not.
        let widest = ed.max_line_width();
        let beyond = if widest < edge { 1.01 } else { 0.01 };
        assert!(
            x + 1.0 >= view.x0 && x + width <= view.x1 + beyond,
            "{when}: the caret at {x}, {width} wide, the view {view:?}"
        );
        assert!(widest <= edge, "{when}: {widest} wide, wrapped at {edge}");
        let end = edge.max(view.width());
        assert!(view.x1 <= end + 0.01, "{when}: {view:?}");
        let block = cursor_caret(ed, offset, true, affinity);
        assert!(block.x + block.width <= edge + 0.01, "{when}: {block:?}");
        let (above, _) = ed.points_of_offset(offset, affinity);
        assert!(above.x <= edge, "{when}: a window opens at {above:?}");
        (x + width, edge)
    }

    #[test]
    fn the_caret_among_spaces_past_the_edge_of_wrapped_text_is_at_the_edge() {
        let wraps = [
            WrapMethod::EditorWidth,
            WrapMethod::WrapWidth { width: 150.0 },
            WrapMethod::WrapWidth { width: 500.0 },
        ];
        for (wrap, typed) in wraps
            .into_iter()
            .flat_map(|wrap| [" ", "\t"].map(|typed| (wrap, typed)))
        {
            for (before, after) in [("some words", ""), ("some", " words\nand more")] {
                let root = TestRoot::new();
                let view = TextEditor::new(format!("{before}{after}"))
                    .editor_style(move |s| s.wrap_method(wrap))
                    .style(|s| s.size_full());
                let ed = view.editor().clone();
                let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
                let caret = Selection::caret(before.len(), CursorAffinity::Backward);
                ed.cursor.update(|cursor| cursor.set_insert(caret));
                harness.settle().unwrap();
                let mut at_edge = 0;
                for n in 1.. {
                    ed.receive_char(typed);
                    harness.settle().unwrap();
                    let when = format!("{wrap}, {n} of {typed:?} before {after:?}");
                    let (right, edge) = caret_in_wrapped_text(&ed, &when);
                    let offset = ed.cursor.with_untracked(|c| c.offset());
                    assert_eq!(offset, before.len() + n, "{when}");
                    at_edge += usize::from(right == edge);
                    if at_edge > 10 {
                        break;
                    }
                    assert!(n < 1000, "{when}: the caret at {right}");
                }
                ed.receive_char("z");
                harness.settle().unwrap();
                let when = format!("{wrap}, z after {typed:?} before {after:?}");
                let (right, _) = caret_in_wrapped_text(&ed, &when);
                let (offset, affinity) = ed.cursor.with_untracked(|c| (c.offset(), c.affinity()));
                let after_z = ed.line_point_of_offset(offset, affinity);
                assert_eq!(right, after_z.x + 1.0, "{when}");
                assert!(after_z.y > 0.0, "{when}: on a row of its own");
            }
        }
    }

    #[test]
    fn the_caret_at_the_end_of_each_wrapped_row_is_in_view() {
        for text in [
            "some words of many a length, wrapped ",
            "a\ttab or\t\ttwo  of  them ",
        ] {
            let root = TestRoot::new();
            let width = RwSignal::new(300.0);
            let view = TextEditor::new(text.repeat(20))
                .editor_style(|s| s.wrap_method(WrapMethod::EditorWidth))
                .style(move |s| s.width(width.get()).height_full());
            let ed = view.editor().clone();
            let mut harness = HeadlessHarness::new_with_size(root, view, 600.0, 400.0);
            for wide in (200..=400).step_by(3) {
                width.set(f64::from(wide));
                harness.settle().unwrap();
                for row in 0..8 {
                    let range = ed.text_layout(0).text.visual_line_text_range(row).unwrap();
                    let run = |command| {
                        let command = Command::Move(command);
                        ed.doc()
                            .run_command(&ed, &command, None, Modifiers::empty());
                    };
                    let start = |offset| {
                        ed.cursor.update(|cursor| {
                            cursor.set_insert(Selection::caret(offset, CursorAffinity::Forward))
                        })
                    };
                    for how in ["End", "Right", "a click"] {
                        match how {
                            "End" => {
                                start(range.start);
                                run(MoveCommand::LineEnd);
                            }
                            "Right" => {
                                start(range.end - 1);
                                run(MoveCommand::Right);
                            }
                            _ => {
                                let y = (row as f64 + 0.5) * f64::from(ed.line_height(0));
                                let point = Point::new(ed.viewport.get_untracked().x1, y);
                                let (offset, _, affinity) = ed.offset_of_point(Mode::Insert, point);
                                ed.cursor.update(|cursor| {
                                    cursor.set_insert(Selection::caret(offset, affinity))
                                });
                            }
                        }
                        harness.settle().unwrap();
                        let when = format!("{wide} wide, {how} on row {row} of {text:?}");
                        caret_in_wrapped_text(&ed, &when);
                        assert_eq!(ed.viewport.get_untracked().x0, 0.0, "{when}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_selection_in_wrapped_text_ends_at_the_edge() {
        const SELECTED: Color = Color::from_rgb8(1, 2, 3);
        for spaces in [0, 1, 100] {
            let text = format!("some words{}\nand", " ".repeat(spaces));
            let root = TestRoot::new();
            // The first line ends a hair before the edge.
            let wrap = RwSignal::new(1000.0);
            let view = TextEditor::new(text.clone())
                .editor_style(move |s| {
                    let width = wrap.get();
                    s.selection_color(SELECTED)
                        .wrap_method(WrapMethod::WrapWidth { width })
                })
                .style(|s| s.size_full());
            let ed = view.editor().clone();
            let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
            let at = "some words".len();
            let end_of_words = ed.line_point_of_offset(at, CursorAffinity::Backward).x;
            let edge = end_of_words + 2.0;
            wrap.set(edge as f32);
            let end = text.len();
            let visual = |mode| CursorMode::Visual {
                start: 0,
                end: end - 1,
                mode,
                affinity: CursorAffinity::Backward,
            };
            for mode in [
                CursorMode::Insert(Selection::region(0, end, CursorAffinity::Backward)),
                visual(VisualMode::Normal),
                visual(VisualMode::Linewise),
                visual(VisualMode::Blockwise),
            ] {
                ed.cursor.update(|cursor| cursor.mode = mode.clone());
                harness.settle().unwrap();
                let left = ed.window_origin.get_untracked().x;
                let record = harness.paint_record();
                let painted = record.entries().iter().filter_map(|entry| match entry {
                    PaintEntry::Fill { path, brush, .. } if *brush == SELECTED.into() => {
                        Some(path.bounding_box().x1 - left)
                    }
                    _ => None,
                });
                let widest = painted.fold(0.0, f64::max);
                assert!(
                    0.0 < widest && widest <= edge + 0.01,
                    "{spaces} spaces, {mode:?}: painted to {widest}, wrapped at {edge}"
                );
            }
        }
    }

    #[test]
    fn a_letter_brings_one_layout() {
        for wrap in [WrapMethod::None, WrapMethod::EditorWidth] {
            let root = TestRoot::new();
            let view = TextEditor::new("some words\n".repeat(50))
                .editor_style(move |s| s.wrap_method(wrap))
                .style(|s| s.size_full());
            let ed = view.editor().clone();
            let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
            harness.settle().unwrap();
            // Each read starts a new count.
            harness.counts();
            for letter in ["x", " ", "y"] {
                ed.receive_char(letter);
                harness.settle().unwrap();
                assert_eq!(harness.counts().layouts, 1, "{wrap}, {letter:?}");
            }
        }
    }

    #[test]
    fn a_selection_over_the_rows_of_a_long_word_paints_the_letters_it_holds() {
        const SELECTED: Color = Color::from_rgb8(1, 2, 3);
        let root = TestRoot::new();
        let view = TextEditor::new("x".repeat(200))
            .editor_style(|s| s.selection_color(SELECTED))
            .style(|s| s.size_full());
        let ed = view.editor().clone();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 300.0);
        let row = ed
            .text_layout(0)
            .text
            .visual_line_text_range(0)
            .unwrap()
            .end;
        assert!((10..100).contains(&row), "{row} letters in a row");
        let letter = ed.line_point_of_offset(1, CursorAffinity::Backward).x;
        let line_height = f64::from(ed.line_height(0));
        // Where the text starts beside the gutter, from the first selection, of all of a row.
        let mut left = None;
        for (start, end) in [
            (0, row),
            (3, row - 2),
            (3, row),
            (row, row + 4),
            (row - 1, row + 1),
            (0, 2 * row),
            (row, 2 * row),
            (3, 2 * row + 4),
        ] {
            for affinity in [CursorAffinity::Backward, CursorAffinity::Forward] {
                ed.cursor
                    .update(|cursor| cursor.set_insert(Selection::region(start, end, affinity)));
                harness.settle().unwrap();
                let painted: Vec<_> = harness
                    .paint_record()
                    .entries()
                    .iter()
                    .filter_map(|entry| match entry {
                        PaintEntry::Fill { path, brush, .. } if *brush == SELECTED.into() => {
                            Some(path.bounding_box())
                        }
                        _ => None,
                    })
                    .filter(|rect| rect.width() > 0.0)
                    .map(|rect| {
                        let left = *left.get_or_insert(rect.x0);
                        let first = ((rect.x0 - left) / letter).round() as usize;
                        let last = ((rect.x1 - left) / letter).round() as usize;
                        ((rect.y0 / line_height).round() as usize, first, last)
                    })
                    .collect();
                let expected: Vec<_> = (0..3)
                    .map(|n| {
                        let first = start.max(n * row);
                        let last = end.min((n + 1) * row);
                        (
                            n,
                            first.saturating_sub(n * row),
                            last.saturating_sub(n * row),
                        )
                    })
                    .filter(|(_, first, last)| first < last)
                    .collect();
                assert_eq!(
                    painted, expected,
                    "{start}..{end} {affinity:?}, {row} in a row"
                );
            }
        }
    }

    #[test]
    fn a_selection_paints_the_whitespace_a_line_ends_in() {
        const SELECTED: Color = Color::from_rgb8(1, 2, 3);
        for (text, start, end) in [
            ("ab     \ncd", 0, 9),
            ("ab     \ncd", 3, 6),
            ("a\t\t\ncd", 2, 5),
        ] {
            for wraps in [true, false] {
                let root = TestRoot::new();
                let view = TextEditor::new(text)
                    .editor_style(move |s| {
                        let s = s.selection_color(SELECTED);
                        match wraps {
                            true => s.wrap_method(WrapMethod::EditorWidth),
                            false => s.wrap_method(WrapMethod::None),
                        }
                    })
                    .style(|s| s.size_full());
                let ed = view.editor().clone();
                let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
                let selection = Selection::region(start, end, CursorAffinity::Backward);
                ed.cursor
                    .update(|cursor| cursor.set_mode(CursorMode::Insert(selection)));
                harness.settle().unwrap();
                let record = harness.paint_record();
                let first = record.entries().iter().find_map(|entry| match entry {
                    PaintEntry::Fill { path, brush, .. } if *brush == SELECTED.into() => {
                        Some(path.bounding_box().width())
                    }
                    _ => None,
                });
                let x = |at| ed.line_point_of_offset(at, CursorAffinity::Backward).x;
                let line_end = text.find('\n').unwrap();
                let line_break = if end > line_end {
                    super::CHAR_WIDTH
                } else {
                    0.0
                };
                let expected = x(end.min(line_end)) - x(start) + line_break;
                let off = (first.unwrap() - expected).abs();
                assert!(
                    off < 0.01,
                    "{text:?} {start}..{end}: {first:?}, not {expected}"
                );
            }
        }
    }

    #[test]
    fn a_blockwise_selection_paints_to_the_end_of_the_character_at_its_last_column() {
        const SELECTED: Color = Color::from_rgb8(1, 2, 3);
        let words = "some words ".repeat(12);
        // Where the block starts and ends, and whether the line wraps.
        for (text, start, end, wraps) in [
            (format!("{words}\nab"), 2, 60, true),
            (format!("{words}あ"), 2, words.len(), true),
            ("aあbc\nabcdef".to_string(), 1, 7, false),
            ("aあbc\nabcdef".to_string(), 0, 1, false),
        ] {
            let root = TestRoot::new();
            let view = TextEditor::new(text.clone())
                .editor_style(|s| s.selection_color(SELECTED))
                .style(|s| s.size_full());
            let ed = view.editor().clone();
            let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
            ed.cursor.update(|cursor| {
                cursor.set_mode(CursorMode::Visual {
                    start,
                    end,
                    mode: VisualMode::Blockwise,
                    affinity: CursorAffinity::Backward,
                })
            });
            harness.settle().unwrap();
            let painted: Vec<_> = harness
                .paint_record()
                .entries()
                .iter()
                .filter_map(|entry| match entry {
                    PaintEntry::Fill { path, brush, .. } if *brush == SELECTED.into() => {
                        Some(path.bounding_box().width())
                    }
                    _ => None,
                })
                .collect();

            let rope = ed.rope_text();
            let (_, a) = rope.offset_to_line_col(start);
            let (last_line, b) = rope.offset_to_line_col(end);
            let (left, right) = (a.min(b), a.max(b));
            let x = |line, col, affinity| ed.line_point_of_line_col(line, col, affinity, true).x;
            let expected: Vec<_> = ed.screen_lines.with_untracked(|lines| {
                let rows = lines.iter_line_info().map(|info| info.vline_info);
                rows.filter(|row| row.rvline.line <= last_line)
                    .filter_map(|row| {
                        let line = row.rvline.line;
                        let line_start = rope.offset_of_line(line);
                        let row_end = row.interval.end.min(rope.line_end_offset(line, true));
                        let first = row.interval.start - line_start;
                        // The end of the last character of the row that starts by `right`.
                        let end = text[line_start..row_end]
                            .char_indices()
                            .filter(|(at, _)| *at <= right)
                            .map(|(at, c)| at + c.len_utf8())
                            .next_back()?;
                        (end > left && first <= right).then(|| {
                            x(line, end, CursorAffinity::Backward)
                                - x(line, left, CursorAffinity::Forward)
                        })
                    })
                    .collect()
            });
            assert_eq!(
                expected.len() > last_line + 1,
                wraps,
                "{text:?}: {expected:?}"
            );
            assert_eq!(painted, expected, "{start} to {end} in {text:?}");
        }
    }

    #[test]
    fn the_caret_blinks_from_its_last_move() {
        const CARET: Color = Color::from_rgb8(1, 2, 3);
        let root = TestRoot::new();
        let view = TextEditor::new("some words")
            .editor_style(|s| s.cursor_color(CARET))
            .style(|s| s.size_full());
        let ed = view.editor().clone();
        let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
        harness.click(100.0, 5.0);
        harness.settle().unwrap();
        let place = |offset| {
            ed.cursor.update(|cursor| {
                cursor.set_insert(Selection::caret(offset, CursorAffinity::Backward))
            })
        };
        let step = |harness: &mut HeadlessHarness, ms| {
            harness.settle().unwrap();
            harness.advance_clock(Duration::from_millis(ms));
            harness.settle().unwrap();
            let record = harness.paint_record();
            let is_caret = |entry: &&PaintEntry| matches!(entry, PaintEntry::Fill { brush, .. } if *brush == CARET.into());
            record.entries().iter().filter(is_caret).count() == 1
        };
        place(1);
        assert!(step(&mut harness, 0));
        assert!(!step(&mut harness, 500));
        assert!(step(&mut harness, 500));
        assert!(!step(&mut harness, 500));

        // A move shows it, and its interval starts again.
        place(2);
        assert!(step(&mut harness, 250));
        place(3);
        assert!(step(&mut harness, 250));
        assert!(step(&mut harness, 249));
        assert!(!step(&mut harness, 1));
    }

    /// An editor whose place alone changes size lays out as one opened at that size does.
    #[test]
    fn an_editor_follows_the_size_of_its_place() {
        type Size = (f64, f64);
        let open = |lines: usize, beyond: bool, size: RwSignal<Size>| {
            let text = "a line\n".repeat(lines);
            let editor = Rc::new(RefCell::new(None));
            let made = editor.clone();
            let harness = HeadlessHarness::open(
                move |_| {
                    let view = TextEditor::new(text)
                        .editor_style(move |s| s.scroll_beyond_last_line(beyond))
                        .style(move |s| s.width(size.get().0).height(size.get().1));
                    made.replace(Some(view.editor().clone()));
                    view
                },
                (600.0, 600.0),
            );
            (harness, editor.take().unwrap())
        };
        let laid_out = |(harness, editor): &mut (HeadlessHarness, Editor)| {
            harness.settle().unwrap();
            let view = editor.editor_view_id.get_untracked().unwrap();
            (
                view.layout_rect_in_parent(),
                editor.viewport.get_untracked(),
            )
        };
        for lines in [3, 30] {
            for beyond in [false, true] {
                for (from, to) in [
                    ((200.0, 100.0), (200.0, 300.0)),
                    ((200.0, 300.0), (200.0, 100.0)),
                    ((200.0, 100.0), (400.0, 100.0)),
                    ((400.0, 100.0), (200.0, 100.0)),
                ] {
                    let size = RwSignal::new(from);
                    let mut editor = open(lines, beyond, size);
                    laid_out(&mut editor);
                    size.set(to);
                    let followed = laid_out(&mut editor);
                    let opened = laid_out(&mut open(lines, beyond, RwSignal::new(to)));
                    assert_eq!(
                        followed, opened,
                        "{lines} lines from {from:?} to {to:?}, scroll_beyond_last_line {beyond}"
                    );
                }
            }
        }
    }

    /// As [`an_editor_follows_the_size_of_its_place`], for a view that is not absolutely
    /// positioned.
    #[test]
    fn a_bare_editor_view_follows_a_place_of_its_own_size_there_and_back() {
        let size = RwSignal::new((200.0, 100.0));
        let made = Rc::new(Cell::new(None));
        let kept = made.clone();
        let mut harness = HeadlessHarness::open(
            move |_| {
                let cx = Scope::current();
                let doc = Rc::new(TextDocument::new(cx, "a line\n".repeat(3)));
                let editor = Editor::new(cx, doc, Rc::new(SimpleStyling::new()), false);
                let view = EditorView::new(RwSignal::new(editor), |_| true);
                kept.set(Some(view.id()));
                Stack::vertical()
                    .children(view)
                    .style(move |s| s.width(size.get().0).height(size.get().1))
            },
            (600.0, 600.0),
        );
        let mut laid_out = |to| {
            size.set(to);
            harness.settle().unwrap();
            made.get().unwrap().layout_rect_in_parent().size()
        };
        let opened = laid_out((200.0, 100.0));
        for to in [(200.0, 300.0), (400.0, 100.0)] {
            let followed = laid_out(to);
            assert_eq!((followed.width, followed.height), to);
            assert_eq!(laid_out((200.0, 100.0)), opened, "back from {to:?}");
        }
    }

    /// An editor in a place that takes its size from it comes to rest, and is as high as its
    /// text where nothing else gives the place a height.
    #[test]
    fn an_editor_does_not_stretch_a_place_that_wraps_it() {
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Place {
            Bare,
            Padded,
            Bordered,
            EditorPadded,
            BesideALabel,
            TwoEditors,
        }
        use Place::*;
        for beyond in [false, true] {
            let mut bare = None;
            for kind in [
                Bare,
                Padded,
                Bordered,
                EditorPadded,
                BesideALabel,
                TwoEditors,
            ] {
                let made = Rc::new(RefCell::new(None));
                let editor = made.clone();
                let mut harness = HeadlessHarness::open(
                    move |_| {
                        let editor = || {
                            let cx = Scope::current();
                            let doc = Rc::new(TextDocument::new(cx, "a line\n".repeat(3)));
                            let editor = Editor::new(cx, doc, Rc::new(SimpleStyling::new()), false);
                            EditorView::new(RwSignal::new(editor), |_| true).style(move |s| {
                                s.set(ScrollBeyondLastLine, beyond)
                                    .apply_if(kind == EditorPadded, |s| s.padding(10.0))
                            })
                        };
                        let view = editor();
                        made.replace(Some(view.id()));
                        let mut views = vec![view.into_any()];
                        match kind {
                            BesideALabel => views.push(Label::new("A label").into_any()),
                            TwoEditors => views.push(editor().into_any()),
                            _ => {}
                        }
                        let changes = Cell::new(0);
                        let place = Stack::vertical()
                            .children(views)
                            .style(move |s| match kind {
                                Padded => s.padding(10.0),
                                Bordered => s.border(3.0),
                                _ => s,
                            })
                            .on_event_cont(listener::LayoutChanged, move |_, _| {
                                changes.set(changes.get() + 1);
                                assert!(
                                    changes.get() <= 6,
                                    "{kind:?}, scroll_beyond_last_line {beyond}: the place keeps growing"
                                );
                            });
                        Stack::new().children((place,)).style(|s| s.items_start())
                    },
                    (600.0, 600.0),
                );
                harness.settle().unwrap();
                if !beyond && matches!(kind, Bare | Padded | Bordered) {
                    let size = editor.take().unwrap().layout_rect_in_parent().size();
                    assert_eq!(size, *bare.get_or_insert(size), "{kind:?}");
                }
            }
        }
    }

    /// Under a panel whose height an app works out from the whole, the place of the editor changes
    /// in two layouts of one update.
    #[test]
    fn an_editor_follows_a_place_that_changes_twice_in_an_update() {
        let open = |height: f64, beyond: bool| {
            let made = Rc::new(RefCell::new(None));
            let editor = made.clone();
            let harness = HeadlessHarness::open(
                move |_| {
                    let panel = RwSignal::new(0.0);
                    let view = TextEditor::new("a line\n".repeat(3))
                        .editor_style(move |s| s.scroll_beyond_last_line(beyond))
                        .style(|s| s.width_full().flex_grow(1.0).min_height(0));
                    made.replace(Some(view.editor().clone()));
                    let above = Empty::new()
                        .style(move |s| s.width_full().height(panel.get()).flex_shrink(0.0));
                    Stack::vertical()
                        .children((above, view))
                        .style(|s| s.size_full())
                        .on_event_cont(listener::LayoutChanged, move |_, layout| {
                            panel.set(layout.new_box.height() / 4.0)
                        })
                },
                (400.0, height),
            );
            (harness, editor.take().unwrap())
        };
        let laid_out = |(harness, editor): &mut (HeadlessHarness, Editor)| {
            harness.settle().unwrap();
            let view = editor.editor_view_id.get_untracked().unwrap();
            (
                view.layout_rect_in_parent(),
                editor.viewport.get_untracked(),
            )
        };
        for beyond in [false, true] {
            for (from, to) in [(200.0, 400.0), (400.0, 200.0)] {
                let case = format!("{from} to {to}, scroll_beyond_last_line {beyond}");
                let mut followed = open(from, beyond);
                laid_out(&mut followed);
                followed.0.set_size(400.0, to);
                let mut opened = open(to, beyond);
                let (view, viewport) = laid_out(&mut opened);
                assert_eq!(laid_out(&mut followed), (view, viewport), "{case}");
                assert_eq!(viewport.height(), to * 0.75, "{case}: the place");
                let line = f64::from(opened.1.line_height(0));
                let text = line * (opened.1.last_vline().get() + 1) as f64;
                let after = if beyond {
                    viewport.height().min(text) - line
                } else {
                    0.0
                };
                assert_eq!(view.height(), viewport.height().max(text) + after, "{case}");
            }
        }
    }

    /// Each edit lays the editor out once more, by which a place that wraps it can grow, but the
    /// editor does not follow that.
    #[test]
    fn an_edit_does_not_stretch_the_place_twice() {
        for (beyond, beside) in [(false, false), (true, false), (false, true)] {
            let made = Rc::new(RefCell::new(None));
            let parts = made.clone();
            let mut harness = HeadlessHarness::open(
                move |_| {
                    let cx = Scope::current();
                    let doc = Rc::new(TextDocument::new(cx, "a line\n".repeat(3)));
                    let editor = Editor::new(cx, doc, Rc::new(SimpleStyling::new()), false);
                    let view = EditorView::new(RwSignal::new(editor.clone()), |_| true)
                        .style(move |s| s.set(ScrollBeyondLastLine, beyond));
                    let other = Empty::new().style(move |s| s.height(if beside { 30 } else { 0 }));
                    let place = Stack::vertical().children((view, other));
                    made.replace(Some((place.view_id(), editor)));
                    Stack::new().children(place).style(|s| s.items_start())
                },
                (600.0, 600.0),
            );
            harness.settle().unwrap();
            let (place, editor) = parts.take().unwrap();
            let line = f64::from(editor.line_height(0));
            let text = line * (editor.last_vline().get() + 1) as f64;
            let once = match (beyond, beside) {
                (true, _) => text - line,
                (_, true) => 30.0,
                _ => 0.0,
            };
            for _ in 0..3 {
                let before = place.layout_rect_in_parent().height();
                editor.doc().edit_single(
                    Selection::caret(0, CursorAffinity::Backward),
                    "x",
                    EditType::InsertChars,
                );
                harness.settle().unwrap();
                let grown = place.layout_rect_in_parent().height() - before;
                assert!(
                    grown <= once,
                    "scroll_beyond_last_line {beyond}, beside another {beside}: {grown} for {once}"
                );
            }
        }
    }

    #[test]
    fn an_undo_takes_back_what_was_typed_since_the_caret_moved() {
        for (how, last) in [("stays", "one"), ("a click", "oneab"), ("a key", "oneab")] {
            let root = TestRoot::new();
            let view = TextEditor::new("one").styling(SimpleStyling::new());
            let editor = view.editor().clone();
            let view = view
                .editor_style(|s| s.hide_gutter(true))
                .style(|s| s.size(300.0, 100.0));
            let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 100.0);
            harness.rebuild();
            harness.click(150.0, 10.0);
            harness.type_text("ab");
            match how {
                "a click" => harness.click(1.0, 10.0),
                "a key" => {
                    harness.key_press(
                        Key::Named(NamedKey::ArrowLeft),
                        Code::ArrowLeft,
                        Modifiers::empty(),
                    );
                }
                _ => {}
            }
            harness.type_text("cd");
            harness.settle().unwrap();
            let text = || editor.doc().text().to_string();
            assert_eq!(text().len(), 7, "{how}");
            let undo = Command::Edit(EditCommand::Undo);
            editor
                .doc()
                .run_command(&editor, &undo, None, Modifiers::empty());
            assert_eq!(text(), last, "{how}");
        }
    }

    #[test]
    fn what_an_input_method_composes_is_shown_until_it_is_committed() {
        use crate::event::ImeEvent;
        let root = TestRoot::new();
        let view = TextEditor::new("ab").styling(SimpleStyling::new());
        let editor = view.editor().clone();
        let view = view.style(|s| s.size(300.0, 100.0));
        let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 100.0);
        harness.rebuild();
        harness.click(150.0, 10.0);
        harness.rebuild();
        let mut composed = |event: ImeEvent| {
            harness.dispatch_event(crate::event::Event::Ime(event));
            harness.rebuild();
            let shown = editor.text_layout(0).text.text().to_string();
            (shown, editor.doc().text().to_string())
        };
        let both = |shown: &str, text: &str| (shown.to_string(), text.to_string());
        for (letters, shown) in [("n", "abn"), ("ni", "abni"), ("", "ab"), ("h", "abh")] {
            let cursor = Some((letters.len(), letters.len()));
            let text = letters.to_string();
            let preedit = ImeEvent::Preedit { text, cursor };
            assert_eq!(composed(preedit), both(shown, "ab"));
        }
        let commit = ImeEvent::Commit("好".to_string());
        assert_eq!(composed(commit), both("ab好", "ab好"));
    }

    /// Whether the row of the caret is in view.
    #[track_caller]
    fn assert_caret_in_view(ed: &Editor, what: &str) {
        let (offset, affinity) = ed
            .cursor
            .with_untracked(|cursor| (cursor.offset(), cursor.affinity()));
        let (top, bottom) = ed.points_of_offset(offset, affinity);
        let view = ed.viewport.get_untracked();
        assert!(
            view.y0 <= top.y && bottom.y <= view.y1,
            "{what}: the row {}..{} of {offset} is not in {view:?}",
            top.y,
            bottom.y,
        );
    }

    #[test]
    fn a_caret_that_goes_to_lines_without_a_layout_is_in_view() {
        for words in [3, 8, 60] {
            for surrounding in [0, 1, 4] {
                let root = TestRoot::new();
                let line = "some words ".repeat(words);
                let view = TextEditor::new(vec![line; 60].join("\n"))
                    .editor_style(move |s| {
                        s.wrap_method(WrapMethod::EditorWidth)
                            .cursor_surrounding_lines(surrounding)
                    })
                    .style(|s| s.size_full());
                let ed = view.editor().clone();
                let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
                harness.settle().unwrap();
                for to in [9, 59, 30, 31, 45, 29, 12, 13, 0, 16, 59, 50, 0] {
                    let what = format!("{words} words, {surrounding} around, line {to}");
                    let offset = ed.rope_text().offset_of_line(to) + words * 5;
                    ed.cursor.update(|cursor| {
                        cursor.set_insert(Selection::caret(offset, CursorAffinity::Forward))
                    });
                    harness.settle().unwrap();
                    assert_caret_in_view(&ed, &what);
                }
            }
        }
    }

    #[test]
    fn a_caret_is_in_a_view_lower_than_the_lines_asked_for_around_it() {
        for wrap in [WrapMethod::None, WrapMethod::EditorWidth] {
            for (surrounding, rows) in [(5, 5.5), (5, 11.0), (1, 2.0), (2, 1.5), (1, 1.0), (0, 1.0)]
            {
                let root = TestRoot::new();
                let line = "some words ".repeat(8);
                let view = TextEditor::new(vec![line; 60].join("\n"))
                    .editor_style(move |s| {
                        s.wrap_method(wrap).cursor_surrounding_lines(surrounding)
                    })
                    .style(|s| s.size_full());
                let ed = view.editor().clone();
                let height = rows * f64::from(ed.line_height(0));
                let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, height);
                harness.settle().unwrap();
                for to in [1, 2, 3, 9, 8, 7, 6, 30, 31, 29, 12, 13, 59, 58, 0] {
                    let what = format!("{surrounding} around in {rows} rows, line {to}");
                    let offset = ed.rope_text().offset_of_line(to);
                    ed.cursor.update(|cursor| {
                        cursor.set_insert(Selection::caret(offset, CursorAffinity::Forward))
                    });
                    harness.settle().unwrap();
                    assert_caret_in_view(&ed, &what);
                }
            }
        }
    }

    /// An edit drops all layouts, and the end of the text holds the view back.
    #[test]
    fn a_caret_that_types_at_the_end_of_wrapped_text_stays_in_view() {
        for words in [6, 20, 60] {
            for height in [200.0, 300.0, 500.0] {
                let root = TestRoot::new();
                let line = "some words ".repeat(words);
                let view = TextEditor::new(vec![line; 30].join("\n"))
                    .editor_style(|s| s.wrap_method(WrapMethod::EditorWidth))
                    .style(|s| s.size_full());
                let ed = view.editor().clone();
                let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, height);
                harness.settle().unwrap();
                let end = Selection::caret(ed.text().len(), CursorAffinity::Backward);
                ed.cursor.update(|cursor| cursor.set_insert(end));
                harness.settle().unwrap();
                for letter in "\nabc def\n\nmore of it".chars() {
                    match letter {
                        '\n' => drop(ed.doc().run_command(
                            &ed,
                            &Command::Edit(EditCommand::InsertNewLine),
                            None,
                            Modifiers::empty(),
                        )),
                        letter => ed.receive_char(&letter.to_string()),
                    }
                    harness.settle().unwrap();
                    assert_caret_in_view(&ed, &format!("{words} words, {height}, {letter:?}"));
                }
            }
        }
    }

    #[test]
    fn a_caret_that_goes_into_a_line_wider_than_those_seen_is_in_view() {
        let wide = "a wide line that is wider than the editor by far, some words more";
        let root = TestRoot::new();
        let text = "short\n".repeat(100) + wide + "\nshort";
        let end = text.find(wide).unwrap() + wide.len();
        let view = TextEditor::new(text)
            .editor_style(|s| s.wrap_method(WrapMethod::None))
            .style(|s| s.size_full());
        let ed = view.editor().clone();
        let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
        harness.settle().unwrap();
        ed.cursor
            .update(|cursor| cursor.set_insert(Selection::caret(end, CursorAffinity::Forward)));
        harness.settle().unwrap();
        let caret = cursor_caret(&ed, end, false, CursorAffinity::Forward);
        let view = ed.viewport.get_untracked();
        assert!(
            view.x0 <= caret.x && caret.x + caret.width <= view.x1,
            "{} {view:?}",
            caret.x
        );
        assert_caret_in_view(&ed, "the wide line");
    }

    #[test]
    fn the_caret_at_the_end_of_the_widest_line_is_in_view() {
        let wide = "a wide line that is wider than the editor by far, some words more";
        for text in [wide.to_string(), format!("x\n{wide}"), format!("{wide}\nx")] {
            let root = TestRoot::new();
            let view = TextEditor::new(text.clone())
                .editor_style(|s| s.wrap_method(WrapMethod::None))
                .style(|s| s.size_full());
            let ed = view.editor().clone();
            let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
            harness.settle().unwrap();
            let end = text.find(wide).unwrap() + wide.len();
            let end = Selection::caret(end, CursorAffinity::Forward);
            ed.cursor.update(|cursor| cursor.set_insert(end));
            harness.settle().unwrap();
            let (offset, affinity) = ed.cursor.with_untracked(|c| (c.offset(), c.affinity()));
            let caret = cursor_caret(&ed, offset, false, affinity);
            let view = ed.viewport.get_untracked();
            let end = caret.x + caret.width;
            assert!(
                end <= view.x1 + 0.01,
                "{text:?}: the caret ends at {end}, {view:?}"
            );
        }
    }

    #[test]
    fn an_editor_that_is_taken_out_leaves_no_effect_behind() {
        let root = TestRoot::new();
        let shows = RwSignal::new(true);
        let view = Stack::new().children_from(
            move || shows.get(),
            |shows| {
                let editor = || TextEditor::new("some words\nand more");
                shows.then(editor).into_iter().collect::<Vec<_>>()
            },
        );
        let mut harness = HeadlessHarness::new_with_size(root, view, 300.0, 300.0);
        harness.settle().unwrap();
        for show in [false, true, false] {
            shows.set(show);
            harness.settle().unwrap();
        }
    }
}
