//! Inspector previews of style values and debug groups, found by value type.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::rc::Rc;

use peniko::kurbo::{self, Affine, Stroke};
use peniko::{Brush, Color, Gradient};
use smallvec::SmallVec;
use taffy::{GridTemplateComponent, MaxTrackSizingFunction, MinMax, MinTrackSizingFunction};

use crate::AnyView;
use crate::style::theme::{
    BorderColorDebugGroup, BorderDebugGroup, BorderRadiusDebugGroup, MarginDebugGroup,
    PaddingDebugGroup,
};
use crate::style::{
    Border, BorderColor, BorderRadius, BoxShadow, DesignSystem, Margin, ObjectFit, ObjectPosition,
    Padding, Style, StyleDebugGroup, StyleKey, StylePropValue,
};
use crate::text::{FontStyle, FontWeight};
use crate::unit::{Length, LengthAuto, Pct, Pt};

use super::value_previews::*;

type PropPreview = Rc<dyn Fn(&dyn Any) -> Option<AnyView>>;
pub(crate) type GroupPreview = Rc<dyn Fn(&Style) -> Option<AnyView>>;

struct PropEntry {
    preview: PropPreview,
    /// Made for `Option<T>` or `Vec<T>` by a registration for `T`; a registration for the
    /// container type itself replaces it, and a derived entry never replaces that.
    derived: bool,
}

#[derive(Default)]
struct Registry {
    props: HashMap<TypeId, PropEntry>,
    groups: HashMap<StyleKey, GroupPreview>,
}

impl Registry {
    fn with_builtins() -> Self {
        let mut registry = Registry::default();
        registry.insert_builtins();
        registry
    }

    fn insert_prop<T: StylePropValue + 'static>(
        &mut self,
        preview: impl Fn(&T) -> Option<AnyView> + 'static,
    ) {
        self.props.insert(
            TypeId::of::<T>(),
            PropEntry {
                preview: downcast_preview(preview),
                derived: false,
            },
        );
        self.insert_derived::<Option<T>>(|value| value.as_ref().and_then(|v| prop_preview(v)));
        self.insert_derived::<Vec<T>>(|value| vec_preview(value));
    }

    fn insert_derived<C: 'static>(&mut self, preview: impl Fn(&C) -> Option<AnyView> + 'static) {
        let entry = PropEntry {
            preview: downcast_preview(preview),
            derived: true,
        };
        match self.props.entry(TypeId::of::<C>()) {
            Entry::Occupied(mut existing) => {
                if existing.get().derived {
                    existing.insert(entry);
                }
            }
            Entry::Vacant(vacant) => {
                vacant.insert(entry);
            }
        }
    }

    fn insert_group<G: StyleDebugGroup>(
        &mut self,
        preview: impl Fn(&Style) -> Option<AnyView> + 'static,
    ) {
        self.groups.insert(G::key(), Rc::new(preview));
    }

    #[allow(deprecated)]
    fn insert_builtins(&mut self) {
        self.insert_prop::<ObjectFit>(object_fit_preview);
        self.insert_prop::<ObjectPosition>(object_position_preview);
        self.insert_prop::<FontWeight>(font_weight_preview);
        self.insert_prop::<FontStyle>(font_style_preview);
        self.insert_prop::<Pt>(pt_preview);
        self.insert_prop::<crate::unit::Px>(px_preview);
        self.insert_prop::<Pct>(pct_preview);
        self.insert_prop::<LengthAuto>(length_auto_preview);
        self.insert_prop::<crate::unit::PxPctAuto>(px_pct_auto_preview);
        self.insert_prop::<Length>(length_preview);
        self.insert_prop::<crate::unit::PxPct>(px_pct_preview);
        self.insert_prop::<Color>(color_preview);
        self.insert_prop::<Gradient>(gradient_preview);
        self.insert_prop::<Stroke>(stroke_preview);
        self.insert_prop::<Brush>(brush_preview);
        self.insert_prop::<kurbo::Rect>(rect_preview);
        self.insert_prop::<Affine>(affine_preview);
        self.insert_prop::<Border>(border_preview);
        self.insert_prop::<BorderColor>(border_color_preview);
        self.insert_prop::<BorderRadius>(border_radius_preview);
        self.insert_prop::<Padding>(padding_preview);
        self.insert_prop::<Margin>(margin_preview);
        self.insert_prop::<BoxShadow>(box_shadow_preview);
        self.insert_prop::<DesignSystem>(design_system_preview);
        self.insert_prop::<SmallVec<[BoxShadow; 3]>>(small_vec_preview);
        self.insert_prop::<Vec<GridTemplateComponent<String>>>(|v| vec_preview(v));
        self.insert_prop::<Vec<MinMax<MinTrackSizingFunction, MaxTrackSizingFunction>>>(|v| {
            vec_preview(v)
        });
        #[cfg(feature = "editor")]
        {
            use crate::views::editor::text::{RenderWhitespace, WrapMethod};
            use floem_editor_core::indent::IndentStyle;
            self.insert_prop::<WrapMethod>(wrap_method_preview);
            self.insert_prop::<RenderWhitespace>(render_whitespace_preview);
            self.insert_prop::<IndentStyle>(indent_style_preview);
        }
        #[cfg(feature = "localization")]
        {
            use crate::views::localization::LocaleMap;
            use unic_langid::LanguageIdentifier;
            self.insert_prop::<LocaleMap>(locale_map_preview);
            self.insert_prop::<LanguageIdentifier>(language_identifier_preview);
        }

        self.insert_group::<BorderDebugGroup>(border_group_preview);
        self.insert_group::<BorderColorDebugGroup>(border_color_group_preview);
        self.insert_group::<BorderRadiusDebugGroup>(border_radius_group_preview);
        self.insert_group::<PaddingDebugGroup>(padding_group_preview);
        self.insert_group::<MarginDebugGroup>(margin_group_preview);
    }
}

fn downcast_preview<T: 'static>(preview: impl Fn(&T) -> Option<AnyView> + 'static) -> PropPreview {
    Rc::new(move |value| value.downcast_ref::<T>().and_then(&preview))
}

thread_local! {
    // Previews build views, which live on the UI thread, so registrations are per thread.
    static REGISTRY: RefCell<Registry> = RefCell::new(Registry::with_builtins());
}

/// Registers the inspector preview for style values of type `T`, replacing any earlier one,
/// floem's built-in previews included.
///
/// The preview also serves `Option<T>` (`None` shows no preview) and `Vec<T>` (a list of the
/// items' previews), unless those types have a registration of their own. A preview that
/// returns `None` leaves the value's `Debug` text in its place.
///
/// Registrations are per thread: register on the thread that runs the UI.
pub fn register_prop_preview<T: StylePropValue + 'static>(
    preview: impl Fn(&T) -> Option<AnyView> + 'static,
) {
    REGISTRY.with_borrow_mut(|registry| registry.insert_prop(preview));
}

/// Registers the inspector preview for debug group `G`, replacing any earlier one, floem's
/// built-in previews included. The preview gets the style being inspected.
///
/// A group with no registered preview shows its member props as rows of their own.
///
/// Registrations are per thread: register on the thread that runs the UI.
pub fn register_group_preview<G: StyleDebugGroup>(
    preview: impl Fn(&Style) -> Option<AnyView> + 'static,
) {
    REGISTRY.with_borrow_mut(|registry| registry.insert_group::<G>(preview));
}

/// The registered preview of `value`, found by its concrete type.
pub(crate) fn prop_preview(value: &dyn Any) -> Option<AnyView> {
    // The registry borrow ends before the preview runs, as a preview looks up its items' previews.
    let preview = REGISTRY.with_borrow(|registry| {
        registry
            .props
            .get(&value.type_id())
            .map(|entry| entry.preview.clone())
    })?;
    preview(value)
}

/// The registered preview of the debug group with `key`, if any.
pub(crate) fn group_preview(key: StyleKey) -> Option<GroupPreview> {
    REGISTRY.with_borrow(|registry| registry.groups.get(&key).cloned())
}
