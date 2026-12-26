//! A todo list kept in a `floem_store` store: items reached by key, a nested settings struct,
//! a detail pane for the selected item, and a reload that patches the list.

use floem::{
    peniko::color::palette,
    prelude::*,
    reactive::{SignalGet, SignalUpdate},
    views::{Button, Checkbox, Label, Stack, TextInput},
};
use floem_store::Store;

#[derive(Store, Clone, Debug, PartialEq)]
pub struct Todo {
    #[store(key, rename = key)]
    pub id: u32,
    pub title: String,
    pub done: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Filter {
    All,
    Open,
    Done,
}

#[derive(Store, Clone, Debug, PartialEq)]
pub struct Settings {
    pub filter: Filter,
    pub show_count: bool,
}

#[derive(Store, Clone, Debug, PartialEq)]
pub struct App {
    pub todos: Vec<Todo>,
    pub settings: Settings,
    pub selected: Option<u32>,
    pub next_id: u32,
}

impl App {
    pub fn sample() -> App {
        let todos: Vec<Todo> = ["Buy milk", "Write the report", "Call the plumber"]
            .into_iter()
            .zip(1..)
            .map(|(title, id)| Todo {
                id,
                title: title.into(),
                done: false,
            })
            .collect();
        App {
            next_id: todos.len() as u32 + 1,
            todos,
            settings: Settings {
                filter: Filter::All,
                show_count: true,
            },
            selected: None,
        }
    }
}

/// Adds a todo titled `title`, returning its id.
pub fn add(app: Store<App>, title: String) -> u32 {
    let id = app.next_id().get_untracked();
    app.next_id().set(id + 1);
    app.todos().push(Todo {
        id,
        title,
        done: false,
    });
    id
}

/// Patches the list from a fresh copy of the saved one, so only the paths that differ rerun
/// their readers.
pub fn reload(app: Store<App>) {
    app.todos().patch(App::sample().todos);
}

/// Removes the selected todo, then clears the selection. Between the two writes, readers of
/// the todo list rerun while the selection still names the removed todo.
pub fn delete_selected(app: Store<App>) {
    let Some(id) = app.selected().get_untracked() else {
        return;
    };
    app.todos().remove_by_key(&id);
    app.selected().set(None);
}

pub fn app_view(app: Store<App>) -> impl IntoView {
    let draft = RwSignal::new(String::new());
    let add_row = Stack::new()
        .children((
            TextInput::new_rw(draft)
                .accessible_label("New todo")
                .style(|s| s.width(200)),
            Button::new().children("Add").on_click(move |_| {
                let title = draft.get_untracked();
                if !title.is_empty() {
                    add(app, title);
                    draft.set(String::new());
                }
            }),
            Button::new()
                .children("Reload")
                .on_click(move |_| reload(app)),
        ))
        .style(|s| s.column_gap(6));

    let filter = app.settings().filter();
    let filter_button = move |label: &'static str, value: Filter| {
        Button::new()
            .children(label)
            .on_click(move |_| filter.set(value))
            .style(move |s| s.apply_if(filter.get() == value, |s| s.font_bold()))
    };
    let filters = Stack::new()
        .children((
            filter_button("All", Filter::All),
            filter_button("Open", Filter::Open),
            filter_button("Done", Filter::Done),
        ))
        .style(|s| s.column_gap(6));

    let todos = app.todos();
    let list = Stack::new()
        .keyed_children(
            move || match filter.get() {
                Filter::All => todos.keys(),
                f => todos.with(|todos| {
                    todos
                        .iter()
                        .filter(|t| t.done == (f == Filter::Done))
                        .map(|t| t.id)
                        .collect()
                }),
            },
            |id| *id,
            move |id| row(app, id),
        )
        .style(|s| s.flex_col().row_gap(2).width(320));

    let selected = app.selected();
    let status = Label::new(move || {
        let open = todos.with(|todos| todos.iter().filter(|t| !t.done).count());
        match selected.get() {
            Some(id) => format!("{open} open, selected: {}", todos.by_key(id).title().get()),
            None => format!("{open} open"),
        }
    })
    .style(move |s| s.apply_if(!app.settings().show_count().get(), |s| s.hide()));

    Stack::vertical()
        .children((add_row, filters, list, status, detail(app)))
        .style(|s| s.padding(16).row_gap(10))
}

fn row(app: Store<App>, id: u32) -> impl IntoView {
    let todo = app.todos().by_key(id);
    let selected = app.selected();
    Stack::new()
        .children((
            Checkbox::new_rw(todo.done()),
            Label::new(move || todo.title().get()),
        ))
        .accessible_role(floem::accesskit::Role::ListItem)
        .accessible_label(format!("todo {id}"))
        .on_click(move |_| selected.set(Some(id)))
        .style(move |s| {
            let is_selected = selected.get() == Some(id);
            let done = todo.done().get();
            s.column_gap(6)
                .padding(4)
                .items_center()
                .apply_if(is_selected, |s| s.background(palette::css::LIGHT_BLUE))
                .apply_if(done, |s| s.color(palette::css::GRAY))
        })
}

fn detail(app: Store<App>) -> impl IntoView {
    let selected = app.selected();
    Stack::vertical()
        .children(move || match selected.get() {
            None => Label::new("Nothing selected").into_any(),
            Some(id) => {
                let todo = app.todos().by_key(id);
                let draft = RwSignal::new(todo.title().try_get_untracked().unwrap_or_default());
                Stack::vertical()
                    .children((
                        Label::new(move || match todo.try_get() {
                            Some(t) if t.done => format!("{} (done)", t.title),
                            Some(t) => t.title,
                            None => String::new(),
                        }),
                        TextInput::new_rw(draft).accessible_label("Title"),
                        Stack::new()
                            .children((
                                Button::new()
                                    .children("Rename")
                                    .on_click(move |_| todo.title().set(draft.get_untracked())),
                                Button::new()
                                    .children("Delete")
                                    .on_click(move |_| delete_selected(app)),
                            ))
                            .style(|s| s.column_gap(6)),
                    ))
                    .style(|s| s.row_gap(6))
                    .into_any()
            }
        })
        .style(|s| s.border(1).padding(8).width(320))
}
