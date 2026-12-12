//! Core style property value trait and implementations.

use super::unit::LineHeightValue;
use parley::style::FontWeight;
use peniko::color::HueDirection;
use peniko::kurbo::{self, Affine, Stroke, Vec2};
use peniko::{Brush, Color, ColorStop, ColorStops, Gradient, InterpolationAlphaSpace};
use smallvec::SmallVec;
use std::fmt::Debug;
use std::rc::Rc;
use taffy::GridTemplateComponent;

#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;
#[cfg(target_arch = "wasm32")]
use web_time::Duration;

use taffy::style::{
    AlignContent, AlignItems, BoxSizing, Display, FlexDirection, FlexWrap, Overflow,
};
use taffy::{
    geometry::{MinMax, Size},
    prelude::{GridPlacement, Line},
    style::{LengthPercentage, MaxTrackSizingFunction, MinTrackSizingFunction},
};

use super::unit::{Length, LengthAuto, Pct, Pt};

use super::Style;

pub struct ContextValue<T> {
    pub(super) eval: Rc<dyn Fn(&Style) -> T>,
}

impl<T> Clone for ContextValue<T> {
    fn clone(&self) -> Self {
        Self {
            eval: self.eval.clone(),
        }
    }
}

impl<T> std::fmt::Debug for ContextValue<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ContextValue(..)")
    }
}

impl<T> PartialEq for ContextValue<T> {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.eval, &other.eval)
    }
}

impl<T> Eq for ContextValue<T> {}

impl<T> ContextValue<T> {
    pub(super) fn new(eval: impl Fn(&Style) -> T + 'static) -> Self {
        Self {
            eval: Rc::new(eval),
        }
    }

    pub fn resolve(&self, style: &Style) -> T {
        floem_reactive::Runtime::with_effect(style.effect_context.clone(), || {
            // todo use context
            (self.eval)(style)
        })
    }

    pub fn map<U>(self, f: impl Fn(T) -> U + 'static) -> ContextValue<U>
    where
        T: 'static,
    {
        let eval = self.eval;
        ContextValue::new(move |style| f(eval(style)))
    }
}

pub trait StylePropValue: Clone + PartialEq + Debug {
    fn interpolate(&self, _other: &Self, _value: f64) -> Option<Self> {
        None
    }

    /// Compute a content-based hash for this value.
    ///
    /// This hash is used for style caching - identical values should produce
    /// identical hashes. The default implementation uses the Debug representation,
    /// which works for most types but allocates. Types should override this
    /// for better performance.
    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = rustc_hash::FxHasher::default();
        let debug_str = format!("{:?}", self);
        debug_str.hash(&mut hasher);
        hasher.finish()
    }
}

/// Hash a type that implements `Hash` using FxHasher.
#[inline]
fn hash_value<T: std::hash::Hash>(val: &T) -> u64 {
    use std::hash::Hasher;
    let mut h = rustc_hash::FxHasher::default();
    val.hash(&mut h);
    h.finish()
}

/// Hash an f64 by its bit representation.
#[inline]
fn hash_f64(val: f64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = rustc_hash::FxHasher::default();
    val.to_bits().hash(&mut h);
    h.finish()
}

/// Hash an f32 by its bit representation.
#[inline]
fn hash_f32(val: f32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = rustc_hash::FxHasher::default();
    val.to_bits().hash(&mut h);
    h.finish()
}

impl StylePropValue for i32 {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        Some((*self as f64 + (*other as f64 - *self as f64) * value).round() as i32)
    }
    fn content_hash(&self) -> u64 {
        hash_value(self)
    }
}
impl StylePropValue for bool {
    fn content_hash(&self) -> u64 {
        hash_value(self)
    }
}
impl StylePropValue for f32 {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        Some(*self * (1.0 - value as f32) + *other * value as f32)
    }
    fn content_hash(&self) -> u64 {
        hash_f32(*self)
    }
}
impl StylePropValue for u16 {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        Some((*self as f64 + (*other as f64 - *self as f64) * value).round() as u16)
    }
    fn content_hash(&self) -> u64 {
        hash_value(self)
    }
}
impl StylePropValue for usize {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        Some((*self as f64 + (*other as f64 - *self as f64) * value).round() as usize)
    }
    fn content_hash(&self) -> u64 {
        hash_value(self)
    }
}
impl StylePropValue for f64 {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        Some(*self * (1.0 - value) + *other * value)
    }
    fn content_hash(&self) -> u64 {
        hash_f64(*self)
    }
}
// Taffy enums — use discriminant-based hashing (no Hash derive available).
// For simple enums with no data fields, discriminant alone is a perfect hash.
// For enums with data, we combine discriminant with field hashes.

impl StylePropValue for Overflow {
    fn content_hash(&self) -> u64 {
        hash_value(&std::mem::discriminant(self))
    }
}
impl StylePropValue for Display {
    fn content_hash(&self) -> u64 {
        hash_value(&std::mem::discriminant(self))
    }
}
/// How a view is placed, and whether it is the containing block of its absolute descendants.
///
/// floem keeps its own type rather than taffy's, so it only offers positions it lays out.
/// Sticky positioning is not one of them yet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Position {
    /// In its parent's flow, offset by its insets, and the containing block of its absolute
    /// children.
    #[default]
    Relative,
    /// Out of its parent's flow, placed by its insets within its containing block: the nearest
    /// ancestor that is not `Static`.
    Absolute,
    /// In its parent's flow with its insets ignored. Not a containing block, so its absolute
    /// children are placed against a farther ancestor, unless it has a transform.
    Static,
    /// Out of its parent's flow, placed by its insets within the window.
    Fixed,
}

impl From<Position> for taffy::style::Position {
    fn from(position: Position) -> Self {
        match position {
            Position::Relative => taffy::style::Position::Relative,
            Position::Absolute => taffy::style::Position::Absolute,
            Position::Static => taffy::style::Position::Static,
            Position::Fixed => taffy::style::Position::Fixed,
        }
    }
}

impl StylePropValue for Position {
    fn content_hash(&self) -> u64 {
        hash_value(&std::mem::discriminant(self))
    }
}
impl StylePropValue for FlexDirection {
    fn content_hash(&self) -> u64 {
        hash_value(&std::mem::discriminant(self))
    }
}
impl StylePropValue for FlexWrap {
    fn content_hash(&self) -> u64 {
        hash_value(&std::mem::discriminant(self))
    }
}
impl StylePropValue for AlignItems {
    fn content_hash(&self) -> u64 {
        hash_value(&(
            std::mem::discriminant(&self.keyword),
            std::mem::discriminant(&self.safety),
        ))
    }
}
impl StylePropValue for BoxSizing {
    fn content_hash(&self) -> u64 {
        hash_value(&std::mem::discriminant(self))
    }
}
impl StylePropValue for AlignContent {
    fn content_hash(&self) -> u64 {
        hash_value(&(
            std::mem::discriminant(&self.keyword),
            std::mem::discriminant(&self.safety),
        ))
    }
}
impl StylePropValue for GridTemplateComponent<String> {}
impl StylePropValue for MinTrackSizingFunction {}
impl StylePropValue for MaxTrackSizingFunction {}
impl<T: StylePropValue, M: StylePropValue> StylePropValue for MinMax<T, M> {
    fn content_hash(&self) -> u64 {
        hash_value(&(self.min.content_hash(), self.max.content_hash()))
    }
}
impl<T: StylePropValue> StylePropValue for Line<T> {
    fn content_hash(&self) -> u64 {
        hash_value(&(self.start.content_hash(), self.end.content_hash()))
    }
}
impl StylePropValue for taffy::GridAutoFlow {
    fn content_hash(&self) -> u64 {
        hash_value(&std::mem::discriminant(self))
    }
}
impl StylePropValue for GridPlacement {}

/// How the content of a replaced element, such as an img, should be resized to fit its container.
/// Corresponds to the CSS `object-fit` property.
/// See <https://developer.mozilla.org/en-US/docs/Web/CSS/object-fit>.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ObjectFit {
    /// The replaced content is sized to fill the element's content box.
    /// The entire object will completely fill the box.
    /// If the object's aspect ratio does not match the aspect ratio of its box,
    /// then the object will be stretched to fit.
    #[default]
    Fill,
    /// The replaced content is scaled to maintain its aspect ratio while fitting
    /// within the element's content box. The entire object is made to fill the box,
    /// while preserving its aspect ratio, so the object will be "letterboxed"
    /// if its aspect ratio does not match the aspect ratio of the box.
    Contain,
    /// The content is sized to maintain its aspect ratio while filling the element's
    /// entire content box. If the object's aspect ratio does not match the aspect
    /// ratio of its box, then the object will be clipped to fit.
    Cover,
    /// The content is sized as if none or contain were specified, whichever would
    /// result in a smaller concrete object size.
    ScaleDown,
    /// The replaced content is not resized.
    None,
}

/// Where the content of a replaced element should be positioned inside its container.
/// Corresponds to common CSS `object-position` keyword combinations.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ObjectPosition {
    /// Align content to the top-left corner.
    TopLeft,
    /// Align content to the top edge and center horizontally.
    Top,
    /// Align content to the top-right corner.
    TopRight,
    /// Align content to the left edge and center vertically.
    Left,
    /// Center content both horizontally and vertically.
    #[default]
    Center,
    /// Align content to the right edge and center vertically.
    Right,
    /// Align content to the bottom-left corner.
    BottomLeft,
    /// Align content to the bottom edge and center horizontally.
    Bottom,
    /// Align content to the bottom-right corner.
    BottomRight,
    /// Position content using explicit horizontal and vertical offsets.
    ///
    /// Percentage values are resolved against the remaining free space on each axis,
    /// matching CSS object-position behavior.
    Custom(super::Length, super::Length),
}

impl StylePropValue for ObjectFit {
    fn content_hash(&self) -> u64 {
        hash_value(self)
    }
}

impl StylePropValue for ObjectPosition {
    fn content_hash(&self) -> u64 {
        hash_value(&std::mem::discriminant(self))
    }
}

impl<A: smallvec::Array> StylePropValue for SmallVec<A>
where
    <A as smallvec::Array>::Item: StylePropValue,
{
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        self.iter().zip(other.iter()).try_fold(
            SmallVec::with_capacity(self.len()),
            |mut acc, (v1, v2)| {
                if let Some(interpolated) = v1.interpolate(v2, value) {
                    acc.push(interpolated);
                    Some(acc)
                } else {
                    None
                }
            },
        )
    }

    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        self.len().hash(&mut h);
        for item in self.iter() {
            item.content_hash().hash(&mut h);
        }
        h.finish()
    }
}
impl StylePropValue for String {
    fn content_hash(&self) -> u64 {
        hash_value(self)
    }
}
impl StylePropValue for FontWeight {
    fn content_hash(&self) -> u64 {
        hash_f32(self.value())
    }
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        self.value()
            .interpolate(&other.value(), value)
            .map(FontWeight::new)
    }
}
impl StylePropValue for parley::style::FontStyle {
    fn content_hash(&self) -> u64 {
        hash_value(&std::mem::discriminant(self))
    }
}
impl StylePropValue for parley::Alignment {
    fn content_hash(&self) -> u64 {
        hash_value(&std::mem::discriminant(self))
    }
}
impl StylePropValue for LineHeightValue {
    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        std::mem::discriminant(self).hash(&mut h);
        match self {
            LineHeightValue::Normal(v) => v.to_bits().hash(&mut h),
            LineHeightValue::Pt(v) => v.to_bits().hash(&mut h),
        }
        h.finish()
    }
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        match (self, other) {
            (LineHeightValue::Normal(v1), LineHeightValue::Normal(v2)) => {
                v1.interpolate(v2, value).map(LineHeightValue::Normal)
            }
            (LineHeightValue::Pt(v1), LineHeightValue::Pt(v2)) => {
                v1.interpolate(v2, value).map(LineHeightValue::Pt)
            }
            _ => None,
        }
    }
}
impl StylePropValue for Size<LengthPercentage> {}

#[cfg(feature = "localization")]
impl StylePropValue for unic_langid::LanguageIdentifier {
    fn interpolate(&self, _other: &Self, _value: f64) -> Option<Self> {
        None
    }
}

impl<T: StylePropValue> StylePropValue for Option<T> {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        self.as_ref().and_then(|this| {
            other
                .as_ref()
                .and_then(|other| this.interpolate(other, value).map(Some))
        })
    }

    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        match self {
            Some(v) => {
                1u8.hash(&mut h);
                v.content_hash().hash(&mut h);
            }
            None => 0u8.hash(&mut h),
        }
        h.finish()
    }
}
impl<T: StylePropValue + 'static> StylePropValue for Vec<T> {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        self.iter().zip(other.iter()).try_fold(
            Vec::with_capacity(self.len()),
            |mut acc, (v1, v2)| {
                if let Some(interpolated) = v1.interpolate(v2, value) {
                    acc.push(interpolated);
                    Some(acc)
                } else {
                    None
                }
            },
        )
    }

    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        self.len().hash(&mut h);
        for item in self {
            item.content_hash().hash(&mut h);
        }
        h.finish()
    }
}
impl StylePropValue for Pt {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        self.0.interpolate(&other.0, value).map(Pt)
    }
    fn content_hash(&self) -> u64 {
        hash_f64(self.0)
    }
}
#[allow(deprecated)]
impl StylePropValue for super::unit::Px {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        self.0.interpolate(&other.0, value).map(super::unit::Px)
    }
    fn content_hash(&self) -> u64 {
        hash_f64(self.0)
    }
}
impl StylePropValue for Pct {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        self.0.interpolate(&other.0, value).map(Pct)
    }
    fn content_hash(&self) -> u64 {
        hash_f64(self.0)
    }
}
impl StylePropValue for LengthAuto {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        match (self, other) {
            (Self::Pt(v1), Self::Pt(v2)) => Some(Self::Pt(v1 + (v2 - v1) * value)),
            (Self::Pct(v1), Self::Pct(v2)) => Some(Self::Pct(v1 + (v2 - v1) * value)),
            (Self::Em(v1), Self::Em(v2)) => Some(Self::Em(v1 + (v2 - v1) * value)),
            (Self::Lh(v1), Self::Lh(v2)) => Some(Self::Lh(v1 + (v2 - v1) * value)),
            (Self::Auto, Self::Auto) => Some(Self::Auto),
            // TODO: Figure out some way to get in the relevant layout information in order to interpolate between pixels and percent
            _ => None,
        }
    }
    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        std::mem::discriminant(self).hash(&mut h);
        match self {
            Self::Pt(v) | Self::Pct(v) | Self::Em(v) | Self::Lh(v) => v.to_bits().hash(&mut h),
            Self::Auto => {}
        }
        h.finish()
    }
}
#[allow(deprecated)]
impl StylePropValue for super::unit::PxPctAuto {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        match (self, other) {
            (Self::Px(v1), Self::Px(v2)) => Some(Self::Px(v1 + (v2 - v1) * value)),
            (Self::Pct(v1), Self::Pct(v2)) => Some(Self::Pct(v1 + (v2 - v1) * value)),
            (Self::Auto, Self::Auto) => Some(Self::Auto),
            _ => None,
        }
    }
    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        std::mem::discriminant(self).hash(&mut h);
        match self {
            Self::Px(v) | Self::Pct(v) => v.to_bits().hash(&mut h),
            Self::Auto => {}
        }
        h.finish()
    }
}
impl StylePropValue for Length {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        match (self, other) {
            (Self::Pt(v1), Self::Pt(v2)) => Some(Self::Pt(v1 + (v2 - v1) * value)),
            (Self::Pct(v1), Self::Pct(v2)) => Some(Self::Pct(v1 + (v2 - v1) * value)),
            (Self::Em(v1), Self::Em(v2)) => Some(Self::Em(v1 + (v2 - v1) * value)),
            (Self::Lh(v1), Self::Lh(v2)) => Some(Self::Lh(v1 + (v2 - v1) * value)),
            // TODO: Figure out some way to get in the relevant layout information in order to interpolate between pixels and percent
            _ => None,
        }
    }
    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        std::mem::discriminant(self).hash(&mut h);
        match self {
            Self::Pt(v) | Self::Pct(v) | Self::Em(v) | Self::Lh(v) => v.to_bits().hash(&mut h),
        }
        h.finish()
    }
}
#[allow(deprecated)]
impl StylePropValue for super::unit::PxPct {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        match (self, other) {
            (Self::Px(v1), Self::Px(v2)) => Some(Self::Px(v1 + (v2 - v1) * value)),
            (Self::Pct(v1), Self::Pct(v2)) => Some(Self::Pct(v1 + (v2 - v1) * value)),
            _ => None,
        }
    }
    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        std::mem::discriminant(self).hash(&mut h);
        match self {
            Self::Px(v) | Self::Pct(v) => v.to_bits().hash(&mut h),
        }
        h.finish()
    }
}

impl StylePropValue for Color {
    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        for c in self.components {
            c.to_bits().hash(&mut h);
        }
        h.finish()
    }

    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        Some(self.lerp(*other, value as f32, HueDirection::default()))
    }
}

impl StylePropValue for Gradient {
    fn interpolate(&self, _other: &Self, _value: f64) -> Option<Self> {
        None
    }

    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        std::mem::discriminant(&self.kind).hash(&mut h);
        for stop in self.stops.iter() {
            stop.offset.to_bits().hash(&mut h);
            for c in stop.color.components {
                c.to_bits().hash(&mut h);
            }
        }
        h.finish()
    }
}

// this is a convenience wrapper so border/outline setters can accept numeric widths.
#[derive(Clone, Debug, Default)]
pub struct StrokeWrap(pub Stroke);
impl StrokeWrap {
    pub fn new(width: f64) -> Self {
        Self(Stroke::new(width))
    }
}

impl From<Stroke> for StrokeWrap {
    fn from(value: Stroke) -> Self {
        Self(value)
    }
}
impl From<f32> for StrokeWrap {
    fn from(value: f32) -> Self {
        Self(Stroke::new(value.into()))
    }
}
impl From<f64> for StrokeWrap {
    fn from(value: f64) -> Self {
        Self(Stroke::new(value))
    }
}
impl From<i32> for StrokeWrap {
    fn from(value: i32) -> Self {
        Self(Stroke::new(value.into()))
    }
}

impl StylePropValue for Stroke {
    fn content_hash(&self) -> u64 {
        hash_f64(self.width)
    }
}
impl StylePropValue for Brush {
    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        std::mem::discriminant(self).hash(&mut h);
        match self {
            Brush::Solid(c) => {
                for comp in c.components {
                    comp.to_bits().hash(&mut h);
                }
            }
            Brush::Gradient(g) => g.content_hash().hash(&mut h),
            Brush::Image(_) => {}
        }
        h.finish()
    }

    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        match (self, other) {
            (Brush::Solid(color), Brush::Solid(other)) => Some(Self::Solid(color.lerp(
                *other,
                value as f32,
                HueDirection::default(),
            ))),
            (Brush::Gradient(gradient), Brush::Solid(solid)) => {
                let interpolated_stops: Vec<ColorStop> = gradient
                    .stops
                    .iter()
                    .map(|stop| {
                        let interpolated_color = stop.color.to_alpha_color().lerp(
                            *solid,
                            value as f32,
                            HueDirection::default(),
                        );
                        ColorStop::from((stop.offset, interpolated_color))
                    })
                    .collect();
                Some(Brush::Gradient(Gradient {
                    kind: gradient.kind,
                    extend: gradient.extend,
                    interpolation_cs: gradient.interpolation_cs,
                    hue_direction: gradient.hue_direction,
                    stops: ColorStops::from(&*interpolated_stops),
                    interpolation_alpha_space: InterpolationAlphaSpace::Premultiplied,
                }))
            }
            (Brush::Solid(solid), Brush::Gradient(gradient)) => {
                let interpolated_stops: Vec<ColorStop> = gradient
                    .stops
                    .iter()
                    .map(|stop| {
                        let interpolated_color = solid.lerp(
                            stop.color.to_alpha_color(),
                            value as f32,
                            HueDirection::default(),
                        );
                        ColorStop::from((stop.offset, interpolated_color))
                    })
                    .collect();
                Some(Brush::Gradient(Gradient {
                    kind: gradient.kind,
                    extend: gradient.extend,
                    interpolation_cs: gradient.interpolation_cs,
                    hue_direction: gradient.hue_direction,
                    stops: ColorStops::from(&*interpolated_stops),
                    interpolation_alpha_space: InterpolationAlphaSpace::Premultiplied,
                }))
            }

            (Brush::Gradient(gradient1), Brush::Gradient(gradient2)) => {
                gradient1.interpolate(gradient2, value).map(Brush::Gradient)
            }
            _ => None,
        }
    }
}
impl StylePropValue for Duration {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        self.as_secs_f64()
            .interpolate(&other.as_secs_f64(), value)
            .map(Duration::from_secs_f64)
    }

    fn content_hash(&self) -> u64 {
        hash_value(self)
    }
}

impl StylePropValue for super::Angle {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        Some(self.lerp(other, value))
    }
    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        std::mem::discriminant(self).hash(&mut h);
        match self {
            super::Angle::Deg(v) | super::Angle::Rad(v) => v.to_bits().hash(&mut h),
        }
        h.finish()
    }
}

impl StylePropValue for super::AnchorAbout {
    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        Some(Self {
            x: self.x + (other.x - self.x) * value,
            y: self.y + (other.y - self.y) * value,
        })
    }
    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        self.x.to_bits().hash(&mut h);
        self.y.to_bits().hash(&mut h);
        h.finish()
    }
}

impl StylePropValue for kurbo::Rect {
    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = rustc_hash::FxHasher::default();
        self.x0.to_bits().hash(&mut h);
        self.y0.to_bits().hash(&mut h);
        self.x1.to_bits().hash(&mut h);
        self.y1.to_bits().hash(&mut h);
        h.finish()
    }

    fn interpolate(&self, other: &Self, value: f64) -> Option<Self> {
        let lerp = |a: f64, b: f64| a + (b - a) * value;

        Some(Self {
            x0: lerp(self.x0, other.x0),
            y0: lerp(self.y0, other.y0),
            x1: lerp(self.x1, other.x1),
            y1: lerp(self.y1, other.y1),
        })
    }
}

impl StylePropValue for Affine {
    fn interpolate(&self, other: &Self, t: f64) -> Option<Self> {
        Some(self.lerp(other, t))
    }

    fn content_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = rustc_hash::FxHasher::default();

        let coeffs = self.as_coeffs();
        for coeff in coeffs {
            coeff.to_bits().hash(&mut hasher);
        }

        hasher.finish()
    }
}

/// Interpolation between affine transforms.
pub trait AffineLerp {
    /// Splits the linear part into its scale along each axis and its rotation in radians.
    fn svd(self) -> (Vec2, f64);

    /// Linearly interpolate between two affine transforms.
    ///
    /// This implements the CSS Transforms interpolation algorithm:
    /// - Decompose both transforms into translation, rotation, and scale components
    /// - Interpolate each component separately
    /// - Recompose the result
    ///
    /// `t` should be in the range [0.0, 1.0] where:
    /// - t = 0.0 returns `self`
    /// - t = 1.0 returns `other`
    /// - t = 0.5 returns the midpoint
    fn lerp(&self, other: &Affine, t: f64) -> Affine;
}

impl AffineLerp for Affine {
    fn svd(self) -> (Vec2, f64) {
        let [a, b, c, d, _, _] = self.as_coeffs();
        let a2 = a * a;
        let b2 = b * b;
        let c2 = c * c;
        let d2 = d * d;
        let ab = a * b;
        let cd = c * d;
        let angle = 0.5 * (2.0 * (ab + cd)).atan2(a2 - b2 + c2 - d2);
        let s1 = a2 + b2 + c2 + d2;
        let s2 = ((a2 - b2 + c2 - d2).powi(2) + 4.0 * (ab + cd).powi(2)).sqrt();
        (
            Vec2 {
                x: (0.5 * (s1 + s2)).sqrt(),
                y: (0.5 * (s1 - s2)).sqrt(),
            },
            angle,
        )
    }

    fn lerp(&self, other: &Affine, t: f64) -> Affine {
        // Extract translations
        let trans_a = self.translation();
        let trans_b = other.translation();

        // Remove translations to get the linear parts
        let linear_a = self.with_translation(Vec2::ZERO);
        let linear_b = other.with_translation(Vec2::ZERO);

        // Decompose into scale and rotation using SVD
        let (scale_a, rotation_a) = linear_a.svd();
        let (scale_b, rotation_b) = linear_b.svd();

        // Interpolate translation
        let trans = Vec2 {
            x: trans_a.x + (trans_b.x - trans_a.x) * t,
            y: trans_a.y + (trans_b.y - trans_a.y) * t,
        };

        // Interpolate scale
        let scale = Vec2 {
            x: scale_a.x + (scale_b.x - scale_a.x) * t,
            y: scale_a.y + (scale_b.y - scale_a.y) * t,
        };

        // Interpolate rotation (taking the shorter path)
        let mut angle_diff = rotation_b - rotation_a;
        // Normalize to [-π, π] to take the shorter rotation path
        while angle_diff > std::f64::consts::PI {
            angle_diff -= 2.0 * std::f64::consts::PI;
        }
        while angle_diff < -std::f64::consts::PI {
            angle_diff += 2.0 * std::f64::consts::PI;
        }
        let rotation = rotation_a + angle_diff * t;

        // Recompose: rotate -> scale -> translate
        Affine::rotate(rotation)
            .then_scale_non_uniform(scale.x, scale.y)
            .then_translate(trans)
    }
}

#[cfg(test)]
mod affine_lerp_tests {
    use super::*;
    use peniko::kurbo::Point;

    #[test]
    fn test_lerp_identity() {
        let a = Affine::IDENTITY;
        let b = Affine::translate(Vec2::new(100.0, 50.0));

        let result = a.lerp(&b, 0.0);
        assert_eq!(result.as_coeffs(), a.as_coeffs());

        let result = a.lerp(&b, 1.0);
        assert_eq!(result.as_coeffs(), b.as_coeffs());
    }

    #[test]
    fn test_lerp_translation() {
        let a = Affine::translate(Vec2::new(0.0, 0.0));
        let b = Affine::translate(Vec2::new(100.0, 50.0));

        let result = a.lerp(&b, 0.5);
        let trans = result.translation();
        assert!((trans.x - 50.0).abs() < 1e-10);
        assert!((trans.y - 25.0).abs() < 1e-10);
    }

    #[test]
    fn test_lerp_rotation() {
        let a = Affine::rotate(0.0);
        let b = Affine::rotate(std::f64::consts::PI / 2.0);

        let result = a.lerp(&b, 0.5);
        // Should be rotated by π/4
        let point = result * Point::new(1.0, 0.0);
        let expected_angle = std::f64::consts::PI / 4.0;
        assert!((point.x - expected_angle.cos()).abs() < 1e-10);
        assert!((point.y - expected_angle.sin()).abs() < 1e-10);
    }

    #[test]
    fn test_lerp_scale() {
        let a = Affine::scale(1.0);
        let b = Affine::scale(2.0);

        let result = a.lerp(&b, 0.5);
        let point = result * Point::new(1.0, 1.0);
        assert!((point.x - 1.5).abs() < 1e-10);
        assert!((point.y - 1.5).abs() < 1e-10);
    }
}

/// Internal storage for style property values in the style map.
///
/// Unlike `StyleValue<T>` which is used in the public API, `StyleMapValue<T>`
/// is the internal representation stored in the style hashmap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StyleMapValue<T> {
    /// Value inserted by animation interpolation
    Animated(T),
    /// Value set directly
    Val(T),
    /// Value resolved from inherited context when the property is read.
    Context(ContextValue<T>),
    /// Use the default value for the style, typically from the underlying `ComputedStyle`
    Unset,
}

/// The value for a [`Style`] property in the public API.
///
/// This represents the result of reading a style property, with additional
/// states like `Base` that indicate inheritance from parent styles.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum StyleValue<T> {
    /// Value resolved from inherited context when the property is read.
    Context(ContextValue<T>),
    /// Value inserted by animation interpolation
    Animated(T),
    /// Value set directly
    Val(T),
    /// Use the default value for the style, typically from the underlying `ComputedStyle`.
    Unset,
    /// Use whatever the base style is. For an overriding style like hover, this uses the base
    /// style. For the base style, this is equivalent to `Unset`.
    #[default]
    Base,
}

impl<T: 'static> StyleValue<T> {
    pub fn map<U>(self, f: impl Fn(T) -> U + 'static) -> StyleValue<U> {
        match self {
            Self::Context(x) => StyleValue::Context(x.map(f)),
            Self::Val(x) => StyleValue::Val(f(x)),
            Self::Animated(x) => StyleValue::Animated(f(x)),
            Self::Unset => StyleValue::Unset,
            Self::Base => StyleValue::Base,
        }
    }

    pub fn unwrap_or(self, default: T) -> T {
        match self {
            Self::Context(_) => default,
            Self::Val(x) => x,
            Self::Animated(x) => x,
            Self::Unset => default,
            Self::Base => default,
        }
    }

    pub fn unwrap_or_else(self, f: impl FnOnce() -> T) -> T {
        match self {
            Self::Context(_) => f(),
            Self::Val(x) => x,
            Self::Animated(x) => x,
            Self::Unset => f(),
            Self::Base => f(),
        }
    }

    pub fn as_mut(&mut self) -> Option<&mut T> {
        match self {
            Self::Context(_) => None,
            Self::Val(x) => Some(x),
            Self::Animated(x) => Some(x),
            Self::Unset => None,
            Self::Base => None,
        }
    }
}

impl<T> From<T> for StyleValue<T> {
    fn from(x: T) -> Self {
        Self::Val(x)
    }
}

impl<T> From<ContextValue<T>> for StyleValue<T> {
    fn from(x: ContextValue<T>) -> Self {
        Self::Context(x)
    }
}

#[cfg(test)]
mod alignment_hash_tests {
    use super::*;

    fn assert_distinct_hashes<T: StylePropValue>(values: &[T], kind: &str) {
        for (i, a) in values.iter().enumerate() {
            for b in &values[i + 1..] {
                assert_ne!(
                    a.content_hash(),
                    b.content_hash(),
                    "{kind}: {a:?} and {b:?} hash alike, so a style change between them is missed"
                );
            }
        }
    }

    #[test]
    fn distinct_align_items_hash_apart() {
        use taffy::style::{AlignItems as A, AlignItemsKeyword, AlignmentSafety};
        assert_distinct_hashes(
            &[
                A::NORMAL,
                A::START,
                A::END,
                A::FLEX_START,
                A::FLEX_END,
                A::SELF_START,
                A::SELF_END,
                A::CENTER,
                A::BASELINE,
                A::STRETCH,
                A::SAFE_START,
                A::SAFE_END,
                A::SAFE_FLEX_START,
                A::SAFE_FLEX_END,
                A::SAFE_CENTER,
                A::SAFE_SELF_START,
                A::SAFE_SELF_END,
                A {
                    keyword: AlignItemsKeyword::Start,
                    safety: AlignmentSafety::Unsafe,
                },
                A {
                    keyword: AlignItemsKeyword::Center,
                    safety: AlignmentSafety::Unsafe,
                },
            ],
            "AlignItems",
        );
    }

    #[test]
    fn distinct_align_content_hash_apart() {
        use taffy::style::{AlignContent as A, AlignContentKeyword, AlignmentSafety};
        assert_distinct_hashes(
            &[
                A::NORMAL,
                A::START,
                A::END,
                A::FLEX_START,
                A::FLEX_END,
                A::CENTER,
                A::STRETCH,
                A::SPACE_BETWEEN,
                A::SPACE_EVENLY,
                A::SPACE_AROUND,
                A::SAFE_START,
                A::SAFE_END,
                A::SAFE_FLEX_START,
                A::SAFE_FLEX_END,
                A::SAFE_CENTER,
                A {
                    keyword: AlignContentKeyword::Start,
                    safety: AlignmentSafety::Unsafe,
                },
                A {
                    keyword: AlignContentKeyword::Center,
                    safety: AlignmentSafety::Unsafe,
                },
            ],
            "AlignContent",
        );
    }
}
