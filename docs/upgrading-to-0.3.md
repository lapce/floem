# Upgrading an app from Floem 0.2 to 0.3

Take it in this order: change `Cargo.toml`, work through what the compiler reports, then read [what compiles and acts differently](#what-compiles-and-acts-differently). No error shows that part, and one change in it moves things in many apps: `row_gap` and `column_gap` changed places.

The tables at the end have every public name that is gone, is deprecated, or takes something else. Search the page for a name of 0.2, without its `_pct` if it has one.

Many names of 0.2 are deprecated and still work. The warning says what to use, so leave them until the app compiles. Where the compiler's hint and this guide differ, take the guide: the hints for `scroll`, `virtual_stack` and `LabelCustomStyle` lead to more errors.

## Cargo.toml

Floem 0.3 needs Rust 1.96.

```toml
[dependencies]
floem = "0.3"
```

Features that are gone:

| Feature | Now |
|---|---|
| `rfd-async-std`, `rfd-tokio` | File dialogs are always there. Take the feature out. |
| `futures` | Streams and futures are always there. Take the feature out. |

The channels of `crossbeam` need the feature `crossbeam`, which is off by default. 0.2's `create_signal_from_channel` and `update_signal_from_channel` took a receiver of those. `ChannelSignal` always takes one of `std::sync::mpsc`; without the feature `update_signal_from_channel` takes that too.

`serde` is on by default now. With `default-features = false`, name one of `vger`, `vello` and `skia`, or Floem does not compile.

If the app names one of these crates itself, because it hands their types to Floem or gets them from it, it needs the version Floem has. `floem::peniko`, `floem::kurbo` and `floem::taffy` are the same crates and always match. Take `im` out once the app uses `floem::imbl`.

| Crate | Floem 0.2 | Floem 0.3 |
|---|---|---|
| `peniko` | 0.2 | 0.6 |
| `kurbo` | 0.11 | 0.13 |
| `taffy` | 0.4 | 0.16 |
| `wgpu` | 22 | 27 |
| `im` | 15 | `imbl` 7, as `floem::imbl` |
| `floem-winit` | 0.29 | `winit` 0.31.0-beta.5 |
| `lapce-xi-rope` | 0.3 | `floem_rope` 0.3, as `floem::views::editor::core::rope` |
| `strum`, whose traits the editor's commands have | 0.26 | 0.28 |
| `cosmic-text`, for text layout | 0.12 | `parley` 0.14 |

The examples below start with `use floem::prelude::*`. What they need besides has its own `use`. These are often needed too:

```rust
use floem::event::{Event, EventPropagation};
use floem::reactive::{Context, DerivedRwSignal, ReadSignal, WriteSignal};
use floem::style::{CursorStyle, Position};
use floem::window::{Theme, WindowConfig};
```

The prelude has types where 0.2 had functions, such as `Label`, `Button` and `Tab`. An app with a type or a style class of such a name writes `floem::views::Label` for Floem's.

An app that has `floem_reactive`, `floem_renderer` or `floem-editor-core` in its own `Cargo.toml` takes 0.3 of those too.

## What the compiler tells you

### Colors

`Color` comes from a newer `peniko`. Named colors are in `css`, which the prelude has, and the constructors say `from`.

```rust,ignore
// 0.2
label(|| "Stop")
    .style(|s| s.color(Color::WHITE).background(Color::rgb8(244, 67, 54)))
```

```rust
use floem::prelude::*;

fn stop() -> impl IntoView {
    Label::new("Stop").style(|s| {
        s.color(css::WHITE)
            .background(Color::from_rgb8(244, 67, 54))
    })
}
```

| 0.2 | 0.3 |
|---|---|
| `Color::RED` and every other name | `css::RED` |
| `Color::rgb8(r, g, b)`, `Color::rgba8(r, g, b, a)` | `Color::from_rgb8(r, g, b)`, `Color::from_rgba8(r, g, b, a)` |
| `Color::rgb(r, g, b)`, `Color::rgba(r, g, b, a)` from 0.0 to 1.0 | `Color::new([r, g, b, a])`, with `f32`s |
| `Color::parse("#aabbcc")` | `floem::peniko::color::parse_color("#aabbcc")`, a `Result`, whose value has `.to_alpha_color()` |
| `color.r`, `color.g`, `color.b`, `color.a` | the same fields of `color.to_rgba8()` |
| `color.with_alpha_factor(0.5)` | `color.multiply_alpha(0.5)` |

### Listening to events

The listeners of `EventListener` are types in the module `listener`, which the prelude has. A handler is given two things: the event's context and the data of just that event, so there is nothing to match on.

```rust,ignore
// 0.2
view.on_event_stop(EventListener::KeyDown, move |event| {
    if let Event::KeyDown(e) = event {
        if e.key.logical_key == Key::Named(NamedKey::Escape) && !e.modifiers.shift() {
            cancel();
        }
    }
})
.on_event_cont(EventListener::PointerMove, move |event| {
    if let Event::PointerMove(e) = event {
        position.set(e.pos);
    }
})
```

```rust
use floem::kurbo::Point;
use floem::prelude::*;

fn follow(view: Stack, position: RwSignal<Point>, cancel: fn()) -> impl IntoView {
    view.on_event_stop(listener::KeyDown, move |_, e| {
        if e.key == Key::Named(NamedKey::Escape) && !e.modifiers.shift() {
            cancel();
        }
    })
    .on_event_cont(listener::PointerMove, move |_, e| {
        position.set(e.current.logical_point());
    })
}
```

These listeners have another name:

| 0.2 | 0.3 |
|---|---|
| `DroppedFile` | `FileDragDrop` |
| `DragEnter`, `DragOver`, `DragLeave`, `Drop` | `DragTargetEnter`, `DragTargetMove`, `DragTargetLeave`, `DragTargetDrop` |
| `WindowGotFocus` | `WindowGainedFocus` |

What the handler of each is given:

| Listener | 0.2 | 0.3 |
|---|---|---|
| `PointerDown`, `PointerUp` | `e.pos`, `e.count`, `e.modifiers` | `e.state.logical_point()`, `e.state.count`, `e.state.modifiers` |
| | `e.button.is_primary()`, `is_secondary()` | `e.button == Some(PointerButton::Primary)`, `Secondary`, from `floem::ui_events::pointer` |
| `PointerMove` | `e.pos`, `e.modifiers` | `e.current.logical_point()`, `e.current.modifiers` |
| `PointerWheel` | `e.pos`, `e.delta` | `e.state.logical_point()`, `e.scroll_delta(None, None)` |
| `KeyDown`, `KeyUp` | `e.key.logical_key`, `e.modifiers` | `e.key`, `e.modifiers` |
| | `e.key.physical_key` | `e.code` |
| `DroppedFile`, now `FileDragDrop` | `e.path`, `e.pos` | `e.paths`, all the files dropped, and `e.position` |
| `DragStart`, `DragEnd` and the others of a drag | the pointer event | `e.current_state.logical_point()`, `e.other_element`, the other view of the two: at `DragEnd` the one that took the drop, if any |
| `WindowResized`, `WindowMoved` | `Size`, `Point` | the same |
| `Click`, `DoubleClick`, `SecondaryClick` | the pointer event | nothing. `cx.triggered_by` is the event that made the click, as an `Option<&Event>`: see [Clicks](#clicks). |

A position is from the view's own top left corner, as before.

`e.button` is `None` for a finger, and for a mouse's sixth button. A handler for the first button and for a finger asks for both:

```rust
use floem::prelude::*;
use floem::ui_events::pointer::{PointerButton, PointerType};

fn pressed(view: Stack, press: fn()) -> impl IntoView {
    view.on_event_stop(listener::PointerDown, move |_, e| {
        let is_finger = e.pointer.pointer_type == PointerType::Touch;
        if is_finger || e.button == Some(PointerButton::Primary) {
            press();
        }
    })
}
```

The space bar is `Key::Character(" ".into())`. `NamedKey::Space` is gone, and so are `floem::keyboard` and `floem::pointer`: `Key`, `NamedKey`, `Modifiers` and `Code` are in the prelude.

`Modifiers` has other questions to ask:

| 0.2 | 0.3 |
|---|---|
| `m.control()`, `m.altgr()` | `m.ctrl()`, `m.contains(Modifiers::ALT_GRAPH)` |

`m == Modifiers::CONTROL` and `m.is_empty()` are right as they are. Num Lock and Caps Lock are not in `e.modifiers`.

`on_key_down` and `on_key_up` still take a key and a check of the modifiers, and their action is given two arguments: `move |_, _| ..`. They are deprecated. One listener for all of a view's keys takes their place. It stops the keys it uses, as they did, and lets the others go on:

```rust,ignore
// 0.2
view.on_key_down(Key::Named(NamedKey::Escape), |m| m.is_empty(), move |_| cancel())
    .on_key_down(
        Key::Character("s".into()),
        |m| m == Modifiers::CONTROL,
        move |_| save(),
    )
```

```rust
use floem::event::EventPropagation;
use floem::prelude::*;

fn shortcuts(view: Stack, cancel: fn(), save: fn()) -> impl IntoView {
    view.on_event(listener::KeyDown, move |_, e| {
        match &e.key {
            Key::Named(NamedKey::Escape) if e.modifiers.is_empty() => cancel(),
            Key::Character(c) if c == "s" && e.modifiers == Modifiers::CONTROL => save(),
            _ => return EventPropagation::Continue,
        }
        EventPropagation::Stop
    })
}
```

### Clicks

`on_click(action)` stops the click there and gives nothing back. A handler that decides goes to `on_event`.

```rust,ignore
// 0.2
view.on_click(move |_| {
    if locked.get() {
        return EventPropagation::Continue;
    }
    save();
    EventPropagation::Stop
})
```

```rust
use floem::event::EventPropagation;
use floem::prelude::*;

fn saving(view: Stack, locked: RwSignal<bool>, save: fn()) -> impl IntoView {
    view.on_event(listener::Click, move |_, _| {
        if locked.get() {
            return EventPropagation::Continue;
        }
        save();
        EventPropagation::Stop
    })
}
```

`on_click_stop(..)` is `on_click(..)`, and `on_click_cont`, `on_double_click_stop`, `on_secondary_click_stop` and the like are `on_event_stop` or `on_event_cont` with the listener. The old ones still work, and are given the context in place of the event.

What the click's pointer event had, such as the modifiers, is in the event that made the click. A click by a key has a key event there.

```rust,ignore
// 0.2
view.on_click_stop(move |event| {
    if let Event::PointerUp(e) = event {
        select(e.modifiers.shift());
    }
})
```

```rust
use floem::event::Event;
use floem::prelude::*;

fn row(view: Stack, select: fn(bool)) -> impl IntoView {
    view.on_click(move |cx| {
        if let Some(Event::Pointer(PointerEvent::Up(e))) = cx.triggered_by {
            select(e.state.modifiers.shift());
        }
    })
}
```

`disable_default_event` takes the listener and the condition apart:

```rust,ignore
// 0.2
view.disable_default_event(move || (EventListener::PointerDown, locked.get()))
```

```rust
use floem::prelude::*;

fn lock(view: Stack, locked: RwSignal<bool>) -> impl IntoView {
    view.disable_default_event(listener::PointerDown, move || locked.get())
}
```

### Children

A tuple or a `Vec` is a list of children and no longer a view. Give it to a `Stack`, which takes styles and listeners.

```rust,ignore
// 0.2
fn counter(count: RwSignal<i32>) -> impl IntoView {
    (
        label(move || count.get()),
        button("+1").action(move || count.update(|c| *c += 1)),
    )
        .style(|s| s.flex_col().padding(10))
}
```

```rust
use floem::prelude::*;

fn counter(count: RwSignal<i32>) -> impl IntoView {
    Stack::vertical()
        .children((
            Label::new(move || count.get()),
            Button::new()
                .children("+1")
                .on_click(move |_| count.update(|c| *c += 1)),
        ))
        .style(|s| s.padding(10))
}
```

- `children` takes one view, a tuple, an array, a `Vec`, or an iterator whose last step is a `map` to views. Collect any other iterator into a `Vec`. It has to own what it goes through: `items.into_iter()`, not `items.iter()`.
- A `Stack::new()` with no direction in its style is a row.
- `children(move || ..)` with a closure builds the children again when anything it read changes. It is what `dyn_view` was.
- `children_from(value, view)` makes the children from one value, and only that value counts: what `view` reads is not tracked. It is what `dyn_container` was.
- `keyed_children(items, key, view)` is for a list, where the rows that stay are kept. It is what `dyn_stack` was. The list reruns for the signals that `items` and `key` read, and not for what `view` reads, as before.
- `Empty::new()` is what `()` was.

When `children` with a closure, `children_from`, `keyed_children` or `dyn_container` takes a child away, the child's `on_cleanup` runs among the effects of the update. In 0.2 it ran after them, as it still does in `dyn_view` and `dyn_stack`. If the cleanup disposes a scope of your own at once, an effect outside the child that reads a signal of that scope, and has yet to run in this update, stops for good. A debug build logs "an effect stops updating because a signal it read was disposed". Dispose the scope after the update:

```rust
use floem::{prelude::*, reactive::Scope, Timer};
use std::time::Duration;

fn page(scope: Scope, title: RwSignal<String>) -> impl IntoView {
    Label::new(move || title.get()).on_cleanup(move || {
        Timer::after(Duration::ZERO, move || scope.dispose());
    })
}
```

A chain that wraps a view in another turns inside out:

```rust,ignore
// 0.2
(label(|| "Name"), text_input(name))
    .v_stack()
    .style(|s| s.gap(5))
    .container()
    .disabled(move || locked.get())
    .keyboard_navigable()
```

```rust
use floem::prelude::*;

fn field(name: RwSignal<String>, locked: RwSignal<bool>) -> impl IntoView {
    Stack::new()
        .children(
            Stack::vertical()
                .children((Label::new("Name"), TextInput::new_rw(name)))
                .style(|s| s.gap(5)),
        )
        .style(move |s| s.set_disabled(locked.get()).keyboard_navigable())
}
```

`Style::disabled(|s| ..)` is another thing: how the view looks while it is disabled.

A function that takes children for a stack has `children: impl IntoChildren<M>` with a type parameter `M`, from `floem::view`, where it had a `ViewTuple`.

`stack((..))`, `h_stack`, `v_stack`, `container`, `dyn_view`, `dyn_stack` and `dyn_container` still work, with a warning. `Stack::add_class_by_idx` is gone: style children by place with the selectors `first_child`, `last_child` and `nth_child`.

### Views and their values

Every view has a constructor. One that shows a value takes the value or a closure that gives it: `Label::new("Name")`, `Label::new(move || name.get())`. The functions `label`, `text`, `button`, `text_input`, `svg` and most others still work, with a warning. These need a change:

| 0.2 | 0.3 |
|---|---|
| `scroll(view)` | `Scroll::new(view)` |
| `Button::new("Save")` | `Button::new().children("Save")` |
| `rich_text(move \|\| layout)`, with a `TextLayout` | `RichText::new(move \|\| (text, attrs_list))`, the two that `set_text` took |
| `tab(move \|\| active.get(), ..)`, with a `usize` | `Tab::new(move \|\| Some(active.get()), ..)`. `None` shows no tab. |
| `label.on_text_overflow(move \|cut\| ..)` | `label.on_event_cont(listener::TextOverflowChanged, move \|_, e\| ..)`, where `e.is_overflowing` is `cut` |
| `slider.on_change_pct(f)`, `on_change_px(f)` | `slider.on_change(move \|state\| ..)`, with `state.pct`, `state.px` and `state.value` |
| `slider::Slider::new(move \|\| value.get())` with a number | the same |
| `Dropdown::custom(active, main, items, item)`, where `item` takes a `T` | `item` takes a `&T` |
| `RadioButton::new_get(value, active)`, with a signal | `RadioButton::new(value, move \|\| active.get())`, with `set_disabled(true)` in its style, and `.label(..)` for `new_labeled_get` |
| `ToggleButtonCustomStyle::behavior(..)` | take it out. The handle follows the pointer, and there is no snapping. |
| `ImageStyle`, `ObjectFit`, `ObjectPosition` of `floem::views` | the styles `object_fit(ObjectFit::Cover)` and `object_position(..)`, with the types in `floem::style` |

A `Checkbox` and a `RadioButton` are types of their own. Code that names `ValueContainer<bool>` for one names `Checkbox`.

### Text inputs

`text_input(signal)` still works, with a warning. `TextInput::new_rw(signal)` is the same: it shows the signal and writes what is typed to it. `TextInput::new` takes a text or a closure, as the other views do, and tells of each change:

```rust
use floem::prelude::*;

fn code(code: RwSignal<String>) -> impl IntoView {
    TextInput::new(move || code.get())
        .placeholder("Code")
        .on_change(move |text| code.set(text.to_uppercase()))
        .on_enter(|text| println!("{text}"))
}
```

An app that kept Enter by listening for the key uses `on_enter`, which has the text. `TextInput` acts differently in a few things too: see [below](#text-inputs-1).

A menu, a button or a shortcut of the app edits an input through its `handle()`, a `TextFieldHandle`, which has `cut`, `copy`, `paste`, `select_all`, `undo` and `redo`.

A text of several lines, such as a message, has a view of its own. An app that used a `text_editor` for that without what an editor has for code can use it:

```rust
use floem::prelude::*;

fn message(message: RwSignal<String>) -> impl IntoView {
    TextArea::new_rw(message)
        .placeholder("Message")
        .rows(4)
        .style(|s| s.max_height(200.0))
}
```

### Lists

`virtual_stack` has no direction and no size to give. The direction comes from the style, `flex_col` if none is set, and the size of an item is measured from the first ones. Say it with `item_size_fixed` or `item_size_fn` where it is known.

```rust,ignore
// 0.2
scroll(
    virtual_stack(
        VirtualDirection::Vertical,
        VirtualItemSize::Fixed(Box::new(|| 20.0)),
        move || rows.get(),
        move |row| *row,
        move |row| label(move || row).style(|s| s.height(20.0)),
    )
    .style(|s| s.flex_col().width_full()),
)
```

```rust
use floem::prelude::*;

fn rows(rows: RwSignal<floem::imbl::Vector<i32>>) -> impl IntoView {
    Scroll::new(
        VirtualStack::full(
            move || rows.get(),
            |row| *row,
            |row| Label::new(row).style(|s| s.height(20.0)),
        )
        .item_size_fixed(|| 20.0)
        .style(|s| s.flex_col().width_full()),
    )
}
```

`im::Vector` is `floem::imbl::Vector`, and the same goes for `HashMap`, `HashSet` and the others. They have the same methods.

`list`, `virtual_list` and their classes are gone. If nothing is ever selected, a stack in a `Scroll` is enough, or a `VirtualStack` for many rows.

What a list did by itself: it took the focus, Up, Down, Home and End moved the selection and scrolled to it, and a click selected a row. `on_select` ran on every change of the selection, by the app too. `on_accept` ran on Enter, on Space, and on a click on a row that was not selected. A list to select from is a stack whose selection is a signal of the app:

```rust,ignore
// 0.2
list(names.into_iter().map(|name| label(move || name.clone())))
    .on_select(move |row| selected.set(row))
```

```rust
use floem::event::EventPropagation;
use floem::prelude::*;

fn names(names: Vec<String>, selected: RwSignal<Option<usize>>) -> impl IntoView {
    let count = names.len();
    let rows = names.into_iter().enumerate().map(move |(index, name)| {
        Label::new(name)
            .style(move |s| {
                s.theme_hover()
                    .theme_selected()
                    .set_selected(selected.get() == Some(index))
            })
            .on_click(move |_| selected.set(Some(index)))
    });
    Stack::vertical()
        .children(rows.collect::<Vec<_>>())
        .style(|s| s.theme_focus())
        .on_event(listener::KeyDown, move |_, e| {
            let row = selected.get_untracked();
            let next = match e.key {
                Key::Named(NamedKey::ArrowDown) => row.map_or(0, |row| row + 1),
                Key::Named(NamedKey::ArrowUp) => row.map_or(count, |row| row).saturating_sub(1),
                _ => return EventPropagation::Continue,
            };
            if next < count {
                selected.set(Some(next));
            }
            EventPropagation::Stop
        })
}
```

`theme_hover`, `theme_selected` and `theme_focus` are the default theme's looks. An app with its own `hover` and `selected` styles leaves them out and keeps `set_selected`.

This one does not scroll to the row. The docs of `VirtualStack` have a whole list to select from, with keys and scrolling, by `scroll_to_item`. It is the one to use in a `Scroll`, for long lists and short ones. Its items can be a range or an `imbl::Vector`, with `.enumerate()` for the index. The items of an open `Dropdown` have `DropdownItemClass` in place of `ListItemClass`.

### Styles

```rust,ignore
// 0.2
s.align_items(Some(AlignItems::Center))
    .justify_content(JustifyContent::SpaceBetween)
    .width_pct(50.0)
    .text_overflow(TextOverflow::Ellipsis)
    .font_weight(Weight::BOLD)
```

```rust
use floem::prelude::*;
use floem::style::{AlignItems, JustifyContent, Style};
use floem::text::FontWeight;

fn row(s: Style) -> Style {
    s.align_items(AlignItems::CENTER)
        .justify_content(JustifyContent::SPACE_BETWEEN)
        .width(50.pct())
        .text_ellipsis()
        .font_weight(FontWeight::BOLD)
}
```

| 0.2 | 0.3 |
|---|---|
| `AlignItems::Center`, `JustifyContent::FlexEnd` and the like, with or without `Some` | `AlignItems::CENTER`, `JustifyContent::FLEX_END` |
| `TextOverflow::Clip`, `TextOverflow::Ellipsis` | `text_clip()`, `text_ellipsis()` |
| `floem::text::{Weight, Style, Stretch}` | `floem::text::{FontWeight, FontStyle, FontWidth}` |
| `s.apply(LabelCustomStyle::new().selectable(false).style())` | `s.selectable(false)` |
| `scroll_style(\|s\| s.handle_thickness(8).track_thickness(8))` | `scrollbar_width(8)` in the scroll view's own style |
| `scroll_style(\|s\| s.overflow_clip(false))` | take it out |
| `s.rotate(0.5)`, which was in radians | `s.rotate(0.5.rad())`, or in degrees `s.rotate(45.deg())` |
| `s.grid_template_columns([fr(1.0)])`, if Rust warns of a fallback to `f32` | `fr(1.0_f32)`. The functions `fr`, `length` and `percent` are taffy's. |
| `s.set(MyProp, 0.5)`, for a prop of the app's that holds an `f32`, with the same warning | `s.set(MyProp, 0.5_f32)` |
| `s.transition_size(t)` | `s.transition_width(t).transition_height(t)` |
| `s.transition(BorderColor, t)` | `s.transition_border_top_color(t)`, and the same for `right`, `bottom` and `left` |

### Fonts an app brings

```rust,ignore
// 0.2
let font: Vec<u8> = std::fs::read("MyFont.ttf").unwrap();
FONT_SYSTEM.lock().db_mut().load_font_data(font);
```

```rust,no_run
use floem::text::FONT_CONTEXT;

let font: Vec<u8> = std::fs::read("MyFont.ttf").unwrap();
FONT_CONTEXT.lock().collection.register_fonts(font.into(), None);
```

To draw all text in it, make it a generic family too: the doc of `FONT_CONTEXT` shows how. On the web text needs that to show at all, as a browser gives no access to the system's fonts.

### Windows, menus and dialogs

What acts on a window is on `Window`, and `Window::current()` is the one the code belongs to. The functions of `floem::action` still work, with a warning, but for `add_overlay`. `Timer::after` is what `exec_after` was, and its closure takes nothing:

```rust,ignore
// 0.2
let id = add_overlay(Point::new(20.0, 40.0), |_| label(|| "Saved"));
```

```rust
use floem::prelude::*;

fn show_saved() {
    let id = Window::current()
        .add_overlay(|| Label::new("Saved").style(|s| s.inset_left(20.0).inset_top(40.0)));
    Timer::after(2.seconds(), move || {
        if let Some(id) = id {
            Window::current().remove_overlay(id);
        }
    });
}
```

- Code that compared the token its `exec_after` closure was given, to see if it was still the latest, keeps the `Timer` that `Timer::after` returns and calls `cancel()` on it when another takes its place. `Timer::debounce` does that for a signal.
- `Window::remove_overlay` takes an overlay from its own window, and does nothing for one of another window. `remove_overlay` found the window by itself. An app with several windows keeps the `Window` along with the id.

A window's view function is given the `Window`, where it had a `WindowId`, and the config goes in without `Some`. `launch` takes no config, so an app that needs one starts with `Application::new()`:

```rust,ignore
// 0.2
new_window(settings, Some(WindowConfig::default().title("Settings")));

fn settings(id: WindowId) -> impl IntoView {
    button("Close").action(move || close_window(id))
}
```

```rust,no_run
use floem::prelude::*;
use floem::window::{Theme, WindowConfig};

fn settings(window: Window) -> impl IntoView {
    Button::new()
        .children("Close")
        .on_click(move |_| window.close())
}

fn open_settings() {
    Window::open(settings, WindowConfig::default().title("Settings"));
}

fn main() {
    Application::new()
        .open_window(
            |_| Button::new().children("Settings").on_click(|_| open_settings()),
            WindowConfig::default().theme_override(Theme::Light),
        )
        .run();
}
```

A file dialog begins with what it is to be like, and ends with what it is to do:

```rust,ignore
// 0.2
open_file(FileDialogOptions::new().title("Open a note"), move |file| {
    if let Some(file) = file {
        load(&file.path[0]);
    }
});
```

```rust
use floem::prelude::*;
use floem::FileDialog;

fn open_note(load: fn(&std::path::Path)) {
    FileDialog::new().title("Open a note").open(move |file| {
        if let Some(file) = file {
            load(&file.paths()[0]);
        }
    });
}
```

A menu is built in one chain. `Menu::new` takes no title: a submenu gets its own.

```rust,ignore
// 0.2
Menu::new("")
    .entry(MenuItem::new("Copy").enabled(can_copy).action(copy))
    .separator()
    .entry(Menu::new("Move to").entry(MenuItem::new("Trash").action(trash)))
```

```rust
use floem::menu::Menu;

fn menu(can_copy: bool, copy: fn(), trash: fn()) -> Menu {
    Menu::new()
        .item("Copy", |i| i.enabled(can_copy).action(copy))
        .separator()
        .submenu("Move to", |m| m.item("Trash", |i| i.action(trash)))
}
```

| 0.2 | 0.3 |
|---|---|
| `Icon::from_rgba(rgba, width, height)` | `RgbaIcon::new(rgba, width, height)`, then `.into()` for an `Icon`, both from `floem::window` |
| `action::clear_app_focus()` | `Window::current().clear_focus()` |
| `TimerToken::INVALID` | `None`, in an `Option<Timer>` |
| `app.primary_monitor()`, `available_monitors()` | `id.screen_layout()` of a `ViewId`, or `Window::current().screen_layout()` |

### Where a view is

```rust,ignore
// 0.2
view.on_resize(move |rect| size.set(rect.size()))
    .on_move(move |origin| place.set(origin))
```

```rust
use floem::kurbo::{Point, Size};
use floem::prelude::*;

fn watch(view: Stack, size: RwSignal<Size>, place: RwSignal<Point>) -> impl IntoView {
    view.on_event_cont(listener::LayoutChanged, move |_, layout| {
        size.set(layout.new_box.size());
    })
    .on_event_cont(listener::VisualChanged, move |_, visual| {
        place.set(visual.local_to_window(Point::ZERO));
    })
}
```

### Signals and other threads

`create_rw_signal`, `create_effect`, `create_memo` and the others still work, with a warning. `RwSignal::new`, `Effect::new` and `Memo::new` are what to use, and they are in the prelude.

A signal and an effect belong to the UI thread: they are not `Send`. Send a value from another thread with one of these, all in `floem::reactive`:

| 0.2 | 0.3 |
|---|---|
| `create_ext_action(scope, action)` | `scope.create_sender(action)`. The old one still works. |
| `create_signal_from_channel(receiver)` | `ChannelSignal::new(receiver)`, for a `crossbeam` receiver with the [feature](#cargotoml) |
| `create_signal_from_tokio_channel(receiver)` | `ChannelSignal::builder(receiver).tokio_spawn().build()` |
| `create_signal_from_stream(initial, stream)` | `StreamSignal::with_initial(stream, initial)` |
| `create_get_update(signal, get, update)` | `DerivedRwSignal::new(signal, get, update)`, with the same closures |

Once a signal's scope is disposed, as when its window closes, nothing receives from its channel any more, and `send` returns an error. In 0.2 it went on succeeding. A worker that unwraps its `send` panics then, so let the error end its loop.

### Views of your own

The passes a view had to write itself are gone, and what is left has fewer arguments. The docs of `floem::view` build a small view from start to end.

| 0.2 | 0.3 |
|---|---|
| `View::layout`, with `cx.layout_node(..)` | take it out. A view that draws text or a picture of its own gives its size in `View::measure`. |
| `View::compute_layout` | take it out. To act on the view's size, listen to `LayoutChanged`. |
| `View::scroll_to` | take it out |
| `event_before_children(&mut self, cx, event)` | `event_capture(&mut self, cx)`, and the event is `cx.event` |
| `event_after_children(&mut self, cx, event)` | `event(&mut self, cx)`, and the event is `cx.event` |
| `cx.app_state_mut()` | `cx.window_state` |
| `cx.update_active(id)`, `id.request_active()` | `cx.request_pointer_capture(pointer_id)` |
| `cx.save()`, `cx.restore()`, `cx.offset(..)` of `PaintCx` | add the offset to what you draw |
| `cx.draw_text(&text, point)` | `text.draw(cx, point)` |
| `cx.paint_children(id)`, `cx.paint_view(id)` | take it out: Floem paints the children after the view |
| `id.request_style()` | `id.request_style(StyleReason::style_pass())` |

`event_capture` is called for the views around the one an event goes to, and not for that one, where 0.2 called `event_before_children` for it too. So a view takes its own events, such as a click on it, in `event`.

In a match on `Event`, from `floem::event`, the variants are grouped:

| 0.2 | 0.3 |
|---|---|
| `Event::PointerDown(e)`, `PointerUp(e)`, `PointerMove(e)` | `Event::Pointer(PointerEvent::Down(e))`, `Up(e)`, `Move(e)` |
| `Event::PointerWheel(e)` | the same, and `e.delta` is `e.scroll_delta(None, None)` |
| `Event::KeyDown(e)` | `Event::Key(e)`, with `e.state == KeyState::Down` |
| `Event::FocusGained`, `ImeCommit(text)`, `WindowResized(size)` | `Event::Focus(..)`, `Event::Ime(..)`, `Event::Window(..)` |

A type of the app's that implements `IntoView` has two more items:

```rust,ignore
// 0.2
impl IntoView for Note {
    type V = AnyView;

    fn into_view(self) -> Self::V {
        label(move || self.title.get()).into_any()
    }
}
```

```rust
use floem::prelude::*;
use floem::AnyView;

struct Note {
    title: RwSignal<String>,
}

impl IntoView for Note {
    type V = AnyView;
    type Intermediate = AnyView;

    fn into_intermediate(self) -> AnyView {
        Label::new(move || self.title.get()).into_any()
    }
}
```

## What compiles and acts differently

### Where a view is made

A view is made inside the function of the window that shows it. One that is made before, such as in `main`, used to work. It panics now, and says that a view must be built under the window it is shown in:

```rust,ignore
// 0.2
let panel = label(|| "a panel");
floem::launch(move || stack((panel, label(|| "below"))));
```

```rust,no_run
use floem::prelude::*;

fn main() {
    Application::launch(|| {
        let panel = Label::new("a panel");
        Stack::new().children((panel, Label::new("below")))
    });
}
```

### Layout and styles

- **`row_gap` and `column_gap` changed places.** `column_gap` is the space between columns now, and `row_gap` the one between rows, as in CSS. An app that uses either swaps the two. `gap` and `row_col_gap(between_columns, between_rows)` do what they did.
- A height in percent of a parent that only has `min_height` is the content's height where that parent is in a row that does not stretch it, as with `items_start` or `items_center`. Give the parent a `height`. In a column, and in a row that stretches, it is as before.
- `z_index` orders a view among its siblings, for events as for painting. It used to lift the view over the whole window, and in painting alone. A view that has to lie over the rest of the window goes into an `Overlay`.
- A border without a color has the text color of its view. It used to be black, and still is where no text color is set. Set `border_color` for another.
- An svg takes only its own color. It used to take the text color of the view around it. Set `color` or `svg_color` on the svg.
- `active` styles hold for as long as the button is held. They used to go when the pointer left the view.
- An image that has only its width given, or that a column stretches, keeps its proportions and gets the height for it. It had its own height and was squeezed. Set both for another shape.
- With vger, `cx.fill` fills all that a path goes around, by the nonzero rule as its docs say and the other renderers do. It left out what the path went around twice, such as the middle of a five-pointed star drawn in one line. For a hole, as in a ring, the inner part goes the other way round: `path.extend(inner.to_path(0.1).reverse_subpaths())`. Where two parts of one path only touch, vger lets their common edge show a little.
- `5.minutes()` is 5 minutes. For a whole number it used to be 5 seconds.
- A selected `RadioButton` has the selected state in styles, so a rule of the app's for it starts to work.
- The default theme looks different, and has a dark form, which follows the system. An app that sets light backgrounds or dark text itself can be hard to read on a dark system. Keep it light with `WindowConfig::theme_override(Theme::Light)`, as [shown above](#windows-menus-and-dialogs), or give it dark colors by the `dark_mode` style. `apply_default_theme(false)` turns the theme off, as before.
- Text without a `font_size` is 14 high. It was 12 with the default theme, and 16 without it.
- Text with no font family is drawn in the system's own font: San Francisco on macOS, Segoe UI on Windows. Set `font_family` for another.
- Bold text in a font that has no bold is drawn thicker. It was drawn at the font's own weight, and still is with the features `skia` and `vello`. It takes the same room as before.
- On macOS text is as thick as the system draws its own, by its size and color: on a Retina display black text of usual sizes is a little thinner than in 0.2, and light text thicker. 0.2 had one amount for all text. `WindowConfig::font_embolden` counts in logical pixels now, not in those of the screen, so on a Retina display `font_embolden(0.1)` is what 0.2 did by itself. `font_embolden(0.0)` is none.
- The text of a label that is higher than its line is in the middle of that height. It was at the top.
- An svg without a size has the size in its file, and one that a column stretches is as wide as the column, at its own proportions. It showed nothing.
- A `Dropdown` is as wide as its place in the layout makes it. The default theme gave it a width of 75.
- A view that is scaled or rotated from the start turns about its middle. It did so about its top left corner until its style changed. `scale_about` and `rotate_about` set another point.
- `translate_x` and `translate_y` in percent are of the view's own size. `50.pct()` moved it by half a pixel.
- `Bezier`, and with it `ease_in`, `ease_out` and `ease_in_out`, follows CSS's `cubic-bezier()`. The same animation is further along or further behind in its middle.

### Events

- What a handler writes to signals reaches the effects once, when the handler returns. It used to reach them at each write. Code that writes a signal and then reads what an effect made of it calls `Effect::flush()` in between, or reads a `Memo`, which is always up to date.
- A `Memo` computes when something reads it. It used to compute at each write.
- What the second closure of `create_updater` reads is not tracked, so it runs when what the first one read changes and for nothing else. A signal it read used to run it again too. Read such a signal in the first closure.
- An `on_cleanup` in a `dyn_container` runs earlier in the update. If it disposes a scope, [see what to do](#children).
- A key that the focused view does not use goes on to the view around it, and so on outwards, as a click does. It used to go straight to the view that the window's function returned. With nothing focused that view hears the keys, as before.
- A view with `PointerDown` or `KeyDown` disabled still hears a `Click`. Disable `Click` too.
- A view that listens for `Click` and `DoubleClick` hears both at the second press of a double click, the click first. A `DoubleClick` listener that stopped the event used to keep that click away. A third press in a row makes a click and no double click, as before.
- The space bar and Enter click the focused view when the key is let go, if that view had the focus as the key went down. They used to on the press. A test that sends a key to a button sends both.
- Several keys and moves can come before the window lays its views out. Each of them meets what the one before it did: the signals it set, the events it sent, the views it took away, the focus it asked for. But the size and place of a view that a handler reads may be from before the last key or move. Floem 0.2 laid out after each event. A press, a release, a drop of files, Tab and Alt with an arrow still find the views laid out anew.
- When the focus moves, `FocusLost` comes before `FocusGained`. It used to come after. In a `FocusLost` listener the new focus is there already: `cx.window_state.focused_view()` says which view has it, and `cx.window_state.is_focus_within(id)` whether it is in the view `id`.
- `request_focus` gives the focus to a view that can have it: one with `focusable()` or `keyboard_navigable()` in its style, that is neither hidden nor disabled. For any other it goes to the nearest view around it that can have it, and with none it stays where it is. It used to go to any view. Set `focusable()` on a view that the app gives the focus to.
- When the focused view is hidden or removed, the focus goes to the nearest view around it that can have it. It used to stay on a hidden view, and to go with a removed one.
- The Tab key passes over the views inside a disabled view.
- A `popout_menu` opens when the button is let go. It used to open on the press.
- A finger on the window sends `PointerDown`, `PointerMove`, `PointerUp` and `Click` to the views under it. In 0.2 a finger pressed and clicked nothing.
- Only the first button of the mouse moves a `Slider`. Any button used to.
- A notch of the wheel goes another distance: 120 pixels on Linux and 100 on Windows, where the user's setting counts, and a line on macOS 40. It was 60 pixels everywhere. A listener that zooms or steps by the wheel wants another factor.
- A `Scroll` glides to where the wheel or a press beside the bar's handle takes it, and `on_scroll` hears each frame of that. It rests there within a fifth of a second. `ScrollCustomStyle::smooth_wheel(false)` makes it jump, for a whole app in a rule for `ScrollClass`.
- A `Scroll` shows its content on whole pixels of the screen, and `on_scroll` tells the place that shows.
- At the end of an inner scroll view the wheel no longer moves the outer one in the same gesture. The next one does.
- With Shift held the wheel goes sideways on every system. It did on macOS only.
- `Application::quit()` closes the windows: each hears `WindowClosed`, and the `on_cleanup` of its views runs. An app that forgets a window on `WindowClosed` can tell a quit by `AppEvent::WillTerminate`, which comes before. On macOS it comes before a quit from the Dock and a logout too.

### Text inputs

- Ctrl+Z, or Cmd+Z on macOS, undoes. The letters typed on end are one step. A text that the app sets empties the history, unless it is set in answer to a change that the input just told of: then the two are undone in one.
- A line break inside a text that is pasted or set is a space. It used to be dropped, or shown. Breaks at the ends are dropped.
- When the app changes the text, the caret stays with the letters around it. It used to stay at its number of bytes, which could be inside of a letter.
- On macOS, Option with a letter types what the keyboard has there, such as ß or, on a German keyboard, @. It used to type nothing.
- Shift with a click selects up to the click. It used to put the caret there.
- Ctrl+Right with no word left goes to the end of the text, and Ctrl+Delete deletes up to there. They used to do nothing.
- A finger puts the caret where it taps, and one that moves leaves it.
- An input that the Tab key comes to selects its text. It used to put the caret where it was before.
- What a key does goes by the keys held with it. Alt with an arrow does nothing in an input on Linux and Windows and goes on to the views around it. It used to act as the arrow alone.
- Escape goes on to the views around the input, which keeps the focus. It used to take the focus away and go no further. An app that wants that listens for the key on the input and calls `Window::current().clear_focus()`.
- Enter goes on to the views around an input that has no `on_enter`, and so does Enter with Shift, Ctrl, Alt or Cmd held. They used to go no further, so that no dialog heard them.
- The input follows the `line_height` of its style: its height, its caret and what is selected. It used to be as high as the font says.
- A press of the right button puts the caret there, unless it is in what is selected. It used to do nothing.

### The editor

- Every editor on a document moves its cursors when the text changes, whoever changes it. An app that moved them itself takes that out.
- `on_update`, which was `TextEditor::update`, also hears of an operator with a motion, such as delete to the next word.

## The same name, taking or giving something else

| Name | Now |
|---|---|
| `Style::color`, `cursor`, `cursor_color`, `font_family`, `font_style`, `font_weight` | the value itself, not a `StyleValue`. To unset one call `unset_color()` and the like. |
| `Style::aspect_ratio`, `align_items`, `align_self`, `align_content`, `justify_content`, `justify_self` | the value itself, not an `Option` |
| `Style::rotate` | an angle, `0.5.rad()` or `45.deg()`. A bare number was radians. |
| `Style::flex_grow`, `flex_shrink` | `impl Into<f64>`. Only a function that passes its own `impl Into<f32>` on has to change. |
| `Style::grid_template_columns`, `grid_template_rows`, `grid_column`, `grid_row` | the types of taffy 0.16, from `floem::taffy` |
| `BuiltinStyle::font_size`, `line_height` | the value, not an `Option` |
| `BuiltinStyle::border_left` and the other sides, `outline` | a `Stroke` |
| `BuiltinStyle::box_shadow`, the prop `BoxShadowProp` | a list of shadows |
| `BuiltinStyle::flex_basis` and other lengths | `Length` and `LengthAuto` in place of `PxPct` and `PxPctAuto` |
| `StyleValue::map` | an `Fn` that owns what it uses |
| `StylePropReader::read`, `ExtractorField::read`, `read_explicit` of an extractor | one `Style`, not two |
| `ViewId::set_children` | an array. `set_children_vec` takes a `Vec`. |
| `ViewId::disable_default_event`, `remove_disable_default_event` | a key, such as `listener::Click::listener_key()` |
| `ViewId::request_style` | a `StyleReason` |
| `Decorators::disable_default_event`, `on_event`, `on_event_stop`, `on_event_cont`, `on_click` | see [Listening to events](#listening-to-events) and [Clicks](#clicks) |
| `Dropdown::custom`, `Dropdown::list_item_view` | a function of `&T` |
| `Checkbox::new`, `RadioButton::new` | give a `Checkbox` and a `RadioButton<T>` |
| `Button::new`, `Menu::new` | nothing |
| `TextInput::placeholder` | a text, such as a `String` or a `&str`, or a closure that gives it, not every `Into<String>` |
| `RichSpan::weight`, `text_style`, `stretch` | `FontWeight`, `FontStyle`, `FontWidth` |
| `text::TextLayout::set_text` | a third argument, the alignment or `None` |
| `PaintCx::is_drag_paint` | a `ViewId` or an `ElementId` |
| `RwSignal::id` and `id` of the others | a `ReactiveId` |
| `SignalRead::read`, `SignalWrite::write` | a `ReadRef`, a `WriteRef`, used without `borrow()` and `borrow_mut()` |
| `text::Attrs` | no longer `Copy`: `attrs.clone()`. `style` and `stretch` are `font_style` and `font_width`. |
| `tab`, `rich_text`, `on_key_down`, `on_key_up` | still there, but what they take changed: see [Views and their values](#views-and-their-values) and [Listening to events](#listening-to-events) |
| `checkbox`, `radio_button` and the labeled ones | give a `Checkbox` or a `RadioButton<T>` |
| `Img::img` | `ImageBrush` in place of `Image` |
| `Renderer::finish` | a closure to call right before the frame is presented, and gives a `FinishedFrame`. `finish(\|\| {}).captured()` is the image. |

In the editor:

| Name | Now |
|---|---|
| `Selection::region`, `Selection::caret`, `SelRegion::new`, `SelRegion::caret`, `Cursor::set_offset`, `Cursor::add_region` | a `CursorAffinity` after the offsets: `Backward` for the end of a wrapped line, `Forward` for the start of the next. Either does where that makes no difference. It is in `floem::views::editor::core::cursor`. |
| `Selection::regions_iter`, `Cursor::regions_iter`, `Editor::offset_of_point`, `Editor::line_col_of_point` | the affinity too, last |
| `CursorMode::Normal(offset)` | `CursorMode::Normal { offset, affinity }` |
| `Editor::left_click`, `single_click`, `double_click`, `triple_click`, `pointer_move`, `pointer_up` | the event's `PointerState` |
| `Editor::screen_lines` | a `Memo` |
| `CursorInfo::blink_timer` | an `Option<Timer>` in its signal |
| the key handler of `text_editor_keys` and `editor_container_view` | one argument, a `KeypressKey`, which has the modifiers |
| `KeypressMap::keymaps` | keys of type `KeypressKey` |
| `EditorView::paint_text`, `paint_linewise_selection`, `paint_blockwise_selection` | the view's id second, and a `&Brush` for a color |
| `Styling::weight`, `italic_style`, and those of `SimpleStyling` and its builder | `FontWeight`, `FontStyle`. `stretch` is `font_width`, with a `FontWidth`. |
| `movement::move_selection` | no affinity of its own |

## Every name that is gone

Every public name of 0.2 that is not in 0.3, by its module. A name that `floem::prelude` had too is listed once.

### `floem` itself

| 0.2 | 0.3 |
|---|---|
| `AppState` | `WindowState`, which a context has as the field `window_state` |
| `Application::primary_monitor`, `available_monitors` | `Window::screen_layout` |
| `recursively_layout_view` | nothing. Floem lays out the children. |
| `View::layout`, `compute_layout` | `View::measure` |
| `View::event_before_children`, `event_after_children` | `View::event_capture`, `View::event` |
| `View::scroll_to` | nothing. Floem scrolls to a view inside. |
| `ViewId::layout_rect` | `ViewId::visual_rect` |
| `ViewId::request_active`, `clear_active` | `set_pointer_capture` and `release_pointer_capture`, given the pointer |
| `ViewId::add_event_listener` | `Decorators::on_event` |
| `ViewId::update_resize_listener`, `update_move_listener` | `listener::LayoutChanged`, `listener::VisualChanged` |
| `ViewId::update_cleanup_listener` | `ViewId::add_cleanup_listener` |
| `ViewId::update_disabled`, `draggable`, `keyboard_navigable`, `remove_keyboard_navigatable`, `pointer_events` | `Style::set_disabled`, `Decorators::draggable`, `Style::keyboard_navigable`, `Style::pointer_events_none` |
| `ViewId::is_hidden_recursive`, `style_has_hidden` | `ViewId::is_hidden` |
| `Decorators::on_resize`, `on_move` | `listener::LayoutChanged`, `listener::VisualChanged` |
| `Decorators::pointer_events` | `Style::pointer_events_none`, `pointer_events_auto` |

### `action`, `ext_event`, `dropped_file`

| 0.2 | 0.3 |
|---|---|
| `action::add_overlay` | `Window::add_overlay` |
| `action::clear_app_focus` | `Window::clear_focus` |
| `TimerToken::INVALID` | `None`, in an `Option<Timer>` |
| `TimerToken::next`, `from_raw`, `into_raw` | nothing. A `Timer` comes from starting one. |
| `ext_event::create_signal_from_channel`, `create_signal_from_tokio_channel`, `create_signal_from_stream` | `ChannelSignal`, `StreamSignal` |
| `dropped_file::DroppedFileEvent` | `event::FileDragDropEvent` |

### `context`

| 0.2 | 0.3 |
|---|---|
| `ComputeLayoutCx`, `LayoutCx` | nothing took their place |
| `PaintState` | nothing. It was floem's own. |
| `DragState` | `WindowState::is_dragging` |
| `EventCallback`, `ResizeCallback`, `MenuCallback` | nothing. No function took one. |
| `app_state`, `app_state_mut` of `EventCx`, `StyleCx` and `UpdateCx` | the field `window_state` |
| `EventCx::update_active`, `is_active` | `EventCx::request_pointer_capture` |
| `EventCx::should_send` | nothing. Floem finds the view. |
| `PaintCx::save`, `restore`, `offset`, `transform` | add the offset to what you draw |
| `PaintCx::paint_children`, `paint_view` | nothing. Floem paints the children. |
| `PaintCx::is_focused` | a `focus` style, or `cx.window_state.focused_view()` |
| `StyleCx::save`, `restore`, `style_view`, `selected` | nothing. Floem styles the children. `Style::set_selected` marks a view as selected. |

### `event`, `keyboard`, `pointer`, `menu`

| 0.2 | 0.3 |
|---|---|
| `EventListener` | the types in `listener` |
| `Event::listener`, `needs_focus` | nothing took their place |
| `Event::PointerDown`, `PointerUp`, `PointerMove`, `PointerLeave` | `Event::Pointer(PointerEvent::..)` |
| `Event::KeyDown`, `KeyUp` | `Event::Key` |
| `Event::FocusGained`, `FocusLost` | `Event::Focus` |
| `Event::ImeEnabled`, `ImeDisabled`, `ImePreedit`, `ImeCommit` | `Event::Ime` |
| `Event::WindowResized`, `WindowMoved`, `WindowClosed`, `WindowGotFocus`, `WindowLostFocus`, `WindowMaximizeChanged`, `ThemeChanged` | `Event::Window` |
| `Event::DroppedFile` | `Event::FileDrag` |
| `keyboard::Key`, `NamedKey`, `Modifiers`, `ModifiersState` | `Key`, `NamedKey` and `Modifiers` of the prelude |
| `keyboard::KeyCode`, `PhysicalKey`, `NativeKey`, `KeyLocation` | `Code` of the prelude, `floem::ui_events::keyboard::Location` |
| `keyboard::KeyEvent`, `KeyEventExtModifierSupplement` | `event::KeyEvent`, with `key_without_modifiers` |
| `pointer::PointerButton` | `floem::ui_events::pointer::PointerButton` |
| `pointer::PointerInputEvent`, `PointerMoveEvent` | `PointerButtonEvent`, `PointerUpdate` of `floem::ui_events::pointer` |
| `pointer::PointerWheelEvent` | `event::PointerWheelEvent` |
| `menu::MenuItem`, `MenuEntry`, `Menu::entry` | `Menu::item`, `Menu::submenu` |

### `style`, `text`

| 0.2 | 0.3 |
|---|---|
| `BoxShadow::h_offset`, `v_offset`, the fields | `left_offset`, `right_offset`, `top_offset`, `bottom_offset` |
| `BuiltinStyle::border_color`, `border_radius` | one for each side and corner, such as `border_left_color`, `border_top_left_radius` |
| `Style::apply_classes_from_context` | nothing. Floem applies the classes. |
| `Style::transition_size` | `transition_width`, `transition_height` |
| `StylePropValue::debug_view` | nothing. The inspector shows the value. |
| `TextOverflow::Clip`, `TextOverflow::Ellipsis` | `TextOverflow::NoWrap(NoWrapOverflow::Clip)`, `NoWrapOverflow::Ellipsis` |

### `views`

| 0.2 | 0.3 |
|---|---|
| `scroll` | `Scroll::new` |
| `list`, `List`, `ListClass`, `ListItemClass` | [a stack](#lists); `DropdownItemClass` for a dropdown |
| `virtual_list`, `VirtualList`, `VirtualDirection`, `VirtualItemSize` | `VirtualStack` |
| `ImageStyle`, `ObjectFit`, `ObjectPosition`, `HorizPosition`, `VertPosition` | `Style::object_fit`, `Style::object_position` |
| `BorderColor`, the prop | `BorderTopColor` and one for each other side |
| `Diff`, `Movement`, `TextInput::get_text_attrs`, `TextInput::get_placeholder_text_attrs` | nothing. They were floem's own. |
| `ToggleButtonBehavior`, `ToggleHandleBehavior`, `ToggleButtonCustomStyle::behavior` | nothing. The handle follows the pointer. |
| `Direction`, the enum | `floem::taffy::FlexDirection` |
| `Label::on_text_overflow` | `listener::TextOverflowChanged` |
| `LabelCustomStyle::style`, the method | `.into()` |
| `RadioButton::new_get`, `new_labeled_get` | `RadioButton::new` with `set_disabled(true)` in its style |
| `Stack::add_class_by_idx` | the selectors `first_child`, `last_child`, `nth_child` |
| `scroll::Thickness`, `ScrollCustomStyle::handle_thickness`, `track_thickness` | `Style::scrollbar_width` |
| `scroll::OverflowClip`, `ScrollCustomStyle::overflow_clip` | nothing. A scroll view always clips. |
| `Scroll::pan_to_visible` | `Scroll::ensure_visible` |
| `Slider::on_change_pct`, `on_change_px` | `Slider::on_change` |

### `views::editor`

| 0.2 | 0.3 |
|---|---|
| `Editor::pointer_down` | `Editor::pointer_down_primary` |
| `TextLayoutLine::relevant_layouts` | `TextLayoutLine::text`, one layout |
| `Styling::stretch`, `SimpleStylingBuilder::stretch` | `font_width` |
| `keypress::key::KeyInput`, `keypress::press::KeyPress`, `get_key_modifiers` | `keypress::KeypressKey` |
| `visual_line::hit_position_aff` | `TextLayout::hit_test` |

### `floem_reactive`

| 0.2 | 0.3 |
|---|---|
| `create_get_update`, `GetUpdateFn` | `DerivedRwSignal::new`, `DerivedRwSignal` |
| `ReadSignalValue`, `WriteSignalValue` | `LocalReadRef`, `LocalWriteRef` |

### `floem-editor-core`

| 0.2 | 0.3 |
|---|---|
| `Cursor::affinity`, the field | the affinity of each selection region and of `CursorMode::Normal` |
| `xi_rope`, for `lapce-xi-rope` | `rope`, for `floem_rope`, with the same types. Its module `find` needs the crate's feature `find`. The modules `engine`, `compare`, `breaks` and `diff` are gone; `buffer::diff` of `floem-editor-core` has `rope_diff`. |

### `floem_renderer`

| 0.2 | 0.3 |
|---|---|
| `text::TextLayout`, `HitPoint`, `HitPosition`, `Cursor`, `LayoutLine`, `LayoutGlyph` | `floem::text::TextLayout`, `floem::text::Cursor` |
| `TextLayout::hit_point`, `hit` | `hit_test`, then `cursor_to_byte_index` for the place in the text. It gives the nearest place for a point outside too: compare the point with `size()`. |
| `TextLayout::hit_position`, `line_col_position` | `cursor_point`, whose `y` is the baseline, and `line_metrics_at` for the ascent and descent |
| `TextLayout::layout_runs`, `lines`, `layout_cursor` | `visual_line_count`, `visual_line_metrics`, or `parley_layout` for the glyphs |
| `TextLayout::lines_range` | `visual_line_text_range`, for a line as it is wrapped |
| `TextLayout::set_wrap` | `set_text_wrap_mode`, `set_overflow_wrap` |
| `text::Weight`, `Style`, `Stretch`, `Wrap`, `Family` | `FontWeight`, `FontStyle`, `FontWidth`, `TextWrapMode`, `FamilyOwned` |
| `text::FONT_SYSTEM`, `fontdb` | `floem::text::FONT_CONTEXT` |
| `swash`, `SwashScaler`, `SwashCache`, `SwashContent`, `CacheKey`, `SubpixelBin` | inside the renderers |
| `Renderer::draw_text` | `Renderer::draw_glyphs`, or `TextLayout::draw` |
| `Renderer::transform` | `Renderer::set_transform` |
| `GpuResources::surface` | a surface of its own beside the resources |
| `Attrs::stretch`, `style`, `matches`, `compatible` | `Attrs::font_width`, `font_style`; nothing for the last two |
| `FamilyOwned::as_family`, `FamilyOwned::new` | `FamilyOwned::to_font_family`; its variants |
| `LineHeightValue::Px` | `LineHeightValue::Pt` |

## Every name that is deprecated

These still work and will go in a later version. The warning says the same. Functions and types come first, by name, then methods, by their type.

| Deprecated | Use |
|---|---|
| every method of `Style` that ends in `_pct`, such as `width_pct(50.0)` | the one without, such as `width(50.pct())`, with `UnitExt` in scope, which is in the prelude. For 100 percent there are `width_full()`, `height_full()`, `size_full()` and the like. |
| `action::open_file` | `FileDialog::new()`, ending in `.open(..)` |
| `action::save_as` | `FileDialog::new()`, ending in `.save(..)` |
| `Application::window` | `open_window` |
| `as_child_of_current_scope` | `Scope::current().enter_child` |
| `BaseSignal` | `RcRwSignal`, which can be cloned |
| `batch` | `Effect::batch` |
| `button`, `ButtonExt::button` | `Button::new().children(..)` |
| `checkbox` | `Checkbox::new(checked)` |
| `clip`, `ClipExt::clip` | `Clip::new().children(..)` |
| `close_window` | `Window::close` |
| `ColGap` | `ColumnGap` |
| `container`, `stack`, `stack_from_iter`, `ContainerExt::container` | `Stack::new().children(..)` |
| `Container` | `Stack::new().children(..)`, with a closure for derived content |
| `create_base_signal` | `RcRwSignal::new` |
| `create_effect` | `Effect::new` |
| `create_ext_action` | `Scope::create_sender` |
| `create_memo` | `Memo::new` |
| `create_rw_signal` | `RwSignal::new` |
| `create_signal` | `RwSignal::new_split` |
| `create_stateful_updater` | `UpdaterEffect::new_stateful` |
| `create_trigger` | `Trigger::new` |
| `create_updater` | `UpdaterEffect::new` |
| `create_value_container_signals`, `value_container`, `ValueContainer` | an input view reports a user change by its own event, such as `CheckboxChanged` or `RadioButtonSelected`; listen with `.on_event_stop(..)` |
| `debounce_action` | `Timer::debounce` |
| `drag_resize_window` | `Window::drag_resize`, as in `Window::current()` |
| `drag_resize_window_area` | `DragResizeWindowArea::new(direction).children(..)` |
| `drag_window` | `Window::drag`, as in `Window::current()` |
| `drag_window_area` | `DragWindowArea::new().children(..)` |
| `dyn_container`, `dyn_view!`, `DynamicContainer` | `Stack::new().children_from(..)`, or `children` with a closure |
| `dyn_stack` | `Stack::new().keyed_children(..)`; a cleanup that disposes a scope: [when it runs](#children) |
| `dyn_view` | `Stack::new().children(..)` with a closure |
| `empty` | `Empty::new` |
| `exec_after` | `Timer::after` |
| `FileDialogOptions` | `FileDialog` |
| `focus_window` | `Window::focus`, as in `Window::current()` |
| `h_stack`, `h_stack_from_iter`, `StackExt::h_stack`, `ViewTuple::h_stack` | `Stack::horizontal().children(..)` |
| `img` | `Img::new(..)` |
| `inspect` | `Window::open_inspector`, as in `Window::current()` |
| `label` | `Label::new(..)` with a closure |
| `labeled_checkbox`, `Checkbox::labeled` | `Checkbox::new(checked).label(label)` |
| `labeled_radio_button`, `RadioButton::new_labeled` | `RadioButton::new(value, selected).label(label)` |
| `launch` | `Application::launch` |
| `MacOSWindowConfig` | `MacOsWindowConfig` |
| `minimize_window` | `Window::set_minimized`, as in `Window::current()` |
| `new_window` | `Window::open` |
| `provide_context` | `Context::provide` |
| `Px` | `Pt` |
| `PxPct` | `Length` |
| `PxPctAuto` | `LengthAuto` |
| `quit_app` | `Application::quit` |
| `radio_button` | `RadioButton::new(value, selected)` |
| `register_ext_trigger` | `floem::reactive::register_ext_trigger` |
| `remove_overlay` | `Window::remove_overlay` |
| `responsive::range` | `ScreenSize::range` |
| `rich_text` | `RichText::new(..)` |
| `set_ime_allowed` | `Window::set_ime_allowed`, as in `Window::current()` |
| `set_ime_cursor_area` | `Window::set_ime_cursor_area`, as in `Window::current()` |
| `set_window_delta` | `Window::move_by`, as in `Window::current()` |
| `set_window_maximized` | `Window::set_maximized`, as in `Window::current()` |
| `set_window_menu` | `Window::set_menu`, as in `Window::current()` |
| `set_window_scale` | `Window::set_scale`, as in `Window::current()` |
| `set_window_title` | `Window::set_title`, as in `Window::current()` |
| `show_context_menu` | `Window::show_context_menu`, as in `Window::current()` |
| `static_label`, `text` | `Label::new` |
| `svg` | `Svg::new(..)` |
| `tab` | `Tab::new(..)` |
| `text_editor` | `TextEditor::new(..)` |
| `text_input` | `TextInput::new_rw(buffer)`, or `TextInput::new` as in [Text inputs](#text-inputs) |
| `TimerToken` | `Timer` |
| `toggle_button` | `ToggleButton::new(..)` |
| `toggle_window_maximized` | `Window::toggle_maximized`, as in `Window::current()` |
| `tooltip`, `TooltipExt::tooltip` | `Tooltip::new(..)` |
| `untrack` | `Effect::untrack` |
| `update_signal_from_channel` | `ChannelSignal::new`, which makes its signal and ends with the scope that is current when it is made |
| `use_context` | `Context::get` |
| `v_stack`, `v_stack_from_iter`, `StackExt::v_stack`, `ViewTuple::v_stack` | `Stack::vertical().children(..)` |
| `ViewId::get_combined_style` | `ViewId::combined_style` |
| `ViewId::get_content_rect` | `ViewId::local_content_rect` |
| `ViewId::get_layout` | `ViewId::layout` |
| `ViewId::get_size` | `ViewId::size` |
| `ViewId::window_id` | `ViewId::window` |
| `virtual_stack` | `VirtualStack::full(..)` |
| `WindowIdExt` | `Window`; `Window::from(id)` gives an id's window |
| `WindowIdExt::bounds_of_content_on_screen` | `Window::inner_bounds` |
| `WindowIdExt::bounds_on_screen_including_frame` | `Window::outer_bounds` |
| `WindowIdExt::force_repaint` | `Window::force_repaint` |
| `WindowIdExt::is_document_edited` | `Window::is_document_edited` |
| `WindowIdExt::is_maximized` | `Window::is_maximized` |
| `WindowIdExt::is_minimized` | `Window::is_minimized` |
| `WindowIdExt::is_visible` | `Window::is_visible` |
| `WindowIdExt::maximized` | `Window::set_maximized` |
| `WindowIdExt::minimized` | `Window::set_minimized` |
| `WindowIdExt::monitor_bounds` | `Window::monitor_bounds` |
| `WindowIdExt::position_of_content_on_screen` | `Window::inner_position` |
| `WindowIdExt::position_on_screen_including_frame` | `Window::outer_position` |
| `WindowIdExt::request_attention` | `Window::request_attention` |
| `WindowIdExt::root_view` | `Window::root_view` |
| `WindowIdExt::scale` | `Window::scale_factor` |
| `WindowIdExt::screen_layout` | `Window::screen_layout` |
| `WindowIdExt::set_content_size` | `Window::set_inner_size` |
| `WindowIdExt::set_document_edited` | `Window::set_document_edited` |
| `WindowIdExt::set_outer_location` | `Window::set_outer_position` |
| `WindowIdExt::set_visible` | `Window::set_visible` |
| `WindowIdExt::set_window_inner_bounds` | `Window::set_inner_bounds` |
| `WindowIdExt::set_window_outer_bounds` | `Window::set_outer_bounds` |
| `with_scope` | `Scope::enter` |
| `BuiltinStyle::col_gap` | `column_gap` |
| `BuiltinStyle::selection_corer_radius` | `selection_corner_radius` |
| `Button::action` | `on_click(\|_\| ..)` |
| `Checkbox::labeled_rw` | `Checkbox::new_rw(checked).label(label)` |
| `Decorators::disabled` | `Style::set_disabled` |
| `Decorators::keyboard_navigable` | `Style::keyboard_navigable` |
| `Decorators::on_click_cont` | `on_event_cont(listener::Click, \|cx, _\| ..)` |
| `Decorators::on_click_stop` | `on_click(\|cx\| ..)` |
| `Decorators::on_double_click` | `on_event(listener::DoubleClick, \|cx, _\| ..)` |
| `Decorators::on_double_click_cont` | `on_event_cont(listener::DoubleClick, \|cx, _\| ..)` |
| `Decorators::on_double_click_stop` | `on_event_stop(listener::DoubleClick, \|cx, _\| ..)` |
| `Decorators::on_key_down` | `on_event(listener::KeyDown, \|cx, event\| ..)` |
| `Decorators::on_key_up` | `on_event(listener::KeyUp, \|cx, event\| ..)` |
| `Decorators::on_secondary_click` | `on_event(listener::SecondaryClick, \|cx, _\| ..)` |
| `Decorators::on_secondary_click_cont` | `on_event_cont(listener::SecondaryClick, \|cx, _\| ..)` |
| `Decorators::on_secondary_click_stop` | `on_event_stop(listener::SecondaryClick, \|cx, _\| ..)` |
| `default_dark_color` | `EditorCustomStyle::dark_theme` |
| `default_light_theme` | `EditorCustomStyle::light_theme` |
| `editor_gutter_view` | `EditorGutterView::new(..)` |
| `editor_view` | `EditorView::new(..)` |
| `FileInfo::path` | `FileInfo::paths` |
| `RadioButton::new_labeled_rw` | `RadioButton::new_rw(value, selected).label(label)` |
| `scroll::Handle` | `ScrollHandleClass` |
| `scroll::scroll` | `Scroll::new` |
| `scroll::Track` | `ScrollTrackClass` |
| `ScrollCustomStyle::vertical_track_inset`, `horizontal_track_inset` | `vertical_bar_inset`, `horizontal_bar_inset` |
| `ScrollExt::scroll` | `Scroll::new(..)` |
| `SimpleStyling::set_stretch` | `set_font_width` |
| `slider::AccentBarClass` | `SliderAccentBarClass` |
| `slider::BarClass` | `SliderBarClass` |
| `slider::slider` | `Slider::new(..)` |
| `StackExt::stack`, `ViewTuple::stack` | `Stack::new().children(..)` with a `flex_direction` style |
| `text_editor_keys` | `TextEditor::with_key_handler(..)` |
| `TextEditor::update` | `on_update` |
| `ToggleButton::on_toggle` | `on_change(\|on\| ..)` |
| `UnitExt::px` | `pt` |
| `WindowConfig::with_mac_os_config` | `mac_os_config` |
| `WindowConfig::with_transparent` | `transparent` |
| `WindowConfig::with_web_config` | `web_config` |
| `WindowState::is_clicking`, which was `AppState`'s | `WindowState::is_active` |
