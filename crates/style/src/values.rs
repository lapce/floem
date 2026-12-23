//! Core style property value trait and implementations.

use super::unit::LineHeightValue;
use parley::style::FontWeight;
use peniko::color::{DynamicColor, HueDirection};
use peniko::kurbo::{self, Affine, Stroke, Vec2};
use peniko::{
    Brush, Color, ColorStop, ColorStops, Gradient, GradientKind, ImageBrush, ImageData,
    ImageSampler, InterpolationAlphaSpace, LinearGradientPosition, RadialGradientPosition,
    SweepGradientPosition,
};
use smallvec::SmallVec;
use std::fmt::Debug;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use taffy::GridTemplateComponent;

#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;
#[cfg(target_arch = "wasm32")]
use web_time::Duration;

use taffy::style::{
    AlignContent, AlignItems, BoxSizing, Display, FlexDirection, FlexWrap, Overflow, Position,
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

    /// A hash of the closure's identity, which is what equality compares.
    pub(super) fn identity_hash(&self) -> u64 {
        hash_value(&Rc::as_ptr(&self.eval).cast::<()>())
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
    /// The style cache takes two styles whose values hash alike for the same style, so two values
    /// that differ must hash differently, and equal values should hash alike or they never share
    /// an entry. A part held by reference can be hashed by its address: the cache keeps the value
    /// alive while it compares others to it.
    ///
    /// The default hashes the `Debug` text. A type whose `Debug` leaves a part out needs a hash
    /// of its own, or a view can get the style of another whose value differs in that part.
    /// Hashing the text also allocates, so a hash of its own is faster for any type.
    fn content_hash(&self) -> u64 {
        let mut hasher = rustc_hash::FxHasher::default();
        let debug_str = format!("{:?}", self);
        debug_str.hash(&mut hasher);
        hasher.finish()
    }
}

/// Hash a type that implements `Hash` using FxHasher.
#[inline]
pub(super) fn hash_value<T: Hash>(val: &T) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    val.hash(&mut h);
    h.finish()
}

/// Hash an f64 by its bit representation.
#[inline]
fn hash_f64(val: f64) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    val.to_bits().hash(&mut h);
    h.finish()
}

/// Hash an f32 by its bit representation.
#[inline]
fn hash_f32(val: f32) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    val.to_bits().hash(&mut h);
    h.finish()
}

/// Hash a fixed number of f64s, in order.
///
/// Each is hashed before it is mixed in. A round f64 ends in 40 or more zero bits, and FxHasher
/// carries those through, so mixing the raw bits of several makes values collide.
#[inline]
fn hash_f64s<const N: usize>(values: [f64; N]) -> u64 {
    hash_value(&values.map(hash_f64))
}

/// Implements [`StylePropValue`] for enums without fields. The cast does not compile for an enum
/// with fields, whose discriminant would not be all of its value.
macro_rules! plain_enums {
    ($($name:ty),* $(,)?) => {$(
        impl StylePropValue for $name {
            fn content_hash(&self) -> u64 {
                hash_value(&(*self as u8))
            }
        }
    )*};
}
pub(super) use plain_enums;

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
plain_enums!(
    Overflow,
    Display,
    Position,
    FlexDirection,
    FlexWrap,
    BoxSizing,
    ObjectFit,
    taffy::GridAutoFlow,
    parley::Alignment,
    super::unit::TextBoxEdge,
);
impl StylePropValue for AlignItems {
    fn content_hash(&self) -> u64 {
        let Self { keyword, safety } = *self;
        hash_value(&(keyword as u8, safety as u8))
    }
}
impl StylePropValue for AlignContent {
    fn content_hash(&self) -> u64 {
        let Self { keyword, safety } = *self;
        hash_value(&(keyword as u8, safety as u8))
    }
}
impl StylePropValue for GridTemplateComponent<String> {}
impl StylePropValue for MinTrackSizingFunction {}
impl StylePropValue for MaxTrackSizingFunction {}
impl<T: StylePropValue, M: StylePropValue> StylePropValue for MinMax<T, M> {
    fn content_hash(&self) -> u64 {
        let Self { min, max } = self;
        hash_value(&(min.content_hash(), max.content_hash()))
    }
}
impl<T: StylePropValue> StylePropValue for Line<T> {
    fn content_hash(&self) -> u64 {
        let Self { start, end } = self;
        hash_value(&(start.content_hash(), end.content_hash()))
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

impl StylePropValue for ObjectPosition {
    fn content_hash(&self) -> u64 {
        let kind = std::mem::discriminant(self);
        match self {
            Self::TopLeft
            | Self::Top
            | Self::TopRight
            | Self::Left
            | Self::Center
            | Self::Right
            | Self::BottomLeft
            | Self::Bottom
            | Self::BottomRight => hash_value(&kind),
            Self::Custom(x, y) => hash_value(&(kind, x.content_hash(), y.content_hash())),
        }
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
        let kind = std::mem::discriminant(self);
        match self {
            Self::Normal | Self::Italic => hash_value(&kind),
            Self::Oblique(angle) => hash_value(&(kind, angle.content_hash())),
        }
    }
}
impl StylePropValue for LineHeightValue {
    fn content_hash(&self) -> u64 {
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
        let Self {
            kind,
            extend,
            interpolation_cs,
            hue_direction,
            interpolation_alpha_space,
            stops: ColorStops(stops),
        } = self;
        let kind_hash = match *kind {
            GradientKind::Linear(LinearGradientPosition { start, end }) => {
                hash_f64s([start.x, start.y, end.x, end.y])
            }
            GradientKind::Radial(RadialGradientPosition {
                start_center,
                start_radius,
                end_center,
                end_radius,
            }) => hash_f64s([
                start_center.x,
                start_center.y,
                start_radius.into(),
                end_center.x,
                end_center.y,
                end_radius.into(),
            ]),
            GradientKind::Sweep(SweepGradientPosition {
                center,
                start_angle,
                end_angle,
            }) => hash_f64s([center.x, center.y, start_angle.into(), end_angle.into()]),
        };
        let mut stops_hash = rustc_hash::FxHasher::default();
        stops.len().hash(&mut stops_hash);
        for ColorStop { offset, color } in stops {
            let DynamicColor {
                cs,
                flags,
                components,
            } = color;
            offset.to_bits().hash(&mut stops_hash);
            (cs, flags).hash(&mut stops_hash);
            components.map(f32::to_bits).hash(&mut stops_hash);
        }
        hash_value(&(
            std::mem::discriminant(kind),
            kind_hash,
            *extend as u8,
            interpolation_cs,
            std::mem::discriminant(hue_direction),
            interpolation_alpha_space,
            stops_hash.finish(),
        ))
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
impl From<Pt> for StrokeWrap {
    fn from(value: Pt) -> Self {
        Self(Stroke::new(value.0))
    }
}
impl From<i32> for StrokeWrap {
    fn from(value: i32) -> Self {
        Self(Stroke::new(value.into()))
    }
}

impl StylePropValue for Stroke {
    fn content_hash(&self) -> u64 {
        let Self {
            width,
            join,
            miter_limit,
            start_cap,
            end_cap,
            dash_pattern,
            dash_offset,
        } = self;
        hash_value(&(
            hash_f64s([*width, *miter_limit, *dash_offset]),
            (*join as u8, *start_cap as u8, *end_cap as u8),
            dash_pattern.content_hash(),
        ))
    }
}
impl StylePropValue for Brush {
    fn content_hash(&self) -> u64 {
        let mut h = rustc_hash::FxHasher::default();
        std::mem::discriminant(self).hash(&mut h);
        match self {
            Brush::Solid(c) => {
                for comp in c.components {
                    comp.to_bits().hash(&mut h);
                }
            }
            Brush::Gradient(g) => g.content_hash().hash(&mut h),
            Brush::Image(ImageBrush { image, sampler }) => {
                let ImageData {
                    data,
                    format,
                    alpha_type,
                    width,
                    height,
                } = image;
                let ImageSampler {
                    x_extend,
                    y_extend,
                    quality,
                    alpha,
                } = sampler;
                // `Blob`'s equality is its id's.
                (data.id(), width, height).hash(&mut h);
                (std::mem::discriminant(format), *alpha_type as u8).hash(&mut h);
                (*x_extend as u8, *y_extend as u8, *quality as u8).hash(&mut h);
                alpha.to_bits().hash(&mut h);
            }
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
        let Self { x, y } = *self;
        hash_f64s([x, y])
    }
}

impl StylePropValue for kurbo::Rect {
    fn content_hash(&self) -> u64 {
        let Self { x0, y0, x1, y1 } = *self;
        hash_f64s([x0, y0, x1, y1])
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
        hash_f64s(self.as_coeffs())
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

#[cfg(test)]
mod content_hash_tests {
    use std::collections::HashSet;
    use std::sync::Arc;

    use parley::style::{FontStyle, OverflowWrap, WordBreak};
    use peniko::color::{ColorSpaceTag, HueDirection, palette::css};
    use peniko::kurbo::{Cap, Join, Point};
    use peniko::{
        Blob, Extend, ImageAlphaType, ImageBrush, ImageData, ImageFormat, ImageQuality,
        ImageSampler,
    };
    use taffy::style_helpers::{auto, fr, length, max_content, min_content, minmax, percent};

    use super::*;
    use crate::components::Focus;
    use crate::unit::TextBoxEdge;
    use crate::*;

    /// Checks that `values`, each different from the others, hash differently, and that each
    /// hashes as its clone does.
    fn distinct<T: StylePropValue>(what: &str, values: impl IntoIterator<Item = T>) {
        let values: Vec<T> = values.into_iter().collect();
        assert!(values.len() > 1, "{what}: nothing to compare");
        let mut alike = Vec::new();
        for (i, a) in values.iter().enumerate() {
            assert_eq!(a.content_hash(), a.clone().content_hash(), "{what}: {a:?}");
            for b in &values[i + 1..] {
                assert!(a != b, "{what}: listed twice: {a:?}");
                if a.content_hash() == b.content_hash() {
                    alike.push(format!("{a:?} and {b:?}"));
                }
            }
        }
        assert!(alike.is_empty(), "{what}: these hash alike: {alike:#?}");
    }

    fn strokes() -> Vec<Stroke> {
        let plain = Stroke::new(2.0);
        vec![
            plain.clone(),
            Stroke::new(3.0),
            plain.clone().with_join(Join::Bevel),
            plain.clone().with_miter_limit(9.0),
            plain.clone().with_start_cap(Cap::Butt),
            plain.clone().with_end_cap(Cap::Butt),
            plain.clone().with_dashes(0.0, [3.0]),
            plain.clone().with_dashes(1.0, [3.0]),
            plain.clone().with_dashes(0.0, [0.0, 3.0]),
            plain.clone().with_dashes(0.0, [3.0, 0.0]),
            plain.with_dashes(0.0, [3.0, 3.0]),
        ]
    }

    fn gradients() -> Vec<Gradient> {
        let stops = [css::RED, css::BLUE];
        let linear =
            |start: (f64, f64), end: (f64, f64)| Gradient::new_linear(start, end).with_stops(stops);
        let radial = |from: (f64, f64), r0: f32, to: (f64, f64), r1: f32| {
            Gradient::new_two_point_radial(from, r0, to, r1).with_stops(stops)
        };
        let sweep = |center: (f64, f64), start: f32, end: f32| {
            Gradient::new_sweep(center, start, end).with_stops(stops)
        };
        let plain = linear((0.0, 0.0), (100.0, 0.0));
        let mut premultiplied = plain.clone();
        premultiplied.interpolation_alpha_space = InterpolationAlphaSpace::Unpremultiplied;
        let mut named_stop = plain.clone();
        named_stop.stops[0].color = peniko::color::parse_color("red").unwrap();
        let mut other_space = plain.clone();
        other_space.stops[0].color.cs = ColorSpaceTag::DisplayP3;
        let mut moved_stop = plain.clone();
        moved_stop.stops[0].offset = 0.5;
        vec![
            plain.clone(),
            linear((1.0, 0.0), (100.0, 0.0)),
            linear((0.0, 1.0), (100.0, 0.0)),
            linear((0.0, 0.0), (0.0, 100.0)),
            linear((0.0, 0.0), (100.0, 100.0)),
            radial((0.0, 0.0), 1.0, (0.0, 0.0), 5.0),
            radial((2.0, 0.0), 1.0, (0.0, 0.0), 5.0),
            radial((0.0, 0.0), 2.0, (0.0, 0.0), 5.0),
            radial((0.0, 0.0), 1.0, (0.0, 2.0), 5.0),
            radial((0.0, 0.0), 1.0, (0.0, 0.0), 6.0),
            sweep((0.0, 0.0), 0.0, 1.0),
            sweep((0.0, 2.0), 0.0, 1.0),
            sweep((0.0, 0.0), 0.5, 1.0),
            sweep((0.0, 0.0), 0.0, 2.0),
            plain.clone().with_extend(Extend::Repeat),
            plain.clone().with_interpolation_cs(ColorSpaceTag::Oklab),
            plain.clone().with_hue_direction(HueDirection::Longer),
            premultiplied,
            named_stop,
            other_space,
            moved_stop,
            plain.clone().with_stops([css::RED, css::GREEN]),
            plain.clone().with_stops([css::RED, css::BLUE, css::BLUE]),
            plain.clone().with_stops([css::TRANSPARENT]),
            plain.with_stops([css::TRANSPARENT, css::TRANSPARENT]),
        ]
    }

    fn images() -> Vec<ImageBrush> {
        let data = |byte: u8| Blob::new(Arc::new([byte; 16]));
        let plain = ImageBrush::new(ImageData {
            data: data(1),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 2,
            height: 2,
        });
        let image = |change: fn(&mut ImageData)| {
            let mut brush = plain.clone();
            change(&mut brush.image);
            brush
        };
        let sampler = |change: fn(&mut ImageSampler)| {
            let mut brush = plain.clone();
            change(&mut brush.sampler);
            brush
        };
        let mut other_data = plain.clone();
        other_data.image.data = data(2);
        vec![
            plain.clone(),
            other_data,
            image(|i| i.format = ImageFormat::Bgra8),
            image(|i| i.alpha_type = ImageAlphaType::AlphaPremultiplied),
            image(|i| i.width = 1),
            image(|i| i.height = 1),
            sampler(|s| s.x_extend = Extend::Repeat),
            sampler(|s| s.y_extend = Extend::Repeat),
            sampler(|s| s.quality = ImageQuality::High),
            sampler(|s| s.alpha = 0.5),
        ]
    }

    #[test]
    fn plain_values_that_differ_hash_differently() {
        distinct("i32", [0i32, 1, -1]);
        distinct("bool", [false, true]);
        distinct("f32", [0.0f32, 1.0, -1.0]);
        distinct("u16", [0u16, 1]);
        distinct("usize", [0usize, 1]);
        distinct("f64", [0.0f64, 1.0, -1.0]);
        distinct("String", ["", "a", "b"].map(String::from));
        distinct("Duration", [0, 1, 1_000_000_000].map(Duration::from_nanos));
        distinct(
            "FontWeight",
            [
                parley::style::FontWeight::NORMAL,
                parley::style::FontWeight::BOLD,
            ],
        );
        distinct("Option", [None, Some(0.0f64), Some(1.0)]);
        distinct(
            "Vec",
            [
                vec![],
                vec![0.0f64],
                vec![0.0, 0.0],
                vec![0.0, 1.0],
                vec![1.0, 0.0],
            ],
        );
        distinct::<SmallVec<[f64; 2]>>(
            "SmallVec",
            [
                vec![],
                vec![0.0],
                vec![0.0, 0.0],
                vec![0.0, 1.0],
                vec![1.0, 0.0],
            ]
            .map(SmallVec::from_vec),
        );
    }

    #[test]
    fn enums_that_differ_hash_differently() {
        distinct(
            "Overflow",
            [
                Overflow::Visible,
                Overflow::Clip,
                Overflow::Hidden,
                Overflow::Scroll,
            ],
        );
        distinct("Display", [Display::Block, Display::Flex, Display::None]);
        distinct("Position", [Position::Relative, Position::Absolute]);
        distinct(
            "FlexDirection",
            [
                FlexDirection::Row,
                FlexDirection::Column,
                FlexDirection::RowReverse,
                FlexDirection::ColumnReverse,
            ],
        );
        distinct(
            "FlexWrap",
            [FlexWrap::NoWrap, FlexWrap::Wrap, FlexWrap::WrapReverse],
        );
        distinct("BoxSizing", [BoxSizing::BorderBox, BoxSizing::ContentBox]);
        distinct(
            "GridAutoFlow",
            [
                taffy::GridAutoFlow::Row,
                taffy::GridAutoFlow::Column,
                taffy::GridAutoFlow::RowDense,
                taffy::GridAutoFlow::ColumnDense,
            ],
        );
        distinct(
            "Alignment",
            [parley::Alignment::Start, parley::Alignment::End],
        );
        distinct("TextBoxEdge", [TextBoxEdge::LineBox, TextBoxEdge::Text]);
        distinct("ObjectFit", [ObjectFit::Fill, ObjectFit::Contain]);
        distinct("CursorStyle", [CursorStyle::Default, CursorStyle::Pointer]);
        distinct("PointerEvents", [PointerEvents::Auto, PointerEvents::None]);
        let wrap = |overflow_wrap, word_break| TextOverflow::Wrap {
            overflow_wrap,
            word_break,
        };
        distinct(
            "TextOverflow",
            [
                TextOverflow::NoWrap(NoWrapOverflow::Clip),
                TextOverflow::NoWrap(NoWrapOverflow::Ellipsis),
                wrap(OverflowWrap::Normal, WordBreak::Normal),
                wrap(OverflowWrap::Anywhere, WordBreak::Normal),
                wrap(OverflowWrap::Normal, WordBreak::BreakAll),
            ],
        );
        distinct(
            "FontStyle",
            [
                FontStyle::Normal,
                FontStyle::Italic,
                FontStyle::Oblique(None),
                FontStyle::Oblique(Some(0.0)),
                FontStyle::Oblique(Some(20.0)),
            ],
        );
        distinct(
            "LineHeightValue",
            [
                LineHeightValue::Normal(1.0),
                LineHeightValue::Normal(2.0),
                LineHeightValue::Pt(1.0),
            ],
        );
        distinct(
            "FocusScope",
            [
                FocusScope::new(),
                FocusScope::new().restore_focus(true),
                FocusScope::new().contain(true),
            ],
        );
        distinct(
            "Focus",
            [Focus::None, Focus::PointerAndProgrammatic, Focus::Keyboard],
        );
    }

    #[test]
    #[allow(deprecated)]
    fn lengths_and_grid_values_that_differ_hash_differently() {
        use crate::unit::{Px, PxPct, PxPctAuto};
        distinct("Pt", [Pt(0.0), Pt(1.0)]);
        distinct("Px", [Px(0.0), Px(1.0)]);
        distinct("Pct", [Pct(0.0), Pct(1.0)]);
        distinct(
            "Length",
            [
                Length::Pt(0.0),
                Length::Pt(1.0),
                Length::Pct(1.0),
                Length::Em(1.0),
                Length::Lh(1.0),
            ],
        );
        distinct(
            "LengthAuto",
            [
                LengthAuto::Pt(0.0),
                LengthAuto::Pt(1.0),
                LengthAuto::Pct(1.0),
                LengthAuto::Em(1.0),
                LengthAuto::Lh(1.0),
                LengthAuto::Auto,
            ],
        );
        distinct("PxPct", [PxPct::Px(0.0), PxPct::Px(1.0), PxPct::Pct(1.0)]);
        distinct(
            "PxPctAuto",
            [
                PxPctAuto::Px(0.0),
                PxPctAuto::Px(1.0),
                PxPctAuto::Pct(1.0),
                PxPctAuto::Auto,
            ],
        );
        distinct(
            "MinTrackSizingFunction",
            [
                length(1.0),
                length(2.0),
                percent(1.0),
                auto(),
                min_content(),
            ] as [MinTrackSizingFunction; 5],
        );
        distinct(
            "MaxTrackSizingFunction",
            [
                length(1.0),
                length(2.0),
                percent(1.0),
                fr(1.0),
                max_content(),
            ] as [MaxTrackSizingFunction; 5],
        );
        let tracks: [MinMax<MinTrackSizingFunction, MaxTrackSizingFunction>; 3] = [
            minmax(length(1.0), length(2.0)),
            minmax(length(3.0), length(2.0)),
            minmax(length(1.0), length(3.0)),
        ];
        distinct("MinMax", tracks);
        distinct(
            "GridTemplateComponent",
            tracks.map(GridTemplateComponent::<String>::Single),
        );
        let line = |start, end| Line { start, end };
        distinct(
            "Line",
            [
                line(GridPlacement::Auto, GridPlacement::Auto),
                line(GridPlacement::Span(1), GridPlacement::Auto),
                line(GridPlacement::Span(2), GridPlacement::Auto),
                line(GridPlacement::Auto, GridPlacement::Span(1)),
                line(GridPlacement::Auto, GridPlacement::Line(1.into())),
            ],
        );
        let size = |width, height| Size {
            width: LengthPercentage::length(width),
            height: LengthPercentage::length(height),
        };
        distinct("Size", [size(0.0, 0.0), size(1.0, 0.0), size(0.0, 1.0)]);
    }

    #[test]
    fn geometry_that_differs_hashes_differently() {
        distinct("Angle", [Angle::Deg(0.0), Angle::Deg(1.0), Angle::Rad(1.0)]);
        let about = |x, y| AnchorAbout { x, y };
        distinct(
            "AnchorAbout",
            [about(0.0, 0.0), about(1.0, 0.0), about(0.0, 1.0)],
        );
        distinct(
            "Rect",
            [
                kurbo::Rect::new(0.0, 0.0, 0.0, 0.0),
                kurbo::Rect::new(1.0, 0.0, 0.0, 0.0),
                kurbo::Rect::new(0.0, 1.0, 0.0, 0.0),
                kurbo::Rect::new(0.0, 0.0, 1.0, 0.0),
                kurbo::Rect::new(0.0, 0.0, 0.0, 1.0),
            ],
        );
        distinct(
            "Affine",
            (0..6).map(|i| {
                let mut coeffs = [0.0; 6];
                coeffs[i] = 1.0;
                Affine::new(coeffs)
            }),
        );
        let position = [
            ObjectPosition::TopLeft,
            ObjectPosition::Top,
            ObjectPosition::TopRight,
            ObjectPosition::Left,
            ObjectPosition::Center,
            ObjectPosition::Right,
            ObjectPosition::BottomLeft,
            ObjectPosition::Bottom,
            ObjectPosition::BottomRight,
            ObjectPosition::Custom(Length::Pt(0.0), Length::Pt(0.0)),
            ObjectPosition::Custom(Length::Pt(1.0), Length::Pt(0.0)),
            ObjectPosition::Custom(Length::Pt(0.0), Length::Pt(1.0)),
        ];
        distinct("ObjectPosition", position);
    }

    #[test]
    fn paint_that_differs_hashes_differently() {
        distinct(
            "Color",
            (0..4).map(|i| {
                let mut components = [0.0; 4];
                components[i] = 1.0;
                Color::new(components)
            }),
        );
        distinct("Stroke", strokes());
        distinct("Gradient", gradients());
        distinct(
            "Brush",
            [Brush::Solid(css::RED), Brush::Solid(css::BLUE)]
                .into_iter()
                .chain(gradients().into_iter().map(Brush::Gradient))
                .chain(images().into_iter().map(Brush::Image)),
        );
        let shadow = BoxShadow::new();
        let length = Length::Pt(7.0);
        distinct(
            "BoxShadow",
            [
                shadow,
                shadow.blur_radius(length),
                shadow.color(css::RED),
                shadow.spread(length),
                BoxShadow {
                    left_offset: length,
                    ..shadow
                },
                BoxShadow {
                    right_offset: length,
                    ..shadow
                },
                BoxShadow {
                    top_offset: length,
                    ..shadow
                },
                BoxShadow {
                    bottom_offset: length,
                    ..shadow
                },
            ],
        );
    }

    #[test]
    fn sides_that_differ_hash_differently() {
        let stroke = || Some(Stroke::new(1.0));
        distinct(
            "Border",
            [
                Border::new(),
                Border {
                    left: stroke(),
                    ..Border::new()
                },
                Border {
                    top: stroke(),
                    ..Border::new()
                },
                Border {
                    right: stroke(),
                    ..Border::new()
                },
                Border {
                    bottom: stroke(),
                    ..Border::new()
                },
            ],
        );
        let brush = || Some(Brush::Solid(css::RED));
        distinct(
            "BorderColor",
            [
                BorderColor::new(),
                BorderColor {
                    left: brush(),
                    ..BorderColor::new()
                },
                BorderColor {
                    top: brush(),
                    ..BorderColor::new()
                },
                BorderColor {
                    right: brush(),
                    ..BorderColor::new()
                },
                BorderColor {
                    bottom: brush(),
                    ..BorderColor::new()
                },
            ],
        );
        let length = Some(Length::Pt(1.0));
        distinct(
            "BorderRadius",
            [
                BorderRadius::new(),
                BorderRadius {
                    top_left: length,
                    ..BorderRadius::new()
                },
                BorderRadius {
                    top_right: length,
                    ..BorderRadius::new()
                },
                BorderRadius {
                    bottom_left: length,
                    ..BorderRadius::new()
                },
                BorderRadius {
                    bottom_right: length,
                    ..BorderRadius::new()
                },
            ],
        );
        distinct(
            "Padding",
            [
                Padding::new(),
                Padding {
                    left: length,
                    ..Padding::new()
                },
                Padding {
                    top: length,
                    ..Padding::new()
                },
                Padding {
                    right: length,
                    ..Padding::new()
                },
                Padding {
                    bottom: length,
                    ..Padding::new()
                },
            ],
        );
        let length = Some(LengthAuto::Pt(1.0));
        distinct(
            "Margin",
            [
                Margin::new(),
                Margin {
                    left: length,
                    ..Margin::new()
                },
                Margin {
                    top: length,
                    ..Margin::new()
                },
                Margin {
                    right: length,
                    ..Margin::new()
                },
                Margin {
                    bottom: length,
                    ..Margin::new()
                },
            ],
        );
    }

    #[test]
    #[cfg(feature = "localization")]
    fn languages_that_differ_hash_differently() {
        distinct(
            "LanguageIdentifier",
            ["en", "en-US", "en-GB", "en-Latn-US", "ca-valencia"]
                .map(|id| id.parse::<unic_langid::LanguageIdentifier>().unwrap()),
        );
    }

    /// Round numbers as `f64` have 40 or more zero bits at the end, which a weak mix of
    /// several of them turns into collisions.
    #[test]
    fn round_coordinates_do_not_collide() {
        fn collisions<T: StylePropValue>(make: impl Fn([f64; 4]) -> T) -> usize {
            let at = |i: usize| (i * 5) as f64;
            let n = 24;
            let mut seen = HashSet::new();
            (0..n * n * n * n)
                .filter(|i| {
                    let value = make([
                        at(i % n),
                        at(i / n % n),
                        at(i / (n * n) % n),
                        at(i / (n * n * n)),
                    ]);
                    !seen.insert(value.content_hash())
                })
                .count()
        }
        let found = [
            (
                "Rect",
                collisions(|[a, b, c, d]| kurbo::Rect::new(a, b, c, d)),
            ),
            (
                "Affine",
                collisions(|[a, b, c, d]| Affine::new([a, 0.0, 0.0, b, c, d])),
            ),
            (
                "Gradient",
                collisions(|[a, b, c, d]| Gradient::new_linear(Point::new(a, b), Point::new(c, d))),
            ),
            (
                "Stroke",
                collisions(|[a, b, c, d]| Stroke::new(a).with_dashes(b, [c, d])),
            ),
            (
                "Padding",
                collisions(|[a, b, c, d]| Padding {
                    left: Some(Length::Pt(a)),
                    top: Some(Length::Pt(b)),
                    right: Some(Length::Pt(c)),
                    bottom: Some(Length::Pt(d)),
                }),
            ),
        ];
        assert!(found.iter().all(|(_, n)| *n == 0), "collisions: {found:?}");
    }
}
