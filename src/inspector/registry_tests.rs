//! How preview registrations are found: by exact type, through `Option` and `Vec`, per thread,
//! and for debug groups.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use peniko::Color;
use smallvec::{SmallVec, smallvec};

use crate::style::{
    Style, StyleDebugGroup, StylePropValue, register_group_preview, register_prop_preview,
};
use crate::views::Empty;
use crate::{AnyView, IntoView};
use crate::{prop, style_debug_group};

use super::previews::{group_preview, prop_preview};
use super::style_view::style_debug_prop_rows;

#[derive(Clone, Debug, PartialEq)]
struct Swatch(u8);
impl StylePropValue for Swatch {}

#[derive(Clone, Debug, PartialEq)]
struct Unregistered(u8);
impl StylePropValue for Unregistered {}

prop!(SwatchA: Swatch {} = Swatch(0));
prop!(SwatchB: Swatch {} = Swatch(0));
style_debug_group!(SwatchGroup, members = [SwatchA, SwatchB]);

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

fn swatch_group_style() -> Style {
    Style::new()
        .debug_group(SwatchGroup)
        .set(SwatchA, Swatch(1))
        .set(SwatchB, Swatch(2))
}

#[test]
fn registered_group_gets_its_preview_as_one_row() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let seen_in_preview = seen.clone();
    register_group_preview::<SwatchGroup>(move |style| {
        seen_in_preview.borrow_mut().push(style.get(SwatchA));
        Some(Empty::new().into_any())
    });
    let style = swatch_group_style();

    let preview = group_preview(SwatchGroup::key()).expect("registered group preview");
    assert!(preview(&style).is_some());
    assert_eq!(*seen.borrow(), [Swatch(1)]);

    let rows = style_debug_prop_rows(&style, None, &HashSet::new(), 0);
    assert_eq!(rows.len(), 1, "the group's row, with its members hidden");
}

#[test]
fn unregistered_group_shows_its_members_as_rows() {
    let style = swatch_group_style();

    assert!(group_preview(SwatchGroup::key()).is_none());
    let rows = style_debug_prop_rows(&style, None, &HashSet::new(), 0);
    assert_eq!(rows.len(), 2, "one row per member prop");
}
