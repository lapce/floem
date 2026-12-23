use floem::accesskit::Role;
use floem::event::{EventPropagation, KeyEvent};
use floem::prelude::*;
use floem::ui_events::keyboard::{Key, NamedKey};

/// A list of `names` with one of them selected. Enter opens it.
pub fn select_list(
    names: RwSignal<Vec<String>>,
    selected: RwSignal<Option<usize>>,
    open: impl Fn(usize) + 'static,
) -> impl IntoView {
    let row = move |(index, name): (usize, String)| {
        let is_selected = move || selected.get() == Some(index);
        Label::new(name)
            .style(move |s| {
                s.height(24)
                    .flex_shrink(0.0_f32)
                    .selectable(false)
                    .focus_none()
                    .theme_hover()
                    .theme_selected()
                    .set_selected(is_selected())
            })
            .semantics(move |node| {
                node.set_role(Role::ListBoxOption);
                node.set_selected(is_selected());
            })
            .on_event_stop(listener::Click, move |_, _| selected.set(Some(index)))
    };

    let list = VirtualStack::with_view(move || names.enumerate(), row)
        .scroll_to_item(move || selected.get())
        .accessible_role(Role::ListBox)
        .style(|s| s.width_full().theme_focus())
        .on_event(listener::KeyDown, move |_, KeyEvent { event, .. }| {
            let Some(last) = names.with_untracked(Vec::len).checked_sub(1) else {
                return EventPropagation::Continue;
            };
            let current = selected.get_untracked().filter(|row| *row <= last);
            let to = match &event.key {
                Key::Named(NamedKey::Home) => 0,
                Key::Named(NamedKey::End) => last,
                Key::Named(NamedKey::ArrowDown) => current.map_or(0, |row| last.min(row + 1)),
                Key::Named(NamedKey::ArrowUp) => current.map_or(last, |row| row.saturating_sub(1)),
                Key::Named(NamedKey::Enter) => {
                    if let Some(row) = current {
                        open(row);
                    }
                    return EventPropagation::Stop;
                }
                _ => return EventPropagation::Continue,
            };
            selected.set(Some(to));
            EventPropagation::Stop
        });

    Scroll::new(list).style(|s| s.size(200, 100).theme_border())
}
