//! Style property traits, classes, and keys.
//!
//! This module provides the core traits and types for defining and working with
//! style properties:
//! - [`StyleClass`] - trait for defining style classes
//! - [`StyleProp`] - trait for defining style properties
//! - [`StylePropReader`] - trait for reading properties from styles
//! - [`StyleKey`] - unique identifier for style entries
//! - Macros: `style_class!`, `prop!`, `prop_extractor!`

use std::any::{Any, type_name};
use std::fmt::{self, Debug};
use std::hash::{Hash, Hasher};
use std::ptr;
use std::rc::Rc;

#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
#[cfg(target_arch = "wasm32")]
use web_time::Instant;

use super::Style;
use super::selectors::StyleSelectors;
use super::transition::TransitionState;
use super::values::{StyleMapValue, StylePropValue, StyleValue, hash_value};

// ============================================================================
// StyleClass
// ============================================================================

pub trait StyleClass: Default + Copy + 'static {
    fn key() -> StyleKey;
    fn class_ref() -> StyleClassRef {
        StyleClassRef { key: Self::key() }
    }
}

pub trait StyleDebugGroup: Default + Copy + 'static {
    fn key() -> StyleKey;
    fn group_ref() -> StyleDebugGroupRef {
        StyleDebugGroupRef { key: Self::key() }
    }
    fn member_props() -> Vec<StyleKey>;
}

#[derive(Debug, Clone)]
pub struct StyleClassInfo {
    pub(super) name: fn() -> &'static str,
}

impl StyleClassInfo {
    pub const fn new<Name>() -> Self {
        StyleClassInfo {
            name: || std::any::type_name::<Name>(),
        }
    }

    /// The class's name: the type path of its declaring struct.
    pub fn name(&self) -> &'static str {
        (self.name)()
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct StyleClassRef {
    pub key: StyleKey,
}

#[derive(Debug, Clone)]
pub struct StyleDebugGroupInfo {
    pub(super) name: fn() -> &'static str,
    pub(super) inherited: bool,
    pub(super) member_props: fn() -> Vec<StyleKey>,
}

impl StyleDebugGroupInfo {
    pub const fn new<Name>(inherited: bool, member_props: fn() -> Vec<StyleKey>) -> Self {
        StyleDebugGroupInfo {
            name: || std::any::type_name::<Name>(),
            inherited,
            member_props,
        }
    }

    /// The group's name: the type path of its declaring struct.
    pub fn name(&self) -> &'static str {
        (self.name)()
    }

    /// Whether the group is passed down to child views.
    pub fn inherited(&self) -> bool {
        self.inherited
    }

    /// The keys of the props the group shows together.
    pub fn member_props(&self) -> Vec<StyleKey> {
        (self.member_props)()
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub struct StyleDebugGroupRef {
    pub key: StyleKey,
}

macro_rules! style_key_selector {
    ($v:vis $name:ident, $sel:expr) => {
        fn $name() -> $crate::StyleKey {
            static INFO: $crate::StyleKeyInfo = $crate::StyleKeyInfo::Selector($sel);
            $crate::StyleKey { info: &INFO }
        }
    };
}

#[macro_export]
macro_rules! style_class {
    ($(#[$meta:meta])* $v:vis $name:ident) => {
        $(#[$meta])*
        #[derive(Default, Copy, Clone)]
        $v struct $name;

        impl $crate::StyleClass for $name {
            fn key() -> $crate::StyleKey {
                static INFO: $crate::StyleKeyInfo = $crate::StyleKeyInfo::Class(
                    $crate::StyleClassInfo::new::<$name>()
                );
                $crate::StyleKey { info: &INFO }
            }
        }
    };
}

#[macro_export]
macro_rules! style_debug_group {
    ($(#[$meta:meta])* $v:vis $name:ident $(, inherited = $inherited:ident)?, members = [$($prop:ty),* $(,)?]) => {
        $(#[$meta])*
        #[derive(Default, Copy, Clone)]
        $v struct $name;

        impl $crate::StyleDebugGroup for $name {
            fn key() -> $crate::StyleKey {
                static INFO: $crate::StyleKeyInfo =
                    $crate::StyleKeyInfo::DebugGroup(
                        $crate::StyleDebugGroupInfo::new::<$name>(
                            style_debug_group!(@inherited $($inherited)?),
                            || vec![$(<$prop as $crate::StyleProp>::key()),*],
                        )
                    );
                $crate::StyleKey { info: &INFO }
            }

            fn member_props() -> Vec<$crate::StyleKey> {
                vec![$(<$prop as $crate::StyleProp>::key()),*]
            }
        }
    };
    (@inherited inherited) => {
        true
    };
    (@inherited) => {
        false
    };
}

// ============================================================================
// StyleProp
// ============================================================================

pub trait StyleProp: Default + Copy + 'static {
    type Type: StylePropValue;
    fn key() -> StyleKey;
    fn prop_ref() -> StylePropRef {
        StylePropRef { key: Self::key() }
    }
    fn default_value() -> Self::Type;
}

pub(super) type InterpolateFn =
    fn(val1: &dyn Any, val2: &dyn Any, time: f64) -> Option<Rc<dyn Any>>;

/// Function pointer type for reading a stored property entry as its value type `T`, or `None`
/// when the entry holds no value (a context value or `Unset`).
pub(super) type StoredValueFn = for<'a> fn(val: &'a dyn Any) -> Option<&'a dyn Any>;

/// Function pointer type for computing content hash of a style value.
pub(super) type HashAnyFn = fn(val: &dyn Any) -> u64;

/// Function pointer type for comparing two style values for equality.
pub(super) type EqAnyFn = fn(val1: &dyn Any, val2: &dyn Any) -> bool;
/// Function pointer type for resolving a stored inherited property into a concrete value.
pub(super) type ResolveInheritedAnyFn = fn(val: &dyn Any, style: &Style) -> Rc<dyn Any>;

#[derive(Debug)]
pub struct StylePropInfo {
    pub(super) name: fn() -> &'static str,
    pub(super) inherited: bool,
    #[allow(unused)]
    pub(super) default_as_any: fn() -> Rc<dyn Any>,
    pub(super) interpolate: InterpolateFn,
    pub(super) debug_any: fn(val: &dyn Any) -> String,
    pub(super) stored_value: StoredValueFn,
    pub(super) transition_key: StyleKey,
    /// Computes a content-based hash for a style value.
    pub(super) hash_any: HashAnyFn,
    /// Compares two style values for equality.
    pub(super) eq_any: EqAnyFn,
    /// Resolves a stored property value for inheritance propagation.
    pub(super) resolve_inherited_any: ResolveInheritedAnyFn,
}

impl StylePropInfo {
    /// Interpolates between two stored values of this prop at `time` (0 to 1), or `None` when
    /// the values cannot be interpolated.
    pub fn interpolate(&self, from: &dyn Any, to: &dyn Any, time: f64) -> Option<Rc<dyn Any>> {
        (self.interpolate)(from, to, time)
    }

    /// The `Debug` text of a stored value of this prop.
    pub fn debug_any(&self, value: &dyn Any) -> String {
        (self.debug_any)(value)
    }

    /// A stored value of this prop as its value type, or `None` when it holds no value (a
    /// context value or `Unset`).
    pub fn stored_value<'a>(&self, value: &'a dyn Any) -> Option<&'a dyn Any> {
        (self.stored_value)(value)
    }

    /// The key under which this prop's transition is stored.
    pub fn transition_key(&self) -> StyleKey {
        self.transition_key
    }

    /// This prop's default value, stored as a style stores it: the value a view has when its
    /// style does not set the prop.
    pub fn default_value(&self) -> Rc<dyn Any> {
        (self.default_as_any)()
    }
}

impl StylePropInfo {
    pub const fn new<Name, T: StylePropValue + 'static>(
        inherited: bool,
        default_as_any: fn() -> Rc<dyn Any>,
        transition_key: StyleKey,
    ) -> Self {
        StylePropInfo {
            name: || std::any::type_name::<Name>(),
            inherited,
            default_as_any,
            debug_any: |val| {
                if let Some(v) = val.downcast_ref::<StyleMapValue<T>>() {
                    match v {
                        StyleMapValue::Val(v) | StyleMapValue::Animated(v) => format!("{v:?}"),
                        StyleMapValue::Context(_) => "Context(..)".to_owned(),
                        StyleMapValue::Unset => "Unset".to_owned(),
                    }
                } else {
                    panic!(
                        "expected type {} for property {}",
                        type_name::<T>(),
                        std::any::type_name::<Name>(),
                    )
                }
            },
            interpolate: |val1, val2, time| {
                if let (Some(v1), Some(v2)) = (
                    val1.downcast_ref::<StyleMapValue<T>>(),
                    val2.downcast_ref::<StyleMapValue<T>>(),
                ) {
                    if let (
                        StyleMapValue::Val(v1) | StyleMapValue::Animated(v1),
                        StyleMapValue::Val(v2) | StyleMapValue::Animated(v2),
                    ) = (v1, v2)
                    {
                        v1.interpolate(v2, time)
                            .map(|val| Rc::new(StyleMapValue::Animated(val)) as Rc<dyn Any>)
                    } else {
                        None
                    }
                } else {
                    panic!(
                        "expected type {} for property {}. Got typeids {:?} and {:?}",
                        type_name::<T>(),
                        std::any::type_name::<Name>(),
                        val1.type_id(),
                        val2.type_id()
                    )
                }
            },
            stored_value: |val| {
                if let Some(v) = val.downcast_ref::<StyleMapValue<T>>() {
                    match v {
                        StyleMapValue::Val(v) | StyleMapValue::Animated(v) => Some(v as &dyn Any),
                        StyleMapValue::Context(_) | StyleMapValue::Unset => None,
                    }
                } else {
                    panic!(
                        "expected type {} for property {}",
                        type_name::<T>(),
                        std::any::type_name::<Name>(),
                    )
                }
            },
            transition_key,
            hash_any: |val| {
                if let Some(v) = val.downcast_ref::<StyleMapValue<T>>() {
                    match v {
                        StyleMapValue::Unset => hash_value(&0u8),
                        StyleMapValue::Context(v) => hash_value(&(1u8, v.identity_hash())),
                        StyleMapValue::Val(v) | StyleMapValue::Animated(v) => {
                            hash_value(&(2u8, v.content_hash()))
                        }
                    }
                } else {
                    panic!(
                        "expected type {} for property {}",
                        type_name::<T>(),
                        std::any::type_name::<Name>(),
                    )
                }
            },
            eq_any: |val1, val2| {
                if let (Some(v1), Some(v2)) = (
                    val1.downcast_ref::<StyleMapValue<T>>(),
                    val2.downcast_ref::<StyleMapValue<T>>(),
                ) {
                    match (v1, v2) {
                        (
                            StyleMapValue::Val(a) | StyleMapValue::Animated(a),
                            StyleMapValue::Val(b) | StyleMapValue::Animated(b),
                        ) => a == b,
                        (StyleMapValue::Unset, StyleMapValue::Unset) => true,
                        _ => false,
                    }
                } else {
                    panic!(
                        "expected type {} for property {}. Got typeids {:?} and {:?}",
                        type_name::<T>(),
                        std::any::type_name::<Name>(),
                        val1.type_id(),
                        val2.type_id()
                    )
                }
            },
            resolve_inherited_any: |val, style| {
                let resolved = match val.downcast_ref::<StyleMapValue<T>>().unwrap_or_else(|| {
                    panic!(
                        "expected type {} for property {}",
                        type_name::<T>(),
                        std::any::type_name::<Name>(),
                    )
                }) {
                    StyleMapValue::Val(value) | StyleMapValue::Animated(value) => {
                        StyleMapValue::Val(value.clone())
                    }
                    StyleMapValue::Context(context_value) => {
                        StyleMapValue::Val(context_value.resolve(style))
                    }
                    StyleMapValue::Unset => StyleMapValue::Unset,
                };
                Rc::new(resolved)
            },
        }
    }
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub struct StylePropRef {
    pub key: StyleKey,
}

impl StylePropRef {
    pub fn info(&self) -> &StylePropInfo {
        if let StyleKeyInfo::Prop(prop) = self.key.info {
            prop
        } else {
            panic!()
        }
    }
}

// ============================================================================
// StylePropReader
// ============================================================================

pub trait StylePropReader {
    type State: Debug;
    type Type: Clone;

    /// Reads the property from the style.
    /// Returns true if the property changed.
    fn read(
        state: &mut Self::State,
        style: &Style,
        now: &Instant,
        request_transition: &mut bool,
    ) -> bool;

    fn get(state: &Self::State) -> Self::Type;
    fn new() -> Self::State;
}

impl<P: StyleProp> StylePropReader for P {
    type State = (P::Type, TransitionState<P::Type>);
    type Type = P::Type;

    // returns true if the value has changed
    fn read(
        state: &mut Self::State,
        style: &Style,
        now: &Instant,
        request_transition: &mut bool,
    ) -> bool {
        // get the style property
        let style_value = style.get_prop_style_value::<P>();
        let mut prop_animated = false;
        let new = match style_value {
            StyleValue::Context(_) => {
                unreachable!("context values should resolve during property reads")
            }
            StyleValue::Animated(val) => {
                *request_transition = true;
                prop_animated = true;
                val
            }
            StyleValue::Val(val) => val,
            StyleValue::Unset | StyleValue::Base => P::default_value(),
        };
        // set the transition state to the transition if one is found
        state.1.read(style.get_transition::<P>());

        // there is a previously stored value in state.0. if the values are different, a transition should be started if there is one
        let changed = new != state.0;
        if changed && !prop_animated {
            state.1.transition(&Self::get(state), &new, *now);
            state.0 = new;
        } else if prop_animated {
            state.0 = new;
        }
        changed | state.1.step(now, request_transition)
    }

    // get the current value from the transition state if one is active, else just return the value that was read from the style map
    fn get(state: &Self::State) -> Self::Type {
        state.1.get(&state.0)
    }

    fn new() -> Self::State {
        (P::default_value(), TransitionState::default())
    }
}

impl<P: StyleProp> StylePropReader for Option<P> {
    type State = Option<P::Type>;
    type Type = Option<P::Type>;
    fn read(
        state: &mut Self::State,
        style: &Style,
        _now: &Instant,
        _transition: &mut bool,
    ) -> bool {
        let new = style.get_prop::<P>();
        let changed = new != *state;
        *state = new;
        changed
    }
    fn get(state: &Self::State) -> Self::Type {
        state.clone()
    }
    fn new() -> Self::State {
        None
    }
}

// ============================================================================
// ExtractorField
// ============================================================================

#[derive(Clone)]
pub struct ExtractorField<R: StylePropReader> {
    state: R::State,
}

impl<R: StylePropReader> Debug for ExtractorField<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.state.fmt(f)
    }
}

impl<R: StylePropReader> ExtractorField<R> {
    pub fn read(&mut self, style: &Style, now: &Instant, request_transition: &mut bool) -> bool {
        R::read(&mut self.state, style, now, request_transition)
    }
    pub fn get(&self) -> R::Type {
        R::get(&self.state)
    }
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self { state: R::new() }
    }
}

impl<R: StylePropReader> PartialEq for ExtractorField<R>
where
    R::Type: PartialEq,
{
    fn eq(&self, other: &Self) -> bool {
        self.get() == other.get()
    }
}

impl<R: StylePropReader> Eq for ExtractorField<R> where R::Type: Eq {}

impl<R: StylePropReader> std::hash::Hash for ExtractorField<R>
where
    R::Type: std::hash::Hash,
{
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.get().hash(state)
    }
}

// ============================================================================
// Macros
// ============================================================================

#[macro_export]
macro_rules! prop {
    ($(#[$meta:meta])* $v:vis $name:ident: $ty:ty { $($options:tt)* } = $default:expr
    ) => {
        $(#[$meta])*
        #[derive(Default, Copy, Clone)]
        #[allow(missing_docs)]
        $v struct $name;
        impl $crate::StyleProp for $name {
            type Type = $ty;
            fn key() -> $crate::StyleKey {
                static TRANSITION_INFO: $crate::StyleKeyInfo = $crate::StyleKeyInfo::Transition;
                static INFO: $crate::StyleKeyInfo = $crate::StyleKeyInfo::Prop($crate::StylePropInfo::new::<$name, $ty>(
                    prop!([impl inherited][$($options)*]),
                    || std::rc::Rc::new($crate::StyleMapValue::Val($name::default_value())),
                    $crate::StyleKey { info: &TRANSITION_INFO },
                ));
                $crate::StyleKey { info: &INFO }
            }
            fn default_value() -> Self::Type {
                $default
            }
        }
    };
    ([impl inherited][inherited]) => {
        true
    };
    ([impl inherited][]) => {
        false
    };
}

/// A set of props read together from a style, declared with `prop_extractor!`.
pub trait PropExtractor {
    /// Reads every prop from `style`, returning whether any value changed. Sets
    /// `request_transition` when a prop is mid-transition at `now`.
    fn read_explicit(
        &mut self,
        style: &Style,
        now: &Instant,
        request_transition: &mut bool,
    ) -> bool;
}

#[macro_export]
macro_rules! prop_extractor {
    (
        $(#[$attrs:meta])* $vis:vis $name:ident {
            $($prop_vis:vis $prop:ident: $reader:ty),*
            $(,)?
        }
    ) => {
        #[derive(Debug, Clone)]
        $(#[$attrs])?
        $vis struct $name {
            $(
                $prop_vis $prop: $crate::ExtractorField<$reader>,
            )*
        }

        impl $name {
            #[allow(dead_code)]
            $vis fn read_explicit(
                &mut self,
                style: &$crate::Style,
                #[cfg(not(target_arch = "wasm32"))]
                now: &std::time::Instant,
                #[cfg(target_arch = "wasm32")]
                now: &web_time::Instant,
                request_transition: &mut bool
            ) -> bool {
                false $(| self.$prop.read(style, now, request_transition))*
            }

            $($prop_vis fn $prop(&self) -> <$reader as $crate::StylePropReader>::Type
            {
                self.$prop.get()
            })*
        }

        impl $crate::PropExtractor for $name {
            fn read_explicit(
                &mut self,
                style: &$crate::Style,
                #[cfg(not(target_arch = "wasm32"))]
                now: &std::time::Instant,
                #[cfg(target_arch = "wasm32")]
                now: &web_time::Instant,
                request_transition: &mut bool,
            ) -> bool {
                $name::read_explicit(self, style, now, request_transition)
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self {
                    $(
                        $prop: $crate::ExtractorField::new(),
                    )*
                }
            }
        }
    };
}

// ============================================================================
// StyleKey
// ============================================================================

#[derive(Debug)]
pub enum StyleKeyInfo {
    Transition,
    Prop(StylePropInfo),
    Selector(StyleSelectors),
    Class(StyleClassInfo),
    DebugGroup(StyleDebugGroupInfo),
    DeferredEffects,
    /// Storage for parameterized structural selectors (`:first-child`, `:nth-child(...)`, etc.).
    StructuralSelectors,
    /// Storage for parameterized responsive selectors (`min/max/range` window width).
    ResponsiveSelectors,
}

pub(super) static STRUCTURAL_SELECTORS_INFO: StyleKeyInfo = StyleKeyInfo::StructuralSelectors;
pub(super) static RESPONSIVE_SELECTORS_INFO: StyleKeyInfo = StyleKeyInfo::ResponsiveSelectors;

#[derive(Copy, Clone)]
pub struct StyleKey {
    pub info: &'static StyleKeyInfo,
}

impl StyleKey {
    pub(super) fn debug_any(&self, value: &dyn Any) -> String {
        match self.info {
            StyleKeyInfo::Selector(selectors) => selectors.debug_string(),
            StyleKeyInfo::Transition
            | StyleKeyInfo::DebugGroup(_)
            | StyleKeyInfo::DeferredEffects
            | StyleKeyInfo::StructuralSelectors
            | StyleKeyInfo::ResponsiveSelectors => String::new(),
            StyleKeyInfo::Class(info) => (info.name)().to_string(),
            StyleKeyInfo::Prop(v) => (v.debug_any)(value),
        }
    }
    /// Whether values under this key pass from a parent's style to its children.
    pub fn inherited(&self) -> bool {
        match self.info {
            StyleKeyInfo::Selector(..)
            | StyleKeyInfo::Transition
            | StyleKeyInfo::DeferredEffects
            | StyleKeyInfo::StructuralSelectors
            | StyleKeyInfo::ResponsiveSelectors => false,
            StyleKeyInfo::Class(..) => true,
            StyleKeyInfo::DebugGroup(v) => v.inherited,
            StyleKeyInfo::Prop(v) => v.inherited,
        }
    }
}

impl PartialEq for StyleKey {
    fn eq(&self, other: &Self) -> bool {
        ptr::eq(self.info, other.info)
    }
}

impl Hash for StyleKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_usize(self.info as *const _ as usize)
    }
}

impl Eq for StyleKey {}

impl Debug for StyleKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.info {
            StyleKeyInfo::Selector(selectors) => {
                write!(f, "selectors: {}", selectors.debug_string())
            }
            StyleKeyInfo::Transition => write!(f, "transition"),
            StyleKeyInfo::DeferredEffects => write!(f, "DeferredEffects"),
            StyleKeyInfo::StructuralSelectors => write!(f, "StructuralSelectors"),
            StyleKeyInfo::ResponsiveSelectors => write!(f, "ResponsiveSelectors"),
            StyleKeyInfo::Class(v) => write!(f, "{}", (v.name)()),
            StyleKeyInfo::DebugGroup(v) => write!(f, "{}", (v.name)()),
            StyleKeyInfo::Prop(v) => write!(f, "{}", (v.name)()),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Opacity, StyleProp};

    #[test]
    fn a_props_default_value_is_the_value_an_unset_style_has() {
        let prop = Opacity::prop_ref();
        let info = prop.info();
        let default = info.default_value();
        let value = info
            .stored_value(&*default)
            .and_then(|v| v.downcast_ref::<f32>());
        assert_eq!(value, Some(&1.0));
    }
}
