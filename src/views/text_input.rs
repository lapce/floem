#![deny(missing_docs)]
use crate::event::KeyEvent;
use crate::style::PropExtractorExt;
use crate::{
    Clipboard, ViewId, WindowState, custom_event,
    event::{EventPropagation, FocusEvent, ImeEvent, Phase, RouteKind},
    prop_extractor,
    reactive::RwSignal,
    style::{
        FontFamily, FontProps, FontStyle, FontWeight, SelectionStyle, Style, StyleClass,
        TextAlignProp, TextBoxEdgeProp, TextCenterEdgeProp, TextColor,
    },
    style_class,
    timer::Timer,
    view::LayoutNodeCx,
};
use floem_reactive::{Effect, SignalGet, SignalTrack, SignalUpdate, SignalWith};

use floem_renderer::Renderer;
use taffy::Dimension;
use ui_events::keyboard::{Key, KeyState, KeyboardEvent, Modifiers, NamedKey};
use ui_events::pointer::{PointerButton, PointerButtonEvent, PointerEvent};
use unicode_segmentation::UnicodeSegmentation;

use crate::{peniko::color::palette, view::View};

use std::{any::Any, ops::Range};

use crate::app::headless::now_here;
use crate::platform::{Duration, Instant};
#[derive(Clone)]
/// An IME preedit
pub struct Preedit {
    /// preedit string
    pub text: String,
    /// where the cursor is for the preedit
    pub cursor: Option<(usize, usize)>,
    /// the offset
    pub offset: usize,
}

use crate::{
    style::TextOverflow,
    text::{Affinity, Attrs, AttrsList, FamilyOwned, TextLayoutState, TextSelection},
};

use peniko::Brush;
use peniko::kurbo::{Point, Rect, Size};
use std::{cell::RefCell, rc::Rc};

use crate::{
    context::{EventCx, UpdateCx},
    event::Event,
};

use super::Decorators;

style_class!(
    /// The style class that is applied to all `TextInput` views.
    pub TextInputClass
);
style_class!(
    /// The style class that is applied to the placeholder `TextInput` text.
    pub PlaceholderTextClass
);

prop_extractor! {
    Extractor {
        color: TextColor,
        text_align: TextAlignProp,
        text_box_edge: TextBoxEdgeProp,
        text_center_edge: TextCenterEdgeProp,
    }
}

prop_extractor! {
    PlaceholderStyle {
        pub color: TextColor,
        //TODO: pub font_size: FontSize,
        pub font_weight: FontWeight,
        pub font_style: FontStyle,
        pub font_family: FontFamily,
        pub text_align: TextAlignProp,
    }
}

/// Holds text buffer of InputText view.
struct BufferState {
    buffer: RwSignal<String>,
    last_buffer: String,
}

impl BufferState {
    fn update(&mut self, update: impl FnOnce(&mut String)) {
        self.buffer.update(|s| {
            let last = s.clone();
            update(s);
            self.last_buffer = last;
        });
    }

    fn get_untracked(&self) -> String {
        self.buffer.get_untracked()
    }

    fn with_untracked<T>(&self, f: impl FnOnce(&String) -> T) -> T {
        self.buffer.with_untracked(f)
    }
}

/// Add action that will run on `Enter` key press.
///
/// Useful for submitting forms using a keyboard.
/// ```
/// # use floem::views::{Decorators, TextInput, TextInputEnter};
/// # use floem_reactive::RwSignal;
/// # use floem_reactive::SignalGet;
/// let form = RwSignal::new(String::new());
/// TextInput::new(form)
///     .placeholder("fill the form")
///     .on_event_stop(TextInputEnter::listener(), move |_, _| {
///         let _ = format!("Form {} submitted!", form.get_untracked());
///     });
/// ```
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TextInputEnter;

custom_event!(TextInputEnter);

/// Text Input View.
pub struct TextInput {
    id: ViewId,
    buffer: BufferState,
    /// Optional text shown when the text input buffer is empty.
    placeholder_text: Option<String>,
    placeholder_style: PlaceholderStyle,
    selection_style: SelectionStyle,
    preedit: Option<Preedit>,
    // Index of where are we in the main buffer, in bytes.
    cursor_glyph_idx: usize,
    // This can be retrieved from the glyph, but we store it for efficiency.
    cursor_x: f64,
    /// Layout data containing text layouts and overflow handling logic
    layout_data: Rc<RefCell<TextLayoutState>>,
    /// Horizontal scroll offset for text that overflows the visible area
    scroll_offset: f64,
    selection: Option<TextSelection>,
    style: Extractor,
    font: FontProps,
    cursor_width: f64, // TODO: make this configurable
    is_focused: bool,
    last_pointer_down: Point,
    last_cursor_action_on: Instant,
    last_ime_cursor_area: Option<(Point, Size)>,
    text_node: Option<taffy::NodeId>,
    layout_node: Option<taffy::NodeId>,
    cursor_blink_timer: Option<Timer>,
}

/// Type of cursor movement in navigation.
#[derive(Clone, Copy, Debug)]
pub enum Movement {
    /// Move by a glyph.
    Glyph,
    /// Move by a word.
    Word,
    /// Move by a line.
    Line,
}

/// Type of text direction in the file.
#[derive(Clone, Copy, Debug)]
pub enum TextDirection {
    /// Text direction from left to right.
    Left,
    /// Text direction from right to left.
    Right,
}

/// Creates a [TextInput] view. This can be used for basic text input.
/// ### Examples
/// ```rust
/// # use floem::prelude::*;
/// # use floem::prelude::palette::css;
/// # use floem::text::FontWeight;
/// # use floem::style::SelectionCornerRadius;
/// # use floem::views::TextInput;
/// // Create empty `String` as a text buffer in the read-write signal
/// let text = RwSignal::new(String::new());
/// // Create simple text imput from it
/// let simple = TextInput::new(text)
///     // Optional placeholder text
///     .placeholder("Placeholder text")
///     // Width of the text widget
///     .style(|s| s
///         .width(250.)
///         // Enable keyboard navigation on the widget
///         .focusable()
///      );
///
/// // Stylized text example:
/// let stylized = TextInput::new(text)
///     .placeholder("Placeholder text")
///     .style(|s| s
///         .border(1.5)
///         .width(250.0)
///         .background(css::LIGHT_GRAY)
///         .border_radius(15.0)
///         .border_color(css::DIM_GRAY)
///         .padding(10.0)
///         // Styles applied on widget pointer hover.
///         .hover(|s| s.background(css::LIGHT_GRAY.multiply_alpha(0.5)).border_color(css::DARK_GRAY))
///         .set(SelectionCornerRadius, 4.0)
///         // Styles applied when widget holds the focus.
///         .focus(|s| s
///             .border_color(css::SKY_BLUE)
///             // Styles applied on widget pointer hover when focused.
///             .hover(|s| s.border_color(css::SKY_BLUE))
///         )
///         // Apply class and override some of its styles.
///         .class(PlaceholderTextClass, |s| s
///             .color(css::SKY_BLUE)
///             .font_style(floem::text::FontStyle::Italic)
///             .font_weight(FontWeight::BOLD)
///         )
///         .font_family("monospace".to_owned())
///         .focusable()
///     );
/// ```
/// ### Reactivity
/// The view is reactive and will track updates on buffer signal.
/// ### Info
/// For more advanced editing see [TextEditor](super::text_editor::TextEditor).
#[deprecated(since = "0.3.0", note = "use `TextInput::new(buffer)` instead")]
#[cfg_attr(debug_assertions, track_caller)]
pub fn text_input(buffer: RwSignal<String>) -> TextInput {
    TextInput::new(buffer)
}

pub(crate) enum TextCommand {
    SelectAll,
    Copy,
    Paste,
    Cut,
    None,
}
use ui_events::keyboard::Code;

impl From<&KeyboardEvent> for TextCommand {
    fn from(event: &KeyboardEvent) -> Self {
        #[cfg(target_os = "macos")]
        match (event.modifiers, event.code) {
            (Modifiers::META, Code::KeyA) => Self::SelectAll,
            (Modifiers::META, Code::KeyC) => Self::Copy,
            (Modifiers::META, Code::KeyX) => Self::Cut,
            (Modifiers::META, Code::KeyV) => Self::Paste,
            _ => Self::None,
        }
        #[cfg(not(target_os = "macos"))]
        match (event.modifiers, event.code) {
            (Modifiers::CONTROL, Code::KeyA) => Self::SelectAll,
            (Modifiers::CONTROL, Code::KeyC) => Self::Copy,
            (Modifiers::CONTROL, Code::KeyX) => Self::Cut,
            (Modifiers::CONTROL, Code::KeyV) => Self::Paste,
            _ => Self::None,
        }
    }
}

/// Determines if motion should be word based.
fn get_word_based_motion(event: &KeyboardEvent) -> Option<Movement> {
    #[cfg(not(target_os = "macos"))]
    return event
        .modifiers
        .contains(Modifiers::CONTROL)
        .then_some(Movement::Word);

    #[cfg(target_os = "macos")]
    return event
        .modifiers
        .contains(Modifiers::ALT)
        .then_some(Movement::Word)
        .or(event
            .modifiers
            .contains(Modifiers::META)
            .then_some(Movement::Line));
}

const CURSOR_BLINK_INTERVAL_MS: u64 = 500;

impl TextInput {
    /// Creates a [TextInput] view. This can be used for basic text input.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new(buffer: RwSignal<String>) -> Self {
        let id = ViewId::new();

        Effect::new(move |_| {
            buffer.track();
            id.update_state(());
        });

        let mut text_input = Self {
            id,
            cursor_glyph_idx: 0,
            placeholder_text: None,
            placeholder_style: Default::default(),
            selection_style: Default::default(),
            preedit: None,
            buffer: BufferState {
                buffer,
                last_buffer: buffer.get_untracked(),
            },
            layout_data: Rc::new(RefCell::new(TextLayoutState::new(Some(id)))),
            style: Default::default(),
            font: FontProps::default(),
            cursor_x: 0.0,
            selection: None,
            scroll_offset: 0.0,
            cursor_width: 1.5,
            is_focused: false,
            last_pointer_down: Point::ZERO,
            last_cursor_action_on: now_here(),
            last_ime_cursor_area: None,
            text_node: None,
            layout_node: None,
            cursor_blink_timer: None,
        };

        text_input.update_text_layout();
        text_input.set_taffy_layout();
        text_input.class(TextInputClass)
    }

    /// Add placeholder text visible when buffer is empty.
    /// ```
    /// # use floem::views::TextInput;
    /// # use floem_reactive::RwSignal;
    /// let text = RwSignal::new(String::new());
    /// let simple = TextInput::new(text)
    ///     // Optional placeholder text
    ///     .placeholder("Placeholder text");
    /// ```
    /// ### Reactivity
    /// This method is not reactive.
    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder_text = Some(text.into());
        self
    }

    #[deprecated(
        since = "0.3.0",
        note = "use `on_event_stop(TextInputEnter::listener())` directly"
    )]
    /// Add an event listener to run when the enter key is pressed.
    pub fn on_enter(self, action: impl Fn() + 'static) -> Self {
        self.on_event_stop(TextInputEnter::listener(), move |_, _| action())
    }

    fn set_taffy_layout(&mut self) {
        let taffy_node = self.id.taffy_node();
        let taffy = self.id.taffy();
        let mut taffy = taffy.borrow_mut();
        let text_node = taffy
            .new_leaf(taffy::Style {
                min_size: taffy::Size {
                    width: taffy::LengthPercentageAuto::length(0.),
                    height: taffy::LengthPercentageAuto::auto(),
                },
                size: taffy::Size {
                    width: Dimension::percent(1.0),
                    height: Dimension::percent(1.0),
                },
                display: taffy::Display::Block,
                ..taffy::Style::DEFAULT
            })
            .unwrap();

        let layout_fn = TextLayoutState::create_taffy_layout_fn(self.layout_data.clone());
        let finalize_fn = TextLayoutState::create_finalize_fn(self.layout_data.clone());

        self.text_node = Some(text_node);
        self.layout_node = Some(taffy_node);

        taffy
            .set_node_context(
                text_node,
                Some(LayoutNodeCx::Custom {
                    measure: layout_fn,
                    finalize: Some(finalize_fn),
                    baseline: None,
                }),
            )
            .unwrap();
        taffy.set_children(taffy_node, &[text_node]).unwrap();
    }
}

impl TextInput {
    fn mark_text_measure_dirty(&self) {
        if let Some(text_node) = self.text_node {
            let _ = self.id.taffy().borrow_mut().mark_dirty(text_node);
        }
        let _ = self.id.mark_view_layout_dirty();
    }

    fn move_cursor(&mut self, move_kind: Movement, direction: TextDirection) -> bool {
        match (move_kind, direction) {
            (Movement::Glyph, TextDirection::Left) => {
                let untracked_buffer = self.buffer.get_untracked();
                let mut grapheme_iter = untracked_buffer[..self.cursor_glyph_idx].graphemes(true);
                match grapheme_iter.next_back() {
                    None => false,
                    Some(prev_character) => {
                        self.cursor_glyph_idx -= prev_character.len();
                        true
                    }
                }
            }
            (Movement::Glyph, TextDirection::Right) => {
                let untracked_buffer = self.buffer.get_untracked();
                let mut grapheme_iter = untracked_buffer[self.cursor_glyph_idx..].graphemes(true);
                match grapheme_iter.next() {
                    None => false,
                    Some(next_character) => {
                        self.cursor_glyph_idx += next_character.len();
                        true
                    }
                }
            }
            (Movement::Line, TextDirection::Right) => {
                if self.cursor_glyph_idx < self.buffer.with_untracked(|buff| buff.len()) {
                    self.cursor_glyph_idx = self.buffer.with_untracked(|buff| buff.len());
                    return true;
                }
                false
            }
            (Movement::Line, TextDirection::Left) => {
                if self.cursor_glyph_idx > 0 {
                    self.cursor_glyph_idx = 0;
                    return true;
                }
                false
            }
            (Movement::Word, TextDirection::Right) => self.buffer.with_untracked(|buff| {
                for (idx, word) in buff.unicode_word_indices() {
                    let word_end_idx = idx + word.len();
                    if word_end_idx > self.cursor_glyph_idx {
                        self.cursor_glyph_idx = word_end_idx;
                        return true;
                    }
                }
                false
            }),
            (Movement::Word, TextDirection::Left) if self.cursor_glyph_idx > 0 => {
                self.buffer.with_untracked(|buff| {
                    let mut prev_word_idx = 0;
                    for (idx, _) in buff.unicode_word_indices() {
                        if idx < self.cursor_glyph_idx {
                            prev_word_idx = idx;
                        } else {
                            break;
                        }
                    }
                    self.cursor_glyph_idx = prev_word_idx;
                    true
                })
            }
            (_movement, _dir) => false,
        }
    }

    fn cursor_visual_idx(&self) -> usize {
        let Some(preedit) = &self.preedit else {
            return self.cursor_glyph_idx;
        };

        let Some(cursor) = preedit.cursor else {
            return self.cursor_glyph_idx + preedit.text.len();
        };

        self.cursor_glyph_idx + cursor.0
    }

    fn get_cursor_rect(&self) -> Rect {
        if self.layout_node.is_none() || self.text_node.is_none() {
            return Rect::ZERO;
        }

        let text_origin = self.get_text_origin();
        let text_height = self
            .layout_data
            .borrow()
            .with_effective_text_layout(|layout| layout.size().height);

        let cursor_start = Point::new(
            self.cursor_x - self.scroll_offset + text_origin.x,
            text_origin.y,
        );

        Rect::from_points(
            cursor_start,
            Point::new(
                cursor_start.x + self.cursor_width,
                text_origin.y + text_height,
            ),
        )
    }

    fn scroll(&mut self, offset: f64, visible_width: f64) {
        self.scroll_offset += offset;

        // Get text width from layout_data
        let text_width = self
            .layout_data
            .borrow()
            .with_effective_text_layout(|layout| layout.size().width);

        let max_scroll = (text_width - visible_width).max(0.0);
        self.scroll_offset = self.scroll_offset.max(0.0).min(max_scroll);
    }

    fn handle_double_click(&mut self, pos_x: f64) {
        let clicked_glyph_idx = self.hit_byte_index(pos_x);
        let range = self
            .buffer
            .with_untracked(|buff| get_dbl_click_selection(clicked_glyph_idx, buff));
        if range.start != range.end {
            self.cursor_glyph_idx = range.end;
            self.selection = self.selection_from_byte_positions(range.start, range.end);
        }
    }

    fn handle_triple_click(&mut self) {
        self.select_all();
    }

    fn hit_cursor(&self, pos_x: f64) -> Option<crate::text::Cursor> {
        if self.layout_node.is_none() || self.text_node.is_none() {
            return None;
        }

        let text_loc = self.get_text_origin();

        self.layout_data
            .borrow()
            .with_effective_text_layout(|layout| {
                layout.hit_test(Point::new(pos_x + self.scroll_offset - text_loc.x, 0.0))
            })
    }

    fn hit_byte_index(&self, pos_x: f64) -> usize {
        let Some(cursor) = self.hit_cursor(pos_x) else {
            return 0;
        };
        self.layout_data
            .borrow()
            .with_effective_text_layout(|layout| {
                layout
                    .selection_text_range(&layout.collapsed_selection(cursor))
                    .start
            })
    }

    fn selection_from_byte_positions(&self, anchor: usize, focus: usize) -> Option<TextSelection> {
        self.layout_data
            .borrow()
            .get_effective_text_layout()
            .and_then(|layout| layout.selection_from_byte_positions(anchor, focus))
    }

    fn selection_byte_range(&self) -> Option<Range<usize>> {
        let selection = self.selection?;
        self.layout_data
            .borrow()
            .get_effective_text_layout()
            .map(|layout| layout.selection_text_range(&selection))
    }

    fn update_selection(&mut self, selection_anchor: usize, selection_focus: usize) {
        let next_selection = if self.selection.is_none() && selection_anchor != selection_focus {
            self.layout_data
                .borrow()
                .get_effective_text_layout()
                .and_then(|layout| {
                    layout.begin_selection_from_byte_positions(selection_anchor, selection_focus)
                })
        } else {
            self.selection_from_byte_positions(selection_anchor, selection_focus)
        };
        self.selection = next_selection;
    }

    fn update_ime_cursor_area(&mut self) {
        if !self.is_focused {
            return;
        }

        if self.layout_node.is_none() || self.text_node.is_none() {
            return;
        }

        let text_loc = self.get_text_origin();
        let visual_origin = self.id.get_visual_origin();

        let pos = Point::new(
            visual_origin.x + self.cursor_x - self.scroll_offset + text_loc.x,
            visual_origin.y + text_loc.y,
        );

        let width = self
            .preedit
            .as_ref()
            .map(|preedit| {
                let start_idx = preedit.offset;
                let end_idx = start_idx + preedit.text.len();

                self.layout_data
                    .borrow()
                    .with_effective_text_layout(|text_layout| {
                        let start_x = text_layout.cursor_point(start_idx, Affinity::Upstream).x;
                        let end_x = text_layout.cursor_point(end_idx, Affinity::Upstream).x;
                        (end_x - start_x).abs()
                    })
            })
            .unwrap_or_default();

        let height = self
            .layout_data
            .borrow()
            .with_effective_text_layout(|layout| layout.size().height);
        let size = Size::new(width, height);

        if self.last_ime_cursor_area != Some((pos, size)) {
            self.id.window().set_ime_cursor_area(pos, size);
            self.last_ime_cursor_area = Some((pos, size));
        }
    }

    fn commit_preedit(&mut self) -> bool {
        if let Some(preedit) = self.preedit.take() {
            self.buffer
                .update(|buf| buf.insert_str(self.cursor_glyph_idx, &preedit.text));

            if self.is_focused {
                // toggle IME to flush external preedit state
                self.id.window().set_ime_allowed(false);
                self.id.window().set_ime_allowed(true);
                // ime area will be set in compute_layout
            }

            self.update_text_layout();
            true
        } else {
            false
        }
    }

    fn update_text_layout(&mut self) {
        let buffer_is_empty = self.buffer.with_untracked(|buff| {
            buff.is_empty() && self.preedit.as_ref().is_none_or(|p| p.text.is_empty())
        });

        if let (Some(placeholder_text), true) = (&self.placeholder_text, buffer_is_empty) {
            let attrs_list = self.get_placeholder_text_attrs();
            let align = self.placeholder_style.text_align();

            let mut layout_data = self.layout_data.borrow_mut();
            layout_data.set_text_center_edge(self.style.text_center_edge());
            layout_data.set_text(placeholder_text, attrs_list, align);
            layout_data.set_text_overflow(TextOverflow::NoWrap(crate::style::NoWrapOverflow::Clip));
        } else {
            let attrs_list = self.get_text_attrs();
            let align = self.style.text_align();
            self.buffer.with_untracked(|buff| {
                let preedited;
                let display_text = if let Some(preedit) = &self.preedit {
                    let preedit_offset = self.cursor_glyph_idx.min(buff.len());

                    preedited = [
                        &buff[..preedit_offset],
                        &preedit.text,
                        &buff[preedit_offset..],
                    ]
                    .concat();

                    &preedited
                } else {
                    buff
                };

                let mut layout_data = self.layout_data.borrow_mut();
                layout_data.set_text_center_edge(self.style.text_center_edge());
                layout_data.set_text(display_text, attrs_list, align);
                layout_data
                    .set_text_overflow(TextOverflow::NoWrap(crate::style::NoWrapOverflow::Clip));
            });
        }

        self.mark_text_measure_dirty();
    }

    fn update_cursor_position_and_scroll(&mut self) {
        // Update cursor position from the text layout
        let cursor_glyph_pos = self
            .layout_data
            .borrow()
            .with_effective_text_layout(|layout| {
                layout
                    .cursor_point(self.cursor_visual_idx(), Affinity::Upstream)
                    .x
            });
        self.cursor_x = cursor_glyph_pos;

        // Update scroll offset using layout context
        let visible_width = self.id.get_content_rect_local().size().width;
        const SCROLL_PADDING: f64 = 10.0;

        let mut scroll_offset = self.scroll_offset;

        // If cursor is too far left, scroll left
        if self.cursor_x < scroll_offset + SCROLL_PADDING {
            scroll_offset = (self.cursor_x - SCROLL_PADDING).max(0.0);
        }
        // If cursor is too far right, scroll right
        else if self.cursor_x > scroll_offset + visible_width - SCROLL_PADDING {
            scroll_offset = self.cursor_x - visible_width + SCROLL_PADDING;
        }

        // Constrain scroll to valid range
        let text_width = self
            .layout_data
            .borrow()
            .with_effective_text_layout(|layout| layout.size().width);
        let max_scroll = (text_width - visible_width).max(0.0);
        self.scroll_offset = scroll_offset.max(0.0).min(max_scroll);
    }

    fn font_size(&self) -> f32 {
        self.font.size() as f32
    }

    /// Retrieve attributes for the placeholder text.
    pub fn get_placeholder_text_attrs(&self) -> AttrsList {
        let mut attrs = Attrs::new().color(
            self.placeholder_style
                .color()
                .unwrap_or(palette::css::BLACK),
        );

        //TODO:
        // self.placeholder_style
        //     .font_size()
        //     .unwrap_or(self.font_size())
        attrs = attrs.font_size(self.font_size());

        if let Some(font_style) = self.placeholder_style.font_style() {
            attrs = attrs.font_style(font_style);
        } else if let Some(font_style) = self.font.style() {
            attrs = attrs.font_style(font_style);
        }

        if let Some(font_weight) = self.placeholder_style.font_weight() {
            attrs = attrs.weight(font_weight);
        } else if let Some(font_weight) = self.font.weight() {
            attrs = attrs.weight(font_weight);
        }

        let input_font_family = self.font.family().as_ref().map(|font_family| {
            let family: Vec<FamilyOwned> = FamilyOwned::parse_list(font_family).collect();
            family
        });

        let placeholder_font_family =
            self.placeholder_style
                .font_family()
                .as_ref()
                .map(|font_family| {
                    let family: Vec<FamilyOwned> = FamilyOwned::parse_list(font_family).collect();
                    family
                });

        // Inherit the font family of the text input unless overridden by the placeholder
        if let Some(font_family) = placeholder_font_family.as_ref() {
            attrs = attrs.family(font_family);
        } else if let Some(font_family) = input_font_family.as_ref() {
            attrs = attrs.family(font_family);
        }

        AttrsList::new(attrs)
    }

    /// Retrieve attributes for the text.
    pub fn get_text_attrs(&self) -> AttrsList {
        let mut attrs = Attrs::new().color(self.style.color().unwrap_or(palette::css::BLACK));

        attrs = attrs.font_size(self.font_size());

        if let Some(font_style) = self.font.style() {
            attrs = attrs.font_style(font_style);
        }
        let font_family = self.font.family().as_ref().map(|font_family| {
            let family: Vec<FamilyOwned> = FamilyOwned::parse_list(font_family).collect();
            family
        });
        if let Some(font_family) = font_family.as_ref() {
            attrs = attrs.family(font_family);
        }
        if let Some(font_weight) = self.font.weight() {
            attrs = attrs.weight(font_weight);
        }
        AttrsList::new(attrs)
    }

    /// Select all text in the buffer.
    fn select_all(&mut self) {
        let len = self.buffer.with_untracked(|val| val.len());

        if len == 0 {
            return;
        }

        self.cursor_glyph_idx = len;

        // Update cursor position and scroll
        self.update_cursor_position_and_scroll();

        self.selection = None;
        self.update_selection(0, len);
    }

    fn handle_modifier_cmd(&mut self, event: &KeyboardEvent) -> bool {
        if event.modifiers.is_empty() || event.modifiers == Modifiers::SHIFT {
            return false;
        }

        let command = event.into();

        match command {
            TextCommand::SelectAll => {
                self.select_all();
                true
            }
            TextCommand::Copy => {
                if let Some(selection) = self.selection_byte_range() {
                    let selection_txt = self
                        .buffer
                        .with_untracked(|buf| buf[selection.clone()].to_string());
                    let _ = Clipboard::set_contents(selection_txt);
                }
                true
            }
            TextCommand::Cut => {
                if let Some(selection) = self.selection_byte_range() {
                    let selection_txt = self
                        .buffer
                        .with_untracked(|buf| buf[selection.clone()].to_string());
                    let _ = Clipboard::set_contents(selection_txt);

                    self.buffer
                        .update(|buf| replace_range(buf, selection.clone(), None));

                    self.cursor_glyph_idx = selection.start;
                    self.selection = None;
                }

                true
            }
            TextCommand::Paste => {
                let mut clipboard_content = match Clipboard::get_contents() {
                    Ok(content) => content,
                    Err(_) => return false,
                };

                clipboard_content.retain(|c| c != '\r' && c != '\n');

                if clipboard_content.is_empty() {
                    return false;
                }

                if let Some(selection) = self.selection_byte_range() {
                    self.selection = None;
                    self.buffer.update(|buf| {
                        replace_range(buf, selection.clone(), Some(&clipboard_content))
                    });

                    self.cursor_glyph_idx = selection.start + clipboard_content.len();
                } else {
                    self.buffer
                        .update(|buf| buf.insert_str(self.cursor_glyph_idx, &clipboard_content));
                    self.cursor_glyph_idx += clipboard_content.len();
                }

                true
            }
            TextCommand::None => {
                self.selection = None;
                false
            }
        }
    }

    fn handle_key_down(&mut self, window_state: &mut WindowState, event: &KeyboardEvent) -> bool {
        let handled = match event.key {
            Key::Character(ref c) if c == " " => {
                if let Some(selection) = self.selection_byte_range() {
                    self.buffer
                        .update(|buf| replace_range(buf, selection.clone(), None));
                    self.cursor_glyph_idx = selection.start;
                    self.selection = None;
                } else {
                    self.buffer
                        .update(|buf| buf.insert(self.cursor_glyph_idx, ' '));
                }
                self.move_cursor(Movement::Glyph, TextDirection::Right)
            }
            Key::Named(NamedKey::Backspace) => {
                let selection = self.selection_byte_range();
                if let Some(selection) = selection {
                    self.cursor_glyph_idx = selection.start;
                    self.buffer
                        .update(|buf| replace_range(buf, selection, None));
                    self.selection = None;
                    true
                } else {
                    let prev_cursor_idx = self.cursor_glyph_idx;

                    self.move_cursor(
                        get_word_based_motion(event).unwrap_or(Movement::Glyph),
                        TextDirection::Left,
                    );

                    if self.cursor_glyph_idx == prev_cursor_idx {
                        return false;
                    }

                    self.buffer.update(|buf| {
                        replace_range(buf, self.cursor_glyph_idx..prev_cursor_idx, None);
                    });
                    true
                }
            }
            Key::Named(NamedKey::Delete) => {
                let selection = self.selection_byte_range();
                if let Some(selection) = selection {
                    self.cursor_glyph_idx = selection.start;
                    self.buffer
                        .update(|buf| replace_range(buf, selection, None));
                    self.selection = None;
                    return true;
                }

                let prev_cursor_idx = self.cursor_glyph_idx;

                self.move_cursor(
                    get_word_based_motion(event).unwrap_or(Movement::Glyph),
                    TextDirection::Right,
                );

                if self.cursor_glyph_idx == prev_cursor_idx {
                    return false;
                }

                self.buffer.update(|buf| {
                    replace_range(buf, prev_cursor_idx..self.cursor_glyph_idx, None);
                });

                self.cursor_glyph_idx = prev_cursor_idx;
                true
            }
            Key::Named(NamedKey::Escape) => {
                self.id.clear_focus();
                true
            }
            Key::Named(NamedKey::Enter) => {
                self.id.route_event(
                    Event::new_custom(TextInputEnter),
                    RouteKind::target(self.id.get_element_id()),
                );
                true
            }
            Key::Named(NamedKey::End) => {
                if event.modifiers.contains(Modifiers::SHIFT) {
                    let selection_start = match &self.selection {
                        Some(selection_value) => self
                            .layout_data
                            .borrow()
                            .with_effective_text_layout(|layout| {
                                layout.selection_text_range(selection_value).start
                            }),
                        None => self.cursor_glyph_idx,
                    };
                    match &self.selection {
                        Some(_) | None => self
                            .update_selection(selection_start, self.buffer.get_untracked().len()),
                    }
                } else {
                    self.selection = None;
                }
                self.move_cursor(Movement::Line, TextDirection::Right)
            }
            Key::Named(NamedKey::Home) => {
                if event.modifiers.contains(Modifiers::SHIFT) {
                    let selection_end = match &self.selection {
                        Some(selection_value) => self
                            .layout_data
                            .borrow()
                            .with_effective_text_layout(|layout| {
                                layout.selection_text_range(selection_value).end
                            }),
                        None => self.cursor_glyph_idx,
                    };
                    match &self.selection {
                        Some(_) | None => self.update_selection(0, selection_end),
                    }
                } else {
                    self.selection = None;
                }
                self.move_cursor(Movement::Line, TextDirection::Left)
            }
            Key::Named(NamedKey::ArrowLeft) => {
                let old_glyph_idx = self.cursor_glyph_idx;

                let move_kind = get_word_based_motion(event).unwrap_or(Movement::Glyph);
                let cursor_moved = self.move_cursor(move_kind, TextDirection::Left);

                if event.modifiers.contains(Modifiers::SHIFT) {
                    self.move_selection(old_glyph_idx, self.cursor_glyph_idx);
                } else if let Some(selection) = self.selection.take() {
                    // clear and jump to the start of the selection
                    if matches!(move_kind, Movement::Glyph) {
                        self.cursor_glyph_idx = self
                            .layout_data
                            .borrow()
                            .with_effective_text_layout(|layout| {
                                layout.selection_text_range(&selection).start
                            });
                        window_state.request_paint(self.id);
                    }
                }

                cursor_moved
            }
            Key::Named(NamedKey::ArrowRight) => {
                let old_glyph_idx = self.cursor_glyph_idx;

                let move_kind = get_word_based_motion(event).unwrap_or(Movement::Glyph);
                let cursor_moved = self.move_cursor(move_kind, TextDirection::Right);

                if event.modifiers.contains(Modifiers::SHIFT) {
                    self.move_selection(old_glyph_idx, self.cursor_glyph_idx);
                } else if let Some(selection) = self.selection.take() {
                    // clear and jump to the end of the selection
                    if matches!(move_kind, Movement::Glyph) {
                        self.cursor_glyph_idx = self
                            .layout_data
                            .borrow()
                            .with_effective_text_layout(|layout| {
                                layout.selection_text_range(&selection).end
                            });
                        window_state.request_paint(self.id);
                    }
                }

                cursor_moved
            }
            _ => false,
        };
        if handled {
            return true;
        }

        match event.key {
            Key::Character(ref ch) => {
                let handled_modifier_cmd = self.handle_modifier_cmd(event);
                if handled_modifier_cmd {
                    return true;
                }
                let non_shift_mask = Modifiers::all().difference(Modifiers::SHIFT);
                if event.modifiers.intersects(non_shift_mask) {
                    return false;
                }
                self.insert_text(ch)
            }
            _ => false,
        }
    }

    /// Applies `SetValue` or `ReplaceSelectedText`. Returns whether it was one of them.
    fn perform_accessibility_action(&mut self, request: &accesskit::ActionRequest) -> bool {
        let Some(accesskit::ActionData::Value(text)) = &request.data else {
            return false;
        };
        match request.action {
            accesskit::Action::SetValue => {
                self.buffer.update(|buf| {
                    buf.clear();
                    buf.push_str(text);
                });
                self.cursor_glyph_idx = text.len();
                self.selection = None;
            }
            accesskit::Action::ReplaceSelectedText => {
                if let Some(selection) = self.selection_byte_range() {
                    self.buffer
                        .update(|buf| replace_range(buf, selection.clone(), None));
                    self.cursor_glyph_idx = selection.start;
                    self.selection = None;
                }
                self.buffer
                    .update(|buf| buf.insert_str(self.cursor_glyph_idx, text));
                self.cursor_glyph_idx += text.len();
            }
            _ => return false,
        }
        true
    }

    fn insert_text(&mut self, ch: &str) -> bool {
        let selection = self.selection_byte_range();
        if let Some(selection) = selection {
            self.buffer
                .update(|buf| replace_range(buf, selection.clone(), None));
            self.cursor_glyph_idx = selection.start;
            self.selection = None;
        }

        self.buffer
            .update(|buf| buf.insert_str(self.cursor_glyph_idx, ch));
        self.move_cursor(Movement::Glyph, TextDirection::Right)
    }

    fn move_selection(&mut self, old_glyph_idx: usize, curr_glyph_idx: usize) {
        let new_selection = if let Some(selection) = self.selection_byte_range() {
            // we're making an assumption that the caret is at the selection's edge
            // the opposite edge will be our anchor
            let anchor = if selection.start == old_glyph_idx {
                selection.end
            } else {
                selection.start
            };

            if anchor < curr_glyph_idx {
                anchor..curr_glyph_idx
            } else {
                curr_glyph_idx..anchor
            }
        } else if old_glyph_idx < curr_glyph_idx {
            old_glyph_idx..curr_glyph_idx
        } else {
            curr_glyph_idx..old_glyph_idx
        };

        self.selection = self.selection_from_byte_positions(new_selection.start, new_selection.end);
    }

    fn paint_selection_rect(&self, cx: &mut crate::context::PaintCx<'_>) {
        let cursor_color = self.selection_style.selection_color();
        let radius = self.selection_style.corner_radius();
        let selection = if let Some(selection) = self.selection {
            selection
        } else if let Some(cursor) = self.preedit.as_ref().and_then(|p| p.cursor) {
            let start = self.cursor_glyph_idx + cursor.0;
            let end = self.cursor_glyph_idx + cursor.1;
            let Some(selection) = self.selection_from_byte_positions(start, end) else {
                return;
            };
            selection
        } else {
            return;
        };

        if self.layout_node.is_none() || self.text_node.is_none() {
            return;
        }

        let text_start_point = self.get_text_origin();
        let selection_origin =
            Point::new(text_start_point.x - self.scroll_offset, text_start_point.y);

        self.layout_data.borrow().selection_rects_for_selection(
            &selection,
            selection_origin,
            |rect| {
                // Clipping already handled by traversal.
                cx.fill(&rect.to_rounded_rect(radius), &cursor_color, 0.0);
            },
        );
    }

    /// Where the line box is drawn from: it keeps its full height, and the box the text box
    /// edge gives is centred in the content box.
    fn get_text_origin(&self) -> Point {
        let content_rect = self.id.get_content_rect_local();
        let edge = self.style.text_box_edge();
        let mut origin = content_rect.origin();
        self.layout_data
            .borrow()
            .with_effective_text_layout(|layout| {
                let (top, height) = layout.text_box_at(edge);
                origin.y +=
                    ((content_rect.height() - f64::from(height)) * 0.5).max(0.0) - f64::from(top);
            });
        origin
    }
}

fn replace_range(buff: &mut String, del_range: Range<usize>, replacement: Option<&str>) {
    assert!(del_range.start <= del_range.end);
    if !buff.is_char_boundary(del_range.end) {
        eprintln!("[Floem] Tried to delete range with invalid end: {del_range:?}");
        return;
    }

    if !buff.is_char_boundary(del_range.start) {
        eprintln!("[Floem] Tried to delete range with invalid start: {del_range:?}");
        return;
    }

    // Get text after range to delete
    let after_del_range = buff.split_off(del_range.end);

    // Truncate up to range's start to delete it
    buff.truncate(del_range.start);

    if let Some(repl) = replacement {
        buff.push_str(repl);
    }

    buff.push_str(&after_del_range);
}

fn get_dbl_click_selection(glyph_idx: usize, buffer: &str) -> Range<usize> {
    let mut selectable_ranges: Vec<Range<usize>> = Vec::new();
    let glyph_idx = usize::min(glyph_idx, buffer.len().saturating_sub(1));

    for (idx, word) in buffer.unicode_word_indices() {
        let word_range = idx..idx + word.len();

        if let Some(prev) = selectable_ranges.last() {
            if prev.end != idx {
                // non-alphanumeric char sequence between previous word and current word
                selectable_ranges.push(prev.end..idx);
            }
        } else if idx > 0 {
            // non-alphanumeric char sequence at the beginning of the buffer(before the first word)
            selectable_ranges.push(0..idx);
        }

        selectable_ranges.push(word_range);
    }

    // left-over non-alphanumeric char sequence at the end of the buffer(after the last word)
    if let Some(last) = selectable_ranges.last()
        && last.end != buffer.len()
    {
        selectable_ranges.push(last.end..buffer.len());
    }

    for range in selectable_ranges {
        if range.contains(&glyph_idx) {
            return range;
        }
    }

    // should reach here only if buffer does not contain any words(only non-alphanumeric characters)
    0..buffer.len()
}

impl View for TextInput {
    fn id(&self) -> ViewId {
        self.id
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::TextInput);
        node.set_value(self.buffer.buffer.get());
        if let Some(placeholder) = &self.placeholder_text {
            node.set_placeholder(placeholder.as_str());
        }
        node.add_action(accesskit::Action::SetValue);
        node.add_action(accesskit::Action::ReplaceSelectedText);
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        format!("TextInput: {:?}", self.buffer.get_untracked()).into()
    }

    fn update(&mut self, _cx: &mut UpdateCx, state: Box<dyn Any>) {
        if let Some(timer) = state.downcast_ref::<Timer>() {
            if self.cursor_blink_timer == Some(*timer) {
                self.cursor_blink_timer = None;
            }
            return;
        }
        if state.downcast::<()>().is_ok() {
            // Only update recomputation if the state has actually changed
            let text_updated = self.buffer.buffer.with_untracked(|buf| {
                let updated = *buf != self.buffer.last_buffer;

                if updated {
                    self.buffer.last_buffer.clone_from(buf);
                }

                updated
            });

            if text_updated {
                self.update_text_layout();
                self.id.request_layout();
                self.id.request_paint();
            }
        } else {
            eprintln!("downcast failed");
        }
    }

    fn event(&mut self, cx: &mut EventCx) -> EventPropagation {
        if cx.phase != Phase::Target {
            return EventPropagation::Continue;
        }

        let buff_len = self.buffer.with_untracked(|buff| buff.len());
        // Workaround for cursor going out of bounds when text buffer is modified externally
        // TODO: find a better way to handle this
        if self.cursor_glyph_idx > buff_len {
            self.cursor_glyph_idx = buff_len;
        }

        let is_handled =
            if let Some(action) = crate::accessibility::AccessibilityAction::extract(&cx.event) {
                self.perform_accessibility_action(&action.request)
            } else {
                match &cx.event {
                    // match on pointer primary button press
                    Event::Pointer(PointerEvent::Down(PointerButtonEvent {
                        button: Some(PointerButton::Primary),
                        state,
                        pointer,
                        ..
                    })) => {
                        if let Some(pointer_id) = pointer.pointer_id {
                            cx.window_state.set_pointer_capture(pointer_id, self.id);
                        }
                        let point = state.logical_point();
                        self.last_pointer_down = point;

                        self.commit_preedit();

                        if self.buffer.with_untracked(|buff| !buff.is_empty()) {
                            if state.count == 2 {
                                self.handle_double_click(point.x);
                            } else if state.count == 3 {
                                self.handle_triple_click();
                            } else {
                                self.cursor_glyph_idx = self.hit_byte_index(point.x);
                                self.selection = None;
                            }
                        }
                        true
                    }
                    Event::Pointer(PointerEvent::Move(pu)) => {
                        if cx.window_state.has_capture(self.id)
                            && self.buffer.with_untracked(|buff| !buff.is_empty())
                        {
                            if self.commit_preedit() {
                                self.id.request_layout();
                            }
                            let pos = pu.current.logical_point();

                            // Get visible width for scrolling using LayoutCx
                            let content_rect = self.id.get_content_rect_local();
                            let visible_width = content_rect.size().width;

                            if pos.x < content_rect.x0 && pos.x < self.last_pointer_down.x {
                                self.scroll(pos.x, visible_width);
                            } else if pos.x > content_rect.x1 && pos.x > self.last_pointer_down.x {
                                self.scroll(pos.x - visible_width, visible_width);
                            }

                            let selection_stop = self.hit_byte_index(pos.x);
                            self.update_selection(self.cursor_glyph_idx, selection_stop);

                            cx.window_state.request_paint(self.id);
                        }
                        false
                    }
                    Event::Key(KeyEvent {
                        event:
                            ke @ KeyboardEvent {
                                state: KeyState::Down,
                                ..
                            },
                        ..
                    }) => {
                        if !cx.window_state.is_focused(self.id) {
                            return EventPropagation::Continue;
                        }
                        self.handle_key_down(cx.window_state, ke)
                    }
                    Event::Ime(ImeEvent::Preedit { text, cursor }) => {
                        if self.is_focused && !text.is_empty() {
                            if let Some(selection) = self.selection_byte_range() {
                                self.selection = None;
                                self.cursor_glyph_idx = selection.start;
                                self.buffer
                                    .update(|buf| replace_range(buf, selection.clone(), None));
                            }

                            let mut preedit = self.preedit.take().unwrap_or_else(|| Preedit {
                                text: Default::default(),
                                cursor: None,
                                offset: 0,
                            });
                            preedit.text.clone_from(text);
                            preedit.cursor = *cursor;
                            self.preedit = Some(preedit);

                            true
                        } else {
                            // clear preedit and queue UI update
                            self.preedit.take().is_some()
                        }
                    }
                    Event::Ime(ImeEvent::DeleteSurrounding {
                        before_bytes,
                        after_bytes,
                    }) if self.is_focused => {
                        let selection = self.selection_byte_range();
                        if let Some(selection) = selection.as_ref() {
                            self.selection = None;
                            self.cursor_glyph_idx = selection.start;
                        }
                        self.buffer.update(|buf| {
                            if let Some(selection) = selection.clone() {
                                buf.replace_range(selection, "");
                            }
                            // If the index falls inside a character, delete that character too.
                            // This only happens on desynchronized input:
                            // 1. IME sends a request with index on code point boundary
                            // 2. Another source shifts text around
                            // 3. Request arrives.
                            // This situation is expected to be rare, so not trying to be too clever at handling it.
                            let before_start = buf[..self.cursor_glyph_idx]
                                .char_indices()
                                .rev()
                                .find(|(index, _)| self.cursor_glyph_idx - index >= *before_bytes)
                                .map(|(i, _)| i)
                                .unwrap_or(0);
                            let after_end = buf[self.cursor_glyph_idx..]
                                .char_indices()
                                .map(|(index, _)| index)
                                .find(|index| index >= after_bytes)
                                .map(|i| i + self.cursor_glyph_idx)
                                .unwrap_or(buf.len());
                            buf.replace_range(before_start..after_end, "");
                            self.cursor_glyph_idx = before_start;
                        });
                        true
                    }
                    Event::Ime(ImeEvent::Commit(text)) if self.is_focused => {
                        self.buffer
                            .update(|buf| buf.insert_str(self.cursor_glyph_idx, text));
                        self.cursor_glyph_idx += text.len();
                        self.preedit = None;

                        true
                    }

                    Event::Focus(focus) => {
                        match focus {
                            FocusEvent::Gained(keyboard) => {
                                self.id.window().set_ime_allowed(true);

                                if *keyboard {
                                    // Keyboard navigation (Tab, etc.)
                                    // Select the entire contents for quick overwrite.
                                    self.select_all();
                                }

                                self.is_focused = true;
                            }
                            FocusEvent::Lost => {
                                self.id.window().set_ime_allowed(false);
                                self.is_focused = false;

                                if let Some(timer) = self.cursor_blink_timer.take() {
                                    timer.cancel();
                                }
                            }
                        }

                        self.last_ime_cursor_area = None;

                        self.commit_preedit();
                        self.update_ime_cursor_area();

                        true
                    }

                    _ => false,
                }
            };

        if is_handled {
            self.update_text_layout();
            // Update cursor position and scroll after text changes
            self.update_cursor_position_and_scroll();
            self.id.request_layout();
            cx.window_state.request_paint(self.id);
            self.last_cursor_action_on = now_here();
        }

        if is_handled {
            EventPropagation::Stop
        } else {
            EventPropagation::Continue
        }
    }

    fn style_pass(&mut self, cx: &mut crate::context::StyleCx<'_>) {
        let style = cx.style();

        let placeholder_style =
            cx.resolve_nested_maps(Style::new(), &[PlaceholderTextClass::class_ref()], self.id);
        self.placeholder_style.read_style(cx, &placeholder_style);

        if self.font.read(cx) {
            self.layout_data.borrow_mut().clear_overflow_state();
            self.update_text_layout();
            self.id.request_layout();
        }
        if self.style.read(cx) {
            cx.window_state.request_paint(self.id);

            // necessary to update the text layout attrs
            self.layout_data.borrow_mut().clear_overflow_state();
            self.update_text_layout();
        }

        if self.selection_style.read_style(cx, &style) {
            cx.window_state.request_paint(self.id);
        }
    }

    fn paint(&mut self, cx: &mut crate::context::PaintCx) {
        if self.layout_node.is_none() || self.text_node.is_none() {
            return;
        }

        let text_start_point = self.get_text_origin();

        // Apply custom clip for text content area
        let mut clip_rect = self.id.get_layout_rect_local();
        let content_rect = self.id.get_content_rect_local();
        clip_rect.x0 = content_rect.x0;
        clip_rect.x1 = content_rect.x1;
        cx.clip(&clip_rect);

        let is_focused = cx.window_state.is_focused(self.id);
        let has_selection = self.selection.is_some()
            || self
                .preedit
                .as_ref()
                .is_some_and(|p| p.cursor.is_some_and(|c| c.0 != c.1));
        if is_focused && has_selection {
            self.paint_selection_rect(cx);
        }

        // Draw text using layout_data
        self.layout_data
            .borrow()
            .with_effective_text_layout(|text_layout| {
                text_layout.draw(
                    cx,
                    Point::new(text_start_point.x - self.scroll_offset, text_start_point.y),
                );
            });

        // underline the preedit text
        if let Some(preedit) = &self.preedit {
            let start_idx = self.cursor_glyph_idx;
            let end_idx = start_idx + preedit.text.len();

            self.layout_data
                .borrow()
                .with_effective_text_layout(|text_layout| {
                    let start_x = text_start_point.x
                        + text_layout.cursor_point(start_idx, Affinity::Upstream).x
                        - self.scroll_offset;
                    let end_x = text_start_point.x
                        + text_layout.cursor_point(end_idx, Affinity::Upstream).x
                        - self.scroll_offset;

                    let color = self.style.color().unwrap_or(palette::css::BLACK);
                    let y = text_start_point.y
                        + text_layout
                            .line_metrics_at(start_idx, Affinity::Upstream)
                            .map(|metrics| metrics.ascent as f64)
                            .unwrap_or(0.0);

                    cx.fill(
                        &Rect::new(start_x, y, end_x, y + 1.0),
                        &Brush::Solid(color),
                        0.0,
                    );
                });
        }

        // Clear the custom clip we applied
        cx.clear_clip();

        if !is_focused || has_selection {
            return;
        }

        // see if we should render the cursor
        let since_action = now_here().saturating_duration_since(self.last_cursor_action_on);
        let is_cursor_visible =
            (since_action.as_millis() / CURSOR_BLINK_INTERVAL_MS as u128).is_multiple_of(2);

        if is_cursor_visible {
            let cursor_color = self
                .id
                .state()
                .borrow()
                .combined_style
                .builtin()
                .cursor_color();
            let cursor_rect = self.get_cursor_rect();
            cx.fill(&cursor_rect, &cursor_color, 0.0);
        }

        // request paint either way if we're attempting draw a cursor
        let id = self.id();
        if self.cursor_blink_timer.is_none() {
            let interval = Duration::from_millis(CURSOR_BLINK_INTERVAL_MS);
            self.cursor_blink_timer = Some(Timer::after_with_itself(interval, move |timer| {
                id.update_state(timer);
                id.request_paint();
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::view::ParentView;
    use std::cell::RefCell;
    use std::rc::Rc;

    use floem_reactive::{RwSignal, SignalGet, SignalUpdate};
    use peniko::kurbo::{Point, Rect};

    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::views::text_input::get_dbl_click_selection;
    use crate::views::{Decorators, Stack, TextInput};
    use crate::{HasViewId, IntoView};

    use super::replace_range;

    #[test]
    fn replace_range_start() {
        let mut s = "Sample text".to_owned();
        replace_range(&mut s, 0..7, Some("Replaced___"));
        assert_eq!("Replaced___text", s);
    }

    #[test]
    fn delete_range_start() {
        let mut s = "Sample text".to_owned();
        replace_range(&mut s, 0..7, None);
        assert_eq!("text", s);
    }

    #[test]
    fn replace_range_end() {
        let mut s = "Sample text".to_owned();
        let len = s.len();
        replace_range(&mut s, 6..len, Some("++Replaced"));
        assert_eq!("Sample++Replaced", s);
    }

    #[test]
    fn delete_range_full() {
        let mut s = "Sample text".to_owned();
        let len = s.len();
        replace_range(&mut s, 0..len, None);
        assert_eq!("", s);
    }

    #[test]
    fn replace_range_full() {
        let mut s = "Sample text".to_owned();
        let len = s.len();
        replace_range(&mut s, 0..len, Some("Hello world"));
        assert_eq!("Hello world", s);
    }

    #[test]
    fn delete_range_end() {
        let mut s = "Sample text".to_owned();
        let len = s.len();
        replace_range(&mut s, 6..len, None);
        assert_eq!("Sample", s);
    }

    #[test]
    fn dbl_click_whitespace_before_word() {
        let s = "  select  ".to_owned();

        let range = get_dbl_click_selection(0, &s);
        assert_eq!(range, 0..2);

        let range = get_dbl_click_selection(1, &s);
        assert_eq!(range, 0..2);
    }

    #[test]
    fn dbl_click_word_surrounded_by_whitespace() {
        let s = "  select  ".to_owned();

        let range = get_dbl_click_selection(2, &s);
        assert_eq!(range, 2..8);

        let range = get_dbl_click_selection(6, &s);
        assert_eq!(range, 2..8);
    }

    #[test]
    fn dbl_click_whitespace_bween_words() {
        let s = "select   select".to_owned();

        let range = get_dbl_click_selection(6, &s);
        assert_eq!(range, 6..9);

        let range = get_dbl_click_selection(7, &s);
        assert_eq!(range, 6..9);

        let range = get_dbl_click_selection(8, &s);
        assert_eq!(range, 6..9);
    }

    #[test]
    fn dbl_click_whitespace_after_word() {
        let s = "  select  ".to_owned();

        let range = get_dbl_click_selection(8, &s);
        assert_eq!(range, 8..10);

        let range = get_dbl_click_selection(9, &s);
        assert_eq!(range, 8..10);
    }

    #[test]
    fn dbl_click_letter_after_whitespace() {
        let s = "     s".to_owned();
        let range = get_dbl_click_selection(5, &s);

        assert_eq!(range, 5..6);
    }

    #[test]
    fn dbl_click_single_letter() {
        let s = "s".to_owned();
        let range = get_dbl_click_selection(0, &s);

        assert_eq!(range, 0..1);
    }

    #[test]
    fn dbl_click_outside_boundaries_selects_all() {
        let s = "     ".to_owned();
        let range = get_dbl_click_selection(100, &s);

        assert_eq!(range, 0..5);
    }

    #[test]
    fn dbl_click_letters_with_whitespace() {
        let s = " s  s  ".to_owned();
        let range = get_dbl_click_selection(1, &s);
        assert_eq!(range, 1..2);

        let range = get_dbl_click_selection(4, &s);
        assert_eq!(range, 4..5);
    }

    #[test]
    fn dbl_click_single_word() {
        let s = "123testttttttttttttttttttt123".to_owned();
        let range = get_dbl_click_selection(1, &s);
        let len = s.len();
        assert_eq!(range, 0..len);

        let range = get_dbl_click_selection(5, &s);
        assert_eq!(range, 0..len);

        let range = get_dbl_click_selection(len - 1, &s);
        assert_eq!(range, 0..len);
    }

    #[test]
    fn dbl_click_two_words_and_whitespace() {
        let s = "  word1  word2 ".to_owned();

        let range = get_dbl_click_selection(2, &s);
        assert_eq!(range, 2..7);

        let range = get_dbl_click_selection(6, &s);
        assert_eq!(range, 2..7);
    }

    #[test]
    fn dbl_click_empty_string() {
        let s = "".to_owned();

        let range = get_dbl_click_selection(0, &s);
        assert_eq!(range, 0..0);

        let range = get_dbl_click_selection(1, &s);
        assert_eq!(range, 0..0);
    }

    #[test]
    fn dbl_click_whitespace_only() {
        let s = "       ".to_owned();
        let range = get_dbl_click_selection(2, &s);

        assert_eq!(range, 0..s.len());
    }

    #[test]
    fn a_text_input_set_from_outside_repaints_in_that_turn() {
        let buffer = RwSignal::new(String::from("abc"));
        let root = TestRoot::new();
        let view = TextInput::new(buffer)
            .style(|s| s.width(200.0).height(30.0))
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 200.0);
        harness.rebuild();
        harness.paint();
        harness.clear_paint_request();

        buffer.set("abcd".into());
        harness.process_update_no_paint();
        assert!(harness.paint_requested(), "the new text requested no paint");
    }

    #[test]
    fn focusing_a_text_input_when_the_platform_refuses_ime_does_not_panic() {
        let root = TestRoot::new();
        let input =
            TextInput::new(RwSignal::new(String::new())).style(|s| s.width(200.0).height(30.0));
        let input_id = input.view_id();
        let mut harness = HeadlessHarness::new_with_size(root, input, 400.0, 200.0);
        harness.rebuild();

        harness.click(10.0, 10.0);
        harness.process_update_no_paint();
        assert!(harness.is_focused(input_id), "the click focused the input");
    }

    /// A focused input holding "HHHH", whose caret shows, with another view to focus.
    fn input_to_highlight(
        style: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
    ) -> (HeadlessHarness, crate::ViewId, crate::ViewId) {
        use crate::paint::record::tests::{HIGHLIGHT, big_text};
        let root = TestRoot::new();
        let input = TextInput::new(RwSignal::new(String::from("HHHH"))).style(move |s| {
            style(big_text(s)).width(250.0).height(60.0).set(
                crate::style::SelectionColor,
                peniko::Brush::Solid(HIGHLIGHT),
            )
        });
        let id = input.view_id();
        let other = crate::views::Empty::new().style(|s| s.size(20.0, 20.0).focusable());
        let other_id = other.view_id();
        let view = Stack::vertical().children((input.into_any(), other.into_any()));
        let mut harness = HeadlessHarness::new_with_size(root, view.into_view(), 300.0, 200.0);
        harness.rebuild();
        harness.click(5.0, 30.0);
        harness.rebuild();
        (harness, id, other_id)
    }

    /// What the input draws from its text's clip on, after its box.
    fn text_draws(harness: &mut HeadlessHarness, id: crate::ViewId) -> Vec<&'static str> {
        let mut kinds = crate::paint::record::tests::draw_kinds(harness, id);
        let clip = kinds.iter().position(|kind| *kind == "clip");
        kinds.split_off(clip.expect("a clip"))
    }

    #[test]
    fn a_text_inputs_selection_is_painted_behind_its_text() {
        use crate::paint::record::tests::text_shows_in_highlight;
        let (mut harness, id, other) = input_to_highlight(|s| s);
        assert_eq!(
            text_draws(&mut harness, id),
            ["clip", "glyphs", "clear clip", "fill"],
            "with no selection, the caret last"
        );

        harness.double_click(20.0, 30.0);
        harness.rebuild();
        assert_eq!(
            text_draws(&mut harness, id),
            ["clip", "highlight", "glyphs", "clear clip"],
            "selected"
        );
        assert!(text_shows_in_highlight(&mut harness, id), "selected");

        other.request_focus();
        harness.rebuild();
        assert_eq!(
            text_draws(&mut harness, id),
            ["clip", "glyphs", "clear clip"],
            "out of focus"
        );
    }

    #[test]
    fn a_preedits_selection_is_painted_behind_the_text_and_its_underline_over_it() {
        use crate::event::{Event, ImeEvent};
        use crate::paint::record::tests::text_shows_in_highlight;
        let (mut harness, id, _) = input_to_highlight(|s| s);
        let preedit = |cursor| {
            Event::Ime(ImeEvent::Preedit {
                text: "HH".into(),
                cursor: Some(cursor),
            })
        };
        harness.dispatch_event(preedit((2, 2)));
        harness.rebuild();
        assert_eq!(
            text_draws(&mut harness, id),
            ["clip", "glyphs", "fill", "clear clip", "fill"],
            "with no selection: the underline, then the caret"
        );

        harness.dispatch_event(preedit((0, 2)));
        harness.rebuild();
        assert_eq!(
            text_draws(&mut harness, id),
            ["clip", "highlight", "glyphs", "fill", "clear clip"],
            "selected"
        );
        assert!(text_shows_in_highlight(&mut harness, id), "selected");
    }

    #[test]
    fn a_text_inputs_selection_has_corners_of_the_radius_set() {
        use crate::event::{Event, ImeEvent};
        use crate::paint::record::tests::highlight_radii;
        for (radius, drawn) in [(None, 1.0), (Some(4.0), 4.0), (Some(0.0), 0.0)] {
            let style = move |s: crate::style::Style| match radius {
                Some(radius) => s.set(crate::style::SelectionCornerRadius, radius),
                None => s,
            };
            let (mut harness, id, _) = input_to_highlight(style);
            harness.double_click(20.0, 30.0);
            harness.rebuild();
            assert_eq!(highlight_radii(&mut harness, id), [drawn], "{radius:?}");

            let (mut harness, id, _) = input_to_highlight(style);
            harness.dispatch_event(Event::Ime(ImeEvent::Preedit {
                text: "HH".into(),
                cursor: Some((0, 2)),
            }));
            harness.rebuild();
            assert_eq!(
                highlight_radii(&mut harness, id),
                [drawn],
                "{radius:?}, a preedit"
            );
        }
    }

    #[test]
    fn a_transition_of_the_selection_radius_moves_it_in_steps() {
        use crate::paint::record::tests::highlight_radii;
        use crate::style::{SelectionCornerRadius, Transition};
        use std::time::Duration;
        let radius = RwSignal::new(4.0);
        let (mut harness, id, _) = input_to_highlight(move |s| {
            s.set(SelectionCornerRadius, radius.get())
                .transition_selection_corer_radius(Transition::linear(Duration::from_millis(100)))
        });
        harness.double_click(20.0, 30.0);
        harness.rebuild();
        radius.set(8.0);
        harness.rebuild();
        harness.advance_clock(Duration::from_millis(50));
        harness.rebuild();
        let half = highlight_radii(&mut harness, id)[0];
        assert!(half > 4.0 && half < 8.0, "half way: {half}");
        harness.advance_clock(Duration::from_millis(100));
        harness.rebuild();
        assert_eq!(highlight_radii(&mut harness, id), [8.0]);
    }

    #[test]
    fn a_text_inputs_selection_is_painted_again_when_its_look_changes() {
        use crate::paint::record::tests::highlight_radii;
        let radius = RwSignal::new(4.0);
        let (mut harness, id, _) =
            input_to_highlight(move |s| s.set(crate::style::SelectionCornerRadius, radius.get()));
        harness.double_click(20.0, 30.0);
        harness.rebuild();
        harness.counts();
        radius.set(8.0);
        harness.rebuild();
        assert_eq!(harness.counts().paints, 1);
        assert_eq!(highlight_radii(&mut harness, id), [8.0]);
    }

    /// What a test reads from a built input: its view and its text-layout state.
    struct Probe {
        id: crate::ViewId,
        data: Rc<RefCell<crate::text::TextLayoutState>>,
        text_node: taffy::NodeId,
    }

    impl Probe {
        /// Where a frame painted now draws the input's text from, relative to the input.
        fn drawn(&self, harness: &mut HeadlessHarness) -> Point {
            let record = harness.paint_record();
            self.data.borrow().with_effective_text_layout(|layout| {
                crate::paint::record::tests::drawn_text_origin(&record, self.id, layout)
            })
        }
    }

    /// A text input holding `text`, styled by `style`, alone at the window's top left, laid out.
    fn placed_input(
        text: &str,
        style: impl Fn(crate::style::Style) -> crate::style::Style + 'static,
    ) -> (HeadlessHarness, Probe, RwSignal<String>) {
        let root = TestRoot::new();
        let buffer = RwSignal::new(text.to_string());
        let input = TextInput::new(buffer).style(style);
        let probe = Probe {
            id: input.view_id(),
            data: input.layout_data.clone(),
            text_node: input.text_node.expect("the input has a text node"),
        };
        let view = Stack::vertical()
            .children((input,))
            .style(|s| s.items_start())
            .into_view();
        let mut harness = HeadlessHarness::new_with_size(root, view, 400.0, 400.0);
        harness.rebuild();
        (harness, probe, buffer)
    }

    fn layout_height(probe: &Probe) -> f64 {
        probe
            .data
            .borrow()
            .with_effective_text_layout(|layout| layout.size().height)
    }

    #[test]
    fn a_text_input_taller_than_its_text_centres_its_line_box() {
        let (mut harness, probe, _) = placed_input("hi", |s| {
            s.padding(0.0).border(0.0).width(200.0).height(60.0)
        });
        let content = probe.id.get_content_rect_local();
        let drawn = probe.drawn(&mut harness).y;
        let expected = content.y0 + (content.height() - layout_height(&probe)) / 2.0;
        assert!(
            (drawn - expected).abs() < 0.01,
            "a 60-high input draws its line box at y {drawn}, not {expected}"
        );
    }

    #[test]
    fn a_text_input_draws_its_text_from_its_content_left() {
        let (mut harness, probe, _) = placed_input("hi", |s| {
            s.padding(0.0)
                .padding_left(9.0)
                .border(0.0)
                .width(200.0)
                .height(60.0)
        });
        let content = probe.id.get_content_rect_local();
        let drawn = probe.drawn(&mut harness).x;
        assert!(
            (drawn - content.x0).abs() < 0.01,
            "an input draws its text from x {drawn}, not its content left {}",
            content.x0
        );
    }

    #[test]
    fn a_text_input_shorter_than_its_text_draws_its_line_box_at_its_content_top() {
        let (mut harness, probe, _) = placed_input("hi", |s| {
            s.padding(0.0).border(0.0).width(200.0).height(6.0)
        });
        let content = probe.id.get_content_rect_local();
        assert!(
            layout_height(&probe) > content.height(),
            "the text is taller"
        );
        let drawn = probe.drawn(&mut harness).y;
        assert!(
            (drawn - content.y0).abs() < 0.01,
            "a 6-high input draws its line box at y {drawn}, not its content top {}",
            content.y0
        );
    }

    #[test]
    fn a_text_inputs_caret_top_is_its_drawn_line_box_top() {
        use crate::paint::{PaintEntry, PaintRecord};
        use peniko::Brush;
        use peniko::kurbo::Shape;
        const CARET: peniko::Color = peniko::Color::from_rgb8(0x12, 0x34, 0x56);
        let (mut harness, probe, _) = placed_input("hi", |s| {
            s.padding(0.0)
                .border(0.0)
                .width(200.0)
                .height(60.0)
                .cursor_color(Brush::Solid(CARET))
        });
        let carets = |record: &PaintRecord| -> Vec<Rect> {
            record
                .draws_of(probe.id)
                .filter_map(|entry| match entry {
                    PaintEntry::Fill { path, brush, .. } if *brush == Brush::Solid(CARET) => {
                        Some(path.bounding_box())
                    }
                    _ => None,
                })
                .collect()
        };
        assert_eq!(carets(&harness.paint_record()), [], "no caret before focus");
        probe.id.request_focus();
        harness.rebuild();
        let drawn = probe.drawn(&mut harness).y;
        let caret = match carets(&harness.paint_record())[..] {
            [caret] => caret,
            ref carets => panic!("the focused input drew {carets:?}, not one caret"),
        } - probe.id.get_visual_rect().origin().to_vec2();
        assert!(
            (caret.y0 - drawn).abs() < 0.01,
            "the caret's top {} and the line box top {drawn}",
            caret.y0
        );
    }

    #[test]
    fn a_click_on_a_glyph_puts_the_cursor_at_that_glyph() {
        let (mut harness, probe, buffer) = placed_input("abc", |s| {
            s.padding(0.0).border(0.0).width(200.0).height(60.0)
        });
        let origin = probe.drawn(&mut harness);
        let (left, right) = probe.data.borrow().with_effective_text_layout(|layout| {
            (
                layout.cursor_point(1, crate::text::Affinity::Downstream).x,
                layout.cursor_point(2, crate::text::Affinity::Downstream).x,
            )
        });
        // A quarter into "b": the cursor goes before it.
        let x = origin.x + left + (right - left) / 4.0;
        harness.click(x, origin.y + layout_height(&probe) / 2.0);
        harness.process_update_no_paint();
        harness.type_text("X");
        assert_eq!(buffer.get_untracked(), "aXbc");
    }

    /// The size taffy gave the input's text node.
    fn text_node_size(probe: &Probe) -> (f64, f64) {
        let layout = probe.id.taffy_layout(probe.text_node).expect("laid out");
        (layout.size.width.into(), layout.size.height.into())
    }

    fn assert_text_node_fills_content_box(probe: &Probe, which: &str) {
        let content = probe.id.get_content_rect_local();
        let (width, height) = text_node_size(probe);
        assert!(
            (width - content.width()).abs() < 0.01 && (height - content.height()).abs() < 0.01,
            "{which}: the text node is {width} x {height}, not the content box {} x {}",
            content.width(),
            content.height()
        );
    }

    #[test]
    fn a_text_input_of_a_fixed_size_lays_its_text_node_out_in_its_content_box() {
        let (_harness, probe, _) = placed_input("hi", |s| {
            s.padding(4.0).border(1.0).width(200.0).height(30.0)
        });
        assert_text_node_fills_content_box(&probe, "a 200 x 30 input");
    }

    #[test]
    fn a_text_input_of_auto_height_lays_its_text_node_out_in_its_content_box() {
        let (_harness, probe, _) = placed_input("hi", |s| s.padding(4.0).border(1.0).width(200.0));
        assert_text_node_fills_content_box(&probe, "an input of auto height");
    }

    #[test]
    fn a_text_input_does_not_overflow_its_own_box() {
        let (_harness, probe, _) = placed_input("hi", |s| {
            s.padding(4.0).border(1.0).width(200.0).height(30.0)
        });
        let layout = probe
            .id
            .taffy_layout(probe.id.taffy_node())
            .expect("laid out");
        let (scroll_width, scroll_height) = (layout.scroll_width(), layout.scroll_height());
        assert!(
            scroll_width == 0.0 && scroll_height == 0.0,
            "a 200 x 30 input scrolls by {scroll_width} x {scroll_height}, not 0 x 0 \
             (scrollable overflow {:?})",
            layout.scrollable_overflow_rect
        );
    }

    #[test]
    fn the_caret_blinks_while_the_input_has_the_focus() {
        use crate::paint::PaintEntry;
        use std::time::Duration;
        const CARET: peniko::Color = peniko::Color::from_rgb8(1, 2, 3);
        let (mut harness, id, other) = input_to_highlight(|s| s.cursor_color(CARET));
        let drawn = |harness: &mut HeadlessHarness| {
            let record = harness.paint_record();
            let mut draws = record.draws_of(id);
            draws.any(
                |draw| matches!(draw, PaintEntry::Fill { brush, .. } if *brush == CARET.into()),
            )
        };
        let half = Duration::from_millis(super::CURSOR_BLINK_INTERVAL_MS / 2);
        assert!(drawn(&mut harness));
        for shown in [false, true, false] {
            harness.advance_clock(half);
            harness.settle().unwrap();
            assert_eq!(drawn(&mut harness), !shown, "half an interval early");
            harness.counts();
            harness.advance_clock(half);
            harness.settle().unwrap();
            assert_eq!(harness.counts().paints, 1, "the blink paints");
            assert_eq!(drawn(&mut harness), shown);
        }
        other.request_focus();
        harness.settle().unwrap();
        assert!(!drawn(&mut harness));
        harness.counts();
        harness.advance_clock(half * 6);
        harness.settle().unwrap();
        assert_eq!(
            harness.counts().paints,
            0,
            "nothing blinks without the focus"
        );
    }
}
