use parley::style::FontWeight as FontWeightProp;
use peniko::kurbo::Stroke;
use peniko::{Brush, Color};
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use std::any::Any;
use std::collections::HashMap;
use std::fmt::{self, Debug};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use taffy::style::{AlignItems, Display, FlexDirection};
use taffy::{
    geometry::Size,
    prelude::Rect,
    style::{LengthPercentage, Style as TaffyStyle},
};

use super::responsive::{GridBreakpoints, ScreenSize, ScreenSizeBp};

use super::components::Focus;
use parley::style::{OverflowWrap, WordBreak};

use super::*;

static NEXT_STYLE_MERGE_ID: AtomicU64 = AtomicU64::new(1);
const MERGE_MIX_CONST: u64 = 0x9E3779B97F4A7C15;
static DEFERRED_EFFECTS_INFO: StyleKeyInfo = StyleKeyInfo::DeferredEffects;
const DEFERRED_EFFECTS_KEY: StyleKey = StyleKey {
    info: &DEFERRED_EFFECTS_INFO,
};

fn next_style_merge_id() -> u64 {
    NEXT_STYLE_MERGE_ID.fetch_add(1, Ordering::Relaxed)
}

fn combine_merge_ids(a: u64, b: u64) -> u64 {
    a.rotate_left(13) ^ b.wrapping_mul(MERGE_MIX_CONST)
}

/// The entries a [`Style`] stores.
pub(super) type StyleMap = FxHashMap<StyleKey, Rc<dyn Any>>;
pub(super) type StructuralSelectorRules = SmallVec<[(StructuralSelector, Rc<Style>); 2]>;
pub(super) type ResponsiveSelectorRules = SmallVec<[(ResponsiveSelector, Rc<Style>); 2]>;

#[derive(Clone)]
pub(super) struct DeferredStyleEffect {
    run: Rc<dyn Fn(&Style)>,
}

impl DeferredStyleEffect {
    fn new(run: impl Fn(&Style) + 'static) -> Self {
        Self { run: Rc::new(run) }
    }

    fn run(&self, style: &Style) {
        (self.run)(style);
    }
}

#[derive(Clone, Default, Debug)]
pub struct ExprStyle {
    style: Style,
}

impl From<Style> for ExprStyle {
    fn from(style: Style) -> Self {
        Self { style }
    }
}

impl From<ExprStyle> for Style {
    fn from(style: ExprStyle) -> Self {
        style.style
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ContextRef<P: StyleProp> {
    _marker: PhantomData<P>,
}

impl<P: StyleProp> ContextRef<P> {
    /// A value worked out from this one when a style is resolved, such as
    /// `font_size(fs.map(|fs| fs * 0.85))` or `background(t.map(|t| t.bg_base()))`.
    ///
    /// `f` runs only if the property that uses the returned [`ContextValue`] is read, so it is no
    /// place for a side effect that must always happen. Use [`Style::defer`] for that.
    pub fn map<T>(self, f: impl Fn(P::Type) -> T + 'static) -> ContextValue<T>
    where
        P::Type: 'static,
        T: 'static,
    {
        ContextValue::new(move |style| {
            let value = style.get_prop::<P>().unwrap_or_else(P::default_value);
            f(value)
        })
    }

    pub(super) fn into_deferred(self, f: impl Fn(P::Type) + 'static) -> DeferredStyleEffect
    where
        P::Type: 'static,
    {
        let effect = self.map(move |value| {
            f(value);
        });
        DeferredStyleEffect::new(move |style| {
            effect.resolve(style);
        })
    }
}

impl ExprStyle {
    pub fn new() -> Self {
        Self {
            style: Style::new(),
        }
    }

    pub fn build(self) -> Style {
        self.style
    }

    pub fn map(self, over: impl FnOnce(Self) -> Self) -> Self {
        over(self)
    }

    fn merge(mut self, over: Style) -> Self {
        self.style.apply_mut(&over);
        self
    }

    pub fn apply_if(self, cond: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if cond { f(self) } else { self }
    }

    pub fn set<P: StyleProp>(mut self, prop: P, value: impl Into<StyleValue<P::Type>>) -> Self {
        self.style = self.style.set_style_value(prop, value.into());
        self
    }

    pub fn set_context<P: StyleProp>(mut self, prop: P, value: ContextValue<P::Type>) -> Self {
        self.style = self.style.set_context(prop, value);
        self
    }

    pub fn set_from_context<C: StyleProp, P: StyleProp>(
        mut self,
        prop: P,
        context: ContextRef<C>,
        f: impl Fn(C::Type) -> P::Type + 'static,
    ) -> Self
    where
        C::Type: 'static,
        P::Type: 'static,
    {
        self.style = self.style.set_from_context(prop, context, f);
        self
    }

    pub fn set_context_opt<P: StyleProp<Type = Option<T>>, T: 'static>(
        mut self,
        prop: P,
        value: ContextValue<Option<T>>,
    ) -> Self {
        self.style = self.style.set_context_opt(prop, value);
        self
    }

    pub fn set_from_context_opt<C: StyleProp, P: StyleProp<Type = Option<T>>, T: 'static>(
        mut self,
        prop: P,
        context: ContextRef<C>,
        f: impl Fn(C::Type) -> Option<T> + 'static,
    ) -> Self
    where
        C::Type: 'static,
    {
        self.style = self.style.set_from_context_opt(prop, context, f);
        self
    }

    pub fn with<P: StyleProp>(self, f: impl FnOnce(ExprStyle, ContextRef<P>) -> ExprStyle) -> Self {
        f(self, ContextRef::default())
    }

    pub fn hover(self, style: impl FnOnce(ExprStyle) -> ExprStyle) -> Self {
        self.merge(Style::default().hover(|s| style(s.into()).into()))
    }

    pub fn focus(self, style: impl FnOnce(ExprStyle) -> ExprStyle) -> Self {
        self.merge(Style::default().focus(|s| style(s.into()).into()))
    }

    pub fn focus_visible(self, style: impl FnOnce(ExprStyle) -> ExprStyle) -> Self {
        self.merge(Style::default().focus_visible(|s| style(s.into()).into()))
    }

    pub fn focus_within(self, style: impl FnOnce(ExprStyle) -> ExprStyle) -> Self {
        self.merge(Style::default().focus_within(|s| style(s.into()).into()))
    }

    pub fn active(self, style: impl FnOnce(ExprStyle) -> ExprStyle) -> Self {
        self.merge(Style::default().active(|s| style(s.into()).into()))
    }

    pub fn disabled(self, style: impl FnOnce(ExprStyle) -> ExprStyle) -> Self {
        self.merge(Style::default().disabled(|s| style(s.into()).into()))
    }

    pub fn class<C: StyleClass>(
        self,
        class: C,
        style: impl FnOnce(ExprStyle) -> ExprStyle,
    ) -> Self {
        self.merge(Style::default().class(class, |s| style(s.into()).into()))
    }

    /// Sets the font size for text content.
    pub fn font_size<T>(self, size: ContextValue<T>) -> Self
    where
        T: Into<Pt> + 'static,
    {
        let px = size.map(|s| s.into().0);
        self.set_context(FontSize, px)
    }

    pub fn size<W, H>(self, width: ContextValue<W>, height: ContextValue<H>) -> Self
    where
        W: Into<LengthAuto> + 'static,
        H: Into<LengthAuto> + 'static,
    {
        self.width(width).height(height)
    }

    pub fn absolute(self) -> Self {
        self.set(PositionProp, Position::Absolute)
    }

    pub fn flex_row(self) -> Self {
        self.set(FlexDirectionProp, FlexDirection::Row)
    }

    pub fn margin<T>(self, margin: ContextValue<T>) -> Self
    where
        T: Into<LengthAuto> + 'static,
    {
        let margin = margin.map(Into::into);
        self.set(MarginLeft, margin.clone())
            .set(MarginTop, margin.clone())
            .set(MarginRight, margin.clone())
            .set(MarginBottom, margin)
    }

    pub fn border_color<T>(self, color: ContextValue<T>) -> Self
    where
        T: Into<Brush> + 'static,
    {
        let color = color.map(|color| Some(color.into()));
        self.set(BorderLeftColor, color.clone())
            .set(BorderTopColor, color.clone())
            .set(BorderRightColor, color.clone())
            .set(BorderBottomColor, color)
    }

    pub fn border_radius<T>(self, radius: ContextValue<T>) -> Self
    where
        T: Into<Length> + 'static,
    {
        let radius = radius.map(Into::into);
        self.set(BorderTopLeftRadius, radius.clone())
            .set(BorderTopRightRadius, radius.clone())
            .set(BorderBottomLeftRadius, radius.clone())
            .set(BorderBottomRightRadius, radius)
    }

    pub fn border<T>(self, width: ContextValue<T>) -> Self
    where
        T: Into<Pt> + 'static,
    {
        let stroke = width.map(|width| Stroke::new(width.into().0));
        self.set(BorderLeft, stroke.clone())
            .set(BorderTop, stroke.clone())
            .set(BorderRight, stroke.clone())
            .set(BorderBottom, stroke)
    }

    pub fn border_top<T>(self, width: ContextValue<T>) -> Self
    where
        T: Into<Pt> + 'static,
    {
        self.set(BorderTop, width.map(|width| Stroke::new(width.into().0)))
    }

    pub fn items_center(self) -> Self {
        self.set(AlignItemsProp, Some(AlignItems::CENTER))
    }

    pub fn justify_center(self) -> Self {
        self.set(
            JustifyContentProp,
            Some(taffy::style::JustifyContent::CENTER),
        )
    }

    pub fn selected(self, style: impl FnOnce(ExprStyle) -> ExprStyle) -> Self {
        self.merge(Style::default().selected(|s| style(s.into()).into()))
    }

    pub fn drag(self, style: impl FnOnce(ExprStyle) -> ExprStyle) -> Self {
        self.merge(Style::default().drag(|s| style(s.into()).into()))
    }

    pub fn file_hover(self, style: impl FnOnce(ExprStyle) -> ExprStyle) -> Self {
        self.merge(Style::default().file_hover(|s| style(s.into()).into()))
    }

    pub fn padding<T>(self, padding: ContextValue<T>) -> Self
    where
        T: Into<Length> + 'static,
    {
        let padding = padding.map(Into::into);
        self.set(PaddingLeft, padding.clone())
            .set(PaddingTop, padding.clone())
            .set(PaddingRight, padding.clone())
            .set(PaddingBottom, padding)
    }

    pub fn padding_horiz<T>(self, padding: ContextValue<T>) -> Self
    where
        T: Into<Length> + 'static,
    {
        let padding = padding.map(Into::into);
        self.set(PaddingLeft, padding.clone())
            .set(PaddingRight, padding)
    }

    pub fn padding_vert<T>(self, padding: ContextValue<T>) -> Self
    where
        T: Into<Length> + 'static,
    {
        let padding = padding.map(Into::into);
        self.set(PaddingTop, padding.clone())
            .set(PaddingBottom, padding)
    }

    pub fn gap<T>(self, gap: ContextValue<T>) -> Self
    where
        T: Into<Length> + 'static,
    {
        let gap = gap.map(Into::into);
        self.set(ColumnGap, gap.clone()).set(RowGap, gap)
    }

    pub fn custom<CS>(self, custom: impl FnOnce(CS) -> CS) -> Self
    where
        CS: Default + Clone + Into<Style> + From<Style>,
    {
        self.merge(custom(CS::default()).into())
    }

    pub fn apply_border_radius(self, border_radius: BorderRadius) -> Self {
        self.merge(Style::new().apply_border_radius(border_radius))
    }

    pub fn apply_box_shadows(self, shadow: impl Into<SmallVec<[BoxShadow; 3]>>) -> Self {
        self.set(BoxShadowProp, shadow.into())
    }

    pub fn transition_background(self, transition: Transition) -> Self {
        self.merge(Style::new().transition_background(transition))
    }

    pub fn border_bottom(self, width: impl Into<Pt>) -> Self {
        self.set(BorderBottom, Stroke::new(width.into().0))
    }

    pub fn outline(self, width: impl Into<Pt>) -> Self {
        self.set(Outline, Stroke::new(width.into().0))
    }
}

fn fx_hash_map_with_capacity<K, V>(capacity: usize) -> FxHashMap<K, V> {
    FxHashMap::with_capacity_and_hasher(capacity, Default::default())
}

pub(super) fn take_any<T: Any + Clone>(value: Rc<dyn Any>) -> T {
    Rc::downcast::<T>(value)
        .map(|rc| Rc::try_unwrap(rc).unwrap_or_else(|rc| (*rc).clone()))
        .unwrap_or_else(|_| panic!("unexpected style map payload type"))
}

/// The structural selector rules stored in a [`Style`], each with the style it applies.
#[derive(Clone)]
pub struct StructuralSelectors(pub(super) StructuralSelectorRules);

impl StructuralSelectors {
    /// Each rule's selector and the style it applies.
    pub fn iter(&self) -> impl Iterator<Item = (&StructuralSelector, &Style)> {
        self.0.iter().map(|(selector, style)| (selector, &**style))
    }
}

/// The responsive selector rules stored in a [`Style`], each with the style it applies.
#[derive(Clone)]
pub struct ResponsiveSelectors(pub(super) ResponsiveSelectorRules);

impl ResponsiveSelectors {
    /// Each rule's selector, for display, and the style it applies.
    pub fn iter(&self) -> impl Iterator<Item = (&impl std::fmt::Debug, &Style)> {
        self.0.iter().map(|(selector, style)| (selector, &**style))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ResponsiveSelector {
    ScreenSize(ScreenSize),
    MinWidth(Pt),
    MaxWidth(Pt),
    WidthRange { min: Pt, max: Pt },
}

impl ResponsiveSelector {
    pub(super) fn matches(&self, width: f64) -> bool {
        match self {
            ResponsiveSelector::ScreenSize(size) => {
                let bp = GridBreakpoints::default().get_width_bp(width);
                size.breakpoints().contains(&bp)
            }
            ResponsiveSelector::MinWidth(min) => width >= min.0,
            ResponsiveSelector::MaxWidth(max) => width <= max.0,
            ResponsiveSelector::WidthRange { min, max } => width >= min.0 && width <= max.0,
        }
    }
}

style_key_selector!(selector_xs, StyleSelectors::empty().responsive());
style_key_selector!(selector_sm, StyleSelectors::empty().responsive());
style_key_selector!(selector_md, StyleSelectors::empty().responsive());
style_key_selector!(selector_lg, StyleSelectors::empty().responsive());
style_key_selector!(selector_xl, StyleSelectors::empty().responsive());
style_key_selector!(selector_xxl, StyleSelectors::empty().responsive());

pub(super) fn screen_size_bp_to_key(breakpoint: ScreenSizeBp) -> StyleKey {
    match breakpoint {
        ScreenSizeBp::Xs => selector_xs(),
        ScreenSizeBp::Sm => selector_sm(),
        ScreenSizeBp::Md => selector_md(),
        ScreenSizeBp::Lg => selector_lg(),
        ScreenSizeBp::Xl => selector_xl(),
        ScreenSizeBp::Xxl => selector_xxl(),
    }
}

pub(super) fn structural_selectors_key() -> StyleKey {
    StyleKey {
        info: &STRUCTURAL_SELECTORS_INFO,
    }
}

pub(super) fn responsive_selectors_key() -> StyleKey {
    StyleKey {
        info: &RESPONSIVE_SELECTORS_INFO,
    }
}

#[derive(Clone)]
pub struct Style {
    pub(super) map: Rc<StyleMap>,
    inherited_context: Option<Rc<StyleMap>>,
    /// Deterministic identity for style merges.
    merge_id: u64,
    /// Cached flag indicating whether this style contains any class maps.
    /// This enables O(1) early-exit in `apply_only_class_maps` for the common case
    /// where a view's style has no class definitions.
    has_class_maps: bool,
    /// Cached flag indicating whether this style contains any inherited properties.
    /// This enables O(1) early-exit in `apply_only_inherited` for the common case
    /// where a view's style has no inherited properties.
    has_inherited: bool,
    /// Cached bitmask of which selectors are present in this style (including nested).
    /// Updated incrementally when selectors are added via `apply_iter`, `set_selector`, etc.
    /// Enables O(1) checks in `resolve_selectors` to skip absent selectors.
    pub(super) cached_selectors: StyleSelectors,
    /// Cached flag indicating whether this style contains any context-dependent values outside
    /// its selectors and classes. The style cache leaves such styles out.
    has_context_values: bool,
    /// The effect context that was active when this style was created.
    /// This is restored when evaluating context mappings and selectors to ensure
    /// reactive dependencies are tracked correctly.
    pub(super) effect_context: Option<Rc<dyn floem_reactive::EffectTrait>>,
}
impl Default for Style {
    fn default() -> Self {
        Self::with_capacity(0)
    }
}

impl Style {
    pub(super) fn with_capacity(capacity: usize) -> Self {
        let effect_context = floem_reactive::Runtime::get_current_effect();
        let map = Rc::new(fx_hash_map_with_capacity(capacity));
        Self {
            merge_id: next_style_merge_id(),
            map,
            inherited_context: None,
            has_class_maps: false,
            has_inherited: false,
            cached_selectors: StyleSelectors::empty(),
            has_context_values: false,
            effect_context,
        }
    }

    pub(super) fn map_mut(&mut self) -> &mut StyleMap {
        Rc::make_mut(&mut self.map)
    }

    /// The keys of every entry this style stores.
    pub fn keys(&self) -> impl Iterator<Item = StyleKey> + '_ {
        self.map.keys().copied()
    }

    /// The stored entry for `key`, as the engine keeps it.
    #[doc(hidden)]
    pub fn get_raw(&self, key: StyleKey) -> Option<&Rc<dyn Any>> {
        self.map.get(&key)
    }

    /// Whether this style stores an entry for `key`.
    pub fn contains_key(&self, key: StyleKey) -> bool {
        self.map.contains_key(&key)
    }

    /// Whether this style stores no entries.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Every stored entry, as the engine keeps it.
    #[doc(hidden)]
    pub fn entries(&self) -> impl Iterator<Item = (&StyleKey, &Rc<dyn Any>)> + '_ {
        self.map.iter()
    }

    /// Stores `value` for `key` as is. `value` must be the type the engine stores for `key`,
    /// or a later read of that prop panics.
    #[doc(hidden)]
    pub fn insert_raw(&mut self, key: StyleKey, value: Rc<dyn Any>) {
        self.map_mut().insert(key, value);
    }

    /// Removes every entry.
    #[doc(hidden)]
    pub fn clear(&mut self) {
        self.map_mut().clear();
    }

    pub fn new() -> Self {
        Self::with_capacity(0)
    }

    #[doc(hidden)]
    pub fn with_inherited_context(mut self, inherited: &Style) -> Self {
        self.inherited_context = Some(inherited.map.clone());
        self
    }

    /// Apply only inherited properties from `from` style to `to` style.
    /// This is used during style propagation to pass inherited values to children.
    ///
    /// Only properties marked as `inherited: true` in their `StylePropInfo` are applied.
    /// This is more efficient than `apply_mut` when we only need to propagate
    /// inherited properties like font-size, color, etc.
    #[doc(hidden)]
    pub fn apply_only_inherited(to: &mut Style, from: &Style) {
        if from.any_inherited() {
            for (k, v) in from.map.iter().filter(|(p, _)| p.inherited()) {
                let StyleKeyInfo::Prop(info) = k.info else {
                    continue;
                };
                to.map_mut()
                    .insert(*k, (info.resolve_inherited_any)(&**v, from));
                to.has_inherited = true;
            }
            to.merge_id = combine_merge_ids(to.merge_id, from.merge_id);
        }
    }

    /// Apply inherited properties and class nested maps from `from` style to `to` style.
    ///
    /// This is used during style propagation to pass both inherited values and
    /// class definitions to children. Class nested maps (like `.class(LabelClass, ...)`)
    /// need to flow to descendants so they can apply the styling when they have matching classes.
    #[doc(hidden)]
    pub fn apply_inherited_and_class_maps(to: &mut Rc<Style>, from: &Style) {
        let has_inherited = from.any_inherited();
        // O(1) check using cached flag
        let has_class_maps = from.has_class_maps;

        if has_inherited || has_class_maps {
            let mut new_style = (**to).clone();

            // Apply inherited properties
            if has_inherited {
                for (k, v) in from.map.iter().filter(|(p, _)| p.inherited()) {
                    let StyleKeyInfo::Prop(info) = k.info else {
                        continue;
                    };
                    new_style
                        .map_mut()
                        .insert(*k, (info.resolve_inherited_any)(&**v, from));
                    new_style.has_inherited = true;
                }
                new_style.merge_id = combine_merge_ids(new_style.merge_id, from.merge_id);
            }

            // Apply class nested maps so they flow to descendants
            if has_class_maps {
                let class_maps = from
                    .map
                    .iter()
                    .filter(|(k, _)| matches!(k.info, StyleKeyInfo::Class(..)));
                new_style.apply_iter(class_maps, None);
                new_style.merge_id = combine_merge_ids(new_style.merge_id, from.merge_id);
            }

            *to = Rc::new(new_style);
        }
    }

    /// Apply only class nested maps from `from` style to `to` style.
    /// This is used during style propagation to pass class definitions to children.
    ///
    /// Only class nested maps (`.class(SomeClass, ...)`) are applied, not inherited props.
    #[doc(hidden)]
    pub fn apply_only_class_maps(to: &mut Style, from: &Style) {
        if !from.has_class_maps {
            return;
        }
        let class_maps = from
            .map
            .iter()
            .filter(|(k, _)| matches!(k.info, StyleKeyInfo::Class(..)));
        to.apply_iter(class_maps, None);
        to.merge_id = combine_merge_ids(to.merge_id, from.merge_id);
    }

    pub(crate) fn merge_id(&self) -> u64 {
        self.merge_id
    }

    /// Returns the raw pointer of the inner `Rc<FxHashMap>` as a `usize`.
    /// Used by the style cache for O(1) identity comparison.
    pub(super) fn map_ptr(&self) -> usize {
        Rc::as_ptr(&self.map) as usize
    }

    /// Whether this style contains any context-dependent values.
    #[doc(hidden)]
    pub fn has_context_values(&self) -> bool {
        self.has_context_values
    }

    /// Whether this style's value of `P` is a context value.
    pub(super) fn is_context<P: StyleProp>(&self) -> bool {
        self.map
            .get(&P::key())
            .and_then(|value| value.downcast_ref::<StyleMapValue<P::Type>>())
            .is_some_and(|value| matches!(value, StyleMapValue::Context(_)))
    }

    /// Whether this style contains structural selectors (`:first-child`, `:nth-child`, etc.).
    /// Styles with structural selectors depend on `child_index`/`sibling_count` which are
    /// per-position values not captured in the cache key, so they must be excluded from caching.
    #[doc(hidden)]
    pub fn has_structural_selectors(&self) -> bool {
        self.map.contains_key(&structural_selectors_key())
    }

    #[doc(hidden)]
    pub fn class_maps_eq(&self, other: &Style) -> SmallVec<[StyleClassRef; 4]> {
        // Pass 1: every Class entry in self must exist in other
        let mut changed = SmallVec::new();
        for (k, v) in self.map.iter() {
            let StyleKeyInfo::Class(_) = k.info else {
                continue;
            };

            match other.map.get(k) {
                Some(other_v) => {
                    let v_style = v.downcast_ref::<Style>().unwrap();
                    let other_v_style = other_v.downcast_ref::<Style>().unwrap();

                    if v_style.merge_id != other_v_style.merge_id {
                        changed.push(StyleClassRef { key: *k });
                    }
                }
                None => {
                    changed.push(StyleClassRef { key: *k });
                }
            }
        }

        // Pass 2: ensure other does not contain extra Class entries
        for k in other.map.keys() {
            if !matches!(k.info, StyleKeyInfo::Class(..)) {
                continue;
            }

            if !self.map.contains_key(k) {
                changed.push(StyleClassRef { key: *k });
            }
        }

        changed
    }

    pub(super) fn get_transition<P: StyleProp>(&self) -> Option<Transition> {
        self.map
            .get(&P::prop_ref().info().transition_key)
            .map(|v| v.downcast_ref::<Transition>().unwrap().clone())
    }

    fn get_prop_from_map<P: StyleProp>(map: &StyleMap, context_style: &Style) -> Option<P::Type> {
        map.get(&P::key()).and_then(
            |v| match v.downcast_ref::<StyleMapValue<P::Type>>().unwrap() {
                StyleMapValue::Animated(v) | StyleMapValue::Val(v) => Some(v.clone()),
                StyleMapValue::Context(context_value) => Some(context_value.resolve(context_style)),
                StyleMapValue::Unset => None,
            },
        )
    }

    fn get_style_value_from_map<P: StyleProp>(
        map: &StyleMap,
        context_style: &Style,
    ) -> Option<StyleValue<P::Type>> {
        map.get(&P::key()).map(
            |v| match v.downcast_ref::<StyleMapValue<P::Type>>().unwrap() {
                StyleMapValue::Val(v) => StyleValue::Val(v.clone()),
                StyleMapValue::Animated(v) => StyleValue::Animated(v.clone()),
                StyleMapValue::Context(v) => StyleValue::Val(v.resolve(context_style)),
                StyleMapValue::Unset => StyleValue::Unset,
            },
        )
    }

    pub(super) fn get_prop_or_default<P: StyleProp>(&self) -> P::Type {
        self.get_prop::<P>().unwrap_or_else(|| P::default_value())
    }

    /// The value of `P` set on this style or carried in its inherited context, if any.
    pub fn get_prop<P: StyleProp>(&self) -> Option<P::Type> {
        Self::get_prop_from_map::<P>(&self.map, self).or_else(|| {
            self.inherited_context
                .as_ref()
                .and_then(|map| Self::get_prop_from_map::<P>(map, self))
        })
    }

    pub(super) fn get_prop_style_value<P: StyleProp>(&self) -> StyleValue<P::Type> {
        Self::get_style_value_from_map::<P>(&self.map, self)
            .or_else(|| {
                self.inherited_context
                    .as_ref()
                    .and_then(|map| Self::get_style_value_from_map::<P>(map, self))
            })
            .unwrap_or(StyleValue::Base)
    }

    /// The props this style stores a value for.
    pub fn style_props(&self) -> impl Iterator<Item = StylePropRef> + '_ {
        self.map.keys().filter_map(|p| match p.info {
            StyleKeyInfo::Prop(..) => Some(StylePropRef { key: *p }),
            _ => None,
        })
    }

    pub(crate) fn selectors(&self) -> StyleSelectors {
        self.cached_selectors
    }

    /// Recompute selectors by traversing the map. Used for debug assertions.
    #[cfg(debug_assertions)]
    pub(super) fn compute_selectors_slow(&self) -> StyleSelectors {
        let mut result = StyleSelectors::empty();

        for (k, v) in self.map.iter() {
            match k.info {
                StyleKeyInfo::Selector(selector) => {
                    result = result
                        .union(*selector)
                        .union(v.downcast_ref::<Style>().unwrap().selectors());
                }
                StyleKeyInfo::StructuralSelectors => {
                    let rules = &v.downcast_ref::<StructuralSelectors>().unwrap().0;
                    for (_, nested_style) in rules {
                        result = result.union(nested_style.as_ref().selectors());
                    }
                }
                StyleKeyInfo::ResponsiveSelectors => {
                    result = result.responsive();
                    let rules = &v.downcast_ref::<ResponsiveSelectors>().unwrap().0;
                    for (_, nested_style) in rules {
                        result = result.union(nested_style.as_ref().selectors());
                    }
                }
                StyleKeyInfo::DebugGroup(..) => {}
                _ => {}
            }
        }

        result
    }

    pub fn apply_class<C: StyleClass>(mut self, _class: C) -> Style {
        if let Some(map) = self.map.get(&C::key()).cloned() {
            self.apply_mut(map.downcast_ref::<Style>().unwrap());
        }
        self
    }

    pub fn apply_selectors(mut self, selectors: &[StyleSelector]) -> Style {
        for selector in selectors {
            if let Some(map) = self.get_nested_map(selector.to_key()) {
                let resolved = map.apply_selectors(selectors);
                self.apply_mut(&resolved);
            }
        }
        if self.get(Selected)
            && let Some(map) = self.get_nested_map(StyleSelector::Selected.to_key())
        {
            let resolved = map.apply_selectors(&[StyleSelector::Selected]);
            self.apply_mut(&resolved);
        }
        self
    }

    /// Build style values from a context prop without introducing a deferred style map pass.
    ///
    /// The closure runs immediately and must produce an ordinary style map. Any deferred
    /// context work is captured at the individual property-value level through
    /// [`ContextRef::map`].
    pub fn with<P: StyleProp>(self, f: impl FnOnce(ExprStyle, ContextRef<P>) -> ExprStyle) -> Self {
        f(ExprStyle { style: self }, ContextRef::default()).style
    }

    pub(super) fn get_nested_map(&self, key: StyleKey) -> Option<Style> {
        self.map
            .get(&key)
            .map(|map| map.downcast_ref::<Style>().unwrap().clone())
    }

    /// Whether this style turns on the debug group under `key`.
    pub fn debug_group_enabled(&self, key: StyleKey) -> bool {
        self.map
            .get(&key)
            .and_then(|value| value.downcast_ref::<bool>().copied())
            .unwrap_or(false)
    }

    pub(super) fn remove_nested_map(&mut self, key: StyleKey) -> Option<Style> {
        let removed = self.map_mut().remove(&key).map(take_any::<Style>);
        if removed.is_some() {
            self.merge_id = next_style_merge_id();
        }
        removed
    }

    /// Check if this style has any inherited properties.
    /// Used to determine if children should be re-styled when this view's style changes.
    /// O(1) using cached flag.
    #[doc(hidden)]
    pub fn any_inherited(&self) -> bool {
        self.has_inherited
    }

    pub(super) fn inherited(&self) -> Style {
        let mut new = Style::new();
        if self.any_inherited() {
            let inherited = self.map.iter().filter(|(p, _)| p.inherited());

            new.apply_iter(inherited, None);
            new.merge_id = combine_merge_ids(new.merge_id, self.merge_id);
        }
        new
    }

    fn set_selector(&mut self, selector: StyleSelector, map: Style) {
        self.set_map_selector(selector.to_key(), map)
    }

    fn set_structural_selector(&mut self, selector: StructuralSelector, map: Style) {
        self.cached_selectors |= map.cached_selectors;
        let key = structural_selectors_key();
        let mut rules = self
            .map_mut()
            .remove(&key)
            .map(|current| take_any::<StructuralSelectors>(current).0)
            .unwrap_or_default();
        rules.push((selector, Rc::new(map)));
        self.map_mut()
            .insert(key, Rc::new(StructuralSelectors(rules)));
        self.merge_id = next_style_merge_id();
    }

    fn set_responsive_selector(&mut self, selector: ResponsiveSelector, map: Style) {
        self.cached_selectors |= StyleSelectors::RESPONSIVE;
        self.cached_selectors |= map.cached_selectors;
        let key = responsive_selectors_key();
        let mut rules = self
            .map_mut()
            .remove(&key)
            .map(|current| take_any::<ResponsiveSelectors>(current).0)
            .unwrap_or_default();
        rules.push((selector, Rc::new(map)));
        self.map_mut()
            .insert(key, Rc::new(ResponsiveSelectors(rules)));
        self.merge_id = next_style_merge_id();
    }

    fn set_map_selector(&mut self, key: StyleKey, map: Style) {
        // Track selector presence
        if let StyleKeyInfo::Selector(sel) = key.info {
            self.cached_selectors |= *sel;
            self.cached_selectors |= map.cached_selectors;
        }
        let value = if let Some(current) = self.map_mut().remove(&key) {
            let mut current: Style = take_any(current);
            current.apply_mut(&map);
            Rc::new(current)
        } else {
            Rc::new(map)
        };
        self.map_mut().insert(key, value);
        self.merge_id = next_style_merge_id();
    }

    fn set_class(&mut self, class: StyleClassRef, map: Style) {
        self.has_class_maps = true;
        self.set_map_selector(class.key, map)
    }

    pub fn debug_group<G: StyleDebugGroup>(mut self, _group: G) -> Self {
        self.map_mut().insert(G::key(), Rc::new(true));
        self.merge_id = next_style_merge_id();
        self
    }

    pub fn unset_debug_group<G: StyleDebugGroup>(mut self, _group: G) -> Self {
        self.map_mut().insert(G::key(), Rc::new(false));
        self.merge_id = next_style_merge_id();
        self
    }

    pub fn builtin(&self) -> BuiltinStyle<'_> {
        BuiltinStyle { style: self }
    }

    #[doc(hidden)]
    pub fn apply_iter<'a>(
        &mut self,
        iter: impl Iterator<Item = (&'a StyleKey, &'a Rc<dyn Any>)>,
        source_effect_context: Option<Rc<dyn floem_reactive::EffectTrait>>,
    ) {
        if self.effect_context.is_none() && source_effect_context.is_some() {
            self.effect_context = source_effect_context;
        }
        for (k, v) in iter {
            match k.info {
                StyleKeyInfo::Class(..) | StyleKeyInfo::Selector(..) => {
                    // Track class maps for O(1) early-exit in apply_only_class_maps
                    if matches!(k.info, StyleKeyInfo::Class(..)) {
                        self.has_class_maps = true;
                    }
                    // Track selectors for O(1) selector presence checks
                    if let StyleKeyInfo::Selector(sel) = k.info {
                        self.cached_selectors |= *sel;
                        if let Some(nested) = v.downcast_ref::<Style>() {
                            self.cached_selectors |= nested.cached_selectors;
                        }
                    }
                    if let Some(existing_rc) = self.map_mut().remove(k) {
                        if Rc::ptr_eq(&existing_rc, v) {
                            self.map_mut().insert(*k, existing_rc);
                            continue;
                        }

                        let mut current: Style = take_any(existing_rc);
                        current.apply_mut(v.downcast_ref::<Style>().unwrap());
                        self.map_mut().insert(*k, Rc::new(current));
                    } else {
                        self.map_mut().insert(*k, v.clone());
                    }
                }
                StyleKeyInfo::StructuralSelectors => {
                    // Propagate nested selectors from structural rules
                    let rules = &v.downcast_ref::<StructuralSelectors>().unwrap().0;
                    for (_, nested) in rules {
                        self.cached_selectors |= nested.cached_selectors;
                    }
                    let merged = if let Some(current) = self.map_mut().remove(k) {
                        let new_rules = &v.downcast_ref::<StructuralSelectors>().unwrap().0;
                        let current: StructuralSelectors = take_any(current);
                        let mut merged: StructuralSelectorRules = current.0;
                        merged.extend(new_rules.iter().cloned());
                        Rc::new(StructuralSelectors(merged))
                    } else {
                        v.clone()
                    };
                    self.map_mut().insert(*k, merged);
                }
                StyleKeyInfo::ResponsiveSelectors => {
                    self.cached_selectors |= StyleSelectors::RESPONSIVE;
                    // Propagate nested selectors from responsive rules
                    let rules = &v.downcast_ref::<ResponsiveSelectors>().unwrap().0;
                    for (_, nested) in rules {
                        self.cached_selectors |= nested.cached_selectors;
                    }
                    let merged = if let Some(current) = self.map_mut().remove(k) {
                        let new_rules = &v.downcast_ref::<ResponsiveSelectors>().unwrap().0;
                        let current: ResponsiveSelectors = take_any(current);
                        let mut merged: ResponsiveSelectorRules = current.0;
                        merged.extend(new_rules.iter().cloned());
                        Rc::new(ResponsiveSelectors(merged))
                    } else {
                        v.clone()
                    };
                    self.map_mut().insert(*k, merged);
                }
                StyleKeyInfo::DeferredEffects => {
                    let merged = if let Some(current) = self.map_mut().remove(k) {
                        let mut current: Vec<DeferredStyleEffect> = take_any(current);
                        current.extend(
                            v.downcast_ref::<Vec<DeferredStyleEffect>>()
                                .unwrap()
                                .iter()
                                .cloned(),
                        );
                        Rc::new(current)
                    } else {
                        v.clone()
                    };
                    self.map_mut().insert(*k, merged);
                }
                StyleKeyInfo::Transition | StyleKeyInfo::DebugGroup(..) => {
                    self.map_mut().insert(*k, v.clone());
                }
                StyleKeyInfo::Prop(info) => {
                    // Track inherited props for O(1) early-exit in apply_only_inherited
                    if info.inherited {
                        self.has_inherited = true;
                    }
                    self.map_mut().insert(*k, v.clone());
                }
            }
        }
    }

    /// Applies `over` on top of this style in place; values in `over` win.
    pub fn apply_mut(&mut self, over: &Style) {
        // FAST PATH: identical semantic payload identity
        if self.merge_id == over.merge_id {
            return;
        }
        let over_merge_id = over.merge_id;
        let effect_context = over.effect_context.clone();
        self.apply_iter(over.map.iter(), effect_context);
        self.has_context_values |= over.has_context_values;
        self.merge_id = combine_merge_ids(self.merge_id, over_merge_id);
    }

    /// Apply another `Style` to this style, returning a new `Style` with the overrides
    ///
    /// `StyleValue::Val` will override the value with the given value
    /// `StyleValue::Unset` will unset the value, causing it to fall back to the default.
    /// `StyleValue::Base` will leave the value as-is, whether falling back to the default
    /// or using the value in the `Style`.
    pub fn apply(mut self, over: Style) -> Style {
        self.apply_mut(&over);
        self
    }

    pub fn map(self, over: impl FnOnce(Self) -> Self) -> Self {
        over(self)
    }

    /// Apply multiple `Style`s to this style, returning a new `Style` with the overrides.
    /// Later styles take precedence over earlier styles.
    pub fn apply_overriding_styles(self, overrides: impl Iterator<Item = Style>) -> Style {
        overrides.fold(self, |acc, x| acc.apply(x))
    }
}

impl Debug for Style {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Style")
            .field(
                "map",
                &self
                    .map
                    .iter()
                    .map(|(p, v)| (*p, (p.debug_any(&**v))))
                    .collect::<HashMap<StyleKey, String>>(),
            )
            .finish()
    }
}

style_key_selector!(
    hover,
    StyleSelectors::empty().set_selector(StyleSelector::Hover, true)
);
style_key_selector!(
    file_hover,
    StyleSelectors::empty().set_selector(StyleSelector::FileHover, true)
);
style_key_selector!(
    focus,
    StyleSelectors::empty().set_selector(StyleSelector::Focus, true)
);
style_key_selector!(
    focus_visible,
    StyleSelectors::empty().set_selector(StyleSelector::FocusVisible, true)
);
style_key_selector!(
    focus_within,
    StyleSelectors::empty().set_selector(StyleSelector::FocusWithin, true)
);
style_key_selector!(
    disabled,
    StyleSelectors::empty().set_selector(StyleSelector::Disabled, true)
);
style_key_selector!(
    active,
    StyleSelectors::empty().set_selector(StyleSelector::Active, true)
);
style_key_selector!(
    dragging,
    StyleSelectors::empty().set_selector(StyleSelector::Dragging, true)
);
style_key_selector!(
    selected,
    StyleSelectors::empty().set_selector(StyleSelector::Selected, true)
);
style_key_selector!(
    darkmode,
    StyleSelectors::empty().set_selector(StyleSelector::DarkMode, true)
);

impl StyleSelector {
    pub(super) fn to_key(self) -> StyleKey {
        match self {
            StyleSelector::Hover => hover(),
            StyleSelector::Focus => focus(),
            StyleSelector::FocusVisible => focus_visible(),
            StyleSelector::FocusWithin => focus_within(),
            StyleSelector::Disabled => disabled(),
            StyleSelector::Active => active(),
            StyleSelector::Dragging => dragging(),
            StyleSelector::Selected => selected(),
            StyleSelector::DarkMode => darkmode(),
            StyleSelector::FileHover => file_hover(),
        }
    }
}

impl Style {
    fn deferred_effects(&self) -> impl Iterator<Item = &DeferredStyleEffect> {
        self.map
            .get(&DEFERRED_EFFECTS_KEY)
            .into_iter()
            .flat_map(|effects| {
                effects
                    .downcast_ref::<Vec<DeferredStyleEffect>>()
                    .into_iter()
                    .flat_map(|effects| effects.iter())
            })
    }

    /// Whether this style has deferred effects of its own, outside its selectors and classes.
    pub(super) fn has_deferred_effects(&self) -> bool {
        self.map.contains_key(&DEFERRED_EFFECTS_KEY)
    }

    pub(super) fn run_deferred_effects(&self) {
        for effect in self.deferred_effects() {
            effect.run(self);
        }
    }

    fn push_deferred_effect(mut self, effect: DeferredStyleEffect) -> Self {
        let mut effects = self
            .map
            .get(&DEFERRED_EFFECTS_KEY)
            .and_then(|effects| effects.downcast_ref::<Vec<DeferredStyleEffect>>())
            .cloned()
            .unwrap_or_default();
        effects.push(effect);
        self.map_mut()
            .insert(DEFERRED_EFFECTS_KEY, Rc::new(effects));
        self.merge_id = next_style_merge_id();
        self
    }

    /// Gets the value of a style property, returning the default if not set.
    pub fn get<P: StyleProp>(&self, _prop: P) -> P::Type {
        self.get_prop_or_default::<P>()
    }

    /// Gets the raw style value of a property, including unset and base states.
    pub fn get_style_value<P: StyleProp>(&self, _prop: P) -> StyleValue<P::Type> {
        self.get_prop_style_value::<P>()
    }

    /// Sets a style property to a specific value.
    pub fn set<P: StyleProp>(self, prop: P, value: impl Into<P::Type>) -> Self {
        self.set_style_value(prop, StyleValue::Val(value.into()))
    }

    /// Sets a property to a deferred context-derived value.
    pub fn set_context<P: StyleProp>(self, prop: P, value: ContextValue<P::Type>) -> Self {
        self.set_style_value(prop, StyleValue::Context(value))
    }

    /// Register a deferred side effect for a context prop.
    ///
    /// Unlike [`ContextRef::map`], this does not produce a property value. The closure is
    /// guaranteed to run during nested-style resolution after inherited context has been
    /// attached, even if no property later reads the context value.
    ///
    /// Use this for debug-view setup and similar side effects:
    /// `Style::new().defer::<Theme>(|t| color.set(t.primary()))`.
    pub fn defer<P: StyleProp>(self, f: impl Fn(P::Type) + 'static) -> Self
    where
        P::Type: 'static,
    {
        self.push_deferred_effect(ContextRef::<P>::default().into_deferred(f))
    }

    pub fn set_from_context<C: StyleProp, P: StyleProp>(
        self,
        prop: P,
        context: ContextRef<C>,
        f: impl Fn(C::Type) -> P::Type + 'static,
    ) -> Self
    where
        C::Type: 'static,
        P::Type: 'static,
    {
        self.set_context(prop, context.map(f))
    }

    /// Sets a property to a deferred optional context-derived value.
    ///
    /// `None` resolves to an unset property, allowing the base/fallback style to win.
    pub fn set_context_opt<P: StyleProp<Type = Option<T>>, T: 'static>(
        self,
        prop: P,
        value: ContextValue<Option<T>>,
    ) -> Self {
        self.set_style_value(prop, StyleValue::Context(value))
    }

    pub fn set_from_context_opt<C: StyleProp, P: StyleProp<Type = Option<T>>, T: 'static>(
        self,
        prop: P,
        context: ContextRef<C>,
        f: impl Fn(C::Type) -> Option<T> + 'static,
    ) -> Self
    where
        C::Type: 'static,
    {
        self.set_context_opt(prop, context.map(f))
    }

    pub fn set_style_value<P: StyleProp>(mut self, _prop: P, value: StyleValue<P::Type>) -> Self {
        let previous_value = self.map.get(&P::key()).cloned();
        let insert = match value {
            StyleValue::Val(value) => StyleMapValue::Val(value),
            StyleValue::Animated(value) => StyleMapValue::Animated(value),
            StyleValue::Context(value) => {
                self.has_context_values = true;
                let previous_value = previous_value.clone();
                StyleMapValue::Context(ContextValue::new(move |style| {
                    let mut base_style = style.clone();
                    base_style.map_mut().remove(&P::key());
                    // A deferred value for property `P` is allowed to read `P` from context,
                    // e.g. `FontSize := FontSize * 0.8`. If we resolved against the current
                    // style as-is, that lookup would see the context expression we are
                    // installing right now and recurse forever.
                    //
                    // Instead, same-prop context reads resolve against the previous effective
                    // value for `P`: the previous local value if there was one, otherwise the
                    // inherited fallback carried by `Style`.
                    if let Some(previous_value) = previous_value.clone() {
                        let previous_value = match previous_value
                            .downcast_ref::<StyleMapValue<P::Type>>()
                            .unwrap()
                        {
                            StyleMapValue::Val(value) | StyleMapValue::Animated(value) => {
                                Some(value.clone())
                            }
                            StyleMapValue::Context(context_value) => {
                                Some(context_value.resolve(&base_style))
                            }
                            StyleMapValue::Unset => None,
                        };

                        if let Some(previous_value) = previous_value {
                            base_style
                                .map_mut()
                                .insert(P::key(), Rc::new(StyleMapValue::Val(previous_value)));
                        }
                    }
                    value.resolve(&base_style)
                }))
            }
            StyleValue::Unset => StyleMapValue::Unset,
            StyleValue::Base => {
                if self.map_mut().remove(&P::key()).is_some() {
                    self.merge_id = next_style_merge_id();
                }
                return self;
            }
        };
        // Track inherited props for O(1) early-exit in apply_only_inherited
        if P::prop_ref().info().inherited {
            self.has_inherited = true;
        }
        self.map_mut().insert(P::key(), Rc::new(insert));
        self.merge_id = next_style_merge_id();
        self
    }

    /// Sets a transition animation for a specific style property.
    pub fn transition<P: StyleProp>(mut self, _prop: P, transition: Transition) -> Self {
        self.map_mut()
            .insert(P::prop_ref().info().transition_key, Rc::new(transition));
        self.merge_id = next_style_merge_id();
        self
    }

    pub(super) fn selector(
        mut self,
        selector: StyleSelector,
        style: impl FnOnce(Style) -> Style,
    ) -> Self {
        let over = style(Style::default());
        self.set_selector(selector, over);
        self
    }

    pub(super) fn structural_selector(
        mut self,
        selector: StructuralSelector,
        style: impl FnOnce(Style) -> Style,
    ) -> Self {
        let over = style(Style::default());
        self.set_structural_selector(selector, over);
        self
    }

    /// The visual style to apply when the mouse hovers over the view
    pub fn hover(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.selector(StyleSelector::Hover, style)
    }

    /// The visual style to apply when the view has keyboard focus.
    pub fn focus(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.selector(StyleSelector::Focus, style)
    }

    /// Similar to the `:focus-visible` css selector, this style only activates when the view was focused via tab or arrow navigation.
    pub fn focus_visible(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.selector(StyleSelector::FocusVisible, style)
    }

    /// Similar to the `:focus-within` css selector, this style activates when this
    /// view or any descendant is in the focus path.
    pub fn focus_within(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.selector(StyleSelector::FocusWithin, style)
    }

    /// Similar to the `:first-child` css selector.
    pub fn first_child(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.structural_selector(StructuralSelector::FirstChild, style)
    }

    /// Similar to the `:last-child` css selector.
    pub fn last_child(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.structural_selector(StructuralSelector::LastChild, style)
    }

    /// Similar to the `:nth-child(...)` css selector.
    pub fn nth_child(self, nth: NthChild, style: impl FnOnce(Style) -> Style) -> Self {
        self.structural_selector(StructuralSelector::NthChild(nth), style)
    }

    /// Convenience for `:nth-child(odd)`.
    pub fn odd(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.nth_child(NthChild::odd(), style)
    }

    /// Convenience for `:nth-child(even)`.
    pub fn even(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.nth_child(NthChild::even(), style)
    }

    /// The visual style to apply when the view is in a selected state.
    pub fn selected(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.selector(StyleSelector::Selected, style)
    }

    /// The visual style to apply when the view is being dragged
    pub fn drag(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.selector(StyleSelector::Dragging, style)
    }

    /// The visual style to apply when the view is disabled.
    pub fn disabled(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.selector(StyleSelector::Disabled, style)
    }

    /// The visual style to apply when the application is in dark mode.
    pub fn dark_mode(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.selector(StyleSelector::DarkMode, style)
    }

    /// The visual style to apply when a file is being dragged over the view.
    pub fn file_hover(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.selector(StyleSelector::FileHover, style)
    }

    /// The visual style to apply when the view is being actively pressed.
    pub fn active(self, style: impl FnOnce(Style) -> Style) -> Self {
        self.selector(StyleSelector::Active, style)
    }

    /// Applies styles that activate at specific screen sizes (responsive design).
    pub fn responsive(mut self, size: ScreenSize, style: impl FnOnce(Style) -> Style) -> Self {
        let over = style(Style::default());
        self.set_responsive_selector(ResponsiveSelector::ScreenSize(size), over);
        self
    }

    /// Applies styles when window width is at least `min`.
    pub fn min_window_width(
        mut self,
        min: impl Into<Pt>,
        style: impl FnOnce(Style) -> Style,
    ) -> Self {
        let over = style(Style::default());
        self.set_responsive_selector(ResponsiveSelector::MinWidth(min.into()), over);
        self
    }

    /// Applies styles when window width is at most `max`.
    pub fn max_window_width(
        mut self,
        max: impl Into<Pt>,
        style: impl FnOnce(Style) -> Style,
    ) -> Self {
        let over = style(Style::default());
        self.set_responsive_selector(ResponsiveSelector::MaxWidth(max.into()), over);
        self
    }

    /// Applies styles when window width is within `[min, max]` (inclusive).
    pub fn window_width_range(
        mut self,
        min: impl Into<Pt>,
        max: impl Into<Pt>,
        style: impl FnOnce(Style) -> Style,
    ) -> Self {
        let over = style(Style::default());
        self.set_responsive_selector(
            ResponsiveSelector::WidthRange {
                min: min.into(),
                max: max.into(),
            },
            over,
        );
        self
    }

    /// Applies styles to views with a specific CSS class.
    pub fn class<C: StyleClass>(mut self, _class: C, style: impl FnOnce(Style) -> Style) -> Self {
        let over = style(Style::default());
        self.set_class(C::class_ref(), over);
        self
    }

    /// Applies a `CustomStyle` type to the `CustomStyle`'s associated style class.
    ///
    /// For example: if the `CustomStyle` you use is `MyStyle` then it
    /// will apply the custom style to that custom style type's associated style class
    /// which, in this example, is `MyClass`.
    ///
    /// This is especially useful when building a stylesheet or targeting a child view.
    ///
    /// # Examples
    /// ```
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// // In a style sheet or on a parent view
    /// Style::new().custom_style_class(|s: MyStyle| s.style(|s| s.padding(4.0)));
    /// // This style is now set on the `MyClass` class and will be applied to any child that has that class.
    /// ```
    ///
    /// See also: [`Style::custom`](Self::custom) and [`Style::apply_custom`](Self::apply_custom).
    pub fn custom_style_class<CS: CustomStyle>(mut self, style: impl FnOnce(CS) -> CS) -> Self {
        let over = style(CS::default());
        self.set_class(CS::StyleClass::class_ref(), over.into());
        self
    }

    /// Sets the width to 100% of the parent container.
    pub fn width_full(self) -> Self {
        self.width(100.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `width(n.pct())`")]
    #[doc(hidden)]
    pub fn width_pct(self, width: f64) -> Self {
        self.width(width.pct())
    }

    /// Sets the height to 100% of the parent container.
    pub fn height_full(self) -> Self {
        self.height(100.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `height(n.pct())`")]
    #[doc(hidden)]
    pub fn height_pct(self, height: f64) -> Self {
        self.height(height.pct())
    }

    /// Makes the view fully keyboard navigable.
    ///
    /// The view can receive focus via Tab/Shift+Tab navigation, arrow keys,
    /// pointer clicks, and programmatic focus calls. This is the recommended
    /// setting for interactive controls like buttons, inputs, and links.
    /// Keyboard navigable is a strict superset of focusable.
    ///
    /// Equivalent to `set_focus(Focus::Keyboard)`.
    pub fn keyboard_navigable(self) -> Self {
        self.set(Focusable, Focus::Keyboard)
    }

    /// Makes the view focusable by pointer and programmatically, but excludes it
    /// from keyboard navigation. For many elements (especially buttons) you should
    /// probably use [Self::keyboard_navigable].
    ///
    /// The view can be clicked to receive focus or focused via `request_focus()`,
    /// but will not be included in Tab order or arrow key navigation. Useful for
    /// scroll containers, modal backdrops, or roving tabindex patterns.
    /// If you need keyboard traversal, use [Self::keyboard_navigable], which
    /// also enables focusability automatically.
    ///
    /// Equivalent to `set_focus(Focus::PointerAndProgrammatic)`.
    pub fn focusable(self) -> Self {
        self.set(Focusable, Focus::PointerAndProgrammatic)
    }

    /// Sets the font size for text content.
    pub fn font_size(self, size: impl Into<Pt>) -> Self {
        let px = size.into();
        self.set_style_value(FontSize, StyleValue::Val(px.0))
    }

    /// Makes the view non-focusable through any means.
    ///
    /// The view cannot receive focus via keyboard, pointer, or programmatic calls.
    /// Use this for decorative elements or containers that should never be interactive.
    ///
    /// Equivalent to `set_focus(Focus::None)`.
    pub fn focus_none(self) -> Self {
        self.set(Focusable, Focus::None)
    }

    /// Sets the gap between columns to `width` and the gap between rows to `height`, in grid or
    /// flex layouts.
    pub fn row_col_gap(self, width: impl Into<Length>, height: impl Into<Length>) -> Self {
        self.column_gap(width).row_gap(height)
    }

    /// Sets the same gap for both rows and columns in grid or flex layouts.
    pub fn gap(self, gap: impl Into<Length>) -> Self {
        let gap = gap.into();
        self.column_gap(gap).row_gap(gap)
    }

    /// Sets both width and height of the view.
    pub fn size(self, width: impl Into<LengthAuto>, height: impl Into<LengthAuto>) -> Self {
        self.width(width).height(height)
    }

    /// Sets both width and height to 100% of the parent container.
    pub fn size_full(self) -> Self {
        self.size(100.pct(), 100.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `size(w.pct(), h.pct())`")]
    #[doc(hidden)]
    pub fn size_pct(self, width: f64, height: f64) -> Self {
        self.size(width.pct(), height.pct())
    }

    /// Sets the minimum width to 100% of the parent container.
    pub fn min_width_full(self) -> Self {
        self.min_width(100.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `min_width(n.pct())`")]
    #[doc(hidden)]
    pub fn min_width_pct(self, min_width: f64) -> Self {
        self.min_width(min_width.pct())
    }

    /// Sets the minimum height to 100% of the parent container.
    pub fn min_height_full(self) -> Self {
        self.min_height(100.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `min_height(n.pct())`")]
    #[doc(hidden)]
    pub fn min_height_pct(self, min_height: f64) -> Self {
        self.min_height(min_height.pct())
    }

    /// Sets both minimum width and height to 100% of the parent container.
    pub fn min_size_full(self) -> Self {
        self.min_size(100.pct(), 100.pct())
    }

    /// Sets both minimum width and height of the view.
    pub fn min_size(
        self,
        min_width: impl Into<LengthAuto>,
        min_height: impl Into<LengthAuto>,
    ) -> Self {
        self.min_width(min_width).min_height(min_height)
    }

    #[deprecated(since = "0.3.0", note = "use `min_size(w.pct(), h.pct())`")]
    #[doc(hidden)]
    pub fn min_size_pct(self, min_width: f64, min_height: f64) -> Self {
        self.min_size(min_width.pct(), min_height.pct())
    }

    /// Sets the maximum width to 100% of the parent container.
    pub fn max_width_full(self) -> Self {
        self.max_width(100.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `max_width(n.pct())`")]
    #[doc(hidden)]
    pub fn max_width_pct(self, max_width: f64) -> Self {
        self.max_width(max_width.pct())
    }

    /// Sets the maximum height to 100% of the parent container.
    pub fn max_height_full(self) -> Self {
        self.max_height(100.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `max_height(n.pct())`")]
    #[doc(hidden)]
    pub fn max_height_pct(self, max_height: f64) -> Self {
        self.max_height(max_height.pct())
    }

    /// Sets both maximum width and height of the view.
    pub fn max_size(
        self,
        max_width: impl Into<LengthAuto>,
        max_height: impl Into<LengthAuto>,
    ) -> Self {
        self.max_width(max_width).max_height(max_height)
    }

    /// Sets both maximum width and height to 100% of the parent container.
    pub fn max_size_full(self) -> Self {
        self.max_size(100.pct(), 100.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `max_size(w.pct(), h.pct())`")]
    #[doc(hidden)]
    pub fn max_size_pct(self, max_width: f64, max_height: f64) -> Self {
        self.max_size(max_width.pct(), max_height.pct())
    }

    /// Sets the border color for all sides of the view. A border without a color has the text
    /// color, or black if there is none.
    pub fn border_color(self, color: impl Into<Brush>) -> Self {
        let color = color.into();
        self.set(BorderLeftColor, Some(color.clone()))
            .set(BorderTopColor, Some(color.clone()))
            .set(BorderRightColor, Some(color.clone()))
            .set(BorderBottomColor, Some(color))
    }

    /// Sets the border properties for all sides of the view.
    pub fn border(self, border: impl Into<StrokeWrap>) -> Self {
        let border = border.into();
        self.set(BorderLeft, border.0.clone())
            .set(BorderTop, border.0.clone())
            .set(BorderRight, border.0.clone())
            .set(BorderBottom, border.0)
    }

    /// Sets the outline properties of the view.
    pub fn outline(self, outline: impl Into<StrokeWrap>) -> Self {
        self.set_style_value(Outline, StyleValue::Val(outline.into().0))
    }

    /// Sets the left border.
    pub fn border_left(self, border: impl Into<StrokeWrap>) -> Self {
        self.set(BorderLeft, border.into().0)
    }

    /// Sets the top border.
    pub fn border_top(self, border: impl Into<StrokeWrap>) -> Self {
        self.set(BorderTop, border.into().0)
    }

    /// Sets the right border.
    pub fn border_right(self, border: impl Into<StrokeWrap>) -> Self {
        self.set(BorderRight, border.into().0)
    }

    /// Sets the bottom border.
    pub fn border_bottom(self, border: impl Into<StrokeWrap>) -> Self {
        self.set(BorderBottom, border.into().0)
    }

    /// Sets `border_left` and `border_right` to `border`
    pub fn border_horiz(self, border: impl Into<StrokeWrap>) -> Self {
        let border = border.into();
        self.set(BorderLeft, border.0.clone())
            .set(BorderRight, border.0)
    }

    /// Sets `border_top` and `border_bottom` to `border`
    pub fn border_vert(self, border: impl Into<StrokeWrap>) -> Self {
        let border = border.into();
        self.set(BorderTop, border.0.clone())
            .set(BorderBottom, border.0)
    }

    #[deprecated(since = "0.3.0", note = "use `padding_left(n.pct())`")]
    #[doc(hidden)]
    pub fn padding_left_pct(self, padding: f64) -> Self {
        self.padding_left(padding.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `padding_right(n.pct())`")]
    #[doc(hidden)]
    pub fn padding_right_pct(self, padding: f64) -> Self {
        self.padding_right(padding.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `padding_top(n.pct())`")]
    #[doc(hidden)]
    pub fn padding_top_pct(self, padding: f64) -> Self {
        self.padding_top(padding.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `padding_bottom(n.pct())`")]
    #[doc(hidden)]
    pub fn padding_bottom_pct(self, padding: f64) -> Self {
        self.padding_bottom(padding.pct())
    }

    /// Set padding on all directions
    pub fn padding(self, padding: impl Into<Length>) -> Self {
        let padding = padding.into();
        self.set(PaddingLeft, padding)
            .set(PaddingTop, padding)
            .set(PaddingRight, padding)
            .set(PaddingBottom, padding)
    }

    #[deprecated(since = "0.3.0", note = "use `padding(n.pct())`")]
    #[doc(hidden)]
    pub fn padding_pct(self, padding: f64) -> Self {
        self.padding(padding.pct())
    }

    /// Sets `padding_left` and `padding_right` to `padding`
    pub fn padding_horiz(self, padding: impl Into<Length>) -> Self {
        let padding = padding.into();
        self.set(PaddingLeft, padding).set(PaddingRight, padding)
    }

    #[deprecated(since = "0.3.0", note = "use `padding_horiz(n.pct())`")]
    #[doc(hidden)]
    pub fn padding_horiz_pct(self, padding: f64) -> Self {
        self.padding_horiz(padding.pct())
    }

    /// Sets `padding_top` and `padding_bottom` to `padding`
    pub fn padding_vert(self, padding: impl Into<Length>) -> Self {
        let padding = padding.into();
        self.set(PaddingTop, padding).set(PaddingBottom, padding)
    }

    #[deprecated(since = "0.3.0", note = "use `padding_vert(n.pct())`")]
    #[doc(hidden)]
    pub fn padding_vert_pct(self, padding: f64) -> Self {
        self.padding_vert(padding.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `margin_left(n.pct())`")]
    #[doc(hidden)]
    pub fn margin_left_pct(self, margin: f64) -> Self {
        self.margin_left(margin.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `margin_right(n.pct())`")]
    #[doc(hidden)]
    pub fn margin_right_pct(self, margin: f64) -> Self {
        self.margin_right(margin.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `margin_top(n.pct())`")]
    #[doc(hidden)]
    pub fn margin_top_pct(self, margin: f64) -> Self {
        self.margin_top(margin.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `margin_bottom(n.pct())`")]
    #[doc(hidden)]
    pub fn margin_bottom_pct(self, margin: f64) -> Self {
        self.margin_bottom(margin.pct())
    }

    /// Sets margin on all sides of the view.
    pub fn margin(self, margin: impl Into<LengthAuto>) -> Self {
        let margin = margin.into();
        self.set(MarginLeft, margin)
            .set(MarginTop, margin)
            .set(MarginRight, margin)
            .set(MarginBottom, margin)
    }

    #[deprecated(since = "0.3.0", note = "use `margin(n.pct())`")]
    #[doc(hidden)]
    pub fn margin_pct(self, margin: f64) -> Self {
        self.margin(margin.pct())
    }

    /// Sets `margin_left` and `margin_right` to `margin`
    pub fn margin_horiz(self, margin: impl Into<LengthAuto>) -> Self {
        let margin = margin.into();
        self.set(MarginLeft, margin).set(MarginRight, margin)
    }

    #[deprecated(since = "0.3.0", note = "use `margin_horiz(n.pct())`")]
    #[doc(hidden)]
    pub fn margin_horiz_pct(self, margin: f64) -> Self {
        self.margin_horiz(margin.pct())
    }

    /// Sets `margin_top` and `margin_bottom` to `margin`
    pub fn margin_vert(self, margin: impl Into<LengthAuto>) -> Self {
        let margin = margin.into();
        self.set(MarginTop, margin).set(MarginBottom, margin)
    }

    #[deprecated(since = "0.3.0", note = "use `margin_vert(n.pct())`")]
    #[doc(hidden)]
    pub fn margin_vert_pct(self, margin: f64) -> Self {
        self.margin_vert(margin.pct())
    }

    /// Applies a complete padding configuration to the view.
    pub fn apply_padding(self, padding: Padding) -> Self {
        let mut style = self;
        if let Some(left) = padding.left {
            style = style.set(PaddingLeft, left);
        }
        if let Some(top) = padding.top {
            style = style.set(PaddingTop, top);
        }
        if let Some(right) = padding.right {
            style = style.set(PaddingRight, right);
        }
        if let Some(bottom) = padding.bottom {
            style = style.set(PaddingBottom, bottom);
        }
        style
    }
    /// Applies a complete margin configuration to the view.
    pub fn apply_margin(self, margin: Margin) -> Self {
        let mut style = self;
        if let Some(left) = margin.left {
            style = style.set(MarginLeft, left);
        }
        if let Some(top) = margin.top {
            style = style.set(MarginTop, top);
        }
        if let Some(right) = margin.right {
            style = style.set(MarginRight, right);
        }
        if let Some(bottom) = margin.bottom {
            style = style.set(MarginBottom, bottom);
        }
        style
    }

    /// Sets the border radius for all corners of the view.
    pub fn border_radius(self, radius: impl Into<Length>) -> Self {
        let radius = radius.into();
        self.set(BorderTopLeftRadius, radius)
            .set(BorderTopRightRadius, radius)
            .set(BorderBottomLeftRadius, radius)
            .set(BorderBottomRightRadius, radius)
    }

    /// Applies a complete border configuration to the view.
    pub fn apply_border(self, border: Border) -> Self {
        let mut style = self;
        if let Some(left) = border.left {
            style = style.set(BorderLeft, left);
        }
        if let Some(top) = border.top {
            style = style.set(BorderTop, top);
        }
        if let Some(right) = border.right {
            style = style.set(BorderRight, right);
        }
        if let Some(bottom) = border.bottom {
            style = style.set(BorderBottom, bottom);
        }
        style
    }
    /// Applies a complete border color configuration to the view.
    pub fn apply_border_color(self, border_color: BorderColor) -> Self {
        let mut style = self;
        if let Some(left) = border_color.left {
            style = style.set(BorderLeftColor, Some(left));
        }
        if let Some(top) = border_color.top {
            style = style.set(BorderTopColor, Some(top));
        }
        if let Some(right) = border_color.right {
            style = style.set(BorderRightColor, Some(right));
        }
        if let Some(bottom) = border_color.bottom {
            style = style.set(BorderBottomColor, Some(bottom));
        }
        style
    }
    /// Applies a complete border radius configuration to the view.
    pub fn apply_border_radius(self, border_radius: BorderRadius) -> Self {
        let mut style = self;
        if let Some(top_left) = border_radius.top_left {
            style = style.set(BorderTopLeftRadius, top_left);
        }
        if let Some(top_right) = border_radius.top_right {
            style = style.set(BorderTopRightRadius, top_right);
        }
        if let Some(bottom_left) = border_radius.bottom_left {
            style = style.set(BorderBottomLeftRadius, bottom_left);
        }
        if let Some(bottom_right) = border_radius.bottom_right {
            style = style.set(BorderBottomRightRadius, bottom_right);
        }
        style
    }

    #[deprecated(since = "0.3.0", note = "use `inset_left(n.pct())`")]
    #[doc(hidden)]
    pub fn inset_left_pct(self, inset: f64) -> Self {
        self.inset_left(inset.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `inset_right(n.pct())`")]
    #[doc(hidden)]
    pub fn inset_right_pct(self, inset: f64) -> Self {
        self.inset_right(inset.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `inset_top(n.pct())`")]
    #[doc(hidden)]
    pub fn inset_top_pct(self, inset: f64) -> Self {
        self.inset_top(inset.pct())
    }

    #[deprecated(since = "0.3.0", note = "use `inset_bottom(n.pct())`")]
    #[doc(hidden)]
    pub fn inset_bottom_pct(self, inset: f64) -> Self {
        self.inset_bottom(inset.pct())
    }

    /// Sets all insets (left, top, right, bottom) to the same value.
    pub fn inset(self, inset: impl Into<LengthAuto>) -> Self {
        let inset = inset.into();
        self.inset_left(inset)
            .inset_top(inset)
            .inset_right(inset)
            .inset_bottom(inset)
    }

    #[deprecated(since = "0.3.0", note = "use `inset(n.pct())`")]
    #[doc(hidden)]
    pub fn inset_pct(self, inset: f64) -> Self {
        self.inset(inset.pct())
    }

    /// Specifies shadow blur. The larger this value, the bigger the blur,
    /// so the shadow becomes bigger and lighter.
    pub fn box_shadow_blur(self, blur_radius: impl Into<Length>) -> Self {
        let mut value = self.get(BoxShadowProp);
        if let Some(v) = value.first_mut() {
            v.blur_radius = blur_radius.into();
        } else {
            value.push(BoxShadow {
                blur_radius: blur_radius.into(),
                ..Default::default()
            });
        }
        self.set(BoxShadowProp, value)
    }

    /// Specifies color for the shadow.
    pub fn box_shadow_color(self, color: Color) -> Self {
        let mut value = self.get(BoxShadowProp);
        if let Some(v) = value.first_mut() {
            v.color = color;
        } else {
            value.push(BoxShadow {
                color,
                ..Default::default()
            });
        }
        self.set(BoxShadowProp, value)
    }

    /// Specifies shadow blur spread. Positive values will cause the shadow
    /// to expand and grow bigger, negative values will cause the shadow to shrink.
    pub fn box_shadow_spread(self, spread: impl Into<Length>) -> Self {
        let mut value = self.get(BoxShadowProp);
        if let Some(v) = value.first_mut() {
            v.spread = spread.into();
        } else {
            value.push(BoxShadow {
                spread: spread.into(),
                ..Default::default()
            });
        }
        self.set(BoxShadowProp, value)
    }

    /// Applies a shadow for the stylized view. Use [BoxShadow] builder
    /// to construct each shadow.
    /// ```rust
    /// use floem_style::{BoxShadow, Style};
    /// use peniko::color::palette::css;
    ///
    /// Style::new().apply_box_shadows(vec![
    ///    BoxShadow::new()
    ///        .color(css::BLACK)
    ///        .top_offset(5.)
    ///        .bottom_offset(-30.)
    ///        .right_offset(-20.)
    ///        .left_offset(10.)
    ///        .blur_radius(5.)
    ///        .spread(10.)
    /// ]);
    /// ```
    /// ### Info
    /// If you only specify one shadow on the view, use standard style methods directly
    /// on [Style] struct:
    /// ```rust
    /// use floem_style::Style;
    /// Style::new()
    ///     .box_shadow_top_offset(-5.)
    ///     .box_shadow_bottom_offset(30.)
    ///     .box_shadow_right_offset(20.)
    ///     .box_shadow_left_offset(-10.)
    ///     .box_shadow_spread(1.)
    ///     .box_shadow_blur(3.);
    /// ```
    pub fn apply_box_shadows(self, shadow: impl Into<SmallVec<[BoxShadow; 3]>>) -> Self {
        self.set(BoxShadowProp, shadow.into())
    }

    /// Specifies the offset on horizontal axis.
    /// Negative offset value places the shadow to the left of the view.
    pub fn box_shadow_h_offset(self, h_offset: impl Into<Length>) -> Self {
        let mut value = self.get(BoxShadowProp);
        let offset = h_offset.into();
        if let Some(v) = value.first_mut() {
            v.left_offset = -offset;
            v.right_offset = offset;
        } else {
            value.push(BoxShadow {
                left_offset: -offset,
                right_offset: offset,
                ..Default::default()
            });
        }
        self.set(BoxShadowProp, value)
    }

    /// Specifies the offset on vertical axis.
    /// Negative offset value places the shadow above the view.
    pub fn box_shadow_v_offset(self, v_offset: impl Into<Length>) -> Self {
        let mut value = self.get(BoxShadowProp);
        let offset = v_offset.into();
        if let Some(v) = value.first_mut() {
            v.top_offset = -offset;
            v.bottom_offset = offset;
        } else {
            value.push(BoxShadow {
                top_offset: -offset,
                bottom_offset: offset,
                ..Default::default()
            });
        }
        self.set(BoxShadowProp, value)
    }

    /// Specifies the offset of the left edge.
    pub fn box_shadow_left_offset(self, left_offset: impl Into<Length>) -> Self {
        let mut value = self.get(BoxShadowProp);
        if let Some(v) = value.first_mut() {
            v.left_offset = left_offset.into();
        } else {
            value.push(BoxShadow {
                left_offset: left_offset.into(),
                ..Default::default()
            });
        }
        self.set(BoxShadowProp, value)
    }

    /// Specifies the offset of the right edge.
    pub fn box_shadow_right_offset(self, right_offset: impl Into<Length>) -> Self {
        let mut value = self.get(BoxShadowProp);
        if let Some(v) = value.first_mut() {
            v.right_offset = right_offset.into();
        } else {
            value.push(BoxShadow {
                right_offset: right_offset.into(),
                ..Default::default()
            });
        }
        self.set(BoxShadowProp, value)
    }

    /// Specifies the offset of the top edge.
    pub fn box_shadow_top_offset(self, top_offset: impl Into<Length>) -> Self {
        let mut value = self.get(BoxShadowProp);
        if let Some(v) = value.first_mut() {
            v.top_offset = top_offset.into();
        } else {
            value.push(BoxShadow {
                top_offset: top_offset.into(),
                ..Default::default()
            });
        }
        self.set(BoxShadowProp, value)
    }

    /// Specifies the offset of the bottom edge.
    pub fn box_shadow_bottom_offset(self, bottom_offset: impl Into<Length>) -> Self {
        let mut value = self.get(BoxShadowProp);
        if let Some(v) = value.first_mut() {
            v.bottom_offset = bottom_offset.into();
        } else {
            value.push(BoxShadow {
                bottom_offset: bottom_offset.into(),
                ..Default::default()
            });
        }
        self.set(BoxShadowProp, value)
    }

    /// Sets the font weight to bold.
    pub fn font_bold(self) -> Self {
        self.font_weight(FontWeightProp::BOLD)
    }

    /// Enables pointer events for the view (allows mouse interaction).
    pub fn pointer_events_auto(self) -> Self {
        self.pointer_events(PointerEvents::Auto)
    }

    /// Disables pointer events for the view (mouse events pass through).
    pub fn pointer_events_none(self) -> Self {
        self.pointer_events(PointerEvents::None)
    }

    /// Sets text overflow to show ellipsis (...) when text is clipped.
    pub fn text_ellipsis(self) -> Self {
        self.text_overflow(TextOverflow::NoWrap(NoWrapOverflow::Ellipsis))
    }

    /// Sets text overflow to clip text without showing ellipsis.
    pub fn text_clip(self) -> Self {
        self.text_overflow(TextOverflow::NoWrap(NoWrapOverflow::Clip))
    }

    /// Breaks text between its words where its view is given less width than the text needs. A
    /// word that is longer than the view sticks out. Without this a word is broken too.
    ///
    /// A view asks for the width of its whole text. In a row it is given less only with
    /// `min_width(0)`, or a width of its own.
    pub fn text_wrap(self) -> Self {
        self.text_overflow(TextOverflow::Wrap {
            overflow_wrap: OverflowWrap::Normal,
            word_break: WordBreak::Normal,
        })
    }

    /// Sets the view to absolute positioning.
    pub fn absolute(self) -> Self {
        self.position(Position::Absolute)
    }

    /// Sets the view to fixed positioning, as CSS `position: fixed`: shorthand for
    /// `position(Position::Fixed)`.
    ///
    /// The view is placed against the window, unaffected by scrolling. Its insets and
    /// percentage sizes resolve against the window, and it is clipped only by the window. Like
    /// any other view it paints in its place among its siblings; put it inside an overlay to
    /// paint it above the rest of the window.
    ///
    /// # Example
    /// ```rust
    /// use floem_style::Style;
    ///
    /// // A box covering the whole window
    /// Style::new().fixed().inset(0.0);
    /// ```
    pub fn fixed(self) -> Self {
        self.position(Position::Fixed)
    }

    /// Aligns flex items to stretch and fill the cross axis.
    pub fn items_stretch(self) -> Self {
        self.align_items(taffy::style::AlignItems::STRETCH)
    }

    /// Aligns flex items to the start of the cross axis.
    pub fn items_start(self) -> Self {
        self.align_items(taffy::style::AlignItems::FLEX_START)
    }

    /// Defines the alignment along the cross axis as Centered
    pub fn items_center(self) -> Self {
        self.align_items(taffy::style::AlignItems::CENTER)
    }

    /// Aligns flex items to the end of the cross axis.
    pub fn items_end(self) -> Self {
        self.align_items(taffy::style::AlignItems::FLEX_END)
    }

    /// Aligns flex items along their baselines.
    pub fn items_baseline(self) -> Self {
        self.align_items(taffy::style::AlignItems::BASELINE)
    }

    /// Aligns flex items to the start of the main axis.
    pub fn justify_start(self) -> Self {
        self.justify_content(taffy::style::JustifyContent::FLEX_START)
    }

    /// Aligns flex items to the end of the main axis.
    pub fn justify_end(self) -> Self {
        self.justify_content(taffy::style::JustifyContent::FLEX_END)
    }

    /// Defines the alignment along the main axis as Centered
    pub fn justify_center(self) -> Self {
        self.justify_content(taffy::style::JustifyContent::CENTER)
    }

    /// Distributes flex items with space between them.
    pub fn justify_between(self) -> Self {
        self.justify_content(taffy::style::JustifyContent::SPACE_BETWEEN)
    }

    /// Distributes flex items with space around them.
    pub fn justify_around(self) -> Self {
        self.justify_content(taffy::style::JustifyContent::SPACE_AROUND)
    }

    /// Distributes flex items with equal space around them.
    pub fn justify_evenly(self) -> Self {
        self.justify_content(taffy::style::JustifyContent::SPACE_EVENLY)
    }

    /// Hides the view from view and layout.
    pub fn hide(self) -> Self {
        self.set(DisplayProp, Display::None)
    }

    /// Sets the view to use flexbox layout.
    pub fn flex(self) -> Self {
        self.display(taffy::style::Display::Flex)
    }

    /// Sets the view to use grid layout.
    pub fn grid(self) -> Self {
        self.display(taffy::style::Display::Grid)
    }

    /// Sets flex direction to row (horizontal).
    pub fn flex_row(self) -> Self {
        self.flex_direction(taffy::style::FlexDirection::Row)
    }

    /// Sets flex direction to column (vertical).
    pub fn flex_col(self) -> Self {
        self.flex_direction(taffy::style::FlexDirection::Column)
    }

    /// Sets uniform scaling for both X and Y axes.
    pub fn scale(self, scale: impl Into<Pct>) -> Self {
        let val = scale.into();
        self.scale_x(val).scale_y(val)
    }

    /// Allow the application of a function if the option exists.
    /// This is useful for chaining together a bunch of optional style changes.
    /// ```rust
    /// use floem_style::Style;
    /// let maybe_none: Option<i32> = None;
    /// let style = Style::default()
    ///     .apply_opt(Some(5.0), Style::padding) // ran
    ///     .apply_opt(maybe_none, Style::margin) // not ran
    ///     .apply_opt(Some(5.0), |s, v| s.border_right(v * 2.0))
    ///     .border_left(5.0); // ran, obviously
    /// ```
    pub fn apply_opt<T>(self, opt: Option<T>, f: impl FnOnce(Self, T) -> Self) -> Self {
        if let Some(t) = opt { f(self, t) } else { self }
    }

    /// Allow the application of a function if the condition holds.
    /// This is useful for chaining together optional style changes.
    /// ```rust
    /// use floem_style::Style;
    /// let style = Style::default()
    ///     .apply_if(true, |s| s.padding(5.0)) // ran
    ///     .apply_if(false, |s| s.margin(5.0)); // not ran
    /// ```
    pub fn apply_if(self, cond: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if cond { f(self) } else { self }
    }

    /// Applies a `CustomStyle` type into this style.
    ///
    /// # Examples
    /// ```
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// Style::new().custom(|s: MyStyle| s.style(|s| s.padding(4.0)));
    /// ```
    ///
    /// See also: [`apply_custom`](Self::apply_custom), [`custom_style_class`](Self::custom_style_class)
    pub fn custom<CS: CustomStyle>(self, custom: impl FnOnce(CS) -> CS) -> Self {
        self.apply(custom(CS::default()).into())
    }

    /// Applies a `CustomStyle` type into this style.
    ///
    /// # Examples
    /// ```
    /// # use floem_style::{CustomStyle, Style, style_class};
    /// # style_class!(MyClass);
    /// # #[derive(Default, Clone)]
    /// # struct MyStyle(Style);
    /// # impl From<MyStyle> for Style { fn from(s: MyStyle) -> Style { s.0 } }
    /// # impl From<Style> for MyStyle { fn from(s: Style) -> MyStyle { MyStyle(s) } }
    /// # impl CustomStyle for MyStyle { type StyleClass = MyClass; }
    /// Style::new().apply_custom(MyStyle::default().style(|s| s.padding(4.0)));
    /// ```
    ///
    /// See also: [`custom`](Self::custom), [`custom_style_class`](Self::custom_style_class)
    pub fn apply_custom<CS: Into<Style>>(self, custom_style: CS) -> Self {
        self.apply(custom_style.into())
    }
}

impl Style {
    pub(super) fn font_size_cx(&self) -> FontSizeCx {
        let builtin = self.builtin();
        let font_size = builtin.font_size();
        let line_height = builtin.line_height();
        let line_height = line_height.resolve(font_size as f32);
        FontSizeCx::new(font_size, line_height as f64)
    }

    pub fn to_taffy_style(&self) -> TaffyStyle {
        let style = self.builtin();
        let font_size_cx = self.font_size_cx();
        // CSS Transforms 1, section 2: a transformed box is the containing block of its
        // absolute descendants. taffy has no transforms, so such a Static box is laid out as a
        // Relative one with no insets: in flow, unmoved, and claiming its absolute children.
        let transformed_static = style.position() == Position::Static
            && (self.get(TranslateX) != Length::Pt(0.)
                || self.get(TranslateY) != Length::Pt(0.)
                || self.get(ScaleX) != Pct(100.)
                || self.get(ScaleY) != Pct(100.)
                || self.get(Rotation) != Angle::Rad(0.0));
        TaffyStyle {
            display: style.display(),
            overflow: taffy::Point {
                x: self.get(OverflowX),
                y: self.get(OverflowY),
            },
            position: if transformed_static {
                taffy::style::Position::Relative
            } else {
                style.position()
            },
            size: taffy::prelude::Size {
                width: style.width().to_taffy_dim(&font_size_cx),
                height: style.height().to_taffy_dim(&font_size_cx),
            },
            min_size: taffy::prelude::Size {
                width: style.min_width().to_taffy_len_perc_auto(&font_size_cx),
                height: style.min_height().to_taffy_len_perc_auto(&font_size_cx),
            },
            max_size: taffy::prelude::Size {
                width: style.max_width().to_taffy_len_perc_auto(&font_size_cx),
                height: style.max_height().to_taffy_len_perc_auto(&font_size_cx),
            },
            flex_direction: style.flex_direction(),
            flex_grow: style.flex_grow(),
            flex_shrink: style.flex_shrink(),
            flex_basis: style.flex_basis().to_taffy_dim(&font_size_cx),
            flex_wrap: style.flex_wrap(),
            justify_content: style
                .justify_content()
                .unwrap_or(taffy::style::JustifyContent::NORMAL),
            justify_self: style.justify_self(),
            justify_items: style
                .justify_items()
                .unwrap_or(taffy::style::JustifyItems::NORMAL),
            align_items: style.align_items().unwrap_or(AlignItems::NORMAL),
            align_content: style
                .align_content()
                .unwrap_or(taffy::style::AlignContent::NORMAL),
            align_self: style.align_self(),
            aspect_ratio: style.aspect_ratio(),
            border: {
                Rect {
                    left: LengthPercentage::length(style.border_left().width as f32),
                    top: LengthPercentage::length(style.border_top().width as f32),
                    right: LengthPercentage::length(style.border_right().width as f32),
                    bottom: LengthPercentage::length(style.border_bottom().width as f32),
                }
            },
            padding: {
                Rect {
                    left: style.padding_left().to_taffy(&font_size_cx),
                    top: style.padding_top().to_taffy(&font_size_cx),
                    right: style.padding_right().to_taffy(&font_size_cx),
                    bottom: style.padding_bottom().to_taffy(&font_size_cx),
                }
            },
            margin: {
                Rect {
                    left: style.margin_left().to_taffy_len_perc_auto(&font_size_cx),
                    top: style.margin_top().to_taffy_len_perc_auto(&font_size_cx),
                    right: style.margin_right().to_taffy_len_perc_auto(&font_size_cx),
                    bottom: style.margin_bottom().to_taffy_len_perc_auto(&font_size_cx),
                }
            },
            inset: if transformed_static {
                Rect::auto()
            } else {
                Rect {
                    left: style.inset_left().to_taffy_len_perc_auto(&font_size_cx),
                    top: style.inset_top().to_taffy_len_perc_auto(&font_size_cx),
                    right: style.inset_right().to_taffy_len_perc_auto(&font_size_cx),
                    bottom: style.inset_bottom().to_taffy_len_perc_auto(&font_size_cx),
                }
            },
            gap: Size {
                width: style.column_gap().to_taffy(&font_size_cx),
                height: style.row_gap().to_taffy(&font_size_cx),
            },
            grid_template_rows: style.grid_template_rows(),
            grid_template_columns: style.grid_template_columns(),
            grid_row: style.grid_row(),
            grid_column: style.grid_column(),
            grid_auto_rows: style.grid_auto_rows(),
            grid_auto_columns: style.grid_auto_columns(),
            grid_auto_flow: style.grid_auto_flow(),
            // floem paints scroll bars over content, so taffy reserves no space for them.
            scrollbar_width: 0.0,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use crate::*;
    use peniko::{Brush, color::palette::css};

    /// The four number props of a style, read back.
    fn numbers(s: Style) -> [f32; 4] {
        let b = s.builtin();
        [
            b.flex_grow(),
            b.flex_shrink(),
            b.opacity(),
            b.aspect_ratio().expect("the aspect ratio is set"),
        ]
    }

    #[test]
    fn a_number_prop_takes_any_plain_number() {
        fn set<N: Into<f64> + Copy>(n: N) -> Style {
            let s = Style::new().flex_grow(n).flex_shrink(n);
            s.opacity(n).aspect_ratio(n)
        }
        assert_eq!(numbers(set(0)), [0.0; 4], "an integer");
        assert_eq!(numbers(set(-2)), [-2.0; 4], "a negative one");
        assert_eq!(numbers(set(0.25)), [0.25; 4], "a fraction");
        assert_eq!(numbers(set(0.1_f32)), [0.1; 4], "an f32 is held as it is");
        assert_eq!(
            numbers(set(0.1)),
            [0.1; 4],
            "a number that no f32 holds exactly goes to the nearest"
        );
    }

    #[test]
    fn a_border_takes_a_plain_number_or_points() {
        let plain = Style::new().border(1.5).outline(2);
        let points = Style::new().border(1.5.pt()).outline(2.pt());
        let widths = |s: &Style| {
            let b = s.builtin();
            [
                b.border_left().width,
                b.border_top().width,
                b.border_right().width,
                b.border_bottom().width,
                b.outline().width,
            ]
        };
        assert_eq!(widths(&plain), [1.5, 1.5, 1.5, 1.5, 2.0]);
        assert_eq!(widths(&points), widths(&plain));
    }

    #[test]
    fn an_angle_turns_by_its_unit() {
        let turn = |s: Style| s.builtin().rotate().to_radians();
        assert_eq!(turn(Style::new().rotate(180.deg())), std::f64::consts::PI);
        assert_eq!(turn(Style::new().rotate(0.5.rad())), 0.5);
    }

    #[test]
    fn a_number_prop_takes_any_plain_number_of_a_context() {
        fn set<N: Into<f64> + Copy + 'static>(n: N) -> Style {
            let n = ContextValue::new(move |_| n);
            let s = ExprStyle::new().flex_grow(n.clone()).flex_shrink(n.clone());
            s.opacity(n.clone()).aspect_ratio(n).build()
        }
        assert_eq!(numbers(set(1)), [1.0; 4], "an integer");
        assert_eq!(numbers(set(0.1)), [0.1; 4], "a float");
        assert_eq!(numbers(set(0.1_f32)), [0.1; 4], "an f32");
    }

    #[test]
    fn unset_alignment_maps_to_taffy_normal() {
        use taffy::style::{AlignContent, AlignItems, JustifyContent, JustifyItems, Position};
        let taffy = Style::new().to_taffy_style();
        assert_eq!(taffy.align_items, AlignItems::NORMAL, "align_items");
        assert_eq!(taffy.justify_items, JustifyItems::NORMAL, "justify_items");
        assert_eq!(taffy.align_content, AlignContent::NORMAL, "align_content");
        assert_eq!(
            taffy.justify_content,
            JustifyContent::NORMAL,
            "justify_content"
        );
        assert_eq!(taffy.align_self, None, "align_self");
        assert_eq!(taffy.justify_self, None, "justify_self");
        assert_eq!(taffy.position, Position::Relative, "position");

        let set = Style::new()
            .items_center()
            .justify_center()
            .align_content(AlignContent::END)
            .to_taffy_style();
        assert_eq!(
            set.align_items,
            AlignItems::CENTER,
            "a set align_items passes through"
        );
        assert_eq!(
            set.justify_content,
            JustifyContent::CENTER,
            "a set justify_content passes through"
        );
        assert_eq!(
            set.align_content,
            AlignContent::END,
            "a set align_content passes through"
        );
    }

    #[test]
    fn position_round_trips_and_converts_to_taffy() {
        use crate::{Position, PositionProp};
        for position in [
            Position::Relative,
            Position::Absolute,
            Position::Static,
            Position::Fixed,
            Position::Sticky,
        ] {
            let expected = position;
            let style = Style::new().position(position);
            assert_eq!(
                style.get(PositionProp),
                position,
                "{position:?} round-trips"
            );
            assert_eq!(
                style.to_taffy_style().position,
                expected,
                "{position:?} converts to taffy"
            );
        }
        assert_eq!(
            Style::new().to_taffy_style().position,
            taffy::style::Position::Relative,
            "unset"
        );
        assert_eq!(
            Style::new().absolute().to_taffy_style().position,
            taffy::style::Position::Absolute,
            "absolute()"
        );
        assert_eq!(
            Style::new().fixed().to_taffy_style().position,
            taffy::style::Position::Fixed,
            "fixed()"
        );
    }

    #[test]
    fn style_override() {
        let style1 = Style::new().padding_left(32.0);
        let style2 = Style::new().padding_left(64.0);

        let style = style1.apply(style2);

        // Check that the combined padding has the expected left value
        assert_eq!(style.get(PaddingLeft), Length::Pt(64.0));

        let style1 = Style::new().padding_left(32.0).padding_bottom(45.0);
        let style2 = Style::new().padding_left(64.0);

        let style = style1.apply(style2);

        assert_eq!(style.get(PaddingLeft), Length::Pt(64.0));
        assert_eq!(style.get(PaddingBottom), Length::Pt(45.0)); // Should be preserved from style1

        // Test with explicit combined padding struct
        let style1 = Style::new().apply_padding(Padding::new().left(32.0).bottom(45.0));
        let style2 = Style::new().apply_padding(Padding::new().left(64.0));

        let style = style1.apply(style2);

        assert_eq!(style.get(PaddingLeft), Length::Pt(64.0));
        assert_eq!(style.get(PaddingBottom), Length::Pt(45.));

        // Test that individual methods work correctly within a single style
        let style1 = Style::new().padding_left(32.0).padding_bottom(45.0);

        assert_eq!(style1.get(PaddingLeft), Length::Pt(32.0));
        assert_eq!(style1.get(PaddingBottom), Length::Pt(45.0)); // Both values are preserved in same style

        // Test aggregate helper on top of split props
        let custom_padding = Padding::new().left(100.0).right(200.0);
        let style1 = Style::new().apply_padding(custom_padding);

        assert_eq!(style1.get(PaddingLeft), Length::Pt(100.0));
        assert_eq!(style1.get(PaddingRight), Length::Pt(200.0));
    }

    #[test]
    fn context_value_resolves_at_property_read() {
        let style = Style::new()
            .set(TextColor, Some(css::RED))
            .with::<TextColor>(|s, t| s.set_context(Background, t.map(|tc| tc.map(Brush::Solid))));

        assert_eq!(style.get(Background), Some(Brush::Solid(css::RED)));
    }

    /// Every length a style's methods set.
    fn lengths(style: &Style) -> Vec<String> {
        macro_rules! shown {
            ($($prop:ident),*) => {
                vec![$(format!(concat!(stringify!($prop), " {:?}"), style.get($prop))),*]
            };
        }
        shown!(
            Width,
            Height,
            MinWidth,
            MinHeight,
            MaxWidth,
            MaxHeight,
            PaddingLeft,
            PaddingTop,
            PaddingRight,
            PaddingBottom,
            MarginLeft,
            MarginTop,
            MarginRight,
            MarginBottom,
            InsetLeft,
            InsetTop,
            InsetRight,
            InsetBottom
        )
    }

    #[test]
    fn a_full_length_is_all_of_what_there_is() {
        let methods: [(&str, Style, &[&str]); 9] = [
            ("width", Style::new().width_full(), &["Width"]),
            ("height", Style::new().height_full(), &["Height"]),
            ("size", Style::new().size_full(), &["Width", "Height"]),
            ("min_width", Style::new().min_width_full(), &["MinWidth"]),
            ("min_height", Style::new().min_height_full(), &["MinHeight"]),
            (
                "min_size",
                Style::new().min_size_full(),
                &["MinWidth", "MinHeight"],
            ),
            ("max_width", Style::new().max_width_full(), &["MaxWidth"]),
            ("max_height", Style::new().max_height_full(), &["MaxHeight"]),
            (
                "max_size",
                Style::new().max_size_full(),
                &["MaxWidth", "MaxHeight"],
            ),
        ];
        let unset = lengths(&Style::new());
        for (name, style, props) in methods {
            let mut set = lengths(&style);
            set.retain(|length| !unset.contains(length));
            let expected: Vec<_> = props.iter().map(|p| format!("{p} Pct(100.0)")).collect();
            assert_eq!(set, expected, "{name}_full");
        }
    }

    #[test]
    fn a_column_gap_is_between_columns_and_a_row_gap_between_rows() {
        let gap = |style: Style| style.to_taffy_style().gap;
        let expected = taffy::Size {
            width: taffy::LengthPercentage::length(7.0),
            height: taffy::LengthPercentage::length(3.0),
        };
        assert_eq!(gap(Style::new().column_gap(7.0).row_gap(3.0)), expected);
        assert_eq!(gap(Style::new().row_col_gap(7.0, 3.0)), expected);
    }

    #[test]
    #[allow(deprecated)]
    fn a_minus_before_a_unit_makes_the_length_negative() {
        let left = |s: Style| lengths(&s);
        assert_eq!(
            left(Style::new().margin_left(-10.pct())),
            left(Style::new().margin_left_pct(-10.0)),
        );
        assert_eq!(
            left(Style::new().margin_left(-10.pt())),
            left(Style::new().margin_left(Length::Pt(-10.0))),
        );
        assert_eq!(
            left(Style::new().margin_left(-1.5.em())),
            left(Style::new().margin_left(Length::Em(-1.5))),
        );
        assert_eq!(
            left(Style::new().margin_left(-2.lh())),
            left(Style::new().margin_left(Length::Lh(-2.0))),
        );
        assert_ne!(
            left(Style::new().margin_left(-10.pct())),
            left(Style::new().margin_left(10.pct())),
        );
    }

    #[test]
    #[allow(deprecated)]
    fn a_percentage_by_its_old_method_is_the_value_the_property_takes() {
        type Set = fn(Style, f64) -> Style;
        let methods: [(&str, Set, Set); 28] = [
            ("width", |s, n| s.width_pct(n), |s, n| s.width(n.pct())),
            ("height", |s, n| s.height_pct(n), |s, n| s.height(n.pct())),
            (
                "min_width",
                |s, n| s.min_width_pct(n),
                |s, n| s.min_width(n.pct()),
            ),
            (
                "min_height",
                |s, n| s.min_height_pct(n),
                |s, n| s.min_height(n.pct()),
            ),
            (
                "max_width",
                |s, n| s.max_width_pct(n),
                |s, n| s.max_width(n.pct()),
            ),
            (
                "max_height",
                |s, n| s.max_height_pct(n),
                |s, n| s.max_height(n.pct()),
            ),
            (
                "padding_left",
                |s, n| s.padding_left_pct(n),
                |s, n| s.padding_left(n.pct()),
            ),
            (
                "padding_right",
                |s, n| s.padding_right_pct(n),
                |s, n| s.padding_right(n.pct()),
            ),
            (
                "padding_top",
                |s, n| s.padding_top_pct(n),
                |s, n| s.padding_top(n.pct()),
            ),
            (
                "padding_bottom",
                |s, n| s.padding_bottom_pct(n),
                |s, n| s.padding_bottom(n.pct()),
            ),
            (
                "margin_left",
                |s, n| s.margin_left_pct(n),
                |s, n| s.margin_left(n.pct()),
            ),
            (
                "margin_right",
                |s, n| s.margin_right_pct(n),
                |s, n| s.margin_right(n.pct()),
            ),
            (
                "margin_top",
                |s, n| s.margin_top_pct(n),
                |s, n| s.margin_top(n.pct()),
            ),
            (
                "margin_bottom",
                |s, n| s.margin_bottom_pct(n),
                |s, n| s.margin_bottom(n.pct()),
            ),
            (
                "padding",
                |s, n| s.padding_pct(n),
                |s, n| s.padding(n.pct()),
            ),
            (
                "padding_horiz",
                |s, n| s.padding_horiz_pct(n),
                |s, n| s.padding_horiz(n.pct()),
            ),
            (
                "padding_vert",
                |s, n| s.padding_vert_pct(n),
                |s, n| s.padding_vert(n.pct()),
            ),
            ("margin", |s, n| s.margin_pct(n), |s, n| s.margin(n.pct())),
            (
                "margin_horiz",
                |s, n| s.margin_horiz_pct(n),
                |s, n| s.margin_horiz(n.pct()),
            ),
            (
                "margin_vert",
                |s, n| s.margin_vert_pct(n),
                |s, n| s.margin_vert(n.pct()),
            ),
            (
                "inset_left",
                |s, n| s.inset_left_pct(n),
                |s, n| s.inset_left(n.pct()),
            ),
            (
                "inset_right",
                |s, n| s.inset_right_pct(n),
                |s, n| s.inset_right(n.pct()),
            ),
            (
                "inset_top",
                |s, n| s.inset_top_pct(n),
                |s, n| s.inset_top(n.pct()),
            ),
            (
                "inset_bottom",
                |s, n| s.inset_bottom_pct(n),
                |s, n| s.inset_bottom(n.pct()),
            ),
            ("inset", |s, n| s.inset_pct(n), |s, n| s.inset(n.pct())),
            (
                "size",
                |s, n| s.size_pct(n, 7.0),
                |s, n| s.size(n.pct(), 7.pct()),
            ),
            (
                "min_size",
                |s, n| s.min_size_pct(n, 7.0),
                |s, n| s.min_size(n.pct(), 7.pct()),
            ),
            (
                "max_size",
                |s, n| s.max_size_pct(n, 7.0),
                |s, n| s.max_size(n.pct(), 7.pct()),
            ),
        ];
        let unset = lengths(&Style::new());
        for (name, old, new) in methods {
            for n in [0.0, 12.5, 100.0, -30.0] {
                let old = lengths(&old(Style::new(), n));
                assert_eq!(old, lengths(&new(Style::new(), n)), "{name} at {n}");
                assert_ne!(old, unset, "{name} at {n}");
            }
        }
    }

    #[test]
    #[allow(deprecated)]
    fn the_old_names_of_a_column_gap_and_a_selection_radius_read_the_new_ones() {
        let style = Style::new().column_gap(6.0).set(SelectionCornerRadius, 3.0);
        assert_eq!(style.builtin().col_gap(), Length::Pt(6.0));
        assert_eq!(style.get(ColGap), Length::Pt(6.0));
        assert_eq!(style.builtin().selection_corer_radius(), 3.0);
        let set = Style::new().set(ColGap, 6.0);
        assert_eq!(set.get(ColumnGap), Length::Pt(6.0));
        let prop: ColGap = ColumnGap;
        assert_eq!(set.get(prop), Length::Pt(6.0));
        let mut layout = LayoutProps::default();
        layout.read_explicit(&style, &Instant::now(), &mut false);
        assert_eq!(layout.col_gap(), Length::Pt(6.0));
    }

    #[test]
    fn an_unset_state_is_as_if_never_set() {
        let set = Style::new()
            .set_selected(true)
            .set_disabled(true)
            .set_focus(Focus::Keyboard);
        let unset = set.clone().unset_selected().unset_disabled().unset_focus();
        let in_expression: Style = ExprStyle::from(set.clone())
            .unset_selected()
            .unset_disabled()
            .unset_focus()
            .into();
        for (style, expected) in [
            (set, (true, true, Focus::Keyboard)),
            (unset, (false, false, Focus::None)),
            (in_expression, (false, false, Focus::None)),
        ] {
            let builtin = style.builtin();
            let states = (
                builtin.set_selected(),
                builtin.set_disabled(),
                builtin.set_focus(),
            );
            assert_eq!(states, expected);
        }
    }
}
