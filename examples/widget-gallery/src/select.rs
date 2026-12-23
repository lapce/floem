//! A list to select from, out of floem's stacks. The selection is a signal of the caller.

use floem::{
    accesskit::Role,
    event::{EventCx, EventPropagation, KeyEvent},
    prelude::*,
    reactive::Effect,
    style::Style,
    style_class,
    ui_events::keyboard::{Key, NamedKey},
};

style_class!(pub SelectRow);

/// `rows` with the one `selected` says shown as selected and scrolled into view.
pub fn select_list<V: IntoView + 'static>(
    rows: impl IntoIterator<Item = V>,
    selected: RwSignal<Option<usize>>,
) -> Stack {
    let rows: Vec<_> = rows
        .into_iter()
        .enumerate()
        .map(|(index, row)| select_row(row, index, selected).into_any())
        .collect();
    let ids: Vec<_> = rows.iter().map(|row| row.id()).collect();
    let len = rows.len();
    Effect::new(move |_| {
        if let Some(row) = selected.get().and_then(|index| ids.get(index)) {
            row.scroll_to(None);
        }
    });
    Stack::vertical()
        .children(rows)
        .accessible_role(Role::ListBox)
        .on_event(listener::KeyDown, select_by_key(selected, move || len))
        .style(select_look)
}

/// Row `index` of a list: a click selects it.
pub fn select_row(
    row: impl IntoView + 'static,
    index: usize,
    selected: RwSignal<Option<usize>>,
) -> impl IntoView {
    let is_selected = move || selected.get() == Some(index);
    row.class(SelectRow)
        .style(move |s| s.set_selected(is_selected()))
        .semantics(move |node| {
            node.set_role(Role::ListBoxOption);
            node.set_selected(is_selected());
        })
        .on_event_stop(listener::Click, move |_, _| selected.set(Some(index)))
}

/// Moves the selection by the arrow keys, Home and End, in a list of `len` rows.
pub fn select_by_key(
    selected: RwSignal<Option<usize>>,
    len: impl Fn() -> usize + 'static,
) -> impl Fn(&mut EventCx, &KeyEvent) -> EventPropagation + 'static {
    move |_, KeyEvent { event, .. }| {
        let Some(last) = len().checked_sub(1) else {
            return EventPropagation::Continue;
        };
        let current = selected.get_untracked().filter(|row| *row <= last);
        selected.set(Some(match &event.key {
            Key::Named(NamedKey::Home) => 0,
            Key::Named(NamedKey::End) => last,
            Key::Named(NamedKey::ArrowDown) => current.map_or(0, |row| last.min(row + 1)),
            Key::Named(NamedKey::ArrowUp) => current.map_or(last, |row| row.saturating_sub(1)),
            _ => return EventPropagation::Continue,
        }));
        EventPropagation::Stop
    }
}

/// The looks of a list and of each [`SelectRow`] in it.
pub fn select_look(s: Style) -> Style {
    s.theme_focus().class(SelectRow, |s| {
        s.theme_hover()
            .theme_selected()
            .with_theme(|s, t| s.border_radius(t.border_radius()).padding_left(t.padding()))
            .items_center()
    })
}
