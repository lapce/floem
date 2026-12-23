//! The inspector's panel for a style: props with their swatches, selectors and classes.

use crate::view::ParentView;
use std::collections::HashSet;
use std::rc::Rc;

use floem_reactive::{RwSignal, SignalGet, SignalUpdate as _};
use taffy::FlexDirection;

use crate::AnyView;
use crate::style::{
    CursorStyle, FontSize, ResponsiveSelectors, StructuralSelectors, Style, StyleDebugGroupInfo,
    StyleKey, StyleKeyInfo, StylePropRef, Transition,
};
use crate::theme::StyleThemeExt;
use crate::view::IntoView;
use crate::views::{ButtonClass, Decorators, Empty, Label, Stack, Svg, Tab, TabSelectorClass};

use super::builtin_swatches::transition_swatch;
use super::swatches::{GroupSwatch, group_swatch, value_swatch};

/// Items declared anywhere under `floem::style` show their bare identifier; others their full
/// path.
fn short_style_name(name: &str) -> String {
    match name
        .strip_prefix("floem_style::")
        .or_else(|| name.strip_prefix("floem::style::"))
    {
        Some(rest) => rest.rsplit("::").next().unwrap_or(rest).to_string(),
        None => name.to_string(),
    }
}

struct StyleDebugRow {
    render: Rc<dyn Fn(bool) -> AnyView>,
    is_empty: bool,
}

fn effective_inherited_debug_groups(
    style: &Style,
    parent_groups: &HashSet<StyleKey>,
) -> HashSet<StyleKey> {
    let mut groups = parent_groups.clone();
    for key in style.keys() {
        if let StyleKeyInfo::DebugGroup(info) = key.info {
            if style.debug_group_enabled(key) {
                if info.inherited() {
                    groups.insert(key);
                }
            } else {
                groups.remove(&key);
            }
        }
    }
    groups
}

/// The style's enabled debug groups that have a registered swatch. A group without one is
/// left out, so its member props show as rows of their own.
fn style_debug_active_groups(
    style: &Style,
    inherited_groups: &HashSet<StyleKey>,
) -> Vec<(&'static StyleDebugGroupInfo, GroupSwatch)> {
    let mut groups = style
        .keys()
        .filter_map(|key| match key.info {
            StyleKeyInfo::DebugGroup(info) if style.debug_group_enabled(key) => Some((key, info)),
            _ => None,
        })
        .collect::<Vec<_>>();

    for key in inherited_groups {
        if let StyleKeyInfo::DebugGroup(info) = key.info
            && !style.contains_key(*key)
        {
            groups.push((*key, info));
        }
    }

    groups.sort_unstable_by_key(|(_, info)| short_style_name(info.name()));
    groups.dedup_by_key(|(_, info)| info.name());
    groups
        .into_iter()
        .filter_map(|(key, info)| group_swatch(key).map(|swatch| (info, swatch)))
        .collect()
}

fn style_debug_is_empty(style: &Style, inherited_groups: &HashSet<StyleKey>) -> bool {
    let mut hidden_props = HashSet::new();

    for (info, _) in style_debug_active_groups(style, inherited_groups) {
        let members = info.member_props();
        let present = members
            .iter()
            .copied()
            .filter(|key| style.contains_key(*key) && !hidden_props.contains(key))
            .collect::<Vec<_>>();
        if !present.is_empty() {
            hidden_props.extend(present);
        }
    }

    if style
        .entries()
        .any(|(key, _)| matches!(key.info, StyleKeyInfo::Prop(..)) && !hidden_props.contains(key))
    {
        return false;
    }

    if style.entries().any(|(key, value)| match key.info {
        StyleKeyInfo::Selector(..) | StyleKeyInfo::Class(..) => {
            value.downcast_ref::<Style>().is_some_and(|nested| {
                !style_debug_is_empty(
                    nested,
                    &effective_inherited_debug_groups(nested, inherited_groups),
                )
            })
        }
        _ => false,
    }) {
        return false;
    }

    for (_, value) in style.entries() {
        if let Some(rules) = value.downcast_ref::<StructuralSelectors>()
            && rules.iter().any(|(_, nested)| {
                !style_debug_is_empty(
                    nested,
                    &effective_inherited_debug_groups(nested, inherited_groups),
                )
            })
        {
            return false;
        }
        if let Some(rules) = value.downcast_ref::<ResponsiveSelectors>()
            && rules.iter().any(|(_, nested)| {
                !style_debug_is_empty(
                    nested,
                    &effective_inherited_debug_groups(nested, inherited_groups),
                )
            })
        {
            return false;
        }
    }

    true
}

fn debug_name_cell(name: String, is_direct: bool, indent: usize) -> AnyView {
    let indent = (indent as f64) * 16.0;
    let name = if is_direct {
        Label::new(name).into_any()
    } else {
        Stack::new()
            .children((
                "Inherited".style(|s| {
                    s.margin_right(5.0)
                        .border(1.)
                        .border_radius(5.0)
                        .with_theme(|s, t| s.color(t.text_muted()).border_color(t.border()))
                        .padding_horiz(4.0)
                        .with::<FontSize>(|s, fs| s.font_size(fs.map(|fs| fs * 0.8)))
                }),
                Label::new(name),
            ))
            .style(|s| s.items_center().gap(6.0))
            .into_any()
    };
    Stack::new()
        .children(name)
        .style(move |s| {
            s.padding_left(indent)
                .min_width(170.)
                .padding_right(5.0)
                .flex_direction(FlexDirection::RowReverse)
        })
        .into_any()
}

fn style_debug_prop_row(
    style: &Style,
    prop: StylePropRef,
    value: &Rc<dyn std::any::Any>,
    is_direct: bool,
    indent: usize,
) -> StyleDebugRow {
    let style = style.clone();
    let value = value.clone();
    let name = short_style_name(&format!("{:?}", prop.key));
    StyleDebugRow {
        render: Rc::new(move |_| {
            let mut value_view = prop
                .info()
                .stored_value(&*value)
                .and_then(value_swatch)
                .unwrap_or_else(|| Label::new(prop.info().debug_any(&*value)).into_any());

            if let Some(transition) = style
                .get_raw(prop.info().transition_key())
                .and_then(|v| v.downcast_ref::<Transition>())
            {
                value_view = Stack::vertical()
                    .children((
                        value_view,
                        Stack::new()
                            .children((
                                "Transition".style(|s| {
                                    s.margin_top(4.0)
                                        .margin_right(5.0)
                                        .border(1.)
                                        .border_radius(5.0)
                                        .padding_horiz(4.0)
                                        .with_theme(|s, t| {
                                            s.color(t.text_muted()).border_color(t.border())
                                        })
                                        .with::<FontSize>(|s, fs| {
                                            s.font_size(fs.map(|fs| fs * 0.8))
                                        })
                                }),
                                transition_swatch(transition),
                            ))
                            .style(|s| s.items_center().gap(6.0)),
                    ))
                    .into_any();
            }

            Stack::new()
                .children((debug_name_cell(name.clone(), is_direct, indent), value_view))
                .style(|s| s.items_center().width_full().padding_vert(4.0).gap(8.0))
                .into_any()
        }),
        is_empty: false,
    }
}

fn style_debug_group_row<V>(
    name: String,
    value_view: V,
    is_direct: bool,
    indent: usize,
) -> StyleDebugRow
where
    V: Fn() -> AnyView + 'static,
{
    StyleDebugRow {
        render: Rc::new(move |_| {
            Stack::new()
                .children((
                    debug_name_cell(name.clone(), is_direct, indent),
                    value_view(),
                ))
                .style(|s| s.items_center().width_full().padding_vert(4.0).gap(8.0))
                .into_any()
        }),
        is_empty: false,
    }
}

fn style_debug_section(title: String, child: StyleDebugRow, indent: usize) -> StyleDebugRow {
    let expanded = RwSignal::new(false);
    let title_text = title.clone();
    let child_is_empty = child.is_empty;
    let chevron = move || {
        if expanded.get() {
            Svg::new(
                r#"<svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor"><path d="M4.427 6.427l3.396 3.396a.25.25 0 00.354 0l3.396-3.396A.25.25 0 0011.396 6H4.604a.25.25 0 00-.177.427z"/></svg>"#,
            )
        } else {
            Svg::new(
                r#"<svg width="16" height="16" viewBox="0 0 16 16" fill="currentColor"><path d="M6.427 4.427l3.396 3.396a.25.25 0 010 .354l-3.396 3.396A.25.25 0 016 11.396V4.604a.25.25 0 01.427-.177z"/></svg>"#,
            )
        }
        .style(|s| s.size_full().with_theme(|s, t| s.color(t.text())))
    };

    StyleDebugRow {
        render: Rc::new(move |row_is_base| {
            let child_render = child.render.clone();
            Stack::vertical()
                .children((
                    Stack::new()
                        .children((
                            Stack::new()
                                .children(chevron)
                                .class(ButtonClass)
                                .style(|s| s.size(16.0, 16.0).padding(0.)),
                            Label::new(title_text.clone()).style(|s| {
                                s.font_bold()
                                    .cursor(CursorStyle::Pointer)
                                    .with_theme(|s, t| s.color(t.primary()))
                            }),
                            Label::new("empty")
                                .style(|s| {
                                    s.padding_horiz(6.0)
                                        .border(1.)
                                        .border_radius(999.0)
                                        .with_theme(|s, t| {
                                            s.color(t.text_muted()).border_color(t.border())
                                        })
                                        .with::<FontSize>(|s, fs| {
                                            s.font_size(fs.map(|fs| fs * 0.75))
                                        })
                                })
                                .style(move |s| s.apply_if(!child_is_empty, |s| s.hide())),
                        ))
                        .style(move |s| {
                            s.items_center()
                                .gap(6.0)
                                .padding_left((indent as f64) * 16.0)
                                .cursor(CursorStyle::Pointer)
                        })
                        .on_event_stop(crate::event::listener::Click, move |_cx, _event| {
                            expanded.update(|value| *value = !*value)
                        }),
                    Stack::new()
                        .children(move || {
                            if expanded.get() {
                                child_render(!row_is_base)
                                    .style(|s| s.padding_left(12.0))
                                    .into_any()
                            } else {
                                Empty::new().into_any()
                            }
                        })
                        .into_any(),
                ))
                .style(|s| s.gap(6.0).width_full().padding_vert(4.0))
                .into_any()
        }),
        is_empty: false,
    }
}

fn style_debug_sections(
    title: &str,
    children: Vec<StyleDebugRow>,
    indent: usize,
) -> Option<StyleDebugRow> {
    if children.is_empty() {
        return None;
    }

    Some(style_debug_section(
        title.to_string(),
        StyleDebugRow {
            render: Rc::new(move |start_with_base| style_debug_rows(&children, start_with_base)),
            is_empty: false,
        },
        indent,
    ))
}

fn style_debug_style_section(
    title: String,
    style: &Style,
    inherited_groups: &HashSet<StyleKey>,
    indent: usize,
) -> StyleDebugRow {
    let nested_inherited = effective_inherited_debug_groups(style, inherited_groups);
    style_debug_section(
        title,
        style_debug_body(style, None, &nested_inherited, indent + 1),
        indent,
    )
}

fn style_debug_prop_rows(
    style: &Style,
    direct_keys: Option<&HashSet<StyleKey>>,
    inherited_groups: &HashSet<StyleKey>,
    indent: usize,
) -> Vec<StyleDebugRow> {
    let mut rows: Vec<StyleDebugRow> = Vec::new();
    let mut hidden_props = HashSet::new();

    for (info, swatch) in style_debug_active_groups(style, inherited_groups) {
        let members = info.member_props();
        let present = members
            .iter()
            .copied()
            .filter(|key| style.contains_key(*key) && !hidden_props.contains(key))
            .collect::<Vec<_>>();
        if present.is_empty() {
            continue;
        }
        hidden_props.extend(present);
        if swatch(style).is_some() {
            let style = style.clone();
            rows.push(style_debug_group_row(
                short_style_name(info.name()),
                move || {
                    swatch(&style)
                        .unwrap_or_else(|| Label::new("empty").into_any())
                        .into_any()
                },
                true,
                indent,
            ));
        }
    }

    let mut props = style
        .entries()
        .filter_map(|(key, value)| match key.info {
            StyleKeyInfo::Prop(..) if !hidden_props.contains(key) => {
                Some((StylePropRef { key: *key }, value))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    props.sort_unstable_by_key(|(prop, _)| short_style_name(&format!("{:?}", prop.key)));

    for (prop, value) in props {
        let is_direct = direct_keys
            .as_ref()
            .is_none_or(|keys| keys.contains(&prop.key));
        rows.push(style_debug_prop_row(style, prop, value, is_direct, indent));
    }

    rows
}

fn style_debug_selector_rows(
    style: &Style,
    inherited_groups: &HashSet<StyleKey>,
    indent: usize,
) -> Vec<StyleDebugRow> {
    let mut selector_rows: Vec<StyleDebugRow> = Vec::new();
    let mut selectors = style
        .entries()
        .filter_map(|(key, value)| match key.info {
            StyleKeyInfo::Selector(selector) => Some((selector.debug_string(), value)),
            _ => None,
        })
        .collect::<Vec<_>>();
    selectors.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    for (name, value) in selectors {
        if let Some(nested_style) = value.downcast_ref::<Style>() {
            selector_rows.push(style_debug_style_section(
                name,
                nested_style,
                inherited_groups,
                indent,
            ));
        }
    }

    for (_, value) in style.entries() {
        if let Some(rules) = value.downcast_ref::<StructuralSelectors>() {
            for (selector, nested_style) in rules.iter() {
                selector_rows.push(style_debug_style_section(
                    format!("Structural: {selector:?}"),
                    nested_style,
                    inherited_groups,
                    indent,
                ));
            }
        }
        if let Some(rules) = value.downcast_ref::<ResponsiveSelectors>() {
            for (selector, nested_style) in rules.iter() {
                selector_rows.push(style_debug_style_section(
                    format!("Responsive: {selector:?}"),
                    nested_style,
                    inherited_groups,
                    indent,
                ));
            }
        }
    }

    selector_rows
}

fn style_debug_class_rows(
    style: &Style,
    inherited_groups: &HashSet<StyleKey>,
    indent: usize,
) -> Vec<StyleDebugRow> {
    let mut class_rows: Vec<StyleDebugRow> = Vec::new();
    let mut classes = style
        .entries()
        .filter_map(|(key, value)| match key.info {
            StyleKeyInfo::Class(info) => Some((short_style_name(info.name()), value)),
            _ => None,
        })
        .collect::<Vec<_>>();
    classes.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    for (name, value) in classes {
        if let Some(nested_style) = value.downcast_ref::<Style>() {
            class_rows.push(style_debug_style_section(
                name,
                nested_style,
                inherited_groups,
                indent,
            ));
        }
    }
    class_rows
}

fn style_debug_body(
    style: &Style,
    direct_keys: Option<&HashSet<StyleKey>>,
    inherited_groups: &HashSet<StyleKey>,
    indent: usize,
) -> StyleDebugRow {
    let style = style.clone();
    let inherited_groups = inherited_groups.clone();
    let is_empty = style_debug_is_empty(&style, &inherited_groups);
    let direct_keys = direct_keys.cloned();
    StyleDebugRow {
        render: Rc::new(move |start_with_base| {
            let mut rows =
                style_debug_prop_rows(&style, direct_keys.as_ref(), &inherited_groups, indent);
            if let Some(selectors_section) = style_debug_sections(
                "Selectors",
                style_debug_selector_rows(&style, &inherited_groups, indent),
                indent,
            ) {
                rows.push(selectors_section);
            }
            if let Some(classes_section) = style_debug_sections(
                "Classes",
                style_debug_class_rows(&style, &inherited_groups, indent),
                indent,
            ) {
                rows.push(classes_section);
            }

            if rows.is_empty() {
                return Label::new("empty")
                    .style(|s| s.with_theme(|s, t| s.color(t.text_muted())))
                    .into_any();
            }

            style_debug_rows(&rows, start_with_base)
        }),
        is_empty,
    }
}

fn style_debug_rows(rows: &[StyleDebugRow], start_with_base: bool) -> AnyView {
    Stack::vertical()
        .children(
            rows.iter()
                .enumerate()
                .map(|(idx, row)| {
                    let is_base = if start_with_base {
                        idx.is_multiple_of(2)
                    } else {
                        !idx.is_multiple_of(2)
                    };
                    (row.render)(is_base).style(move |s| {
                        s.width_full().padding_horiz(4.0).with_theme(move |s, t| {
                            s.apply_if(is_base, |s| s.background(t.bg_base()))
                                .apply_if(!is_base, |s| s.background(t.bg_elevated()))
                        })
                    })
                })
                .collect::<Vec<_>>(),
        )
        .style(|s| s.gap(4.0).width_full())
        .into_any()
}

/// The inspector's panel for `style`: its props with their swatches, its selectors and its
/// classes. Props set in `direct_style` are shown as direct; the rest as inherited.
pub(crate) fn style_debug_view(style: &Style, direct_style: Option<&Style>) -> AnyView {
    let direct_keys = direct_style.map(|style| style.keys().collect::<HashSet<_>>());
    let style = style.clone();
    let inherited_groups = effective_inherited_debug_groups(&style, &HashSet::new());
    let selected_tab = RwSignal::new(0);
    let tab_item = move |name, index| {
        Label::new(name)
            .class(TabSelectorClass)
            .action(move || selected_tab.set(index))
            .style(move |s| s.set_selected(selected_tab.get() == index))
    };
    let tabs = Stack::horizontal()
        .children((
            tab_item("View Style", 0),
            tab_item("Selectors", 1),
            tab_item("Classes", 2),
        ))
        .style(|s| s.with_theme(|s, t| s.background(t.bg_base())));
    let direct_keys_for_body = direct_keys.clone();
    let style_for_body = style.clone();
    let style_for_selectors = style.clone();
    let style_for_classes = style.clone();
    Stack::vertical()
        .children((
            tabs,
            Tab::new(
                move || Some(selected_tab.get()),
                move || [0, 1, 2],
                |it| *it,
                move |it| match it {
                    0 => {
                        let rows = style_debug_prop_rows(
                            &style_for_body,
                            direct_keys_for_body.as_ref(),
                            &inherited_groups,
                            0,
                        );
                        if rows.is_empty() {
                            Label::new("empty")
                                .style(|s| s.with_theme(|s, t| s.color(t.text_muted())))
                                .into_any()
                        } else {
                            style_debug_rows(&rows, true)
                        }
                    }
                    1 => {
                        let rows =
                            style_debug_selector_rows(&style_for_selectors, &inherited_groups, 0);
                        if rows.is_empty() {
                            Label::new("empty")
                                .style(|s| s.with_theme(|s, t| s.color(t.text_muted())))
                                .into_any()
                        } else {
                            style_debug_rows(&rows, true)
                        }
                    }
                    2 => {
                        let rows = style_debug_class_rows(&style_for_classes, &inherited_groups, 0);
                        if rows.is_empty() {
                            Label::new("empty")
                                .style(|s| s.with_theme(|s, t| s.color(t.text_muted())))
                                .into_any()
                        } else {
                            style_debug_rows(&rows, true)
                        }
                    }
                    _ => Label::new("empty").into_any(),
                },
            ),
        ))
        .style(|s| s.width_full().gap(6.0))
        .into_any()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashSet;
    use std::rc::Rc;

    use std::cell::Cell;
    use std::time::Duration;

    use peniko::Brush;
    use peniko::color::palette;

    use crate::IntoView;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::inspector::{register_group_swatch, register_value_swatch};
    use crate::style::*;
    use crate::text::{FontStyle as TextFontStyle, FontWeight as TextFontWeight};
    use crate::views::Empty;
    use crate::{prop, style_debug_group};

    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct Swatch(u8);
    impl StylePropValue for Swatch {}

    prop!(SwatchA: Swatch {} = Swatch(0));
    prop!(SwatchB: Swatch {} = Swatch(0));
    style_debug_group!(SwatchGroup, members = [SwatchA, SwatchB]);

    fn swatch_group_style() -> Style {
        Style::new()
            .debug_group(SwatchGroup)
            .set(SwatchA, Swatch(1))
            .set(SwatchB, Swatch(2))
    }

    #[test]
    fn registered_group_gets_its_swatch_as_one_row() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let seen_in_swatch = seen.clone();
        register_group_swatch::<SwatchGroup>(move |style| {
            seen_in_swatch.borrow_mut().push(style.get(SwatchA));
            Some(Empty::new().into_any())
        });
        let style = swatch_group_style();

        let swatch = group_swatch(SwatchGroup::key()).expect("registered group swatch");
        assert!(swatch(&style).is_some());
        assert_eq!(*seen.borrow(), [Swatch(1)]);

        let rows = style_debug_prop_rows(&style, None, &HashSet::new(), 0);
        assert_eq!(rows.len(), 1, "the group's row, with its members hidden");
    }

    #[test]
    fn unregistered_group_shows_its_members_as_rows() {
        let style = swatch_group_style();

        assert!(group_swatch(SwatchGroup::key()).is_none());
        let rows = style_debug_prop_rows(&style, None, &HashSet::new(), 0);
        assert_eq!(rows.len(), 2, "one row per member prop");
    }

    #[test]
    fn labels_name_style_items_bare_and_app_items_in_full() {
        let label = |key: StyleKey| short_style_name(&format!("{key:?}"));

        assert_eq!(label(Background::key()), "Background");
        assert_eq!(label(SelectionColor::key()), "SelectionColor");
        assert_eq!(
            label(crate::style::theme::HoverTargetClass::key()),
            "HoverTargetClass"
        );
        assert_eq!(
            label(SwatchA::key()),
            "floem::inspector::style_view::tests::SwatchA"
        );
        assert_eq!(
            label(SwatchGroup::key()),
            "floem::inspector::style_view::tests::SwatchGroup"
        );
    }

    #[derive(Clone, Debug, PartialEq)]
    struct PanelValue(u8);
    impl StylePropValue for PanelValue {}

    prop!(PanelProp: PanelValue {} = PanelValue(0));
    prop!(PanelMember: PanelValue {} = PanelValue(0));
    style_debug_group!(PanelGroup, members = [PanelMember]);

    /// Sets each prop to its default value, so the style holds an entry for every one of them.
    macro_rules! set_defaults {
        ($style:expr; $($prop:ty),* $(,)?) => {
            $style$(.set(<$prop>::default(), <$prop as StyleProp>::default_value()))*
        };
    }

    fn every_builtin_prop() -> Style {
        set_defaults!(Style::new();
            DisplayProp,
            PositionProp,
            Width,
            Height,
            MinWidth,
            MinHeight,
            MaxWidth,
            MaxHeight,
            FlexDirectionProp,
            FlexWrapProp,
            FlexGrow,
            FlexShrink,
            FlexBasis,
            JustifyContentProp,
            JustifyItemsProp,
            BoxSizingProp,
            JustifySelf,
            AlignItemsProp,
            AlignContentProp,
            GridTemplateRows,
            GridTemplateColumns,
            GridAutoRows,
            GridAutoColumns,
            GridAutoFlow,
            GridRow,
            GridColumn,
            AlignSelf,
            OutlineColor,
            Outline,
            OutlineProgress,
            BorderProgress,
            BorderLeft,
            BorderTop,
            BorderRight,
            BorderBottom,
            BorderLeftColor,
            BorderTopColor,
            BorderRightColor,
            BorderBottomColor,
            BorderTopLeftRadius,
            BorderTopRightRadius,
            BorderBottomLeftRadius,
            BorderBottomRightRadius,
            PaddingLeft,
            PaddingTop,
            PaddingRight,
            PaddingBottom,
            MarginLeft,
            MarginTop,
            MarginRight,
            MarginBottom,
            InsetLeft,
            InsetTop,
            InsetRight,
            InsetBottom,
            PointerEventsProp,
            ZIndex,
            Cursor,
            TextColor,
            Background,
            Foreground,
            BoxShadowProp,
            FontSize,
            FontFamily,
            FontWeight,
            FontStyle,
            CursorColor,
            SelectionCornerRadius,
            Selectable,
            TextOverflowProp,
            TextAlignProp,
            LineHeight,
            AspectRatio,
            ObjectFitProp,
            ObjectPositionProp,
            ColumnGap,
            RowGap,
            ScrollbarWidth,
            OverflowX,
            OverflowY,
            ScaleX,
            ScaleY,
            TranslateX,
            TranslateY,
            Rotation,
            RotateAbout,
            ScaleAbout,
            Transform,
            Opacity,
            Selected,
            Disabled,
            Focusable,
        )
    }

    #[test]
    fn style_panel_builds_a_row_for_every_builtin_prop() {
        let swatches = Rc::new(Cell::new(0));
        let counted = swatches.clone();
        register_value_swatch::<PanelValue>(move |_| {
            counted.set(counted.get() + 1);
            None
        });
        let group_swatches = Rc::new(Cell::new(0));
        let group_counted = group_swatches.clone();
        register_group_swatch::<PanelGroup>(move |_| {
            group_counted.set(group_counted.get() + 1);
            None
        });

        let blue = palette::css::BLUE;
        let style = every_builtin_prop()
            .background(blue)
            .color(blue)
            .border(2.0)
            .border_color(Brush::Solid(blue))
            .border_radius(4.0)
            .padding(6.0)
            .margin(8.0)
            .outline_color(blue)
            .font_weight(TextFontWeight::BOLD)
            .font_style(TextFontStyle::Italic)
            .box_shadow_blur(3.0)
            .box_shadow_color(blue)
            .transition(Background, Transition::linear(Duration::from_millis(100)))
            .debug_group(PanelGroup)
            .set(PanelProp, PanelValue(1))
            .set(PanelMember, PanelValue(2));

        let root = TestRoot::new();
        let panel = style_debug_view(&style, None);
        let mut harness = HeadlessHarness::new_with_size(root, panel, 800.0, 4000.0);
        harness.rebuild();

        assert!(
            swatches.get() > 0,
            "the app prop's row was never built, so the panel's prop rows did not render"
        );
        assert!(
            group_swatches.get() > 0,
            "the app group's row was never built"
        );
    }

    #[derive(Clone, PartialEq)]
    struct Shade(u8);
    impl std::fmt::Debug for Shade {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "shade {}", self.0)
        }
    }
    impl StylePropValue for Shade {}

    prop!(ShadeA: Shade {} = Shade(0));
    prop!(ShadeB: Shade {} = Shade(0));
    prop!(Loose: Shade {} = Shade(0));
    style_debug_group!(ShadeGroup, members = [ShadeA, ShadeB]);
    style_debug_group!(
        InheritedShadeGroup,
        inherited = inherited,
        members = [ShadeA, ShadeB]
    );
    crate::style_class!(ShadeClass);

    fn shade_members() -> Style {
        Style::new().set(ShadeA, Shade(1)).set(ShadeB, Shade(2))
    }

    fn active_group_names(style: &Style, inherited: &HashSet<StyleKey>) -> Vec<&'static str> {
        style_debug_active_groups(style, inherited)
            .into_iter()
            .map(|(info, _)| info.name())
            .collect()
    }

    /// The text of every label `view` builds.
    fn label_texts(build: impl FnOnce() -> AnyView) -> Vec<String> {
        fn walk(harness: &HeadlessHarness, id: crate::ViewId, out: &mut Vec<String>) {
            let name = crate::View::debug_name(&**harness.get_view(id).borrow()).into_owned();
            if let Some(text) = name.strip_prefix("Label: ") {
                out.push(text.trim_matches('"').to_string());
            }
            for child in id.children() {
                walk(harness, child, out);
            }
        }
        let root = TestRoot::new();
        let harness = HeadlessHarness::new_with_size(root, build(), 800.0, 800.0);
        let mut texts = Vec::new();
        walk(&harness, harness.root_id(), &mut texts);
        texts
    }

    fn row_labels(row: &StyleDebugRow) -> Vec<String> {
        label_texts(|| (row.render)(true))
    }

    #[test]
    fn a_turned_off_group_is_not_active_and_its_members_show_as_rows() {
        register_group_swatch::<ShadeGroup>(|_| Some(Empty::new().into_any()));
        let style = shade_members().unset_debug_group(ShadeGroup);

        assert!(active_group_names(&style, &HashSet::new()).is_empty());
        let rows = style_debug_prop_rows(&style, None, &HashSet::new(), 0);
        assert_eq!(rows.len(), 2, "one row per member prop");
    }

    #[test]
    fn an_inherited_group_is_active_unless_the_style_names_it() {
        register_group_swatch::<InheritedShadeGroup>(|_| Some(Empty::new().into_any()));
        let inherited = HashSet::from([InheritedShadeGroup::key()]);
        let name = std::any::type_name::<InheritedShadeGroup>();

        assert_eq!(
            active_group_names(&shade_members(), &inherited),
            [name],
            "inherited and not named by the style"
        );
        assert!(
            active_group_names(
                &shade_members().unset_debug_group(InheritedShadeGroup),
                &inherited
            )
            .is_empty(),
            "inherited but turned off by the style"
        );
    }

    #[test]
    fn only_an_inherited_group_passes_to_nested_styles() {
        let style = Style::new()
            .debug_group(InheritedShadeGroup)
            .debug_group(ShadeGroup);

        let groups = effective_inherited_debug_groups(&style, &HashSet::new());
        assert_eq!(groups, HashSet::from([InheritedShadeGroup::key()]));
    }

    #[test]
    fn a_group_with_no_member_set_gets_no_row() {
        register_group_swatch::<ShadeGroup>(|_| Some(Empty::new().into_any()));
        let style = Style::new().debug_group(ShadeGroup).set(Loose, Shade(3));

        let rows = style_debug_prop_rows(&style, None, &HashSet::new(), 0);
        assert_eq!(rows.len(), 1, "only the loose prop's row");
    }

    #[test]
    fn a_style_is_empty_when_nothing_in_it_would_show() {
        let empty = |style: Style| style_debug_is_empty(&style, &HashSet::new());

        assert!(empty(Style::new()), "no entries");
        assert!(
            empty(Style::new().debug_group(ShadeGroup)),
            "a group turned on with none of its members set"
        );
        assert!(empty(Style::new().hover(|s| s)), "an empty selector map");
        assert!(!empty(Style::new().set(Loose, Shade(1))), "a prop");
        assert!(
            !empty(Style::new().hover(|s| s.set(Loose, Shade(1)))),
            "a selector map with a prop"
        );
        assert!(
            !empty(Style::new().class(ShadeClass, |s| s.set(Loose, Shade(1)))),
            "a class map with a prop"
        );
        assert!(
            !empty(Style::new().first_child(|s| s.set(Loose, Shade(1)))),
            "a structural selector map with a prop"
        );
        assert!(
            !empty(
                Style::new().responsive(crate::responsive::ScreenSize::LG, |s| {
                    s.set(Loose, Shade(1))
                })
            ),
            "a responsive map with a prop"
        );
    }

    #[test]
    fn a_group_whose_swatch_shows_nothing_leaves_its_style_empty() {
        register_group_swatch::<ShadeGroup>(|_| None);
        let style = shade_members().debug_group(ShadeGroup);

        assert!(style_debug_is_empty(&style, &HashSet::new()));
        assert!(style_debug_prop_rows(&style, None, &HashSet::new(), 0).is_empty());
    }

    #[test]
    fn rows_are_labelled_with_their_class_group_and_value() {
        register_group_swatch::<ShadeGroup>(|_| Some(Empty::new().into_any()));
        let style = Style::new().class(ShadeClass, |s| s.set(Loose, Shade(1)));
        let class_rows = style_debug_class_rows(&style, &HashSet::new(), 0);
        assert_eq!(class_rows.len(), 1);
        assert!(
            row_labels(&class_rows[0]).contains(&std::any::type_name::<ShadeClass>().to_string()),
            "class row labels: {:?}",
            row_labels(&class_rows[0])
        );

        TestRoot::new();
        let style = shade_members().debug_group(ShadeGroup);
        let group_rows = style_debug_prop_rows(&style, None, &HashSet::new(), 0);
        assert_eq!(group_rows.len(), 1);
        assert!(
            row_labels(&group_rows[0]).contains(&std::any::type_name::<ShadeGroup>().to_string()),
            "group row labels: {:?}",
            row_labels(&group_rows[0])
        );

        let style = Style::new().set(Loose, Shade(7));
        let prop_rows = style_debug_prop_rows(&style, None, &HashSet::new(), 0);
        assert_eq!(prop_rows.len(), 1);
        assert!(
            row_labels(&prop_rows[0]).contains(&"shade 7".to_string()),
            "value row labels: {:?}",
            row_labels(&prop_rows[0])
        );
    }

    #[test]
    fn each_structural_selector_gets_a_row() {
        let style = Style::new()
            .first_child(|s| s.set(Loose, Shade(1)))
            .last_child(|s| s.set(Loose, Shade(2)));

        let rows = style_debug_selector_rows(&style, &HashSet::new(), 0);
        assert_eq!(rows.len(), 2);
    }
}
