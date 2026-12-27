use std::{
    cell::RefCell,
    cmp::Ordering,
    collections::HashMap,
    hash::BuildHasher,
    num::NonZeroU8,
    ops::{Deref, DerefMut, Range},
    sync::{LazyLock, OnceLock},
};

use floem_renderer::Renderer as _;
use floem_renderer::text::{
    Attrs, AttrsList, DEFAULT_FAMILIES, FamilyOwned, GlyphRunProps, TextBrush,
    synthetic_bold_strength,
};
use floem_style::TextBoxEdge;
use parking_lot::{Mutex, MutexGuard};
use parley::{
    Affinity, Alignment, Cursor, FontContext, LayoutContext, Selection,
    layout::{AlignmentOptions, Cluster, Layout},
    style::{OverflowWrap, StyleProperty, TextWrapMode},
};
use peniko::{
    Color, Fill, FontData,
    kurbo::{Affine, Point, Size},
};
use swash::{FontRef, scale::ScaleContext, zeno};

use crate::paint::Renderer;

/// A visual line's vertical metrics, in layout coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct LineMetrics {
    /// The y of the line's baseline.
    pub baseline: f32,
    /// How far the line's content reaches above the baseline: the largest ascent of its fonts.
    pub ascent: f32,
    /// How far the line's content reaches below the baseline: the largest descent of its fonts.
    pub descent: f32,
    /// The top of the line box.
    pub top: f32,
    /// The bottom of the line box.
    pub bottom: f32,
}

/// The cap height and x-height of the root font of text styled by `defaults`: the first available
/// font for its families and attributes, as CSS's root inline box and parley's root span use.
/// Where the font's OS/2 table gives none, they are the tops of its `H` and `x` outlines; without
/// those glyphs, `ascent` (CSS Values 4, `cap`) and half the font size (`ex`).
fn root_cap_and_x_height(state: &mut FontState, defaults: &Attrs<'_>, ascent: f32) -> (f32, f32) {
    let size = defaults.font_size;
    let fallback = (ascent, size / 2.0);
    let families = defaults.get_family().unwrap_or(DEFAULT_FAMILIES);
    let attributes = parley::fontique::Attributes {
        width: defaults.get_stretch().unwrap_or_default(),
        style: defaults.get_font_style().unwrap_or_default(),
        weight: defaults.get_weight().unwrap_or_default(),
    };
    let query = RootFontQuery::new(attributes);
    let hash = rustc_hash::FxBuildHasher.hash_one((families, query));
    let found = state.root_fonts.get(&hash).and_then(|bucket| {
        bucket
            .iter()
            .find(|(owned, key, _)| *key == query && owned.as_slice() == families)
            .map(|(_, _, heights)| *heights)
    });
    let heights = found.unwrap_or_else(|| {
        let heights = root_font_heights_per_em(&mut state.cx, families, attributes);
        if state.root_fonts.len() >= ROOT_FONTS_LIMIT {
            state.root_fonts.clear();
        }
        state
            .root_fonts
            .entry(hash)
            .or_default()
            .push((families.to_vec(), query, heights));
        heights
    });
    let Some((cap, x)) = heights else {
        return fallback;
    };
    (
        cap.map_or(fallback.0, |cap| cap * size),
        x.map_or(fallback.1, |x| x * size),
    )
}

/// The cap height and x-height per em of the first available font for `families` and
/// `attributes`, or `None` where there is none.
fn root_font_heights_per_em(
    font_cx: &mut FontContext,
    families: &[FamilyOwned],
    attributes: parley::fontique::Attributes,
) -> Option<HeightsPerEm> {
    use parley::fontique::QueryFamily;
    use parley::style::{FontFamily, FontFamilyName};

    let families = FamilyOwned::to_font_family(families);
    let names: Vec<FontFamilyName<'_>> = match &families {
        FontFamily::Source(source) => FontFamilyName::parse_css_list(source)
            .filter_map(Result::ok)
            .collect(),
        FontFamily::Single(name) => vec![name.clone()],
        FontFamily::List(names) => names.to_vec(),
    };
    let FontContext {
        collection,
        source_cache,
        ..
    } = font_cx;
    let mut query = collection.query(source_cache);
    query.set_families(names.iter().map(|name| match name {
        FontFamilyName::Named(name) => QueryFamily::Named(name),
        FontFamilyName::Generic(generic) => QueryFamily::Generic(*generic),
    }));
    query.set_attributes(attributes);
    let font = query.first_available_font()?;
    let key = (font.blob.id(), font.index);
    let cached = ROOT_HEIGHTS_PER_EM.lock().get(&key).copied();
    Some(cached.unwrap_or_else(|| {
        let per_em = cap_and_x_height_per_em(&font.blob, font.index);
        ROOT_HEIGHTS_PER_EM.lock().insert(key, per_em);
        per_em
    }))
}

/// A root font query's attributes as bits: weight, width, and style (0 normal, 1 italic, 2
/// oblique with an angle's bits or 3 without one).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct RootFontQuery {
    weight: u32,
    width: u32,
    style: (u8, u32),
}

impl RootFontQuery {
    fn new(attributes: parley::fontique::Attributes) -> Self {
        use parley::fontique::FontStyle;
        Self {
            weight: attributes.weight.value().to_bits(),
            width: attributes.width.ratio().to_bits(),
            style: match attributes.style {
                FontStyle::Normal => (0, 0),
                FontStyle::Italic => (1, 0),
                FontStyle::Oblique(Some(angle)) => (2, angle.to_bits()),
                FontStyle::Oblique(None) => (3, 0),
            },
        }
    }
}

/// How many root font resolutions are kept before they are all dropped; an animated weight or
/// width resolves a new one each frame.
const ROOT_FONTS_LIMIT: usize = 64;

/// Root font resolutions since the font set last changed, by the hash of their families and
/// query: the families, the query, and the font's cap height and x-height per em.
type RootFonts =
    rustc_hash::FxHashMap<u64, Vec<(Vec<FamilyOwned>, RootFontQuery, Option<HeightsPerEm>)>>;

/// The cap height and x-height of each font already read, by its blob's id and its index in the
/// blob, as fractions of the em; `None` where the font gives neither a declared nor a measured
/// height.
static ROOT_HEIGHTS_PER_EM: LazyLock<Mutex<HashMap<(u64, u32), HeightsPerEm>>> =
    LazyLock::new(Default::default);

type HeightsPerEm = (Option<f32>, Option<f32>);

/// A font's cap height and x-height as fractions of its em: its OS/2 values, or the tops of its
/// `H` and `x` outlines.
fn cap_and_x_height_per_em(blob: &peniko::Blob<u8>, index: u32) -> HeightsPerEm {
    use read_fonts::TableProvider;

    let data = FontData::new(blob.clone(), index);
    let Ok(font) = read_fonts::FontRef::from_index(blob.data(), index) else {
        return (None, None);
    };
    let Ok(head) = font.head() else {
        return (None, None);
    };
    let units_per_em = f32::from(head.units_per_em());
    let os2 = font.os2().ok();
    let declared = |height: Option<i16>| {
        height
            .filter(|&height| height > 0)
            .map(|height| f32::from(height) / units_per_em)
    };
    // Measured at one unit per pixel, so the outline's whole-pixel bounds are whole units.
    let measured = |c: char| {
        let glyph = font.cmap().ok()?.map_codepoint(c)?.to_u32();
        let bounds = TextLayout::glyph_outline_bounds(
            &data,
            units_per_em,
            &[],
            false,
            None,
            u16::try_from(glyph).ok()?,
        )?;
        (bounds.max.y > 0.0).then_some(bounds.max.y / units_per_em)
    };
    (
        declared(os2.as_ref().and_then(|os2| os2.s_cap_height())).or_else(|| measured('H')),
        declared(os2.as_ref().and_then(|os2| os2.sx_height())).or_else(|| measured('x')),
    )
}

/// Shared Parley font context used by Floem text layout construction.
///
/// This is exposed so callers that need to register or inspect fonts can work
/// with the same font database used by [`TextLayout`].
///
/// An app that brings its own font registers it before it opens a window. Text with no font family
/// set is then in it too, if it is the `system-ui` font:
///
/// ```no_run
/// use floem::text::{FONT_CONTEXT, GenericFamily};
///
/// let font = std::fs::read("MyFont.ttf").unwrap();
/// let fonts = &mut FONT_CONTEXT.lock().collection;
/// let families = fonts.register_fonts(font.into(), None);
/// let families = families.into_iter().map(|(family, _)| family);
/// fonts.set_generic_families(GenericFamily::SystemUi, families);
/// ```
///
/// On the web no text shows without this, as a browser gives no access to the system's fonts.
///
/// The lock is not reentrant, and a [`TextLayout`] takes it the first time it needs its root
/// font's cap height or x-height (its size, drawing, hit testing and caret under a `Cap` or
/// `XHeight` text box edge, and its root height accessors). Reading a layout while holding the
/// guard can deadlock.
pub static FONT_CONTEXT: SharedFontContext = SharedFontContext {
    state: LazyLock::new(|| {
        Mutex::new(FontState {
            cx: FontContext::new(),
            root_fonts: RootFonts::default(),
        })
    }),
};

/// The type of [`FONT_CONTEXT`].
pub struct SharedFontContext {
    state: LazyLock<Mutex<FontState>>,
}

impl SharedFontContext {
    /// Locks the font context. Mutable access through the guard, such as registering fonts or
    /// setting generic families, makes later layouts resolve their root fonts again.
    pub fn lock(&self) -> FontContextGuard<'_> {
        FontContextGuard {
            state: self.state.lock(),
        }
    }

    /// Locks the font context for laying text out, which leaves the font set as it is.
    pub(crate) fn lock_for_layout(&self) -> MutexGuard<'_, FontState> {
        self.state.lock()
    }
}

/// The font context, locked by [`SharedFontContext::lock`].
pub struct FontContextGuard<'a> {
    state: MutexGuard<'a, FontState>,
}

impl Deref for FontContextGuard<'_> {
    type Target = FontContext;

    fn deref(&self) -> &FontContext {
        &self.state.cx
    }
}

impl DerefMut for FontContextGuard<'_> {
    fn deref_mut(&mut self) -> &mut FontContext {
        self.state.root_fonts.clear();
        &mut self.state.cx
    }
}

pub(crate) struct FontState {
    pub(crate) cx: FontContext,
    root_fonts: RootFonts,
}

thread_local! {
    static LAYOUT_CONTEXT: RefCell<LayoutContext<TextBrush>> =
        RefCell::new(LayoutContext::new());
    static OUTLINE_SCALE_CONTEXT: RefCell<ScaleContext> =
        RefCell::new(ScaleContext::new());
    static GLYPH_OUTLINE_BOUNDS_CACHE: RefCell<HashMap<GlyphOutlineBoundsKey, Option<zeno::Bounds>>> =
        RefCell::new(HashMap::new());
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct GlyphOutlineBoundsKey {
    font_blob_id: u64,
    font_index: u32,
    glyph_id: u16,
    font_size_bits: u32,
    normalized_coords: Vec<i16>,
    synthetic_bold: bool,
    skew_bits: u32,
}

/// A `TextLayout`-owned selection value.
///
/// This wraps Parley's selection type for APIs that depend on `TextLayout`'s
/// selection-geometry invariants and cache lifecycle.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct TextSelection {
    selection: Selection,
}

impl TextSelection {
    fn new(selection: Selection) -> Self {
        Self { selection }
    }
}

impl Deref for TextSelection {
    type Target = Selection;

    fn deref(&self) -> &Self::Target {
        &self.selection
    }
}

impl DerefMut for TextSelection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.selection
    }
}

#[derive(Clone, Debug)]
struct TabInfo {
    display_text: String,
    tabs: Vec<(usize, usize)>,
}

impl TabInfo {
    fn orig_to_display(&self, pos: usize) -> usize {
        let mut shift = 0usize;
        for &(tab_orig, tab_len) in &self.tabs {
            if tab_orig >= pos {
                break;
            }
            shift += tab_len - 1;
        }
        pos + shift
    }

    fn display_to_orig(&self, pos: usize) -> usize {
        let mut shift = 0usize;
        for &(tab_orig, tab_len) in &self.tabs {
            let tab_display = tab_orig + shift;
            if tab_display >= pos {
                break;
            }
            if pos < tab_display + tab_len {
                return tab_orig;
            }
            shift += tab_len - 1;
        }
        pos - shift
    }

    /// The spaces that a place in the shown text is between, for a tab.
    fn tab_around(&self, pos: usize) -> Option<Range<usize>> {
        let mut shift = 0;
        self.tabs
            .iter()
            .map(|&(tab_orig, tab_len)| {
                let start = tab_orig + shift;
                shift += tab_len - 1;
                start..start + tab_len
            })
            .take_while(|tab| tab.start < pos)
            .find(|tab| pos < tab.end)
    }
}

fn expand_tabs(text: &str, tab_width: usize) -> Option<TabInfo> {
    if !text.as_bytes().contains(&b'\t') {
        return None;
    }

    let mut display = String::with_capacity(text.len());
    let mut tabs = Vec::new();
    let mut col = 0usize;

    for (i, c) in text.char_indices() {
        if c == '\t' {
            let spaces = tab_width - (col % tab_width);
            tabs.push((i, spaces));
            display.extend(std::iter::repeat_n(' ', spaces));
            col += spaces;
        } else {
            display.push(c);
            col = if c == '\n' || c == '\r' { 0 } else { col + 1 };
        }
    }

    Some(TabInfo {
        display_text: display,
        tabs,
    })
}

#[derive(Clone)]
/// A Floem wrapper around a Parley text layout.
///
/// This type owns the source text, shaping result, wrapping configuration, and
/// the tab-expansion mapping Floem uses for editor-style tab handling.
///
/// Use this when you need:
/// - shaping and wrapping text for painting
/// - hit testing and cursor geometry
/// - visual-line text ranges and metrics
///
/// This is a higher-level Floem wrapper, not a direct re-export of Parley's
/// layout type.
pub struct TextLayout {
    layout: Layout<TextBrush>,
    text: String,
    alignment: Option<Alignment>,
    text_wrap_mode: TextWrapMode,
    overflow_wrap: OverflowWrap,
    width_opt: Option<f32>,
    height_opt: Option<f32>,
    tab_width: Option<NonZeroU8>,
    tab_info: Option<TabInfo>,
    text_box_edge: TextBoxEdge,
    text_center_edge: TextBoxEdge,
    /// The styles of the last `set_text`, and its root span's ascent.
    attrs_list: Option<AttrsList>,
    root_ascent: f32,
    /// The root font's cap height and x-height, with CSS's fallbacks, found on first use.
    root_heights: OnceLock<(f32, f32)>,
}

impl std::fmt::Debug for TextLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextLayout")
            .field("text", &self.text)
            .field("width_opt", &self.width_opt)
            .field("height_opt", &self.height_opt)
            .finish()
    }
}

impl Default for TextLayout {
    fn default() -> Self {
        Self::new()
    }
}

impl TextLayout {
    /// Creates a selection without clearing the cached selection outline
    /// bounds.
    ///
    /// Use this when updating an existing selection rather than beginning a
    /// new one.
    pub fn selection(&self, anchor: Cursor, focus: Cursor) -> TextSelection {
        TextSelection::new(Selection::new(anchor, focus))
    }

    /// Clears the cached glyph outline bounds used for selection geometry.
    ///
    /// Floem uses this cache to avoid repeatedly scaling glyph outlines when
    /// selection rectangles need ink-tight horizontal bounds. Callers that
    /// treat selection as a short-lived interaction can clear it when starting
    /// a new selection to keep the cache from growing across unrelated
    /// gestures.
    pub fn clear_selection_geometry_cache() {
        GLYPH_OUTLINE_BOUNDS_CACHE.with_borrow_mut(|cache| cache.clear());
    }

    /// Creates a new selection and clears the cached selection outline bounds.
    ///
    /// This is the preferred entry point when beginning a new user selection.
    /// It makes the outline-bounds cache invalidation explicit and local to the
    /// selection-construction API instead of requiring callers to remember a
    /// separate cache-management step.
    pub fn begin_selection(&self, anchor: Cursor, focus: Cursor) -> TextSelection {
        Self::clear_selection_geometry_cache();
        TextSelection::new(Selection::new(anchor, focus))
    }

    /// Creates a new selection from a source-text byte range and clears the
    /// cached selection outline bounds.
    ///
    /// Use this when a new selection starts from byte offsets rather than from
    /// existing Parley cursors.
    pub fn begin_selection_from_byte_range(
        &self,
        start_byte: usize,
        end_byte: usize,
    ) -> TextSelection {
        Self::clear_selection_geometry_cache();
        self.selection_from_byte_range(start_byte, end_byte)
    }

    /// Creates a new collapsed selection at the given cursor.
    pub fn collapsed_selection(&self, cursor: Cursor) -> TextSelection {
        self.selection(cursor, cursor)
    }

    fn glyph_outline_bounds(
        font: &FontData,
        font_size: f32,
        normalized_coords: &[i16],
        synthetic_bold: bool,
        skew: Option<f32>,
        glyph_id: u16,
    ) -> Option<zeno::Bounds> {
        let key = GlyphOutlineBoundsKey {
            font_blob_id: font.data.id(),
            font_index: font.index,
            glyph_id,
            font_size_bits: font_size.to_bits(),
            normalized_coords: normalized_coords.to_vec(),
            synthetic_bold,
            skew_bits: skew.unwrap_or(0.0).to_bits(),
        };

        if let Some(bounds) =
            GLYPH_OUTLINE_BOUNDS_CACHE.with_borrow(|cache| cache.get(&key).cloned())
        {
            return bounds;
        }

        let font_ref = FontRef::from_index(font.data.data(), font.index as usize)?;
        let bounds = OUTLINE_SCALE_CONTEXT.with_borrow_mut(|context| {
            let mut scaler = context
                .builder(font_ref)
                .size(font_size)
                .hint(true)
                .normalized_coords(normalized_coords)
                .build();
            let mut outline = scaler.scale_outline(glyph_id)?;
            if synthetic_bold {
                let strength = synthetic_bold_strength(font_size);
                outline.embolden(strength, strength);
                // swash leaves the left and lower edges where they are.
                outline.transform(&zeno::Transform::translation(-strength, -strength));
            }
            if let Some(angle) = skew {
                outline.transform(&zeno::Transform::skew(
                    zeno::Angle::from_degrees(angle),
                    zeno::Angle::ZERO,
                ));
            }
            let bounds = outline.bounds();
            (!bounds.is_empty()).then_some(bounds)
        });

        GLYPH_OUTLINE_BOUNDS_CACHE.with_borrow_mut(|cache| {
            cache.insert(key, bounds);
        });
        bounds
    }

    #[inline]
    fn display_byte_index(&self, idx: usize) -> usize {
        if let Some(tab_info) = self.tab_info.as_ref() {
            tab_info.orig_to_display(idx)
        } else {
            idx
        }
    }

    /// Creates a Parley selection from a source-text byte range.
    pub fn selection_from_byte_range(&self, start_byte: usize, end_byte: usize) -> TextSelection {
        let anchor = Cursor::from_byte_index(
            &self.layout,
            self.display_byte_index(start_byte),
            Affinity::Downstream,
        );
        let focus = Cursor::from_byte_index(
            &self.layout,
            self.display_byte_index(end_byte),
            Affinity::Upstream,
        );
        TextSelection::new(Selection::new(anchor, focus))
    }

    /// Creates a selection from source-text byte positions while preserving
    /// anchor/focus direction.
    pub fn selection_from_byte_positions(
        &self,
        anchor_byte: usize,
        focus_byte: usize,
    ) -> Option<TextSelection> {
        if anchor_byte == focus_byte {
            return None;
        }
        let start = anchor_byte.min(focus_byte);
        let end = anchor_byte.max(focus_byte);
        let selection = self.selection_from_byte_range(start, end);
        Some(if anchor_byte <= focus_byte {
            selection
        } else {
            TextSelection::new(Selection::new(selection.focus(), selection.anchor()))
        })
    }

    /// Creates a new selection from source-text byte positions while
    /// preserving anchor/focus direction and clearing the cached selection
    /// outline bounds.
    pub fn begin_selection_from_byte_positions(
        &self,
        anchor_byte: usize,
        focus_byte: usize,
    ) -> Option<TextSelection> {
        if anchor_byte == focus_byte {
            return None;
        }
        Self::clear_selection_geometry_cache();
        self.selection_from_byte_positions(anchor_byte, focus_byte)
    }

    /// Converts a Parley selection into a byte range in the original source text.
    pub fn selection_text_range(&self, selection: &TextSelection) -> Range<usize> {
        let range = selection.selection.text_range();
        match self.tab_info {
            Some(ref ti) => ti.display_to_orig(range.start)..ti.display_to_orig(range.end),
            None => range,
        }
    }

    fn reflow(&mut self, width: Option<f32>) {
        // Parley aligns against the width given to the line breaker, so a layout with no width
        // keeps its lines at the start, as floem places them.
        let alignment = match width {
            Some(_) => self.alignment.unwrap_or_default(),
            None => Alignment::Start,
        };
        self.layout
            .set_alignment(alignment, AlignmentOptions::default());
        self.layout.break_all_lines(width);
    }

    /// Creates an empty text layout with Floem's default wrapping settings.
    pub fn new() -> Self {
        Self {
            layout: Layout::new(),
            text: String::new(),
            alignment: None,
            text_wrap_mode: TextWrapMode::Wrap,
            overflow_wrap: OverflowWrap::Normal,
            width_opt: None,
            height_opt: None,
            tab_width: None,
            tab_info: None,
            text_box_edge: TextBoxEdge::LineBox,
            text_center_edge: TextBoxEdge::LineBox,
            attrs_list: None,
            root_ascent: 0.0,
            root_heights: OnceLock::new(),
        }
    }

    /// Creates a new layout and immediately sets its text and attributes.
    pub fn new_with_text(text: &str, attrs_list: AttrsList, align: Option<Alignment>) -> Self {
        let mut layout = Self::new();
        layout.set_text(text, attrs_list, align);
        layout
    }

    /// Replaces the text content and style spans for this layout.
    ///
    /// This rebuilds the underlying Parley layout and reapplies the current
    /// wrapping configuration.
    pub fn set_text(&mut self, text: &str, attrs_list: AttrsList, align: Option<Alignment>) {
        self.text = text.to_string();
        self.alignment = align;
        self.attrs_list = Some(attrs_list);
        self.shape();
    }

    /// Shapes the text that is set and breaks it into lines, with the settings as they are.
    fn shape(&mut self) {
        let Some(attrs_list) = &self.attrs_list else {
            return;
        };
        let text = self.text.as_str();
        self.tab_info = self
            .tab_width
            .and_then(|w| expand_tabs(text, w.get() as usize));

        let layout_text = self
            .tab_info
            .as_ref()
            .map_or(text, |ti| ti.display_text.as_str());

        {
            let mut font_state = FONT_CONTEXT.lock_for_layout();
            LAYOUT_CONTEXT.with(|lc| {
                let mut layout_cx = lc.borrow_mut();
                let mut builder =
                    layout_cx.ranged_builder(&mut font_state.cx, layout_text, 1.0, true);

                if let Some(ref ti) = self.tab_info {
                    let defaults = attrs_list.defaults();
                    defaults.apply_defaults(&mut builder);
                    for (range, attrs_owned) in attrs_list.spans() {
                        let display_range =
                            ti.orig_to_display(range.start)..ti.orig_to_display(range.end);
                        attrs_owned
                            .as_attrs()
                            .apply_range(&mut builder, display_range, &defaults);
                    }
                } else {
                    attrs_list.apply_to_builder(&mut builder);
                }

                builder.push_default(StyleProperty::TextWrapMode(self.text_wrap_mode));
                builder.push_default(StyleProperty::OverflowWrap(self.overflow_wrap));
                builder.build_into(&mut self.layout, layout_text);
            });
            self.root_ascent = self
                .layout
                .root_span_metrics()
                .map_or(0.0, |metrics| metrics.ascent);
        }
        self.root_heights = OnceLock::new();

        self.reflow(self.width_opt);
    }

    /// Sets the primary wrap mode.
    ///
    /// Text that is set already is shaped again, so set it before the text where you can.
    pub fn set_text_wrap_mode(&mut self, text_wrap_mode: TextWrapMode) {
        if self.text_wrap_mode != text_wrap_mode {
            self.text_wrap_mode = text_wrap_mode;
            self.shape();
        }
    }

    /// Sets the emergency wrap behavior used when wrapping is enabled.
    ///
    /// Text that is set already is shaped again, so set it before the text where you can.
    pub fn set_overflow_wrap(&mut self, overflow_wrap: OverflowWrap) {
        if self.overflow_wrap != overflow_wrap {
            self.overflow_wrap = overflow_wrap;
            self.shape();
        }
    }

    /// Sets the visual width of tab characters in spaces.
    ///
    /// When set, Floem expands tabs before shaping and keeps a mapping between
    /// original and display byte indices so hit-testing still refers back to
    /// the source text.
    ///
    /// Text that is set already is shaped again, so set it before the text where you can.
    pub fn set_tab_width(&mut self, tab_width: usize) {
        let tab_width = NonZeroU8::new(tab_width as u8);
        if self.tab_width != tab_width {
            self.tab_width = tab_width;
            self.shape();
        }
    }

    /// Sets the layout bounds used for reflow.
    ///
    /// Width changes trigger line breaking and optional alignment.
    pub fn set_size(&mut self, width: f32, height: f32) {
        let old_width = self.width_opt;
        self.width_opt = Some(width);
        self.height_opt = Some(height);
        if old_width != Some(width) {
            self.reflow(Some(width));
        }
    }

    /// Removes any explicit layout size and reflows without a width constraint.
    pub fn clear_size(&mut self) {
        self.width_opt = None;
        self.height_opt = None;
        self.reflow(None);
    }

    /// Sets horizontal alignment for wrapped text.
    pub fn set_align(&mut self, align: Option<Alignment>) {
        if self.alignment != align {
            self.alignment = align;
            self.reflow(self.width_opt);
        }
    }

    /// Returns the original source text for this layout.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns the underlying Parley layout.
    ///
    /// This is an escape hatch for code that genuinely needs direct Parley
    /// access and should be used sparingly.
    pub fn parley_layout(&self) -> &Layout<TextBrush> {
        &self.layout
    }

    /// Returns the number of visual lines currently in the layout.
    pub fn visual_line_count(&self) -> usize {
        self.layout.len()
    }

    /// Sets where the layout's box starts above its first line and ends below its last.
    ///
    /// Every geometry the layout reports, and where it draws, is relative to that box's top.
    pub fn set_text_box_edge(&mut self, edge: TextBoxEdge) {
        self.text_box_edge = edge;
    }

    /// Where the layout's box starts above its first line and ends below its last.
    pub fn text_box_edge(&self) -> TextBoxEdge {
        self.text_box_edge
    }

    /// Sets the band of each line whose centre the line's glyphs move onto its line box's
    /// centre. The line boxes, and so the layout's size, stay as they are.
    pub fn set_text_center_edge(&mut self, edge: TextBoxEdge) {
        self.text_center_edge = edge;
    }

    /// The band of each line centred in its line box.
    pub fn text_center_edge(&self) -> TextBoxEdge {
        self.text_center_edge
    }

    /// The box's top in Parley's layout coordinates, and its height, both whole units.
    fn text_box(&self) -> (f32, f32) {
        self.text_box_at(self.text_box_edge)
    }

    /// The top and height, both whole units, of the box `edge` gives in the line box's
    /// coordinates, whatever edge the layout is set to.
    pub(crate) fn text_box_at(&self, edge: TextBoxEdge) -> (f32, f32) {
        let height = self.layout.height();
        let (Some(first), Some(last)) = (
            self.layout.get(0),
            self.layout.get(self.layout.len().saturating_sub(1)),
        ) else {
            return (0.0, height);
        };
        let (first, last) = (first.metrics(), last.metrics());
        let (first_shift, last_shift) = (self.line_shift(first), self.line_shift(last));
        let (top, bottom) = match edge {
            TextBoxEdge::Text => (
                first.content_block_min_coord + first_shift,
                last.content_block_max_coord + last_shift,
            ),
            TextBoxEdge::Cap => (
                first.baseline + first_shift - self.root_cap_and_x_height().0,
                last.baseline + last_shift,
            ),
            TextBoxEdge::XHeight => (
                first.baseline + first_shift - self.root_cap_and_x_height().1,
                last.baseline + last_shift,
            ),
            _ => return (0.0, height),
        };
        let top = top.round();
        (top, bottom.round() - top)
    }

    /// How far a line's glyphs move down, in whole units, to centre the centre edge's band in
    /// the line box `m` describes.
    fn line_shift(&self, m: &parley::layout::LineMetrics) -> f32 {
        let band = match self.text_center_edge {
            TextBoxEdge::Text => (m.content_block_min_coord + m.content_block_max_coord) / 2.0,
            TextBoxEdge::Cap => m.baseline - self.root_cap_height() / 2.0,
            TextBoxEdge::XHeight => m.baseline - self.root_x_height() / 2.0,
            _ => return 0.0,
        };
        ((m.block_min_coord + m.block_max_coord) / 2.0 - band).round()
    }

    /// Where a line's glyphs sit: its baseline, moved by its centre edge.
    fn placed_baseline(&self, m: &parley::layout::LineMetrics) -> f32 {
        m.baseline + self.line_shift(m)
    }

    /// The cap height of the layout's root font: the font its default family, weight, style
    /// and width resolve to. Where its OS/2 table gives none, the top of its `H`, and where it
    /// has no `H` either, its ascent. Found on the first call after the text is set.
    pub fn root_cap_height(&self) -> f32 {
        self.root_cap_and_x_height().0
    }

    /// The x-height of the layout's root font, found as [`Self::root_cap_height`] is: where its
    /// OS/2 table gives none, the top of its `x`, and where it has no `x` either, half the font
    /// size.
    pub fn root_x_height(&self) -> f32 {
        self.root_cap_and_x_height().1
    }

    /// The root font's cap height and x-height.
    fn root_cap_and_x_height(&self) -> (f32, f32) {
        *self.root_heights.get_or_init(|| match &self.attrs_list {
            Some(attrs) => root_cap_and_x_height(
                &mut FONT_CONTEXT.lock_for_layout(),
                &attrs.defaults(),
                self.root_ascent,
            ),
            None => (0.0, 0.0),
        })
    }

    /// How far the box's top sits below the first line box's top.
    fn box_top(&self) -> f64 {
        self.text_box().0 as f64
    }

    /// Returns the overall layout size in layout coordinates.
    pub fn size(&self) -> Size {
        Size::new(self.layout.full_width() as f64, self.text_box().1 as f64)
    }

    /// Performs hit testing and returns the nearest Parley cursor.
    ///
    /// The returned cursor remains in display/layout coordinates. Use
    /// [`cursor_to_byte_index`](Self::cursor_to_byte_index) when you need a byte
    /// index in the original source text.
    pub fn hit_test(&self, point: Point) -> Option<Cursor> {
        if self.text.is_empty() {
            return Some(Cursor::from_byte_index(
                &self.layout,
                0,
                Affinity::default(),
            ));
        }
        let cursor = Cursor::from_point(
            &self.layout,
            point.x as f32,
            (point.y + self.box_top()) as f32,
        );
        let tab = (self.tab_info.as_ref()).and_then(|tabs| tabs.tab_around(cursor.index()));
        Some(match tab {
            // As with any letter, the nearer side of it. A place that is as far from both was hit
            // from the space before it or behind it.
            Some(tab) => {
                let (before, behind) = (cursor.index() - tab.start, tab.end - cursor.index());
                let is_behind = match before.cmp(&behind) {
                    Ordering::Less => false,
                    Ordering::Equal => cursor.affinity() == Affinity::Downstream,
                    Ordering::Greater => true,
                };
                if is_behind {
                    Cursor::from_byte_index(&self.layout, tab.end, Affinity::Upstream)
                } else {
                    Cursor::from_byte_index(&self.layout, tab.start, Affinity::Downstream)
                }
            }
            None => cursor,
        })
    }

    /// The source-text byte index of the letter at `point`, or of the nearest in that line.
    pub(crate) fn letter_at(&self, point: Point) -> Option<usize> {
        let (x, y) = (point.x as f32, (point.y + self.box_top()) as f32);
        let (letter, _) = Cluster::from_point(&self.layout, x, y)?;
        let start = letter.text_range().start;
        let tabs = self.tab_info.as_ref();
        Some(tabs.map_or(start, |tabs| tabs.display_to_orig(start)))
    }

    /// The visual line the caret at a source-text byte index is in, and its x.
    pub(crate) fn caret(&self, idx: usize, affinity: Affinity) -> (usize, f64) {
        let idx = self.display_byte_index(idx);
        let after = Cluster::from_byte_index(&self.layout, idx);
        // Inside of a letter is its start.
        let idx = after.as_ref().map_or(idx, |after| after.text_range().start);
        let before = idx
            .checked_sub(1)
            .and_then(|before| Cluster::from_byte_index(&self.layout, before))
            .filter(|before| !before.is_hard_line_break());
        let (before, after) = (before.map(|c| (c, true)), after.map(|c| (c, false)));
        let letter = match affinity {
            Affinity::Upstream => before.or(after),
            Affinity::Downstream => after.or(before),
        };
        match letter {
            Some((letter, behind)) => {
                let left = letter.visual_offset().unwrap_or_default();
                let right = left + letter.advance();
                let x = if behind != letter.is_rtl() {
                    right
                } else {
                    left
                };
                (letter.path().line_index(), x.into())
            }
            None => {
                let last = self.layout.len().saturating_sub(1);
                let x = self.layout.get(last).map_or(0.0, |l| l.metrics().offset);
                (last, x.into())
            }
        }
    }

    /// Returns the cursor's visual point for a source-text byte index.
    ///
    /// The resulting point is in layout coordinates, with `x` at the cursor
    /// position and `y` at the line baseline.
    pub fn cursor_point(&self, idx: usize, affinity: Affinity) -> Point {
        if self.text.is_empty() || self.layout.is_empty() {
            return Point::ZERO;
        }

        let (visual_line, x) = self.caret(idx, affinity);
        let baseline = self
            .layout
            .get(visual_line)
            .map(|line| self.placed_baseline(line.metrics()) as f64)
            .unwrap_or(0.0);
        Point::new(x, baseline - self.box_top())
    }

    /// Returns the visual line metrics for the line containing the given byte index.
    pub fn line_metrics_at(&self, idx: usize, affinity: Affinity) -> Option<LineMetrics> {
        if self.text.is_empty() || self.layout.is_empty() {
            return None;
        }

        self.visual_line_metrics(self.caret(idx, affinity).0)
    }

    /// The metrics of the `nth` visual line, or `None` past the last line.
    pub fn visual_line_metrics(&self, nth: usize) -> Option<LineMetrics> {
        let line = self.layout.get(nth)?;
        let m = line.metrics();
        let top = self.text_box().0;
        Some(LineMetrics {
            baseline: self.placed_baseline(m) - top,
            ascent: m.baseline - m.content_block_min_coord,
            descent: m.content_block_max_coord - m.baseline,
            top: m.block_min_coord - top,
            bottom: m.block_max_coord - top,
        })
    }

    /// Converts a Parley cursor back into a byte index in the original source text.
    ///
    /// This reverses Floem's internal tab-expansion mapping when tab handling is
    /// enabled.
    pub fn cursor_to_byte_index(&self, cursor: &Cursor) -> usize {
        let idx = cursor.index();
        if let Some(tab_info) = self.tab_info.as_ref() {
            tab_info.display_to_orig(idx)
        } else {
            idx
        }
    }

    /// Iterates selection rectangles for a Parley selection using raw cursor geometry.
    pub fn selection_geometry_with(
        &self,
        selection: &TextSelection,
        mut f: impl FnMut(f64, f64, f64, f64),
    ) {
        let top = self.box_top();
        selection.selection.geometry_with(&self.layout, |bbox, _| {
            f(bbox.x0, bbox.y0 - top, bbox.x1, bbox.y1 - top);
        });
    }

    /// Iterates selection rectangles for a Parley selection using full visual-line metrics.
    ///
    /// This is the geometry helper to use for painted selection backgrounds.
    ///
    /// Compared with [`selection_geometry_with`](Self::selection_geometry_with), this method:
    /// - expands each rectangle vertically to the containing line's full `min_coord..max_coord`
    /// - expands horizontal bounds to the actual glyph outline bounds of the selected text
    ///
    /// The vertical expansion is important for consistent full-line selection backgrounds.
    /// The horizontal expansion is important because cursor/advance-based selection geometry
    /// is not always wide enough to cover italic or otherwise overhanging glyph outlines.
    ///
    /// The x extents are computed by:
    /// - starting from Parley's selection geometry for the selected line fragment
    /// - scanning the selected glyphs on that line
    /// - unioning in cached Swash outline bounds for those glyphs
    ///
    /// Complexity:
    /// - baseline Parley selection coverage is proportional to the number of selected line fragments
    /// - the additional Floem work here is proportional to the number of selected runs/clusters/glyphs
    ///   on the affected lines
    /// - outline extraction itself is cached by font blob, font index, glyph id, size,
    ///   normalized coords, synthetic bold and skew, so repeated paints normally pay lookup cost rather than
    ///   outline-scaling cost
    ///
    /// In practice, this is more expensive than raw cursor-box geometry but is only intended for
    /// selection painting, where correct ink coverage matters more than the absolute minimum amount
    /// of work.
    pub fn selection_geometry_with_line_metrics(
        &self,
        selection: &TextSelection,
        mut f: impl FnMut(f64, f64, f64, f64),
    ) {
        let selection_range = selection.selection.text_range();
        let top = self.box_top();
        selection
            .selection
            .geometry_with(&self.layout, |bbox, line_idx| {
                if let Some(line) = self.layout.get(line_idx) {
                    let m = line.metrics();
                    let mut min_x = bbox.x0;
                    let mut max_x = bbox.x1;

                    // Parley's selection geometry is based on cursor/advance coverage, which can be
                    // narrower than the actual ink for italic or otherwise overhanging outlines.
                    // We union in cached outline bounds for the selected glyphs on this line so the
                    // painted selection fully covers the rendered text.
                    let mut run_offset = m.offset as f64;
                    for run in line.runs() {
                        let run_range = run.text_range();
                        if run_range.end <= selection_range.start
                            || run_range.start >= selection_range.end
                        {
                            run_offset += run.advance() as f64;
                            continue;
                        }

                        let mut cluster_offset = run_offset;
                        for cluster in run.visual_clusters() {
                            let cluster_range = cluster.text_range();
                            let cluster_advance = cluster.advance() as f64;
                            // In text of two directions a row has a box for each stretch of
                            // selected letters.
                            let middle = cluster_offset + cluster_advance / 2.0;
                            if cluster_range.end > selection_range.start
                                && cluster_range.start < selection_range.end
                                && (bbox.x0..=bbox.x1).contains(&middle)
                            {
                                for glyph in cluster.glyphs() {
                                    if let Some(bounds) = Self::glyph_outline_bounds(
                                        run.font(),
                                        run.font_size(),
                                        bytemuck::cast_slice(run.normalized_coords()),
                                        run.synthesis().embolden(),
                                        run.synthesis().skew(),
                                        glyph.id as u16,
                                    ) {
                                        min_x = min_x.min(
                                            cluster_offset + glyph.x as f64 + bounds.min.x as f64,
                                        );
                                        max_x = max_x.max(
                                            cluster_offset + glyph.x as f64 + bounds.max.x as f64,
                                        );
                                    }
                                }
                            }
                            cluster_offset += cluster_advance;
                        }

                        run_offset += run.advance() as f64;
                    }

                    f(
                        min_x,
                        m.block_min_coord as f64 - top,
                        max_x,
                        m.block_max_coord as f64 - top,
                    );
                } else {
                    f(bbox.x0, bbox.y0 - top, bbox.x1, bbox.y1 - top);
                }
            });
    }

    /// Returns the baseline y coordinate for the `nth` visual line.
    pub fn visual_line_y(&self, nth: usize) -> Option<f32> {
        let top = self.text_box().0;
        self.layout
            .get(nth)
            .map(|l| self.placed_baseline(l.metrics()) - top)
    }

    /// Returns the source-text byte range covered by the `nth` visual line.
    pub fn visual_line_text_range(&self, nth: usize) -> Option<Range<usize>> {
        self.layout.get(nth).map(|l| {
            let r = l.text_range();
            match self.tab_info {
                Some(ref ti) => ti.display_to_orig(r.start)..ti.display_to_orig(r.end),
                None => r,
            }
        })
    }

    /// Returns the top and bottom extents of the visual line boxes.
    pub fn visual_bounds_y(&self) -> Option<(f32, f32)> {
        if self.layout.is_empty() {
            return None;
        }

        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for i in 0..self.layout.len() {
            if let Some(line) = self.layout.get(i) {
                let m = line.metrics();
                min_y = min_y.min(m.block_min_coord);
                max_y = max_y.max(m.block_max_coord);
            }
        }

        let top = self.text_box().0;
        (min_y.is_finite() && max_y.is_finite()).then_some((min_y - top, max_y - top))
    }

    /// Draws the layout at `origin` into the [`PaintCx`](crate::paint::PaintCx) a view's
    /// [`paint`](crate::View::paint) is given.
    pub fn draw(&self, renderer: &mut Renderer, origin: impl Into<Point>) {
        self.draw_in_color(renderer, origin, None);
    }

    /// Draws the layout, all of it in `color` if there is one.
    pub(crate) fn draw_in_color(
        &self,
        renderer: &mut Renderer,
        origin: impl Into<Point>,
        color: Option<Color>,
    ) {
        let origin = origin.into() - peniko::kurbo::Vec2::new(0.0, self.box_top());
        for line in self.layout.lines() {
            let origin =
                origin + peniko::kurbo::Vec2::new(0.0, self.line_shift(line.metrics()).into());
            for item in line.items() {
                let parley::layout::PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                    continue;
                };

                let run = glyph_run.run();
                let synthesis = run.synthesis();
                let glyph_transform = synthesis
                    .skew()
                    .map(|angle| Affine::skew((angle as f64).to_radians().tan(), 0.0));

                let props = GlyphRunProps::new(run.font())
                    .font_size(run.font_size())
                    .hint(false)
                    .normalized_coords(bytemuck::cast_slice(run.normalized_coords()))
                    .style(Fill::NonZero)
                    .brush(color.unwrap_or(glyph_run.style().brush.0))
                    .glyph_transform(glyph_transform)
                    .synthetic_bold(synthesis.embolden());

                renderer.draw_glyphs(origin, &props, glyph_run.positioned_glyphs());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Once;

    use floem_renderer::Renderer as _;
    use floem_renderer::text::{Attrs, AttrsList, FamilyOwned, LineHeightValue};
    use parley::{Affinity, Cursor, TextWrapMode};
    use peniko::kurbo::{Point, Size};

    use super::{FONT_CONTEXT, TextBrush, TextLayout};
    use crate::paint::{PaintEntry, PaintRecord, Renderer};
    use crate::text::TextBoxEdge;

    // Fira Sans Medium, 1000 units per em: ascent 935, descent 265, cap height 691, x-height
    // 529. At 16 px with a 20 px line: baselines 15 below each line's top, ascent 15 and
    // descent 4 rounded, cap height 11.056 and x-height 8.464.
    const FIRA_SANS: &[u8] = include_bytes!("../../examples/webgpu/fonts/FiraSans-Medium.ttf");
    // DejaVu Serif's OS/2 table is version 1: no cap height or x-height.
    const DEJAVU_SERIF: &[u8] = include_bytes!("../../examples/webgpu/fonts/DejaVuSerif.ttf");
    const V1_FAMILY: &str = "Fira Sans OS2 v1";

    const NO_H_OR_X_FAMILY: &str = "Fira Sans OS2 v1 without H or x";

    const LOW_CAP_FAMILY: &str = "Fira Sans cap height 300";

    const ZERO_CAP_FAMILY: &str = "Fira Sans cap height 0";

    /// The offset of `font`'s table record for `tag`.
    fn table_record(font: &[u8], tag: &[u8; 4]) -> usize {
        let tables = u16::from_be_bytes([font[4], font[5]]) as usize;
        (0..tables)
            .map(|i| 12 + 16 * i)
            .find(|&record| &font[record..record + 4] == tag)
            .unwrap_or_else(|| panic!("a {tag:?} table"))
    }

    /// Fira Sans with its OS/2 table cut back to version 1, so it has no cap or x height.
    fn fira_os2_v1() -> Vec<u8> {
        let mut font = FIRA_SANS.to_vec();
        let record = table_record(&font, b"OS/2");
        let os2 = u32::from_be_bytes(font[record + 8..record + 12].try_into().unwrap()) as usize;
        font[os2..os2 + 2].copy_from_slice(&1u16.to_be_bytes());
        font
    }

    /// [`fira_os2_v1`] with the `H` and `x` glyphs' outlines emptied: it has no `H` or `x` to
    /// measure, and the text it shapes keeps its metrics.
    fn fira_os2_v1_without_h_or_x() -> Vec<u8> {
        use read_fonts::TableProvider;
        let mut font = fira_os2_v1();
        let glyphs = {
            let cmap = read_fonts::FontRef::new(&font).unwrap().cmap().unwrap();
            ['H', 'x'].map(|c| cmap.map_codepoint(c).expect("a glyph").to_u32() as usize)
        };
        let record = table_record(&font, b"loca");
        let loca = u32::from_be_bytes(font[record + 8..record + 12].try_into().unwrap()) as usize;
        // Fira's loca has long offsets: glyph g spans offsets g and g + 1.
        for glyph in glyphs {
            let (at, next) = (loca + 4 * glyph, loca + 4 * (glyph + 1));
            let end: [u8; 4] = font[next..next + 4].try_into().unwrap();
            font[at..at + 4].copy_from_slice(&end);
        }
        font
    }

    /// Fira Sans whose OS/2 table declares a cap height of `units`. With 300, at 16 px the band
    /// from 4.8 above the baseline down to it centres 12.6 below a line's top: 2.6 below the
    /// centre of a 20 px line box, and of a 32 px one.
    fn fira_with_cap_height(units: i16) -> Vec<u8> {
        let mut font = FIRA_SANS.to_vec();
        let record = table_record(&font, b"OS/2");
        let os2 = u32::from_be_bytes(font[record + 8..record + 12].try_into().unwrap()) as usize;
        font[os2 + 88..os2 + 90].copy_from_slice(&units.to_be_bytes());
        font
    }

    fn register_fonts() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let mut font_cx = FONT_CONTEXT.lock();
            font_cx
                .collection
                .register_fonts(FIRA_SANS.to_vec().into(), None);
            font_cx
                .collection
                .register_fonts(DEJAVU_SERIF.to_vec().into(), None);
            for (font, family) in [
                (fira_os2_v1(), V1_FAMILY),
                (fira_os2_v1_without_h_or_x(), NO_H_OR_X_FAMILY),
                (fira_with_cap_height(300), LOW_CAP_FAMILY),
                (fira_with_cap_height(0), ZERO_CAP_FAMILY),
            ] {
                font_cx.collection.register_fonts(
                    font.into(),
                    Some(parley::fontique::FontInfoOverride {
                        family_name: Some(family),
                        ..Default::default()
                    }),
                );
            }
        });
    }

    const TEXT: &str = "one two three four five six";

    fn families(name: &str) -> [FamilyOwned; 1] {
        [FamilyOwned::Name(name.to_string())]
    }

    /// `text` in `family` at `size` on a `line` px line, wrapped at `width` (none: one line),
    /// with `edge` set before or after the text, or not at all.
    fn layout_in(
        family: &str,
        size: f32,
        line: f32,
        text: &str,
        width: Option<f32>,
        edge: Option<(TextBoxEdge, bool)>,
    ) -> TextLayout {
        register_fonts();
        let families = families(family);
        let attrs = Attrs::new()
            .family(&families)
            .font_size(size)
            .line_height(LineHeightValue::Pt(line));
        let mut layout = TextLayout::new();
        layout.set_text_wrap_mode(TextWrapMode::Wrap);
        if let Some((edge, true)) = edge {
            layout.set_text_box_edge(edge);
        }
        layout.set_text(text, AttrsList::new(attrs), None);
        if let Some((edge, false)) = edge {
            layout.set_text_box_edge(edge);
        }
        if let Some(width) = width {
            layout.set_size(width, f32::MAX);
        }
        layout
    }

    fn fira(lines: usize, edge: Option<TextBoxEdge>) -> TextLayout {
        let (text, width) = if lines == 1 {
            ("one two", None)
        } else {
            (TEXT, Some(90.0))
        };
        let layout = layout_in(
            "Fira Sans",
            16.0,
            20.0,
            text,
            width,
            edge.map(|e| (e, true)),
        );
        assert_eq!(layout.visual_line_count(), lines, "{edge:?}: line count");
        layout
    }

    /// Each drawn line's baseline y when `layout` draws at `origin`.
    fn drawn_baselines(layout: &TextLayout, origin: Point) -> Vec<f64> {
        let mut renderer = Renderer::Recording(PaintRecord::new(Size::new(400.0, 400.0), 1.0));
        layout.draw(&mut renderer, origin);
        let Renderer::Recording(record) = renderer else {
            unreachable!()
        };
        let mut ys: Vec<f64> = Vec::new();
        for entry in record.entries() {
            if let PaintEntry::Glyphs { glyphs, .. } = entry {
                for glyph in glyphs {
                    if ys.last() != Some(&glyph.baseline.y) {
                        ys.push(glyph.baseline.y);
                    }
                }
            }
        }
        ys
    }

    /// The trim each edge cuts above the first line, and the metric the first baseline sits
    /// below the box top, for Fira Sans at 16 px on a 20 px line.
    fn trim(edge: TextBoxEdge) -> (f64, f64) {
        match edge {
            TextBoxEdge::Text => (0.0, 15.0),
            TextBoxEdge::Cap => (4.0, 11.0),
            TextBoxEdge::XHeight => (7.0, 8.0),
            _ => (0.0, 15.0),
        }
    }

    /// The trimmed height of `lines` lines: from the trim above the first line to the last
    /// baseline, plus the descent for `Text`.
    fn trimmed_height(edge: TextBoxEdge, lines: usize) -> f64 {
        let (top, _) = trim(edge);
        let last_baseline = (lines - 1) as f64 * 20.0 + 15.0;
        let bottom = if edge == TextBoxEdge::Text {
            last_baseline + 4.0
        } else {
            last_baseline
        };
        bottom - top
    }

    const EDGES: [TextBoxEdge; 3] = [TextBoxEdge::Text, TextBoxEdge::Cap, TextBoxEdge::XHeight];

    /// `text` in the low-cap font at 16 px on a `line` px line, wrapped at `width`, centred on
    /// `center`.
    fn low_cap(line: f32, text: &str, width: Option<f32>, center: TextBoxEdge) -> TextLayout {
        let mut layout = layout_in(LOW_CAP_FAMILY, 16.0, line, text, width, None);
        layout.set_text_center_edge(center);
        layout
    }

    #[test]
    fn each_centre_edge_moves_a_line_by_its_bands_offset_from_the_line_box_centre() {
        // At 16 px on a 20 px line the line box centres 10 below its top and the baseline sits
        // 15 below it. Capitals (4.8 tall) centre at 12.6, the x-height (8.464) at 10.768, and
        // the content box (ascent 15, descent 4) at 9.5; each shift rounds to whole pixels.
        let baseline = |edge| {
            low_cap(20.0, "One Two", None, edge)
                .visual_line_metrics(0)
                .expect("a line")
                .baseline
        };
        let plain = baseline(TextBoxEdge::LineBox);
        let shifts: Vec<(TextBoxEdge, f32)> =
            [TextBoxEdge::Cap, TextBoxEdge::XHeight, TextBoxEdge::Text]
                .into_iter()
                .map(|edge| (edge, baseline(edge) - plain))
                .collect();
        assert_eq!(
            shifts,
            [
                (TextBoxEdge::Cap, -3.0),
                (TextBoxEdge::XHeight, -1.0),
                (TextBoxEdge::Text, 1.0)
            ],
            "each edge's baseline against LineBox's {plain}"
        );
    }

    #[test]
    fn under_a_cap_centre_edge_each_lines_capitals_centre_in_its_unchanged_line_box() {
        for line in [20.0, 32.0] {
            for (text, width, lines) in [("One Two", None, 1), (TEXT, Some(90.0), 3)] {
                let what = format!("{lines} lines on a {line} px line");
                let plain = low_cap(line, text, width, TextBoxEdge::LineBox);
                let centred = low_cap(line, text, width, TextBoxEdge::Cap);
                assert_eq!(centred.visual_line_count(), lines, "{what}");
                assert_eq!(centred.size(), plain.size(), "{what}: size");
                let drawn = drawn_baselines(&centred, Point::ZERO);
                let plain_drawn = drawn_baselines(&plain, Point::ZERO);
                assert_eq!(drawn.len(), lines, "{what}: drawn lines {drawn:?}");
                for n in 0..lines {
                    let m = centred.visual_line_metrics(n).expect("metrics");
                    let p = plain.visual_line_metrics(n).expect("metrics");
                    assert_eq!(
                        (m.top, m.bottom),
                        (p.top, p.bottom),
                        "{what}: line {n}'s box"
                    );
                    let centre = f64::from(p.top + p.bottom) / 2.0;
                    let capitals = drawn[n] - f64::from(centred.root_cap_height()) / 2.0;
                    assert!(
                        (capitals - centre).abs() <= 0.5,
                        "{what}: line {n}'s capitals centre at {capitals}, its line box at {centre}"
                    );
                    let shift = drawn[n] - plain_drawn[n];
                    assert!(shift.abs() >= 2.0, "{what}: line {n} moves {shift}");
                    assert_eq!(
                        f64::from(m.baseline),
                        drawn[n],
                        "{what}: line {n}'s baseline"
                    );
                    assert_eq!(
                        (m.ascent, m.descent),
                        (p.ascent, p.descent),
                        "{what}: line {n}'s ascent and descent"
                    );
                    assert_eq!(centred.visual_line_y(n).map(f64::from), Some(drawn[n]));
                    let range = centred.visual_line_text_range(n).expect("a line");
                    assert_eq!(
                        centred.cursor_point(range.start, Affinity::Downstream).y,
                        drawn[n],
                        "{what}: line {n}'s caret"
                    );
                }
                for y in [1.0, 10.0, 19.0, 21.0, 31.0, 45.0, 59.0, 70.0, 95.0] {
                    for x in [1.0, 40.0] {
                        let at = Point::new(x, y);
                        let hit =
                            |l: &TextLayout| l.hit_test(at).map(|c| l.cursor_to_byte_index(&c));
                        assert_eq!(hit(&centred), hit(&plain), "{what}: a hit at {at:?}");
                    }
                }
                let rects = |l: &TextLayout| {
                    let all = l.selection_from_byte_range(0, text.len());
                    let mut rects = Vec::new();
                    l.selection_geometry_with(&all, |x0, y0, x1, y1| rects.push((x0, y0, x1, y1)));
                    l.selection_geometry_with_line_metrics(&all, |x0, y0, x1, y1| {
                        rects.push((x0, y0, x1, y1))
                    });
                    rects
                };
                assert_eq!(
                    rects(&centred),
                    rects(&plain),
                    "{what}: selection rectangles"
                );
            }
        }
    }

    #[test]
    fn line_box_is_the_default_centre_edge_and_moves_nothing() {
        let plain = layout_in(LOW_CAP_FAMILY, 16.0, 20.0, TEXT, Some(90.0), None);
        assert_eq!(
            plain.text_center_edge(),
            TextBoxEdge::LineBox,
            "the default"
        );
        let line_box = low_cap(20.0, TEXT, Some(90.0), TextBoxEdge::LineBox);
        assert_eq!(line_box.text_center_edge(), TextBoxEdge::LineBox);
        assert_eq!(
            drawn_baselines(&line_box, Point::ZERO),
            drawn_baselines(&plain, Point::ZERO)
        );
        for n in 0..3 {
            assert_eq!(
                line_box.visual_line_metrics(n),
                plain.visual_line_metrics(n)
            );
        }
    }

    #[test]
    fn the_same_edge_to_centre_on_and_trim_to_is_the_trim_alone() {
        for family in ["Fira Sans", LOW_CAP_FAMILY] {
            for edge in EDGES {
                let trimmed = layout_in(family, 16.0, 20.0, TEXT, Some(90.0), Some((edge, true)));
                let mut both = layout_in(family, 16.0, 20.0, TEXT, Some(90.0), Some((edge, true)));
                both.set_text_center_edge(edge);
                assert_eq!(both.text_center_edge(), edge);
                assert_eq!(both.size(), trimmed.size(), "{family}, {edge:?}: size");
                assert_eq!(
                    drawn_baselines(&both, Point::ZERO),
                    drawn_baselines(&trimmed, Point::ZERO),
                    "{family}, {edge:?}: drawn baselines"
                );
                for n in 0..3 {
                    assert_eq!(
                        both.visual_line_y(n),
                        trimmed.visual_line_y(n),
                        "{family}, {edge:?}: line {n}'s baseline"
                    );
                }
            }
        }
    }

    #[test]
    fn a_line_box_layout_never_looks_up_its_root_fonts_cap_or_x_height() {
        let layout = fira(3, Some(TextBoxEdge::LineBox));
        let _ = layout.size();
        let _ = drawn_baselines(&layout, Point::ZERO);
        let _ = layout.hit_test(Point::new(1.0, 25.0));
        let _ = layout.cursor_point(4, Affinity::Downstream);
        let all = layout.selection_from_byte_range(0, TEXT.len());
        layout.selection_geometry_with(&all, |_, _, _, _| {});
        let _ = layout.visual_bounds_y();
        let _ = layout.visual_line_metrics(1);
        let _ = layout.line_metrics_at(4, Affinity::Downstream);
        assert_eq!(
            layout.root_heights.get(),
            None,
            "a line box layout looked up its root font"
        );
        let (cap, x) = (layout.root_cap_height(), layout.root_x_height());
        assert_eq!(
            layout.root_heights.get(),
            Some(&(cap, x)),
            "the accessors look it up"
        );
    }

    #[test]
    fn a_line_box_edge_reports_what_a_layout_with_no_edge_does() {
        for lines in [1, 3] {
            let plain = fira(lines, None);
            let line_box = fira(lines, Some(TextBoxEdge::LineBox));
            assert_eq!(line_box.text_box_edge(), TextBoxEdge::LineBox);
            assert_eq!(plain.text_box_edge(), TextBoxEdge::LineBox, "the default");
            assert_eq!(line_box.size(), plain.size(), "{lines} lines: size");
            let origin = Point::new(3.0, 5.0);
            assert_eq!(
                drawn_baselines(&line_box, origin),
                drawn_baselines(&plain, origin),
                "{lines} lines: drawn baselines"
            );
            for n in 0..lines {
                assert_eq!(
                    line_box.visual_line_metrics(n),
                    plain.visual_line_metrics(n),
                    "{lines} lines: line {n}'s metrics"
                );
            }
            assert_eq!(
                line_box.cursor_point(4, Affinity::Downstream),
                plain.cursor_point(4, Affinity::Downstream)
            );
            assert_eq!(line_box.visual_bounds_y(), plain.visual_bounds_y());
        }
    }

    #[test]
    fn a_trimmed_layout_is_as_tall_as_its_trimmed_box() {
        for edge in EDGES {
            for lines in [1, 3] {
                let layout = fira(lines, Some(edge));
                assert_eq!(
                    layout.size().height,
                    trimmed_height(edge, lines),
                    "{edge:?}, {lines} lines"
                );
            }
        }
    }

    #[test]
    fn a_trimmed_layout_draws_its_first_baseline_its_edge_metric_below_its_origin() {
        let origin = Point::new(3.0, 5.0);
        for edge in EDGES {
            for lines in [1, 3] {
                let drawn = drawn_baselines(&fira(lines, Some(edge)), origin);
                assert_eq!(drawn.len(), lines);
                let (_, metric) = trim(edge);
                for (n, y) in drawn.iter().enumerate() {
                    assert_eq!(
                        *y,
                        origin.y + metric + n as f64 * 20.0,
                        "{edge:?}, {lines} lines: line {n}'s baseline"
                    );
                }
            }
        }
    }

    #[test]
    fn a_trimmed_layouts_caret_metrics_and_selection_move_with_its_glyphs() {
        for edge in EDGES {
            let layout = fira(3, Some(edge));
            let plain = fira(3, None);
            assert_eq!(layout.text_box_edge(), edge);
            let (top, _) = trim(edge);
            let drawn = drawn_baselines(&layout, Point::ZERO);
            assert_eq!(drawn.len(), 3, "{edge:?}: lines {drawn:?}");
            for (n, &baseline) in drawn.iter().enumerate() {
                let range = layout.visual_line_text_range(n).expect("a line");
                let caret = layout.cursor_point(range.start, Affinity::Downstream);
                assert_eq!(
                    caret.y, baseline,
                    "{edge:?}: line {n}'s caret at its baseline"
                );
                let m = layout.visual_line_metrics(n).expect("metrics");
                let p = plain.visual_line_metrics(n).expect("metrics");
                assert_eq!(
                    f64::from(m.baseline),
                    baseline,
                    "{edge:?}: line {n}'s baseline"
                );
                assert_eq!(
                    (f64::from(m.top), f64::from(m.bottom)),
                    (f64::from(p.top) - top, f64::from(p.bottom) - top),
                    "{edge:?}: line {n}'s box"
                );
                assert_eq!(layout.visual_line_y(n).map(f64::from), Some(baseline));
            }
            let all = layout.selection_from_byte_range(0, TEXT.len());
            let plain_all = plain.selection_from_byte_range(0, TEXT.len());
            let mut rects = Vec::new();
            layout.selection_geometry_with(&all, |_, y0, _, y1| rects.push((y0, y1)));
            let mut plain_rects = Vec::new();
            plain.selection_geometry_with(&plain_all, |_, y0, _, y1| {
                plain_rects.push((y0 - top, y1 - top))
            });
            assert_eq!(rects.len(), 3, "{edge:?}: one selection rectangle per line");
            assert_eq!(rects, plain_rects, "{edge:?}: selection rectangles");
            let (min, max) = layout.visual_bounds_y().expect("bounds");
            let (plain_min, plain_max) = plain.visual_bounds_y().expect("bounds");
            assert_eq!(
                (f64::from(min), f64::from(max)),
                (f64::from(plain_min) - top, f64::from(plain_max) - top),
                "{edge:?}: visual bounds"
            );
        }
    }

    /// Asks for the caret at both ends of each row of `text`, wrapped to 60.
    fn assert_carets_are_in_their_rows(text: &str, line_height: f32) {
        register_fonts();
        let family = families("Fira Sans");
        let attrs = Attrs::new()
            .family(&family)
            .font_size(16.0)
            .line_height(LineHeightValue::Normal(line_height));
        let mut layout = TextLayout::new_with_text(text, AttrsList::new(attrs), None);
        layout.set_size(60.0, 0.0);
        assert!(layout.visual_line_count() > 1, "wrapped");
        for nth in 0..layout.visual_line_count() {
            let row = layout.visual_line_text_range(nth).unwrap();
            let metrics = layout.visual_line_metrics(nth).unwrap();
            for (idx, affinity) in [
                (row.start, Affinity::Downstream),
                (row.end, Affinity::Upstream),
            ] {
                let at = layout.line_metrics_at(idx, affinity);
                assert_eq!(at, Some(metrics), "{idx} {affinity:?}");
                let y = layout.cursor_point(idx, affinity).y;
                assert_eq!(y, f64::from(metrics.baseline), "{idx} {affinity:?}");
            }
        }
    }

    #[test]
    fn a_caret_is_in_its_row_when_the_font_reaches_out_of_the_line() {
        assert_carets_are_in_their_rows("some words that take a few rows", 1.0);
    }

    #[test]
    fn a_caret_is_in_its_row_when_the_row_before_ends_in_the_other_direction() {
        let hebrew = "\u{5d0}\u{5d1}\u{5d2}\u{5d3}";
        assert_carets_are_in_their_rows(&format!("{hebrew} word {hebrew} word"), 1.5);
    }

    #[test]
    fn a_caret_in_a_row_stands_where_parleys_cursor_does() {
        register_fonts();
        let family = families("Fira Sans");
        let attrs = Attrs::new().family(&family).font_size(16.0);
        let text = "one \u{5d0}\u{5d1}\u{5d2} two\u{2028}\u{5d3}\u{5d4} ffi 12 e\u{301}\u{5d5}\n";
        let align = Some(parley::Alignment::Center);
        let mut layout = TextLayout::new_with_text(text, AttrsList::new(attrs), align);
        layout.set_size(400.0, 0.0);
        assert_eq!(layout.visual_line_count(), 3);
        let end = layout.cursor_point(text.len(), Affinity::Downstream);
        assert_eq!(end.x, 200.0, "the empty row after the last break");
        for idx in (0..=text.len()).filter(|&idx| text.is_char_boundary(idx)) {
            for affinity in [Affinity::Upstream, Affinity::Downstream] {
                if affinity == Affinity::Upstream && text[..idx].ends_with('\u{2028}') {
                    continue;
                }
                let bounds = Cursor::from_byte_index(layout.parley_layout(), idx, affinity)
                    .geometry(layout.parley_layout(), 0.0);
                let caret = layout.cursor_point(idx, affinity);
                assert!((caret.x - bounds.x0).abs() < 0.01, "{idx} {affinity:?}");
                assert!(
                    bounds.y0 < caret.y && caret.y < bounds.y1,
                    "{idx} {affinity:?}: {caret:?} in {bounds:?}"
                );
            }
        }
    }

    #[test]
    fn a_selection_over_two_directions_covers_no_other_letters() {
        register_fonts();
        let family = families("Fira Sans");
        let attrs = Attrs::new().family(&family).font_size(16.0);
        let text = "abc \u{5e9}\u{5dc}\u{5d5}\u{5dd} def";
        let layout = TextLayout::new_with_text(text, AttrsList::new(attrs), None);
        // Of the Hebrew letters, which stand behind each other from the right, the first two and
        // the "c" and the space before them all.
        let selection = layout.selection_from_byte_range(2, 8);
        let mut advances = Vec::new();
        layout.selection_geometry_with(&selection, |x0, _, x1, _| advances.push((x0, x1)));
        let mut drawn = Vec::new();
        layout.selection_geometry_with_line_metrics(&selection, |x0, _, x1, _| {
            drawn.push((x0, x1));
        });
        assert_eq!(
            (advances.len(), drawn.len()),
            (2, 2),
            "{advances:?} {drawn:?}"
        );
        for (drawn, advance) in drawn.iter().zip(&advances) {
            let (left, right) = (advance.0 - drawn.0, drawn.1 - advance.1);
            assert!(
                (0.0..2.0).contains(&left) && (0.0..2.0).contains(&right),
                "{drawn:?} for letters from {} to {}",
                advance.0,
                advance.1
            );
        }
    }

    #[test]
    fn a_hit_on_a_tab_goes_to_its_nearer_side() {
        register_fonts();
        let family = families("Fira Sans");
        let attrs = Attrs::new().family(&family).font_size(16.0);
        let mut layout = TextLayout::new();
        layout.set_tab_width(8);
        // They are 7, 1, 7, 8 and 2 spaces wide.
        let text = "a\tb123456\t\u{e9}\tc\n\tdefghi\tj";
        layout.set_text(text, AttrsList::new(attrs), None);
        let mut tabs = 0;
        for (row, line) in [(0, 0..text.len() - 10), (1, text.len() - 9..text.len())] {
            for at in line.filter(|&at| text.as_bytes()[at] == b'\t') {
                tabs += 1;
                let left = layout.cursor_point(at, Affinity::Downstream).x;
                let right = layout.cursor_point(at + 1, Affinity::Upstream).x;
                for (share, expected) in [(0.1, at), (0.45, at), (0.55, at + 1), (0.9, at + 1)] {
                    let y = layout.visual_line_metrics(row).unwrap().baseline - 1.0;
                    let point = Point::new(left + (right - left) * share, y.into());
                    let hit = layout.hit_test(point).expect("a cursor");
                    let hit = layout.cursor_to_byte_index(&hit);
                    assert_eq!(hit, expected, "{share} of the tab at {at}");
                }
            }
        }
        assert_eq!(tabs, 5);
    }

    #[test]
    fn a_hit_on_a_tab_at_a_wrapped_rows_end_stays_in_the_row() {
        register_fonts();
        let family = families("Fira Sans");
        let attrs = Attrs::new().family(&family).font_size(16.0);
        let mut layout = TextLayout::new();
        layout.set_tab_width(8);
        layout.set_text("words\twords", AttrsList::new(attrs), None);
        layout.set_size(80.0, 100.0);
        assert_eq!(layout.visual_line_count(), 2);
        let left = layout.cursor_point(5, Affinity::Downstream).x;
        let right = layout.cursor_point(6, Affinity::Upstream).x;
        // The tab is three spaces wide, and the second place is in the left half of the third.
        for x in [left + 1.0, left + (right - left) * 0.7, right + 40.0] {
            let hit = layout.hit_test(Point::new(x, 5.0)).expect("a cursor");
            let (place, side) = (layout.cursor_to_byte_index(&hit), hit.affinity());
            assert_eq!(place, if x > left + 1.0 { 6 } else { 5 }, "at {x}");
            assert_eq!(layout.caret(place, side).0, 0, "at {x}: {hit:?}");
        }
    }

    #[test]
    fn a_hit_just_inside_a_trimmed_lines_top_lands_on_that_line() {
        for edge in EDGES {
            let layout = fira(3, Some(edge));
            let (top, _) = trim(edge);
            for n in 1..3 {
                let y = n as f64 * 20.0 - top + 0.5;
                let cursor = layout.hit_test(Point::new(1.0, y)).expect("a cursor");
                let index = layout.cursor_to_byte_index(&cursor);
                let range = layout.visual_line_text_range(n).expect("a line");
                assert!(
                    range.contains(&index),
                    "{edge:?}: a hit at y {y} lands at byte {index}, not on line {n} ({range:?})"
                );
            }
        }
    }

    #[test]
    fn setting_the_edge_before_or_after_the_text_gives_the_same_layout() {
        for edge in EDGES {
            let before = layout_in(
                "Fira Sans",
                16.0,
                20.0,
                TEXT,
                Some(70.0),
                Some((edge, true)),
            );
            let after = layout_in(
                "Fira Sans",
                16.0,
                20.0,
                TEXT,
                Some(70.0),
                Some((edge, false)),
            );
            assert_eq!(before.size(), after.size(), "{edge:?}: size");
            assert_eq!(
                drawn_baselines(&before, Point::ZERO),
                drawn_baselines(&after, Point::ZERO),
                "{edge:?}: drawn baselines"
            );
        }
    }

    /// A layout's root cap height and x-height.
    struct RootHeights {
        cap_height: f32,
        x_height: f32,
    }

    trait Root {
        fn root(&self) -> RootHeights;
    }

    impl Root for TextLayout {
        fn root(&self) -> RootHeights {
            RootHeights {
                cap_height: self.root_cap_height(),
                x_height: self.root_x_height(),
            }
        }
    }

    #[test]
    fn the_root_fonts_cap_and_x_height_are_its_declared_ones() {
        let layout = fira(3, None);
        let m = layout.root();
        assert!(
            (m.cap_height - 11.056).abs() < 0.001,
            "cap height {}",
            m.cap_height
        );
        assert!(
            (m.x_height - 8.464).abs() < 0.001,
            "x-height {}",
            m.x_height
        );
    }

    #[test]
    fn without_os2_cap_or_x_height_cap_and_x_height_are_the_tops_of_h_and_x() {
        // At 20 px on a 24 px line the baseline is 19 below the top. The declared cap height
        // 13.82 and x-height 10.58 trim 5 and 8.
        let height = |family: &str, edge| {
            layout_in(family, 20.0, 24.0, "one two", None, Some((edge, true)))
                .size()
                .height
        };
        let metrics = |family: &str| {
            let m = layout_in(family, 20.0, 24.0, "one two", None, None).root();
            (m.cap_height, m.x_height)
        };
        assert_eq!(height("Fira Sans", TextBoxEdge::Cap), 14.0, "declared cap");
        assert_eq!(
            height("Fira Sans", TextBoxEdge::XHeight),
            11.0,
            "declared x"
        );
        for edge in [TextBoxEdge::Cap, TextBoxEdge::XHeight] {
            let (declared, measured) = (height("Fira Sans", edge), height(V1_FAMILY, edge));
            assert!(
                (declared - measured).abs() <= 1.0,
                "{edge:?}: {measured} measured, {declared} declared"
            );
        }
        let (cap, x) = metrics(V1_FAMILY);
        assert!(
            (cap - 13.82).abs() <= 1.0 && (x - 10.58).abs() <= 1.0,
            "measured cap {cap} and x {x}"
        );
    }

    #[test]
    fn without_h_or_x_cap_trims_by_the_ascent_and_x_height_by_half_the_size() {
        // The ascent, rounded as parley's metrics are, is 19 and half the size 10.
        let layout = |edge| layout_in(NO_H_OR_X_FAMILY, 20.0, 24.0, "one two", None, edge);
        assert_eq!(
            layout(Some((TextBoxEdge::Cap, true))).size().height,
            19.0,
            "cap height from the ascent"
        );
        assert_eq!(
            layout(Some((TextBoxEdge::XHeight, true))).size().height,
            10.0,
            "x-height of half the size"
        );
        let m = layout(None).root();
        assert_eq!((m.cap_height, m.x_height), (19.0, 10.0), "fallback metrics");
    }

    /// A Fira Sans layout of "Hio Hio" whose bytes in `span` are DejaVu Serif, trimmed to `Cap`.
    fn with_span(text: &str, span: std::ops::Range<usize>) -> TextLayout {
        register_fonts();
        let fira = families("Fira Sans");
        let dejavu = families("DejaVu Serif");
        let defaults = Attrs::new()
            .family(&fira)
            .font_size(16.0)
            .line_height(LineHeightValue::Pt(20.0));
        let mut attrs = AttrsList::new(defaults.clone());
        if !span.is_empty() {
            attrs.add_span(span, defaults.family(&dejavu));
        }
        let mut layout = TextLayout::new();
        layout.set_text_box_edge(TextBoxEdge::Cap);
        layout.set_text(text, attrs, None);
        layout
    }

    #[test]
    fn cap_height_comes_from_the_root_font_whatever_draws_the_text() {
        // Fira Sans trims 4 above a 15 px baseline and DejaVu Serif, from its `H`, would trim 3.
        for (what, layout) in [
            ("a span in another font", with_span("Hio Hio", 0..3)),
            ("all text in another font", with_span("Hio Hio", 0..7)),
        ] {
            let drawn = drawn_baselines(&layout, Point::ZERO);
            assert_eq!(drawn[0], 11.0, "{what}: the first baseline");
            assert_eq!(layout.size().height, 11.0, "{what}: height");
        }
        let empty = with_span("", 0..0);
        assert_eq!(empty.size().height, 11.0, "empty text: height");
        let m = empty.root();
        assert!(
            (m.cap_height - 11.056).abs() < 0.001,
            "empty text: cap {}",
            m.cap_height
        );
    }

    #[test]
    fn a_zero_os2_cap_height_is_measured_from_the_h() {
        let m = layout_in(ZERO_CAP_FAMILY, 16.0, 20.0, "one", None, None).root();
        assert!(
            (m.cap_height - 11.056).abs() < 0.1,
            "a declared cap height of 0 gives cap height {}, not the H's top",
            m.cap_height
        );
    }

    #[test]
    fn a_root_font_at_another_size_scales_its_cap_and_x_height() {
        for family in ["Fira Sans", V1_FAMILY] {
            let at = |size: f32| layout_in(family, size, size * 1.25, "one", None, None).root();
            let (small, large) = (at(16.0), at(40.0));
            assert!(
                (large.cap_height - small.cap_height * 2.5).abs() < 0.001
                    && (large.x_height - small.x_height * 2.5).abs() < 0.001,
                "{family}: cap and x height ({}, {}) at 16 px, ({}, {}) at 40 px",
                small.cap_height,
                small.x_height,
                large.cap_height,
                large.x_height
            );
        }
    }

    #[test]
    fn a_root_font_with_2048_units_per_em_is_measured_in_its_own_ems() {
        // DejaVu Serif: 2048 units per em, no OS/2 cap height, its `H` 1493 units tall.
        let cap = layout_in("DejaVu Serif", 16.0, 20.0, "one", None, None).root_cap_height();
        assert!(
            (cap - 1493.0 / 2048.0 * 16.0).abs() < 0.01,
            "DejaVu Serif's cap height at 16 px is {cap}"
        );
    }

    #[test]
    fn registering_the_font_a_family_names_changes_the_next_layouts_cap_height() {
        const LATE: &str = "Fira Sans registered late";
        let cap = || {
            layout_in(LATE, 16.0, 20.0, "one", None, None)
                .root()
                .cap_height
        };
        let before = cap();
        FONT_CONTEXT.lock().collection.register_fonts(
            FIRA_SANS.to_vec().into(),
            Some(parley::fontique::FontInfoOverride {
                family_name: Some(LATE),
                ..Default::default()
            }),
        );
        let after = cap();
        assert!(
            (after - 11.056).abs() < 0.001 && (before - after).abs() > 1.0,
            "cap height {before} before the family's font is registered, {after} after"
        );
    }

    /// The root cap height of "one" at 16 px in `families` at `weight`, italic or not.
    fn root_cap_in(families: &[FamilyOwned], weight: parley::FontWeight, italic: bool) -> f32 {
        register_fonts();
        let style = if italic {
            parley::FontStyle::Italic
        } else {
            parley::FontStyle::Normal
        };
        let attrs = Attrs::new()
            .family(families)
            .weight(weight)
            .font_style(style)
            .font_size(16.0)
            .line_height(LineHeightValue::Pt(20.0));
        TextLayout::new_with_text("one", AttrsList::new(attrs), None).root_cap_height()
    }

    /// Whether `cap` is the 16 px cap height of a font declaring `units` per 1000.
    fn is_cap(cap: f32, units: f32) -> bool {
        (cap - units / 1000.0 * 16.0).abs() < 0.001
    }

    #[test]
    fn registering_a_font_the_families_then_resolve_to_changes_the_next_layouts_cap_height() {
        const LATE: &str = "Fira Sans cap height 300 registered late";
        let families = [
            FamilyOwned::Name(LATE.to_string()),
            FamilyOwned::Name("Fira Sans".to_string()),
        ];
        let before = root_cap_in(&families, parley::FontWeight::NORMAL, false);
        FONT_CONTEXT.lock().collection.register_fonts(
            fira_with_cap_height(300).into(),
            Some(parley::fontique::FontInfoOverride {
                family_name: Some(LATE),
                ..Default::default()
            }),
        );
        let after = root_cap_in(&families, parley::FontWeight::NORMAL, false);
        assert!(
            is_cap(before, 691.0) && is_cap(after, 300.0),
            "cap height {before} before the first family's font is registered, {after} after"
        );
    }

    #[test]
    fn a_generic_family_set_after_a_layout_changes_the_next_layouts_cap_height() {
        register_fonts();
        let set_fantasy = |name: &str| {
            let mut font_cx = FONT_CONTEXT.lock();
            let id = font_cx
                .collection
                .family_id(name)
                .expect("a registered family");
            font_cx
                .collection
                .set_generic_families(parley::fontique::GenericFamily::Fantasy, [id].into_iter());
        };
        let cap = || root_cap_in(&[FamilyOwned::Fantasy], parley::FontWeight::NORMAL, false);
        set_fantasy("Fira Sans");
        let fira = cap();
        set_fantasy(LOW_CAP_FAMILY);
        let low = cap();
        assert!(
            is_cap(fira, 691.0) && is_cap(low, 300.0),
            "fantasy as Fira Sans gives cap height {fira}, then as {LOW_CAP_FAMILY} {low}"
        );
    }

    /// A font state of the test's own holding only Fira Sans among the registered fonts, so
    /// nothing another test does in the same process reaches its root font cache.
    fn own_font_state() -> super::FontState {
        let mut cx = parley::FontContext::new();
        cx.collection
            .register_fonts(FIRA_SANS.to_vec().into(), None);
        super::FontState {
            cx,
            root_fonts: Default::default(),
        }
    }

    /// The root cap height at 16 px of Fira Sans at `weight`, resolved through `state`.
    fn fira_cap_through(state: &mut super::FontState, weight: parley::FontWeight) -> f32 {
        let fira = families("Fira Sans");
        let attrs = Attrs::new().family(&fira).weight(weight).font_size(16.0);
        super::root_cap_and_x_height(state, &attrs, 0.0).0
    }

    /// How many root font resolutions `state` holds.
    fn root_font_entries(state: &super::FontState) -> usize {
        state.root_fonts.values().map(Vec::len).sum()
    }

    #[test]
    fn a_repeat_layout_in_an_unchanged_font_set_reuses_its_root_font() {
        let mut state = own_font_state();
        fira_cap_through(&mut state, parley::FontWeight::NORMAL);
        let first = root_font_entries(&state);
        for _ in 0..5 {
            fira_cap_through(&mut state, parley::FontWeight::NORMAL);
        }
        assert_eq!(
            (first, root_font_entries(&state)),
            (1, 1),
            "root font resolutions after one layout and after five repeats of it"
        );
    }

    #[test]
    fn a_weight_animating_through_many_values_keeps_the_root_font_cache_bounded() {
        let mut state = own_font_state();
        let (mut last, mut most) = (0.0, 0);
        for step in 0..500u16 {
            let weight = parley::FontWeight::new(400.0 + f32::from(step) / 2.0);
            last = fira_cap_through(&mut state, weight);
            most = most.max(root_font_entries(&state));
        }
        assert_eq!(
            most, 64,
            "the most root font resolutions held during 500 layouts at distinct weights"
        );
        assert!(is_cap(last, 691.0), "the last layout's cap height {last}");
    }

    #[test]
    fn layouts_in_turn_in_different_families_weights_and_styles_each_get_their_fonts_cap_height() {
        register_fonts();
        for (units, weight, style) in [
            (400, Some(parley::FontWeight::BOLD), None),
            (500, None, Some(parley::FontStyle::Italic)),
        ] {
            FONT_CONTEXT.lock().collection.register_fonts(
                fira_with_cap_height(units).into(),
                Some(parley::fontique::FontInfoOverride {
                    family_name: Some("Fira Sans"),
                    weight,
                    style,
                    ..Default::default()
                }),
            );
        }
        let fira = families("Fira Sans");
        let low = families(LOW_CAP_FAMILY);
        let got: Vec<f32> = (0..3)
            .flat_map(|_| {
                [
                    root_cap_in(&fira, parley::FontWeight::NORMAL, false),
                    root_cap_in(&low, parley::FontWeight::NORMAL, false),
                    root_cap_in(&fira, parley::FontWeight::BOLD, false),
                    root_cap_in(&fira, parley::FontWeight::NORMAL, true),
                ]
            })
            .collect();
        let expected = [691.0, 300.0, 400.0, 500.0];
        assert!(
            got.iter()
                .zip(expected.iter().cycle())
                .all(|(&cap, &units)| is_cap(cap, units)),
            "Fira Sans, {LOW_CAP_FAMILY}, bold and italic Fira Sans in turn gave cap heights {got:?}"
        );
    }

    const NOTO_VF: &[u8] =
        include_bytes!("../../crates/tiny_skia_renderer/tests/fonts/NotoSansSubset-VF.ttf");
    const NOTO_VF_FAMILY: &str = "Noto Sans subset variable";
    const OPSZ_FAMILY: &str = "Noto Sans subset optical size 8 to 96";
    const OPSZ_TEXT: &str = "Hamburgefonstiv";

    const WDTH_FAMILY: &str = "Noto Sans subset width 50 to 200";

    /// [`NOTO_VF`] with its one axis, `wght` 100 to 900, retagged `opsz` with a range of 8 to 96
    /// and a default of 28, and its `avar` table's tag changed so the axis normalises linearly.
    fn noto_with_opsz() -> Vec<u8> {
        noto_with_axis(b"opsz", [8, 28, 96])
    }

    /// [`NOTO_VF`] with its one axis retagged `tag` with `[min, default, max]`, and its `avar`
    /// table's tag changed so the axis normalises linearly.
    fn noto_with_axis(tag: &[u8; 4], range: [i32; 3]) -> Vec<u8> {
        let mut font = NOTO_VF.to_vec();
        let offset = |font: &[u8], tag| {
            let record = table_record(font, tag);
            u32::from_be_bytes(font[record + 8..record + 12].try_into().unwrap()) as usize
        };
        let fvar = offset(&font, b"fvar");
        let axis = fvar + u16::from_be_bytes([font[fvar + 4], font[fvar + 5]]) as usize;
        font[axis..axis + 4].copy_from_slice(tag);
        for (i, value) in range.into_iter().enumerate() {
            let at = axis + 4 + 4 * i;
            font[at..at + 4].copy_from_slice(&(value << 16).to_be_bytes());
        }
        // Between `STAT` and `cmap`, so the table directory stays sorted.
        let avar = table_record(&font, b"avar");
        font[avar..avar + 4].copy_from_slice(b"aaaa");
        font
    }

    fn register_variable_fonts() {
        static ONCE: Once = Once::new();
        register_fonts();
        ONCE.call_once(|| {
            let mut font_cx = FONT_CONTEXT.lock();
            for (font, family) in [
                (NOTO_VF.to_vec(), NOTO_VF_FAMILY),
                (noto_with_opsz(), OPSZ_FAMILY),
                (noto_with_axis(b"wdth", [50, 100, 200]), WDTH_FAMILY),
            ] {
                font_cx.collection.register_fonts(
                    font.into(),
                    Some(parley::fontique::FontInfoOverride {
                        family_name: Some(family),
                        ..Default::default()
                    }),
                );
            }
        });
    }

    /// The normalised coordinate, in F2Dot14 units, of `opsz` at `size` on the test font's axis
    /// (OpenType's default normalisation, clamped to the axis).
    fn opsz_coord(size: f32) -> i16 {
        let size = size.clamp(8.0, 96.0);
        let normalised = if size < 28.0 {
            (size - 28.0) / 20.0
        } else {
            (size - 28.0) / 68.0
        };
        (normalised * 16384.0).round() as i16
    }

    /// Each glyph run's font size and normalised coordinates.
    fn runs(layout: &parley::Layout<TextBrush>) -> Vec<(f32, Vec<i16>)> {
        layout
            .lines()
            .flat_map(|line| line.items().collect::<Vec<_>>())
            .filter_map(|item| match item {
                parley::layout::PositionedLayoutItem::GlyphRun(run) => Some((
                    run.run().font_size(),
                    bytemuck::cast_slice(run.run().normalized_coords()).to_vec(),
                )),
                _ => None,
            })
            .collect()
    }

    /// The glyph advances of `layout`, per em of each run's font size.
    fn advances_per_em(layout: &parley::Layout<TextBrush>) -> Vec<f32> {
        layout
            .lines()
            .flat_map(|line| line.items().collect::<Vec<_>>())
            .flat_map(|item| match item {
                parley::layout::PositionedLayoutItem::GlyphRun(run) => {
                    let size = run.run().font_size();
                    run.glyphs().map(|g| g.advance / size).collect()
                }
                _ => Vec::new(),
            })
            .collect()
    }

    /// `OPSZ_TEXT` in `family` at `size` and `weight`, through a [`TextLayout`].
    fn variable_layout(family: &str, size: f32, weight: parley::FontWeight) -> TextLayout {
        register_variable_fonts();
        let families = families(family);
        let attrs = Attrs::new()
            .family(&families)
            .font_size(size)
            .weight(weight);
        TextLayout::new_with_text(OPSZ_TEXT, AttrsList::new(attrs), None)
    }

    /// `OPSZ_TEXT` in `family` at `size` and `weight`, laid out by parley directly with
    /// `variations` and nothing else of floem's.
    fn parley_layout(
        family: &str,
        size: f32,
        weight: parley::FontWeight,
        variations: &[parley::style::FontVariation],
    ) -> parley::Layout<TextBrush> {
        register_variable_fonts();
        let mut font_state = FONT_CONTEXT.lock_for_layout();
        let mut layout_cx = parley::LayoutContext::<TextBrush>::new();
        let mut builder = layout_cx.ranged_builder(&mut font_state.cx, OPSZ_TEXT, 1.0, true);
        builder.push_default(parley::StyleProperty::FontSize(size));
        builder.push_default(parley::StyleProperty::FontWeight(weight));
        builder.push_default(parley::StyleProperty::FontFamily(
            FamilyOwned::to_font_family(&families(family)),
        ));
        builder.push_default(parley::StyleProperty::FontVariations(
            parley::style::FontVariations::List(variations.into()),
        ));
        let mut layout = builder.build(OPSZ_TEXT);
        layout.break_all_lines(None);
        layout
    }

    fn opsz(size: f32) -> [parley::style::FontVariation; 1] {
        [parley::style::FontVariation {
            tag: parley::setting::Tag::new(b"opsz"),
            value: size,
        }]
    }

    #[test]
    fn a_fonts_optical_size_follows_the_font_size_within_its_axis() {
        let normal = parley::FontWeight::NORMAL;
        for size in [12.0, 40.0] {
            let layout = variable_layout(OPSZ_FAMILY, size, normal);
            let coords: Vec<Vec<i16>> = runs(&layout.layout).into_iter().map(|r| r.1).collect();
            assert!(
                coords
                    .iter()
                    .all(|c| c.len() == 1 && (c[0] - opsz_coord(size)).abs() <= 1),
                "at {size} px the runs' coordinates are {coords:?}, not [{}]",
                opsz_coord(size)
            );
            assert_eq!(
                advances_per_em(&layout.layout),
                advances_per_em(&parley_layout(OPSZ_FAMILY, size, normal, &opsz(size))),
                "at {size} px, against `opsz` set to the size"
            );
        }
        assert_ne!(
            advances_per_em(&variable_layout(OPSZ_FAMILY, 12.0, normal).layout),
            advances_per_em(&variable_layout(OPSZ_FAMILY, 40.0, normal).layout),
            "advances per em at 12 and 40 px"
        );
    }

    #[test]
    fn an_optical_size_outside_the_axis_takes_the_axis_end() {
        let coords = |size| -> Vec<Vec<i16>> {
            runs(&variable_layout(OPSZ_FAMILY, size, parley::FontWeight::NORMAL).layout)
                .into_iter()
                .map(|(_, coords)| coords)
                .collect()
        };
        assert_eq!(coords(4.0), coords(8.0), "4 px against 8 px");
        assert_eq!(coords(200.0), coords(96.0), "200 px against 96 px");
        assert_eq!(
            (coords(8.0)[0].clone(), coords(96.0)[0].clone()),
            (vec![-16384], vec![16384]),
            "the axis ends' coordinates"
        );
    }

    #[test]
    fn a_span_at_another_size_takes_its_own_optical_size() {
        register_variable_fonts();
        let families = families(OPSZ_FAMILY);
        let mut attrs = AttrsList::new(Attrs::new().family(&families).font_size(12.0));
        attrs.add_span(5..10, Attrs::new().family(&families).font_size(40.0));
        let layout = TextLayout::new_with_text(OPSZ_TEXT, attrs, None);
        let got = runs(&layout.layout);
        assert!(
            got.len() == 3
                && got
                    .iter()
                    .all(|(size, c)| c.len() == 1 && (c[0] - opsz_coord(*size)).abs() <= 1),
            "runs (size, coordinates) {got:?}"
        );
    }

    #[test]
    fn a_span_inside_an_older_one_leaves_it_the_text_on_both_sides() {
        register_variable_fonts();
        let families = families(NOTO_VF_FAMILY);
        let sized = |size: f32| Attrs::new().family(&families).font_size(size);
        for text in ["one two three", "one\ttwo three"] {
            let mut attrs = AttrsList::new(sized(12.0));
            attrs.add_span(1..10, sized(20.0));
            attrs.add_span(4..7, sized(30.0));
            let layout = TextLayout::new_with_text(text, attrs, None);
            let mut sizes: Vec<_> = runs(&layout.layout).iter().map(|(size, _)| *size).collect();
            sizes.dedup();
            assert_eq!(sizes, [12.0, 20.0, 30.0, 20.0, 12.0], "{text:?}");
        }
    }

    #[test]
    fn fonts_without_an_optical_size_axis_lay_out_as_parley_lays_them_out() {
        for (family, weight) in [
            (NOTO_VF_FAMILY, parley::FontWeight::NORMAL),
            (NOTO_VF_FAMILY, parley::FontWeight::BOLD),
            ("Fira Sans", parley::FontWeight::NORMAL),
        ] {
            for size in [12.0, 40.0] {
                let ours = variable_layout(family, size, weight);
                let theirs = parley_layout(family, size, weight, &[]);
                assert_eq!(
                    (runs(&ours.layout), advances_per_em(&ours.layout)),
                    (runs(&theirs), advances_per_em(&theirs)),
                    "{family} at {size} px, weight {weight:?}"
                );
            }
        }
        let bold = runs(&variable_layout(NOTO_VF_FAMILY, 12.0, parley::FontWeight::BOLD).layout);
        assert!(
            bold.iter().all(|(_, c)| c.len() == 1 && c[0] > 0),
            "bold in the variable font keeps a weight above the default: {bold:?}"
        );
    }

    #[test]
    fn a_layout_given_new_text_at_another_size_trims_by_that_size() {
        register_fonts();
        let family = families("Fira Sans");
        let attrs = |size: f32| {
            AttrsList::new(
                Attrs::new()
                    .family(&family)
                    .font_size(size)
                    .line_height(LineHeightValue::Pt(size * 1.25)),
            )
        };
        let mut reused = TextLayout::new();
        reused.set_text_box_edge(TextBoxEdge::Cap);
        reused.set_text("Hello", attrs(20.0), None);
        let at_20 = (reused.size().height, reused.root_cap_height());
        reused.set_text("Hello", attrs(40.0), None);
        let mut fresh = TextLayout::new();
        fresh.set_text_box_edge(TextBoxEdge::Cap);
        fresh.set_text("Hello", attrs(40.0), None);
        assert_eq!(
            (reused.size().height, reused.root_cap_height()),
            (fresh.size().height, fresh.root_cap_height()),
            "a layout set at 20 px ({at_20:?}) and then at 40 px, against one set at 40 px"
        );
    }

    #[test]
    fn setting_the_centre_edge_before_or_after_the_text_gives_the_same_layout() {
        register_fonts();
        let family = families(LOW_CAP_FAMILY);
        let attrs = AttrsList::new(
            Attrs::new()
                .family(&family)
                .font_size(16.0)
                .line_height(LineHeightValue::Pt(20.0)),
        );
        for edge in EDGES {
            let mut before = TextLayout::new();
            before.set_text_center_edge(edge);
            before.set_text(TEXT, attrs.clone(), None);
            before.set_size(90.0, f32::MAX);
            let after = low_cap(20.0, TEXT, Some(90.0), edge);
            assert_eq!(before.size(), after.size(), "{edge:?}: size");
            assert_eq!(
                drawn_baselines(&before, Point::ZERO),
                drawn_baselines(&after, Point::ZERO),
                "{edge:?}: drawn baselines"
            );
        }
    }

    #[test]
    fn a_layouts_visual_bounds_run_from_its_first_line_box_top_to_its_last_line_box_bottom() {
        let layout = fira(3, None);
        assert_eq!(
            (layout.visual_bounds_y(), layout.size().height),
            (Some((0.0, 60.0)), 60.0),
            "three 20 px lines: bounds and height"
        );
    }

    #[test]
    fn visual_bounds_follow_line_boxes_taller_than_the_glyphs() {
        // Fira Sans at 16 px spans 19 px from ascent to descent.
        let layout = layout_in("Fira Sans", 16.0, 40.0, TEXT, Some(90.0), None);
        assert_eq!(layout.visual_line_count(), 3, "line count");
        assert_eq!(
            layout.visual_bounds_y(),
            Some((0.0, 120.0)),
            "three 40 px lines"
        );
    }

    #[test]
    fn a_layout_with_no_text_set_has_no_visual_bounds() {
        assert_eq!(TextLayout::new().visual_bounds_y(), None);
    }

    /// One glyph run as drawn: its glyph count, and the properties a span can set on it.
    #[derive(Debug, PartialEq)]
    struct Drawn {
        glyphs: usize,
        size: f32,
        coords: Vec<i16>,
        colour: peniko::Color,
        font: (u64, u32),
        skew: Option<f32>,
    }

    const SPAN: std::ops::Range<usize> = 5..10;

    /// [`OPSZ_TEXT`] laid out with `defaults` and with `span` over bytes [`SPAN`]: each glyph
    /// run as drawn.
    fn drawn_with_span(defaults: Attrs, span: Attrs) -> Vec<Drawn> {
        register_variable_fonts();
        let mut attrs = AttrsList::new(defaults);
        attrs.add_span(SPAN, span);
        let layout = TextLayout::new_with_text(OPSZ_TEXT, attrs, None);
        layout
            .layout
            .lines()
            .flat_map(|line| line.items().collect::<Vec<_>>())
            .filter_map(|item| match item {
                parley::layout::PositionedLayoutItem::GlyphRun(run) => {
                    let font = run.run().font();
                    Some(Drawn {
                        glyphs: run.glyphs().count(),
                        size: run.run().font_size(),
                        coords: bytemuck::cast_slice(run.run().normalized_coords()).to_vec(),
                        colour: run.style().brush.0,
                        font: (font.data.id(), font.index),
                        skew: run.run().synthesis().skew(),
                    })
                }
                _ => None,
            })
            .collect()
    }

    /// Asserts that the span's text, and only it, draws with `property` changed.
    fn only_the_span_changes<T: PartialEq + std::fmt::Debug>(
        what: &str,
        drawn: &[Drawn],
        property: impl Fn(&Drawn) -> T,
    ) {
        let seen: Vec<(usize, T)> = drawn.iter().map(|d| (d.glyphs, property(d))).collect();
        assert!(
            seen.len() == 3
                && seen.iter().all(|(glyphs, _)| *glyphs == SPAN.len())
                && seen[0].1 == seen[2].1
                && seen[0].1 != seen[1].1,
            "{what}: glyph runs (glyphs, {what}) {seen:?}, where bytes {SPAN:?} alone should differ"
        );
    }

    fn noto() -> [FamilyOwned; 1] {
        families(NOTO_VF_FAMILY)
    }

    #[test]
    fn a_spans_font_size_draws_its_text_alone_at_that_size() {
        let family = noto();
        let defaults = Attrs::new().family(&family).font_size(16.0);
        let drawn = drawn_with_span(defaults.clone(), defaults.font_size(24.0));
        only_the_span_changes("font size", &drawn, |d| d.size);
    }

    #[test]
    fn a_spans_colour_draws_its_text_alone_in_that_colour() {
        let family = noto();
        let defaults = Attrs::new()
            .family(&family)
            .color(peniko::color::palette::css::BLACK);
        let drawn = drawn_with_span(
            defaults.clone(),
            defaults.color(peniko::color::palette::css::RED),
        );
        only_the_span_changes("colour", &drawn, |d| d.colour);
    }

    #[test]
    fn a_spans_family_draws_its_text_alone_in_that_family() {
        let (noto, fira) = (noto(), families("Fira Sans"));
        let defaults = Attrs::new().family(&noto);
        let drawn = drawn_with_span(defaults.clone(), defaults.family(&fira));
        only_the_span_changes("font", &drawn, |d| d.font);
    }

    #[test]
    fn a_spans_weight_draws_its_text_alone_at_that_weight() {
        let family = noto();
        let defaults = Attrs::new().family(&family);
        let drawn = drawn_with_span(defaults.clone(), defaults.weight(parley::FontWeight::BOLD));
        only_the_span_changes("wght coordinates", &drawn, |d| d.coords.clone());
    }

    #[test]
    fn a_spans_style_draws_its_text_alone_in_that_style() {
        // The test font has no italic; fontique slants its upright face.
        let family = noto();
        let defaults = Attrs::new().family(&family);
        let drawn = drawn_with_span(
            defaults.clone(),
            defaults.font_style(parley::FontStyle::Italic),
        );
        only_the_span_changes("synthesised skew", &drawn, |d| d.skew);
    }

    #[test]
    fn a_spans_width_draws_its_text_alone_at_that_width() {
        let family = families(WDTH_FAMILY);
        let defaults = Attrs::new().family(&family);
        let drawn = drawn_with_span(
            defaults.clone(),
            defaults.font_width(parley::FontWidth::EXPANDED),
        );
        only_the_span_changes("wdth coordinates", &drawn, |d| d.coords.clone());
    }

    /// Each line's height in a layout of three lines, "one", "two" and "six", whose second line
    /// alone is in `span`.
    fn line_heights_with_second_line(span: impl Fn(Attrs) -> Attrs) -> Vec<f32> {
        register_fonts();
        let family = families("Fira Sans");
        let defaults = Attrs::new()
            .family(&family)
            .font_size(16.0)
            .line_height(LineHeightValue::Pt(20.0));
        let mut attrs = AttrsList::new(defaults.clone());
        attrs.add_span(4..7, span(defaults));
        let layout = TextLayout::new_with_text("one\ntwo\nsix", attrs, None);
        layout
            .layout
            .lines()
            .map(|line| line.metrics().block_max_coord - line.metrics().block_min_coord)
            .collect()
    }

    #[test]
    fn a_spans_line_height_sets_its_line_alone() {
        assert_eq!(
            line_heights_with_second_line(|a| a.line_height(LineHeightValue::Pt(40.0))),
            vec![20.0, 40.0, 20.0],
            "line heights with the second line at 40 px"
        );
    }

    /// Where each line of `text` in Fira Sans at 16 px, wrapped at 40 px, ends, with bytes
    /// `span` in `WordBreak::BreakAll`.
    fn line_ends_with_break_all(text: &str, span: std::ops::Range<usize>) -> Vec<usize> {
        register_fonts();
        let family = families("Fira Sans");
        let defaults = Attrs::new().family(&family).font_size(16.0);
        let mut attrs = AttrsList::new(defaults.clone());
        attrs.add_span(span, defaults.word_break(parley::WordBreak::BreakAll));
        let mut layout = TextLayout::new();
        layout.set_text_wrap_mode(TextWrapMode::Wrap);
        layout.set_text(text, attrs, None);
        layout.set_size(40.0, f32::MAX);
        (0..layout.visual_line_count())
            .map(|n| layout.visual_line_text_range(n).expect("a line").end)
            .collect()
    }

    #[test]
    fn a_spans_word_break_breaks_its_word_alone() {
        // Each word is wider than the 40 px wrap width.
        const WORDS: &str = "aaaaaaaa bbbbbbbb";
        let ends = line_ends_with_break_all(WORDS, 9..17);
        assert!(
            ends[0] == 9 && ends.len() > 2 && ends.iter().all(|&end| end >= 9),
            "line ends {ends:?}: the first word whole on one line, the second broken"
        );
    }

    /// Fira Sans Medium and nothing else: another test gives "Fira Sans" an italic and a bold.
    const LONE_FAMILY: &str = "Fira Sans Medium alone";

    fn register_lone_family() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            FONT_CONTEXT.lock().collection.register_fonts(
                FIRA_SANS.to_vec().into(),
                Some(parley::fontique::FontInfoOverride {
                    family_name: Some(LONE_FAMILY),
                    ..Default::default()
                }),
            );
        });
    }

    /// "I" in `family` at `size` with `style`, and its frame from tiny-skia, drawn at
    /// [`I_ORIGIN`].
    fn drawn_i(
        family: &str,
        size: f32,
        style: impl Fn(Attrs) -> Attrs,
    ) -> (TextLayout, peniko::ImageData) {
        register_lone_family();
        register_variable_fonts();
        let family = families(family);
        let attrs = style(Attrs::new().family(&family).font_size(size));
        let layout = TextLayout::new_with_text("I", AttrsList::new(attrs), None);
        let mut renderer = Renderer::TinySkia(
            floem_tiny_skia_renderer::TinySkiaRenderer::new_offscreen(
                120,
                120,
                1.0,
                crate::text::FontEmbolden::Fixed(0.0),
            )
            .expect("a renderer"),
        );
        renderer.begin(true);
        layout.draw(&mut renderer, I_ORIGIN);
        let frame = renderer.finish(|| {});
        let image = frame.captured().expect("a frame").image;
        (layout, image)
    }

    fn italic(attrs: Attrs) -> Attrs {
        attrs.font_style(parley::FontStyle::Italic)
    }

    // Black is more than 200 above medium, which is when a bold is synthesised.
    fn black(attrs: Attrs) -> Attrs {
        attrs.weight(parley::FontWeight::BLACK)
    }

    const I_ORIGIN: Point = Point::new(20.0, 20.0);

    fn alpha(image: &peniko::ImageData, x: u32, y: u32) -> u8 {
        image.data.data()[((y * image.width + x) * 4 + 3) as usize]
    }

    /// How far the drawn "I" leans to the right, in degrees: between the middle of its ink a
    /// quarter of the way down and three quarters of the way down.
    fn lean(image: &peniko::ImageData) -> f64 {
        let middle = |y: u32| {
            let (mut ink, mut moment) = (0.0, 0.0);
            for x in 0..image.width {
                let alpha = f64::from(alpha(image, x, y));
                ink += alpha;
                moment += alpha * f64::from(x);
            }
            (ink > 0.0).then_some(moment / ink)
        };
        let rows: Vec<u32> = (0..image.height).filter(|&y| middle(y).is_some()).collect();
        assert!(rows.len() > 20, "the I is drawn over rows {rows:?}");
        let (upper, lower) = (rows[rows.len() / 4], rows[rows.len() * 3 / 4]);
        let run = middle(upper).unwrap() - middle(lower).unwrap();
        run.atan2(f64::from(lower - upper)).to_degrees()
    }

    #[test]
    fn italic_text_in_a_font_without_an_italic_leans_right_by_the_synthesised_angle() {
        let (layout, image) = drawn_i(LONE_FAMILY, 40.0, italic);
        let line = layout.layout.lines().next().expect("a line");
        let run = line.runs().next().expect("a run");
        let angle = run.synthesis().skew().expect("a synthesised slant");
        let lean = lean(&image);
        assert!(
            angle > 0.0 && (lean - f64::from(angle)).abs() < 1.0,
            "an I slanted by {angle} degrees leans {lean} degrees to the right"
        );
    }

    /// The columns the selection of the whole of `layout` covers, drawn at [`I_ORIGIN`].
    fn selected(layout: &TextLayout) -> (f64, f64) {
        let mut selection = None;
        layout.selection_geometry_with_line_metrics(
            &layout.selection_from_byte_range(0, 1),
            |x0, _, x1, _| selection = Some((x0 + I_ORIGIN.x, x1 + I_ORIGIN.x)),
        );
        selection.expect("a selected line")
    }

    #[test]
    fn slanted_and_synthetic_bold_text_stays_inside_its_selection() {
        for (what, size, style) in [
            ("slanted", 40.0, italic as fn(Attrs) -> Attrs),
            ("slanted and bold", 72.0, |attrs| black(italic(attrs))),
        ] {
            let (layout, image) = drawn_i(LONE_FAMILY, size, style);
            let (left, right) = selected(&layout);
            let inked = |x: &u32| (0..image.height).any(|y| alpha(&image, *x, y) > 0);
            let first = (0..image.width).find(inked).expect("ink");
            let last = (0..image.width).rev().find(inked).expect("ink");
            assert!(
                f64::from(first) >= left.floor() && f64::from(last) < right.ceil(),
                "{what}: ink in columns {first} to {last}, selected from {left} to {right}"
            );
        }
    }

    /// How thick the stem of the drawn "I" is, in pixels: the most ink of any row.
    fn stem(image: &peniko::ImageData) -> f32 {
        (0..image.height)
            .map(|y| {
                (0..image.width)
                    .map(|x| f32::from(alpha(image, x, y)) / 255.0)
                    .sum()
            })
            .fold(0.0, f32::max)
    }

    #[test]
    fn bold_text_in_a_font_without_a_bold_is_thicker_and_takes_the_same_room() {
        let (regular, thin) = drawn_i(LONE_FAMILY, 40.0, |attrs| attrs);
        let (bold, thick) = drawn_i(LONE_FAMILY, 40.0, black);
        let grown = stem(&thick) - stem(&thin);
        // 1/32 of the size, as Skia adds.
        assert!((grown - 1.25).abs() < 0.05, "the stem grows by {grown}");
        assert_eq!(bold.size(), regular.size(), "the size of the text");
        let selected = |layout: &TextLayout| {
            let mut rect = None;
            layout.selection_geometry_with(
                &layout.selection_from_byte_range(0, 1),
                |x0, y0, x1, y1| rect = Some((x0, y0, x1, y1)),
            );
            rect.expect("a selected line")
        };
        assert_eq!(
            selected(&bold),
            selected(&regular),
            "its selection by carets"
        );
    }

    #[test]
    fn text_with_the_weight_it_asks_for_is_drawn_as_its_font_has_it() {
        fn bold(attrs: Attrs) -> Attrs {
            attrs.weight(parley::FontWeight::BOLD)
        }
        for (what, family, style) in [
            (
                "a font without a bold",
                LONE_FAMILY,
                (|attrs| attrs) as fn(Attrs) -> Attrs,
            ),
            ("a weight axis", NOTO_VF_FAMILY, bold),
        ] {
            let (layout, image) = drawn_i(family, 72.0, style);
            let line = layout.layout.lines().next().expect("a line");
            let run = line.runs().next().expect("a run");
            let glyph = run.clusters().next().expect("a cluster").glyphs().next();
            let bounds = TextLayout::glyph_outline_bounds(
                run.font(),
                run.font_size(),
                bytemuck::cast_slice(run.normalized_coords()),
                false,
                None,
                glyph.expect("a glyph").id as u16,
            )
            .expect("an outline");
            let (stem, outline) = (stem(&image), bounds.width());
            assert!(
                (stem - outline).abs() < 0.05,
                "{what}: a stem {stem} wide of an outline {outline} wide"
            );
        }
    }

    #[test]
    fn a_setting_takes_effect_on_text_that_is_set_already() {
        type Set = fn(&mut TextLayout);
        let settings: [(&str, Set); 3] = [
            ("overflow wrap", |layout| {
                layout.set_overflow_wrap(parley::style::OverflowWrap::BreakWord)
            }),
            ("wrap mode", |layout| {
                layout.set_text_wrap_mode(TextWrapMode::NoWrap)
            }),
            ("tab width", |layout| layout.set_tab_width(8)),
        ];
        let text = format!("some\twords {}", "x".repeat(60));
        let attrs = || {
            let mut attrs = AttrsList::new(Attrs::new().font_size(12.0));
            attrs.add_span(2..30, Attrs::new().font_size(20.0));
            attrs
        };
        let shown = |layout: &TextLayout| {
            let rows: Vec<_> = (0..layout.visual_line_count())
                .map(|row| layout.visual_line_text_range(row))
                .collect();
            let after_the_tab = layout.cursor_point(5, Affinity::Upstream);
            (rows, layout.size(), after_the_tab)
        };
        for (what, set) in settings {
            let mut without = TextLayout::new_with_text(&text, attrs(), None);
            without.set_size(100.0, f32::MAX);

            let mut before = TextLayout::new();
            set(&mut before);
            before.set_text(&text, attrs(), None);
            before.set_size(100.0, f32::MAX);
            assert_ne!(shown(&before), shown(&without), "{what} does something");

            let mut between = TextLayout::new_with_text(&text, attrs(), None);
            set(&mut between);
            between.set_size(100.0, f32::MAX);
            assert_eq!(shown(&between), shown(&before), "{what}, then the size");

            set(&mut without);
            assert_eq!(shown(&without), shown(&before), "{what}, last");
        }
    }

    #[test]
    fn the_letter_under_a_point_is_found_below_the_box_top() {
        for edge in [TextBoxEdge::LineBox, TextBoxEdge::Cap, TextBoxEdge::XHeight] {
            let attrs = Attrs::new().line_height(LineHeightValue::Normal(3.0));
            let mut layout = TextLayout::new_with_text("one\ntwo", AttrsList::new(attrs), None);
            layout.set_text_box_edge(edge);
            let row = layout.visual_line_metrics(1).expect("a second row");
            let point = Point::new(1.0, f64::from(row.top) + 1.0);
            assert_eq!(layout.letter_at(point), Some(4), "{edge:?}");
        }
    }
}
