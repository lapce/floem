//! The per-node cascade step: the two phases a host runs for each node, in order.
//!
//! [`resolve_style`] turns a node's direct style into its combined style (the CSS
//! "resolve" phase). The host may then apply its animations to the combined style.
//! [`compute_style`] merges the combined style with what the node inherits and produces
//! the contexts its children inherit (the CSS "computed" phase).

use std::rc::Rc;

use smallvec::SmallVec;

use super::responsive::ScreenSizeBp;
use super::{
    DisplayProp, InheritedInteractionCx, InteractionState, Style, StyleCache, StyleCacheKey,
    StyleClassRef, StyleSelectors, cascade::resolve_nested_maps_recording,
};

/// The inputs to [`resolve_style`] for one node.
pub struct ResolveInput<'a> {
    /// The node's own style.
    pub style: &'a Style,
    /// The node's classes, including the class of its view type.
    pub classes: &'a [StyleClassRef],
    /// The node's interaction state before its own styles are applied.
    pub interaction: InteractionState,
    /// The inherited context from the node's parent.
    pub inherited: &'a Style,
    /// The class context from the node's parent.
    pub class_context: &'a Style,
    /// The window's screen-size breakpoint.
    pub screen_size_bp: ScreenSizeBp,
    /// A cache shared across nodes, if the host keeps one.
    pub cache: Option<&'a mut StyleCache>,
    /// The content hash of `style`, if the host already holds it.
    pub style_hash: Option<u64>,
}

/// The output of [`resolve_style`].
pub struct ResolvedStyle {
    /// The node's style with its selectors, responsive styles and classes resolved.
    pub combined: Style,
    /// The selectors the node's styles use, or `None` when none were recorded.
    pub selectors: Option<StyleSelectors>,
    /// Whether a structural rule (`:first-child`, `:nth-child` and the rest) was met while
    /// resolving, matched or not, in the node's own style, its classes, or a nested selector
    /// that applied. A rule under a selector that did not apply is not met.
    pub structural: bool,
    /// The hidden, selected and disabled flags the combined style sets.
    pub flags: InheritedInteractionCx,
    /// The node's interaction state with its own flags applied.
    pub interaction: InteractionState,
}

/// Resolves a node's combined style from its own style, its classes and its parent's contexts.
///
/// A style that is cacheable (see [`StyleCache::is_cacheable`]) under a class context without
/// structural selectors is looked up in `input.cache` and stored there on a miss, unless
/// deferred effects ran (see [`Style::defer`]) or a context value set whether the node is hidden,
/// selected or disabled.
///
/// The interaction state returned is the one passed in plus the hidden, selected and disabled
/// flags the combined style sets, so a flag a nested style clears is not set.
pub fn resolve_style(input: ResolveInput<'_>) -> ResolvedStyle {
    let ResolveInput {
        style,
        classes,
        mut interaction,
        inherited,
        class_context,
        screen_size_bp,
        cache,
        style_hash,
    } = input;

    let cache = cache
        .filter(|_| StyleCache::is_cacheable(style) && !class_context.has_structural_selectors());
    let mut cache_slot = cache.map(|cache| {
        let key = StyleCacheKey::new_from_hash(
            style_hash.unwrap_or_else(|| style.content_hash()),
            &interaction,
            screen_size_bp,
            classes,
            class_context,
        )
        .holding(style);
        (cache, key)
    });

    if let Some((cache, key)) = cache_slot.as_mut()
        && let Some(mut hit) = cache.get(key, inherited)
    {
        if hit.combined_style.effect_context.is_none() {
            hit.combined_style.effect_context = style.effect_context.clone();
        }
        apply_flags(&mut interaction, hit.post_interact);
        return ResolvedStyle {
            combined: hit.combined_style,
            selectors: hit.has_style_selectors,
            structural: false,
            flags: hit.post_interact,
            interaction,
        };
    }

    let base = style.clone().with_inherited_context(inherited);
    let mut matching = interaction;
    let base_selectors = base.selectors() | class_context.selectors();

    let (combined, selectors, met) = resolve_nested_maps_recording(
        base,
        &mut matching,
        screen_size_bp,
        classes,
        inherited,
        class_context,
    );

    let flags = style_flags(&combined);
    apply_flags(&mut interaction, flags);
    let selectors = Some(selectors | base_selectors);

    // A structural rule's result depends on the child index, which the cache key leaves out.
    // Deferred effects have to run on every resolution, which a hit would skip. A context value
    // may read a signal, so a state worked out from one may be another the next time.
    if let Some((cache, key)) = cache_slot
        && !met.structural
        && !met.context_state
        && !combined.is_context::<DisplayProp>()
        && !combined.has_deferred_effects()
    {
        // The node's own effect has to follow the signals its context values read, so an entry
        // leaves it out and a hit takes the effect of the node that asks.
        let mut shared = combined.clone();
        if let (Some(result), Some(own)) = (&shared.effect_context, &style.effect_context)
            && Rc::ptr_eq(result, own)
        {
            shared.effect_context = None;
        }
        cache.insert(key, &shared, selectors, flags, inherited);
    }

    ResolvedStyle {
        combined,
        selectors,
        structural: met.structural,
        flags,
        interaction,
    }
}

fn style_flags(style: &Style) -> InheritedInteractionCx {
    let builtin = style.builtin();
    InheritedInteractionCx {
        hidden: builtin.display() == taffy::Display::None,
        selected: builtin.set_selected(),
        disabled: builtin.set_disabled(),
    }
}

fn apply_flags(interaction: &mut InteractionState, flags: InheritedInteractionCx) {
    interaction.is_hidden |= flags.hidden;
    interaction.is_selected |= flags.selected;
    interaction.is_disabled |= flags.disabled;
}

/// The inputs to [`compute_style`] for one node.
pub struct ComputeInput<'a> {
    /// The node's combined style, after any animation the host applies.
    pub combined: &'a Style,
    /// The inherited context from the node's parent.
    pub inherited: Style,
    /// The class context from the node's parent.
    pub class_context: Style,
    /// The inherited context this node produced last time, to detect a change.
    pub previous_inherited: &'a Style,
    /// The class context this node produced last time, to detect a change.
    pub previous_class_context: &'a Style,
}

/// The output of [`compute_style`].
pub struct ComputedStyle {
    /// The node's computed style.
    pub computed: Style,
    /// The inherited context for the node's children.
    pub inherited: Style,
    /// The class context for the node's children.
    pub class_context: Style,
    /// Whether `inherited` differs from the previous inherited context.
    pub inherited_changed: bool,
    /// The classes whose maps differ from the previous class context.
    pub changed_classes: SmallVec<[StyleClassRef; 4]>,
}

/// Computes a node's style and the contexts its children inherit.
pub fn compute_style(input: ComputeInput<'_>) -> ComputedStyle {
    let ComputeInput {
        combined,
        mut inherited,
        mut class_context,
        previous_inherited,
        previous_class_context,
    } = input;

    Style::apply_only_inherited(&mut inherited, combined);
    // A style closure that runs again gives a new id to the same values.
    let inherited_changed = inherited.merge_id() != previous_inherited.merge_id()
        && !inherited.inherited_equal(previous_inherited);

    Style::apply_only_class_maps(&mut class_context, combined);
    let changed_classes = class_context.class_maps_eq(previous_class_context);

    let mut computed = inherited.clone();
    computed.apply_mut(combined);
    let computed = computed.with_inherited_context(&inherited);

    ComputedStyle {
        computed,
        inherited,
        class_context,
        inherited_changed,
        changed_classes,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use peniko::Brush;
    use peniko::color::palette::css;
    use peniko::kurbo::Stroke;

    use super::super::{unit::Pt, *};
    use super::*;

    style_class!(CardClass);
    style_class!(OtherClass);

    fn resolve(
        style: &Style,
        classes: &[StyleClassRef],
        interaction: InteractionState,
        inherited: &Style,
        class_context: &Style,
        bp: ScreenSizeBp,
        cache: Option<&mut StyleCache>,
    ) -> ResolvedStyle {
        resolve_style(ResolveInput {
            style,
            classes,
            interaction,
            inherited,
            class_context,
            screen_size_bp: bp,
            cache,
            style_hash: None,
        })
    }

    fn flags(i: &InteractionState) -> (bool, bool, bool) {
        (i.is_hidden, i.is_selected, i.is_disabled)
    }

    #[test]
    fn resolve_with_a_cache_matches_resolve_without_one() {
        let style = Style::new()
            .padding(4.0)
            .background(css::RED)
            .hover(|s| s.background(css::BLUE))
            .focus(|s| s.padding(8.0))
            .selected(|s| s.color(css::GREEN))
            .responsive(super::super::responsive::ScreenSize::SM, |s| {
                s.padding(12.0)
            })
            .class(CardClass, |s| s.background(css::ORANGE))
            .set_selected(true);
        let clearing = Style::new()
            .padding(4.0)
            .display(taffy::Display::None)
            .set_disabled(true)
            .dark_mode(|s| s.display(taffy::Display::Flex).set_disabled(false));
        let class_contexts = [
            Style::new(),
            Style::new().class(CardClass, |s| s.padding(20.0).color(css::WHITE)),
            Style::new().class(OtherClass, |s| s.disabled(|s| s.padding(1.0))),
        ];
        let class_sets: [&[StyleClassRef]; 3] = [
            &[],
            &[CardClass::class_ref()],
            &[CardClass::class_ref(), OtherClass::class_ref()],
        ];
        let interactions = [
            InteractionState::default(),
            InteractionState {
                is_hovered: true,
                ..Default::default()
            },
            InteractionState {
                is_focused: true,
                is_disabled: true,
                ..Default::default()
            },
            InteractionState {
                is_hovered: true,
                is_dark_mode: true,
                window_width: 500.0,
                ..Default::default()
            },
        ];
        let bps = [ScreenSizeBp::Xs, ScreenSizeBp::Sm, ScreenSizeBp::Lg];
        let inherited = Style::new().color(css::BLACK);

        let mut cache = StyleCache::new();
        let mut checked = 0;
        for style in [&style, &clearing] {
            for class_context in &class_contexts {
                for classes in class_sets {
                    for interaction in interactions {
                        for bp in bps {
                            let plain = resolve(
                                style,
                                classes,
                                interaction,
                                &inherited,
                                class_context,
                                bp,
                                None,
                            );
                            for pass in ["cold", "warm"] {
                                let cached = resolve(
                                    style,
                                    classes,
                                    interaction,
                                    &inherited,
                                    class_context,
                                    bp,
                                    Some(&mut cache),
                                );
                                let at = format!(
                                    "{pass} cache, classes {classes:?}, {interaction:?}, {bp:?}"
                                );
                                assert_eq!(
                                    cached.combined.content_hash(),
                                    plain.combined.content_hash(),
                                    "combined style differs: {at}"
                                );
                                assert_eq!(
                                    cached.combined.get(Background),
                                    plain.combined.get(Background),
                                    "background differs: {at}"
                                );
                                assert_eq!(
                                    cached.combined.get(PaddingLeft),
                                    plain.combined.get(PaddingLeft),
                                    "padding differs: {at}"
                                );
                                assert_eq!(cached.selectors, plain.selectors, "selectors: {at}");
                                assert_eq!(
                                    (
                                        cached.flags.hidden,
                                        cached.flags.selected,
                                        cached.flags.disabled
                                    ),
                                    (
                                        plain.flags.hidden,
                                        plain.flags.selected,
                                        plain.flags.disabled
                                    ),
                                    "combined flags: {at}"
                                );
                                assert_eq!(
                                    flags(&cached.interaction),
                                    flags(&plain.interaction),
                                    "interaction state: {at}"
                                );
                                checked += 1;
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(checked, 2 * 3 * 3 * 4 * 3 * 2);
        let stats = cache.stats();
        assert!(stats.hits > 0, "the warm passes never hit the cache");
    }

    #[test]
    fn an_inherited_prop_flows_from_parent_to_child() {
        let parent = compute_style(ComputeInput {
            combined: &Style::new().color(css::RED).padding(4.0),
            inherited: Style::new(),
            class_context: Style::new(),
            previous_inherited: &Style::new(),
            previous_class_context: &Style::new(),
        });
        assert!(parent.inherited_changed);

        let child = compute_style(ComputeInput {
            combined: &Style::new(),
            inherited: parent.inherited.clone(),
            class_context: parent.class_context.clone(),
            previous_inherited: &Style::new(),
            previous_class_context: &Style::new(),
        });
        assert_eq!(child.computed.get(TextColor), Some(css::RED));
        assert_eq!(
            child.computed.get(PaddingLeft),
            Style::new().get(PaddingLeft),
            "padding is not inherited"
        );
    }

    #[test]
    fn a_class_map_applies_only_to_a_child_with_that_class() {
        let parent = compute_style(ComputeInput {
            combined: &Style::new().class(CardClass, |s| s.background(css::BLUE)),
            inherited: Style::new(),
            class_context: Style::new(),
            previous_inherited: &Style::new(),
            previous_class_context: &Style::new(),
        });
        let child = |classes: &[StyleClassRef]| {
            resolve(
                &Style::new().padding(1.0),
                classes,
                InteractionState::default(),
                &parent.inherited,
                &parent.class_context,
                ScreenSizeBp::Md,
                None,
            )
            .combined
            .get(Background)
        };
        let blue: Option<Brush> = Some(css::BLUE.into());
        assert_eq!(child(&[CardClass::class_ref()]), blue);
        assert_eq!(child(&[OtherClass::class_ref()]), None);
        assert_eq!(child(&[]), None);
    }

    #[test]
    fn a_hover_selector_applies_only_when_hovered() {
        let style = Style::new()
            .background(css::RED)
            .hover(|s| s.background(css::BLUE));
        let at = |hovered: bool| {
            resolve(
                &style,
                &[],
                InteractionState {
                    is_hovered: hovered,
                    ..Default::default()
                },
                &Style::new(),
                &Style::new(),
                ScreenSizeBp::Md,
                None,
            )
            .combined
            .get(Background)
        };
        assert_eq!(at(true), Some(css::BLUE.into()));
        assert_eq!(at(false), Some(css::RED.into()));
    }

    #[test]
    fn change_outputs_name_only_what_changed() {
        let parent_inherited = Style::new().color(css::RED);
        let class_context = Style::new()
            .class(CardClass, |s| s.padding(2.0))
            .class(OtherClass, |s| s.padding(3.0));
        let combined = Style::new()
            .class(CardClass, |s| s.padding(5.0))
            .padding(Pt(1.0));
        let first = compute_style(ComputeInput {
            combined: &combined,
            inherited: parent_inherited.clone(),
            class_context: class_context.clone(),
            previous_inherited: &Style::new(),
            previous_class_context: &Style::new(),
        });

        let unchanged = compute_style(ComputeInput {
            combined: &combined,
            inherited: parent_inherited.clone(),
            class_context: class_context.clone(),
            previous_inherited: &first.inherited,
            previous_class_context: &first.class_context,
        });
        assert!(
            !unchanged.inherited_changed,
            "inherited context did not change"
        );
        assert!(
            unchanged.changed_classes.is_empty(),
            "no class map changed, got {:?}",
            unchanged.changed_classes
        );

        let changed = compute_style(ComputeInput {
            combined: &Style::new()
                .class(CardClass, |s| s.padding(6.0))
                .padding(Pt(1.0)),
            inherited: parent_inherited,
            class_context,
            previous_inherited: &first.inherited,
            previous_class_context: &first.class_context,
        });
        assert_eq!(
            changed.changed_classes.as_slice(),
            &[CardClass::class_ref()]
        );
    }

    /// The style a node with `style` and the class [`CardClass`] resolves to at a small width.
    fn resolve_card(
        style: &Style,
        interaction: InteractionState,
        inherited: &Style,
        class_context: &Style,
        cache: Option<&mut StyleCache>,
    ) -> Style {
        let interaction = InteractionState {
            window_width: 500.0,
            ..interaction
        };
        let classes = [CardClass::class_ref()];
        resolve(
            style,
            &classes,
            interaction,
            inherited,
            class_context,
            ScreenSizeBp::Xs,
            cache,
        )
        .combined
    }

    fn padding_left(style: &Style) -> unit::Length {
        style.get(PaddingLeft)
    }

    /// Resolves what `make` gives for 1 to 100, each dropped before the next is made, with one
    /// cache throughout, and checks that the padding is the one just made.
    fn check_padding_follows(what: &str, mut resolve: impl FnMut(f64, &mut StyleCache) -> Style) {
        let mut cache = StyleCache::new();
        let stale: Vec<f64> = (1..=100)
            .map(f64::from)
            .filter(|n| padding_left(&resolve(*n, &mut cache)) != unit::Length::Pt(*n))
            .collect();
        assert!(stale.is_empty(), "{what}: stale at {stale:?}");
    }

    #[test]
    fn a_changed_class_context_gives_the_new_style() {
        let style = Style::new().margin(1.0);
        let none = Style::new();
        let normal = InteractionState::default();
        let mut context = Style::new();
        check_padding_follows("changed in place", |n, cache| {
            let over = Style::new().class(CardClass, |s| s.padding(n));
            Style::apply_only_class_maps(&mut context, &over);
            resolve_card(&style, normal, &none, &context, Some(cache))
        });
        check_padding_follows("dropped and made again", |n, cache| {
            let context = Style::new().class(CardClass, |s| s.padding(n));
            resolve_card(&style, normal, &none, &context, Some(cache))
        });
    }

    #[test]
    fn a_new_responsive_rule_gives_the_new_style() {
        let none = Style::new();
        let small = responsive::ScreenSize::XS;
        check_padding_follows("in the style", |n, cache| {
            let style = Style::new().responsive(small, |s| s.padding(n));
            let normal = InteractionState::default();
            resolve_card(&style, normal, &none, &none, Some(cache))
        });
        check_padding_follows("under a selector", |n, cache| {
            let style = Style::new().hover(|s| s.responsive(small, |s| s.padding(n)));
            let hovered = InteractionState {
                is_hovered: true,
                ..Default::default()
            };
            resolve_card(&style, hovered, &none, &none, Some(cache))
        });
    }

    #[test]
    fn a_structural_rule_in_a_class_a_node_defines_reaches_its_children() {
        // The rule is merged into the parent's own for the class, so the result does not hold it.
        let context = Style::new().class(CardClass, |s| {
            s.class(OtherClass, |s| s.last_child(|s| s.margin(1.0)))
        });
        let none = Style::new();
        check_padding_follows("under a class", |n, cache| {
            let style = Style::new().class(OtherClass, |s| s.first_child(|s| s.padding(n)));
            let normal = InteractionState::default();
            let combined = resolve_card(&style, normal, &none, &context, Some(cache));
            let mut children = Style::new();
            Style::apply_only_class_maps(&mut children, &combined);
            let first = InteractionState {
                child_index: Some(1),
                sibling_count: 2,
                ..Default::default()
            };
            resolve(
                &Style::new().margin(1.0),
                &[OtherClass::class_ref()],
                first,
                &none,
                &children,
                ScreenSizeBp::Xs,
                None,
            )
            .combined
        });
    }

    #[test]
    fn a_context_value_under_a_selector_is_its_own() {
        let none = Style::new();
        let hovered = InteractionState {
            is_hovered: true,
            ..Default::default()
        };
        check_padding_follows("under a selector", |n, cache| {
            let style = Style::new()
                .hover(|s| s.with::<FontSize>(|s, size| s.padding(size.map(move |_| Pt(n)))));
            resolve_card(&style, hovered, &none, &none, Some(cache))
        });
    }

    #[test]
    fn an_unset_value_is_not_a_zero_one() {
        let none = Style::new();
        let normal = InteractionState::default();
        let mut cache = StyleCache::new();
        let unset = Style::new().set_style_value(Width, StyleValue::Unset);
        let zero = Style::new().width(0.0);
        resolve_card(&unset, normal, &none, &none, Some(&mut cache));
        let resolved = resolve_card(&zero, normal, &none, &none, Some(&mut cache));
        assert_eq!(resolved.get(Width), unit::LengthAuto::Pt(0.0));
    }

    #[test]
    fn a_shared_result_keeps_the_effect_it_has_without_a_cache() {
        /// `make`'s style, made in an effect of its own.
        fn in_an_effect(make: impl Fn() -> Style + 'static) -> Style {
            let made = Rc::new(RefCell::new(None));
            let out = made.clone();
            floem_reactive::Effect::new(move |_| *out.borrow_mut() = Some(make()));
            made.take().expect("the effect ran")
        }
        let own = || Style::new().padding(4.0);
        let rule = || Style::new().class(CardClass, |s| s.background(css::RED));
        let styles = [
            ("no effect", own()),
            ("one effect", in_an_effect(own)),
            ("another effect", in_an_effect(own)),
        ];
        let rules = [
            ("no effect", rule()),
            ("one effect", in_an_effect(rule)),
            ("another effect", in_an_effect(rule)),
        ];
        let resolve_in = |style: &Style, rule: &Style, cache: Option<&mut StyleCache>| {
            let resolved = resolve(
                style,
                &[CardClass::class_ref()],
                InteractionState::default(),
                &Style::new(),
                rule,
                ScreenSizeBp::Xs,
                cache,
            );
            resolved.combined.effect_context
        };
        let same = |a: &Option<Rc<dyn floem_reactive::EffectTrait>>,
                    b: &Option<Rc<dyn floem_reactive::EffectTrait>>| match (a, b)
        {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        for (rule_name, rule) in &rules {
            for (first_name, first) in &styles {
                for (then_name, then) in &styles {
                    let mut cache = StyleCache::new();
                    resolve_in(first, rule, Some(&mut cache));
                    let hits = cache.stats().hits;
                    let shared = resolve_in(then, rule, Some(&mut cache));
                    assert_eq!(cache.stats().hits, hits + 1, "a hit");
                    assert!(
                        same(&shared, &resolve_in(then, rule, None)),
                        "the rule in {rule_name}, asked by a style in {first_name}, \
                         then by one in {then_name}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_deferred_effect_runs_on_every_resolution() {
        let hovered = InteractionState {
            is_hovered: true,
            ..Default::default()
        };
        let none = Style::new();
        type Case = (&'static str, fn(Style, Rc<Cell<usize>>) -> (Style, Style));
        fn counted(style: Style, ran: Rc<Cell<usize>>) -> Style {
            style.defer::<FontSize>(move |_| ran.set(ran.get() + 1))
        }
        let cases: [Case; 4] = [
            ("its own", |s, ran| (counted(s, ran), Style::new())),
            ("its own, under a selector", |s, ran| {
                (s.hover(|s| counted(s, ran)), Style::new())
            }),
            ("a class rule's", |s, ran| {
                (s, Style::new().class(CardClass, |s| counted(s, ran)))
            }),
            ("a class rule's, under a selector", |s, ran| {
                let rule = |s: Style| s.hover(|s| counted(s, ran));
                (s, Style::new().class(CardClass, rule))
            }),
        ];
        for (what, case) in cases {
            let ran = Rc::new(Cell::new(0));
            let (style, context) = case(Style::new().margin(1.0), ran.clone());
            let mut cache = StyleCache::new();
            for _ in 0..3 {
                resolve_card(&style, hovered, &none, &context, Some(&mut cache));
            }
            assert_eq!(ran.get(), 3, "{what}");
        }
    }

    #[test]
    fn a_state_from_a_context_value_is_worked_out_each_time() {
        fn from<P: StyleProp>(prop: P, value: impl Fn() -> P::Type + 'static) -> Style {
            let context = ContextRef::<FontSize>::default();
            Style::new().set_context(prop, context.map(move |_| value()))
        }
        let on = Rc::new(Cell::new(false));
        let cell = || on.clone();
        let (disabled, selected, shown, class_selected) = (cell(), cell(), cell(), cell());
        let padded = |s: Style| s.padding(1.0);
        let none = Style::new();
        // Each style, and the class rule it is resolved with.
        let cases = [
            ("disabled", from(Disabled, move || disabled.get()), None),
            ("selected", from(Selected, move || selected.get()), None),
            (
                "hidden",
                from(DisplayProp, move || match shown.get() {
                    true => taffy::Display::None,
                    false => taffy::Display::Flex,
                }),
                None,
            ),
            (
                "selected in a class rule, overridden in the style",
                Style::new().set_selected(false),
                Some(from(Selected, move || class_selected.get()).selected(padded)),
            ),
        ];
        for (what, state, rule) in cases {
            let style = Style::new().hover(|s| s.apply(state));
            let context = match rule {
                Some(rule) => Style::new().class(CardClass, |s| s.apply(rule)),
                None => Style::new(),
            };
            let hovered = InteractionState {
                is_hovered: true,
                ..Default::default()
            };
            let mut cache = StyleCache::new();
            let mut run = |value: bool, cached: bool| {
                on.set(value);
                let resolved = resolve(
                    &style,
                    &[CardClass::class_ref()],
                    hovered,
                    &none,
                    &context,
                    ScreenSizeBp::Xs,
                    cached.then_some(&mut cache),
                );
                let flags = flags(&resolved.interaction);
                (flags, padding_left(&resolved.combined))
            };
            assert_ne!(run(false, false), run(true, false), "{what}: no difference");
            for value in [false, true, false] {
                let expected = run(value, false);
                assert_eq!(run(value, true), expected, "{what}, {value}");
            }
        }
    }

    #[test]
    fn the_cache_keeps_no_dropped_class_context() {
        let mut cache = StyleCache::new();
        let style = Style::new().margin(1.0);
        let none = Style::new();
        let normal = InteractionState::default();
        let contexts: Vec<_> = (0..100)
            .map(|n| {
                let context = Style::new().class(CardClass, |s| s.padding(n));
                resolve_card(&style, normal, &none, &context, Some(&mut cache));
                Rc::downgrade(&context.map)
            })
            .collect();
        assert_eq!(cache.len(), 100, "each context had an entry");
        let alive = contexts.iter().filter(|c| c.upgrade().is_some()).count();
        assert_eq!(alive, 0);
    }

    /// What a random run puts in its styles, so each cause of a wrong answer can be seen alone.
    #[derive(Clone, Copy, PartialEq)]
    enum Mix {
        /// Plain values, with rules and class contexts that are dropped and made again.
        Dropped,
        /// Every kind of value, with nothing dropped.
        Values,
        /// All of it, and deferred effects.
        All,
    }

    struct Random {
        state: u64,
        /// The next [`Random::choice`]s to make before the one to turn round.
        until_flip: u64,
        mix: Mix,
        images: [Brush; 2],
        effects: Rc<RefCell<Vec<(u32, String)>>>,
    }

    impl Random {
        fn below(&mut self, n: u64) -> u64 {
            self.state ^= self.state << 13;
            self.state ^= self.state >> 7;
            self.state ^= self.state << 17;
            (self.state >> 11) % n
        }

        /// One of the two values a part can have.
        fn choice(&mut self) -> bool {
            self.until_flip = self.until_flip.wrapping_sub(1);
            (self.below(2) == 0) != (self.until_flip == 0)
        }

        /// What `make` gives from `seed`, or often the same with one part's value changed, since
        /// two styles made apart rarely differ in one part alone.
        fn variant(&mut self, seed: u64, make: fn(&mut Self) -> Style) -> Style {
            let state = self.below(u64::MAX) | 1;
            self.until_flip = self.below(6);
            self.state = seed;
            let made = make(self);
            self.state = state;
            made
        }

        fn value(&mut self, s: Style) -> Style {
            let first = self.choice();
            let n = if first { 1.0 } else { 2.0 };
            let kinds = if self.mix == Mix::Dropped { 4 } else { 14 };
            match self.below(kinds) {
                0 => s.padding_left(n),
                1 => s.width(n),
                2 => s.background(if first { css::RED } else { css::BLUE }),
                3 => s.font_size(n),
                4 => s.background(self.images[usize::from(first)].clone()),
                5 => {
                    let end = if first { (9.0, 0.0) } else { (0.0, 9.0) };
                    let gradient = peniko::Gradient::new_linear((0.0, 0.0), end);
                    s.background(gradient.with_stops([css::RED, css::BLUE]))
                }
                6 => s.border_left(Stroke::new(1.0).with_dashes(0.0, [n])),
                7 => {
                    let at = unit::Length::Pt(n);
                    s.set(ObjectPositionProp, ObjectPosition::Custom(at, at))
                }
                8 => {
                    let style = parley::style::FontStyle::Oblique(Some(n as f32));
                    s.set(FontStyle, style)
                }
                9 if first => s.set_style_value(Width, StyleValue::Unset),
                9 => s.width(0.0),
                10 => s.set_selected(first),
                11 => s.with::<FontSize>(|s, size| {
                    s.padding_left(size.map(move |size| Pt(n + 10.0 * size)))
                }),
                12 => {
                    s.with::<FontSize>(|s, size| s.width(size.map(move |size| Pt(n + 10.0 * size))))
                }
                _ => s.set_disabled(first),
            }
        }

        fn rule(&mut self, s: Style, depth: u32) -> Style {
            let inner = self.style(depth + 1);
            let first = self.choice();
            let dropped = if self.mix == Mix::Values { 0 } else { 2 };
            let effects = if self.mix == Mix::All { 3 } else { 0 };
            match self.below(6 + dropped + effects) {
                0 => s.hover(|s| s.apply(inner)),
                1 => s.selected(|s| s.apply(inner)),
                2 => s.disabled(|s| s.apply(inner)),
                3 => s.dark_mode(|s| s.apply(inner)),
                4 => s.focus(|s| s.apply(inner)),
                5 => s.class(OtherClass, |s| s.apply(inner)),
                6 => s.responsive(responsive::ScreenSize::XS, |s| s.apply(inner)),
                7 => s.min_window_width(if first { 400.0 } else { 600.0 }, |s| s.apply(inner)),
                8 => s.first_child(|s| s.apply(inner)),
                9 => {
                    let time = std::time::Duration::from_secs(u64::from(first));
                    s.transition(Background, Transition::linear(time))
                }
                _ => {
                    let id = self.below(1000) as u32;
                    let log = self.effects.clone();
                    s.defer::<FontSize>(move |size| {
                        log.borrow_mut().push((id, format!("{size:?}")))
                    })
                }
            }
        }

        fn style(&mut self, depth: u32) -> Style {
            let mut s = Style::new();
            for _ in 0..=self.below(2) {
                s = self.value(s);
            }
            if depth < 3 && self.below(2) == 0 {
                s = self.rule(s, depth);
            }
            s
        }

        fn class_context(&mut self) -> Style {
            let card = self.style(0);
            let other = self.style(0);
            Style::new()
                .class(CardClass, |s| s.apply(card))
                .class(OtherClass, |s| s.apply(other))
        }
    }

    /// Everything `style` holds, with its context values worked out, as text to compare.
    fn describe(style: &Style) -> String {
        let brush = |brush: Option<Brush>| match brush {
            Some(Brush::Image(image)) => format!("image {:?}", image.image.data.data()),
            other => format!("{other:?}"),
        };
        let mut parts = vec![
            format!("{:?}", style.get(PaddingLeft)),
            format!("{:?}", style.get(Width)),
            format!("{:?}", style.get(FontSize)),
            format!("{:?}", style.get(BorderLeft)),
            format!("{:?}", style.get(ObjectPositionProp)),
            format!("{:?}", style.get(FontStyle)),
            format!("{:?} {:?}", style.get(Selected), style.get(Disabled)),
            format!(
                "{:?}",
                style.get_transition::<Background>().map(|t| t.duration)
            ),
            brush(style.get(Background)),
        ];
        let mut entries: Vec<String> = style
            .entries()
            .map(|(key, value)| {
                let nested = if let Some(style) = value.downcast_ref::<Style>() {
                    describe(style)
                } else if let Some(rules) = value.downcast_ref::<StructuralSelectors>() {
                    let rules = rules
                        .iter()
                        .map(|(at, s)| format!("{at:?} {}", describe(s)));
                    rules.collect()
                } else if let Some(rules) = value.downcast_ref::<ResponsiveSelectors>() {
                    let rules = rules
                        .iter()
                        .map(|(at, s)| format!("{at:?} {}", describe(s)));
                    rules.collect()
                } else {
                    String::new()
                };
                format!("{:?}: {nested}", key)
            })
            .collect();
        entries.sort();
        parts.extend(entries);
        format!("{{{}}}", parts.join("; "))
    }

    /// Makes, changes, shares and drops styles, class contexts and parents at random, and
    /// compares each resolution with one cache to the same one with none.
    fn check_random_run(mix: Mix) {
        let image = |byte: u8| -> Brush {
            let data = peniko::ImageData {
                data: peniko::Blob::new(std::sync::Arc::new([byte; 4])),
                format: peniko::ImageFormat::Rgba8,
                alpha_type: peniko::ImageAlphaType::Alpha,
                width: 1,
                height: 1,
            };
            peniko::ImageBrush::new(data).into()
        };
        let mut random = Random {
            state: 0x9E37_79B9_7F4A_7C15,
            until_flip: 0,
            mix,
            images: [image(1), image(2)],
            effects: Rc::default(),
        };
        let whole = |random: &mut Random| random.style(0);
        let mut seeds = [1_u64; 12].map(|_| random.below(u64::MAX) | 1);
        let mut styles: Vec<Style> = (0..8).map(|i| random.variant(seeds[i], whole)).collect();
        let mut contexts: Vec<Style> = (8..12)
            .map(|i| random.variant(seeds[i], Random::class_context))
            .collect();
        let mut parents: Vec<Style> = (1..4).map(|n| Style::new().font_size(n)).collect();
        let mut kept = Vec::new();
        let mut cache = StyleCache::new();
        for step in 0..60_000 {
            let slot = random.below(64) as usize;
            if random.below(200) == 0 {
                seeds[slot % 12] = random.below(u64::MAX) | 1;
            }
            match random.below(120) {
                0..3 => {
                    let new = random.variant(seeds[slot % 8], whole);
                    let old = std::mem::replace(&mut styles[slot % 8], new);
                    kept.push(old);
                }
                3 => styles[slot % 8] = styles[slot / 8].clone(),
                4 => {
                    let new = random.variant(seeds[8 + slot % 4], Random::class_context);
                    kept.push(std::mem::replace(&mut contexts[slot % 4], new));
                }
                5 => {
                    let over = random.variant(seeds[8 + slot % 4], Random::class_context);
                    if mix == Mix::Values {
                        kept.push(contexts[slot % 4].clone());
                    }
                    Style::apply_only_class_maps(&mut contexts[slot % 4], &over);
                }
                6 => contexts[slot % 4] = contexts[slot / 16].clone(),
                7 => {
                    let size = random.below(3) as f64 + 1.0;
                    parents[slot % 3] = Style::new().font_size(size);
                }
                8 => {
                    let size = random.below(3) as f64 + 1.0;
                    let over = Style::new().font_size(size);
                    Style::apply_only_inherited(&mut parents[slot % 3], &over);
                }
                _ => {}
            }
            if mix != Mix::Values {
                kept.clear();
            }
            let bits = 1 << random.below(5);
            let interaction = InteractionState {
                is_hovered: bits & 1 != 0,
                is_selected: bits & 2 != 0,
                is_dark_mode: bits & 4 != 0,
                is_focused: bits & 8 != 0,
                child_index: Some(random.below(2) as usize + 1),
                sibling_count: 2,
                window_width: 500.0,
                ..Default::default()
            };
            let classes = [CardClass::class_ref(), OtherClass::class_ref()];
            let classes = &classes[..random.below(3) as usize];
            let style = styles[random.below(8) as usize].clone();
            let context = contexts[random.below(4) as usize].clone();
            let parent = parents[random.below(3) as usize].clone();
            let effects = random.effects.clone();
            let run = |cache: Option<&mut StyleCache>| {
                effects.borrow_mut().clear();
                let bp = ScreenSizeBp::Xs;
                let r = resolve(&style, classes, interaction, &parent, &context, bp, cache);
                (
                    describe(&r.combined),
                    format!("{:?} {:?}", r.selectors, r.flags),
                    r.structural,
                    effects.borrow().clone(),
                )
            };
            let cached = run(Some(&mut cache));
            assert_eq!(cached, run(None), "step {step}, {:?}", cache.stats());
        }
        let hits = cache.stats().hits;
        assert!(hits > 3_000, "too few hits to tell: {:?}", cache.stats());
    }

    #[test]
    fn a_random_run_with_rules_and_contexts_dropped_matches_no_cache() {
        check_random_run(Mix::Dropped);
    }

    #[test]
    fn a_random_run_with_every_kind_of_value_matches_no_cache() {
        check_random_run(Mix::Values);
    }

    #[test]
    fn a_random_run_with_everything_matches_no_cache() {
        check_random_run(Mix::All);
    }
}
