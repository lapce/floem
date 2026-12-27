//! The style engine of Floem: style values and props, [`Style`] and its selectors, units,
//! transitions, the cascade and the style cache.
//!
//! It depends on no part of Floem's view tree; a host drives the cascade and reads the
//! computed values through prop extractors.

// Declared first: its macros are in textual scope only for the modules declared after it.
#[macro_use]
mod props;

mod border_color;
mod builtin_extractors;
mod builtin_props;
mod cache;
mod cascade;
mod components;
mod custom_style;
pub mod easing;
mod interaction;
pub mod responsive;
mod selectors;
mod step;
mod style;
mod transition;
pub mod unit;
mod values;

pub use taffy::style::{
    AlignContent, AlignItems, BoxSizing, Dimension, Display, FlexDirection, FlexWrap,
    JustifyContent, JustifyItems, Position,
};

#[doc(hidden)]
pub use border_color::{BorderColorOrText, BorderColorState, unset_border_color};
pub use builtin_extractors::*;
pub use builtin_props::*;
pub use cascade::*;
pub use step::{
    ComputeInput, ComputedStyle, ResolveInput, ResolvedStyle, compute_style, resolve_style,
};
pub use style::*;

pub use cache::{CacheHit, CacheStats, StyleCache, StyleCacheKey};
pub use components::{
    Border, BorderColor, BorderRadius, BoxShadow, CursorStyle, Focus, FocusScope, Margin,
    NoWrapOverflow, Padding, PointerEvents, TextOverflow,
};
pub use custom_style::CustomStyle;
pub use interaction::{InheritedInteractionCx, InteractionState};
pub use props::{
    ExtractorField, PropExtractor, StyleClass, StyleClassInfo, StyleClassRef, StyleDebugGroup,
    StyleDebugGroupInfo, StyleDebugGroupRef, StyleKey, StyleKeyInfo, StyleProp, StylePropInfo,
    StylePropReader, StylePropRef,
};
use props::{RESPONSIVE_SELECTORS_INFO, STRUCTURAL_SELECTORS_INFO};
pub use selectors::{NthChild, StructuralSelector, StyleSelector, StyleSelectors};
pub use transition::{DirectTransition, Transition, TransitionState};
pub use unit::{
    AnchorAbout, Angle, Auto, DurationUnitExt, Em, FontSizeCx, Length, LengthAuto, Lh,
    LineHeightValue, Pct, Pt, TextBoxEdge, UnitExt,
};
pub use values::AffineLerp;
pub use values::{
    ContextValue, ObjectFit, ObjectPosition, StrokeWrap, StyleMapValue, StylePropValue, StyleValue,
};
