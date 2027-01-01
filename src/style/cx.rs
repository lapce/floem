//! Style context for computing view styles.
//!
//! This module contains the context types used during the style phase:
//! - [`StyleCx`] - Context for computing and propagating styles through the view tree
//! - [`InteractionState`] - Captures current user interaction state for style resolution
//! - [`StyleRecalcChange`] - Graduated change tracking for optimized style propagation

use floem_reactive::Scope;
use smallvec::SmallVec;
use understory_box_tree::NodeFlags;

use crate::{
    ElementId,
    animate::{AnimStateKind, RepeatMode},
    event::clear_hit_test_cache,
    inspector::CaptureState,
    platform::Instant,
    style::{
        StyleClassRef,
        recalc::{StyleReason, StyleReasonFlags},
        resolve_nested_maps,
    },
    view::ViewId,
    window::state::WindowState,
};

use floem_style::{ComputeInput, ComputedStyle, ResolveInput, compute_style, resolve_style};

use super::{InheritedInteractionCx, InteractionState, PropExtractor, Style, StyleProp};

pub struct StyleCx<'a> {
    pub window_state: &'a mut WindowState,

    pub(crate) current_view: ViewId,

    /// Inherited properties context from ancestors.
    /// Contains only properties marked as `inherited` (font-size, color, etc.).
    ///
    /// Built from parent's computed_style, this provides the inherited baseline that
    /// will be merged with this view's combined_style to produce computed_style.
    pub(crate) inherited: Style,

    /// Class definitions context from ancestors.
    /// Contains `.class(SomeClass, ...)` nested maps from ancestor views.
    ///
    /// Built from parent's combined_style, this provides class definitions that
    /// descendants can apply when computing their combined_style. Separate from
    /// inherited to allow independent propagation and caching.
    pub(crate) class_context: Style,

    /// The resolved style for this view (will become combined_style).
    /// Computed from base + selectors + classes during style resolution.
    ///
    /// This is an intermediate value set during style_view and represents only
    /// what this view explicitly defines, without inherited properties.
    pub(crate) direct: Style,

    pub(crate) now: Instant,

    view_interact_state: InteractionState,

    /// The reason this view was marked dirty. Available to `style_pass`
    /// implementations so views can make informed decisions about how much
    /// work to do.
    pub(crate) reason: StyleReason,

    /// Targeted sub-element invalidations. Populated when one or more specific
    /// `ElementId`s owned by this view need updating without a full view restyle.
    /// Empty means the full view is being restyled.
    ///
    /// `style_pass` implementations should walk this list and update only the
    /// affected elements when non-empty, skipping the full cascade for untouched
    /// sub-elements.
    pub(crate) targeted_elements: SmallVec<[(ElementId, StyleReason); 2]>,
}

impl<'a> StyleCx<'a> {
    pub(crate) fn new(
        window_state: &'a mut WindowState,
        view_id: ViewId,
        reason: StyleReason,
    ) -> Self {
        // Get the style parent: either custom style_cx_parent or DOM parent
        let style_parent = view_id
            .state()
            .borrow()
            .style_cx_parent
            .or_else(|| view_id.parent());

        // Initialize inherited and class contexts separately
        let (inherited, class_context) = if let Some(parent_id) = style_parent {
            let parent_state = parent_id.state();
            let parent_state = parent_state.borrow();

            let inherited_style = parent_state.style_cx.clone();
            let class_ctx = parent_state.class_cx.clone();

            (inherited_style, class_ctx)
        } else {
            (
                window_state.default_theme_inherited.clone(),
                window_state.default_theme.clone(),
            )
        };

        let view = view_id.view();
        let view_state = view_id.state();

        let mut reason_for_children = reason.for_children();
        if let Some(selectors) = reason_for_children.selectors {
            if selectors.has_responsive() {
                window_state.mark_descendants_with_responsive_selector_dirty(view_id);
                reason_for_children.selectors =
                    Some(selectors.difference(crate::style::StyleSelectors::RESPONSIVE));
            }

            if reason_for_children
                .selectors
                .is_some_and(|s| s.has(crate::style::StyleSelector::Disabled))
            {
                window_state.mark_descendants_with_selector_dirty(
                    view_id,
                    crate::style::StyleSelector::Disabled,
                );
                reason_for_children.selectors = reason_for_children
                    .selectors
                    .map(|s| s.set_selector(crate::style::StyleSelector::Disabled, false));
            }

            if reason_for_children.selectors.is_some_and(|s| s.is_empty()) {
                reason_for_children.selectors = None;
                reason_for_children.clear_flag(StyleReasonFlags::SELECTOR);
            }
        }
        if !reason_for_children.is_empty() {
            for child in view_id.children() {
                window_state.mark_style_dirty_with(child.element_id(), reason_for_children.clone());
            }
        }

        let targeted_elements = reason
            .targets
            .iter()
            .map(|(id, r)| (*id, r.clone()))
            .collect();

        // ─────────────────────────────────────────────────────────────────────
        // Phase 1: Clear dirty flags, update view style, propagate to children
        // ─────────────────────────────────────────────────────────────────────

        {
            if reason.flags.contains(StyleReasonFlags::VIEW_STYLE)
                && let Some(view_style) = view.borrow().view_style()
            {
                let mut vs = view_state.borrow_mut();
                let offset = vs.view_style_offset;
                vs.style.set(offset, view_style);
            }
        }

        // ─────────────────────────────────────────────────────────────────────
        // Phase 2: Build interaction state for selector matching
        // ─────────────────────────────────────────────────────────────────────
        let view_interact_state = Self::get_interact_state(window_state, view_id);
        let now = window_state.frame_start;

        Self {
            window_state,
            current_view: view_id,
            inherited,
            class_context,
            direct: Default::default(),
            now,
            view_interact_state,
            reason,
            targeted_elements,
        }
    }

    /// Compute styles for a view with graduated change propagation.
    ///
    /// The `change` parameter describes what kind of recalculation is needed,
    /// enabling optimizations like:
    /// - Skipping views that don't need recalc
    /// - Using the inherited-only fast path when only inherited props changed
    /// - Limiting recalc to immediate children vs entire subtrees
    ///
    /// See `StyleRecalcChange` for details on the propagation model.
    pub(crate) fn style_view(&mut self) {
        let view_id = self.current_view;
        let view = view_id.view();
        let view_state = view_id.state();
        let view_class = view.borrow().view_class();

        let (active_selectors, classes) = {
            let vs = view_state.borrow();
            let selectors = vs.has_style_selectors;

            // Build the full class list: view's classes + view type class
            let mut all_classes =
                Vec::with_capacity(vs.classes.len() + usize::from(view_class.is_some()));
            all_classes.extend(vs.classes.iter().copied());
            if let Some(vc) = view_class {
                all_classes.push(vc);
            }
            (selectors, all_classes)
        };

        if let Some(selectors) = self.reason.selectors {
            let intersection = active_selectors.map(|s| s.intersection(selectors));

            if intersection.is_some_and(|i| i.is_empty()) {
                self.reason.clear_flag(StyleReasonFlags::SELECTOR);
            }
        }

        if let Some(changed) = &self.reason.classes_changed
            && !changed.iter().any(|c| classes.contains(c))
        {
            self.reason
                .clear_flag(StyleReasonFlags::CLASS_CONTEXT_CHANGE);
        }

        if self.reason.is_empty() {
            return;
        }
        self.window_state.work.restyles += 1;

        // ─────────────────────────────────────────────────────────────────────
        // Phase 4: Resolve combined style
        // ─────────────────────────────────────────────────────────────────────
        let did_refresh_style =
            self.reason.needs_resolve_nested_maps() || self.reason.needs_animation();

        if self.reason.needs_resolve_nested_maps() {
            let mut vs = view_state.borrow_mut();
            let style_hash = vs.style_content_hash();
            let empty;
            let style = match vs.current_style() {
                Some(style) => style,
                None => {
                    empty = Style::new();
                    &empty
                }
            };
            let resolved = resolve_style(ResolveInput {
                style,
                classes: &classes,
                interaction: self.view_interact_state,
                inherited: &self.inherited,
                class_context: &self.class_context,
                screen_size_bp: self.window_state.screen_size_bp,
                cache: Some(&mut self.window_state.style_cache),
                style_hash: Some(style_hash),
            });
            self.view_interact_state = resolved.interaction;
            vs.combined_pre_animation_style = resolved.combined.clone();
            vs.combined_style = resolved.combined;
            vs.has_style_selectors = resolved.selectors;
            vs.has_structural_rules = resolved.structural;
            vs.post_compute_combined_interaction = resolved.flags;
        } else {
            // Fast path: nested-map resolution was skipped, so reapply the view-local
            // interaction state saved from the last combined-style computation.
            let cached = view_state.borrow().post_compute_combined_interaction;
            self.view_interact_state.is_hidden |= cached.hidden;
            self.view_interact_state.is_selected |= cached.selected;
            self.view_interact_state.is_disabled |= cached.disabled;
        }

        if self.reason.needs_animation() {
            let has_active_animation = view_state.borrow_mut().apply_animations(
                &mut self.view_interact_state,
                self.now,
                &self.inherited,
            );
            if has_active_animation {
                self.window_state
                    .schedule_style(view_id, StyleReason::animation());
            }
        }

        self.window_state
            .update_selector_interest(view_id, view_state.borrow().has_style_selectors);

        let old_interact_state = {
            let vs = view_state.borrow();
            vs.style_interaction_cx
        };

        let mut need_paint = false;
        // ─────────────────────────────────────────────────────────────────────
        // Phase 5: Compute final style and propagate contexts to children
        // ─────────────────────────────────────────────────────────────────────
        if did_refresh_style {
            let (old_inherited, old_class_context) = {
                let vs = view_state.borrow();
                self.direct = vs.combined_style.clone();
                (vs.style_cx.clone(), vs.class_cx.clone())
            };
            let ComputedStyle {
                computed: computed_style,
                inherited,
                class_context,
                inherited_changed,
                changed_classes,
            } = compute_style(ComputeInput {
                combined: &self.direct,
                inherited: std::mem::take(&mut self.inherited),
                class_context: std::mem::take(&mut self.class_context),
                previous_inherited: &old_inherited,
                previous_class_context: &old_class_context,
            });
            self.inherited = inherited;
            self.class_context = class_context;
            let class_context_changed = !changed_classes.is_empty();

            // ─────────────────────────────────────────────────────────────────────
            // Phase 5.5: Propagate changes to children if needed
            // ─────────────────────────────────────────────────────────────────────
            if inherited_changed || class_context_changed {
                for child in view_id.children() {
                    let element_id = child.element_id();
                    if inherited_changed {
                        self.window_state
                            .mark_style_dirty_with(element_id, StyleReason::inherited());
                    }
                    if class_context_changed {
                        // Any view can style a part of itself by one of the classes, or
                        // have a child with one, so none is left out.
                        let mut reason = StyleReason::empty();
                        reason.set_class_cx();
                        self.window_state.mark_style_dirty_with(element_id, reason);
                    }
                }
            }

            // ─────────────────────────────────────────────────────────────────────
            // Phase 6: Update window and view state.
            // ─────────────────────────────────────────────────────────────────────

            {
                let mut vs = view_state.borrow_mut();

                vs.style_cx = self.inherited.clone();
                vs.class_cx = self.class_context.clone();
                vs.computed_style = computed_style;

                vs.style_interaction_cx = InheritedInteractionCx {
                    disabled: self.view_interact_state.is_disabled,
                    selected: self.view_interact_state.is_selected,
                    hidden: self.view_interact_state.is_hidden,
                };
            }
        } else {
            let mut vs = view_state.borrow_mut();
            self.direct = vs.combined_style.clone();
            self.inherited = vs.style_cx.clone();
            self.class_context = vs.class_cx.clone();
            vs.style_interaction_cx = InheritedInteractionCx {
                disabled: self.view_interact_state.is_disabled,
                selected: self.view_interact_state.is_selected,
                hidden: self.view_interact_state.is_hidden,
            };
        }

        if self.reason.needs_property_extraction() {
            // ─────────────────────────────────────────────────────────────────────
            // Phase 7: Extract layout and transform properties
            // ─────────────────────────────────────────────────────────────────────
            // We read from the computed_style (which includes animated values) rather than
            // from the raw styles, so that animations affect layout and visual properties.
            let mut transitioning = false;
            {
                let mut vs = view_state.borrow_mut();

                // Clone the computed style to avoid borrow conflicts with the mutable
                // borrow needed for the extractors. This includes animated values.
                let computed = vs.computed_style.clone();

                // Layout properties (padding, margin, size, etc.)
                vs.layout_props
                    .read_explicit(&computed, &self.now, &mut transitioning);

                // View style properties (background, border, etc.)
                need_paint |=
                    vs.view_style_props
                        .read_explicit(&computed, &self.now, &mut transitioning);

                // Transform properties (translate, scale, rotation)
                let mut box_tree_changed = false;
                box_tree_changed |=
                    vs.view_transform_props
                        .read_explicit(&computed, &self.now, &mut transitioning);
                if box_tree_changed {
                    view_id.request_box_tree_update_for_view();
                }

                let old_cursor = vs.style_cursor;
                if old_cursor != computed.builtin().cursor() {
                    vs.style_cursor = computed.builtin().cursor();
                    self.window_state.needs_cursor_resolution = true;
                }
            }

            if transitioning {
                self.window_state
                    .schedule_style(view_id, StyleReason::transition());
            }
        }

        if old_interact_state.hidden != self.view_interact_state.is_hidden {
            for child in view_id.children() {
                self.window_state
                    .mark_style_dirty_with(child.element_id(), StyleReason::visibility());
            }
            view_id.request_layout();
        }
        if old_interact_state.selected != self.view_interact_state.is_selected
            && !self
                .reason
                .selectors
                .is_some_and(|s| s.has(super::StyleSelector::Selected))
        {
            self.window_state
                .mark_descendants_with_selector_dirty(view_id, super::StyleSelector::Selected);
        }
        if old_interact_state.disabled != self.view_interact_state.is_disabled
            && !self
                .reason
                .selectors
                .is_some_and(|s| s.has(super::StyleSelector::Disabled))
        {
            self.window_state
                .mark_descendants_with_selector_dirty(view_id, super::StyleSelector::Disabled);
        }

        CaptureState::capture_style(view_id, self, view_state.borrow().computed_style.clone());

        if did_refresh_style || self.reason.has_transition() || self.reason.has_visiblity() {
            // ─────────────────────────────────────────────────────────────────────
            // Phase 8: visibility transitions and set taffy style
            // ─────────────────────────────────────────────────────────────────────

            let parent_set_hidden = {
                let view_state = view_id.state();
                let view_state = view_state.borrow();
                view_state.parent_set_style_interaction.hidden
            };
            let display_override = if !parent_set_hidden {
                let (old_phase, computed_display) = {
                    let vs = view_state.borrow();
                    (vs.visibility.phase, vs.combined_style.builtin().display())
                };
                let mut phase = old_phase;

                phase.transition(
                    computed_display,
                    || {
                        let count = animations_on_remove(view_id, Scope::current());
                        view_state.borrow_mut().num_waiting_animations = count;
                        count > 0
                    },
                    || animations_on_create(view_id),
                    || stop_reset_remove_animations(view_id),
                    || view_state.borrow().num_waiting_animations,
                );

                if old_phase != phase {
                    view_state.borrow_mut().visibility.phase = phase;
                }
                phase.get_display_override()
            } else {
                // parent set hidden - no transition
                Some(taffy::Display::None)
            };

            {
                // ─────────────────────────────────────────────────────────────────────
                // Phase 8.1: Get the final hidden state for view queries, layout, etc.
                // Update taffy style if layout properties changed (must happen after visibility phase override)
                // ─────────────────────────────────────────────────────────────────────
                let mut vs = view_state.borrow_mut();
                let is_hidden_final = self.view_interact_state.is_hidden
                    || display_override.is_some_and(|d| d == taffy::Display::None);
                let mut taffy_style = vs.combined_style.to_taffy_style();
                vs.layout_props.apply_to_taffy_style(&mut taffy_style);
                if let Some(display_override) = display_override {
                    taffy_style.display = display_override;
                }

                if matches!(
                    taffy_style.position,
                    taffy::Position::Static | taffy::Position::Fixed
                ) {
                    self.window_state.static_or_fixed.insert(view_id);
                } else {
                    self.window_state.static_or_fixed.remove(&view_id);
                }
                if taffy_style.position == taffy::Position::Sticky {
                    self.window_state.sticky.insert(view_id);
                } else if self.window_state.sticky.remove(&view_id) {
                    vs.sticky_offset = Default::default();
                }
                if taffy_style != vs.taffy_style {
                    let taffy_node = vs.layout_id;
                    vs.taffy_style = taffy_style.clone();
                    view_id
                        .taffy()
                        .borrow_mut()
                        .set_style(taffy_node, taffy_style.clone())
                        .unwrap();
                    if !is_hidden_final {
                        self.window_state.needs_layout = true;
                    }
                }
                // ─────────────────────────────────────────────────────────────────────
                // Phase 8.2: Update box tree visiblity dependent props  (must happen after visibility phase override)
                // ─────────────────────────────────────────────────────────────────────
                let focus_nav_changed;
                {
                    let box_tree = view_id.box_tree();
                    let element_id = vs.element_id;
                    let box_tree = &mut box_tree.borrow_mut();
                    let old_flags = box_tree.flags(element_id.0).unwrap_or(NodeFlags::empty());
                    let old_focus = box_tree.focus_nav_meta(element_id.0).unwrap_or_default();
                    let mut flags = NodeFlags::empty();
                    // need to update this after visibility.
                    if (vs.computed_style.builtin().pointer_events()
                        != Some(crate::style::PointerEvents::None))
                        && !is_hidden_final
                    {
                        flags |= NodeFlags::PICKABLE;
                    }
                    if !is_hidden_final {
                        flags |= NodeFlags::VISIBLE;
                    }
                    if old_flags != flags {
                        box_tree.set_flags(element_id.0, flags);
                        clear_hit_test_cache();
                    }
                    box_tree.mark_semantics(view_id, crate::box_tree::SemanticsMark::Fill);
                    let effective_focus = vs.computed_style.builtin().set_focus();
                    let focusable = effective_focus.is_focusable()
                        && !is_hidden_final
                        && !self.view_interact_state.is_disabled;
                    let keyboard_navigable = effective_focus.allows_keyboard_navigation()
                        && !is_hidden_final
                        && !self.view_interact_state.is_disabled;
                    let mut new_focus = old_focus;
                    new_focus.set_focusable(focusable);
                    new_focus.set_keyboard_navigable(keyboard_navigable);
                    focus_nav_changed = old_focus != new_focus;
                    if focus_nav_changed {
                        box_tree.set_focus_nav_meta(element_id.0, new_focus);
                    }

                    let new_z_index = vs.combined_style.builtin().z_index().unwrap_or(0);

                    // Get old z-index from box tree
                    let old_z_index = box_tree.z_index(element_id.0).unwrap_or(0);
                    if old_z_index != new_z_index {
                        box_tree.set_z_index(element_id.0, new_z_index);
                        clear_hit_test_cache();
                    }
                }
                let focus_scope = vs.computed_style.builtin().focus_scope();
                self.window_state
                    .set_restore_scope(vs.element_id, focus_scope.restores_focus());
                self.window_state
                    .set_contain_scope(vs.element_id, focus_scope.contains_focus());
                if focus_nav_changed {
                    self.window_state.invalidate_focus_nav_cache();
                }
                // ─────────────────────────────────────────────────────────────────────
                // Phase 8.3: request paint for view style changes if not hidden
                // ─────────────────────────────────────────────────────────────────────
                if !is_hidden_final && need_paint {
                    self.window_state.request_paint(view_id);
                }
            }
        }

        // ─────────────────────────────────────────────────────────────────────
        // Phase 9: Call view's style_pass
        // ─────────────────────────────────────────────────────────────────────

        view.borrow_mut().style_pass(self);
    }

    /// Resolve all nested maps in the base style for the given classes.
    /// This will use the current style cx as context and get the interaction state for the given element
    pub fn resolve_nested_maps(
        &self,
        base_style: Style,
        classes: &[StyleClassRef],
        element_id: impl Into<ElementId>,
    ) -> Style {
        let mut view_interact_state = Self::get_interact_state(self.window_state, element_id);
        resolve_nested_maps(
            base_style,
            &mut view_interact_state,
            self.window_state.screen_size_bp,
            classes,
            &self.inherited,
            &self.class_context,
        )
        .0
    }

    /// The base style the base style for this view that will override any inherited properties
    pub fn resolve_nested_maps_with_state(
        &self,
        base_style: Style,
        classes: &[StyleClassRef],
        mut interact_state: InteractionState,
    ) -> Style {
        resolve_nested_maps(
            base_style,
            &mut interact_state,
            self.window_state.screen_size_bp,
            classes,
            &self.inherited,
            &self.class_context,
        )
        .0
    }

    pub fn now(&self) -> Instant {
        self.now
    }

    pub fn current_view(&self) -> ViewId {
        self.current_view
    }

    pub fn get_prop<P: StyleProp>(&self, _prop: P) -> Option<P::Type> {
        self.style().get_prop::<P>()
    }

    pub fn style(&self) -> Style {
        self.inherited
            .clone()
            .apply(self.direct.clone())
            .with_inherited_context(&self.inherited)
    }

    pub fn direct_style(&self) -> &Style {
        &self.direct
    }

    pub fn indirect_style(&self) -> &Style {
        &self.inherited
    }

    pub fn request_transition(&mut self) {
        self.request_transition_for(self.current_view.element_id());
    }

    /// Request a transition-driven style update for a specific style target.
    ///
    /// This allows transition requests to target sub-elements instead of always
    /// assuming the owning view element.
    pub fn request_transition_for(&mut self, target: impl Into<ElementId>) {
        if !self.view_interact_state.is_hidden {
            self.window_state
                .schedule_style_with_target(target.into(), StyleReason::transition());
        }
    }

    pub fn get_interact_state(
        window_state: &WindowState,
        id: impl Into<crate::ElementId>,
    ) -> InteractionState {
        let id: crate::ElementId = id.into();
        let view_id = id.owning_id();
        let style_parent = view_id
            .state()
            .borrow()
            .style_cx_parent
            .or_else(|| view_id.parent());
        let parent_override = {
            let view_state = view_id.state();
            let view_state = view_state.borrow();
            view_state.parent_set_style_interaction
        };
        let parent_cx = style_parent
            .map(|p| p.state().borrow().style_interaction_cx)
            .unwrap_or_default();
        // TODO: use box tree child order instead
        let (child_index, sibling_count) = if let Some(parent) = style_parent {
            // When using a custom style parent, the styled view may not be a direct
            // child of that parent (e.g. list item wrappers). Use the nearest
            // ancestor that is directly under the style parent for structural index.
            let indexed_child = parent.with_children(|siblings| {
                if siblings.contains(&view_id) {
                    Some(view_id)
                } else {
                    let mut cursor = view_id.parent();
                    while let Some(ancestor) = cursor {
                        if ancestor.parent() == Some(parent) {
                            return Some(ancestor);
                        }
                        cursor = ancestor.parent();
                    }
                    None
                }
            });

            parent.with_children(|siblings| {
                (
                    indexed_child
                        .and_then(|id| siblings.iter().position(|child| *child == id))
                        .map(|i| i + 1),
                    siblings.len(),
                )
            })
        } else {
            (None, 0)
        };

        InteractionState {
            is_selected: parent_override.selected | parent_cx.selected,
            is_disabled: parent_override.disabled | parent_cx.disabled,
            is_hidden: parent_override.hidden | parent_cx.hidden,
            is_hovered: window_state.is_hovered(id),
            is_focused: window_state.is_focused(id),
            is_focus_within: window_state.is_focus_within(id),
            is_active: window_state.is_active(id),
            is_dark_mode: window_state.is_dark_mode(),
            is_file_hover: window_state.is_file_hover(id),
            using_keyboard_navigation: window_state.keyboard_navigation,
            child_index,
            sibling_count,
            window_width: window_state.layout_size().width,
        }
    }
}

// Animation helper functions used by StyleCx::style_view

fn animations_on_remove(id: ViewId, scope: Scope) -> u16 {
    let mut wait_for = 0;
    let now = id.now();
    let state = id.state();
    let mut state = state.borrow_mut();
    state.num_waiting_animations = 0;
    let animations = &mut state.animations.stack;
    let mut request_style = false;
    for anim in animations {
        if anim.run_on_remove && !matches!(anim.repeat_mode, RepeatMode::LoopForever) {
            anim.reverse_mut(now);
            request_style = true;
            wait_for += 1;
            let trigger = anim.on_visual_complete;
            scope.create_updater(
                move || trigger.track(),
                move |_| {
                    id.transition_anim_complete();
                },
            );
        }
    }
    drop(state);
    if request_style {
        id.request_style(StyleReason::animation());
    }

    id.children()
        .into_iter()
        .fold(wait_for, |acc, id| acc + animations_on_remove(id, scope))
}

fn stop_reset_remove_animations(id: ViewId) {
    let now = id.now();
    let state = id.state();
    let mut state = state.borrow_mut();
    let animations = &mut state.animations.stack;
    let mut request_style = false;
    for anim in animations {
        if anim.run_on_remove
            && anim.state_kind() == AnimStateKind::PassInProgress
            && !matches!(anim.repeat_mode, RepeatMode::LoopForever)
        {
            anim.start_mut(now);
            request_style = true;
        }
    }
    drop(state);
    if request_style {
        id.request_style(StyleReason::animation());
    }

    id.children()
        .into_iter()
        .for_each(stop_reset_remove_animations)
}

fn animations_on_create(id: ViewId) {
    let now = id.now();
    let state = id.state();
    let mut state = state.borrow_mut();
    state.num_waiting_animations = 0;
    let animations = &mut state.animations.stack;
    let mut request_style = false;
    for anim in animations {
        if anim.run_on_create && !matches!(anim.repeat_mode, RepeatMode::LoopForever) {
            anim.start_mut(now);
            request_style = true;
        }
    }
    drop(state);
    if request_style {
        id.request_style(StyleReason::animation());
    }

    id.children().into_iter().for_each(animations_on_create);
}

/// Reads a [`PropExtractor`] during a view's style pass.
pub trait PropExtractorExt: PropExtractor {
    /// Reads the current view's style. Returns whether any value changed.
    fn read(&mut self, cx: &mut StyleCx) -> bool {
        self.read_for(cx, cx.current_view().element_id())
    }

    /// Reads the current view's style, requesting any transition for `target`.
    fn read_for(&mut self, cx: &mut StyleCx, target: impl Into<ElementId>) -> bool {
        let mut transition = false;
        let changed = self.read_explicit(cx.direct_style(), &cx.now(), &mut transition);
        if transition {
            cx.request_transition_for(target);
        }
        changed
    }

    /// Reads `style`. Returns whether any value changed.
    fn read_style(&mut self, cx: &mut StyleCx, style: &Style) -> bool {
        self.read_style_for(cx, style, cx.current_view().element_id())
    }

    /// Reads `style`, requesting any transition for `target`.
    fn read_style_for(
        &mut self,
        cx: &mut StyleCx,
        style: &Style,
        target: impl Into<ElementId>,
    ) -> bool {
        let mut transition = false;
        let changed = self.read_explicit(style, &cx.now(), &mut transition);
        if transition {
            cx.request_transition_for(target);
        }
        changed
    }
}

impl<T: PropExtractor + ?Sized> PropExtractorExt for T {}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use peniko::Brush;
    use peniko::color::palette;

    use super::StyleCx;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::responsive::ScreenSize;
    use crate::style::{Background, Style};
    use crate::view::{View, ViewId};

    /// Resolves `base` as a sub-element style on each style pass and keeps the result.
    struct SubElement {
        id: ViewId,
        base: fn() -> Style,
        resolved: Rc<RefCell<Option<Style>>>,
    }

    impl View for SubElement {
        fn id(&self) -> ViewId {
            self.id
        }

        fn style_pass(&mut self, cx: &mut StyleCx<'_>) {
            *self.resolved.borrow_mut() = Some(cx.resolve_nested_maps((self.base)(), &[], self.id));
        }
    }

    #[test]
    fn a_sub_element_disabled_rule_does_not_apply_once_a_nested_style_enables_it() {
        let root = TestRoot::new();
        let resolved = Rc::new(RefCell::new(None));
        let view = SubElement {
            id: ViewId::new(),
            base: || {
                Style::new()
                    .background(palette::css::BLUE)
                    .set_disabled(true)
                    .responsive(ScreenSize::LG, |s| s.set_disabled(false))
                    .disabled(|s| s.background(palette::css::GRAY))
            },
            resolved: resolved.clone(),
        };
        let _harness = HeadlessHarness::new_with_size(root, view, 1000.0, 100.0);

        let style = resolved.borrow().clone().expect("no style pass ran");
        assert_eq!(
            style.get(Background),
            Some(Brush::Solid(palette::css::BLUE)),
            "the :disabled rule applied to an element its responsive style enables"
        );
    }
}
