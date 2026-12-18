#![deny(missing_docs)]

//! # Decorator
//!
//! The decorator trait is the primary interface for extending the appearance and functionality of ['View']s.

use floem_reactive::{Effect, SignalUpdate, UpdaterEffect};
use std::rc::Rc;
use ui_events::keyboard::{Key, KeyboardEvent, Modifiers};

use crate::{
    ViewId,
    action::{set_window_scale, set_window_title},
    animate::Animation,
    context::EventCallbackConfig,
    event::{EventCx, EventPropagation, listener},
    platform::menu::Menu,
    style::{Style, StyleClass},
    view::{HasViewId, IntoView, ViewRef},
};

/// A trait that extends the appearance and functionality of Views through styling and event handling.
///
/// This trait is automatically implemented for all [`IntoView`] types via a blanket implementation.
/// Each decorator converts its receiver with [`IntoView::into_intermediate`] where it is called,
/// applies to its id, and returns that [`Intermediate`](IntoView::Intermediate): a [`View`](crate::View) is
/// decorated as it is and keeps its type, so its own methods chain after a decorator, and a
/// string or number becomes a [`Label`](crate::views::Label).
pub trait Decorators: IntoView {
    /// Alter the style of the view.
    ///
    /// Ensure that if you are using signals inside of the style that you track them at the top level
    ///
    /// The Floem style system provides comprehensive styling capabilities including:
    ///
    /// ## Layout & Sizing
    /// - **Flexbox & Grid**: Full CSS-style layout with `flex()`, `grid()`, alignment, and gap controls
    /// - **Dimensions**: Width, height, min/max sizes with pixels, percentages, or auto sizing
    /// - **Spacing**: Padding, margins with individual side control or shorthand methods
    /// - **Positioning**: Absolute positioning with inset controls
    ///
    /// ## Visual Styling
    /// - **Colors & Brushes**: Solid colors, gradients, and custom brushes for backgrounds and text
    /// - **Borders**: Individual border styling per side with colors, widths, and radius
    /// - **Shadows**: Box shadows with blur, spread, offset, and color customization
    /// - **Typography**: Font family, size, weight, style, and line height control
    ///
    /// ## Interactive States
    /// - **Pseudo-states**: Styling for hover, focus, active, disabled, and selected states
    /// - **Dark Mode**: Automatic dark mode styling support
    /// - **Responsive Design**: Breakpoint-based styling for different screen sizes
    ///
    /// ## Advanced Features
    /// - **Animations**: Smooth transitions between style changes with easing functions
    /// - **Custom Properties**: Define and use custom style properties for specialized views
    /// - **Style Classes**: Reusable style definitions that can be applied across views
    /// - **Conditional Styling**: Apply styles based on conditions using `apply_if()` and `apply_opt()`
    /// - **Transform**: Scale, translate, and rotate transformations
    ///
    /// ## Style Application
    /// Styles are reactive and will automatically update when dependencies change.
    /// Subsequent calls to `style` will overwrite previous ones.
    /// ```rust
    /// # use floem::ParentView;
    /// # use floem::{peniko::color::palette, View, views::{Decorators, Label, Stack}};
    /// fn view() -> impl View {
    ///     Label::new("Hello")
    ///         .style(|s| s.font_size(20.0).color(palette::css::RED))
    /// }
    ///
    /// fn other() -> impl View {
    ///     Stack::new().children((
    ///         view(), // will be red and size 20
    ///         // will be green and default size due to the previous style being overwritten
    ///         view().style(|s| s.color(palette::css::GREEN)),
    ///     ))
    /// }
    /// ```
    #[cfg_attr(debug_assertions, track_caller)]
    fn style(self, style: impl Fn(Style) -> Style + 'static) -> Self::Intermediate {
        let view = self.into_intermediate();
        let view_id = view.view_id();
        let state = view_id.state();

        let offset = state.borrow_mut().style.next_offset();
        let style = UpdaterEffect::new(
            move || style(Style::new()),
            move |style| {
                view_id.update_style(offset, style);
            },
        );
        state.borrow_mut().style.push(style);

        view
    }

    /// Fill `view_ref` with this view's id. It is cleared when the view is removed or
    /// disposed, if it still holds this view's id.
    ///
    /// See [`ViewRef`].
    fn view_ref(self, view_ref: ViewRef) -> Self::Intermediate {
        let view = self.into_intermediate();
        let view_id = view.view_id();
        view_ref.set(view_id);
        view_id.add_cleanup_listener(Rc::new(move || view_ref.clear(view_id)));
        view
    }

    /// Add a debug name to the view that will be shown in the inspector.
    ///
    /// This can be called multiple times and each name will be shown in the inspector with the most recent name showing first.
    fn debug_name(self, name: impl Into<String>) -> Self::Intermediate {
        let view = self.into_intermediate();
        let view_id = view.view_id();
        let state = view_id.state();
        state.borrow_mut().debug_name.push(name.into());
        view
    }

    /// Conditionally add a debug name to the view that will be shown in the inspector.
    ///
    /// # Reactivity
    /// Both the `apply` and `name` functions are reactive.
    #[cfg_attr(debug_assertions, track_caller)]
    fn debug_name_if<S: Into<String>>(
        self,
        apply: impl Fn() -> bool + 'static,
        name: impl Fn() -> S + 'static,
    ) -> Self::Intermediate {
        let view = self.into_intermediate();
        let view_id = view.view_id();
        Effect::new(move |_| {
            let apply = apply();
            let state = view_id.state();
            if apply {
                state.borrow_mut().debug_name.push(name().into());
            } else {
                state
                    .borrow_mut()
                    .debug_name
                    .retain_mut(|n| n != &name().into());
            }
        });

        view
    }

    /// The visual style to apply when the view is being dragged
    #[cfg_attr(debug_assertions, track_caller)]
    fn dragging_style(self, style: impl Fn(Style) -> Style + 'static) -> Self::Intermediate {
        let view = self.into_intermediate();
        let view_id = view.view_id();
        Effect::new(move |_| {
            let style = style(Style::new());
            {
                let state = view_id.state();
                state.borrow_mut().dragging_style = Some(style);
            }
            view_id.request_style(crate::style::recalc::StyleReason::full_recalc());
        });
        view
    }

    /// Add a style class to the view
    fn class<C: StyleClass>(self, _class: C) -> Self::Intermediate {
        let view = self.into_intermediate();
        view.view_id().add_class(C::class_ref());
        view
    }

    /// Conditionally add a style class to the view
    #[cfg_attr(debug_assertions, track_caller)]
    fn class_if<C: StyleClass>(
        self,
        apply: impl Fn() -> bool + 'static,
        _class: C,
    ) -> Self::Intermediate {
        let view = self.into_intermediate();
        let id = view.view_id();
        Effect::new(move |_| {
            let apply = apply();
            if apply {
                id.add_class(C::class_ref());
            } else {
                ViewId::remove_class(&id, C::class_ref());
            }
        });
        view
    }

    /// Remove a style class from the view
    fn remove_class<C: StyleClass>(self, _class: C) -> Self::Intermediate {
        let view = self.into_intermediate();
        view.view_id().remove_class(C::class_ref());
        view
    }

    /// Allows the element to be navigated to with the keyboard. Similar to setting tabindex="0" in html.
    #[deprecated(
        since = "0.3.0",
        note = "Set this property using `Style::keyboard_navigable` instead"
    )]
    #[cfg_attr(debug_assertions, track_caller)]
    fn keyboard_navigable(self) -> Self::Intermediate {
        self.style(|s| s.keyboard_navigable())
    }

    /// Dynamically controls whether the default view behavior for an event should be disabled.
    /// When disable is true, children will still see the event, but the view event function will not be called nor
    /// the event listeners on the view.
    ///
    /// # Reactivity
    /// This function is reactive and will re-run the disable function automatically in response to changes in signals
    #[cfg_attr(debug_assertions, track_caller)]
    fn disable_default_event<L: listener::EventListenerTrait>(
        self,
        disable: impl Fn() -> (L, bool) + 'static,
    ) -> Self::Intermediate {
        let view = self.into_intermediate();
        let id = view.view_id();
        Effect::new(move |_| {
            let (_event, disable) = disable();
            if disable {
                id.disable_default_event(L::listener_key());
            } else {
                id.remove_disable_default_event(L::listener_key());
            }
        });
        view
    }

    /// Mark the current view as draggable with default configuration.
    ///
    /// Uses default threshold of 3.0 pixels, 300ms animation, and linear easing.
    fn draggable(self) -> Self::Intermediate {
        self.draggable_with_config(crate::event::DragConfig::default)
    }

    /// Mark the current view as draggable with custom configuration.
    ///
    /// # Example
    /// ```rust
    /// # use floem::prelude::*;
    /// use floem::event::DragConfig;
    /// use std::time::Duration;
    ///
    /// let _view = Empty::new().draggable_with_config(|| {
    ///     DragConfig::default()
    ///         .with_threshold(5.0)
    ///         .with_animation_duration(Duration::from_millis(400))
    /// });
    /// ```
    fn draggable_with_config(
        self,
        config: impl Fn() -> crate::event::DragConfig + 'static,
    ) -> Self::Intermediate {
        self.on_event_stop(listener::PointerDown, |cx, pbe| {
            if let Some(pointer_id) = pbe.pointer.pointer_id
                && pointer_id.is_primary_pointer()
            {
                cx.request_pointer_capture(pointer_id);
            }
        })
        .on_event_stop(listener::GainedPointerCapture, move |cx, dt| {
            cx.start_drag(*dt, config(), true);
        })
    }

    /// Mark the view as disabled
    ///
    /// # Reactivity
    /// The `disabled_fn` is reactive.
    #[deprecated(since = "0.3.0", note = "use `Style::set_disabled` directly instead")]
    #[cfg_attr(debug_assertions, track_caller)]
    fn disabled(self, disabled_fn: impl Fn() -> bool + 'static) -> Self::Intermediate {
        self.style(move |s| s.set_disabled(disabled_fn()))
    }

    /// Add an event handler for the given `EventListener` with custom phase configuration.
    fn on_event_with_config<L: listener::EventListenerTrait>(
        self,
        listener: L,
        config: EventCallbackConfig,
        mut action: impl FnMut(&mut EventCx, &L::EventData) -> EventPropagation + 'static,
    ) -> Self::Intermediate
    where
        L::EventData: Sized,
    {
        let _ = listener;
        let view = self.into_intermediate();
        let id = view.view_id();
        id.add_event_listener(
            L::listener_key(),
            Box::new(move |cx| {
                let event = std::mem::replace(&mut cx.event, crate::event::Event::Extracted);
                let result = if let Some(extracted) = L::extract(&event) {
                    action(cx, extracted)
                } else {
                    EventPropagation::Continue
                };
                cx.event = event;
                result
            }),
            config,
        );
        view
    }

    /// Add an event handler for the given `EventListener`. This event will be handled with
    /// the given handler and the event will continue propagating.
    fn on_event_cont_with_config<L: listener::EventListenerTrait>(
        self,
        listener: L,
        config: EventCallbackConfig,
        mut action: impl FnMut(&mut EventCx, &L::EventData) + 'static,
    ) -> Self::Intermediate
    where
        L::EventData: Clone,
    {
        self.on_event_with_config(listener, config, move |e, data| {
            action(e, data);
            EventPropagation::Continue
        })
    }

    /// Add an event handler for the given `EventListener`. This event will be handled with
    /// the given handler and the event will stop propagating.
    fn on_event_stop_with_config<L: listener::EventListenerTrait>(
        self,
        listener: L,
        config: EventCallbackConfig,
        mut action: impl FnMut(&mut EventCx, &L::EventData) + 'static,
    ) -> Self::Intermediate
    where
        L::EventData: Clone,
    {
        self.on_event_with_config(listener, config, move |e, data| {
            action(e, data);
            EventPropagation::Stop
        })
    }

    // Update existing functions to use the config versions

    /// Add an event handler for the given `EventListener`.
    fn on_event<L: listener::EventListenerTrait>(
        self,
        listener: L,
        action: impl FnMut(&mut EventCx, &L::EventData) -> EventPropagation + 'static,
    ) -> Self::Intermediate
    where
        L::EventData: Sized,
    {
        self.on_event_with_config(listener, EventCallbackConfig::default(), action)
    }

    /// Add an event handler for the given `EventListener`. This event will be handled with
    /// the given handler and the event will continue propagating.
    fn on_event_cont<L: listener::EventListenerTrait>(
        self,
        listener: L,
        action: impl FnMut(&mut EventCx, &L::EventData) + 'static,
    ) -> Self::Intermediate
    where
        L::EventData: Clone,
    {
        self.on_event_cont_with_config(listener, EventCallbackConfig::default(), action)
    }

    /// Add an event handler for the given `EventListener`. This event will be handled with
    /// the given handler and the event will stop propagating.
    fn on_event_stop<L: listener::EventListenerTrait>(
        self,
        listener: L,
        action: impl FnMut(&mut EventCx, &L::EventData) + 'static,
    ) -> Self::Intermediate
    where
        L::EventData: Clone,
    {
        self.on_event_stop_with_config(listener, EventCallbackConfig::default(), action)
    }

    /// Add a handler for pressing down a specific key.
    #[deprecated(
        since = "0.3.0",
        note = "Use `on_event(listener::KeyDown, ...)` instead."
    )]
    fn on_key_down(
        self,
        key: Key,
        cmp: impl Fn(Modifiers) -> bool + 'static,
        mut action: impl FnMut(&mut EventCx, &KeyboardEvent) + 'static,
    ) -> Self::Intermediate {
        self.on_event(listener::KeyDown, move |cx, kb_event| {
            if kb_event.key == key && cmp(kb_event.modifiers) {
                action(cx, kb_event);
                return EventPropagation::Stop;
            }
            EventPropagation::Continue
        })
    }

    /// Add a handler for a specific key being released.
    #[deprecated(
        since = "0.3.0",
        note = "Use `on_event(listener::KeyUp, ...)` instead."
    )]
    fn on_key_up(
        self,
        key: Key,
        cmp: impl Fn(Modifiers) -> bool + 'static,
        mut action: impl FnMut(&mut EventCx, &KeyboardEvent) + 'static,
    ) -> Self::Intermediate {
        self.on_event(listener::KeyUp, move |e, kb_event| {
            if kb_event.key == key && cmp(kb_event.modifiers) {
                action(e, kb_event);
                return EventPropagation::Stop;
            }
            EventPropagation::Continue
        })
    }

    /// Add an event handler for `EventListener::Click`.
    #[deprecated(
        since = "0.3.0",
        note = "Use `on_event(Click, |cx, _event| { ... })` instead. The new API provides direct access to typed event data."
    )]
    fn on_click(
        self,
        mut action: impl FnMut(&mut EventCx) -> EventPropagation + 'static,
    ) -> Self::Intermediate {
        self.on_event(listener::Click, move |cx, _event| action(cx))
    }

    /// Add an event handler for `EventListener::Click`. This event will be handled with
    /// the given handler and the event will continue propagating.
    #[deprecated(
        since = "0.3.0",
        note = "Use `on_event_cont(Click, |cx, _event| { ... })` instead. The new API provides direct access to typed event data."
    )]
    fn on_click_cont(self, mut action: impl FnMut(&mut EventCx) + 'static) -> Self::Intermediate {
        self.on_event_cont(listener::Click, move |cx, _event| action(cx))
    }

    /// Add an event handler for `EventListener::Click`. This event will be handled with
    /// the given handler and the event will stop propagating.
    #[deprecated(
        since = "0.3.0",
        note = "Use `on_event_stop(Click, |cx, _event| { ... })` instead. The new API provides direct access to typed event data."
    )]
    fn on_click_stop(self, mut action: impl FnMut(&mut EventCx) + 'static) -> Self::Intermediate {
        self.on_event_stop(listener::Click, move |cx, _event| action(cx))
    }

    /// Attach action executed on button click or Enter or Space Key.
    fn action(self, mut action: impl FnMut() + 'static) -> Self::Intermediate {
        self.on_event_stop(listener::Click, move |_cx, _event| action())
    }

    /// Add an event handler for `EventListener::DoubleClick`
    #[deprecated(
        since = "0.3.0",
        note = "Use `on_event(DoubleClick, |cx, _event| { ... })` instead. The new API provides direct access to typed event data."
    )]
    fn on_double_click(
        self,
        mut action: impl FnMut(&mut EventCx) -> EventPropagation + 'static,
    ) -> Self::Intermediate {
        self.on_event(listener::DoubleClick, move |cx, _event| action(cx))
    }

    /// Add an event handler for `EventListener::DoubleClick`. This event will be handled with
    /// the given handler and the event will continue propagating.
    #[deprecated(
        since = "0.3.0",
        note = "Use `on_event_cont(DoubleClick, |cx, _event| { ... })` instead. The new API provides direct access to typed event data."
    )]
    fn on_double_click_cont(
        self,
        mut action: impl FnMut(&mut EventCx) + 'static,
    ) -> Self::Intermediate {
        self.on_event_cont(listener::DoubleClick, move |cx, _event| action(cx))
    }

    /// Add an event handler for `EventListener::DoubleClick`. This event will be handled with
    /// the given handler and the event will stop propagating.
    #[deprecated(
        since = "0.3.0",
        note = "Use `on_event_stop(DoubleClick, |cx, _event| { ... })` instead. The new API provides direct access to typed event data."
    )]
    fn on_double_click_stop(
        self,
        mut action: impl FnMut(&mut EventCx) + 'static,
    ) -> Self::Intermediate {
        self.on_event_stop(listener::DoubleClick, move |cx, _event| action(cx))
    }

    /// Add an event handler for `EventListener::SecondaryClick`. This is most often the "Right" click.
    #[deprecated(
        since = "0.3.0",
        note = "Use `on_event(SecondaryClick, |cx, _event| { ... })` instead. The new API provides direct access to typed event data."
    )]
    fn on_secondary_click(
        self,
        mut action: impl FnMut(&mut EventCx) -> EventPropagation + 'static,
    ) -> Self::Intermediate {
        self.on_event(listener::SecondaryClick, move |cx, _event| action(cx))
    }

    /// Add an event handler for `EventListener::SecondaryClick`. This is most often the "Right" click.
    /// This event will be handled with the given handler and the event will continue propagating.
    #[deprecated(
        since = "0.3.0",
        note = "Use `on_event_cont(SecondaryClick, |cx, _event| { ... })` instead. The new API provides direct access to typed event data."
    )]
    fn on_secondary_click_cont(
        self,
        mut action: impl FnMut(&mut EventCx) + 'static,
    ) -> Self::Intermediate {
        self.on_event_cont(listener::SecondaryClick, move |cx, _event| action(cx))
    }

    /// Add an event handler for `EventListener::SecondaryClick`. This is most often the "Right" click.
    /// This event will be handled with the given handler and the event will stop propagating.
    #[deprecated(
        since = "0.3.0",
        note = "Use `on_event_stop(SecondaryClick, |cx, _event| { ... })` instead. The new API provides direct access to typed event data."
    )]
    fn on_secondary_click_stop(
        self,
        mut action: impl FnMut(&mut EventCx) + 'static,
    ) -> Self::Intermediate {
        self.on_event_stop(listener::SecondaryClick, move |cx, _event| action(cx))
    }

    /// Sets this view's node in the window's semantics tree.
    ///
    /// `semantics` runs on every build of the tree, after the generic fill and
    /// [`View::semantics`](crate::View::semantics), and after the modifiers applied before it. Its
    /// children are set by floem.
    ///
    /// # Reactivity
    /// A [`TreeUpdates`](crate::accessibility::TreeUpdates) stream reruns `semantics` when a
    /// signal it reads changes, and sends the rebuilt node. [`tree_update`] runs it afresh on each
    /// call.
    ///
    /// [`tree_update`]: crate::accessibility::tree_update
    ///
    /// ```
    /// use floem::accesskit::Role;
    /// use floem::prelude::*;
    ///
    /// let progress = RwSignal::new(0.25);
    /// let bar = Empty::new().semantics(move |node| {
    ///     node.set_role(Role::ProgressIndicator);
    ///     node.set_numeric_value(progress.get());
    /// });
    /// ```
    fn semantics(self, semantics: impl Fn(&mut accesskit::Node) + 'static) -> Self::Intermediate {
        let view = self.into_intermediate();
        let id = view.view_id();
        id.state().borrow_mut().semantics.push(Rc::new(semantics));
        view
    }

    /// Sets the role of this view's node in the window's semantics tree.
    ///
    /// A [`semantics`](Self::semantics) modifier that sets the role.
    fn accessible_role(self, role: accesskit::Role) -> Self::Intermediate {
        self.semantics(move |node| node.set_role(role))
    }

    /// Sets the label of this view's node in the window's semantics tree, whatever its role.
    ///
    /// A [`semantics`](Self::semantics) modifier that sets the label.
    fn accessible_label(self, label: impl Into<String>) -> Self::Intermediate {
        let label: String = label.into();
        self.semantics(move |node| node.set_label(label.clone()))
    }

    /// Adds an action that runs once when the view is removed from the view tree.
    ///
    /// For a view a `ParentView` call removes, it runs before the scope the call built the view
    /// in is disposed, so signals made in that scope can still be read. A view's actions run
    /// after those of the views under it.
    ///
    /// # Reactivity
    /// The action runs untracked: what it reads subscribes nothing, and it does not rerun on
    /// signal changes.
    fn on_cleanup(self, action: impl Fn() + 'static) -> Self::Intermediate {
        let view = self.into_intermediate();
        let id = view.view_id();
        let state = id.state();
        state.borrow_mut().add_cleanup_listener(Rc::new(action));
        view
    }

    /// Add an animation to the view.
    ///
    /// You can add more than one animation to a view and all of them can be active at the same time.
    ///
    /// See the [`Animation`] struct for more information on how to create animations.
    ///
    /// # Reactivity
    /// The animation function will be updated in response to signal changes in the function. The behavior is the same as the [`Decorators::style`] method.
    #[cfg_attr(debug_assertions, track_caller)]
    fn animation(self, animation: impl Fn(Animation) -> Animation + 'static) -> Self::Intermediate {
        let view = self.into_intermediate();
        let view_id = view.view_id();
        let state = view_id.state();

        let offset = state.borrow_mut().animations.next_offset();
        let mut initial_animation = UpdaterEffect::new(
            move || animation(Animation::new()),
            move |animation| {
                view_id.update_animation(offset, animation);
            },
        );
        for effect_state in &initial_animation.effect_states {
            effect_state.update(|stack| stack.push((view_id, offset)));
        }

        initial_animation.anchor_start(view_id.now());
        state.borrow_mut().animations.push(initial_animation);

        view
    }

    /// Clear the focus from the window.
    ///
    /// # Reactivity
    /// The when function is reactive and will rereun in response to any signal changes in the function.
    #[cfg_attr(debug_assertions, track_caller)]
    fn clear_focus(self, when: impl Fn() + 'static) -> Self::Intermediate {
        let view = self.into_intermediate();
        let id = view.view_id();
        Effect::new(move |_| {
            when();
            ViewId::clear_focus(&id);
        });
        view
    }

    /// Request that this view gets the focus for the window.
    ///
    /// # Reactivity
    /// The when function is reactive and will rereun in response to any signal changes in the function.
    #[cfg_attr(debug_assertions, track_caller)]
    fn request_focus(self, when: impl Fn() + 'static) -> Self::Intermediate {
        let view = self.into_intermediate();
        let id = view.view_id();
        Effect::new(move |_| {
            when();
            ViewId::request_focus(&id);
        });
        view
    }

    /// Set the window scale factor.
    ///
    /// This internally calls the [`crate::action::set_window_scale`] function.
    ///
    /// # Reactivity
    /// The scale function is reactive and will rereun in response to any signal changes in the function.
    #[cfg_attr(debug_assertions, track_caller)]
    fn window_scale(self, scale_fn: impl Fn() -> f64 + 'static) -> Self::Intermediate {
        let view = self.into_intermediate();
        Effect::new(move |_| {
            let window_scale = scale_fn();
            set_window_scale(window_scale);
        });
        view
    }

    /// Set the window title.
    ///
    /// This internally calls the [`crate::action::set_window_title`] function.
    ///
    /// # Reactivity
    /// The title function is reactive and will rereun in response to any signal changes in the function.
    #[cfg_attr(debug_assertions, track_caller)]
    fn window_title(self, title_fn: impl Fn() -> String + 'static) -> Self::Intermediate {
        let view = self.into_intermediate();
        Effect::new(move |_| {
            let window_title = title_fn();
            set_window_title(window_title);
        });
        view
    }

    /// Set the system window menu
    ///
    /// This internally calls the [`crate::action::set_window_menu`] function.
    ///
    /// Platform support:
    /// - Windows: No
    /// - macOS: Yes (not currently implemented)
    /// - Linux: No
    /// - wasm32: No
    ///
    /// # Reactivity
    /// The menu function is reactive and will rereun in response to any signal changes in the function.
    #[cfg(not(target_arch = "wasm32"))]
    #[cfg_attr(debug_assertions, track_caller)]
    fn window_menu(self, menu_fn: impl Fn() -> Menu + 'static) -> Self::Intermediate {
        let view = self.into_intermediate();
        Effect::new(move |_| {
            let menu = menu_fn();
            crate::action::set_window_menu(menu);
        });
        view
    }

    /// Adds a secondary-click context menu to the view, which opens at the mouse position.
    ///
    /// A secondary click on the view or any of its descendants opens it, unless a nearer
    /// enabled view on the way has its own context menu. Only `prevent_default` on the click
    /// stops it.
    ///
    /// # Reactivity
    /// The menu function is not reactive and will not rerun automatically in response to signal changes while the menu is showing and will only update the menu items each time that it is created
    fn context_menu(self, menu: impl Fn() -> Menu + 'static) -> Self::Intermediate {
        let view = self.into_intermediate();
        let id = view.view_id();
        id.update_context_menu(menu);
        view
    }

    /// Adds a primary-click context menu, which opens below the view.
    ///
    /// A click on the view or any of its descendants opens it, unless a nearer enabled view on
    /// the way has its own popout menu. Only `prevent_default` on the click stops it.
    ///
    /// # Reactivity
    /// The menu function is not reactive and will not rerun automatically in response to signal changes while the menu is showing and will only update the menu items each time that it is created
    fn popout_menu(self, menu: impl Fn() -> Menu + 'static) -> Self::Intermediate {
        let view = self.into_intermediate();
        let id = view.view_id();
        id.update_popout_menu(menu);
        view
    }
}

/// Blanket implementation for all [`IntoView`] types.
impl<T: IntoView> Decorators for T {}
