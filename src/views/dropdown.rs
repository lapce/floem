#![deny(missing_docs)]
//! A view that allows the user to select an item from a list of items.
//!
//! The [`Dropdown`] struct provides several constructors, each offering different levels of customization and ease of use.
//!
//! The [`DropdownCustomStyle`] struct allows for easy and advanced customization of the dropdown's appearance.
use crate::style::PropExtractorExt;
use crate::view::ParentView;
use crate::views::Stack;
use std::{any::Any, rc::Rc};

use floem_reactive::{Effect, RwSignal, Scope, SignalGet, SignalUpdate};
use imbl::OrdMap;
use peniko::kurbo::{Point, Size};

use crate::{
    AnyView,
    action::{add_overlay, exec_after_animation_frame, remove_overlay},
    context::{Phases, VisualChangedListener},
    custom_event,
    event::{Event, EventPropagation, Phase, RouteKind, listener},
    prelude::EventListenerTrait,
    prop, prop_extractor,
    style::{CustomStylable, CustomStyle, Style, StyleClass},
    style_class,
    view::{HasViewId, IntoValue, IntoView, View, ViewId},
    views::{Decorators, Label, Scroll, Svg},
    window::state::WindowState,
};

use super::List;

type ChildFn<T> = dyn Fn(T) -> (AnyView, Scope);

style_class!(
    /// A Style class that is applied to all dropdowns.
    pub DropdownClass
);

style_class!(
    /// A Style class that is applied to all dropdown previews.
    pub DropdownPreviewClass
);

prop!(
    /// A property that determines whether the dropdown should close automatically when an item is selected.
    pub CloseOnAccept: bool {} = true
);
prop_extractor!(DropdownStyle {
    close_on_accept: CloseOnAccept,
});

/// Event fired when the dropdown open state changes
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DropdownOpenChanged {
    /// Whether the dropdown is now open
    pub is_open: bool,
}
impl DropdownOpenChanged {
    fn extract_inner(&self) -> &bool {
        &self.is_open
    }
}
custom_event!(
    DropdownOpenChanged,
    bool,
    DropdownOpenChanged::extract_inner
);

/// Event fired when an item is accepted/selected from the dropdown.
/// Contains the selected value.
///
/// Note: Prefer using [`Dropdown::on_accept`] instead of listening for this event directly,
/// as it provides properly typed access to the selected value.
///
/// If you instead manually specify the incorrect type, a downcast will fail and your handler will not run.
#[derive(Debug, Clone, PartialEq)]
pub struct DropdownAccept<T: 'static> {
    /// The accepted value
    pub value: T,
}
custom_event!(DropdownAccept<T>);

/// # A customizable dropdown view for selecting an item from a list.
///
/// The `Dropdown` struct provides several constructors, each offering different levels of
/// customization and ease of use:
///
/// - [`Dropdown::new_rw`]: The simplest constructor, ideal for quick setup with minimal customization.
///   It uses default views and assumes direct access to a signal that can be both read from and written to for driving the selection of an item.
///
/// - [`Dropdown::new`]: Similar to `new_rw`, but uses a read-only function for the active item, and requires that you manually provide an `on_accept` callback.
///
/// - [`Dropdown::custom`]: Offers full customization, letting you define custom view functions for
///   both the main display and list items. Uses a read-only function for the active item and requires that you manually provide an `on_accept` callback.
///
/// - The dropdown also has methods [`Dropdown::main_view`] and [`Dropdown::list_item_view`] that let you override the main view function and list item view function respectively.
///
/// Choose the constructor that best fits your needs based on the level of customization required.
///
/// ## Usage with Enums
///
/// A common scenario is populating a dropdown menu from an enum. The `widget-gallery` example does this.
///
/// The below example creates a dropdown with three items, one for each character in our `Character` enum.
///
/// The `strum` crate is handy for this use case. This example uses the `strum` crate to create an iterator for our `Character` enum.
///
/// First, define the enum and implement `Clone`, `strum::EnumIter`, and `Display` on it:
/// ```rust
/// use strum::IntoEnumIterator;
///
/// #[derive(Clone, strum::EnumIter)]
/// enum Character {
///     Ori,
///     Naru,
///     Gumo,
/// }
///
/// impl std::fmt::Display for Character {
///     fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> Result<(), std::fmt::Error> {
///         match self {
///             Self::Ori => write!(f, "Ori"),
///             Self::Naru => write!(f, "Naru"),
///             Self::Gumo => write!(f, "Gumo"),
///         }
///     }
/// }
/// ```
///
/// Then, create a signal:
/// ```rust
/// # use strum::IntoEnumIterator;
/// #
/// # #[derive(Clone, strum::EnumIter)]
/// # enum Character {
/// #     Ori,
/// #     Naru,
/// #     Gumo,
/// # }
/// #
/// # impl std::fmt::Display for Character {
/// #     fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> Result<(), std::fmt::Error> {
/// #         match self {
/// #             Self::Ori => write!(f, "Ori"),
/// #             Self::Naru => write!(f, "Naru"),
/// #             Self::Gumo => write!(f, "Gumo"),
/// #         }
/// #     }
/// # }
/// #
/// # use floem::reactive::RwSignal;
/// let selected = RwSignal::new(Character::Ori);
/// ```
///
/// Finally, create the dropdown using one of the available constructors, like [`Dropdown::new_rw`]:
///
/// ```rust
/// # use strum::IntoEnumIterator;
/// #
/// # #[derive(Clone, Debug, strum::EnumIter, PartialEq)]
/// # enum Character {
/// #     Ori,
/// #     Naru,
/// #     Gumo,
/// # }
/// #
/// # impl std::fmt::Display for Character {
/// #     fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> Result<(), std::fmt::Error> {
/// #         match self {
/// #             Self::Ori => write!(f, "Ori"),
/// #             Self::Naru => write!(f, "Naru"),
/// #             Self::Gumo => write!(f, "Gumo"),
/// #         }
/// #     }
/// # }
/// #
/// # fn character_select() -> impl floem::IntoView {
/// #     use floem::{prelude::*, views::dropdown::Dropdown};
/// # let selected = RwSignal::new(Character::Ori);
/// Dropdown::new_rw(selected, Character::iter())
/// # }
/// ```
///
/// ## Styling
///
/// You can modify the behavior of the dropdown through the `CloseOnAccept` property.
/// If the property is set to `true`, the dropdown will automatically close when an item is selected.
/// If the property is set to `false`, the dropdown will not automatically close when an item is selected.
/// The default is `true`.
/// Styling Example:
/// ```rust
/// # use floem::views::dropdown;
/// # use floem::views::Empty;
/// # use floem::views::Decorators;
/// // root view
/// Empty::new().style(|s| {
///     s.class(dropdown::DropdownClass, |s| {
///         s.set(dropdown::CloseOnAccept, false)
///     })
/// });
/// ```
pub struct Dropdown<T: 'static> {
    id: ViewId,
    current_value: T,
    main_view: ViewId,
    main_view_scope: Scope,
    main_fn: Box<ChildFn<T>>,
    list_item_fn: Rc<dyn Fn(&T) -> AnyView>,
    overlay_id: Option<ViewId>,
    /// The open list, inside the overlay.
    list_id: Option<ViewId>,
    /// The text of the current item, for the constructors whose items are `Display`.
    value_text: Option<Box<ValueTextFn<T>>>,
    window_origin: Option<Point>,
    style: DropdownStyle,
    index_to_item: OrdMap<usize, T>,
    width: RwSignal<f64>,
    /// Places the open list against its anchor and the window.
    place_list: Option<Rc<PlaceListFn>>,
}

type PlaceListFn = dyn Fn(&WindowState);

/// Gives the text of a dropdown item.
type ValueTextFn<T> = dyn Fn(&T) -> String;

enum Message {
    OpenState(bool),
    ActiveElement(Box<dyn Any>),
    ListFocusLost,
    ListSelect(Box<dyn Any>),
}

impl<T: 'static + Clone + PartialEq + core::fmt::Debug> View for Dropdown<T> {
    fn id(&self) -> ViewId {
        self.id
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "Dropdown".into()
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::ComboBox);
        if let Some(value_text) = &self.value_text {
            node.set_value(value_text(&self.current_value));
        }
        node.set_expanded(self.overlay_id.is_some());
        if let Some(list_id) = self.list_id {
            node.set_controls(vec![list_id.accesskit_id()]);
        }
        node.add_action(accesskit::Action::Click);
        node.add_action(accesskit::Action::Expand);
        node.add_action(accesskit::Action::Collapse);
    }

    fn style_pass(&mut self, cx: &mut crate::context::StyleCx<'_>) {
        if self.style.read(cx) {
            cx.window_state.request_paint(self.id);
        }
    }

    fn update(&mut self, cx: &mut crate::context::UpdateCx, state: Box<dyn std::any::Any>) {
        if let Ok(state) = state.downcast::<Message>() {
            match *state {
                Message::OpenState(true) => self.open_dropdown(),
                Message::OpenState(false) => {
                    if let Some(overlay_id) = self.overlay_id
                        && cx.window_state.is_focused(overlay_id)
                    {
                        self.id.request_focus();
                    }
                    self.close_dropdown()
                }
                Message::ListFocusLost => self.close_dropdown(),
                Message::ListSelect(val) => {
                    if let Ok(val) = val.downcast::<T>() {
                        if self.style.close_on_accept() {
                            self.close_dropdown();
                        }
                        self.id.route_event(
                            Event::new_custom(DropdownAccept { value: *val }),
                            RouteKind::Directed {
                                target: self.id.get_element_id(),
                                phases: Phases::TARGET,
                            },
                        );
                    }
                }
                Message::ActiveElement(val) => {
                    if let Ok(val) = val.downcast::<T>() {
                        let old_child_scope = self.main_view_scope;
                        let old_main_view = self.main_view;
                        self.current_value = *val.clone();
                        let (main_view, main_view_scope) = (self.main_fn)(*val);
                        let main_view_id = main_view.id();
                        main_view_id.add_class(DropdownPreviewClass::class_ref());
                        self.id.set_children([main_view]);
                        self.main_view = main_view_id;
                        self.main_view_scope = main_view_scope;

                        cx.window_state.remove_view(old_main_view);
                        old_child_scope.dispose();
                        self.id.request_all();
                    }
                }
            }
        }
    }

    fn event(&mut self, cx: &mut crate::context::EventCx) -> EventPropagation {
        if let Some(new_vis) = VisualChangedListener::extract(&cx.event) {
            self.window_origin = Some(new_vis.new_visual_aabb.origin());
            self.width.set(new_vis.new_visual_aabb.width());
            if let Some(place_list) = &self.place_list {
                place_list(cx.window_state);
            }
        }

        if let Some(action) = crate::accessibility::AccessibilityAction::extract(&cx.event)
            && action.request.target_node == self.id.accesskit_id()
        {
            match action.request.action {
                accesskit::Action::Click => self.swap_state(),
                accesskit::Action::Expand => self.open_dropdown(),
                accesskit::Action::Collapse => self.close_dropdown(),
                _ => return EventPropagation::Continue,
            }
            return EventPropagation::Stop;
        }

        if cx.event.is_pointer_down()
            || (cx.phase == Phase::Target && cx.event.is_keyboard_trigger())
        {
            self.swap_state();
            return EventPropagation::Stop;
        }

        EventPropagation::Continue
    }
}

impl<T: Clone + std::cmp::PartialEq + std::fmt::Debug> Dropdown<T> {
    /// Creates a default main view for the dropdown.
    ///
    /// This function generates a view that displays the given item as text,
    /// along with a chevron-down icon to indicate that it's a dropdown.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn default_main_view(item: T) -> AnyView
    where
        T: std::fmt::Display,
    {
        const CHEVRON_DOWN: &str = r##"
            <svg xmlns="http://www.w3.org/2000/svg" xml:space="preserve" viewBox="-46.336 -46.336 278.016 278.016">
                <path fill="#010002" d="M92.672 144.373a10.707 10.707 0 0 1-7.593-3.138L3.145 59.301c-4.194-4.199
                -4.194-10.992 0-15.18a10.72 10.72 0 0 1 15.18 0l74.347 74.341 74.347-74.341a10.72 10.72 0 0 1
                15.18 0c4.194 4.194 4.194 10.981 0 15.18l-81.939 81.934a10.694 10.694 0 0 1-7.588 3.138z"/>
            </svg>
        "##;

        // TODO: this should be more customizable
        Stack::horizontal()
            .children((
                Label::new(item),
                Svg::new(CHEVRON_DOWN).style(|s| s.items_center()),
            ))
            .style(|s| s.items_center().justify_between().size_full())
            .into_any()
    }

    /// Creates a new customizable dropdown.
    ///
    /// You might want to use some of the simpler constructors like [`Dropdown::new`] or [`Dropdown::new_rw`].
    ///
    /// # Example
    /// ```rust
    /// # use floem::{*, views::*, reactive::*};
    /// # use floem::views::dropdown::*;
    /// let active_item = RwSignal::new(3);
    ///
    /// Dropdown::custom(
    ///     move || active_item.get(),
    ///     |main_item| Label::new(main_item).into_any(),
    ///     1..=5,
    ///     |list_item| Label::new(list_item).into_any(),
    /// )
    /// .on_accept(move |item| active_item.set(item));
    /// ```
    ///
    /// This function provides full control over the dropdown's appearance and behavior
    /// by allowing custom view functions for both the main display and list items.
    ///
    /// # Arguments
    ///
    /// * `active_item` - The selected item, or a closure returning it, which the dropdown follows.
    ///
    /// * `main_view` - A function that takes a value of type `T` and returns an `AnyView`
    ///   to be used as the main dropdown display.
    ///
    /// * `iterator` - An iterator that provides the items to be displayed in the dropdown list.
    ///
    /// * `list_item_fn` - A function that takes a value of type `T` and returns an `AnyView`
    ///   to be used for each item in the dropdown list.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn custom<MF, I, LF, AIF, M>(
        active_item: AIF,
        main_view: MF,
        iterator: I,
        list_item_fn: LF,
    ) -> Dropdown<T>
    where
        MF: Fn(T) -> AnyView + 'static,
        I: IntoIterator<Item = T> + 'static,
        LF: Fn(&T) -> AnyView + Clone + 'static,
        T: PartialEq + Clone + 'static,
        AIF: IntoValue<T, M>,
    {
        let dropdown_id = ViewId::new();
        dropdown_id.register_listener(VisualChangedListener::listener_key());

        // Process the iterator once, building a map from indices to items
        let mut index_to_item = OrdMap::new();

        for (idx, item) in iterator.into_iter().enumerate() {
            index_to_item.insert(idx, item);
        }

        let list_item_fn = Rc::new(list_item_fn);

        let initial = active_item.into_value().follow(move |new_state| {
            dropdown_id.update_state(Message::ActiveElement(Box::new(new_state)));
        });

        let main_fn = Box::new(Scope::current().enter_child(main_view));
        let (child, main_view_scope) = main_fn(initial.clone());
        let main_view = child.id();
        main_view.add_class(DropdownPreviewClass::class_ref());

        dropdown_id.set_children([child]);

        Self {
            id: dropdown_id,
            current_value: initial,
            main_view,
            main_view_scope,
            main_fn,
            list_item_fn,
            index_to_item,
            overlay_id: None,
            list_id: None,
            value_text: None,
            window_origin: None,
            style: Default::default(),
            width: RwSignal::new(0.),
            place_list: None,
        }
        .class(DropdownClass)
    }

    /// Creates a new dropdown with a read-only function for the active item.
    ///
    /// # Example
    /// ```rust
    /// # use floem::{*, views::*, reactive::*};
    /// # use floem::views::dropdown::*;
    /// let active_item = RwSignal::new(3);
    ///
    /// Dropdown::new(move || active_item.get(), 1..=5).on_accept(move |val| active_item.set(val));
    /// ```
    ///
    /// This function is a convenience wrapper around `Dropdown::new` that uses default views
    /// for the main and list items.
    ///
    /// See also [`Dropdown::new_rw`].
    ///
    /// # Arguments
    ///
    /// * `active_item` - The selected item, or a closure returning it, which the dropdown follows.
    ///
    /// * `iterator` - An iterator that provides the items to be displayed in the dropdown list.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new<AIF, I, M>(active_item: AIF, iterator: I) -> Dropdown<T>
    where
        AIF: IntoValue<T, M>,
        I: IntoIterator<Item = T> + 'static,
        T: Clone + PartialEq + std::fmt::Display + 'static,
    {
        let mut dropdown = Self::custom(
            active_item,
            |item| Self::default_main_view(item),
            iterator,
            |v| crate::views::Label::new(v).into_any(),
        );
        dropdown.value_text = Some(Box::new(|v: &T| v.to_string()));
        dropdown
    }

    /// Creates a new dropdown with a read-write signal for the active item.
    ///
    /// # Example:
    /// ```rust
    /// # use floem::{*, views::*, reactive::*};
    /// # use floem::{views::dropdown::*};
    /// let dropdown_active_item = RwSignal::new(3);
    ///
    /// Dropdown::new_rw(dropdown_active_item, 1..=5);
    /// ```
    ///
    /// This function is a convenience wrapper around `Dropdown::custom` that uses default views
    /// for the main and list items.
    ///
    /// # Arguments
    ///
    /// * `active_item` - A read-write signal representing the currently selected item.
    ///   It must implement `SignalGet<T>` and `SignalUpdate<T>`.
    ///
    /// * `iterator` - An iterator that provides the items to be displayed in the dropdown list.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn new_rw<AI, I>(active_item: AI, iterator: I) -> Dropdown<T>
    where
        AI: SignalGet<T> + SignalUpdate<T> + Copy + 'static,
        I: IntoIterator<Item = T> + 'static,
        T: Clone + PartialEq + std::fmt::Display + 'static,
    {
        let mut dropdown = Self::custom(
            move || active_item.get(),
            |item| Self::default_main_view(item),
            iterator,
            |t| Label::new(t).into_any(),
        );
        dropdown.value_text = Some(Box::new(|v: &T| v.to_string()));
        dropdown.on_accept(move |nv| active_item.set(nv))
    }

    /// Overrides the main view for the dropdown.
    pub fn main_view(mut self, main_view: impl Fn(T) -> Box<dyn View> + 'static) -> Self {
        self.main_fn = Box::new(Scope::current().enter_child(main_view));
        let (child, main_view_scope) = (self.main_fn)(self.current_value.clone());
        let main_view = child.id();
        self.main_view_scope = main_view_scope;
        self.main_view = main_view;
        self.id.set_children([child]);
        self
    }

    /// Overrides the list view for each item in the dropdown list.
    pub fn list_item_view(mut self, list_item_fn: impl Fn(&T) -> Box<dyn View> + 'static) -> Self {
        self.list_item_fn = Rc::new(list_item_fn);
        self
    }

    /// Sets a reactive condition for showing or hiding the dropdown list.
    ///
    /// # Reactivity
    /// The `show` function will be re-run whenever any signal it depends on changes.
    #[cfg_attr(debug_assertions, track_caller)]
    pub fn show_list(self, show: impl Fn() -> bool + 'static) -> Self {
        let id = self.id();
        Effect::new(move |_| {
            let state = show();
            id.update_state(Message::OpenState(state));
        });
        self
    }

    /// Add a callback to be called when an item is selected from the dropdown.
    ///
    /// This is the preferred way to handle dropdown selections, as it provides
    /// direct typed access to the selected value without needing to correctly specify the generics on [DropdownAccept].
    ///
    /// # Example
    /// ```rust,ignore
    /// dropdown.on_accept(|value| {
    ///     println!("Selected: {value}");
    /// })
    /// ```
    pub fn on_accept(self, on_accept: impl Fn(T) + 'static) -> Self {
        self.on_event_stop(
            DropdownAccept::listener(),
            move |_cx, t: &DropdownAccept<T>| on_accept(t.value.clone()),
        )
    }

    /// Add a callback function to be called when the dropdown is opened.
    #[deprecated(
        since = "0.3.0",
        note = "use .on_event_stop(DropdownOpenChanged::listener(), |_, _|) directly instead"
    )]
    pub fn on_open(self, on_open: impl Fn(bool) + 'static) -> Self {
        self.on_event_stop(DropdownOpenChanged::listener(), move |_cx, t| on_open(*t))
    }

    fn swap_state(&mut self) {
        if self.overlay_id.is_some() {
            self.close_dropdown();
        } else {
            self.open_dropdown();
        }
    }

    fn dispatch_open_changed(&self, is_open: bool) {
        self.id.route_event(
            Event::new_custom(DropdownOpenChanged { is_open }),
            RouteKind::Directed {
                target: self.id.get_element_id(),
                phases: Phases::TARGET,
            },
        );
    }

    fn open_dropdown(&mut self) {
        if self.overlay_id.is_none() {
            self.create_overlay();
            self.dispatch_open_changed(true);
        }
    }

    fn close_dropdown(&mut self) {
        if let Some(id) = self.overlay_id.take() {
            self.list_id = None;
            self.place_list = None;
            self.id.request_semantics();
            remove_overlay(id);
            self.dispatch_open_changed(false);
        }
    }

    fn build_list_view(&self) -> impl View + use<T> {
        let dropdown_id = self.id;
        let index_to_item = self.index_to_item.clone();
        let list_item_fn = self.list_item_fn.clone();

        let items_view = self.index_to_item.values().map(|v| (list_item_fn)(v));
        let active = self
            .index_to_item
            .values()
            .position(|v| *v == self.current_value);

        let list = List::new(items_view)
            .on_event_stop(
                crate::views::list::ListAccept::listener(),
                move |_, event| {
                    if let Some(idx) = event.selection {
                        let val = index_to_item
                            .get(&idx)
                            .expect("Index should exist in the map")
                            .clone();
                        dropdown_id.update_state(Message::ActiveElement(Box::new(val.clone())));
                        dropdown_id.update_state(Message::ListSelect(Box::new(val)));
                    }
                },
            )
            .style(|s| s.width_full().keyboard_navigable())
            .on_event_stop(listener::FocusLost, move |_, _| {
                dropdown_id.update_state(Message::ListFocusLost);
            })
            .on_event_stop(listener::PointerDown, |cx, _e| {
                // stop focus from chaging on pointer down
                cx.prevent_default();
            })
            .debug_name("Dropdown List");

        list.selection().set(active);
        list
    }

    fn create_overlay(&mut self) {
        let anchor_rect = self.id.get_visual_rect();
        let width = self.width;
        let point = Point::new(anchor_rect.x0, anchor_rect.y1);

        let list = self.build_list_view();
        let list_id = list.id();
        self.list_id = Some(list_id);
        self.id.request_semantics();
        exec_after_animation_frame(move |_| {
            // we need to requet focus once the list has been styled and made visible or else it will not be considered focusable
            list_id.request_focus();
        });

        let scroll = Scroll::new(list).style(move |s| {
            s.flex_col()
                // constrains the scroll width to match
                // the dropdown trigger. Without this, the scroll would expand to
                // fill the full overlay due to width_full() on ScrollClass.
                .width_full()
                .max_height_full()
        });

        let anchor_id = self.id;
        let inset = RwSignal::new(Size::new(point.x, point.y));
        let positioned = Stack::new().children(scroll);
        let positioned_id = positioned.view_id();
        let place_list = Rc::new(move |window_state: &WindowState| {
            let anchor = anchor_id.get_visual_rect();
            let window = window_state.layout_size();
            let list = positioned_id.get_visual_rect_no_clip().size();
            let padding = 5.0;

            let clamped = Size::new(
                anchor
                    .x0
                    .clamp(padding, (window.width - list.width - padding).max(padding)),
                anchor.y1.clamp(
                    padding,
                    (window.height - list.height - padding).max(padding),
                ),
            );
            if inset.get_untracked() != clamped {
                inset.set(clamped);
            }
        });
        self.place_list = Some(place_list.clone());
        let on_resize = place_list.clone();

        self.overlay_id = Some(add_overlay(
            positioned
                .on_event_stop(listener::WindowResized, move |cx, _| {
                    on_resize(cx.window_state)
                })
                .on_event_stop(VisualChangedListener, move |cx, _| {
                    place_list(cx.window_state)
                })
                // Positioning container: uses absolute inset to position the width-constrained
                // list.
                .style(move |s| {
                    let inset = inset.get();
                    s.absolute()
                        .inset_left(inset.width)
                        .inset_top(inset.height)
                        .min_width(width.get())
                        .flex_shrink(0.0_f32)
                }),
        ));
        self.overlay_id.unwrap().set_style_parent(self.id);
    }

    /// Sets the custom style properties of the `Dropdown`.
    pub fn dropdown_style(
        self,
        style: impl Fn(DropdownCustomStyle) -> DropdownCustomStyle + 'static,
    ) -> Self {
        self.custom_style(style)
    }
}

#[derive(Debug, Clone, Default)]
/// A struct that allows for easy custom styling of the `Dropdown` using the [`Dropdown::dropdown_style`] method or the [`Style::custom_style`](crate::style::CustomStylable::custom_style) method.
pub struct DropdownCustomStyle(Style);
impl From<DropdownCustomStyle> for Style {
    fn from(val: DropdownCustomStyle) -> Self {
        val.0
    }
}
impl From<Style> for DropdownCustomStyle {
    fn from(val: Style) -> Self {
        Self(val)
    }
}
impl CustomStyle for DropdownCustomStyle {
    type StyleClass = DropdownClass;
}

impl<T: Clone + PartialEq + std::fmt::Debug> CustomStylable<DropdownCustomStyle> for Dropdown<T> {
    type DV = Self;
}

impl DropdownCustomStyle {
    /// Creates a new `DropDownCustomStyle` with default values.
    pub fn new() -> Self {
        Self::default()
    }
    /// Sets the `CloseOnAccept` property for the dropdown, which determines whether the dropdown
    /// should automatically close when an item is selected. The default value is `true`.
    ///
    /// # Arguments
    /// * `close`: If set to `true`, the dropdown will close upon item selection. If `false`, it
    ///   will remain open after an item is selected.
    pub fn close_on_accept(mut self, close: bool) -> Self {
        self = Self(self.0.set(CloseOnAccept, close));
        self
    }
}

impl<T> Drop for Dropdown<T> {
    fn drop(&mut self) {
        if let Some(id) = self.overlay_id {
            remove_overlay(id)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use peniko::kurbo::{Point, Rect, Size};

    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::reactive::{RwSignal, SignalGet, SignalUpdate};
    use crate::view::{HasViewId, IntoView, ParentView, ViewId};
    use crate::views::{Decorators, Empty, Stack};

    use super::Dropdown;

    const WINDOW: Size = Size::new(400.0, 300.0);
    /// The gap the list keeps from the window's edges.
    const PADDING: f64 = 5.0;
    const DROPDOWN: Size = Size::new(100.0, 20.0);

    #[derive(Clone, Copy)]
    enum Opened {
        FromTheStart,
        ByAClick,
    }

    /// A window with one dropdown of three 30-unit items, its top-left corner at `at` in
    /// layout units, under window scale `scale` and OS scale `os_scale`.
    struct Scene {
        harness: HeadlessHarness,
        scale: f64,
        window: Size,
        at: RwSignal<Point>,
        dropdown: ViewId,
        items: Rc<RefCell<Vec<ViewId>>>,
    }

    impl Scene {
        fn new(scale: f64, os_scale: f64, at: Point, opened: Opened) -> Self {
            let root = TestRoot::new();
            let at = RwSignal::new(at);
            let items = Rc::new(RefCell::new(Vec::<ViewId>::new()));
            let item_ids = items.clone();
            let dropdown = Dropdown::custom(
                0,
                |item| Empty::new().debug_name(format!("main {item}")).into_any(),
                0..3,
                move |_| {
                    let item = Empty::new().style(|s| s.width_full().height(30.0));
                    item_ids.borrow_mut().push(item.view_id());
                    item.into_any()
                },
            );
            let dropdown = match opened {
                Opened::FromTheStart => dropdown.show_list(|| true),
                Opened::ByAClick => dropdown,
            }
            .style(move |s| {
                let at = at.get();
                s.absolute()
                    .inset_left(at.x)
                    .inset_top(at.y)
                    .size(DROPDOWN.width, DROPDOWN.height)
            });
            let dropdown_id = dropdown.view_id();
            let view = Stack::new().children(dropdown).style(|s| s.size_full());
            let mut harness =
                HeadlessHarness::new_with_size(root, view, WINDOW.width, WINDOW.height);
            harness.set_scale(os_scale);
            crate::action::set_window_scale(scale);
            harness.rebuild();
            if let Opened::ByAClick = opened {
                let centre = dropdown_id.get_visual_rect().center();
                harness.click(centre.x, centre.y);
                harness.rebuild();
            }
            Self {
                harness,
                scale,
                window: WINDOW,
                at,
                dropdown: dropdown_id,
                items,
            }
        }

        /// Resizes the window to the size it already has, which still sends `WindowResized`.
        fn resize(&mut self) {
            self.resize_to(self.window);
        }

        fn resize_to(&mut self, window: Size) {
            self.window = window;
            self.harness.set_size(window.width, window.height);
            self.harness.rebuild();
        }

        fn move_to(&mut self, at: Point) {
            self.at.set(at);
            self.harness.rebuild();
        }

        fn layout_size(&self) -> Size {
            self.window / self.scale
        }

        fn anchor(&self) -> Rect {
            self.dropdown.get_visual_rect()
        }

        /// The container the dropdown places: the list's scroll and its top margin.
        fn list(&self) -> Rect {
            let first_item = *self.items.borrow().first().expect("the list is open");
            std::iter::successors(Some(first_item), ViewId::parent)
                .find(|id| id.debug_name().contains("Dropdown List"))
                .and_then(|list| list.parent())
                .and_then(|scroll| scroll.parent())
                .expect("the list's container")
                .get_visual_rect_no_clip()
        }

        #[track_caller]
        fn assert_list_inside_the_padding(&self, when: &str) {
            let inside = Rect::from_origin_size((0.0, 0.0), self.layout_size()).inset(-PADDING);
            let list = self.list();
            assert!(
                inside.contains(list.origin()) && list.x1 <= inside.x1 && list.y1 <= inside.y1,
                "{when}, window scale {}: the list {list:?} lies within {inside:?}",
                self.scale
            );
        }

        #[track_caller]
        fn assert_list_at_its_anchor(&self, when: &str) {
            let anchor = self.anchor();
            assert_eq!(
                self.list().origin(),
                Point::new(anchor.x0, anchor.y1),
                "{when}, window scale {}: the list sits at its anchor {anchor:?}",
                self.scale
            );
        }
    }

    /// 10 layout units from the right and bottom edges of a window at window scale `scale`.
    fn near_the_corner(scale: f64) -> Point {
        let layout = WINDOW / scale;
        Point::new(
            layout.width - DROPDOWN.width - 10.0,
            layout.height - DROPDOWN.height - 10.0,
        )
    }

    const AWAY_FROM_THE_EDGES: Point = Point::new(50.0, 50.0);

    #[test]
    fn at_window_scale_1_2_a_resized_list_stays_inside_the_padding() {
        let mut scene = Scene::new(1.2, 1.0, near_the_corner(1.2), Opened::ByAClick);
        scene.resize();
        scene.assert_list_inside_the_padding("after a resize");
    }

    #[test]
    fn at_window_scale_0_8_a_list_that_fits_stays_at_its_anchor_after_a_resize() {
        // Fits within 500 x 375 layout units, but not within the window's 400 x 300.
        let mut scene = Scene::new(0.8, 1.0, Point::new(320.0, 230.0), Opened::ByAClick);
        scene.resize();
        scene.assert_list_at_its_anchor("after a resize");
    }

    #[test]
    fn a_list_open_from_the_start_opens_at_its_anchor() {
        let scene = Scene::new(1.0, 1.0, AWAY_FROM_THE_EDGES, Opened::FromTheStart);
        scene.assert_list_at_its_anchor("open from the start");
    }

    #[test]
    fn a_harness_with_a_list_open_from_the_start_settles() {
        let mut scene = Scene::new(1.0, 1.0, AWAY_FROM_THE_EDGES, Opened::FromTheStart);
        scene.harness.settle().expect("the harness settles");
        scene.assert_list_at_its_anchor("after a settle");
        assert!(
            crate::app::APP_UPDATE_EVENTS.with_borrow(Vec::is_empty),
            "the app took the list's focus request"
        );
    }

    #[test]
    fn a_list_opened_by_a_click_opens_at_its_anchor() {
        let mut scene = Scene::new(1.0, 1.0, AWAY_FROM_THE_EDGES, Opened::ByAClick);
        scene.assert_list_at_its_anchor("opened by a click");
        scene.resize();
        scene.assert_list_at_its_anchor("after a resize");
    }

    #[test]
    fn a_list_opened_near_the_corner_stays_inside_the_padding() {
        let mut scene = Scene::new(1.0, 1.0, near_the_corner(1.0), Opened::ByAClick);
        scene.assert_list_inside_the_padding("opened");
        scene.resize();
        scene.assert_list_inside_the_padding("after a resize");
    }

    #[test]
    fn a_window_shrunk_under_an_open_list_keeps_it_inside_the_padding() {
        let mut scene = Scene::new(1.0, 1.0, Point::new(250.0, 150.0), Opened::ByAClick);
        scene.assert_list_at_its_anchor("opened");
        scene.resize_to(Size::new(300.0, 200.0));
        scene.assert_list_inside_the_padding("after the window shrinks to 300 x 200");
    }

    #[test]
    fn an_open_list_follows_its_dropdown() {
        let mut scene = Scene::new(1.0, 1.0, AWAY_FROM_THE_EDGES, Opened::ByAClick);
        scene.move_to(Point::new(80.0, 120.0));
        scene.assert_list_at_its_anchor("after the dropdown moves to (80, 120)");
        scene.move_to(near_the_corner(1.0));
        scene.assert_list_inside_the_padding("after the dropdown moves near the corner");
    }

    #[test]
    fn an_os_scale_places_the_list_as_scale_1_does() {
        let placed = |os_scale| {
            let mut scene = Scene::new(1.0, os_scale, near_the_corner(1.0), Opened::ByAClick);
            scene.resize();
            (scene.list(), scene.anchor())
        };
        assert_eq!(
            placed(2.0),
            placed(1.0),
            "(list, anchor) at OS scale 2 and 1"
        );
    }

    /// How a test closes an open list.
    #[derive(Clone, Copy, Debug)]
    enum Close {
        ItemClick,
        Enter,
        ShowListFalse,
        ClickOutside,
    }

    /// A focusable view `elsewhere` beside a dropdown whose list shows while `show`. The
    /// trigger is focused, the list opened, and focus asked for on its first item.
    struct Focused {
        harness: HeadlessHarness,
        trigger: ViewId,
        elsewhere: ViewId,
        items: Rc<RefCell<Vec<ViewId>>>,
        show: RwSignal<bool>,
    }

    impl Focused {
        fn open() -> Self {
            let root = TestRoot::new();
            let show = RwSignal::new(false);
            let items = Rc::new(RefCell::new(Vec::<ViewId>::new()));
            let item_ids = items.clone();
            let dropdown = Dropdown::custom(
                0,
                |item| Empty::new().debug_name(format!("main {item}")).into_any(),
                0..3,
                move |_| {
                    let item = Empty::new().style(|s| s.width_full().height(30.0));
                    item_ids.borrow_mut().push(item.view_id());
                    item.into_any()
                },
            )
            .show_list(move || show.get())
            .style(|s| s.size(DROPDOWN.width, DROPDOWN.height));
            let trigger = dropdown.view_id();
            let elsewhere = Empty::new().style(|s| s.size(20.0, 20.0).focusable());
            let elsewhere_id = elsewhere.view_id();
            let view = Stack::new()
                .children((dropdown, elsewhere))
                .style(|s| s.size_full().flex_row().gap(150.0));
            let mut harness =
                HeadlessHarness::new_with_size(root, view, WINDOW.width, WINDOW.height);
            harness.rebuild();
            trigger.request_focus();
            harness.rebuild();
            assert!(harness.is_focused(trigger), "the trigger is focused");
            show.set(true);
            harness.rebuild();
            let first = *items.borrow().first().expect("the list is open");
            first.request_focus();
            harness.rebuild();
            let focused_in_list =
                std::iter::successors(Some(first), ViewId::parent).any(|id| harness.is_focused(id));
            assert!(focused_in_list, "the list holds focus");
            Self {
                harness,
                trigger,
                elsewhere: elsewhere_id,
                items,
                show,
            }
        }

        fn click(&mut self, id: ViewId) {
            let centre = id.get_visual_rect().center();
            self.harness.click(centre.x, centre.y);
            self.harness.rebuild();
        }

        fn close(&mut self, close: Close) {
            use ui_events::keyboard::{Code, Key, Modifiers, NamedKey};
            let items = self.items.borrow().clone();
            match close {
                Close::ItemClick => self.click(items[1]),
                Close::Enter => {
                    self.harness.key_press(
                        Key::Named(NamedKey::Enter),
                        Code::Enter,
                        Modifiers::empty(),
                    );
                    self.harness.rebuild();
                }
                Close::ShowListFalse => {
                    self.show.set(false);
                    self.harness.rebuild();
                }
                Close::ClickOutside => self.click(self.elsewhere),
            }
            assert!(
                items.iter().all(|item| !item.is_valid()),
                "{close:?} closes the list"
            );
        }
    }

    #[track_caller]
    fn assert_trigger_focused_after(close: Close) {
        let mut scene = Focused::open();
        scene.close(close);
        assert!(
            scene.harness.is_focused(scene.trigger),
            "after {close:?}, the trigger has focus"
        );
    }

    #[test]
    fn an_item_click_returns_focus_to_the_trigger() {
        assert_trigger_focused_after(Close::ItemClick);
    }

    #[test]
    fn enter_on_the_list_returns_focus_to_the_trigger() {
        assert_trigger_focused_after(Close::Enter);
    }

    #[test]
    fn show_list_false_returns_focus_to_the_trigger() {
        assert_trigger_focused_after(Close::ShowListFalse);
    }

    #[test]
    fn a_click_outside_the_list_leaves_focus_where_the_click_put_it() {
        let mut scene = Focused::open();
        scene.close(Close::ClickOutside);
        assert!(
            scene.harness.is_focused(scene.elsewhere),
            "the clicked view has focus"
        );
    }
}
