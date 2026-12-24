//! Signals for UI state beside a `floem_store` store for app data: a memo and an effect that
//! read both, one checkbox type bound to a signal and to a store field, and one function
//! generic over `SignalGet` given either.

use floem::{
    prelude::*,
    reactive::{Effect, Memo, SignalGet, SignalUpdate},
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

#[derive(Store, Clone, Debug, PartialEq)]
pub struct App {
    pub todos: Vec<Todo>,
}

fn app_view(app: Store<App>) -> impl IntoView {
    // UI-only state: plain signals.
    let search = RwSignal::new(String::new());
    let hide_done = RwSignal::new(false);

    let todos = app.todos();

    // A memo over the store and two signals: recomputes when any of them changes.
    let visible = Memo::new(move |_| {
        let needle = search.get().to_lowercase();
        let hide = hide_done.get();
        todos.with(|todos| {
            todos
                .iter()
                .filter(|t| !(hide && t.done))
                .filter(|t| t.title.to_lowercase().contains(&needle))
                .map(|t| t.id)
                .collect::<Vec<_>>()
        })
    });

    // An effect that reads both.
    Effect::new(move |_| {
        let open = todos.with(|t| t.iter().filter(|t| !t.done).count());
        println!("{open} open, search {:?}", search.get());
    });

    Stack::vertical().children((
        TextInput::new(search),      // bound to a signal
        Checkbox::new_rw(hide_done), // bound to a signal
        Stack::vertical().keyed_children(
            move || visible.get(),
            |id| *id,
            move |id| {
                let todo = todos.by_key(id);
                Stack::new().children((
                    Checkbox::new_rw(todo.done()), // same widget, bound to a store field
                    Label::new(move || shout(todo.title())), // store field into a signal-generic fn
                ))
            },
        ),
        Label::new(move || shout(search)), // the same fn, given a signal
        Button::new()
            .children("Done, clear search")
            .on_click(move |_| {
                // One batch over store and signal writes: each reader reruns once.
                Effect::batch(|| {
                    for id in todos.keys() {
                        todos.by_key(id).done().set(true);
                    }
                    search.set(String::new());
                });
            }),
    ))
}

// Generic over floem_reactive's signal traits: takes a signal or a store field.
fn shout(s: impl SignalGet<String>) -> String {
    s.get().to_uppercase()
}

fn main() {
    let todos = ["Buy milk", "Write the report", "Call the plumber"]
        .into_iter()
        .zip(1..)
        .map(|(title, id)| Todo {
            id,
            title: title.into(),
            done: false,
        })
        .collect();
    Application::launch(move || app_view(Store::new(App { todos })));
}
