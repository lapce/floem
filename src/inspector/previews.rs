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

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use floem_editor_core::indent::IndentStyle;
    use peniko::kurbo::{Affine, Stroke};
    use peniko::{Brush, Color};
    use smallvec::{SmallVec, smallvec};
    use taffy::MinMax;
    use taffy::prelude::length;
    use taffy::prelude::{GridPlacement, Line};
    use taffy::style::{
        AlignContent, AlignItems, BoxSizing, Display, FlexDirection, FlexWrap,
        GridTemplateComponent, MaxTrackSizingFunction, MinTrackSizingFunction, Overflow, Position,
    };

    use crate::IntoView;
    use crate::style::theme::{
        BorderColorDebugGroup, BorderDebugGroup, BorderRadiusDebugGroup, MarginDebugGroup,
        PaddingDebugGroup,
    };
    use crate::style::{
        BoxShadow, CursorStyle, DesignSystem, Focusable, ObjectFit, ObjectPosition, PointerEvents,
        Style, StyleProp, TextOverflow,
    };
    use crate::text::{Alignment, FontStyle, FontWeight, LineHeightValue};
    use crate::unit::{AnchorAbout, Angle, Length, LengthAuto, Pct, Pt};
    use crate::views::Empty;
    use crate::views::editor::text::{RenderWhitespace, WrapMethod};

    use super::*;

    fn has_value_preview<T: StylePropValue + 'static>(value: T) -> bool {
        prop_preview(&value).is_some()
    }

    fn has_group_preview<G: StyleDebugGroup>(style: &Style) -> bool {
        group_preview(G::key())
            .and_then(|preview| preview(style))
            .is_some()
    }

    /// Checks every `(sample, expected)` row and reports all mismatches at once.
    macro_rules! check_previews {
        ($($value:expr => $expected:expr),* $(,)?) => {{
            let mut mismatches = Vec::new();
            $(
                let actual = has_value_preview($value);
                if actual != $expected {
                    mismatches.push(format!(
                        "{}: expected preview {}, got {}",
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
    fn value_types_of_floem_props_keep_their_previews() {
        let blue = Color::from_rgb8(0, 0, 255);
        let grid_track: MinMax<MinTrackSizingFunction, MaxTrackSizingFunction> = length(10.0_f32);
        let box_shadow: SmallVec<[BoxShadow; 3]> = smallvec![BoxShadow {
            blur_radius: Length::Pt(2.0),
            color: blue,
            ..BoxShadow::default()
        }];

        check_previews! {
            // Built-in props.
            Display::Grid => false,
            Position::Absolute => false,
            true => false,
            LengthAuto::Pt(10.0) => true,
            FlexDirection::Column => false,
            FlexWrap::Wrap => false,
            2.0_f32 => false,
            Some(AlignContent::Center) => false,
            Some(AlignItems::Center) => false,
            Some(BoxSizing::ContentBox) => false,
            vec![GridTemplateComponent::<String>::Single(length(10.0_f32))] => true,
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
            WrapMethod::None => true,
            RenderWhitespace::All => true,
            IndentStyle::Tabs => true,
        }
    }

    #[cfg(feature = "localization")]
    #[test]
    fn localization_value_types_keep_their_previews() {
        use crate::views::localization::LocaleMap;

        check_previews! {
            Some("en-GB".parse::<unic_langid::LanguageIdentifier>().unwrap()) => true,
            LocaleMap(imbl::HashMap::new()) => true,
        }
    }

    #[test]
    fn debug_groups_keep_their_previews() {
        let blue = Color::from_rgb8(0, 0, 255);
        let style = Style::new()
            .border(2.0)
            .border_color(blue)
            .border_radius(4.0)
            .padding(6.0)
            .margin(8.0);

        let mut mismatches = Vec::new();
        for (name, actual) in [
            ("border", has_group_preview::<BorderDebugGroup>(&style)),
            (
                "border color",
                has_group_preview::<BorderColorDebugGroup>(&style),
            ),
            (
                "border radius",
                has_group_preview::<BorderRadiusDebugGroup>(&style),
            ),
            ("padding", has_group_preview::<PaddingDebugGroup>(&style)),
            ("margin", has_group_preview::<MarginDebugGroup>(&style)),
        ] {
            if !actual {
                mismatches.push(format!("{name} group: expected a preview, got none"));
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

    /// Records the tag of each preview that runs, and the value it ran on.
    #[derive(Clone, Default)]
    struct Calls(Rc<RefCell<Vec<(&'static str, String)>>>);

    impl Calls {
        fn preview<T: std::fmt::Debug>(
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
    fn registered_type_gets_its_preview() {
        let calls = Calls::default();
        register_prop_preview::<Swatch>(calls.preview("swatch"));

        assert!(prop_preview(&Swatch(1)).is_some());
        assert_eq!(calls.take(), [call("swatch", "Swatch(1)")]);
    }

    #[test]
    fn registration_serves_option_of_the_type() {
        let calls = Calls::default();
        register_prop_preview::<Swatch>(calls.preview("swatch"));

        assert!(prop_preview(&Some(Swatch(2))).is_some());
        assert_eq!(calls.take(), [call("swatch", "Swatch(2)")]);

        assert!(prop_preview(&None::<Swatch>).is_none());
        assert_eq!(calls.take(), []);
    }

    #[test]
    fn registration_serves_vec_of_the_type_as_a_list() {
        let calls = Calls::default();
        register_prop_preview::<Swatch>(calls.preview("swatch"));

        assert!(prop_preview(&vec![Swatch(3), Swatch(4)]).is_some());
        assert_eq!(
            calls.take(),
            [call("swatch", "Swatch(3)"), call("swatch", "Swatch(4)")]
        );

        assert!(prop_preview(&Vec::<Swatch>::new()).is_some());
        assert_eq!(calls.take(), []);
    }

    #[test]
    fn other_containers_and_unregistered_types_get_no_preview() {
        let calls = Calls::default();
        register_prop_preview::<Swatch>(calls.preview("swatch"));

        let small: SmallVec<[Swatch; 2]> = smallvec![Swatch(5)];
        assert!(prop_preview(&small).is_none());
        assert!(prop_preview(&Unregistered(1)).is_none());
        assert!(prop_preview(&Some(Unregistered(1))).is_none());
        assert!(prop_preview(&vec![Unregistered(1)]).is_none());
        assert_eq!(calls.take(), []);
    }

    #[test]
    fn exact_container_registration_wins_over_the_item_type() {
        let calls = Calls::default();
        register_prop_preview::<Option<Swatch>>(calls.preview("option"));
        register_prop_preview::<Swatch>(calls.preview("swatch"));

        assert!(prop_preview(&Some(Swatch(6))).is_some());
        assert_eq!(calls.take(), [call("option", "Some(Swatch(6))")]);
    }

    #[test]
    fn later_registration_replaces_an_earlier_one() {
        let calls = Calls::default();
        register_prop_preview::<Swatch>(calls.preview("first"));
        register_prop_preview::<Swatch>(calls.preview("second"));

        prop_preview(&Swatch(7));
        prop_preview(&Some(Swatch(8)));
        assert_eq!(
            calls.take(),
            [call("second", "Swatch(7)"), call("second", "Swatch(8)")]
        );
    }

    #[test]
    fn registration_for_a_builtin_type_replaces_floems_before_first_lookup() {
        on_fresh_thread(|| {
            let calls = Calls::default();
            register_prop_preview::<Color>(calls.preview("app"));

            let red = Color::from_rgb8(255, 0, 0);
            assert!(prop_preview(&red).is_some());
            assert!(prop_preview(&Some(red)).is_some());
            assert_eq!(calls.take().len(), 2);
        });
    }

    #[test]
    fn registration_for_a_builtin_type_replaces_floems_after_first_lookup() {
        on_fresh_thread(|| {
            let calls = Calls::default();
            let red = Color::from_rgb8(255, 0, 0);
            assert!(prop_preview(&red).is_some());
            assert_eq!(calls.take(), []);

            register_prop_preview::<Color>(calls.preview("app"));
            assert!(prop_preview(&red).is_some());
            assert!(prop_preview(&Some(red)).is_some());
            assert_eq!(calls.take().len(), 2);
        });
    }

    #[test]
    fn registration_on_another_thread_does_not_serve_this_one() {
        on_fresh_thread(|| {
            register_prop_preview::<Unregistered>(|_| Some(Empty::new().into_any()));
            assert!(prop_preview(&Unregistered(1)).is_some());
        });

        assert!(prop_preview(&Unregistered(1)).is_none());
    }
}
