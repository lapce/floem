//! What is queued for a view, or runs again for it, once the view is removed.

#![allow(deprecated)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use floem::AnyView;
use floem::context::{LayoutChanged, Phases};
use floem::event::{CustomEvent, Event, InteractionEvent, RouteKind, listener};
use floem::kurbo::{Affine, Vec2};
use floem::menu::Menu;
use floem::reactive::Scope;
use floem::style::recalc::StyleReason;
use floem::style::{CursorStyle, CustomStylable, StyleClass};
use floem::style_class;
use floem::views::LabelCustomStyle;
use floem_test::prelude::*;
use serial_test::serial;

style_class!(Marked);

/// How a view leaves the window.
#[derive(Clone, Copy, Debug)]
enum Removal {
    /// [`ViewId::request_remove_views`] on its parent.
    Request,
    /// The parent's `children` closure returns another view.
    Children,
    /// [`floem::Window::remove_overlay`].
    Overlay,
}

const REMOVALS: [Removal; 3] = [Removal::Request, Removal::Children, Removal::Overlay];

/// A window with two views to remove, both built in a scope that outlives them.
struct Window {
    harness: HeadlessHarness,
    removal: Removal,
    parent: ViewId,
    shown: RwSignal<bool>,
    view: ViewId,
    other: ViewId,
    kept: ViewId,
    kept_clicks: Rc<Cell<u32>>,
}

impl Window {
    fn new(removal: Removal, view: impl FnOnce() -> AnyView) -> Self {
        let root = TestRoot::new();
        let shown = RwSignal::new(true);
        let view = view();
        let other = Empty::new().into_any();
        let (view_id, other_id) = (view.id(), other.id());
        let parent = Stack::new().style(|s| s.size_full());
        let parent_id = parent.view_id();
        let mut views = Some(vec![view, other]);
        let parent = match removal {
            Removal::Request => parent.children(views.take().unwrap()),
            Removal::Children => {
                let views = RefCell::new(views.take());
                parent.children(move || match shown.get() {
                    true => views.borrow_mut().take().unwrap_or_default(),
                    false => vec![],
                })
            }
            Removal::Overlay => parent,
        };
        let kept_clicks = Rc::new(Cell::new(0));
        let clicks = kept_clicks.clone();
        let kept = Empty::new()
            .style(|s| s.size(20.0, 20.0).focusable())
            .action(move || clicks.set(clicks.get() + 1));
        let kept_id = kept.view_id();
        let mut harness = HeadlessHarness::new_with_size(
            root,
            Stack::new().children(vec![parent.into_any(), kept.into_any()]),
            100.0,
            100.0,
        );
        harness.rebuild();
        for view in views.into_iter().flatten() {
            floem::Window::current().add_overlay(|| view);
        }
        harness.rebuild();
        assert!(view_id.is_valid() && other_id.is_valid(), "{removal:?}");
        Self {
            harness,
            removal,
            parent: parent_id,
            shown,
            view: view_id,
            other: other_id,
            kept: kept_id,
            kept_clicks,
        }
    }

    /// Asks for both views to go, in the next update.
    fn remove(&self) {
        match self.removal {
            Removal::Request => self
                .parent
                .request_remove_views(vec![self.view, self.other]),
            Removal::Children => self.shown.set(false),
            Removal::Overlay => {
                floem::Window::current().remove_overlay(self.view);
                floem::Window::current().remove_overlay(self.other);
            }
        }
    }

    fn update(&mut self) {
        self.harness.rebuild();
        self.harness.settle().unwrap();
    }

    fn assert_removed(&self) {
        assert!(!self.view.is_valid() && !self.other.is_valid());
    }
}

/// What a view's id tells about it.
fn read(id: ViewId) -> String {
    format!(
        "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
        id.get_child_translation(),
        id.scope().is_some(),
        id.find_scope().is_some(),
        id.debug_name(),
        id.get_combined_style().get(floem::style::Width),
        id.is_hidden(),
        id.is_disabled(),
        id.is_selected(),
        id.pointer_events_none(),
        id.can_focus(),
        id.get_size(),
        id.get_layout().is_some(),
        id.children(),
        id.parent(),
        id.taffy()
            .borrow()
            .style(id.taffy_node())
            .map(|s| s.flex_grow),
    )
}

type Call = (&'static str, fn(ViewId));

/// Every public `ViewId` method that queues a message, or writes what the view keeps.
const CALLS: &[Call] = &[
    ("request_all", |id| id.request_all()),
    ("request_semantics", |id| id.request_semantics()),
    ("request_layout", |id| id.request_layout()),
    ("request_mark_view_layout_dirty", |id| {
        id.request_mark_view_layout_dirty()
    }),
    ("mark_view_layout_dirty", |id| {
        let _ = id.mark_view_layout_dirty();
    }),
    ("request_box_tree_update", |id| id.request_box_tree_update()),
    ("request_box_tree_update_for_view", |id| {
        id.request_box_tree_update_for_view()
    }),
    ("request_box_tree_commit", |id| id.request_box_tree_commit()),
    ("request_paint", |id| id.request_paint()),
    ("request_style", |id| {
        id.request_style(StyleReason::full_recalc())
    }),
    ("request_view_style", |id| id.request_view_style()),
    ("request_focus", |id| id.request_focus()),
    ("clear_focus", |id| id.clear_focus()),
    ("update_context_menu", |id| {
        id.update_context_menu(Menu::new)
    }),
    ("update_popout_menu", |id| id.update_popout_menu(Menu::new)),
    ("set_pointer_capture", |id| {
        id.set_pointer_capture(PointerId::PRIMARY)
    }),
    ("release_pointer_capture", |id| {
        id.release_pointer_capture(PointerId::PRIMARY)
    }),
    ("inspect", |id| id.inspect()),
    ("scroll_to", |id| id.scroll_to(None)),
    ("update_state", |id| id.update_state(1_u8)),
    ("update_state_deferred", |id| id.update_state_deferred(1_u8)),
    ("add_cleanup_listener", |id| {
        id.add_cleanup_listener(Rc::new(|| {}))
    }),
    ("add_class", |id| id.add_class(Marked::class_ref())),
    ("remove_class", |id| id.remove_class(Marked::class_ref())),
    ("set_cursor", |id| id.set_cursor(Some(CursorStyle::Pointer))),
    ("disable_default_event", |id| {
        id.disable_default_event(LayoutChanged::listener_key())
    }),
    ("remove_disable_default_event", |id| {
        id.remove_disable_default_event(LayoutChanged::listener_key())
    }),
    ("window_visible", |id| id.window_visible(true)),
    ("request_remove_views", |id| {
        id.request_remove_views(vec![id])
    }),
    ("setup_reactive_children_deferred", |id| {
        id.setup_reactive_children_deferred(|| {})
    }),
    ("set_style_parent", |id| id.set_style_parent(ViewId::new())),
    ("clear_style_parent", |id| id.clear_style_parent()),
    ("set_scope", |id| id.set_scope(Scope::new())),
    ("set_transform", |id| {
        id.set_transform(Affine::translate((5.0, 5.0)))
    }),
    ("set_child_translation", |id| {
        id.set_child_translation(Vec2::new(7.0, 7.0));
    }),
    ("register_listener", |id| {
        id.register_listener(LayoutChanged::listener_key())
    }),
    ("remove_listener", |id| {
        id.remove_listener(LayoutChanged::listener_key())
    }),
    ("route_event", |id| {
        id.route_event(
            Event::Interaction(InteractionEvent::Click),
            RouteKind::Directed {
                target: id.get_element_id(),
                phases: Phases::all(),
            },
        )
    }),
    ("route_event_with_caused_by", |id| {
        id.route_event_with_caused_by(
            Event::Interaction(InteractionEvent::Click),
            RouteKind::Directed {
                target: id.get_element_id(),
                phases: Phases::all(),
            },
            Some(Event::Interaction(InteractionEvent::Click)),
        )
    }),
    ("parent_set_selected", |id| id.parent_set_selected()),
    ("parent_clear_selected", |id| id.parent_clear_selected()),
    ("parent_set_disabled", |id| id.parent_set_disabled()),
    ("parent_clear_disabled", |id| id.parent_clear_disabled()),
    ("set_taffy_style", |id| {
        let style = floem::taffy::Style {
            flex_grow: 7.0,
            ..Default::default()
        };
        id.set_taffy_style(id.taffy_node(), style)
    }),
    ("set_hidden", |id| id.set_hidden()),
    ("set_visible", |id| id.set_visible()),
];

type Decorate = fn(Label, RwSignal<u32>) -> AnyView;

/// Every `Decorators` method whose closure runs again when a signal it reads changes.
const DECORATORS: &[(&str, Decorate)] = &[
    ("style", |v, n| {
        v.style(move |s| s.width(n.get() as f64)).into_any()
    }),
    ("custom_style", |v, n| {
        v.custom_style(move |s: LabelCustomStyle| s.selectable(n.get() > 1))
            .into_any()
    }),
    ("debug_name_if", |v, n| {
        v.debug_name_if(move || n.get() > 1, || "late").into_any()
    }),
    ("dragging_style", |v, n| {
        v.dragging_style(move |s| s.width(n.get() as f64))
            .into_any()
    }),
    ("class_if", |v, n| {
        v.class_if(move || n.get() > 1, Marked).into_any()
    }),
    ("disable_default_event", |v, n| {
        v.disable_default_event(move || (listener::Click, n.get() > 1))
            .into_any()
    }),
    ("disabled", |v, n| {
        v.disabled(move || n.get() > 1).into_any()
    }),
    ("animation", |v, n| {
        v.animation(move |a| a.keyframe(100, move |f| f.style(move |s| s.width(n.get() as f64))))
            .into_any()
    }),
    ("animation's start", |v, n| {
        v.animation(move |a| {
            a.start(move || {
                n.get();
            })
        })
        .into_any()
    }),
    ("animation's pause", |v, n| {
        v.animation(move |a| {
            a.pause(move || {
                n.get();
            })
        })
        .into_any()
    }),
    ("animation's resume", |v, n| {
        v.animation(move |a| {
            a.resume(move || {
                n.get();
            })
        })
        .into_any()
    }),
    ("animation's reverse", |v, n| {
        v.animation(move |a| {
            a.reverse(move || {
                n.get();
            })
        })
        .into_any()
    }),
    ("animation's stop", |v, n| {
        v.animation(move |a| {
            a.stop(move || {
                n.get();
            })
        })
        .into_any()
    }),
    ("clear_focus", |v, n| {
        v.clear_focus(move || {
            n.get();
        })
        .into_any()
    }),
    ("request_focus", |v, n| {
        v.request_focus(move || {
            n.get();
        })
        .into_any()
    }),
    ("window_scale", |v, n| {
        v.window_scale(move || f64::from(n.get().min(1))).into_any()
    }),
    ("window_title", |v, n| {
        v.window_title(move || n.get().to_string()).into_any()
    }),
    ("window_menu", |v, n| {
        v.window_menu(move || {
            n.get();
            Menu::new()
        })
        .into_any()
    }),
];

/// Runs each case on a thread of its own, since floem keeps its views by thread, and fails with
/// the ones that panicked.
fn each_case(cases: impl IntoIterator<Item = (String, Box<dyn FnOnce() + Send>)>) {
    let failed: Vec<String> = cases
        .into_iter()
        .filter_map(|(name, case)| {
            let panic = std::thread::spawn(case).join().err()?;
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()));
            Some(format!("{name}: {}", message.unwrap_or_default()))
        })
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
#[serial]
fn a_listener_registered_in_the_update_that_removes_its_view_is_dropped() {
    let mut window = Window::new(Removal::Children, || Empty::new().into_any());
    window.remove();
    window.view.register_listener(LayoutChanged::listener_key());
    window.update();
    window.assert_removed();
}

#[test]
#[serial]
fn an_animation_closure_that_runs_again_after_its_view_is_removed_does_nothing() {
    let width = RwSignal::new(10.0);
    let mut window = Window::new(Removal::Request, || {
        Empty::new()
            .animation(move |a| a.keyframe(100, move |f| f.style(move |s| s.width(width.get()))))
            .into_any()
    });
    window.remove();
    window.update();
    window.assert_removed();
    width.set(20.0);
    window.update();
}

#[test]
#[serial]
fn a_call_on_a_view_removed_in_the_same_update_does_nothing_to_another_removed_view() {
    each_case(REMOVALS.into_iter().flat_map(|removal| {
        CALLS.iter().map(move |&(name, call)| {
            let case: Box<dyn FnOnce() + Send> = Box::new(move || {
                let mut plain = Window::new(removal, || Empty::new().into_any());
                plain.remove();
                plain.update();
                let removed = read(plain.other);
                drop(plain);
                let mut window = Window::new(removal, || Empty::new().into_any());
                window.remove();
                call(window.view);
                window.update();
                window.assert_removed();
                assert_eq!(read(window.other), removed);
            });
            (format!("{removal:?} {name}"), case)
        })
    }));
}

#[test]
#[serial]
fn a_call_on_a_removed_view_does_nothing_to_another_removed_view_or_a_new_one() {
    each_case(REMOVALS.into_iter().flat_map(|removal| {
        CALLS.iter().map(move |&(name, call)| {
            let case: Box<dyn FnOnce() + Send> = Box::new(move || {
                let mut window = Window::new(removal, || Empty::new().into_any());
                window.remove();
                window.update();
                window.assert_removed();
                let before = read(window.other);
                let new_before = read(Empty::new().view_id());
                call(window.view);
                window.update();
                assert_eq!(read(window.other), before, "another removed view");
                assert_eq!(read(Empty::new().view_id()), new_before, "a new view");
            });
            (format!("{removal:?} {name}"), case)
        })
    }));
}

#[test]
#[serial]
fn a_decorators_closure_that_runs_again_after_its_view_is_removed_does_nothing() {
    each_case(REMOVALS.into_iter().flat_map(|removal| {
        DECORATORS.iter().map(move |&(name, decorate)| {
            let case: Box<dyn FnOnce() + Send> = Box::new(move || {
                let n = RwSignal::new(1);
                let mut window = Window::new(removal, || decorate(Label::new("a"), n));
                window.remove();
                window.update();
                window.assert_removed();
                let before = read(window.other);
                n.set(2);
                window.update();
                assert_eq!(read(window.other), before, "another removed view");
            });
            (format!("{removal:?} {name}"), case)
        })
    }));
}

#[test]
#[serial]
fn clearing_the_focus_on_a_view_that_goes_in_the_same_update_clears_it() {
    for removal in REMOVALS {
        for clear_first in [true, false] {
            let mut window = Window::new(removal, || Empty::new().into_any());
            let kept = window.kept;
            kept.request_focus();
            window.update();
            assert!(window.harness.is_focused(kept));
            if clear_first {
                window.view.clear_focus();
                window.remove();
            } else {
                window.remove();
                window.view.clear_focus();
            }
            window.update();
            window.assert_removed();
            assert!(
                !window.harness.is_focused(kept),
                "{removal:?}, clear first: {clear_first}"
            );
        }
    }
}

#[test]
#[serial]
fn an_event_sent_to_every_view_from_a_view_that_goes_in_the_same_update_arrives() {
    for removal in REMOVALS {
        let mut window = Window::new(removal, || Empty::new().into_any());
        let clicks = window.kept_clicks.clone();
        window.remove();
        window.view.route_event(
            Event::Interaction(InteractionEvent::Click),
            RouteKind::Broadcast {
                respect_propagation: false,
            },
        );
        window.update();
        window.assert_removed();
        assert_eq!(clicks.get(), 1, "{removal:?}");
    }
}
