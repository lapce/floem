# Changelog

## Unreleased
- `Style::flex_grow`, `flex_shrink`, `aspect_ratio` and `opacity` take any plain number: `1`, `1.0` or an `f32`. Rust 1.100 warned of `flex_grow(1.0)`. Breaking for a function of an app that passes its own `impl Into<f32>` on to one of them: it takes `impl Into<f64>` too.
- Breaking: an angle says its unit, `rotate(45.deg())` or `rotate(0.5.rad())`. A bare number was taken for radians, in floem 0.2.0 too, so `rotate(x)` there is `rotate(x.rad())`.
- `border` and its sides, and `outline`, take points as well as a plain number: `border(1.pt())`.
- `View::measure` gives a view that draws something of its own the size of it: text that wraps, an icon, a chart. Layout asks for it, and adds the padding and the border. `MeasureCx` says which width and height are settled and how much room there is.
- `ViewId::now` is the time of the view's window, which a headless test moves. `floem::Instant` is its type, on the web too.
- The docs of `floem::view` build a small view from start to end, and the new `rating` example is that view with its tests.
- `Effect`, `Memo` and `Scope` are in the prelude.
- `disable_default_event` keeps the event from the view itself again, as in floem 0.2.0, and not from its listeners alone: a `Scroll` with `PointerWheel` disabled does not scroll, and a `TextInput` with `PointerDown` disabled takes no caret and no focus. Unlike in 0.2.0 a view with `PointerDown` or `KeyDown` disabled still hears a `Click`. Disable `Click` to stop that.
- `listener::AnyDrag` hears every drag event, and `AnyDragSource` hears each once. The first heard nothing, and the second heard each twice.
- A double click soon after a click elsewhere is heard as one, and clicks are counted right for the rest of the window's life. Two quick clicks at two places used to leave the count wrong: `DoubleClick` did not come for a double click, and came for a single one.
- Clicks of two mouse buttons at one place are no double click. A right click and then a left one used to give `DoubleClick`.
- floem compiles for the web (`wasm32-unknown-unknown`) again, and paints there. On `main` it did not compile, and the app kept itself so busy that the browser never gave it a GPU.
- The open list of a `Dropdown` is never taller than its window has room for. A longer one scrolls, by the wheel, the bar and the keys, and opens with the current item in view. It used to run past the edge of the window, out of reach.
- A `max_height` for `ScrollClass` under `DropdownClass` limits the open list of a `Dropdown`. It used to do nothing.
- `Scroll::on_scroll(f)`, `scroll_style` and `Label::label_style` are back from floem 0.2.0, with `on_change`, `on_open` and `on_enter` beside them on other widgets.
- A `Scroll` that grows, or whose content gets shorter, moves back within its content in the same update. It used to take one more.
- `VirtualStack::scroll_to_item(item)` scrolls to the item whose index `item` gives, each time a signal it reads changes, whether the item is mounted or not.
- A click on the current item of an open `Dropdown` takes it: the list closes and `on_accept` runs. It used to do nothing.
- A `VirtualStack` that runs from right to left or from bottom to top shows its items. It was blank.
- `EventCx::pass_to(view)` gives the event a listener is handling to another view at once, and says whether that one lets it go on. The wheel over an editor's gutter scrolls the text so, and at the end of the text the view around it.
- `floem::dpi` is the `dpi` crate, whose `PhysicalPosition` a `ScrollDelta::PixelDelta` and a `PointerState` take.
- `HeadlessHarness::wheel` sends one wheel event with its phase and source, in pixels, lines or pages.
- A mouse wheel glides: a `Scroll` moves to where the notch takes it over several frames, 90 % of the way in 100 ms, and so does a press beside a bar's handle. It used to jump. `ScrollChanged` comes for each frame that moves the content, and a `scroll_to` to where it is shown leaves it on its way, as when two views follow each other. A touchpad, `scroll_to` and a drag of the handle move the content at once, as before. `ScrollCustomStyle::smooth_wheel(false)` turns the glide off, for a whole app through `ScrollClass`. In a test `HeadlessHarness::scroll_lines` ends where the glide does. After a press beside the handle, move the clock.
- A swipe on a touchpad, or the turns of a wheel that follow each other, belong to what was under the pointer when they began. A list that scrolls past another one goes on, where the other one used to take over, and a swipe past the end of an inner list no longer moves the outer one: the next swipe does. A wheel that rested for half a second, a pointer that moved 10 pixels or another modifier begins anew. In a test each call of `HeadlessHarness` that scrolls is one of its own, and the events of `wheel` follow these rules.
- A swipe that begins near an axis stays on it.
- On Wayland the content goes on after a swipe on a touchpad and slows down, as on macOS. A listener of `PointerWheel` hears that as events of the source `Momentum`. It ran in a real Wayland window with a made-up touchpad, and nobody has tried it by hand yet.
- A `Scroll` shows its content on whole pixels of the screen, so text keeps its shape while it moves. At the end of its content it shows that to the last part of a pixel. `ScrollChanged`, `on_scroll` and `ViewId::child_translation` tell the place that shows, so what an app puts beside the content stays in line with it. A slow swipe still adds up.
- A headless window with `show_titlebar(false)`, `movable` or `traffic_lights_offset` opens on macOS. It crashed the test. `AppWindow::with_window_handle` gives `None` in a headless window, where it gave a made-up handle.
- A tooltip is as in floem 0.2.0 again. It shows when the pointer comes onto its view with one move and rests there, where it took a second move. It stays while the pointer moves on that view, where a move closed it. It does not show during a drag. And it stands 10 pixels to the right of the pointer as well as below it, on the screen, whatever the scale of the app.
- A view that moves under the last place of a pointer that has left the window is not hovered. It heard `PointerEnter` and kept the hover style, as when a list scrolled on after the pointer had gone.
- A window knows where the pointer is as it comes in, not only once it moves. In a window that opened under a resting pointer the wheel did nothing until then.
- A window paints at whole frames of its screen. An animation, a transition or a loop of `Timer::next_frame` used to be late by its own work: one that needs 3 ms got 90 frames a second on a screen of 120 Hz, and during a transition a window on X11 painted as fast as it could. On Wayland and the web a frame comes when the system takes one.
- All that a window does in one frame reads the same time from `ViewId::now`: transitions, animations, the actions of `Timer::next_frame`.
- An action of `Timer::next_frame` asked for in a hidden window runs once the window shows. It used to be dropped.
- `Timer::next_frame` runs in a headless window, when the test moves the clock. `advance_clock` goes through the timers and the frames on the way, in the order of their times, where it used to jump to the end.
- On X11 without a compositor a window that was covered shows its own content again, as in floem 0.2.0.
- A `VirtualStack` with `item_size_fn` follows its sizes: it runs the function again when a signal the function reads changes, and when the items do, whatever their number. It used to do so only when the number of items changed, so its last items could be out of reach.
- A `VirtualStack` without a size function takes the new size when all its mounted items change theirs at once, as for a larger font. It used to keep the size it measured first, and stayed too short or too long.
- A `VirtualStack` with a padding mounts every item that shows. When scrolled it could leave out the first ones.
- A `VirtualStack` scrolled out of view keeps its size across. It used to lose it with its last mounted item, and the scroll view around it could lose its range too.
- `LayoutChanged` comes only when the view's own box changes: its size, its place in its parent, or its content box. It used to come for every scroll and transform of the view or of one above it too.
- `LayoutChanged::content_box_local` starts after the view's border and padding. It used to start at the view's own place in its parent, negated.
- An editor whose place gets shorter lays out for the new height. One of a few lines used to keep its old height and scroll into nothing, and one with `scroll_beyond_last_line` kept the bottom margin of its old height.
- An `EditorView` fills the content box of its parent. It used to take the size of the whole box, so a parent with a padding or a border that wraps the editor grew with each layout of it.
- `HeadlessHarness::open(view, size)` opens a window for a test as `Window::open` does in an app: it runs the view's function in the window and gives it the window. A test no longer has to make a `TestRoot` before its view. If the view's function panics, the window is closed and the thread can open another. `TestRoot` and `HeadlessHarness::new` stay for a test that needs the root itself.
- `custom_event!` works in an app's own crate, with floem as the only dependency. It used to compile inside floem alone. The event can be private, and can have more than one type parameter.
- A `Resource` keeps the fetch it waits for when its source changes and the key does not. The fetch used to be dropped, so the resource never got its data and never finished.
- `ArcRwSignal::get` and `with` work on any thread. They used to panic on a thread other than the one that made the signal.
- An effect can read an `ArcRwSignal` made in a scope that has been disposed. It used to panic. The signal goes with its last clone.
- With several apps in a process, each on a thread of its own as in tests, a `Canvas` and any other `SignalTracker` hears the changes of what it read. It heard none while another app ran. A tracker, an effect, an updater or a memo that an app drops, and a signal's readers when the signal goes, wake the other apps no more.
- When the last app on a thread has ended, what other threads still send there is dropped, with the handlers that waited for it. It used to stay queued.
- A timer that is cancelled never runs, also when it was due already and another timer due with it cancelled it. Timers due together run in the order of their times, and then in the order they were started. They used to run in a random order.
- A debounced action (`Timer::debounce`) runs also when the same value is written again while it waits. That write used to drop it, so it never ran for that value.
- Removing an overlay from code of another window removes it. The other window used to take it out and lay itself out, and the window that had it did not lay out. Removing a view that is no overlay leaves it.
- The signals and effects made while an overlay is built are disposed when it is removed.
- The file types of a `FileDialog` hold for saving too. They held for opening only.
- In the editor, a cursor key in one very long wrapped line is much faster. Finding where a row ends copied the rest of the line for every row before it, so the cost grew with the square of the line's length: an arrow key near the end of 100,000 characters took 100 to 240 ms. It now grows with the number of rows, and takes about a tenth of that.
- `Application::quit` closes every window before the app ends, in the order they were opened, once `AppEvent::WillTerminate` has been sent. Each window hears `WindowClosed` and its views' `on_cleanup` actions run, so a view can end what it started, such as a child process. On a quit neither used to happen. What still waits then, a timer or a window to open, is dropped, and so is what is asked for while the windows close. A `HeadlessApp` does the same, and has no windows after a quit; it used to keep them until it was dropped. An app that takes a window out of its saved session on `WindowClosed` now has to tell a quit from the user closing a window: `WillTerminate` comes before the first `WindowClosed` of a quit.
- A view that is being replaced or removed takes nothing more once its `on_cleanup` actions have run: no event, however it is routed, no state by `ViewId::update_state`, no accessibility action, and a children closure of its that waits to run does not. All of these could still reach it for a moment after the scope it was made in had gone, and code that read a signal of that scope panicked. So did a `TextInput` with a signal of its own when it was replaced, and the inspector when it was closed and opened again. A view that plays its remove animation still takes everything until the animation ends.
- Every crate of floem's has floem's version, and each asks for that version of the others, so a new floem never comes with an old crate. `floem-vger` keeps a number of its own, 0.4.0. An app that adds `floem_reactive`, `floem_store`, `floem_test` or `floem_mcp` itself takes the version of its floem.
- `floem_ui_events_winit` says it is `Apache-2.0 OR MIT`, as its sources do.
- Where a window's content is on the screen is measured from the screen's corner again, as in floem 0.2.0. On `main` it had come to be measured from the window's own corner, which put `Window::inner_position`, `Window::inner_bounds` and what `ScreenLayout` works out next to (0, 0) wherever the window was, and made `Window::set_inner_bounds` put the window in the wrong place. On Wayland and Android, which do not say where a window is, the first two are `None` again.
- `Window::set_outer_bounds` gives the window that size with its titlebar and borders. It used to come out larger by twice their size.
- `Window::move_by` moves the window from where it is, and two in one update add up. It used to move it from the last place the platform had reported, which is (0, 0) until the window first moves.
- `MacOsWindowConfig::movable(false)` stops the user moving the window, and a window with `show_titlebar(false)` cannot be moved unless `movable(true)` says so, both as in floem 0.2.0. On `main`, `movable` had come to set `movable_by_window_background`. It no longer touches it: an app that set `movable(true)` to have its window dragged by its background sets `movable_by_window_background(true)`, and `movable(true)` too if the title bar is hidden.
- `SelectionCornerRadius` rounds the highlight behind selected text in a `Label` and a `TextInput` again, 1 pixel if it is not set, as in floem 0.2.0. A transition on it moves it in steps.
- A `TextInput` paints again when its selection's colour or corner radius changes while text is selected.
- In the editor, moving, copying or pasting whole lines keeps every line a line, a last one with no line ending included. "cd" moved above "ab" in "ab\ncd" gave "cdab\n", and copying, or pasting before, after or over a visual selection, joined lines the same way. The text ends in a line ending only if it did before. Several carets and selections on one line move or copy it once and stay on it.
- Cutting with several carets on one line, `ClipboardCut` in insert mode, cuts the line once, and copying copies it once. The cut used to panic, and the copy had the line once for each caret. Cutting or copying a selection that reaches into such a line takes the two together.
- `PasteBefore` in normal mode leaves the cursor on what it pasted, as `Paste` does and as vim's `P` does: on the first line's first character that is not a space, or on the last character. It used to leave the cursor at the byte it was on, which could be inside a character, and the next key press then panicked. `JoinLines` keeps a selection on the text it was on.
- `DeleteLineAndInsert`, vim's `cc`, empties the line and nothing else. It used to leave the last byte of a last line, leave a bare "\n" of a "\r\n", and panic on an empty text. `DeleteForwardAndInsert` on lines selected linewise, vim's `c`, does the same. It used to join the next line up.
- In normal mode an empty line has nothing under the cursor (`Cursor::edit_selection`). `DeleteForward` and the other deletes that start at the cursor, `DeleteWordAndInsert` and `ClipboardCut` included, leave the text alone there. They used to take the line ending and join the next line up. `DeleteLine` and `DeleteLineAndInsert` no longer take the next line too, there or on lines selected linewise. Copying or cutting nothing leaves the clipboard as it was.
- A paste in normal mode goes in after the whole character under the cursor. After a character of several bytes it panicked.
- A move up, down or to the end of the line straight after an edit reads the text as it is. It used to read the line layouts from before the edit, and could land in the wrong place or panic.
- An operator with a motion, such as `d` then `w`, does nothing in a read-only editor, unless it is yank. It used to edit the text.
- A blockwise selection with both ends inside a "\r\n" no longer panics on delete. It takes the whole character at its last column, a double or triple click in normal mode selects up to a whole character, and a move by paragraph stops on one. Each could stop inside a character of several bytes. A double click in an empty editor in normal mode, and a `Movement::Offset` to the end of the text, no longer panic.
- The windows given to an `Application` before it runs open in the order given, as in floem 0.2.0. On `main` they had come to open last first, so the last one took the launcher's activation token and the first ended up in front.
- A settle of a `HeadlessApp`, a `HeadlessHarness` or an `AutomationHandle` returns `Ok` only once the app has done everything asked of it. An `Application::quit`, an `Application::reopen`, a context menu or an accessibility request asked for late in the settle could still be waiting. One that is not done in time is reported as `PendingKind::Updates`.
- What a view asks of the app while it is built under a `TestRoot`, before its `HeadlessHarness` is made, is done once the harness is made: a timer, counted from then, or a new window. It used to wait until something else woke the app, so a timer did not fire however far the clock was advanced, and a harness with a `TextEditor` never settled. If no harness is made, none of it reaches the next test on the thread.
- `AppConfig::app_id` names an app's windows for the desktop, and `WindowConfig::app_id` names one window instead: the `app_id` on Wayland, both parts of `WM_CLASS` on X11. Give the name of your `.desktop` file without the ending, and the dock shows its icon and groups the windows. Without either, windows are named as before.
- The first window an app opens on Wayland or X11 takes the activation token of the launcher that started it, so the launcher stops showing the app as starting. With `AppConfig::activate(false)` it does not, and the launcher shows that until it gives up waiting.
- On Windows `WindowConfig::window_icon` is also the taskbar's icon.
- Every editor on a `TextDocument` keeps its cursor, selections and earlier selections on the text they stood at when that text is edited: in another editor, by undo or redo, or by the app through `Document::edit`. They used to keep their old offsets, and the next key press could panic. Text being composed moves too. An edit made elsewhere does not scroll an editor to its caret. An `ExtCmdDocument` around a `TextDocument` works the same; a `Document` of your own that wraps one passes it on with the new `Document::text_document`, and one that holds its own text still moves the cursors itself. `Cursor::apply_delta` also moves `history_selections`. An app that moves cursors itself when a `TextDocument` changes, in an `add_on_update` handler or after its own `edit_single`, now moves them twice: drop that code.
- An editor keeps the last 100 earlier selections for `SelectUndo` and drops the oldest. The list used to grow with every arrow key and click, without end.
- `TextDocument::add_on_update` handlers hear of an operator with a motion, such as delete or indent to the next word. They did not. Handlers run once every editor's cursor, the editing one's included, stands where the edit put it. `TextDocument::clear_on_updates` clears only the app's handlers.
- `Editor::update_doc` puts a cursor that would be past the end of the new text, or inside a character, at the nearest place before it that is not, and drops the earlier selections.
- A view that is removed no longer panics the window through what was still waiting for it. `ViewId::register_listener` in the same update as the removal panicked at the next layout, and a closure given to `animation`, or to an animation's `start`, `pause` and the like, panicked when it ran again after the removal. What is queued for a removed view is now dropped, except what acts on the window, such as `ViewId::clear_focus` or an event routed to every view. A setter called on a removed `ViewId`, such as `set_child_translation`, `set_scope` or `set_hidden`, no longer changes what every other removed `ViewId` reads.
- Selected text in a `Label` or a `TextInput` is painted over its highlight, as in the editor. The highlight used to cover it, which tinted the text, or hid it with an opaque `selection_color`.
- A view no longer gets a style that is not its own from the style cache. It could get the style of a class rule or responsive rule from before a change, of a view beside it whose style differed only in a gradient's direction, an image, a stroke's dashes, caps or joins, a custom `ObjectPosition`, an oblique font angle, a `TextOverflow`, a `LocaleMap`'s texts, an unset value against a zero one, or a `with_theme` value under a selector. Views that share a style whose `with_theme` or `with` value under a selector reads a signal all follow the signal; only the first did. A disabled, selected or hidden state that such a value sets turns with the signal; it used to stay. A `Style::defer` effect also runs each time the style is resolved, as its docs say; the cache used to skip it. A type of your own that is a style value must hash all of itself in `StylePropValue::content_hash`: the default hashes the `Debug` text, so a type whose `Debug` leaves a part out needs its own. The cache now keeps a view's style, and what its closures captured, until it drops the entry or the window closes.
- A `VirtualStack` whose style sets no direction is a column. Its items used to lie side by side while it counted them as a column, and with less room than its items the window could lay out for ever. To lay the items side by side, set `flex_row()`, which now works: the list mounts the items that show across its width and scrolls along it. A list that changes direction while it is open follows. A list that sets `flex_col()` is unchanged.
- A `VirtualStack` with next to no room, such as one with `min_size(0, 0)` in a full column, no longer lays out for ever. The list mounted and dropped a row for differences in what shows that were only the layout's rounding. It now ignores those, up to 0.01 pixels, or more in a list over about 80,000 pixels long: about 2 pixels at 20,000,000. Scroll steps smaller than that still add up.
- `WindowConfig::apply_default_theme(false)` keeps the default theme's look off the window's views again, as in floem 0.2.0. On `main` it had come to change only the window's background. An app that sets it to `false` and tracked `main` loses the theme's colours, font size, line height, padding, borders, hover and selected styles, focus rings, cursors, tooltip and scroll bar looks, and styles what it wants itself. It also sizes the widgets whose size came from the theme: a toggle button and a radio button have no height of their own, and a checkbox and a dropdown's arrow fill the space they are given. Focus, the Tab order, the keys that work a widget, and selecting and copying a label's text stay as they are with the theme, and `with_theme` still gives the light or dark design system of the window's theme. Nothing changes with the setting on, the default.
- `Window::theme` gives the theme floem shows the window in, on every platform and in a headless app, and `Window::toggle_theme` and `Application::toggle_global_theme` go to the other one. On X11 and in a headless app `Window::theme` was always `None`, so the toggles only ever went to light. `Window::theme` now also answers while a window's view is built.
- An accessibility action, from a screen reader or `AutomationHandle::perform_action`, that changes another window updates and paints that window at once, as a click does. It used to wait for some later event.
- A window that resizes itself with `Window::set_inner_size`, `Window::set_inner_bounds` or `Window::set_outer_bounds` is laid out and painted at the new size when the platform applies it at once and sends no event, as Wayland can. It used to stay at the old size until something else resized it.
- A headless window takes the size these calls ask for. It used to ignore them, so a test that calls one can now see its window resize.
- A window closed before its GPU resources arrive, such as one that closes itself while it opens, no longer ends the app with a panic.
- A window opens in its `WindowConfig::theme_override`, else in the theme of `AppConfig::global_theme`, else in the platform's, else light, on every platform and in a headless app. On X11 and in a headless app both settings did nothing. A theme asked for this way now stays when the platform's theme changes, as one set with `Window::set_theme` does. `Window::set_theme(None)` gives it up.
- A window of a headless app follows its `WindowConfig`'s `title`, `apply_default_theme`, `transparent` and `font_embolden`, as a real window does. They used to be dropped, so its title was empty, its background was always the default theme's, and its screenshots never emboldened text. A test that reads a headless app's background or its text pixels can change. Two things change with no setting of the app's own. A window with no title set is named after the executable, and under cargo that name ends in a hash that changes from build to build, so set a title in a test that snapshots the tree. On macOS, where `font_embolden` defaults to 0.1, text in screenshots gets bolder.
- `floem_test::AccessibilityTree` can be made from a full AccessKit `TreeUpdate`, such as the one `AutomationHandle::tree` returns, with `AccessibilityTree::from`. It could only be read from a harness.
- A `HeadlessHarness`, and a `HeadlessApp`'s windows, paint a frame after a pass over their updates that leaves a paint requested, as a real window does, so a view whose `paint` panics fails a test that shows it. They used to paint only when a test asked for a picture. Input, `rebuild`, `settle` and a resize run such a pass; `process_update_no_paint` paints nothing. The frame's draws are not kept; `paint_record` still returns a frame's draws. Views' paint code and `UpdatePhasePaintPresent` listeners now run in tests that never asked for a picture, so such a test can fail there, and a listener that writes a signal its view reads on every frame keeps a `settle` from ending, as it does in a real window. A headless app answers a settle asked for through an `AutomationHandle` once the frames its input asked for are painted. `counts().paints` counts these frames, so it can be above zero without a screenshot. `HeadlessHarness::set_painting(false)` turns this painting off, for a benchmark that times updates. `paint_requested` still says whether a paint was requested since the last `clear_paint_request`, painted or not.
- A harness's or headless app's frame, one from `paint_record` included, panics if a view leaves a clip or a layer pushed at its end, or pops one another view pushed, and names the view. Balance `clip` with `clear_clip`, and `push_layer` with `pop_layer`, in the same view. A pop with nothing pushed is still harmless, and real windows are not checked.
- A view that calls `ViewId::request_paint` each time it paints no longer keeps a settle from ending, in real windows too: a queued paint request does not count as pending, as a scheduled one already did not.
- Dropping a `HeadlessHarness`, or a `HeadlessApp` with windows open, closes its windows as a real window closes. They used to be torn down without closing. Three things change for tests. A `WindowClosed` listener runs when the harness or app drops, unless the thread is panicking. If the dropped window's root was the current one, no window is current afterwards, even while another harness lives, so what a test then asks of the current window is dropped, and a view it builds then is of no window and cannot be shown in a later one: make a new `TestRoot` first. If another live harness's root was current, it stays current. And dropping one harness no longer drops the messages queued for the views of another that lives.
- `HeadlessHarness::set_size` and `set_scale` send the window the platform's resize and scale events, as its pointer and key methods send theirs, so tests run the app's handling of them. They used to set the size and scale on the window directly. Three things change for tests that use them. A resize event carries whole physical pixels, so `set_size` rounds a size that is not whole at the window's OS scale, halves up: at scale 1, a width of 100.5 gives 101. A scale change keeps the logical size, and a resize event with that size at the new scale follows it, so a `WindowResized` listener runs. And the window's pending updates and the app's queued work run before they return, as after an input event. A headless window's platform window, a `MockWindow`, now reports the size and scale of the last resize and scale event it was sent.
- With nothing focused, key and IME events go to the app's view, the view the window's view function returned, as `body` gets them in a browser: capture runs from the window root down to it, it is the target, and bubble runs back up. Typing keys, key ups and IME input used to be dropped while nothing had focus, so a handler on the app's outermost view never saw them. A shortcut-like key it does not handle still reaches the other views with a key listener, and no view gets it twice. The app's view does not become focused: it gets no `FocusGained` and no focus style, and `focused_view` stays `None`. Tab and the other default actions are unchanged, and a handler on that path can prevent them. With a view focused, nothing changes. Built-in views that act on keys without checking focus now act when one of them is the app's view and nothing is focused: `List` moves its selection on Up, Down, Home and End, `VirtualList` on the arrows along its direction, Home and End, `Slider` moves on Left and Right, and `Dropdown` opens or closes on Enter or Space. Views that check focus first, such as `TextInput`, a selectable `Label` and the editor, still ignore keys until focused. An app that wants the old behaviour returns early from its handler when `cx.window_state.focused_view()` is `None`.
- Synthetic pointer input can press the back and forward buttons, `SyntheticButton::Back` and `SyntheticButton::Forward`, and hold modifiers for a press and release. The MCP tools `click_at`, `pointer_down` and `pointer_up` accept `back` and `forward` for `button`, and a `modifiers` list in the form `press_key` takes (ctrl, shift, alt, meta); an unknown button or modifier is a tool error naming the accepted ones. Breaking: `SyntheticInput::Click`, `PointerDown` and `PointerUp` have a `modifiers` field; code that builds them adds `modifiers: Modifiers::empty()` for a press with none held. Breaking: a `match` on `SyntheticButton` covers `Back` and `Forward`.
- A `Scroll`'s range is its scrollable overflow as taffy computes it: the child's margin box, in-flow content that overflows the child, and absolutely positioned descendants whose containing block is inside the scroll view. It used to be the child's size, so an absolute box placed past the child, or content overflowing it, could not be scrolled to, and a child with a top margin could not be scrolled to its end. A child's bottom or right margin now adds that much range. Fixed boxes, and absolute ones placed against a view outside the scroll view, do not extend it. Wheel and drag scrolling, the bars, `scroll_to`, `scroll_to_percent`, scrolling into view and the accessibility scroll range all use it.
- A `TextInput` lays its text out in its content box. Its text node used to be 100 times the content box tall, so the input reported about 100 times its height in scrollable overflow.
- A window opened once the app holds GPU resources paints on the CPU when its GPU surface cannot be made, and prints the error as the first window does when it has no GPU. It used to panic with "can create second window".
- `Window::current`, and the functions of `floem::action` that act on the current window, have the window their caller belongs to, with several windows open too.
  - An effect, a memo or an updater has the window it was made in. One made outside any window, before `launch` for example, has the window whose code wrote the signal, or the last window floem handled if no window's code did, as with a channel written from another thread. Effects used to have whichever window floem handled last.
  - A handler of `Emitter::on` or the editor's `Listener` has the window it was registered in, or that of the code that emits.
  - A timer, or the handler of a value sent from another thread, of a window that has closed has no window. Its window requests are dropped, and it can build views, which show nowhere. It used to act on another open window, or, after the last one closed, on the closed one.
  - The listener of `Application::on_event` has no window. It used to have the last one floem handled. To act on a window there, use its `Window`. What it tells a window is now done in an app at rest too; it used to wait for the next thing that woke the app.
  - A window can be asked and told by its `WindowId` in the function that makes its view. Its scale read as 1 there, its bounds as `None`, and what it was told was lost. One told `set_visible(false)` there does not come up for a moment first.
- What a window is told is done in the order it was told, whether by its `Window`, by an old function of `floem::action` or by both, closing it and `Application::set_global_theme` included. `set_visible(true)` and then `focus()` used to ask for the focus first, which a hidden window does not get.
- What is told to a window that has closed is dropped. A later window could get it, where the platform gives a new window an old one's id.
- A pointer press ends the focused element's `:focus-visible` state when that element got focus from keyboard navigation, including a press on the element itself or on a non-focusable child that resolves to it. The element keeps focus and gets no focus events. It used to stay focus-visible after the press, because the focus did not move and nothing restyled it.
- `WindowState::focused_view()` returns the view that owns the window's focused element, or `None` when nothing is focused. It changes in the same update as every focus move. With focus on a view's own element, `is_focused` holds for exactly that view; with focus on a child element a view owns, it is the owner, for which `is_focus_within` holds and `is_focused` does not.
- `FocusScope::new().contain(true)` makes a focus scope contain keyboard navigation. With focus inside it (the scope's own view or any view below it), Tab and Shift+Tab move only among the keyboard-navigable elements inside it and wrap at the ends, and Alt+arrows move only among them without wrapping; explicit order, reading order and groups apply within the scope. A scope view that is itself keyboard navigable is one of those elements. With nothing navigable inside, Tab leaves focus where it is. When contain scopes nest, the innermost one holding focus applies. Tab from outside every contain scope can move focus in, and a pointer click, `request_focus` and `clear_focus` can move it out. Contain and restore can be set together.
- `FocusScope` and the `focus_scope` style method make a view a focus scope. `FocusScope::new().restore_focus(true)` makes it a restore scope: when focus enters it from outside, floem records the element that had focus and whether that focus came from keyboard navigation, and when the scope is hidden or removed while it holds focus, focus returns to that element, with the same keyboard-navigation state, if it is still in the window, visible and focusable. Otherwise focus moves as for any hidden or removed view. Focus leaving the scope any other way (a click, Tab, `request_focus`, `clear_focus`), or a style change that turns restore off or removes the scope, drops the record. Nested restore scopes keep a record each; when one hide or removal closes several, focus goes to the outermost one's record.
- A `Dropdown`'s list is a restore scope. Closing it by an item click, Enter or `show_list(false)` returns focus to what had it before the list took it, the trigger when the list was opened from it. Focus used not to return there. Closing it by a click outside leaves focus where the click put it, as before.
- When the focused view is hidden or removed, focus moves to its nearest focusable ancestor that is still in the window and visible, or clears with none, in the update that hides or removes it. A hidden view used to keep focus and keep receiving keys, and a removed one stayed on the focus path. The hidden view gets `FocusLost`, a removed one gets nothing, and the ancestor gets `FocusGained`; the new focus is not keyboard-navigation focus, so it is not focus-visible.
- A `HeadlessHarness` takes the app updates raised while its window is built, such as a callback after the next animation frame or a timer, and settles once they are done. The first harness on a thread used to build its window before its app ran, so those updates were lost and the harness never settled. A headless window still drops callbacks after an animation frame, as it cannot render.
- Responsive styles (`responsive`, `min_window_width`, `max_window_width` and `window_width_range`) match the window's layout width, its width divided by the window scale, and are matched again when the window scale changes. They used to match the width before the scale, and only on a resize, so at a window scale above 1 a view took the styles of a wider window than it was laid out in, and below 1 of a narrower one. A headless window picks its breakpoint when built, as a real window does; it used to start at the smallest, so its first resize or scale change restyled every responsive style even when the width stayed in one breakpoint.
- A `Dropdown`'s open list opens at the dropdown and is kept inside the window, padded, when it opens, when it or the dropdown moves, and when the window is resized. It used to be kept inside only on a resize, so it opened unclamped, and a list open from the start opened at the window's top-left. The window it is kept inside is its layout size, the window's size divided by the window scale; it used to be the size before the scale, so at a window scale above 1 a list could sit past the right or bottom edge, and below 1 it was pulled in from where it fits. The padding now counts the list's top margin, which the bottom edge used to leave out.
- A pointer event's click count stops at 255 in a run of more than 255 presses at one place. The 256th press used to overflow the count: debug builds panicked, and release builds wrapped it to 0, so the presses after it acted as single, double and triple clicks again.
- Memos compute when something needs their value, and observers run in the order their writes were made. A write marks the memos and observers (effects, updaters, signal trackers) that read it, and everything downstream of those memos, and queues the observers at that write. The flush runs them in write order, then creation order. An observer whose only changed sources are memos first brings those memos up to date, in the order the memos were created, and runs only if one of them changed; one that reads a written signal directly runs. A stale memo read anywhere else computes at the read. Memos used to compute early in the flush, ahead of every observer, whether or not anything then read them, and an observer behind a memo ran at the memo's change. So a memo nothing reads after a write no longer computes, an observer behind a memo can run before or after an observer it used to follow, and a memo whose compute writes a signal or reads state outside the runtime does that when it is pulled. A memo's compute at creation, an observer's first run, batches, `Effect::flush`, the run limit and emitter deliveries are unchanged. Breaking: the memo count report drops the columns that counted the flush's early computes, and `MemoCount` its `flush_unneeded` and `flush_unread` fields.
- In builds with debug assertions, `floem_reactive` can trace observer runs, so two runtimes can be compared test by test over a whole suite. Set `FLOEM_RUN_TRACES_DIR` to a directory and each thread writes `run-trace-<test>-<process id>-<thread number>.tsv` there when its runtime drops, when `write_run_trace()` is called, and when a `HeadlessHarness` or `HeadlessApp` drops. Each row is one run, in the order they ran: its kind (`effect`, `updater`, `tracker` or `delivery`) and where the effect, updater or signal tracker was created, or for the delivery of an emitted value to its handlers, the emitter. A first run is a run; a tracker's `track` and each of its `on_change` calls are runs; a memo compute is not. The test is nextest's binary id and test name joined by `$` when nextest runs the process, else `FLOEM_RUN_TRACES_LABEL` when a harness sets it, with characters other than letters, digits, `_`, `-` and `.` replaced by `_`; with neither, the file is `run-trace-<process id>-<thread number>.tsv`. Two runs' traces pair by test, then by each thread's position among the test's threads. `run_trace()` returns the thread's runs. Each write replaces the thread's file; a trace that cannot be written prints a line to stderr. An unset or empty variable traces nothing, and builds without debug assertions compile none of it. `SignalTracker::new` records its caller as the tracker's creation site.
- Breaking: `Editor::screen_lines` is a `Memo<ScreenLines>`, derived from the viewport, the styling, the document and its cache revision, and the text layouts created for visible lines. It used to be an `RwSignal` an effect wrote. Reading it is unchanged; code that wrote it cannot, and nothing needs to: a document or styling change, a scroll or resize, a wrap change and a layout created on screen each recompute it. A layout created above or below the visible lines recomputes nothing, as before, and a recompute that gives equal screen lines reruns none of their readers.
- Building an editor text layout reads the editor style's text and phantom colours, wrap method and whitespace rendering untracked. A cached layout never followed those values, and now a freshly built one does not either: an effect that calls `Editor::text_layout` or `Editor::text_layout_trigger` and builds a layout is no longer rerun when they change. The screen lines follow a wrap change through the editor's viewport effect.
- In builds with debug assertions, `floem_reactive` can count memo computes, to show which memos compute values nothing reads. Set `FLOEM_MEMO_COUNTS_DIR` to a directory and each thread writes `memo-counts-<process id>-<thread number>.tsv` there when its runtime drops, when `write_memo_count_report()` is called, and when a `HeadlessHarness` or `HeadlessApp` drops. Each row is a memo creation site, its memos' computes (the first included), the computes nothing read before the memo computed again or was disposed, the computes that gave a value equal to the one before, the computes not read yet when the report was written, and the signal writes made while the memo computed. Any read counts: tracked or untracked, by an effect, a memo or plain code. `memo_counts()` returns the thread's counts. Each report replaces the thread's file; a report that cannot be written prints a line to stderr. An unset or empty variable counts nothing, and builds without debug assertions compile none of it.
- Results from other threads arrive as events, not effect runs: `create_ext_action`'s action, `update_signal_from_channel`'s writes and every receiver-signal executor's poll or write (event-loop, std-thread and tokio; so `ChannelSignal`, `StreamSignal`, `FutureSignal` and `Resource`) run as a delivery of an `Emitter`, on the thread that asked, at idle, in the order queued. A callback's writes reach effects after it, and it no longer counts as an effect run or as an effect's writes. Breaking: a signal read while an executor polls, its first poll at creation included, subscribes nothing. It used to subscribe the executor's effect, so a change to that signal polled again; read the signal outside the future or stream and pass the value in. What each path writes per delivery, when an event-loop executor polls, and what a disposed scope or a `Resource` that fetches again stops are unchanged. `ArcRwSignal` is still a signal, and `ExtSendTrigger`, `create_trigger`, `register_ext_trigger` and the executor functions keep their signatures.
- `Effect` and `Memo` docs say what each is for: an effect for side effects, a memo for state derived from state, and an `Emitter` for a sequence of values every handler must see.
- Starting an app no longer panics when another thread holds an `AutomationHandle` it made before running its own app. With apps on two threads, that panic depended on which thread started first. `AutomationHandle::new` still panics on a thread other than the one `Application::run` registered as the UI thread. Before any app registers one, and in a process running only headless apps, every thread counts as a UI thread, so a handle made on a thread that never runs an app is now accepted and its calls are never answered.
- In builds with debug assertions, `floem_reactive` can count the signal writes made while an effect runs, to show where effects keep state in sync by writing signals. Set `FLOEM_EFFECT_WRITES_DIR` to a directory and each thread writes `effect-writes-<process id>-<thread number>.tsv` there when its runtime drops, when `write_effect_write_report()` is called, and when a `HeadlessHarness` or `HeadlessApp` drops. Each row is a write site, the running effect's creation site, its writes, and those of its writes that queued an effect or memo other than the one running. Writes at top level, in a batch, in an `Emitter` handler and in a memo body are not counted. `effect_write_counts()` returns the thread's counts. Each report replaces the thread's file; a report that cannot be written prints a line to stderr. An unset or empty variable counts nothing, and builds without debug assertions compile none of it.
- `floem_reactive::Emitter<T>` delivers every value emitted to every live handler once, in emit order: `emit(value)` sends, `on(handler)` registers. Unlike a signal it keeps no value and coalesces nothing, so 100 emits in one batch reach a handler as 100 calls, and its handlers are callbacks, not effects: a signal read in one subscribes nothing. An emit outside any batch or effect run delivers before it returns; inside one it is queued with the effects that writes queue, in the order they were caused, and delivered when the outermost batch or run ends or at `Effect::flush`. Delivering a value holds the runtime as an effect run does: its handlers' writes and emits queue, the effects they reach run after all of that value's handlers, and `Effect::flush` inside a handler does nothing. An emitter belongs to the scope current when it is made, and a handler to the scope current when it registers. The editor's `Listener` is built on it, with the same API and delivery; its handlers no longer run as effects, so they no longer count as effect runs.
- Disposing a scope disposes its whole subtree in a fixed order: first every effect and memo in it, child scopes' included, newest first, then every signal and scope in it, newest first. So when an effect's value or a memo is dropped, every signal of the disposed subtree is still alive, whichever scope the reader sits in. The subtree used to go scope by scope in hash order, so a reader could outlive the signal it reads. This holds for `Scope::dispose` and for everything that disposes a scope: an effect or memo rerunning, and a view being removed. A signal disposed on its own tears its readers down in the order they were created. `floem_reactive` keeps a memo's sources, a signal's subscribers and a scope's children in creation order, so a memo read inside a batch checks its sources in the order they were created; that order used to follow a random hash seed.
- A headless window builds its view inside the window's scope, as a real window does, so the signals and effects its view function makes end when the window closes. They used to belong to whatever scope was current and outlive the window. A lazy view (`Box<dyn Fn() -> V>`) given to `HeadlessHarness` is built there too; a view built before it is handed to the harness keeps what it made in the scope it was built in.
- `AppEvent::WillTerminate` is sent on every platform before floem ends its event loop, once per run: on `Application::quit`, or when the last window closes with `exit_on_close` set, before that window's `Closed` event, while the app's windows and state still exist. It used to be sent only when winit destroyed the app's surfaces, which happens on Android alone, and on Android it still is. An exit floem does not start, such as the platform ending the process, sends nothing. The widget-gallery example's "terminating" line now prints when it quits on desktop.
- Breaking: menus are floem's own types on every platform. On macOS and Windows, `floem::menu`'s `Accelerator`, `Icon`, `NativeIcon` and `PredefinedMenuItem` were muda's; they are floem's now, with `BadIcon`, `AboutMetadata` and `AboutMetadataBuilder` beside them, and they keep muda's constructors, methods and accelerator strings. `Accelerator::new` takes the `Modifiers` and `Code` that `floem::prelude` exports. `floem::muda`, `MudaMenu`, `MudaSubmenu` and `Menu::muda` are removed; code that used them imports from `floem::menu` instead. Building a menu with `Menu::new()`, `item`, `submenu` and `separator` is unchanged. A window turns the menu into a native one when it installs a window menu or shows a context menu, with the same items and ids as before. An accelerator on a key muda cannot name, such as `Code::KeyboardBacklightToggle`, shows no accelerator in the native menu and logs a warning once. `floem::menu::items` has the menu and item types a builder makes.
- `Application::new_headless` and `run_headless` run an app with no OS event loop, on any thread, test threads included. `run_headless` opens the app's windows on mock platform windows and returns a `HeadlessApp`, which lists the windows, sends a window winit window events, settles every window, moves the app's held clock, and reads a window's menu and the last context menu it showed. Its windows open and close through the same code as a real app's, and `new_window`, `close_window`, `Application::quit` and timers reach the app of the thread that made them. A headless app never renders, creates no native menu, and has an in-memory clipboard of its own.
- `HeadlessHarness` is a window of its thread's headless app. Harnesses alive together on one thread share that app, so a harness's `settle` and `advance_clock` cover every window of the thread's harnesses. Its pointer, wheel, touch, key and text helpers send winit window events, which floem translates as it does a real window's: a key's location follows its code, a click at the same place within the double-click time of the last, on the window's held clock, counts as a second click, a wheel event first moves the pointer to where it turns, and a close request the window does not prevent closes it. `is_window_closed` reports a window the app closed, by a close request, `close_window` or `Application::quit`; input, a frame or a read of its views then panics. The app ends only when the thread's last harness drops: `Application::quit` and closing the last window close every harness window instead. `dispatch_event` still sends a floem event straight to the window. Starting a `HeadlessApp` on a thread where a harness is alive, or a harness where a `HeadlessApp` runs, panics.
- `floem::take_close_window_event_count`, a doc-hidden test helper, is removed. An app that a headless harness runs takes the close events it counted, so it always returned 0 there.
- Several threads can each run an app. `floem_reactive`'s UI thread is per thread: each app thread registers itself, and `set_sync_effect_waker` sets that thread's waker. A sync signal written from any thread queues each effect that reads it for the thread that effect belongs to and wakes that thread's app, and a scope or signal disposed from another thread stops each of its readers on its own thread. Automation handles and the diagnostics automation reads belong to the app of the thread that made them.
- floem_mcp's `snapshot` outline writes a node's description, quoted, after its name and value, and marks a node that can expand but is not expanded `collapsed`. Other lines are unchanged.
- `floem_reactive::on_diagnostic` reports to a hook each diagnostic raised on its thread, every occurrence: an effect, updater or memo whose signal was disposed with a scope it is outside of (`DiagnosticKind::DisposedReader`, debug builds only) and an effect skipped at its run limit (`DiagnosticKind::RunLimit`). The `tracing` output is unchanged.
- `HeadlessHarness` fails the test when it is dropped if a diagnostic was raised on its thread while it lived and the test did not expect it with `expect_diagnostic` or `expect_diagnostic_at`. `ignore_diagnostics` turns the check off, and it is skipped while the thread is already panicking. Diagnostics raised while a harness tears down its window, its own or another's, are not checked. `floem::diagnostics::DiagnosticsGuard` is the same check without a harness.
- An app or harness serving automation keeps the diagnostics raised on its UI thread, up to 100, counting any past that as dropped. `AutomationHandle::diagnostics` and floem_mcp's `diagnostics` tool return those raised since the last read.
- `HeadlessHarness::settle` repeats floem's work until none is left: queued effects, update messages and the passes they need, values other threads have sent to the harness's thread, and timers due on the harness clock. It does not move the clock. `AutomationHandle::settle` does the same for a window of a running app or a harness serving automation, and floem_mcp has a `settle` tool. Each fails with the items still pending once its bound has passed (10 seconds unless the call sets one).
- `floem::settle::PendingWork` lets an app register work a settle waits for: a guard made from the UI thread's handle, from any thread, holds that thread's settles until it is dropped. A settle of another thread ignores it.
- `Timer::after` measures its delay on the window's clock, so in a headless harness a timer falls due as `advance_clock` moves the clock. In a running app that clock is the system clock, as before.
- A value sent from another thread is handled on the thread that made its sender. An app or harness leaves the values of another thread queued, for that thread to handle. When a thread exits, the values still queued for it are dropped, and so is any sent after.
- `AppConfig::activate(false)` opens an app's windows without taking focus. On macOS the app is not activated at launch while another app is active, and its windows open without activating it; on Windows windows open without being activated; on every platform `Window::focus` does nothing. On X11 and Wayland windows open as before. The default, true, changes nothing.
- Each callback floem makes into app code runs as one `Effect::batch`: an event's dispatch (its listeners and views' own event handling), the handler of a value sent from another thread, a timer, an animation callback, a menu action, the app event listener (`Application::on_event`) and a deferred reactive set-up. The effects their writes reach run once, when the callback returns, with every write applied, before floem goes on, so the update after it sees the views they built; a row that one write adds to a `keyed_children` list and another fills is built from both. They used to run at each write. A write outside any floem callback still runs its effects at once. Code in a callback that writes and then reads what an effect keeps (a value it copies, views it builds) now reads the old value: read it after the callback, or call `Effect::flush()` after the write.
- `Effect::flush()` runs, inside a batch and outside any effect, memo or tracker run, the effects the batch's writes have queued so far, so code in a floem callback can read their results before it returns. Elsewhere it does nothing. Each flush has its own limit of 100 runs per effect.
- The editor's `Listener` delivers every value sent to every handler that exists when it is sent, once and in send order, including values sent in one batch or one effect run. It used to hold only the last value, so sends sharing a batch or a run reached its handlers as the last one alone. Outside any run, handlers run before `send` returns, as before batching: inside a batch `send` flushes, which also runs the other effects the callback has queued so far, so the callback's writes after a send land after the handler's. A handler added later runs once with the last value sent before it, as before.
- A view's `on_cleanup` actions run before the scope it was built in is disposed when `keyed_children`, `children` with a closure, `stateful_children` or `DynamicContainer` removes it, including views built while others leave and then replaced or removed with their parent. They used to run after, so a cleanup that read a signal of the view's own scope panicked. They run untracked, once.
- Use by default `std::sync::mpsc::channel` and place crossbeam behind the `crossbeam` feature [#775](https://github.com/lapce/floem/pull/775)
- The understory crates floem uses (`understory_box_tree`, `understory_index`, `understory_event_state` and `understory_focus`) are copies inside floem, published as `floem_box_tree`, `floem_index`, `floem_event_state` and `floem_focus`, instead of git dependencies on forest-rs/understory. Their library names and every Rust path, `floem::understory_focus` included, are unchanged.
- A `Label` is one taffy node: it measures and places its text itself, with no child node for the text. Code that inspects the raw layout tree through `ViewId::taffy` finds no children under a label; the label's own layout holds its size.
- Pointer and keyboard events, hover and focus step from a view to its parent view, not to the box that holds its box. A view's sub-elements still step along the box tree, overlay content still steps to the window's root, and `scroll_to` still reaches the scrolls that hold the view's box. Tab and arrow-key order is unchanged.
- Keyframe animations play at their stated speed. From their second style pass they used to count their run time twice and run ahead, and a resumed animation lost the time it had run before its pause.
- A keyframe animation whose first keyframe is after 0% or whose last is before 100% moves from and toward the view's computed style outside them, inherited values included, or a property's default where neither sets it, as CSS's implicit 0% and 100% keyframes do. Values that cannot interpolate, such as no background and a colour, switch halfway through each segment, as CSS animates them discretely. Past the last keyframe every animated property used to freeze at whatever value the last frame before it computed, which varied with frame timing.
- A GPU that refuses a device at wgpu's default limits is asked again at its downlevel limits, and the first refusal is printed. A window that gets no GPU resources at all (no surface, no adapter, or a device refused at both) paints with the CPU renderer and logs why, instead of panicking at startup.
- The tiny-skia renderer draws an svg from a raster made at the size it is drawn. It used to rasterise an svg once, at the size of its first draw, and stretch that to every later size, so an svg first drawn small (under a scale animation, say) stayed blurred or a grey square.
- On Linux, FreeBSD and wasm32, floem's built-in context menu stays open after a pointer release. A menu opened from a pointer-press handler no longer closes on that press's own release; a press outside the menu still closes it.
- floem on Linux no longer needs GTK to build or run. Its menu item types there are floem's own instead of muda's, and the built-in menu shows what it showed before.
- A view outside floem can size itself from its content as floem's own leaf views do: `LayoutNodeCx`, `LayoutTree`, `MeasureFn`, `FinalizeFn`, `BaselineFn` and `MeasureFnCx` are public at `floem::view`, and `MeasureFnCx::leaf_input` gives what taffy asked of the leaf being measured.
- A `popout_menu` or `context_menu` on a view opens for clicks on its descendants too, as before the box tree event rework: the nearest enabled view with that kind of menu opens it. Only `prevent_default` on the click stops it; a handler that stops propagation no longer keeps its ancestors' menus shut.
- On the tiny-skia renderer, an antialiased rect under 2 device px wide is drawn with tiny-skia's path fill. Debug builds used to panic in tiny-skia's rect fill when such a rect crossed a pixel boundary. Its edge pixels can differ slightly from before.
- `create_ext_action`, `update_signal_from_channel` and `Timer::after` work before any window opens. Their callbacks run with no current view instead of panicking with "view id must have been set before getting". With no current view, the action of `Timer::next_frame` never runs, `Window::theme` returns `None`, and what `Window::current` is told is dropped.
- In an app with several windows, a view's own requests (`request_layout`, `request_mark_view_layout_dirty`, the box tree requests, `request_all` and listener registration) go to the view's window. They used to go to whichever window was current. Views rebuilt by `dyn_view`, `children` with a closure, `stateful_children` and `keyed_children` join the builder's window. They used to join the current window's box tree. In a single window nothing changes.
- `request_focus` and `clear_focus` take effect after the update's style pass, before it paints. Of the requests and clears made in one update, the last one wins. A view built, shown, enabled or made focusable in the same update as the request is focused; such a request used to be judged by the view's old state and focus went to a focusable ancestor or nowhere. Focus that floem sets itself on a press or on Tab and arrow keys is unchanged.
- A drag released over a drop target sends the target's `DragTargetDrop` first, then the source's `DragEnd`, then the `Leave` events, as the HTML drag-and-drop model fires `drop` before `dragend`. The source's `DragEnd` and the `Leave` events used to come first, so a target could not read drag state that the source clears on `DragEnd`.
- During its drag, a dragged view is hit-tested at its layout place, not where its preview is drawn, so a view under the preview can be entered and dropped on, and a release over the view's own place is still a drop on itself. `DragTargetEnter` and `DragTargetLeave` go to the views that pointer Enter and Leave would go to: the view under the pointer and its ancestors. A view under the target, or the preview, entering or leaving the area under the pointer used to send the target a `DragTargetLeave` and a `DragTargetEnter` though the pointer stayed on it.
- On the vger renderer, a clip inside a clip draws within both, and `clear_clip` returns to the clip before it. A clip used to replace the active one and `clear_clip` removed all clipping, so a view that clipped and cleared inside a scroll, such as a `TextInput`, left everything the scroll painted after it unclipped.
- On the vger and tiny-skia renderers, a glyph's cached raster is keyed by every input that changes it, the variation coordinates and embolden strength included, and on vger also the face index, hinting and exact size. Two instances of one variable font, such as regular and bold from one file, or two faces of one collection, used to share cache entries, so text could mix weights inside a word depending on which drew first. vger rasterises each glyph at its quarter-pixel bin's offset, as tiny-skia does.
- On macOS, `WindowConfig::show_titlebar(false)` hides the title, makes the titlebar transparent, extends the content under it and stops the background from moving the window, as before floem switched to floem-winit. A window without a `MacOsWindowConfig` used to drop these options and keep the native titlebar.
- `StylePropInfo::default_value` gives a style property's default value, stored as a style stores it.
- `floem::accessibility::tree_update` builds a window's semantics tree as an AccessKit `TreeUpdate`, one node per visible view, on request only. A view fills its node with `View::semantics`, and an app with the `semantics`, `accessible_role` and `accessible_label` modifiers. `ViewId::accesskit_id` and `ViewId::from_accesskit_id` convert between the two ids. `accesskit` 0.25 is re-exported as `floem::accesskit` and is part of floem's API. `floem_test` queries the tree through `kittest`, skipping plain layout views, and needs Rust 1.95.
- `floem::accessibility::TreeUpdates` streams a window's semantics tree: the full tree first, then only the nodes rebuilt since the last call, each parent whose visible children changed, and the focus. A node is rebuilt when a signal its semantics read changes, the view takes an update message, its bounds, transform or generic-fill state change, or `ViewId::request_semantics` is called; a view that enters the tree is sent with its visible subtree. A window can have any number of streams, each returning the changes since its own last call, and without one floem tracks nothing. A node's transform maps it into its parent's space and its bounds are its own rect, so a node's bounds composed through the transforms below the root are its window logical rect. `floem_test`'s `accessibility_tree` reads the stream and panics when it differs from a full build.
- `floem::accessibility::perform_action` delivers an AccessKit `ActionRequest` to its target view as an `AccessibilityAction` event. Unless a handler stops it, `Click`, `Focus`, `Blur` and `ScrollIntoView` run floem's default: the click Space or Enter sends, focus, blur and scrolling the view into view. A disabled target gets nothing. `HeadlessHarness` gains `key_down`, `key_up`, `key_press` and `type_text`, which go through the path real input takes.
- Built-in views report their semantics: labels and rich text their text, buttons, checkboxes, radio buttons and toggle buttons their role and state, sliders their value and range, text inputs and the text editor their text, dropdowns, lists and virtual lists their items and selection, scroll views their offset, and images their role. Sliders take `Increment`, `Decrement` and `SetValue`, text inputs `SetValue` and `ReplaceSelectedText`, dropdowns `Expand` and `Collapse`, and scroll views the scroll actions and `SetScrollOffset`, each changing the app's state as the matching input does.
- `floem::automation::AutomationHandle`, made on the UI thread, lets any thread list an app's windows, read a window's semantics tree, perform actions, send clicks, key presses and text through the path real input takes, and take screenshots. Each call returns a future answered between frames. `HeadlessHarness::automation_handle` and `serve_automation` drive the same handle in tests.
- A new crate, `floem_mcp`, serves an app over MCP for agents: `floem_mcp::start` runs a streamable HTTP server on `127.0.0.1` that needs a bearer token, with tools to list windows, read an outline of a window's semantics tree, act on its nodes, click, type, press keys and take PNG screenshots. The `mcp-server` example starts it.
- With the new `accessibility` feature, each window serves its semantics tree to the platform's assistive tools through `accesskit_xplat`: VoiceOver on macOS, Narrator on Windows, Orca and other AT-SPI clients on Linux. The first request gets the full tree, and after it each update pass sends what changed, painted or not, so a change only a `semantics` modifier reads still reaches a screen reader. Action requests reach views as `perform_action` delivers them. The root's label is the title set through `WindowConfig::title` or `set_window_title`, which winit's X11 backend does not report back.
- A shortcut key (a Ctrl, Cmd or Alt combination, a function key, Escape, Tab and the like) reaches each view once. When the focused view and its ancestors let it continue, floem used to offer it again to those of them with a KeyDown listener, so their listeners and `View::event` ran twice for one press.
- `Label` and `TextInput` draw their text where other text draws sit: the glyphs go where the text layout places them inside its line box, which the label's style places and a text input centres in its content box (a text input too short for its text puts the line box at its content top). They used to centre the band from the first line's ascent to the last baseline, which left the descent out and drew their text about half the font's descent lower. `TextLayoutState::centered_text_origin` centres the full line box. `TextLayout::centering_bounds_y` is removed.
- `HeadlessHarness::paint_record` paints one frame and returns its draws as a `floem::paint::PaintRecord`, in paint order: a step for each view painted, then each fill, stroke, glyph run, svg, image, clip and layer tagged with its view, with its geometry in window coordinates, the transform it was drawn under and its brush. The draws are those tiny-skia receives, whatever backend the build enables. `floem::paint::Renderer` gains a `Recording` variant that holds the record.
- `HeadlessHarness::paint_and_get_order`, `enable_paint_tracking`, `disable_paint_tracking`, `clear_paint_order` and `get_paint_order` are removed, with `floem::paint`'s `PaintOrderTracker` and its tracking functions. `harness.paint_record().paint_order()` gives the views in the order they were painted.
- Text can be trimmed to its glyphs instead of its line box, as CSS `text-box-edge` does. The inherited style prop `text_box_edge` takes a `TextBoxEdge`: `LineBox` (the default, unchanged), `Text` (the first line's ascent to the last line's descent), `Cap` (the root font's cap height to the last baseline) or `XHeight` (its x-height to the last baseline). Set at an app's root, `Cap` makes a label centred in its box centre its capitals; a subtree sets `LineBox` to opt back out. Labels and rich text size and place the trimmed box. A text input keeps its line box height and centres the trimmed box. The editor ignores it. `TextLayout::set_text_box_edge` trims a layout directly, and `TextLayout::root_cap_height` and `root_x_height` give the root font's cap height and x-height. A font whose OS/2 table has neither, such as DejaVu, gives the tops of its `H` and `x` outlines, and a font without those glyphs the ascent and half the font size.
- Text can centre a band of each line in the line's box without changing any box: the inherited style prop `text_center_edge` takes a `TextBoxEdge` and moves each line's glyphs, rounded to whole pixels, so that band's centre sits on the line box's centre. `LineBox` (the default) moves nothing; `Cap` centres the root font's capitals, `XHeight` its x-height and `Text` the line's ascent to descent. Line boxes, sizes, line spacing and hit testing stay; drawn glyphs, carets, `LineMetrics` baselines and `TextLayout::visual_line_y` move with the glyphs. Labels, rich text and text inputs read it, the editor ignores it, and `TextLayout::set_text_center_edge` sets it on a layout. With `text_box_edge` also set, the trim follows the moved lines, so the same edge for both trims as `text_box_edge` alone does.
- On the tiny-skia and vger renderers, a glyph whose baseline falls between device pixels sits on its baseline, to a quarter pixel. It used to draw too high by the baseline's fraction of a pixel plus that fraction rounded down to a quarter pixel, up to just under 1.75 px. Glyphs on whole-pixel baselines and horizontal positions are unchanged.
- `FONT_CONTEXT` is a `floem::text::SharedFontContext`, whose `lock` returns a `floem::text::FontContextGuard` that dereferences to the `FontContext`. Code that calls `FONT_CONTEXT.lock()` and uses the context through the guard compiles unchanged. Gone: naming the static's old type (`LazyLock<parking_lot::Mutex<FontContext>>`) or the guard's (`MutexGuard<FontContext>`), `try_lock` and the other `parking_lot::Mutex` methods, and `LazyLock::force` on the static. A layout under a `Cap` or `XHeight` edge resolves its root font once per family list and font attributes, until the font set changes; any mutable use of the context through the guard counts as a change.
- Text in a font with an optical size (`opsz`) axis uses the design for its size: each span's `opsz` is its font size in logical pixels, clamped by the font, as CSS's `font-optical-sizing: auto` does. Such text measures and draws differently from before; on macOS that is all text in the default `system-ui` font, whose small sizes now take its Text design instead of its Display design. Fonts without the axis are unchanged.
- Ellipsized text is never wider than the width it is cut to: it keeps the whole clusters that fit beside "...", shows "..." alone where no cluster fits, and nothing where "..." does not fit, as CSS's `text-overflow: ellipsis` does. It used to keep a character more than half of which fitted, running up to half a glyph past its width. An ellipsized label measures what it shows: a label whose text fits measures its text, where it used to measure the text and "...", so labels sized by their text get narrower by the width of "...".
- `DirectTransition::transition_to` takes the time the transition starts, on the same clock passed to `step`.
  - Before: `opacity.transition_to(0.0);`
  - After: `opacity.transition_to(0.0, &Instant::now());`
- An effect, updater or tracker keeps tracking after a run that starts inside it: reads after an effect it creates, or after a write that runs another effect, subscribe it as reads before did. They used to subscribe nothing, so a `children` closure that built a view with a reactive style or label and then read a signal did not rerun when that signal changed. When a nested run panics and the outer run catches it, the outer run's observer and scope are current again; `Scope::enter`, `Scope::enter_child` and `as_child_of_current_scope` restore the previous scope on unwind as on return.
- Accessing a disposed signal panics with a message saying it was disposed, in place of a bare `Option::unwrap()` on `None`; in debug builds the message names where the signal was created and where it was accessed. That covers `get`, `get_untracked`, `with`, `with_untracked`, `track`, `read`, `read_untracked` and `write` on signals, memos, derived signals and `Trigger::track`. `set`, `update` and `Trigger::notify` on a disposed signal still do nothing, and the `try_` forms still return `None`. A derived signal whose own getter or setter signal was disposed, made in a scope disposed before its source signal, now does the same: its `try_` forms return `None` and its writes do nothing, where they used to panic.
- In debug builds, when disposing a signal disposes an effect, updater or memo from outside every scope being disposed, a warning is logged at warn level through `tracing`, naming where the signal and the effect were created: that effect stops updating. Each pair of sites warns once. Neither does a `SignalTracker`, nor an effect bound to a scope with `Scope::track`. `floem_reactive` depends on `tracing`.
- In debug builds, both messages name the caller's line for the effects, updaters, memos and signals floem makes for a call into its API: a `Decorators` method such as `style`, a view constructor such as `Stack::new`, a view method such as `Scroll::ensure_visible`, or a `ParentView` call with a closure, whose effect floem makes after the call returns. What a closure passed to floem makes when floem runs it is named by the closure's own lines, and what floem makes for itself (a window's root, the inspector, the context menu) by floem's. A signal or boxed closure passed as a static child, to `children(..)` or `child(..)` alone or in a tuple or `Vec`, keeps floem's line; converting one directly with `into_view`, `into_any` or `into_intermediate`, or decorating one, names the caller's.
- A key event's `code` is the physical key winit reported, for every key. Meta, the media, mail, launch, brightness and other keys that `from_winit_code` had no arm for, such as `MetaLeft` and `MetaRight`, used to arrive as `Code::Unidentified`.
- `Window::reset_dead_keys` clears the dead key pressed in the window and not yet completed, so the next key types its own character. Called from a key event handler, it takes effect before winit hands over the next queued key; otherwise at the window's next update. It does nothing on macOS and the web, where winit cannot reset dead keys.
- `ChannelSignal` and `StreamSignal` on the std::thread and tokio executors, and `update_signal_from_channel`, deliver every value again: each is written in its own delivery, in arrival order, after the signal's readers have run for the one before, and an error or the end of a stream keeps its place after the last value. Readers saw only the last value of each burst, since the burst was written in one effect run, which holds its writes until it ends. The event loop executors still write only the newest value ready at each poll.

### Breaking: an app and its windows are the types `Application` and `Window`
`Application::launch(view)` starts an app, and `Window` is a handle to one window: small, `Copy`, and good as a key of a map. The prelude has both. `Window::current()` is the window the calling code belongs to, `ViewId::window()` a view's, and `Window::from(window_id)` and `window.id()` go to winit's id and back. A handle names one window for good. Once that window has closed, or if there is none, telling it does nothing and asking it gives `None`, `false`, or 1.0 for a scale.

What an app could do to the current window it can now do to any: `focus`, `drag`, `drag_resize`, `move_by`, `open_inspector`, `set_title`, `set_menu`, `toggle_maximized` and the theme. `Window::scale` is new, the scale `set_scale` gave.

These names of floem 0.2.0 still work, with a deprecation warning that gives the new one:

| Before | After |
|---|---|
| `floem::launch(view)`, `quit_app()` | `Application::launch(view)`, `Application::quit()` |
| `Application::window(\|id\| view, Some(config))` | `Application::open_window(\|window\| view, config)` |
| `new_window(\|id\| view, Some(config))` | `Window::open(\|window\| view, config)` |
| `close_window(id)` | `window.close()` |
| `ViewId::window_id()` | `ViewId::window()`, `.id()` for winit's id |
| `action::focus_window()`, `drag_window()`, `drag_resize_window(direction)` | `Window::current().focus()`, `.drag()`, `.drag_resize(direction)` |
| `action::set_window_delta(delta)`, `inspect()` | `.move_by(delta)`, `.open_inspector()` |
| `action::set_window_title(title)`, `set_window_menu(menu)`, `set_window_scale(scale)` | `.set_title(title)`, `.set_menu(menu)`, `.set_scale(scale)` |
| `action::set_window_maximized(on)`, `toggle_window_maximized()`, `minimize_window()` | `.set_maximized(on)`, `.toggle_maximized()`, `.set_minimized(true)` |
| `WindowIdExt`, on winit's `WindowId` | `Window` |
| its `bounds_on_screen_including_frame`, `bounds_of_content_on_screen` | `outer_bounds`, `inner_bounds` |
| its `position_on_screen_including_frame`, `position_of_content_on_screen` | `outer_position`, `inner_position` |
| its `set_window_outer_bounds`, `set_window_inner_bounds` | `set_outer_bounds`, `set_inner_bounds` |
| its `set_outer_location`, `set_content_size` | `set_outer_position`, `set_inner_size` |
| its `maximized`, `minimized` | `set_maximized`, `set_minimized` |
| its `scale` | `scale_factor`; `Window::scale` is the app's own |
| `WindowConfig::with_transparent`, `with_mac_os_config`, `with_web_config` | `transparent`, `mac_os_config`, `web_config` |
| `MacOSWindowConfig` | `MacOsWindowConfig` |

What `WindowIdExt` has besides keeps its name on `Window`. `outer` is with the title bar and borders, `inner` without.

These were on `main` only and are gone:

| Before | After |
|---|---|
| `reopen()` | `Application::reopen()` |
| `request_close_window(id)` | `window.request_close()` |
| `action::current_theme()`, `set_theme(theme)`, `toggle_window_theme()` | `Window::current().theme()`, `.set_theme(theme)`, `.toggle_theme()` |
| `action::set_global_theme(theme)`, `toggle_global_theme()` | the same on `Application` |
| `WindowIdExt::with_window_handle` | `Window::with_window_handle` |
| `AppConfig::set_global_theme` | `global_theme` |
| `WindowConfig::with_win_os_config` | `windows_config` |
| `WinOSWindowConfig`, `WinOsCornerPreference`, `WinOsBackdropType` | `WindowsWindowConfig`, `WindowsCornerPreference`, `WindowsBackdropType` |
| its `set_skip_taskbar`, `set_system_backdrop`, `set_border_color`, `set_title_background_color`, `set_title_text_color` | the same without `set_` |
| its `set_enable` | nothing, as it did nothing |
| `WindowCreation` | nothing, as no function took one |

`MacOsWindowConfig::panel` makes the window a panel. It did nothing.

### Breaking: `Window`, `Timer` and `FileDialog` take over from `floem::action`

Nothing new is in `floem::action`, and the docs no longer show it. What acts on a window is on `Window`, and what runs later is a `Timer`, which the prelude has.

```rust
let timer = Timer::after(Duration::from_secs(2), move || shown.set(false));
timer.cancel();

FileDialog::new().title("Open a note").open(move |chosen| {
    if let Some(files) = chosen {
        open_note(&files.paths()[0]);
    }
});
```

These names of floem 0.2.0 still work, with a deprecation warning that gives the new one:

| Before | After |
|---|---|
| `action::show_context_menu(menu, pos)` | `Window::current().show_context_menu(menu, pos)` |
| `action::set_ime_allowed(allowed)`, `set_ime_cursor_area(position, size)` | the same on `Window` |
| `action::remove_overlay(id)` | `window.remove_overlay(id)` |
| `action::exec_after(duration, \|_\| action())` | `Timer::after(duration, \|\| action())` |
| `TimerToken` | `Timer` |
| `action::debounce_action(signal, duration, action)` | `Timer::debounce(signal, duration, action)` |
| `action::open_file(options, action)`, `save_as(options, action)` | `options.open(action)`, `options.save(action)` |
| `FileDialogOptions` | `FileDialog` |
| `FileInfo::path`, the field and the method | `FileInfo::paths()` |

These names of floem 0.2.0 are gone:

| Before | After |
|---|---|
| `TimerToken::INVALID` for no timer | `None`, in an `Option<Timer>` |
| `action::add_overlay(position, \|id\| view)` | `Window::current().add_overlay(\|\| view.style(\|s\| s.inset_left(position.x).inset_top(position.y)))` |
| `TimerToken::{next, from_raw, into_raw}` | nothing: a `Timer` comes from starting one |
| `CursorInfo::blink_timer: RwSignal<TimerToken>` in the editor | `RwSignal<Option<Timer>>` |

`Window::add_overlay` takes a function and builds the overlay under its own window, whichever window the caller is in. It gives the overlay's `ViewId`, or `None` if the window has closed.

These were on `main` only and are gone:

| Before | After |
|---|---|
| `action::add_overlay(view)` | `Window::current().add_overlay(\|\| view)` |
| `action::exec_after_animation_frame(\|_\| action())` | `Timer::next_frame(\|\| action())` |
| `action::clear_focus()`, `reset_dead_keys()` | the same on `Window` |
| `floem::{open_file, save_as, FileDialogOptions}`, `platform::file_action` | `FileDialog` |

### Breaking: signals, threads and async are all in `floem::reactive`

`floem::reactive` has the signals and effects, and now also what brings values from other threads: `ChannelSignal`, `StreamSignal`, `FutureSignal` and `Resource` with their builders, `ArcRwSignal`, and what an executor of an app's own needs.

`Scope::create_sender` takes the place of `create_ext_action`. It gives back a function that hands one value, from any thread, to a handler that runs on the UI thread:

```rust
let scope = Scope::current();
let search = move || {
    let show = scope.create_sender(move |found| results.set(found));
    std::thread::spawn(move || show(find_all()));
};
```

The handler goes with the scope. In a click's handler `Scope::current()` is the app's scope, so take it where the view is built.

These names of floem 0.2.0 still work, with a deprecation warning that gives the new one:

| Before | After |
|---|---|
| `ext_event::create_ext_action(scope, action)` | `scope.create_sender(action)` |
| `ext_event::update_signal_from_channel(writer, receiver)` | `ChannelSignal::new(receiver)` |
| `create_base_signal(value)`, `BaseSignal` | `RcRwSignal::new(value)` |

`update_signal_from_channel` writes to a signal the caller has, and runs until the channel ends. `ChannelSignal::new` makes its own signal, and ends with the scope that is current when it is made. For the old lifetime make it in a longer scope: `Scope::new().enter(|| ChannelSignal::new(receiver))`.

These names of floem 0.2.0 are gone:

| Before | After |
|---|---|
| `ext_event::create_signal_from_channel(receiver)` | `ChannelSignal::new(receiver)` |
| `ext_event::create_signal_from_tokio_channel(receiver)` | `ChannelSignal::builder(receiver).tokio_spawn().build()` |
| `ext_event::create_signal_from_stream(initial, stream)` | `StreamSignal::with_initial(stream, initial)` |
| `ext_event::register_ext_trigger(trigger)` with a `Trigger` | the same with an `ExtSendTrigger`, in `floem::reactive` |

These were on `main` only:

| Before | After |
|---|---|
| `floem::receiver_signal` | `floem::reactive` |
| `ChannelSignal::custom(..)`, and that of `StreamSignal`, `FutureSignal` and `Resource` | `builder(..)` |
| `ext_event::{ExtSendTrigger, ArcRwSignal}` | in `floem::reactive` |
| `ext_event::create_trigger()` | `ExtSendTrigger::new()` |
| `create_arc_rw_signal(value)` | `ArcRwSignal::new(value)` |
| `ArcRwSignal::to_read_signal()`, `to_write_signal()` | read and write the `ArcRwSignal` itself |
| `SyncBaseSignal` | `ArcRwSignal` |
| `create_derived_rw_signal(..)`, `create_sync_derived_rw_signal(..)` | `DerivedRwSignal::new(..)`, `SyncDerivedRwSignal::new(..)` |
| `create_tracker(..)` | `SignalTracker::new(..)` |
| `effect_write_counts`, `memo_counts`, `run_trace` and the other reports of debug builds | in `floem::reactive::debug` |
| `EffectPriority`, `EffectTrait::priority` | nothing used them |

`builder(..).executor(..)`, for an async runtime or a thread pool of the app's own, now compiles without an initial value too, and for a `Resource` that keeps its data while the key stays the same. Its doc shows one. `ExtSendTrigger::on_delivery` is public for it.

The types `read()` and `write()` give back, `LocalReadRef`, `SyncReadRef`, `LocalWriteRef` and `SyncWriteRef`, and a signal's storage, `UnsyncStorage` and `SyncStorage`, are public, so a function can take or give them.

An `ArcRwSignal` can be sent to another thread only if its value is `Sync` as well as `Send`, as an `Arc<RwLock<T>>` can.

A program that uses `floem_reactive` without floem runs what other threads send with `floem_reactive::deliveries`.

### Breaking: `on_resize` is `LayoutChanged`, and `on_move` is `VisualChanged`

`LayoutChanged` tells of the view's box in its parent, as floem 0.2.0's `on_resize` did:

```rust
// Before
view.on_resize(move |rect| size.set(rect.size()))
// After
view.on_event_cont(listener::LayoutChanged, move |_, layout| size.set(layout.new_box.size()))
```

`VisualChanged` tells of where the view shows in the window, so it is what `on_move` was. It comes for a transform and a change of size too:

```rust
// Before
view.on_move(move |origin| place.set(origin))
// After
view.on_event_cont(listener::VisualChanged, move |_, visual| {
    place.set(visual.local_to_window(Point::ZERO))
})
```

On `main` only, `LayoutChanged` had `new_window_origin`, `box_window()` and `content_box_window()`. They are gone: hear `VisualChanged` for the view's place in the window.

### Breaking: every event is in `floem::event`, and every listener in `listener`

`listener::LayoutChanged`, `VisualChanged`, `ScrollTo`, `TextOverflowChanged` and `AccessibilityAction` are heard as `listener::Click` is:

```rust
view.on_event_stop(listener::LayoutChanged, |_, layout| println!("{:?}", layout.new_box))
```

These names of floem 0.2.0 are gone. Nothing took them:

- `context::EventCallback`, `context::ResizeCallback` and `context::MenuCallback`.

`floem::dropped_file::DroppedFileEvent` is `floem::event::FileDragDropEvent`, with `paths` and `position`.

These were on `main` only:

| Before | After |
|---|---|
| `context::LayoutChangedListener`, `VisualChangedListener` | `listener::LayoutChanged`, `VisualChanged` |
| `event::ScrollToListener`, `text::TextOverflowChangedListener`, `accessibility::AccessibilityActionListener` | `listener::ScrollTo`, `TextOverflowChanged`, `AccessibilityAction` |
| `CheckboxChangedListener` and the others made by `custom_event!` | `CheckboxChanged::listener()` |
| `context::{LayoutChanged, VisualChanged, Phases, EventCallbackConfig}`, `text::TextOverflowChanged`, `accessibility::AccessibilityAction` | the same in `floem::event` |
| `prelude::el` | `prelude::listener` |
| `FileDragEnter`, `FileDragMove`, `FileDragLeave`, `FileDragDropped`, the data | `FileDragEnterEvent`, `FileDragMoveEvent`, `FileDragLeaveEvent`, `FileDragDropEvent` |
| the other names in `floem::dropped_file`, and `event::dropped_file` | `floem::event` |
| `DragConfig::with_threshold(..)`, `with_animation_duration`, `with_easing`, `with_custom_data`, `with_track_targets` | `threshold(..)`, `animation_duration`, `easing`, `custom_data`, `track_targets` |
| `floem::understory_focus::FocusSymbol` | `floem::event::FocusSymbol` |
| `event::RouteData`, `context::EventListenerVec`, `event_listener!` | nothing used them outside floem |

### Breaking: names of styles, lengths and the theme

A percentage is said one way, `width(50.pct())`. The looks of floem's own widgets are methods of a style, and the prelude has what a themed style needs:

```rust
use floem::prelude::*;

Label::new("Saved").style(|s| {
    s.theme_border()
        .theme_hover()
        .with_theme(|s, t| s.color(t.map(|t| t.success().with_alpha(0.8))))
});
```

These names of floem 0.2.0 still work, with a deprecation warning that gives the new one:

| Before | After |
|---|---|
| `width_pct(50.0)`, `size_pct(50.0, 20.0)` and every other method of `Style` that ends in `_pct` | `width(50.pct())`, `size(50.pct(), 20.pct())` |
| the prop `ColGap` | `ColumnGap` |
| `BuiltinStyle::col_gap()`, `LayoutProps::col_gap()` | `column_gap()` |
| `BuiltinStyle::selection_corer_radius()` | `selection_corner_radius()` |

A minus goes before a unit: `margin_left(-10.pct())`, and the same with `pt()`, `em()` and `lh()`.

The field `LayoutProps::col_gap` is `column_gap`, with nothing under the old name.

These were on `main` only:

| Before | After |
|---|---|
| `col_gap(..)`, `unset_col_gap()`, `transition_col_gap(..)` | `column_gap(..)`, `unset_column_gap()`, `transition_column_gap(..)` |
| `unset_selection_corer_radius()`, `transition_selection_corer_radius(..)` | `unset_selection_corner_radius()`, `transition_selection_corner_radius(..)` |
| `unset_set_selected()`, `unset_set_disabled()`, `unset_set_focus()` | `unset_selected()`, `unset_disabled()`, `unset_focus()` |
| `ThemeExpr::def(..)`, `ContextRef::def(..)` | `map(..)` |
| `apply(theme::border_style(true))` | `theme_border()` |
| `apply(theme::hover_style())` | `theme_hover()` |
| `apply(theme::focus_style())` | `theme_focus()` |
| `apply(theme::item_selected_style())` | `theme_selected()` |
| `apply(theme::overlay_style())` | `theme_overlay()` |

`theme::border_style(false)` has no method. It is `border(1.0)` with the theme's border colour and padding.

`Focus`, the value `set_focus` takes, is in `floem::style`.

### Breaking: `row_gap` and `column_gap` changed places

Code that uses them compiles as before and lays out differently. `column_gap` sets the gap between columns now, and `row_gap` the one between rows, as in CSS. In 0.2.0 it was the other way round, so an app that uses either swaps the two calls. `gap` and `row_col_gap(between_columns, between_rows)` do what they did.

### Breaking: small names in layout and menus

`responsive::range(..)` of floem 0.2.0 is `ScreenSize::range(..)`. The old name still works, with a deprecation warning.

These were on `main` only:

| Before | After |
|---|---|
| `menu::SubMenu`, `floem::SubMenu` | `Submenu` in the same places |
| `layout::try_create_screen_layout(&id)` | `id.screen_layout()` |
| `layout::screen_layout_for_window(id, window)` | `Window::screen_layout()` |

The docs leave out what only floem uses to paint, `window::MockWindow`, and the methods of `HeadlessHarness` that run or read one step of an update. All of it can still be used.

### Breaking: `List` and `VirtualList` are gone

These went, with nothing under the old names: `List`, `VirtualList`, `list`, `virtual_list`, `ListExt`, `ListClass`, `ListItemClass`, and `ListSelectionChanged` and `ListAccept`, which were on `main` only. A list to select from is a stack, with the selection in a signal of the app:

```rust
// Before
List::new(names.map(Label::new)).on_select(move |row| selected.set(row));

// After
use floem::prelude::*;
use floem::event::{EventPropagation, KeyEvent};
use floem::ui_events::keyboard::{Key, NamedKey};

let last = names.len().checked_sub(1);
let rows = names.into_iter().enumerate().map(move |(index, name)| {
    Label::new(name)
        .style(move |s| {
            s.focus_none()
                .theme_hover()
                .theme_selected()
                .set_selected(selected.get() == Some(index))
        })
        .on_event_stop(listener::Click, move |_, _| selected.set(Some(index)))
});
Stack::vertical()
    .children(rows.collect::<Vec<_>>())
    .style(|s| s.theme_focus())
    .on_event(listener::KeyDown, move |_, KeyEvent { event, .. }| {
        let Some(last) = last else {
            return EventPropagation::Continue;
        };
        let row = selected.get_untracked();
        selected.set(Some(match &event.key {
            Key::Named(NamedKey::ArrowDown) => row.map_or(0, |row| last.min(row + 1)),
            Key::Named(NamedKey::ArrowUp) => row.map_or(last, |row| row.saturating_sub(1)),
            _ => return EventPropagation::Continue,
        }));
        EventPropagation::Stop
    });
```

In place of a `VirtualList` it is a `VirtualStack`, which scrolls to the selected row with `scroll_to_item`. The docs of `VirtualStack` have a whole one, with the roles a screen reader needs.

The items of an open `Dropdown` have `DropdownItemClass`:

```rust
// Before
s.class(DropdownClass, |s| s.class(ScrollClass, |s| s.class(ListItemClass, |s| s.padding(10))))

// After
s.class(DropdownClass, |s| s.class(DropdownItemClass, |s| s.padding(10)))
```

`VirtualStack::scroll_to_idx`, which was on `main` only, is `scroll_to_item`.

### Breaking: one way to listen to an event

`on_event`, `on_event_stop` and `on_event_cont` hear every event, of the user and of a widget. `on_click` is the short name for a click, on every view, and each widget has short names for its own events:

| Widget | Method | Is given |
|---|---|---|
| `Checkbox`, `ToggleButton` | `on_change` | `bool` |
| `RadioButton` | `on_change` | its value |
| `Slider` | `on_change` | `SliderState` |
| `Dropdown` | `on_accept`, `on_open` | the item, `bool` |
| `Scroll` | `on_scroll` | `Rect`, the part of the content that shows |
| `TextInput` | `on_enter` | nothing |

- `on_click(action)` gives nothing back, and stops the click there. A handler that gives back an `EventPropagation` goes to `on_event`:

```rust
// Before
view.on_click(move |_| { save(); EventPropagation::Continue })
// After
view.on_event(listener::Click, move |_, _| { save(); EventPropagation::Continue })
```

- A widget's event is listened to on that widget. `Slider::new(1.0).on_event_stop(CheckboxChanged::listener(), ..)` does not compile; it used to compile and never run. An `AnyView` takes every listener. An event of your own says which views fire it with `custom_event!(Picked<T> for Picker<T>)`; without `for` it is heard on every view.
- `disable_default_event(listener, || bool)` takes the listener by itself. It took a closure that gives a pair:

```rust
// Before
view.disable_default_event(move || (listener::KeyDown, locked.get()))
// After
view.disable_default_event(listener::KeyDown, move || locked.get())
```

- `ScrollChanged` has `viewport`, the part of the content that shows, and comes for a change of its size too.

These still work, with a warning that names the new way:

| Deprecated | Use |
|---|---|
| `on_click_stop(\|cx\| ..)`, `Button::action(\|\| ..)` | `on_click(\|cx\| ..)` |
| `on_click_cont`, `on_double_click`, `on_double_click_stop`, `on_double_click_cont`, `on_secondary_click`, `on_secondary_click_stop`, `on_secondary_click_cont`, `on_key_down`, `on_key_up` | `on_event`, `on_event_stop` or `on_event_cont` with `listener::Click`, `DoubleClick`, `SecondaryClick`, `KeyDown` or `KeyUp` |
| `ToggleButton::on_toggle` | `on_change` |

On `main` only, and gone: `Decorators::action`, `on_event_cont_with_config` and `on_event_stop_with_config`. `ToggleChanged` is `ToggleButtonChanged`.

### Breaking: one way to build a widget

`Checkbox` and `RadioButton` take their label and icon by method, anywhere in the chain:

```rust
// Before
Checkbox::labeled(move || on.get(), || "Agree")
RadioButton::new_labeled_rw(Size::Small, size, || "Small")
// After
Checkbox::new(move || on.get()).label("Agree")
RadioButton::new_rw(Size::Small, size).label("Small")
```

- `Checkbox::labeled`, `labeled_rw`, `RadioButton::new_labeled`, `new_labeled_rw`, `labeled_checkbox` and `labeled_radio_button` are deprecated. `icon(svg)` gives a checkbox its own mark.
- `RadioButton::new_get` and `new_labeled_get` are gone. They did not answer a click: use `RadioButton::new`, with `set_disabled(true)` in its style for one that only shows.
- A selected `RadioButton` has the selected state in styles however it is built. An app's own `selected` rule for `RadioButtonClass` starts to work with `RadioButton::new`.
- `Resizable::new()` takes its panes from `children`, and follows a closure or `keyed_children`. One with no pane or a single one works; without a pane it used to panic.
- Classes of a scroll view and a slider say whose they are: `scroll::Handle` and `Track` are `ScrollHandleClass` and `ScrollTrackClass`, and `slider::BarClass` and `AccentBarClass` are `SliderBarClass` and `SliderAccentBarClass`. The old names are deprecated.

These were on `main` only, and are gone:

| Before | After |
|---|---|
| `child(view)`, `derived_child(f)`, `derived_children(f)` | `children(view)`, `children(f)` |
| `stateful_child(state, f)` | `stateful_children(state, f)` |
| `Container::new`, `derived`, `with_id`, `DynamicContainer::new`, `ValueContainer::new` | `Stack::new().children(..)` |
| `Stack::from_iter(items)`, `horizontal_from_iter`, `vertical_from_iter`, `from_iter_with_id` | `Stack::new().children(items)`, `Stack::horizontal()`, `Stack::vertical()` |
| `with_id(id)` of `Stack`, `Label`, `Empty`, `Overlay` | `new()`, with `.view_ref(r)` where the id is needed |
| `Label::derived(f)`, `Overlay::new_dyn(f)`, `Overlay::base()`, `.overlay()` | `Label::new(f)`, `Overlay::new().children(f)`, `Overlay::new()`, `Overlay::new().children(view)` |
| `Checkbox::new_custom`, `new_rw_custom`, `custom_labeled`, `custom_labeled_rw`, `custom_checkbox`, `custom_labeled_checkbox` | `Checkbox::new(..).icon(svg)` |
| `canvas`, `img_from_path`, `l10n`, `resizable` | `Canvas::new`, `Img::from_path`, `L10n::new`, `Resizable::new()` |
| `LazyView`, `ViewId::request_view_style` | nothing used them outside floem |

### Breaking: a view's place and size, by name

A `ViewId`'s getters have no `get_`, and those for a rectangle say from where it is measured:

| The rectangle | Its name |
|---|---|
| from the view's own top left corner | `local_rect`, and `local_content_rect` inside the padding and the border |
| in its parent, as layout placed it | `layout_rect_in_parent`, `content_rect_in_parent` |
| in the window, scrolled and transformed | `visual_rect`, `visual_rect_no_clip`, `visual_origin`, `visual_transform` |

- `get_size`, `get_layout`, `get_content_rect` and `get_combined_style` of floem 0.2.0 are deprecated: use `size`, `layout`, `local_content_rect` and `combined_style`. On `main` `get_content_rect` gave the rectangle in the parent; it is 0.2.0's again.
- `StyleCx::style_view` is gone: floem styles the children of a view, so a `style_pass` that called it for each child leaves the call out.
- `ViewId::layout_rect` of 0.2.0, in the window's coordinates, is gone: use `visual_rect`.

These were on `main` only, and are gone:

| Before | After |
|---|---|
| `ViewId::get_layout_rect_local`, `get_content_rect_local` | `local_rect`, `local_content_rect` |
| `ViewId::get_layout_rect` | `layout_rect_in_parent` |
| `ViewId::get_visual_rect`, `get_visual_rect_no_clip`, `get_visual_origin`, `get_visual_transform` | the same without `get_` |
| `ViewId::get_content_rect_relative`, `get_child_translation`, `get_local_clip`, `get_element_id` | the same without `get_` |
| `HeadlessHarness::get_layout_rect`, `get_content_rect` | `layout_rect_in_parent`, `content_rect_in_parent` |
| `HeadlessHarness::get_size`, `get_view`, `get_computed_style`, `get_interaction_state` | the same without `get_` |
| `MeasureCx`, which a `MeasureFn` is given | `MeasureFnCx` |
| `ViewTupleFlat` | `[a, b].into_iter().flatten()` |
| `floem::Stack` and `StackOffset`, `StyleStack`, `ViewState`, `Visibility`, `VisibilityPhase`, `process_pending_scope_reparents`, `StyleCx::new`, and the methods of `WindowState` that run a pass | parts of floem that no view has a use for |
| `WindowState::mark_style_dirty`, and the ones for an animation, a transition, a selector and a reason | `ViewId::request_style` |
| `WindowState::schedule_box_tree_commit` | `ViewId::request_box_tree_commit` |

### Breaking: names in the editor

These names of floem 0.2.0 still work, with a deprecation warning that gives the new one:

| Before | After |
|---|---|
| `TextEditor::update(f)` | `on_update(f)` |
| `editor_style(default_dark_color)` | `editor_style(\|s\| s.dark_theme())` |
| `editor_style(default_light_theme)` | `editor_style(\|s\| s.light_theme())` |
| `SimpleStyling::set_stretch(width)` | `set_font_width(width)` |

`SetEditorLayout`, `EditorView::create_editor_layout_fn` and `create_editor_finalize_fn` were on `main` only, and are private.

### Breaking: reactive children play remove and create animations

- When `children` with a closure, `stateful_children`, or a `DynamicContainer` replaces its views, each replaced view plays its `run_on_remove` animations and those of its subtree, except ones that loop forever, in reverse. It stays in the tree, laid out and interactive, until they end; then it is removed, its scope disposed, and the newest views go in and play their `run_on_create` animations and those of their subtrees. A first build plays none, and a replacement with no remove animation to wait for happens at once, as before. The reactive calls used to replace their views at once and play neither. The newest views are built at the rerun and wait outside the tree. Requests made on a waiting view's id or a view under it, by its builder or by code holding the id, are held until it goes in and then act in the order made: `request_focus` and the `request_focus` decorator, `ViewId::clear_focus`, `scroll_to`, pointer capture and release, listener registration and removal, and events routed to it. A waiting view that never goes in drops them. Everything else acts at once, including requests on views already in the tree and window actions that name no view (window title, scale, menus, context menus, IME, overlays, the inspector, `action::clear_focus()`); for a `DynamicContainer`, whose new child used to be built after the wait, those two now act at the rerun.
- Views built while others are leaving are disposed without going in when a later rerun replaces them or their call goes away; only the newest go in. One call's wait does not hold back the view's other children or calls.
- `DynamicContainer` runs on the same code, which changes it in four ways. A rerun while its old child is leaving waits for that child, where it used to swap at once and show the newest child. The child it would have shown in between is disposed, where it used to stay valid with its effects running after it left the tree. Its child function runs when the value changes, while the old child is still shown, where it used to run after the old child's animations ended. And its new child's descendants play their `run_on_create` animations, which it used to skip because it started them before they were attached.
- Deprecated: `dyn_container`, the `DynamicContainer` it gives and `dyn_view!`. `Stack::new().stateful_children(..)` takes the same two closures and behaves the same way.
  - Before: `dyn_container(move || tab.get(), |tab| tab_view(tab))`
  - After: `Stack::new().stateful_children(move || tab.get(), |tab| tab_view(tab))`

### Breaking: `Checkbox` and `RadioButton` report a change by event

- `Checkbox` and `RadioButton<T>` are view types, and every way to build one gives its type. The closure forms used to return a `ValueContainer` wrapped around these, and the signal forms `impl IntoView`. Code that names `ValueContainer<bool>` or `ValueContainer<T>` as the type names `Checkbox` or `RadioButton<T>` instead. `RadioButton`'s value type is a parameter of the type, not of each constructor: `RadioButton::new::<u8, _>(..)` becomes `RadioButton::<u8>::new(..)`.
- When the user activates a checkbox, by pointer or by keyboard, it flips and fires `CheckboxChanged` with its new state. A labeled checkbox fires once wherever in the row it is clicked. A radio button fires `RadioButtonSelected<T>` with its value when the user makes it the selected one, not on a click on the one that is. The `_rw` forms fire too, and write their signal from the event. A disabled checkbox or radio button neither changes nor fires, and a change in what a closure reads fires nothing.
- `Checkbox::on_change` and `RadioButton::on_change` run a handler on each of these events, with the new state or the button's value. Each call adds a handler, and on a `_rw` form it runs as well as the signal write.
- Deprecated: `on_update` of both, which is `on_change`, and `value_container`, the `ValueContainer` it gives and `create_value_container_signals`.

### Breaking: text with no family set draws in the platform's UI font

- Text with no family set, or an empty family list, draws in `system-ui, sans-serif`: San Francisco on macOS (it was Helvetica), Segoe UI on Windows (it was Arial), and fontconfig's `system-ui` on Linux. `floem::text::DEFAULT_FAMILIES` is that list, to build on: `Inter, system-ui, sans-serif`. A family set by style or `Attrs` is used as before, and the editor's own `sans-serif` is unchanged.
- `system-ui`, `ui-serif`, `ui-sans-serif`, `ui-monospace`, `ui-rounded`, `emoji`, `math` and `fangsong` are generic families anywhere in a family list. They used to be family names, which found nothing unless the keyword was alone. Quoted, they are family names, as in CSS, alone too.
- `FamilyOwned` has a variant for each of those keywords and is `#[non_exhaustive]`, so a match on it needs a wildcard arm.

An app that brings its own font makes it the default through `FONT_CONTEXT`, whose doc has an example. `GenericFamily`, `FamilyId` and `FontInfoOverride`, which its calls take, are in `floem::text`, so the app needs no `fontique` of its own.

### Breaking: parley and fontique 0.14

- floem's text is laid out by parley 0.14 and fontique 0.14, up from 0.7. The types `floem::text` re-exports from them (`Alignment`, `Affinity`, `Cursor`, `Selection`, `OverflowWrap`, `TextWrapMode`, `FONT_CONTEXT`'s `FontContext`) and `floem_renderer::text`'s `FontStyle`, `FontWeight`, `FontWidth` and `Glyph` are the 0.14 types. Code that names parley or fontique itself needs 0.14. `collection.register_fonts(blob, None)` on `FONT_CONTEXT` is unchanged.
- `WordBreakStrength` is replaced by parley's `WordBreak`, with the same variants, in `floem::text`, `Attrs::word_break` and `TextOverflow::Wrap { word_break }`.
  - Before: `WordBreakStrength::BreakAll`
  - After: `WordBreak::BreakAll`
- `FamilyOwned::to_font_stack` is renamed `to_font_family` and returns parley 0.14's `FontFamily`, the list a style takes, which parley 0.7 called `FontStack`. Parley 0.7's `FontFamily`, one family, is now `FontFamilyName`.
- `TextLayout::line_metrics_at` returns floem's own `floem::text::LineMetrics`, with the baseline, the ascent and descent of the line's content and the line box's top and bottom. It used to return parley's `LineMetrics`, whose 0.14 version has no ascent, descent or leading. `TextLayout::visual_line_metrics(nth)` gives the same for the nth visual line.
  - Before: `layout.parley_layout().get(n).map(|line| line.metrics().min_coord)`
  - After: `layout.visual_line_metrics(n).map(|m| m.top)`
- floem and the crates that take the workspace's `rust-version`, `floem_mcp` among them, and `floem_test` need Rust 1.96, parley 0.14's minimum.
- Text in one font draws where it did. Changes that come from parley:
  - a caret or hit test no longer lands inside a grapheme cluster, between a letter and its combining accent;
  - a line may break inside a ligature, whose glyphs are then shaped again;
  - empty text measures zero wide, where it measured one space wide; its height is unchanged;
  - text with no alignment set takes `Alignment::Start`, so a right-to-left paragraph with a width starts at the right edge of that width, as in CSS. Left-to-right text is unchanged.

### Breaking: an ancestor's target-only key listener gets no shortcut

- A KeyDown or KeyUp listener whose phases are `Phases::TARGET` only, on an ancestor of the focused view, no longer gets a shortcut key that the focus path leaves unhandled. It used to get it as a second offer after the focus path; the ancestor is not the key's target. A view off the focus path with such a listener still gets it.
- To keep getting it, listen in the bubble phase too, as the default `EventCallbackConfig` does, or in the capture phase.

### Breaking: an svg takes only its own colour

- An svg is tinted only by `svg_color` or `color` set on the svg itself, by its style or a class rule. It no longer takes `color` from an ancestor, as it did in floem 0.2.0, so an svg with no colour of its own paints with its own fills. To tint an svg with the text colour, set `color` on the svg. A theme expression set on the svg still resolves against the active theme.

### Breaking: scroll bars paint over content

- `scrollbar_width` sets only the thickness of a scroll view's bars. No node reserves layout space for a bar any more, whatever its overflow, so a scroll view's child is laid out in the scroll view's content box and content flows under the bars, as in floem 0.2.0. To keep content clear of a bar, give the scroll view padding on the bar's side: `padding_right` of at least the bar's thickness plus `vertical_bar_inset` for the vertical bar, `padding_bottom` for the horizontal one. Content that scrolls toward a bar still passes under it until the end of its travel. `scrollbar_width(0)`, used to drop the reserved space, now also hides the bar; remove it to get the bar back.
- A scroll bar hidden by `hide_bars(true)`, or not painted under `show_bars_when_idle(false)`, no longer takes presses: they reach the content under it.
- With both bars present, the horizontal bar ends short of the vertical one by the vertical bar's thickness and both insets, instead of running into the corner. A change to `scrollbar_width` or a bar inset moves the bars on the next frame.
- `ScrollCustomStyle::vertical_track_inset` and `horizontal_track_inset` are deprecated in favour of `vertical_bar_inset` and `horizontal_bar_inset`, which say what they move: the whole bar, track and handle.

### Breaking: the wheel event says who scrolls, and scrolls as far as elsewhere

`Event::PointerWheel` is back from floem 0.2.0, and `listener::PointerWheel` gives its `PointerWheelEvent`. Its `delta` is what the system told, in pixels, lines or pages, with the system's sign. `phase` is where in a gesture it is, and `source` a wheel, a touchpad or the momentum after it. Where X11 and Windows do not tell, whole notches are a wheel's.

`scroll_delta(line_size, page_size)` is what `delta` was in 0.2.0: logical pixels, positive to move the view down and right, as `Scroll::scroll_delta` takes them.

```rust
// before
.on_event_stop(EventListener::PointerWheel, move |event| {
    if let Event::PointerWheel(wheel) = event {
        offset.update(|offset| *offset += wheel.delta);
    }
})
// after
.on_event_stop(listener::PointerWheel, move |_, wheel| {
    offset.update(|offset| *offset += wheel.scroll_delta(None, None));
})
```

- A notch of the wheel was one line of 60 pixels in 0.2.0, on every system. On X11 and Wayland it is 3 lines now. On Windows it is what the user has set, 3 lines if nothing else, or a page.
- A line is 40 pixels for a view that gives no line size, and 100 / 3 on Windows. So a notch goes 120 pixels on Linux and 100 on Windows, as in Chrome, and a line of the wheel on macOS 40. An assistive tool that scrolls by a line moves a `Scroll` as far.
- In a headless window a line is 40 pixels on every system, where `main` had 20. `HeadlessHarness::scroll_lines` sends lines, not notches.
- Shift turns a wheel sideways on every system, as macOS does by itself: a listener gets the delta turned. A touchpad's stays as it is where the system names it. X11, Windows and the web do not, and it turns there too.
- `Event::Pointer` never carries a wheel, so `listener::AnyPointer` does not hear one, and to disable it does not stop one. Use `listener::PointerWheel` for both.
- The wheel over an editor's gutter does all it does over the text: at the end of the text it moves the view around the editor, where it stopped.

### Breaking: a renderer says what became of its frame

`Renderer::finish` of `floem_renderer` takes what to call right before the frame is presented, and gives a `FinishedFrame`: `Presented`, `Captured` with the image, or `Dropped`. It gave `None` for a frame that was presented and for one that was lost.

```rust
// before
fn finish(&mut self) -> Option<ImageBrush> {
    // ...
    frame.present();
    None
}
// after
fn finish(&mut self, pre_present: impl FnOnce()) -> FinishedFrame {
    // ...
    pre_present();
    frame.present();
    FinishedFrame::Presented
}
```

An app that calls `finish` itself for an image calls `finish(|| {}).captured()`.

### Breaking: floem-vger glyphs take a `GlyphKey`

- `Vger::render_glyph` and `GlyphCache::get_glyph_mask` take a `GlyphKey` in place of the font id, glyph id, size, subpixel bins and synthesis bits. `GlyphKey` is `Copy` and holds those and the face index, hinting, embolden strength, skew and the `FontInstance`, and every field decides which cache entry a glyph uses. `Vger::font_instance` gives the instance for a run's normalized variation coordinates, once per run; no coordinates give `FontInstance::DEFAULT`. The glyph cache's clear drops its instances, so get them again after it.
  - Before: `vger.render_glyph(x, y, font_id, glyph_id, size.round() as u32, (x_bin, y_bin), 0, image, paint)`
  - After: `let instance = vger.font_instance(coords);` once per run, then `vger.render_glyph(x, y, GlyphKey { font_blob_id: font_id, font_index: 0, glyph_id, size_bits: size.to_bits(), subpx: (x_bin, y_bin), hint: false, embolden_bits: 0, skew_bits: 0, instance }, image, paint)`

### Breaking: key events carry the key without modifiers

- `Event::Key` and the `KeyDown` and `KeyUp` listeners carry `floem::event::KeyEvent` (also in the prelude) instead of `KeyboardEvent`. It holds the `KeyboardEvent` as `event` and adds `key_without_modifiers`, the logical key with Shift, AltGr and the other modifiers ignored, for matching keybindings, and `dead_char`, the character of a dead key press (`'^'` for German dead `^`), where `key` is `NamedKey::Dead` whatever the accent. It derefs to `KeyboardEvent`, so `e.key`, `e.modifiers` and `e.state` read as before. Code that destructures the event wraps the pattern, and code that builds one converts it.
  - Before: `Event::Key(KeyboardEvent { key, state: KeyState::Down, .. })`
  - After: `Event::Key(KeyEvent { event: KeyboardEvent { key, state: KeyState::Down, .. }, .. })`
  - Before: `harness.dispatch_event(Event::Key(keyboard_event))`
  - After: `harness.dispatch_event(Event::Key(keyboard_event.into()))`

### Breaking: menu item types under `floem::menu`, without muda on Linux and FreeBSD

- The item types the menu builder takes (`Accelerator`, `Icon`, `NativeIcon`, `PredefinedMenuItem`) are at `floem::menu` on every platform. On Windows and macOS they are muda's; on Linux, FreeBSD and wasm32 they are floem's own, with muda's names and the parts the builder uses.
  - Before: `use floem::muda::NativeIcon;`
  - After: `use floem::menu::NativeIcon;`
- On Linux and FreeBSD, `floem::muda`, `floem::menu::{MudaMenu, MudaSubmenu}` and `MenuBuilder::muda` are gone. They stay on Windows and macOS. On Linux, FreeBSD and wasm32, `Accelerator` and `Icon` are plain values with no constructors and `PredefinedMenuItem` has no `about`; gate code that builds them to Windows and macOS, where the built-in menu would not show them anyway.
  - Before: `item.accelerator(Accelerator::new(Some(Modifiers::CONTROL), Code::KeyS))`
  - After: `#[cfg(any(target_os = "windows", target_os = "macos"))] let item = item.accelerator(Accelerator::new(Some(Modifiers::CONTROL), Code::KeyS));`

### Breaking: Bezier easing follows CSS `cubic-bezier()`

- `Bezier` and the easings built on it (`ease`, `ease_in`, `ease_out`, `ease_in_out`, and the animation and transition helpers of the same names) give the curve's progress where its x equals the time, as CSS `cubic-bezier()` does, instead of the curve's y at parameter t. Halfway through, `ease_in` now gives about 0.315, not 0.5. Outside 0..1 the curve continues along its end tangents. Timings tuned by eye move; retune them against the CSS curve of the same name.

### Breaking: events follow the view tree

- Code that moves a view's box under another box by hand, with `ViewId::box_tree` and `BoxTree::reparent`, used to get events, hover, focus resolution and Tab gathering along the box tree, and now gets them along the view tree. To change which ancestors a view reports to, change its parent view, for example with the new parent's `ViewId::set_children`, not its box's parent.

### Breaking: the test harness holds the clock

- Under `HeadlessHarness` and `floem_test`, animations and style transitions no longer move with real time: their clock stands still until the test advances it with `HeadlessHarness::advance_clock`, so a test's results no longer depend on how fast the machine runs it. A test that waits for an animation advances the clock instead of sleeping.
  - Before: `std::thread::sleep(Duration::from_millis(200)); harness.rebuild();`
  - After: `harness.advance_clock(Duration::from_millis(200)); harness.rebuild();`

### Breaking: `fixed()` is CSS `position: fixed`

`fixed()` sets `Position::Fixed`, laid out by taffy and placed against the window, instead of floem's own placement.

- With every inset auto, a fixed box sits where it would be in flow, not at the window's origin. Set its insets to keep the old place.
  - Before: `s.fixed()`
  - After: `s.fixed().inset_left(0).inset_top(0)`
- Percentage sizes resolve against the window, not the parent.
- Outside an overlay, a fixed box escapes its ancestors' clips, keeps its own transform, and paints in its place among its siblings instead of above everything. Put it in an overlay to paint it above the rest of the window.
  - Before: `Empty::new().style(|s| s.fixed().inset(0))`
  - After: `Empty::new().style(|s| s.fixed().inset(0)).overlay()`
- The `IsFixed` style property is gone. Use `fixed()` or `position(Position::Fixed)`.
  - Before: `s.is_fixed(true)`
  - After: `s.position(Position::Fixed)`

### Breaking: taffy 0.16

floem moves from taffy 0.9.2 to 0.16.1 and re-exports it, so these taffy changes reach floem users. Layouts also follow the newer taffy, for example gaps beside auto margins, absolutely positioned boxes and aspect ratios under stretch.

- A percentage height inside a parent whose height comes only from a min size now resolves as auto, since taffy no longer counts that height as definite. Give the parent a definite size, or let the child grow.
  - Before: `parent.style(|s| s.min_height(800).flex_col())` with `child.style(|s| s.height_full())`
  - After: `parent.style(|s| s.height(800).flex_col())`, or `child.style(|s| s.flex_grow(1.0))`
- Alignment values are associated constants. The shorthand setters such as `items_center()` are unchanged.
  - Before: `s.align_items(AlignItems::Center)`
  - After: `s.align_items(AlignItems::CENTER)`, and likewise for `AlignContent`, `JustifyContent`, `JustifyItems`, `AlignSelf` and `JustifySelf`
- `floem::taffy::Position` gains `Static`, `Fixed` and `Sticky`, `Display` gains `FlowRoot`, and `FlexWrap` gains `Balance` and `BalanceReverse`. An exhaustive match needs a wildcard arm.
  - Before: `match position { Position::Relative => .., Position::Absolute => .. }`
  - After: `match position { Position::Absolute => .., _ => .. }`
- `floem::style::Position` is still taffy's `Position`, and floem lays out every value it now has. An absolute box is placed against its containing block, the nearest ancestor that is not `Static`, and a `Fixed` box against the window; each is drawn, clipped, scrolled and hit-tested there, while events still bubble to its own ancestors and `get_layout` still reports a location relative to its parent. A `Static` view with a transform stays the containing block of its absolute children. A `Sticky` view moves within its nearest scroll container to stay inside it by its insets, without leaving its parent's content box. A view's position stays `Relative` unless set, while `Position::default()` is taffy's `Static`. An exhaustive match needs the new arms.
  - Before: `match position { Position::Relative => .., Position::Absolute => .. }`
  - After: `match position { Position::Relative => .., Position::Absolute => .., Position::Static | Position::Fixed | Position::Sticky => .. }`
- `taffy::Layout::content_size`, seen through `ViewId::get_layout`, is replaced by `scrollable_overflow_rect`, a `ScrollableOverflow`: the overflow rectangle relative to the client area's top-left, read through `rect()`.
  - Before: `let width = layout.content_size.width;`
  - After: `let r = layout.scrollable_overflow_rect.rect(); let width = r.right - r.left;`
- Code that builds a raw `taffy::Style` meets these changes:
  - New fields (`direction`, `contain`, `float`, `clear`, `flex_line_count`, `item_is_compressible_replaced`), so a struct literal needs `..Default::default()`.
  - `min_size` and `max_size` hold `LengthPercentageAuto` instead of `Dimension`.
    - Before: `min_size: Size { width: Dimension::length(0.0), height: Dimension::auto() }`
    - After: `min_size: Size { width: LengthPercentageAuto::length(0.0), height: LengthPercentageAuto::auto() }`
  - `align_items`, `justify_items`, `align_content` and `justify_content` are no longer `Option`; `None` becomes `NORMAL`.
    - Before: `align_items: Some(AlignItems::Center)`, `justify_content: None`
    - After: `align_items: AlignItems::CENTER`, `justify_content: JustifyContent::NORMAL`
  - `grid_template_areas` is `Option<GridTemplateAreas<S>>` instead of `GridTrackVec<GridTemplateArea<S>>`.
  - `Style::DEFAULT` and `Style::default()` are `Position::Static` instead of `Relative`, so a raw node's insets are ignored, and it is not the containing block of absolutely positioned children, unless its position is set. `ViewId::new_taffy_node` makes such a node.
    - Before: `taffy::Style::DEFAULT`
    - After: `taffy::Style { position: Position::Relative, ..taffy::Style::DEFAULT }`
- Each `ParentView` call keeps its own children in call order, after the children the view already held: `children` (with a value or a closure), `stateful_children` and `keyed_children` each keep their place through every update of any call. `derived_children` (now `children` with a closure) and `keyed_children` used to replace all of the view's children, and two of them on one view shared state. A child a call drops is removed from the view tree, which `derived_children` (now `children` with a closure) used not to do. Removing the view stops every call's tracking; a source change after it used to panic or build a child for the removed view.
- Tuples, `Vec` and `()` are no longer views, only lists of children: `ParentView::children((a, b))` and `children(vec)` add each item, `children(())` adds none. Where one view is taken (`Scroll::new`, a `dyn_*` closure, a function returning `impl IntoView`) and for `.style()` and the other decorators, use `Stack::new().children(items)`, which builds what the tuple or `Vec` built, and `Empty::new()` for `()`. Any view is also a one-item list, so `children`, its closure and the new `stateful_children` take one view as well as a list. A child that a `children` closure builds keeps its own scope under its run, as the other reactive calls' children do, so the scope is disposed when the run is replaced or the parent removed; under a parent with its own scope, such as an `Overlay`, it used to outlive both.
- `Stack` is the one plain container. `Stack::new()`, `Stack::horizontal()` and `Stack::vertical()` take no children: a Stack gets them from `ParentView` calls, and a mapped iterator such as `(0..n).map(f)` is a list of children. `container` and the `Container` it gives are deprecated: use `Stack::new().children(..)`, with a closure for derived content. Also deprecated: `dyn_view` (use `Stack::new().children(..)` with a closure), `dyn_stack` (use `Stack::new().keyed_children(..)`), and the `.container()`, `.stack(..)`, `.v_stack()` and `.h_stack()` shortcuts on views, tuples and iterators. `Stack::add_class_by_idx` is removed, since a Stack holds no children when it is built: style children by position with the `first_child`, `last_child` and `nth_child` selectors, or give each child its class when building it.
- `Button::new()` takes no child: a button gets its children from `ParentView` calls, as a `Stack` does, and keeps its class, keyboard focus and role. `Clip::new()` and `Overlay::new()` take no child either, and `Overlay::default()` holds no child.
  - Before: `Button::new("Save")`
  - After: `Button::new().children("Save")`
- `DragWindowArea::new()` and `DragResizeWindowArea::new(direction)` make the drag areas with no children, handling events and styled as `drag_window_area` and `drag_resize_window_area` do; they get their children from `ParentView` calls. Deprecated: `drag_window_area(child)` (use `DragWindowArea::new().children(child)`), `drag_resize_window_area(direction, child)` (use `DragResizeWindowArea::new(direction).children(child)`), and the `.clip()`, `.button()` and `.scroll()` shortcuts on views (use `Clip::new().children(..)`, `Button::new().children(..)` and `Scroll::new(..)`).
- Every view has a constructor: `Canvas::new`, `Img::new`, `Img::from_path`, `Svg::new`, `RichText::new`, `Tab::new`, `Tooltip::new`, `TextEditor::new`, `TextEditor::with_key_handler`, `EditorView::new` and `EditorGutterView::new`, each taking its function's parameters. `VirtualStack::full` no longer needs `T: Clone`. Deprecated, each with its replacement:
  - `img`, `svg`, `rich_text`, `tab`, `tooltip`, `text_editor`, `text_editor_keys`, `editor_view` and `editor_gutter_view`: the constructors above;
  - `.tooltip(tip)`: `Tooltip::new(view, tip)`;
  - `checkbox` and `radio_button`: `Checkbox::new` and `RadioButton::new`;
  - `slider::slider`: `Slider::new`; `virtual_stack`: `VirtualStack::full`.
- `children` takes a closure for reactive children: a value (a view or a list of views) is static, and a closure or function returning one runs now and again whenever what it read changes, each run replacing that call's children. The argument's type picks the form, through the new `IntoChildren` trait; a `Box<dyn Fn() -> V>`, which is both, needs its form named: `boxed.into_any()` for a static view, `move || boxed()` for reactive children.
- Overlay content declared in a view's children joins the window root after the content the window already holds, so among views at one position it comes after them in Tab order. It used to come first, because a container attached its children when it was built, before the window held its content.
- Attaching a view to a parent under another window's root panics, naming both views. A view must be built under the window it is shown in. Such an attach used to put the view's box in the wrong window's box tree, which could hang at teardown. `children` with views converts them when it is called, so a view built under another root panics in that call.
- View constructors take the data a view shows as a value or a closure, as `children` does: a value is shown as given, and a closure is read when the view is built and again when what it read changes. The new traits `IntoValue<T, M>` (anything `Into<T>`, or a closure returning `T`) and `IntoText<M>` (anything `Display`, or a closure returning anything `Display`) take: `Label::new`; `label` of `Checkbox` and `RadioButton`; the checked state of `Checkbox::new`; `ToggleButton::new`; the value of `Slider::new_ranged`; the actual value of `RadioButton::new`; the active item of `Dropdown::new` and `Dropdown::custom`; the active index of `Tab::new`; `Img::new` and `Img::from_path`; and `RichText::new`, which takes one argument in place of its initial text, initial attrs and closure. `Slider::new` takes a `SliderPercent`: a `Pct`, `f32`, `f64` or `i32`, or a closure returning anything `Into<Pct>`. Given a closure, `Img::new` and `Img::from_path` reload the image when what it read changes; they used to read it once. A call that names these constructors' generic arguments, such as `Label::new::<String>(..)`, no longer compiles.
- `ViewRef` is a handle to a view, filled with its `ViewId` once the view exists: make one with `ViewRef::new()`, give it to a view with the `view_ref(r)` decorator, and read it with `get` (tracked) or `get_untracked`. It is cleared when the view is removed or disposed, if it still holds that view's id.
- `IntoView` has `type Intermediate`, the value a decorator returns, and a required `into_intermediate`; `into_view` and `into_any` have defaults. `Intermediate` has a `ViewId`, converts to the same `V`, and is its own intermediate, so a decorator keeps one type through a chain and the receiver's own methods chain after it: a view decorates as itself, a string or number as a `Label` built where the decorator is called, a signal or boxed closure as a `DynamicView`, and a `NavigationStack` builder as the builder, decorated on the id the stack is built on, so `key` and `view` may follow a decorator. A hand-written `IntoView` adds `type Intermediate = Self::V;` and an `into_intermediate` that returns `self.into_view()`; a type that is not a view can instead be its own intermediate by implementing `HasViewId` for the id its view will have. `Decorators` loses `DV`: code naming `<T as Decorators>::DV` names `<T as IntoView>::Intermediate`.
- A `NavigationStack` builds each route in a scope it owns, a child of the scope found from its place in the tree, as a `children` closure does. A route made by `.view` sees the context at the stack's place, not where `.view` was called. Route scopes are disposed when the route is popped and when the stack is removed, on its own, with an ancestor or by a rerun; they used to live until the scope the stack was converted in was disposed.
- Closing a window removes its views as removing a view from a live window does: their cleanup listeners run, children's first, and their layout nodes, box-tree elements, listener registrations and queued messages go. They used to stay for the life of the process, and their cleanup listeners never ran. The window's `Closed` event, the removals and the disposal of the window's scope happen in one batch, so cleanup listeners can read the window's signals and effects they trigger run after the window's views are gone; the window's own effects do not run again. Dropping a `floem_test` harness also runs its views' cleanup listeners before the window's scope is disposed.
- A memo read after its source was written returns the new value, inside `Effect::batch`, an effect or `untrack` too. A write marks the memos that read it, directly or through other memos, and a read brings a marked memo up to date first, recomputing only if a source changed. An effect that reads several memos of one signal runs once per write and sees them all new; it used to run once per changed memo, the first time with some of them old.
- No effect runs inside another run. A write made while an effect, updater, memo or `SignalTracker::track` closure runs, while a flush runs, or inside `Effect::batch` queues the effects it reaches; they run when the outermost of these ends, before it returns. A write inside an effect used to run the effects it reached at once, in the middle of the writing run, which could then finish with a value already overwritten. `Effect::batch` and the flush recover from a caught panic: what was queued runs at the next flush, and later writes run effects as before. An effect that runs 100 times in one flush is skipped for the rest of that flush and reported once as a `tracing` error naming where it was created (debug builds). An effect or updater that creates a signal and reads it in the same run keeps rerunning; it used to be disposed with that signal on its first rerun.
- `floem_reactive::RcRwSignal` and `RcTrigger` are a signal and a trigger owned by their clones rather than by a scope: each is disposed when its last clone drops, and disposing the scope or rerunning the effect current when it was made leaves it alive. `RcRwSignal::rw`, `read_only` and `write_only`, and `RcTrigger::trigger`, give `Copy` handles that are valid while a clone lives and do not keep it alive. An effect that holds a clone keeps the signal alive while the effect lives.
- A new crate, `floem_store`, holds structured app state as one value read and written through handles to paths in it: struct fields, `Option` contents, `Vec` elements by index, and items of a keyed `Vec` by key. A write reruns the readers of the path written, of the paths under it and the whole readers above it, not of its siblings. A path a write removes keeps its removed value for plain reads while anything reads it. `#[derive(Store)]` gives a struct's handles a method per field, and `#[store(key)]` on a field makes it the key of a `Vec` of that struct, whose items are found in constant time and keep their readers across moves; a write through an item's index or its key reruns the readers through both. A path is released once nothing reads it or a path under it: its reactive state, and for an absent path its kept value. `Store` is owned by a scope, `RcStore` by its clones, and `Field` and `RcField` name a handle's type. The `store-todos` example shows a keyed list.
- `RcTrigger::is_tracked` says whether any live effect tracked the trigger in its latest run. `RcTrigger::on_unobserved(f)` runs `f` once each time the trigger loses its last subscriber, after any run, batch or disposal in progress and the effects they queued, and only if nothing tracks it again by then.
- `floem_store` handles gain `patch`, which writes only what differs between a path's value and a new one, in one batch: an equal value reruns nobody, and a keyed `Vec` matches items by key. Every derived struct, recursive ones included, the std leaf types, and `Option` and `Vec` of those can be patched; `floem_store::Patch` names them. The `store-todos` example reloads its list with it.
- A membership change of a `floem_store` `Vec` reruns the readers of the indices whose value it changed, not of every index: a push reruns only the new index, a swap the two it swapped.
- `floem_store` reaches `HashMap` and `BTreeMap` values by key: `by_key`, `keys`, `contains_key`, `len`, `iter`, `insert`, `remove`, `retain`, `clear` and `patch`. Inserting or removing a key reruns no reader of another key, and a removed value is kept for its readers, as a keyed `Vec`'s items are.

## [0.2.0] - 2024-11-13

### Features
- Add `update_state_deferred` and simplify `update_state` [#277](https://github.com/lapce/floem/pull/277)
- Add flight booker example from 7gui [#280](https://github.com/lapce/floem/pull/280)
- Add timer example from 7gui [#284](https://github.com/lapce/floem/pull/284)
- Added grid function to align with flex function [#291](https://github.com/lapce/floem/pull/291)
- Add dropdown widget [#265](https://github.com/lapce/floem/pull/265)
- Stack event handlers [#304](https://github.com/lapce/floem/pull/304)
- Add stacking classes [#305](https://github.com/lapce/floem/pull/305)
- **Add the Floem editor** [#296](https://github.com/lapce/floem/pull/296)
- Allow toggling editor gutter [#309](https://github.com/lapce/floem/pull/309)
- Add new funcs for RwSignal and Trigger [#312](https://github.com/lapce/floem/pull/312)
- Add pause and resume for animations. Add progress bar in anim examples [#327](https://github.com/lapce/floem/pull/327)
- Added simple syntax highlighting example [#342](https://github.com/lapce/floem/pull/342)
- Add recapture button to inspector [#343](https://github.com/lapce/floem/pull/343)
- Add IME phantom text properly [#373](https://github.com/lapce/floem/pull/373)
- **Add custom style methods for widgets** [#377](https://github.com/lapce/floem/pull/377)
- Add method to stack/list to add class [#378](https://github.com/lapce/floem/pull/378)
- Add start/stop for animation. Dont advance animation if paused/stopped [#386](https://github.com/lapce/floem/pull/386)
- **Add custom debug name** [#388](https://github.com/lapce/floem/pull/388)
- Remove update size [#427](https://github.com/lapce/floem/pull/427)
- Add FreeBSD support [#443](https://github.com/lapce/floem/pull/443)
- Expose setting a Window Icon [#453](https://github.com/lapce/floem/pull/453)
- Allow views to detect if they are being painted for drag and drop [#458](https://github.com/lapce/floem/pull/458)
- Support undecorated windows in `WindowConfig` [#456](https://github.com/lapce/floem/pull/456)
- Add the ability to configure mac-os specific properties to WindowConfig [#457](https://github.com/lapce/floem/pull/457)
- Add the ability for a view to resign from active state [#481](https://github.com/lapce/floem/pull/481)
- Add signal from tokio channel behind flag [#483](https://github.com/lapce/floem/pull/483)
- Add label selection [#488](https://github.com/lapce/floem/pull/488)
- inspector: Add a search box and select up and down [#510](https://github.com/lapce/floem/pull/510)
- inspector: After clicking on the image, you can use the up and down a… [#511](https://github.com/lapce/floem/pull/511)
- **support WindowEvent::DroppedFile** [#524](https://github.com/lapce/floem/pull/524)
- Add custom style trait [#535](https://github.com/lapce/floem/pull/535)
- Add conditional classes and debug names [#536](https://github.com/lapce/floem/pull/536)
- Add create_signal_from_stream function [#545](https://github.com/lapce/floem/pull/545)
- Add support for gradients/brush as background/border [#541](https://github.com/lapce/floem/pull/541)
- add custom style for scroll [#551](https://github.com/lapce/floem/pull/551)
- Add SignalGet SignalWith SignalUpdate traits [#558](https://github.com/lapce/floem/pull/558)
- **Add initial wasm support** [#527](https://github.com/lapce/floem/pull/527)
- **Keyframe Animations** [#563](https://github.com/lapce/floem/pull/563)
- View transitions [#565](https://github.com/lapce/floem/pull/565)
- **Add rich text builder** [#567](https://github.com/lapce/floem/pull/567)
- **add spring animations** [#575](https://github.com/lapce/floem/pull/575)
- allow font embolden to be customized [#579](https://github.com/lapce/floem/pull/579)
- Add transform and scale properties [#589](https://github.com/lapce/floem/pull/589)
- add mac hide buttons config [#595](https://github.com/lapce/floem/pull/595)
- allow scroll to not clip [#596](https://github.com/lapce/floem/pull/596)
- add dyn view macro [#598](https://github.com/lapce/floem/pull/598)
- toggle button new function [#602](https://github.com/lapce/floem/pull/602)
- Add scroll extension [#604](https://github.com/lapce/floem/pull/604)
- add debounce action [#627](https://github.com/lapce/floem/pull/627)
- add scroll to view on gain focus [#629](https://github.com/lapce/floem/pull/629)
- add clear app focus message and command [#632](https://github.com/lapce/floem/pull/632)
- Add Vello as a renderer backend [#635](https://github.com/lapce/floem/pull/635)
- Allow comments in style macros [#636](https://github.com/lapce/floem/pull/636)
- add text input triple click [#637](https://github.com/lapce/floem/pull/637)
- add: remove keyboard navigable [#638](https://github.com/lapce/floem/pull/638)
- add undecorated shadow option for windows [#643](https://github.com/lapce/floem/pull/643)
- add prelude [#641](https://github.com/lapce/floem/pull/641)
- add: disable default view events [#646](https://github.com/lapce/floem/pull/646)
- Add To-Do app example [#658](https://github.com/lapce/floem/pull/658)
- add text input scroll when mouse goes out of bounds [#659](https://github.com/lapce/floem/pull/659)
- add event transforms and the rotation transform [#664](https://github.com/lapce/floem/pull/664)

### Changes
- Split the `View` trait into `View` and `Widget` [#288](https://github.com/lapce/floem/pull/288)
- Make `virtual_list` take a view [#333](https://github.com/lapce/floem/pull/333)
- automatically propagate pointer events at scroll end [#380](https://github.com/lapce/floem/pull/380)
- treat altgr as Modifier [#408](https://github.com/lapce/floem/pull/408)
- **ECS - make floem directly own all views** [#432](https://github.com/lapce/floem/pull/432)
- make default gap style one arg [#477](https://github.com/lapce/floem/pull/477)
- rename view style method to style_pass. [#478](https://github.com/lapce/floem/pull/478)
- Rename gap to row/col to more closely match web [#479](https://github.com/lapce/floem/pull/479)
- Make apply classes from context public [#512](https://github.com/lapce/floem/pull/512)
- allow font to be specified with px [#583](https://github.com/lapce/floem/pull/583)
- switch svg and button default to static [#584](https://github.com/lapce/floem/pull/584)
- Rename Tabs to Tab for clarity in the `tab` argument [#593](https://github.com/lapce/floem/pull/593)
- Make add and remove class on ViewId public [#601](https://github.com/lapce/floem/pull/601)
- rename window scale action to be consistent [#639](https://github.com/lapce/floem/pull/639)
- change on_key_* fns to provide access to the modifiers [#642](https://github.com/lapce/floem/pull/642)
- event pass through [#667](https://github.com/lapce/floem/pull/667)

### Bug Fixes
- Fixed up file dialog [#326](https://github.com/lapce/floem/pull/326)
- Stop PointerMove events going through menu [#355](https://github.com/lapce/floem/pull/355)
- Unfilled circle in vger [#372](https://github.com/lapce/floem/pull/372)
- Fix tooltip behaviour [#414](https://github.com/lapce/floem/pull/414)
- Don't crash when stroking straight lines in bezier path [#450](https://github.com/lapce/floem/pull/450)
- The most minimal fix possible for inter-window messages not being processed [#473](https://github.com/lapce/floem/pull/473)
- send theme updates [#476](https://github.com/lapce/floem/pull/476)
- fix: `checkbox` doesn't fire `.on_click_stop` in example [#516](https://github.com/lapce/floem/pull/516)
- Fix non-standard text input behavior in Windows [#544](https://github.com/lapce/floem/pull/544)
- Fix text input cursor jumping to the end [#548](https://github.com/lapce/floem/pull/548)
- fix transition layout [#570](https://github.com/lapce/floem/pull/570)
- fix scale, rename transform to translate [#590](https://github.com/lapce/floem/pull/590)
- fix clip scale [#606](https://github.com/lapce/floem/pull/606)
- Fix scroll clip to not include padding [#625](https://github.com/lapce/floem/pull/625)
- fix panic on tab nav after deleted views [#626](https://github.com/lapce/floem/pull/626)
- fix text input event propagation [#628](https://github.com/lapce/floem/pull/628)
- fix scroll bar flashing [#630](https://github.com/lapce/floem/pull/630)
- pull box shadow from extractor [#631](https://github.com/lapce/floem/pull/631)
- fixes to button transitions in default theme [#647](https://github.com/lapce/floem/pull/647)
- dont send pointer events to overlap siblings [#648](https://github.com/lapce/floem/pull/648)
- Reduce typo count [#660](https://github.com/lapce/floem/pull/660)
- fix view transition example [#662](https://github.com/lapce/floem/pull/662)

### Internal Changes
- Refactor radio button to use value container [#292](https://github.com/lapce/floem/pull/292)
- build(deps): update rfd from 0.11.4 to 0.14.0 [#345](https://github.com/lapce/floem/pull/345)
- Continue text editor pointer events [#348](https://github.com/lapce/floem/pull/348)
- Implement line-ending recognition and normalization [#353](https://github.com/lapce/floem/pull/353)
- Move Gutter Layout into Gutter Widget [#352](https://github.com/lapce/floem/pull/352)
- wrap dropdown list in a scroll view [#383](https://github.com/lapce/floem/pull/383)
- Move some editor styling to floem style props [#398](https://github.com/lapce/floem/pull/398)
- Expose the scale value from Renderer. [#444](https://github.com/lapce/floem/pull/444)
- add keyboard nav to editor view [#446](https://github.com/lapce/floem/pull/446)
- Allow types generated with `prop_extractor!` to implement `Hash`, `PartialEq`, and `Eq` trivially [#447](https://github.com/lapce/floem/pull/447)
- Expose `window_origin` from `ComputeLayoutCx` [#459](https://github.com/lapce/floem/pull/459)
- Expose view and taffy node from ViewId [#454](https://github.com/lapce/floem/pull/454)
- deps: kurbo is used via peniko. [#461](https://github.com/lapce/floem/pull/461)
- Move Selectable to the default style [#495](https://github.com/lapce/floem/pull/495)
- Editor: Scroll top, middle, and bottom [#497](https://github.com/lapce/floem/pull/497)
- improve dropdown style context [#513](https://github.com/lapce/floem/pull/513)
- docs: add examples and index page [#537](https://github.com/lapce/floem/pull/537)
- Switch to upstream cosmic-text [#539](https://github.com/lapce/floem/pull/539)
- Remove the use of `LazyLock` in places where it's not necessary [#546](https://github.com/lapce/floem/pull/546)
- Use a loop instead of recursion when handling CR to avoid stack overflow [#552](https://github.com/lapce/floem/pull/552)
- create SignalTrack trait [#562](https://github.com/lapce/floem/pull/562)
- Make sorting keymaps possible by deriving Ord. [#566](https://github.com/lapce/floem/pull/566)
- Enhance the functionality of the clipboard. [#580](https://github.com/lapce/floem/pull/580)
- tooltip improvements [#597](https://github.com/lapce/floem/pull/597)
- Add Uninitialized variant to Renderer [#608](https://github.com/lapce/floem/pull/608)
- Project docs [#614](https://github.com/lapce/floem/pull/614)
- Add docs to ViewID and methods [#615](https://github.com/lapce/floem/pull/615)
- Simplify dropdown, add constructors, add docs [#618](https://github.com/lapce/floem/pull/618)
- use f for keyframe convention [#652](https://github.com/lapce/floem/pull/652)
- document items in view [#654](https://github.com/lapce/floem/pull/654)
- document views mod [#655](https://github.com/lapce/floem/pull/655)
- document scroll [#656](https://github.com/lapce/floem/pull/656)
- document decorators [#657](https://github.com/lapce/floem/pull/657)
- `floem_vello_renderer`: Don't depend on `resvg` [#661](https://github.com/lapce/floem/pull/661)
- animations improvements [#663](https://github.com/lapce/floem/pull/663)

## [0.1.1]
