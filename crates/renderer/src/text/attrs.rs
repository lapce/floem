use std::ops::Range;

use crate::text::TextBrush;
use crate::text::{FontStyle, FontWeight, FontWidth};
use fontique::GenericFamily;
use parley::style::{FontFamily, FontFamilyName, StyleProperty, WordBreak};
use peniko::Color;

pub use floem_style::LineHeightValue;

/// An owned font family identifier.
///
/// This is an owned equivalent of Parley's [`FontFamilyName`] that can be stored
/// and cloned independently of any layout context. It supports both named fonts
/// and the standard CSS generic families.
///
/// # Example
///
/// ```
/// use floem_renderer::text::FamilyOwned;
///
/// let families: Vec<FamilyOwned> = FamilyOwned::parse_list("'Fira Code', monospace").collect();
/// assert_eq!(families, vec![
///     FamilyOwned::Name("Fira Code".to_string()),
///     FamilyOwned::Monospace,
/// ]);
/// ```
///
/// [`FontFamilyName`]: parley::style::FontFamilyName
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum FamilyOwned {
    /// A named font family (e.g. `"Helvetica"`, `"Fira Code"`).
    Name(String),
    /// The generic serif family.
    Serif,
    /// The generic sans-serif family.
    SansSerif,
    /// The generic cursive family.
    Cursive,
    /// The generic fantasy family.
    Fantasy,
    /// The generic monospace family.
    Monospace,
    /// The platform's user interface font (`system-ui`).
    SystemUi,
    /// The platform's user interface serif font (`ui-serif`).
    UiSerif,
    /// The platform's user interface sans-serif font (`ui-sans-serif`).
    UiSansSerif,
    /// The platform's user interface monospace font (`ui-monospace`).
    UiMonospace,
    /// The platform's user interface font with rounded features (`ui-rounded`).
    UiRounded,
    /// Fonts designed to render emoji (`emoji`).
    Emoji,
    /// Fonts for mathematics (`math`).
    Math,
    /// The Chinese fangsong style (`fangsong`).
    FangSong,
}

/// The families text with none set draws in: the platform's user interface font, then its
/// sans-serif font where that finds nothing.
pub const DEFAULT_FAMILIES: &[FamilyOwned] = &[FamilyOwned::SystemUi, FamilyOwned::SansSerif];

impl FamilyOwned {
    /// Parses a CSS-style comma-separated font family list into an iterator of [`FamilyOwned`] values.
    ///
    /// Quoted names (single or double quotes) are treated as named families.
    /// Unquoted generic keywords (`serif`, `sans-serif`, `monospace`, `cursive`, `fantasy`)
    /// are mapped to their corresponding variants. All other unquoted names become
    /// [`FamilyOwned::Name`].
    ///
    /// # Example
    ///
    /// ```
    /// use floem_renderer::text::FamilyOwned;
    ///
    /// let families: Vec<_> = FamilyOwned::parse_list("Arial, sans-serif").collect();
    /// assert_eq!(families, vec![
    ///     FamilyOwned::Name("Arial".to_string()),
    ///     FamilyOwned::SansSerif,
    /// ]);
    /// ```
    pub fn parse_list(s: &str) -> impl Iterator<Item = FamilyOwned> + '_ + Clone {
        ParseList {
            source: s.as_bytes(),
            len: s.len(),
            pos: 0,
        }
    }

    /// Converts this owned family to a borrowed Parley [`FontFamilyName`].
    fn to_font_family_name(&self) -> FontFamilyName<'_> {
        match self {
            FamilyOwned::Name(name) => {
                FontFamilyName::Named(std::borrow::Cow::Borrowed(name.as_str()))
            }
            FamilyOwned::Serif => FontFamilyName::Generic(GenericFamily::Serif),
            FamilyOwned::SansSerif => FontFamilyName::Generic(GenericFamily::SansSerif),
            FamilyOwned::Cursive => FontFamilyName::Generic(GenericFamily::Cursive),
            FamilyOwned::Fantasy => FontFamilyName::Generic(GenericFamily::Fantasy),
            FamilyOwned::Monospace => FontFamilyName::Generic(GenericFamily::Monospace),
            FamilyOwned::SystemUi => FontFamilyName::Generic(GenericFamily::SystemUi),
            FamilyOwned::UiSerif => FontFamilyName::Generic(GenericFamily::UiSerif),
            FamilyOwned::UiSansSerif => FontFamilyName::Generic(GenericFamily::UiSansSerif),
            FamilyOwned::UiMonospace => FontFamilyName::Generic(GenericFamily::UiMonospace),
            FamilyOwned::UiRounded => FontFamilyName::Generic(GenericFamily::UiRounded),
            FamilyOwned::Emoji => FontFamilyName::Generic(GenericFamily::Emoji),
            FamilyOwned::Math => FontFamilyName::Generic(GenericFamily::Math),
            FamilyOwned::FangSong => FontFamilyName::Generic(GenericFamily::FangSong),
        }
    }

    /// Converts a slice of owned families into a Parley [`FontFamily`], the list a style takes.
    ///
    /// A single name holding a comma produces a [`FontFamily::Source`], which Parley parses as a
    /// list; any other single family produces [`FontFamily::Single`], so a quoted keyword such
    /// as `'system-ui'` stays a family name. Several families produce a [`FontFamily::List`]
    /// preserving the full fallback chain. An empty slice gives [`DEFAULT_FAMILIES`].
    pub fn to_font_family(families: &[FamilyOwned]) -> FontFamily<'_> {
        match families {
            [] => Self::to_font_family(DEFAULT_FAMILIES),
            [FamilyOwned::Name(name)] if name.contains(',') => {
                FontFamily::Source(std::borrow::Cow::Borrowed(name.as_str()))
            }
            [single] => FontFamily::Single(single.to_font_family_name()),
            multiple => {
                let list: Vec<FontFamilyName<'_>> =
                    multiple.iter().map(|f| f.to_font_family_name()).collect();
                FontFamily::List(std::borrow::Cow::Owned(list))
            }
        }
    }
}

/// Text styling attributes used to configure font properties, color, and layout.
///
/// `Attrs` uses a builder pattern where each setter consumes and returns `self`,
/// making it easy to chain calls. Unset fields (`None`) inherit from the layout
/// defaults when applied to a Parley builder.
///
/// # Defaults
///
/// | Property    | Default                           |
/// |-------------|-----------------------------------|
/// | font_size   | `16.0`                            |
/// | line_height | `LineHeightValue::Normal(1.0)`    |
/// | color       | `None` (inherits from context)    |
/// | family      | `None`: `system-ui, sans-serif`   |
/// | weight      | `None` (normal)                   |
/// | style       | `None` (normal)                   |
/// | font_width  | `None` (normal)                   |
/// | metadata    | `None`                            |
///
/// # Example
///
/// ```
/// use floem_renderer::text::{Attrs, FamilyOwned, FontWeight, LineHeightValue};
/// use peniko::Color;
///
/// let families = [FamilyOwned::Name("Inter".to_string()), FamilyOwned::SansSerif];
/// let attrs = Attrs::new()
///     .family(&families)
///     .font_size(14.0)
///     .weight(FontWeight::BOLD)
///     .color(Color::WHITE)
///     .line_height(LineHeightValue::Normal(1.4));
/// ```
#[derive(Clone, Debug)]
pub struct Attrs<'a> {
    /// Font size in pixels.
    pub font_size: f32,
    /// Line height mode — either a multiplier of `font_size` or an absolute point value.
    line_height: LineHeightValue,
    /// Text color, or `None` to inherit from the rendering context.
    color: Option<Color>,
    /// Ordered list of font families to try, or `None` for [`DEFAULT_FAMILIES`].
    family: Option<&'a [FamilyOwned]>,
    /// Font weight (e.g. normal, bold), or `None` for the default weight.
    weight: Option<FontWeight>,
    /// Font style (normal, italic, oblique), or `None` for normal.
    style: Option<FontStyle>,
    /// Font width / stretch (e.g. condensed, expanded), or `None` for normal.
    font_width: Option<FontWidth>,
    /// Word break strength used during wrapping, or `None` for Parley's default.
    word_break: Option<WordBreak>,
    /// Application-defined metadata carried through layout without interpretation.
    metadata: Option<usize>,
}

impl Default for Attrs<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> Attrs<'a> {
    /// Creates a new `Attrs` with default values (16px font, 1.0 line height multiplier).
    pub fn new() -> Self {
        Self {
            font_size: 16.0,
            line_height: LineHeightValue::Normal(1.0),
            color: None,
            family: None,
            weight: None,
            style: None,
            font_width: None,
            word_break: None,
            metadata: None,
        }
    }

    /// Sets the text color.
    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    /// Sets the font family list. Families are tried in order as fallbacks.
    pub fn family(mut self, family: &'a [FamilyOwned]) -> Self {
        self.family = Some(family);
        self
    }

    /// Sets the font width (stretch), e.g. condensed or expanded.
    pub fn font_width(mut self, stretch: FontWidth) -> Self {
        self.font_width = Some(stretch);
        self
    }

    /// Sets the font style (normal, italic, or oblique).
    pub fn font_style(mut self, font_style: FontStyle) -> Self {
        self.style = Some(font_style);
        self
    }

    /// Sets the font weight (e.g. [`FontWeight::BOLD`]).
    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = Some(weight);
        self
    }

    /// Sets the font weight from a raw numeric value (typically 100–900).
    pub fn raw_weight(mut self, weight: u16) -> Self {
        self.weight = Some(FontWeight::new(weight as f32));
        self
    }

    /// Sets the font size in pixels.
    pub fn font_size(mut self, font_size: f32) -> Self {
        self.font_size = font_size;
        self
    }

    /// Sets the word break strength used when text wrapping is enabled.
    pub fn word_break(mut self, word_break: WordBreak) -> Self {
        self.word_break = Some(word_break);
        self
    }

    /// Sets the line height. See [`LineHeightValue`] for the available modes.
    ///
    /// # Example
    ///
    /// ```
    /// use floem_renderer::text::{Attrs, LineHeightValue};
    ///
    /// // 1.5x the font size (e.g. 24px for a 16px font).
    /// let attrs = Attrs::new().line_height(LineHeightValue::Normal(1.5));
    ///
    /// // Fixed 20-point line height regardless of font size.
    /// let attrs = Attrs::new().line_height(LineHeightValue::Pt(20.0));
    /// ```
    pub fn line_height(mut self, line_height: LineHeightValue) -> Self {
        self.line_height = line_height;
        self
    }

    /// Sets an opaque metadata value that is carried through layout.
    ///
    /// This can be used to associate application-specific data (e.g. a span
    /// identifier) with a range of text.
    pub fn metadata(mut self, metadata: usize) -> Self {
        self.metadata = Some(metadata);
        self
    }

    /// Returns the text color, or `None` if unset.
    pub fn get_color(&self) -> Option<Color> {
        self.color
    }

    /// Returns the line height setting.
    pub fn get_line_height(&self) -> LineHeightValue {
        self.line_height
    }

    /// Returns the font family list, or `None` if unset.
    pub fn get_family(&self) -> Option<&'a [FamilyOwned]> {
        self.family
    }

    /// Returns the font weight, or `None` if unset.
    pub fn get_weight(&self) -> Option<FontWeight> {
        self.weight
    }

    /// Returns the font style, or `None` if unset.
    pub fn get_font_style(&self) -> Option<FontStyle> {
        self.style
    }

    /// Returns the font width (stretch), or `None` if unset.
    pub fn get_stretch(&self) -> Option<FontWidth> {
        self.font_width
    }

    /// Returns the word break strength, or `None` if unset.
    pub fn get_word_break(&self) -> Option<WordBreak> {
        self.word_break
    }

    /// Returns the metadata value, or `None` if unset.
    pub fn get_metadata(&self) -> Option<usize> {
        self.metadata
    }

    /// Computes the effective line height in pixels.
    ///
    /// For [`LineHeightValue::Normal`], this multiplies the font size by the factor.
    /// For [`LineHeightValue::Pt`], the point value is returned directly.
    pub fn effective_line_height(&self) -> f32 {
        match self.line_height {
            LineHeightValue::Normal(n) => self.font_size * n,
            LineHeightValue::Pt(n) => n,
        }
    }

    /// Pushes all set properties as defaults onto a Parley [`RangedBuilder`].
    ///
    /// Font size and line height are always pushed. Optional properties (color,
    /// family, weight, style, width) are only pushed when set.
    ///
    /// [`RangedBuilder`]: parley::RangedBuilder
    pub fn apply_defaults(&self, builder: &mut parley::RangedBuilder<'_, TextBrush>) {
        builder.push_default(StyleProperty::FontSize(self.font_size));
        builder.push_default(optical_size(&[opsz(self.font_size)]));
        let lh = self.effective_line_height();
        builder.push_default(StyleProperty::LineHeight(
            parley::style::LineHeight::Absolute(lh),
        ));
        if let Some(color) = self.color {
            builder.push_default(StyleProperty::Brush(TextBrush(color)));
        }
        let family = FamilyOwned::to_font_family(self.family.unwrap_or(DEFAULT_FAMILIES));
        builder.push_default(StyleProperty::FontFamily(family));
        if let Some(weight) = self.weight {
            builder.push_default(StyleProperty::FontWeight(weight));
        }
        if let Some(style) = self.style {
            builder.push_default(StyleProperty::FontStyle(style));
        }
        if let Some(width) = self.font_width {
            builder.push_default(StyleProperty::FontWidth(width));
        }
        if let Some(word_break) = self.word_break {
            builder.push_default(StyleProperty::WordBreak(word_break));
        }
    }

    /// Pushes style properties for a specific byte range onto a Parley [`RangedBuilder`].
    ///
    /// Only properties that differ from `defaults` are pushed, avoiding redundant
    /// work when a span shares most attributes with the base style.
    ///
    /// [`RangedBuilder`]: parley::RangedBuilder
    pub fn apply_range(
        &self,
        builder: &mut parley::RangedBuilder<'_, TextBrush>,
        range: Range<usize>,
        defaults: &Attrs<'_>,
    ) {
        if self.font_size != defaults.font_size {
            builder.push(StyleProperty::FontSize(self.font_size), range.clone());
            builder.push(optical_size(&[opsz(self.font_size)]), range.clone());
        }
        if self.effective_line_height() != defaults.effective_line_height() {
            let lh = self.effective_line_height();
            builder.push(
                StyleProperty::LineHeight(parley::style::LineHeight::Absolute(lh)),
                range.clone(),
            );
        }
        if let Some(color) = self.color {
            builder.push(StyleProperty::Brush(TextBrush(color)), range.clone());
        }
        if let Some(family) = self.family {
            let stack = FamilyOwned::to_font_family(family);
            builder.push(StyleProperty::FontFamily(stack), range.clone());
        }
        if let Some(weight) = self.weight {
            builder.push(StyleProperty::FontWeight(weight), range.clone());
        }
        if let Some(style) = self.style {
            builder.push(StyleProperty::FontStyle(style), range.clone());
        }
        if let Some(width) = self.font_width {
            builder.push(StyleProperty::FontWidth(width), range.clone());
        }
        if let Some(word_break) = self.word_break {
            builder.push(StyleProperty::WordBreak(word_break), range);
        }
    }
}

/// The `opsz` variation for text at `font_size` logical pixels, as CSS's `font-optical-sizing:
/// auto` sets it (CSS Fonts 4); a font clamps it to its axis, and one without the axis
/// ignores it.
fn opsz(font_size: f32) -> parley::style::FontVariation {
    parley::style::FontVariation {
        tag: parley::setting::Tag::new(b"opsz"),
        value: font_size,
    }
}

fn optical_size<'a>(
    variation: &'a [parley::style::FontVariation; 1],
) -> StyleProperty<'a, TextBrush> {
    StyleProperty::FontVariations(parley::style::FontVariations::List(variation.into()))
}

/// An owned version of [`Attrs`] that does not borrow the font family slice.
///
/// This is used internally by [`AttrsList`] to store attribute spans, since spans
/// need to own their data independently of the caller's lifetime.
///
/// # Example
///
/// ```
/// use floem_renderer::text::{Attrs, AttrsOwned, FamilyOwned, FontWeight};
///
/// let families = [FamilyOwned::Monospace];
/// let attrs = Attrs::new().family(&families).weight(FontWeight::BOLD);
/// let owned = AttrsOwned::new(attrs);
///
/// // Convert back to a borrowed Attrs for use with builders.
/// let borrowed = owned.as_attrs();
/// ```
#[derive(Clone, Debug)]
pub struct AttrsOwned {
    /// Font size in pixels.
    pub font_size: f32,
    /// Line height mode — either a multiplier of `font_size` or an absolute pixel value.
    line_height: LineHeightValue,
    /// Text color, or `None` to inherit from the rendering context.
    color: Option<Color>,
    /// Owned list of font families to try, or `None` for [`DEFAULT_FAMILIES`].
    family: Option<Vec<FamilyOwned>>,
    /// Font weight (e.g. normal, bold), or `None` for the default weight.
    weight: Option<FontWeight>,
    /// Font style (normal, italic, oblique), or `None` for normal.
    style: Option<FontStyle>,
    /// Font width / stretch (e.g. condensed, expanded), or `None` for normal.
    font_width: Option<FontWidth>,
    /// Word break strength used during wrapping, or `None` for Parley's default.
    word_break: Option<WordBreak>,
    /// Application-defined metadata carried through layout without interpretation.
    metadata: Option<usize>,
}

impl AttrsOwned {
    /// Creates an owned copy of the given [`Attrs`], cloning the font family slice if present.
    pub fn new(attrs: Attrs) -> Self {
        Self {
            font_size: attrs.font_size,
            line_height: attrs.line_height,
            color: attrs.color,
            family: attrs.family.map(|f| f.to_vec()),
            weight: attrs.weight,
            style: attrs.style,
            font_width: attrs.font_width,
            word_break: attrs.word_break,
            metadata: attrs.metadata,
        }
    }

    /// Returns a borrowed [`Attrs`] referencing this owned data.
    pub fn as_attrs(&self) -> Attrs<'_> {
        Attrs {
            font_size: self.font_size,
            line_height: self.line_height,
            color: self.color,
            family: self.family.as_deref(),
            weight: self.weight,
            style: self.style,
            font_width: self.font_width,
            word_break: self.word_break,
            metadata: self.metadata,
        }
    }
}

/// A list of text attributes with default styling and per-range overrides.
///
/// `AttrsList` pairs a set of default [`Attrs`] with zero or more byte-range spans
/// that override specific properties. When applied to a Parley builder via
/// [`apply_to_builder`](Self::apply_to_builder), the defaults are pushed first,
/// then each span is layered on top for its range.
///
/// # Example
///
/// ```
/// use floem_renderer::text::{Attrs, AttrsList, FontWeight};
/// use peniko::Color;
///
/// let mut attrs_list = AttrsList::new(Attrs::new().font_size(14.0));
///
/// // Make bytes 0..5 bold and red.
/// attrs_list.add_span(
///     0..5,
///     Attrs::new()
///         .font_size(14.0)
///         .weight(FontWeight::BOLD)
///         .color(Color::WHITE),
/// );
/// ```
#[derive(Clone, Debug)]
pub struct AttrsList {
    defaults: AttrsOwned,
    /// In order, none empty and none over another.
    spans: Vec<(Range<usize>, AttrsOwned)>,
}

impl PartialEq for AttrsList {
    fn eq(&self, _other: &Self) -> bool {
        // AttrsList comparison is expensive; use identity comparison or always false
        false
    }
}

impl AttrsList {
    /// Creates a new attribute list with the given default attributes and no spans.
    pub fn new(defaults: Attrs) -> Self {
        Self {
            defaults: AttrsOwned::new(defaults),
            spans: Vec::new(),
        }
    }

    /// Returns the default attributes.
    pub fn defaults(&self) -> Attrs<'_> {
        self.defaults.as_attrs()
    }

    /// Removes all attribute spans, keeping only the defaults.
    pub fn clear_spans(&mut self) {
        self.spans.clear();
    }

    /// Adds an attribute span for the given byte range.
    ///
    /// In `range` it takes the place of the spans that were added before. What they have outside of
    /// it stays. An empty range does nothing.
    pub fn add_span(&mut self, range: Range<usize>, attrs: Attrs) {
        if range.is_empty() {
            return;
        }
        let from = self
            .spans
            .partition_point(|(old, _)| old.end <= range.start);
        let to = self.spans.partition_point(|(old, _)| old.start < range.end);
        let part = |old: Option<&(Range<usize>, AttrsOwned)>, range: Range<usize>| {
            old.filter(|_| !range.is_empty())
                .map(|(_, attrs)| (range, attrs.clone()))
        };
        let over = &self.spans[from..to];
        let (first, last) = (over.first(), over.last());
        let before = part(first, first.map_or(0, |(old, _)| old.start)..range.start);
        let after = part(last, range.end..last.map_or(0, |(old, _)| old.end));
        let added = (range, AttrsOwned::new(attrs));
        let parts = before.into_iter().chain([added]).chain(after);
        self.spans.splice(from..to, parts);
    }

    /// Returns the attributes at the given byte index.
    ///
    /// If a span covers `index`, its attributes are returned. Otherwise the
    /// defaults are returned.
    pub fn get_span(&self, index: usize) -> Attrs<'_> {
        let at = self.spans.partition_point(|(range, _)| range.end <= index);
        match self.spans.get(at) {
            Some((range, attrs)) if range.contains(&index) => attrs.as_attrs(),
            _ => self.defaults.as_attrs(),
        }
    }

    /// Splits this attribute list at the given byte index.
    ///
    /// Returns a new `AttrsList` covering `[index..)` with span ranges shifted
    /// to start from zero. Spans that cross the split point are duplicated into
    /// both halves with their ranges adjusted accordingly. `self` is left
    /// containing only the `[..index)` portion.
    pub fn split_off(&mut self, index: usize) -> Self {
        let mut new_spans = Vec::new();
        let mut remaining = Vec::new();

        for (range, attrs) in self.spans.drain(..) {
            if range.start >= index {
                new_spans.push((range.start - index..range.end - index, attrs));
            } else if range.end > index {
                remaining.push((range.start..index, attrs.clone()));
                new_spans.push((0..range.end - index, attrs));
            } else {
                remaining.push((range, attrs));
            }
        }

        self.spans = remaining;

        AttrsList {
            defaults: self.defaults.clone(),
            spans: new_spans,
        }
    }

    /// Applies all defaults and spans to a Parley [`RangedBuilder`].
    ///
    /// This first pushes the default attributes, then layers each span on top
    /// for its byte range. Span properties that match the defaults are skipped
    /// to avoid redundant work.
    ///
    /// [`RangedBuilder`]: parley::RangedBuilder
    pub fn apply_to_builder(&self, builder: &mut parley::RangedBuilder<'_, TextBrush>) {
        let defaults = self.defaults.as_attrs();
        defaults.apply_defaults(builder);
        for (range, attrs) in &self.spans {
            attrs
                .as_attrs()
                .apply_range(builder, range.clone(), &defaults);
        }
    }

    /// Returns the spans as `(byte_range, attributes)` pairs, in the order of the text. None is over
    /// another.
    pub fn spans(&self) -> &[(Range<usize>, AttrsOwned)] {
        &self.spans
    }
}

/// A streaming parser for CSS-style comma-separated font family lists.
///
/// Created by [`FamilyOwned::parse_list`]. Walks the input bytes left-to-right,
/// yielding one [`FamilyOwned`] per entry. The parser handles:
///
/// - **Quoted names** (single `'` or double `"` quotes) — the content between
///   the quotes is trimmed and returned as [`FamilyOwned::Name`].
/// - **Unquoted generic keywords** (`serif`, `sans-serif`, `monospace`,
///   `cursive`, `fantasy`) — matched case-insensitively and mapped to the
///   corresponding enum variant.
/// - **Unquoted custom names** — everything up to the next comma, trimmed.
///
/// Leading/trailing whitespace and commas between entries are skipped.
#[derive(Clone)]
struct ParseList<'a> {
    /// The raw input bytes (must be valid UTF-8).
    source: &'a [u8],
    /// Cached `source.len()`.
    len: usize,
    /// Current read position in `source`.
    pos: usize,
}

impl Iterator for ParseList<'_> {
    type Item = FamilyOwned;

    /// Advances the parser and returns the next [`FamilyOwned`], or `None`
    /// when the input is exhausted.
    fn next(&mut self) -> Option<Self::Item> {
        let mut quote = None;
        let mut pos = self.pos;
        while pos < self.len && {
            let ch = self.source[pos];
            ch.is_ascii_whitespace() || ch == b','
        } {
            pos += 1;
        }
        self.pos = pos;
        if pos >= self.len {
            return None;
        }
        let first = self.source[pos];
        let mut start = pos;
        match first {
            b'"' | b'\'' => {
                quote = Some(first);
                pos += 1;
                start += 1;
            }
            _ => {}
        }
        if let Some(quote) = quote {
            while pos < self.len {
                if self.source[pos] == quote {
                    self.pos = pos + 1;
                    return Some(FamilyOwned::Name(
                        core::str::from_utf8(self.source.get(start..pos)?)
                            .ok()?
                            .trim()
                            .to_string(),
                    ));
                }
                pos += 1;
            }
            self.pos = pos;
            return Some(FamilyOwned::Name(
                core::str::from_utf8(self.source.get(start..pos)?)
                    .ok()?
                    .trim()
                    .to_string(),
            ));
        }
        let mut end = start;
        while pos < self.len {
            if self.source[pos] == b',' {
                pos += 1;
                break;
            }
            pos += 1;
            end += 1;
        }
        self.pos = pos;
        let name = core::str::from_utf8(self.source.get(start..end)?)
            .ok()?
            .trim();
        Some(match name.to_lowercase().as_str() {
            "serif" => FamilyOwned::Serif,
            "sans-serif" => FamilyOwned::SansSerif,
            "monospace" => FamilyOwned::Monospace,
            "cursive" => FamilyOwned::Cursive,
            "fantasy" => FamilyOwned::Fantasy,
            "system-ui" => FamilyOwned::SystemUi,
            "ui-serif" => FamilyOwned::UiSerif,
            "ui-sans-serif" => FamilyOwned::UiSansSerif,
            "ui-monospace" => FamilyOwned::UiMonospace,
            "ui-rounded" => FamilyOwned::UiRounded,
            "emoji" => FamilyOwned::Emoji,
            "math" => FamilyOwned::Math,
            "fangsong" => FamilyOwned::FangSong,
            _ => FamilyOwned::Name(name.to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ====================== Generic keywords and the default ======================

    #[test]
    fn each_generic_keyword_parses_to_its_fontique_generic() {
        for &generic in GenericFamily::all() {
            let keyword = generic.to_string();
            let parsed: Vec<_> = FamilyOwned::parse_list(&keyword).collect();
            assert_eq!(
                FamilyOwned::to_font_family(&parsed),
                FontFamily::Single(FontFamilyName::Generic(generic)),
                "{keyword}"
            );
        }
    }

    #[test]
    fn parse_list_maps_each_ui_generic_keyword() {
        let cases = [
            ("system-ui", FamilyOwned::SystemUi),
            ("ui-serif", FamilyOwned::UiSerif),
            ("ui-sans-serif", FamilyOwned::UiSansSerif),
            ("ui-monospace", FamilyOwned::UiMonospace),
            ("ui-rounded", FamilyOwned::UiRounded),
            ("emoji", FamilyOwned::Emoji),
            ("math", FamilyOwned::Math),
            ("fangsong", FamilyOwned::FangSong),
        ];
        for (keyword, family) in cases {
            let alone: Vec<_> = FamilyOwned::parse_list(keyword).collect();
            assert_eq!(alone, vec![family.clone()], "{keyword} alone");
            let list = format!("Inter, {keyword}, 'Fira Code', serif");
            let mixed: Vec<_> = FamilyOwned::parse_list(&list).collect();
            assert_eq!(
                mixed,
                vec![
                    FamilyOwned::Name("Inter".to_string()),
                    family.clone(),
                    FamilyOwned::Name("Fira Code".to_string()),
                    FamilyOwned::Serif,
                ],
                "{keyword} second in a list"
            );
            let last = format!("Inter, {keyword}");
            assert_eq!(
                FamilyOwned::parse_list(&last).last(),
                Some(family),
                "{keyword} last"
            );
        }
    }

    #[test]
    fn a_quoted_generic_keyword_is_a_family_name() {
        for source in ["'system-ui'", "\"system-ui\"", "Inter, 'system-ui'"] {
            assert_eq!(
                FamilyOwned::parse_list(source).last(),
                Some(FamilyOwned::Name("system-ui".to_string())),
                "{source}"
            );
        }
    }

    #[test]
    fn a_lone_family_name_stays_a_name_unless_it_holds_a_comma() {
        let quoted = [FamilyOwned::Name("system-ui".to_string())];
        assert_eq!(
            FamilyOwned::to_font_family(&quoted),
            FontFamily::Single(FontFamilyName::Named("system-ui".into()))
        );
        let list = [FamilyOwned::Name("Inter, serif".to_string())];
        assert!(matches!(
            FamilyOwned::to_font_family(&list),
            FontFamily::Source(_)
        ));
    }

    #[test]
    fn an_empty_family_list_is_the_default_list() {
        assert_eq!(
            DEFAULT_FAMILIES,
            &[FamilyOwned::SystemUi, FamilyOwned::SansSerif]
        );
        assert_eq!(
            FamilyOwned::to_font_family(&[]),
            FamilyOwned::to_font_family(DEFAULT_FAMILIES)
        );
    }

    const FIRA_SANS: &[u8] =
        include_bytes!("../../../../examples/webgpu/fonts/FiraSans-Medium.ttf");
    const DEJAVU_SERIF: &[u8] = include_bytes!("../../../../examples/webgpu/fonts/DejaVuSerif.ttf");

    /// The blob ids of the fonts each run of "Hi" uses, laid out with `attrs` in a font context
    /// whose `system-ui` is Fira Sans and `sans-serif` DejaVu Serif, with the two blob ids.
    fn run_fonts(attrs: Attrs<'_>) -> (Vec<u64>, u64, u64) {
        use fontique::Blob;
        use std::sync::Arc;
        let mut font_cx = parley::FontContext::new();
        let fira = Blob::new(Arc::new(FIRA_SANS.to_vec()));
        let dejavu = Blob::new(Arc::new(DEJAVU_SERIF.to_vec()));
        let fira_family = font_cx.collection.register_fonts(fira.clone(), None)[0].0;
        let dejavu_family = font_cx.collection.register_fonts(dejavu.clone(), None)[0].0;
        font_cx
            .collection
            .set_generic_families(GenericFamily::SystemUi, [fira_family].into_iter());
        font_cx
            .collection
            .set_generic_families(GenericFamily::SansSerif, [dejavu_family].into_iter());
        let mut layout_cx = parley::LayoutContext::<TextBrush>::new();
        let mut builder = layout_cx.ranged_builder(&mut font_cx, "Hi", 1.0, true);
        attrs.apply_defaults(&mut builder);
        let mut layout = builder.build("Hi");
        layout.break_all_lines(None);
        let mut ids = Vec::new();
        for line in layout.lines() {
            for item in line.items() {
                if let parley::PositionedLayoutItem::GlyphRun(run) = item {
                    ids.push(run.run().font().data.id());
                }
            }
        }
        (ids, fira.id(), dejavu.id())
    }

    #[test]
    fn text_with_no_family_or_an_empty_list_uses_system_ui() {
        let (no_family, fira, dejavu) = run_fonts(Attrs::new());
        assert!(fira != dejavu);
        assert_eq!(no_family, vec![fira], "no family set");
        let (empty, fira, _) = run_fonts(Attrs::new().family(&[]));
        assert_eq!(empty, vec![fira], "an empty family list");
    }

    #[test]
    fn text_with_a_family_set_uses_it() {
        let families = [FamilyOwned::Name("DejaVu Serif".to_string())];
        let (named, _, dejavu) = run_fonts(Attrs::new().family(&families));
        assert_eq!(named, vec![dejavu]);
    }

    // ========================== FamilyOwned ==========================

    #[test]
    fn parse_list_named_and_generic() {
        let families: Vec<_> = FamilyOwned::parse_list("Arial, sans-serif").collect();
        assert_eq!(
            families,
            vec![
                FamilyOwned::Name("Arial".to_string()),
                FamilyOwned::SansSerif,
            ]
        );
    }

    #[test]
    fn parse_list_quoted_names() {
        let families: Vec<_> =
            FamilyOwned::parse_list("'Fira Code', \"Noto Sans\", monospace").collect();
        assert_eq!(
            families,
            vec![
                FamilyOwned::Name("Fira Code".to_string()),
                FamilyOwned::Name("Noto Sans".to_string()),
                FamilyOwned::Monospace,
            ]
        );
    }

    #[test]
    fn parse_list_all_generics() {
        let families: Vec<_> =
            FamilyOwned::parse_list("serif, sans-serif, monospace, cursive, fantasy").collect();
        assert_eq!(
            families,
            vec![
                FamilyOwned::Serif,
                FamilyOwned::SansSerif,
                FamilyOwned::Monospace,
                FamilyOwned::Cursive,
                FamilyOwned::Fantasy,
            ]
        );
    }

    #[test]
    fn parse_list_case_insensitive() {
        let families: Vec<_> = FamilyOwned::parse_list("SERIF, Sans-Serif").collect();
        assert_eq!(families, vec![FamilyOwned::Serif, FamilyOwned::SansSerif]);
    }

    #[test]
    fn parse_list_empty() {
        let families: Vec<_> = FamilyOwned::parse_list("").collect();
        assert!(families.is_empty());
    }

    #[test]
    fn parse_list_whitespace_only() {
        let families: Vec<_> = FamilyOwned::parse_list("  , , ").collect();
        assert!(families.is_empty());
    }

    #[test]
    fn to_font_family_single_generic() {
        let families = vec![FamilyOwned::Monospace];
        let stack = FamilyOwned::to_font_family(&families);
        assert!(matches!(stack, FontFamily::Single(_)));
    }

    #[test]
    fn to_font_family_multi_family_uses_list() {
        let families = vec![
            FamilyOwned::Name("Inter".to_string()),
            FamilyOwned::Monospace,
            FamilyOwned::SansSerif,
        ];
        let stack = FamilyOwned::to_font_family(&families);
        match stack {
            FontFamily::List(list) => {
                assert_eq!(list.len(), 3, "all families should be preserved");
                assert!(matches!(list[0], FontFamilyName::Named(_)));
                assert!(matches!(
                    list[1],
                    FontFamilyName::Generic(GenericFamily::Monospace)
                ));
                assert!(matches!(
                    list[2],
                    FontFamilyName::Generic(GenericFamily::SansSerif)
                ));
            }
            other => panic!("expected FontFamily::List, got {other:?}"),
        }
    }

    #[test]
    fn to_font_family_two_named_families() {
        let families = vec![
            FamilyOwned::Name("Fira Code".to_string()),
            FamilyOwned::Name("Cascadia Code".to_string()),
        ];
        let stack = FamilyOwned::to_font_family(&families);
        assert!(
            matches!(stack, FontFamily::List(_)),
            "two families should produce List"
        );
    }

    // ========================== Attrs ==========================

    #[test]
    fn attrs_defaults() {
        let a = Attrs::new();
        assert_eq!(a.font_size, 16.0);
        assert_eq!(a.get_line_height(), LineHeightValue::Normal(1.0));
        assert_eq!(a.get_color(), None);
        assert_eq!(a.get_family(), None);
        assert_eq!(a.get_weight(), None);
        assert_eq!(a.get_font_style(), None);
        assert_eq!(a.get_stretch(), None);
        assert_eq!(a.get_metadata(), None);
    }

    #[test]
    fn attrs_builder_chain() {
        let families = [FamilyOwned::Monospace];
        let a = Attrs::new()
            .font_size(20.0)
            .color(Color::WHITE)
            .family(&families)
            .weight(FontWeight::BOLD)
            .font_style(FontStyle::Italic)
            .font_width(FontWidth::CONDENSED)
            .line_height(LineHeightValue::Pt(24.0))
            .metadata(42);

        assert_eq!(a.font_size, 20.0);
        assert_eq!(a.get_color(), Some(Color::WHITE));
        assert_eq!(a.get_family(), Some(families.as_slice()));
        assert_eq!(a.get_weight(), Some(FontWeight::BOLD));
        assert_eq!(a.get_font_style(), Some(FontStyle::Italic));
        assert_eq!(a.get_stretch(), Some(FontWidth::CONDENSED));
        assert_eq!(a.get_line_height(), LineHeightValue::Pt(24.0));
        assert_eq!(a.get_metadata(), Some(42));
    }

    #[test]
    fn attrs_raw_weight() {
        let a = Attrs::new().raw_weight(700);
        assert_eq!(a.get_weight(), Some(FontWeight::new(700.0)));
    }

    #[test]
    fn effective_line_height_normal_multiplier() {
        let a = Attrs::new()
            .font_size(20.0)
            .line_height(LineHeightValue::Normal(1.5));
        assert!((a.effective_line_height() - 30.0).abs() < f32::EPSILON);
    }

    #[test]
    fn effective_line_height_px_absolute() {
        let a = Attrs::new()
            .font_size(20.0)
            .line_height(LineHeightValue::Pt(24.0));
        assert!((a.effective_line_height() - 24.0).abs() < f32::EPSILON);
    }

    #[test]
    fn effective_line_height_default() {
        // Default: Normal(1.0), font_size 16.0 → 16.0.
        let a = Attrs::new();
        assert!((a.effective_line_height() - 16.0).abs() < f32::EPSILON);
    }

    // ========================== AttrsOwned ==========================

    #[test]
    fn attrs_owned_roundtrip() {
        let families = [
            FamilyOwned::Name("Inter".to_string()),
            FamilyOwned::SansSerif,
        ];
        let a = Attrs::new()
            .font_size(18.0)
            .family(&families)
            .weight(FontWeight::BOLD)
            .color(Color::WHITE)
            .metadata(7);

        let owned = AttrsOwned::new(a);
        let back = owned.as_attrs();

        assert_eq!(back.font_size, 18.0);
        assert_eq!(back.get_weight(), Some(FontWeight::BOLD));
        assert_eq!(back.get_color(), Some(Color::WHITE));
        assert_eq!(back.get_metadata(), Some(7));
        // Family should be preserved.
        let fam = back.get_family().unwrap();
        assert_eq!(fam.len(), 2);
        assert_eq!(fam[0], FamilyOwned::Name("Inter".to_string()));
        assert_eq!(fam[1], FamilyOwned::SansSerif);
    }

    #[test]
    fn attrs_owned_no_family() {
        let a = Attrs::new();
        let owned = AttrsOwned::new(a);
        assert_eq!(owned.as_attrs().get_family(), None);
    }

    // ========================== AttrsList ==========================

    #[test]
    fn attrs_list_new_has_no_spans() {
        let list = AttrsList::new(Attrs::new().font_size(14.0));
        assert_eq!(list.defaults().font_size, 14.0);
        assert!(list.spans().is_empty());
    }

    #[test]
    fn attrs_list_add_span_and_get() {
        let mut list = AttrsList::new(Attrs::new().font_size(14.0));
        list.add_span(5..10, Attrs::new().font_size(20.0).weight(FontWeight::BOLD));

        // Inside span.
        let at7 = list.get_span(7);
        assert_eq!(at7.font_size, 20.0);
        assert_eq!(at7.get_weight(), Some(FontWeight::BOLD));

        // Outside span — returns defaults.
        let at0 = list.get_span(0);
        assert_eq!(at0.font_size, 14.0);
        assert_eq!(at0.get_weight(), None);

        // At span boundary (end is exclusive).
        let at10 = list.get_span(10);
        assert_eq!(at10.font_size, 14.0);
    }

    /// The list's spans, by range and font size.
    fn sizes(list: &AttrsList) -> Vec<(Range<usize>, f32)> {
        let spans = list.spans().iter();
        spans
            .map(|(range, attrs)| (range.clone(), attrs.font_size))
            .collect()
    }

    #[test]
    fn a_span_takes_its_range_from_the_older_ones_and_leaves_them_the_rest() {
        for (what, range, expected) in [
            (
                "inside",
                4..6,
                &[(2..4, 1.0), (4..6, 9.0), (6..8, 1.0), (10..14, 2.0)][..],
            ),
            (
                "over the start",
                0..4,
                &[(0..4, 9.0), (4..8, 1.0), (10..14, 2.0)],
            ),
            (
                "over the end",
                6..9,
                &[(2..6, 1.0), (6..9, 9.0), (10..14, 2.0)],
            ),
            (
                "over parts of two",
                6..12,
                &[(2..6, 1.0), (6..12, 9.0), (12..14, 2.0)],
            ),
            ("over both", 0..20, &[(0..20, 9.0)]),
            ("the same range", 2..8, &[(2..8, 9.0), (10..14, 2.0)]),
            (
                "between",
                8..10,
                &[(2..8, 1.0), (8..10, 9.0), (10..14, 2.0)],
            ),
            ("before", 0..1, &[(0..1, 9.0), (2..8, 1.0), (10..14, 2.0)]),
            ("empty", 5..5, &[(2..8, 1.0), (10..14, 2.0)]),
        ] {
            let mut list = AttrsList::new(Attrs::new());
            list.add_span(10..14, Attrs::new().font_size(2.0));
            list.add_span(2..8, Attrs::new().font_size(1.0));
            list.add_span(range, Attrs::new().font_size(9.0));
            assert_eq!(sizes(&list), expected, "{what}");
        }
    }

    #[test]
    fn each_index_has_the_attributes_that_were_given_to_it_last() {
        const LEN: usize = 40;
        let mut seed = 7_u32;
        let mut next = |below: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % below
        };
        for _ in 0..200 {
            let mut list = AttrsList::new(Attrs::new().font_size(0.0));
            let mut given = [0.0; LEN];
            for size in 1..12 {
                let start = next(LEN);
                let end = start + next(LEN - start + 1);
                list.add_span(start..end, Attrs::new().font_size(size as f32));
                given[start..end].fill(size as f32);
                let got: Vec<_> = (0..LEN).map(|at| list.get_span(at).font_size).collect();
                assert_eq!(got, given, "{:?}", sizes(&list));
            }
            let spans = list.spans();
            assert!(spans.iter().all(|(range, _)| !range.is_empty()));
            assert!(spans.windows(2).all(|two| two[0].0.end <= two[1].0.start));
        }
    }

    #[test]
    fn attrs_list_clear_spans() {
        let mut list = AttrsList::new(Attrs::new());
        list.add_span(0..5, Attrs::new().font_size(20.0));
        list.add_span(5..10, Attrs::new().font_size(30.0));
        assert_eq!(list.spans().len(), 2);

        list.clear_spans();
        assert!(list.spans().is_empty());
        // Defaults preserved.
        assert_eq!(list.defaults().font_size, 16.0);
    }

    #[test]
    fn attrs_list_split_off_basic() {
        let mut list = AttrsList::new(Attrs::new().font_size(14.0));
        list.add_span(2..4, Attrs::new().font_size(20.0));
        list.add_span(6..8, Attrs::new().font_size(30.0));

        let right = list.split_off(5);

        // Left: only 2..4 remains (entirely before split point).
        assert_eq!(list.spans().len(), 1);
        assert_eq!(list.spans()[0].0, 2..4);

        // Right: 6..8 shifted to 1..3.
        assert_eq!(right.spans().len(), 1);
        assert_eq!(right.spans()[0].0, 1..3);
    }

    #[test]
    fn attrs_list_split_off_crossing_span() {
        let mut list = AttrsList::new(Attrs::new());
        list.add_span(3..7, Attrs::new().font_size(20.0));

        let right = list.split_off(5);

        // Left: 3..5 (truncated at split).
        assert_eq!(list.spans().len(), 1);
        assert_eq!(list.spans()[0].0, 3..5);

        // Right: 0..2 (crossing span starts at 0 in new list).
        assert_eq!(right.spans().len(), 1);
        assert_eq!(right.spans()[0].0, 0..2);
        assert_eq!(right.spans()[0].1.font_size, 20.0);
    }

    #[test]
    fn attrs_list_split_off_empty() {
        let mut list = AttrsList::new(Attrs::new().font_size(14.0));
        let right = list.split_off(0);
        assert!(list.spans().is_empty());
        assert!(right.spans().is_empty());
        assert_eq!(right.defaults().font_size, 14.0);
    }
}
