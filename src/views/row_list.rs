//! The list to select from in a dropdown and in the inspector.

use std::rc::Rc;

use floem_reactive::{Effect, RwSignal, SignalGet, SignalUpdate};
use ui_events::keyboard::{Key, NamedKey};

use crate::{
    ViewId,
    event::{EventPropagation, KeyEvent, listener},
    prelude::*,
    style::{Style, StyleCx, recalc::StyleReason},
    style_class,
};

style_class!(
    /// A list of the inspector, whose rows have [`RowClass`].
    pub(crate) RowListClass
);
style_class!(pub(crate) RowClass);

/// The selection changed from this one.
struct SelectionChanged(Option<usize>);

struct Row {
    id: ViewId,
    index: usize,
    selection: RwSignal<Option<usize>>,
    child: ViewId,
}

/// A column of rows, of which one can be selected: by a click, the arrow keys, Home and End. A
/// click on a row accepts it, and so do Enter and Space for the selected one.
pub(crate) struct RowList {
    id: ViewId,
    selection: RwSignal<Option<usize>>,
}

impl RowList {
    #[cfg_attr(debug_assertions, track_caller)]
    pub(crate) fn new<V: IntoView + 'static>(
        rows: impl IntoIterator<Item = V>,
        selection: RwSignal<Option<usize>>,
        on_accept: impl Fn(usize) + 'static,
    ) -> Self {
        let list_id = ViewId::new();
        let on_accept: Rc<dyn Fn(usize)> = Rc::new(on_accept);
        let children: Vec<_> = rows
            .into_iter()
            .enumerate()
            .map(|(index, view)| {
                let id = ViewId::new();
                let view = view.into_view();
                let child = view.id();
                id.set_children([view]);
                // For `.even()` and `.odd()` to count the rows of the list.
                child.set_style_parent(list_id);
                let on_accept = on_accept.clone();
                Row {
                    id,
                    index,
                    selection,
                    child,
                }
                .on_event_stop(listener::Click, move |_, _| {
                    if selection.get_untracked() != Some(index) {
                        selection.set(Some(index));
                    }
                    on_accept(index);
                })
                .into_any()
            })
            .collect();
        let len = children.len();
        list_id.set_children_vec(children);
        Effect::new(move |before: Option<Option<usize>>| {
            let new = selection.get();
            let old = before.flatten();
            if old != new {
                // Deferred, for a list that opens with a selection: it has no layout to scroll in yet.
                list_id.update_state_deferred(SelectionChanged(old));
            }
            new
        });
        RowList {
            id: list_id,
            selection,
        }
        .on_event(listener::KeyDown, move |_, KeyEvent { event, .. }| {
            let Key::Named(key) = event.key else {
                return EventPropagation::Continue;
            };
            let to = match (key, selection.get_untracked()) {
                (NamedKey::Home, _) | (NamedKey::ArrowDown, None) => 0,
                (NamedKey::End, _) | (NamedKey::ArrowUp, None) => len.saturating_sub(1),
                (NamedKey::ArrowDown, Some(row)) => row + 1,
                (NamedKey::ArrowUp, Some(row)) => row.saturating_sub(1),
                _ => return EventPropagation::Continue,
            };
            if to < len && selection.get_untracked() != Some(to) {
                selection.set(Some(to));
            }
            EventPropagation::Stop
        })
        .on_event_stop(listener::Click, move |_, _| {
            if let Some(row) = selection.get_untracked() {
                on_accept(row);
            }
        })
    }
}

impl View for RowList {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_style(&self) -> Option<Style> {
        Some(Style::new().flex_col())
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::ListBox);
    }

    fn update(&mut self, _cx: &mut crate::context::UpdateCx, state: Box<dyn std::any::Any>) {
        let Ok(before) = state.downcast::<SelectionChanged>() else {
            return;
        };
        let rows = self.id.children();
        let row = |selection: Option<usize>| rows.get(selection?);
        if let Some(row) = row(self.selection.get_untracked()) {
            row.request_style(StyleReason::style_pass());
            row.scroll_to(None);
        }
        if let Some(row) = row(before.0) {
            row.request_style(StyleReason::style_pass());
        }
    }
}

impl View for Row {
    fn id(&self) -> ViewId {
        self.id
    }

    fn view_style(&self) -> Option<Style> {
        Some(Style::new().flex_col())
    }

    fn debug_name(&self) -> std::borrow::Cow<'static, str> {
        "List Item".into()
    }

    fn semantics(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::ListBoxOption);
        node.set_selected(self.selection.get() == Some(self.index));
    }

    fn style_pass(&mut self, _cx: &mut StyleCx<'_>) {
        if self.selection.get_untracked() == Some(self.index) {
            self.child.parent_set_selected();
        } else {
            self.child.parent_clear_selected();
        }
    }
}

#[cfg(test)]
mod tests {
    use ui_events::keyboard::{Code, Modifiers};

    use super::*;
    use crate::{headless::HeadlessHarness, view::HasViewId};

    #[test]
    fn a_row_a_key_selects_is_scrolled_into_view() {
        let selection = RwSignal::new(None);
        let mut ids = Vec::new();
        let mut list = None;
        let mut harness = HeadlessHarness::open(
            |_| {
                let rows: Vec<_> = (0..30)
                    .map(|_| Empty::new().style(|s| s.size(50.0, 20.0).flex_shrink(0.0)))
                    .collect();
                ids.extend(rows.iter().map(|row| row.view_id()));
                let rows = RowList::new(rows, selection, |_| {}).style(|s| s.focusable());
                list = Some(rows.view_id());
                Scroll::new(rows).style(|s| s.size(50.0, 100.0))
            },
            (100.0, 100.0),
        );
        harness.settle().unwrap();
        list.unwrap().request_focus();
        harness.settle().unwrap();
        for (key, code, row, y) in [
            (NamedKey::End, Code::End, 29, 80.0),
            (NamedKey::ArrowUp, Code::ArrowUp, 28, 60.0),
            (NamedKey::Home, Code::Home, 0, 0.0),
        ] {
            harness.key_press(Key::Named(key), code, Modifiers::empty());
            harness.settle().unwrap();
            assert_eq!(selection.get_untracked(), Some(row), "{key:?}");
            let top = ids[row].visual_rect_no_clip().y0;
            assert_eq!(top, y, "{key:?}");
        }
    }

    /// The window hands on all events that wait, and updates the views then.
    #[test]
    fn enter_right_after_end_accepts_the_last_row() {
        let (selection, accepted) = (RwSignal::new(None), RwSignal::new(Vec::new()));
        let (mut harness, list) = three_rows(selection, accepted, RwSignal::new(Vec::new()));
        list.request_focus();
        harness.settle().unwrap();
        harness.queue_events(true);
        for (key, code) in [(NamedKey::End, Code::End), (NamedKey::Enter, Code::Enter)] {
            harness.key_press(Key::Named(key), code, Modifiers::empty());
        }
        harness.queue_events(false);
        harness.settle().unwrap();
        assert_eq!(accepted.get_untracked(), [2]);
    }

    #[test]
    fn the_wheel_right_after_a_click_on_a_row_that_is_cut_scrolls() {
        let selection = RwSignal::new(None);
        let mut ids = Vec::new();
        let mut harness = HeadlessHarness::open(
            |_| {
                let rows: Vec<_> = (0..30)
                    .map(|_| Empty::new().style(|s| s.size(50.0, 20.0).flex_shrink(0.0)))
                    .collect();
                ids.extend(rows.iter().map(|row| row.view_id()));
                Scroll::new(RowList::new(rows, selection, |_| {})).style(|s| s.size(50.0, 90.0))
            },
            (100.0, 100.0),
        );
        harness.settle().unwrap();
        harness.queue_events(true);
        harness.click(25.0, 85.0);
        harness.scroll(25.0, 50.0, 0.0, -200.0);
        harness.scroll(25.0, 50.0, 0.0, -20.0);
        harness.queue_events(false);
        harness.settle().unwrap();
        assert_eq!(selection.get_untracked(), Some(4));
        let top = ids[0].visual_rect_no_clip().y0;
        assert_eq!(top, -230.0, "10 for the row and 220 by the wheel");
    }

    /// Three rows of 50 by 20, in a view that notes the keys which reach it.
    fn three_rows(
        selection: RwSignal<Option<usize>>,
        accepted: RwSignal<Vec<usize>>,
        keys: RwSignal<Vec<Key>>,
    ) -> (HeadlessHarness, ViewId) {
        let mut list = None;
        let mut harness = HeadlessHarness::open(
            |_| {
                let rows = (0..3).map(|_| Empty::new().style(|s| s.size(50.0, 20.0)));
                let rows = RowList::new(rows, selection, move |row| {
                    accepted.update(|accepted| accepted.push(row));
                });
                let rows = rows.style(|s| s.focusable());
                list = Some(rows.view_id());
                Stack::new()
                    .children(rows)
                    .on_event_cont(listener::KeyDown, move |_, key| {
                        keys.update(|keys| keys.push(key.event.key.clone()));
                    })
            },
            (100.0, 100.0),
        );
        harness.settle().unwrap();
        (harness, list.unwrap())
    }

    #[test]
    fn a_click_selects_the_row_and_accepts_it() {
        let (selection, accepted) = (RwSignal::new(None), RwSignal::new(Vec::new()));
        let (mut harness, _) = three_rows(selection, accepted, RwSignal::new(Vec::new()));
        for row in [1, 2, 2, 0] {
            harness.click(25.0, 10.0 + 20.0 * row as f64);
            harness.settle().unwrap();
            assert_eq!(selection.get_untracked(), Some(row));
        }
        assert_eq!(accepted.get_untracked(), [1, 2, 2, 0]);
    }

    #[test]
    fn a_key_the_list_has_no_use_for_goes_on() {
        let keys = RwSignal::new(Vec::new());
        let (mut harness, list) = three_rows(RwSignal::new(None), RwSignal::new(Vec::new()), keys);
        list.request_focus();
        harness.settle().unwrap();
        for (key, code) in [
            (NamedKey::ArrowDown, Code::ArrowDown),
            (NamedKey::Escape, Code::Escape),
        ] {
            harness.key_press(Key::Named(key), code, Modifiers::empty());
        }
        assert_eq!(keys.get_untracked(), [Key::Named(NamedKey::Escape)]);
    }

    #[test]
    fn a_screen_reader_is_told_which_row_is_selected() {
        let selection = RwSignal::new(Some(1));
        let (mut harness, list) = three_rows(
            selection,
            RwSignal::new(Vec::new()),
            RwSignal::new(Vec::new()),
        );
        for row in [1, 2] {
            selection.set(Some(row));
            harness.settle().unwrap();
            let selected = list.children().into_iter().map(|row| {
                let mut node = accesskit::Node::new(accesskit::Role::Unknown);
                View::semantics(&*row.view().borrow(), &mut node);
                assert_eq!(node.role(), accesskit::Role::ListBoxOption);
                node.is_selected()
            });
            let expected = [0, 1, 2].map(|at| Some(at == row));
            assert_eq!(selected.collect::<Vec<_>>(), expected);
        }
    }
}
