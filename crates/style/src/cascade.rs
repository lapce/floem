use super::responsive::ScreenSizeBp;

use super::*;

/// the bool in the return is a classes_applied flag. if a new class has been applied, we need to do a request_style_recursive
pub fn resolve_nested_maps(
    style: Style,
    interact_state: &mut InteractionState,
    screen_size_bp: ScreenSizeBp,
    classes: &[StyleClassRef],
    inherited_context: &Style,
    class_context: &Style,
) -> (Style, StyleSelectors) {
    let (style, selectors, _) = resolve_nested_maps_recording(
        style,
        interact_state,
        screen_size_bp,
        classes,
        inherited_context,
        class_context,
    );
    (style, selectors)
}

/// What was met while resolving that makes the result good for one resolution only.
#[derive(Clone, Copy, Default)]
pub(crate) struct Met {
    /// A structural rule, matched or not.
    pub(crate) structural: bool,
    /// A selected or disabled state worked out from a context value, which may read a signal.
    pub(crate) context_state: bool,
}

/// [`resolve_nested_maps`], also returning what was met while resolving.
pub(crate) fn resolve_nested_maps_recording(
    style: Style,
    interact_state: &mut InteractionState,
    screen_size_bp: ScreenSizeBp,
    classes: &[StyleClassRef],
    inherited_context: &Style,
    class_context: &Style,
) -> (Style, StyleSelectors, Met) {
    // TODO: update interact state as each map is resolved

    let mut selectors = StyleSelectors::empty();
    let mut met = Met::default();

    let effect_context = style.effect_context.clone();

    let view_style = resolve_style(
        style,
        interact_state,
        screen_size_bp,
        &mut selectors,
        &mut met,
    );
    let mut class_interaction = *interact_state;
    let builtin = view_style.builtin();
    class_interaction.is_selected |= builtin.set_selected();
    class_interaction.is_disabled |= builtin.set_disabled();
    let class_style = resolve_classes(
        classes,
        &class_interaction,
        screen_size_bp,
        class_context,
        &mut selectors,
        &mut met,
    );
    selectors |= class_style.selectors();
    let result = class_style
        .apply(view_style)
        .with_inherited_context(inherited_context);
    result.run_deferred_effects();
    let _ = effect_context;
    (result, selectors, met)
}

fn resolve_classes(
    classes: &[StyleClassRef],
    interact_state: &InteractionState,
    screen_size_bp: ScreenSizeBp,
    class_context: &Style,
    selectors: &mut StyleSelectors,
    met: &mut Met,
) -> Style {
    let mut result = Style::with_capacity(classes.len());

    for class in classes {
        if let Some(map) = class_context.get_nested_map(class.key) {
            let resolved =
                resolve_style(map.clone(), interact_state, screen_size_bp, selectors, met);
            result.apply_mut(&resolved);
        }
    }

    result
}

fn resolve_style(
    style: Style,
    interact_state: &InteractionState,
    screen_size_bp: ScreenSizeBp,
    selectors: &mut StyleSelectors,
    met: &mut Met,
) -> Style {
    resolve_selectors(style, interact_state, screen_size_bp, selectors, met)
}

fn resolve_selectors(
    mut style: Style,
    interact_state: &InteractionState,
    screen_size_bp: ScreenSizeBp,
    selectors: &mut StyleSelectors,
    met: &mut Met,
) -> Style {
    *selectors |= style.selectors();

    // Validate cached selectors in debug builds
    #[cfg(debug_assertions)]
    debug_assert!(
        style
            .cached_selectors
            .contains(style.compute_selectors_slow()),
        "cached_selectors {:?} missing bits from computed {:?}",
        style.cached_selectors,
        style.compute_selectors_slow()
    );

    const MAX_DEPTH: u32 = 20;
    let mut depth = 0;

    loop {
        if depth >= MAX_DEPTH {
            break;
        }
        depth += 1;

        let mut changed = false;

        // Apply structural selectors (:first-child, :last-child, :nth-child(...))
        // before state selectors so nested :hover/:focus inside structural maps can
        // be discovered and applied in the same resolution loop.
        if let Some(structural_rules) = extract_structural_selectors(&mut style) {
            met.structural = true;
            for (selector, map) in structural_rules {
                if selector.matches(interact_state.child_index, interact_state.sibling_count) {
                    style.apply_mut(map.as_ref());
                    changed = true;
                }
            }
        }

        // Apply responsive selectors (parameterized)
        if let Some(responsive_rules) = extract_responsive_selectors(&mut style) {
            for (selector, map) in responsive_rules {
                if selector.matches(interact_state.window_width) {
                    style.apply_mut(map.as_ref());
                    changed = true;
                }
            }
        }

        // Helper to apply a nested map and collect any context mappings from it
        let apply_nested = |style: &mut Style, key: StyleKey| -> bool {
            if let Some(map) = style.get_nested_map(key) {
                style.apply_mut(&map);
                style.remove_nested_map(key);
                true
            } else {
                false
            }
        };

        // Apply screen size breakpoints
        if apply_nested(&mut style, screen_size_bp_to_key(screen_size_bp)) {
            changed = true;
        }

        // DarkMode
        if interact_state.is_dark_mode && apply_nested(&mut style, StyleSelector::DarkMode.to_key())
        {
            changed = true;
        }

        met.context_state |= style.has_context_values()
            && (style.is_context::<Disabled>() || style.is_context::<Selected>());

        // Disabled state
        if interact_state.is_disabled || style.get(Disabled) {
            if apply_nested(&mut style, StyleSelector::Disabled.to_key()) {
                changed = true;
            }
        } else {
            // Selected
            if (interact_state.is_selected || style.get(Selected))
                && apply_nested(&mut style, StyleSelector::Selected.to_key())
            {
                changed = true;
            }

            // Hover
            if interact_state.is_hovered && apply_nested(&mut style, StyleSelector::Hover.to_key())
            {
                changed = true;
            }

            // File Hover
            if interact_state.is_file_hover
                && apply_nested(&mut style, StyleSelector::FileHover.to_key())
            {
                changed = true;
            }

            // Focus states
            if interact_state.is_focused && apply_nested(&mut style, StyleSelector::Focus.to_key())
            {
                changed = true;
            }

            if interact_state.is_focus_within
                && apply_nested(&mut style, StyleSelector::FocusWithin.to_key())
            {
                changed = true;
            }

            if interact_state.is_focused && interact_state.using_keyboard_navigation {
                if apply_nested(&mut style, StyleSelector::FocusVisible.to_key()) {
                    changed = true;
                }

                if interact_state.is_active
                    && apply_nested(&mut style, StyleSelector::Active.to_key())
                {
                    changed = true;
                }
            }

            // Active (mouse)
            if interact_state.is_active
                && !interact_state.using_keyboard_navigation
                && apply_nested(&mut style, StyleSelector::Active.to_key())
            {
                changed = true;
            }
        }

        if !changed {
            break;
        }
    }

    style
}

fn extract_structural_selectors(style: &mut Style) -> Option<StructuralSelectorRules> {
    let key = structural_selectors_key();
    style
        .map_mut()
        .remove(&key)
        .map(|rc| take_any::<StructuralSelectors>(rc).0)
}

fn extract_responsive_selectors(style: &mut Style) -> Option<ResponsiveSelectorRules> {
    let key = responsive_selectors_key();
    style
        .map_mut()
        .remove(&key)
        .map(|rc| take_any::<ResponsiveSelectors>(rc).0)
}
