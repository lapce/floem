//! Inspector swatches of style values and debug groups, found by value type.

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

use super::builtin_swatches::*;

type ValueSwatch = Rc<dyn Fn(&dyn Any) -> Option<AnyView>>;
pub(crate) type GroupSwatch = Rc<dyn Fn(&Style) -> Option<AnyView>>;

struct PropEntry {
    swatch: ValueSwatch,
    /// Made for `Option<T>` or `Vec<T>` by a registration for `T`; a registration for the
    /// container type itself replaces it, and a derived entry never replaces that.
    derived: bool,
}

#[derive(Default)]
struct Registry {
    props: HashMap<TypeId, PropEntry>,
    groups: HashMap<StyleKey, GroupSwatch>,
}

impl Registry {
    fn with_builtins() -> Self {
        let mut registry = Registry::default();
        registry.insert_builtins();
        registry
    }

    fn insert_prop<T: StylePropValue + 'static>(
        &mut self,
        swatch: impl Fn(&T) -> Option<AnyView> + 'static,
    ) {
        self.props.insert(
            TypeId::of::<T>(),
            PropEntry {
                swatch: downcast_swatch(swatch),
                derived: false,
            },
        );
        self.insert_derived::<Option<T>>(|value| value.as_ref().and_then(|v| value_swatch(v)));
        self.insert_derived::<Vec<T>>(|value| vec_swatch(value));
    }

    fn insert_derived<C: 'static>(&mut self, swatch: impl Fn(&C) -> Option<AnyView> + 'static) {
        let entry = PropEntry {
            swatch: downcast_swatch(swatch),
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
        swatch: impl Fn(&Style) -> Option<AnyView> + 'static,
    ) {
        self.groups.insert(G::key(), Rc::new(swatch));
    }

    #[allow(deprecated)]
    fn insert_builtins(&mut self) {
        self.insert_prop::<ObjectFit>(object_fit_swatch);
        self.insert_prop::<ObjectPosition>(object_position_swatch);
        self.insert_prop::<FontWeight>(font_weight_swatch);
        self.insert_prop::<FontStyle>(font_style_swatch);
        self.insert_prop::<Pt>(pt_swatch);
        self.insert_prop::<crate::unit::Px>(px_swatch);
        self.insert_prop::<Pct>(pct_swatch);
        self.insert_prop::<LengthAuto>(length_auto_swatch);
        self.insert_prop::<crate::unit::PxPctAuto>(px_pct_auto_swatch);
        self.insert_prop::<Length>(length_swatch);
        self.insert_prop::<crate::unit::PxPct>(px_pct_swatch);
        self.insert_prop::<Color>(color_swatch);
        self.insert_prop::<Gradient>(gradient_swatch);
        self.insert_prop::<Stroke>(stroke_swatch);
        self.insert_prop::<Brush>(brush_swatch);
        self.insert_prop::<kurbo::Rect>(rect_swatch);
        self.insert_prop::<Affine>(affine_swatch);
        self.insert_prop::<Border>(border_swatch);
        self.insert_prop::<BorderColor>(border_color_swatch);
        self.insert_prop::<BorderRadius>(border_radius_swatch);
        self.insert_prop::<Padding>(padding_swatch);
        self.insert_prop::<Margin>(margin_swatch);
        self.insert_prop::<BoxShadow>(box_shadow_swatch);
        self.insert_prop::<DesignSystem>(design_system_swatch);
        self.insert_prop::<SmallVec<[BoxShadow; 3]>>(small_vec_swatch);
        self.insert_prop::<Vec<GridTemplateComponent<String>>>(|v| vec_swatch(v));
        self.insert_prop::<Vec<MinMax<MinTrackSizingFunction, MaxTrackSizingFunction>>>(|v| {
            vec_swatch(v)
        });
        #[cfg(feature = "editor")]
        {
            use crate::views::editor::text::{RenderWhitespace, WrapMethod};
            use floem_editor_core::indent::IndentStyle;
            self.insert_prop::<WrapMethod>(wrap_method_swatch);
            self.insert_prop::<RenderWhitespace>(render_whitespace_swatch);
            self.insert_prop::<IndentStyle>(indent_style_swatch);
        }
        #[cfg(feature = "localization")]
        {
            use crate::views::localization::LocaleMap;
            use unic_langid::LanguageIdentifier;
            self.insert_prop::<LocaleMap>(locale_map_swatch);
            self.insert_prop::<LanguageIdentifier>(language_identifier_swatch);
        }

        self.insert_group::<BorderDebugGroup>(border_group_swatch);
        self.insert_group::<BorderColorDebugGroup>(border_color_group_swatch);
        self.insert_group::<BorderRadiusDebugGroup>(border_radius_group_swatch);
        self.insert_group::<PaddingDebugGroup>(padding_group_swatch);
        self.insert_group::<MarginDebugGroup>(margin_group_swatch);
    }
}

fn downcast_swatch<T: 'static>(swatch: impl Fn(&T) -> Option<AnyView> + 'static) -> ValueSwatch {
    Rc::new(move |value| value.downcast_ref::<T>().and_then(&swatch))
}

thread_local! {
    // Swatches build views, which live on the UI thread, so registrations are per thread.
    static REGISTRY: RefCell<Registry> = RefCell::new(Registry::with_builtins());
}

/// Registers the inspector swatch for style values of type `T`, replacing any earlier one,
/// floem's built-in swatches included.
///
/// A swatch is the small view the inspector's style panel shows for a value in place of its
/// `Debug` text.
///
/// The swatch also serves `Option<T>` (`None` shows no swatch) and `Vec<T>` (a list of the
/// items' swatches), unless those types have a registration of their own. A swatch that
/// returns `None` leaves the value's `Debug` text in its place.
///
/// Registrations are per thread: register on the thread that runs the UI.
pub fn register_value_swatch<T: StylePropValue + 'static>(
    swatch: impl Fn(&T) -> Option<AnyView> + 'static,
) {
    REGISTRY.with_borrow_mut(|registry| registry.insert_prop(swatch));
}

/// Registers the inspector swatch for debug group `G`, replacing any earlier one, floem's
/// built-in swatches included. The swatch gets the style being inspected.
///
/// A group with no registered swatch shows its member props as rows of their own.
///
/// Registrations are per thread: register on the thread that runs the UI.
pub fn register_group_swatch<G: StyleDebugGroup>(
    swatch: impl Fn(&Style) -> Option<AnyView> + 'static,
) {
    REGISTRY.with_borrow_mut(|registry| registry.insert_group::<G>(swatch));
}

/// The registered swatch of `value`, found by its concrete type.
pub(crate) fn value_swatch(value: &dyn Any) -> Option<AnyView> {
    // The registry borrow ends before the swatch runs, as a swatch looks up its items' swatches.
    let swatch = REGISTRY.with_borrow(|registry| {
        registry
            .props
            .get(&value.type_id())
            .map(|entry| entry.swatch.clone())
    })?;
    swatch(value)
}

/// The registered swatch of the debug group with `key`, if any.
pub(crate) fn group_swatch(key: StyleKey) -> Option<GroupSwatch> {
    REGISTRY.with_borrow(|registry| registry.groups.get(&key).cloned())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use peniko::kurbo::{Affine, Stroke};
    use peniko::{Brush, Color};
    use smallvec::{SmallVec, smallvec};
    use taffy::MinMax;
    use taffy::prelude::length;
    use taffy::prelude::{GridPlacement, Line};
    use taffy::style::{
        AlignContent, AlignItems, BoxSizing, Display, FlexDirection, FlexWrap,
        GridTemplateComponent, MaxTrackSizingFunction, MinTrackSizingFunction, Overflow,
    };

    use crate::IntoView;
    use crate::style::theme::{
        BorderColorDebugGroup, BorderDebugGroup, BorderRadiusDebugGroup, MarginDebugGroup,
        PaddingDebugGroup,
    };
    use crate::style::{
        BoxShadow, CursorStyle, DesignSystem, Focusable, ObjectFit, ObjectPosition, PointerEvents,
        Position, Style, StyleProp, TextOverflow,
    };
    use crate::text::{Alignment, FontStyle, FontWeight, LineHeightValue};
    use crate::unit::{AnchorAbout, Angle, Length, LengthAuto, Pct, Pt};
    use crate::views::Empty;

    use super::*;

    fn has_value_swatch<T: StylePropValue + 'static>(value: T) -> bool {
        value_swatch(&value).is_some()
    }

    fn has_group_swatch<G: StyleDebugGroup>(style: &Style) -> bool {
        group_swatch(G::key())
            .and_then(|swatch| swatch(style))
            .is_some()
    }

    /// Checks every `(sample, expected)` row and reports all mismatches at once.
    macro_rules! check_swatches {
        ($($value:expr => $expected:expr),* $(,)?) => {{
            let mut mismatches = Vec::new();
            $(
                let actual = has_value_swatch($value);
                if actual != $expected {
                    mismatches.push(format!(
                        "{}: expected swatch {}, got {}",
                        stringify!($value),
                        $expected,
                        actual
                    ));
                }
            )*
            assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
        }};
    }

    #[test]
    fn value_types_of_floem_props_keep_their_swatches() {
        let blue = Color::from_rgb8(0, 0, 255);
        let grid_track: MinMax<MinTrackSizingFunction, MaxTrackSizingFunction> = length(10.0);
        let box_shadow: SmallVec<[BoxShadow; 3]> = smallvec![BoxShadow {
            blur_radius: Length::Pt(2.0),
            color: blue,
            ..BoxShadow::default()
        }];

        check_swatches! {
            // Built-in props.
            Display::Grid => false,
            Position::Absolute => false,
            true => false,
            LengthAuto::Pt(10.0) => true,
            FlexDirection::Column => false,
            FlexWrap::Wrap => false,
            2.0_f32 => false,
            Some(AlignContent::CENTER) => false,
            Some(AlignItems::CENTER) => false,
            Some(BoxSizing::ContentBox) => false,
            vec![GridTemplateComponent::<String>::Single(length(10.0))] => true,
            vec![grid_track] => true,
            taffy::GridAutoFlow::Column => false,
            Line { start: GridPlacement::<String>::Line(1.into()), end: GridPlacement::Auto } => false,
            Brush::Solid(blue) => true,
            Stroke::new(2.0) => true,
            Pct(50.0) => true,
            Some(Brush::Solid(blue)) => true,
            Length::Pt(4.0) => true,
            Some(PointerEvents::None) => false,
            Some(3_i32) => false,
            Some(CursorStyle::Pointer) => false,
            Some(blue) => true,
            box_shadow => true,
            16.0_f64 => false,
            Some("Inter".to_string()) => false,
            Some(FontWeight::BOLD) => true,
            Some(FontStyle::Italic) => true,
            TextOverflow::Wrap { overflow_wrap: Default::default(), word_break: Default::default() } => false,
            Some(Alignment::End) => false,
            LineHeightValue::Pt(20.0) => false,
            Some(1.5_f32) => false,
            ObjectFit::Cover => true,
            ObjectPosition::TopLeft => true,
            Pt(12.0) => true,
            Overflow::Scroll => false,
            <Focusable as StyleProp>::Type::Keyboard => false,
            Affine::scale(2.0) => true,
            AnchorAbout::TOP_LEFT => false,
            Angle::Deg(45.0) => false,
            // Props declared with `prop!` across floem's views.
            DesignSystem::dark() => true,
            Duration::from_millis(250) => false,
            7_usize => false,
            blue => true,
        }
    }

    #[cfg(feature = "editor")]
    #[test]
    fn value_types_of_the_editors_props_keep_their_swatches() {
        use crate::views::editor::text::{RenderWhitespace, WrapMethod};
        use floem_editor_core::indent::IndentStyle;
        check_swatches! {
            WrapMethod::None => true,
            RenderWhitespace::All => true,
            IndentStyle::Tabs => true,
        }
    }

    #[cfg(feature = "localization")]
    #[test]
    fn localization_value_types_keep_their_swatches() {
        use crate::views::localization::LocaleMap;

        check_swatches! {
            Some("en-GB".parse::<unic_langid::LanguageIdentifier>().unwrap()) => true,
            LocaleMap(imbl::HashMap::new()) => true,
        }
    }

    #[test]
    fn debug_groups_keep_their_swatches() {
        let blue = Color::from_rgb8(0, 0, 255);
        let style = Style::new()
            .border(2.0)
            .border_color(blue)
            .border_radius(4.0)
            .padding(6.0)
            .margin(8.0);

        let mut mismatches = Vec::new();
        for (name, actual) in [
            ("border", has_group_swatch::<BorderDebugGroup>(&style)),
            (
                "border color",
                has_group_swatch::<BorderColorDebugGroup>(&style),
            ),
            (
                "border radius",
                has_group_swatch::<BorderRadiusDebugGroup>(&style),
            ),
            ("padding", has_group_swatch::<PaddingDebugGroup>(&style)),
            ("margin", has_group_swatch::<MarginDebugGroup>(&style)),
        ] {
            if !actual {
                mismatches.push(format!("{name} group: expected a swatch, got none"));
            }
        }
        assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    }

    #[derive(Clone, Debug, PartialEq)]
    struct Swatch(u8);
    impl StylePropValue for Swatch {}

    #[derive(Clone, Debug, PartialEq)]
    struct Unregistered(u8);
    impl StylePropValue for Unregistered {}

    /// Records the tag of each swatch that runs, and the value it ran on.
    #[derive(Clone, Default)]
    struct Calls(Rc<RefCell<Vec<(&'static str, String)>>>);

    impl Calls {
        fn swatch<T: std::fmt::Debug>(
            &self,
            tag: &'static str,
        ) -> impl Fn(&T) -> Option<AnyView> + use<T> {
            let calls = self.0.clone();
            move |value| {
                calls.borrow_mut().push((tag, format!("{value:?}")));
                Some(Empty::new().into_any())
            }
        }

        fn take(&self) -> Vec<(&'static str, String)> {
            std::mem::take(&mut *self.0.borrow_mut())
        }
    }

    fn call(tag: &'static str, value: &str) -> (&'static str, String) {
        (tag, value.to_string())
    }

    /// Runs `f` on a fresh thread, so it starts from a registry nothing has touched.
    fn on_fresh_thread(f: impl FnOnce() + Send + 'static) {
        std::thread::spawn(f).join().unwrap();
    }

    #[test]
    fn registered_type_gets_its_swatch() {
        let calls = Calls::default();
        register_value_swatch::<Swatch>(calls.swatch("swatch"));

        assert!(value_swatch(&Swatch(1)).is_some());
        assert_eq!(calls.take(), [call("swatch", "Swatch(1)")]);
    }

    #[test]
    fn registration_serves_option_of_the_type() {
        let calls = Calls::default();
        register_value_swatch::<Swatch>(calls.swatch("swatch"));

        assert!(value_swatch(&Some(Swatch(2))).is_some());
        assert_eq!(calls.take(), [call("swatch", "Swatch(2)")]);

        assert!(value_swatch(&None::<Swatch>).is_none());
        assert_eq!(calls.take(), []);
    }

    #[test]
    fn registration_serves_vec_of_the_type_as_a_list() {
        let calls = Calls::default();
        register_value_swatch::<Swatch>(calls.swatch("swatch"));

        assert!(value_swatch(&vec![Swatch(3), Swatch(4)]).is_some());
        assert_eq!(
            calls.take(),
            [call("swatch", "Swatch(3)"), call("swatch", "Swatch(4)")]
        );

        assert!(value_swatch(&Vec::<Swatch>::new()).is_some());
        assert_eq!(calls.take(), []);
    }

    #[test]
    fn other_containers_and_unregistered_types_get_no_swatch() {
        let calls = Calls::default();
        register_value_swatch::<Swatch>(calls.swatch("swatch"));

        let small: SmallVec<[Swatch; 2]> = smallvec![Swatch(5)];
        assert!(value_swatch(&small).is_none());
        assert!(value_swatch(&Unregistered(1)).is_none());
        assert!(value_swatch(&Some(Unregistered(1))).is_none());
        assert!(value_swatch(&vec![Unregistered(1)]).is_none());
        assert_eq!(calls.take(), []);
    }

    #[test]
    fn exact_container_registration_wins_over_the_item_type() {
        let calls = Calls::default();
        register_value_swatch::<Option<Swatch>>(calls.swatch("option"));
        register_value_swatch::<Swatch>(calls.swatch("swatch"));

        assert!(value_swatch(&Some(Swatch(6))).is_some());
        assert_eq!(calls.take(), [call("option", "Some(Swatch(6))")]);
    }

    #[test]
    fn later_registration_replaces_an_earlier_one() {
        let calls = Calls::default();
        register_value_swatch::<Swatch>(calls.swatch("first"));
        register_value_swatch::<Swatch>(calls.swatch("second"));

        value_swatch(&Swatch(7));
        value_swatch(&Some(Swatch(8)));
        assert_eq!(
            calls.take(),
            [call("second", "Swatch(7)"), call("second", "Swatch(8)")]
        );
    }

    #[test]
    fn registration_for_a_builtin_type_replaces_floems_before_first_lookup() {
        on_fresh_thread(|| {
            let calls = Calls::default();
            register_value_swatch::<Color>(calls.swatch("app"));

            let red = Color::from_rgb8(255, 0, 0);
            assert!(value_swatch(&red).is_some());
            assert!(value_swatch(&Some(red)).is_some());
            assert_eq!(calls.take().len(), 2);
        });
    }

    #[test]
    fn registration_for_a_builtin_type_replaces_floems_after_first_lookup() {
        on_fresh_thread(|| {
            let calls = Calls::default();
            let red = Color::from_rgb8(255, 0, 0);
            assert!(value_swatch(&red).is_some());
            assert_eq!(calls.take(), []);

            register_value_swatch::<Color>(calls.swatch("app"));
            assert!(value_swatch(&red).is_some());
            assert!(value_swatch(&Some(red)).is_some());
            assert_eq!(calls.take().len(), 2);
        });
    }

    #[test]
    fn registration_on_another_thread_does_not_serve_this_one() {
        on_fresh_thread(|| {
            register_value_swatch::<Unregistered>(|_| Some(Empty::new().into_any()));
            assert!(value_swatch(&Unregistered(1)).is_some());
        });

        assert!(value_swatch(&Unregistered(1)).is_none());
    }
}
