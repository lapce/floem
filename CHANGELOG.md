# Changelog

## Unreleased
- Starting an app no longer panics when another thread holds an `AutomationHandle` it made before running its own app. With apps on two threads, that panic depended on which thread started first. `AutomationHandle::new` still panics on a thread other than the one `Application::run` registered as the UI thread. Before any app registers one, and in a process running only headless apps, every thread counts as a UI thread, so a handle made on a thread that never runs an app is now accepted and its calls are never answered.
- In builds with debug assertions, `floem_reactive` can count the signal writes made while an effect runs, to show where effects keep state in sync by writing signals. Set `FLOEM_EFFECT_WRITES_DIR` to a directory and each thread writes `effect-writes-<process id>-<thread number>.tsv` there when its runtime drops, when `write_effect_write_report()` is called, and when a `HeadlessHarness` or `HeadlessApp` drops. Each row is a write site, the running effect's creation site, its writes, and those of its writes that queued an effect or memo other than the one running. Writes at top level, in a batch, in an `Emitter` handler and in a memo body are not counted. `effect_write_counts()` returns the thread's counts. Each report replaces the thread's file; a report that cannot be written prints a line to stderr. An unset or empty variable counts nothing, and builds without debug assertions compile none of it.
- `floem_reactive::Emitter<T>` delivers every value emitted to every live handler once, in emit order: `emit(value)` sends, `on(handler)` registers. Unlike a signal it keeps no value and coalesces nothing, so 100 emits in one batch reach a handler as 100 calls, and its handlers are callbacks, not effects: a signal read in one subscribes nothing. An emit outside any batch or effect run delivers before it returns; inside one it is queued with the effects that writes queue, in the order they were caused, and delivered when the outermost batch or run ends or at `Effect::flush`. Delivering a value holds the runtime as an effect run does: its handlers' writes and emits queue, the effects they reach run after all of that value's handlers, and `Effect::flush` inside a handler does nothing. An emitter belongs to the scope current when it is made, and a handler to the scope current when it registers. The editor's `Listener` is built on it, with the same API and delivery; its handlers no longer run as effects, so they no longer count as effect runs.
- Disposing a scope disposes its whole subtree in a fixed order: first every effect and memo in it, child scopes' included, newest first, then every signal and scope in it, newest first. So when an effect's value or a memo is dropped, every signal of the disposed subtree is still alive, whichever scope the reader sits in. The subtree used to go scope by scope in hash order, so a reader could outlive the signal it reads. This holds for `Scope::dispose` and for everything that disposes a scope: an effect or memo rerunning, and a view being removed. A signal disposed on its own tears its readers down in the order they were created. `floem_reactive` keeps a memo's sources, a signal's subscribers and a scope's children in creation order, so a memo read inside a batch checks its sources in the order they were created; that order used to follow a random hash seed.
- A headless window builds its view inside the window's scope, as a real window does, so the signals and effects its view function makes end when the window closes. They used to belong to whatever scope was current and outlive the window. A lazy view (`Box<dyn Fn() -> V>`) given to `HeadlessHarness` is built there too; a view built before it is handed to the harness keeps what it made in the scope it was built in.
- `AppEvent::WillTerminate` is sent on every platform before floem ends its event loop, once per run: on `quit_app`, or when the last window closes with `exit_on_close` set, before that window's `Closed` event, while the app's windows and state still exist. It used to be sent only when winit destroyed the app's surfaces, which happens on Android alone, and on Android it still is. An exit floem does not start, such as the platform ending the process, sends nothing. The widget-gallery example's "terminating" line now prints when it quits on desktop.
- Breaking: menus are floem's own types on every platform. On macOS and Windows, `floem::menu`'s `Accelerator`, `Icon`, `NativeIcon` and `PredefinedMenuItem` were muda's; they are floem's now, with `BadIcon`, `AboutMetadata` and `AboutMetadataBuilder` beside them, and they keep muda's constructors, methods and accelerator strings. `Accelerator::new` takes the `Modifiers` and `Code` that `floem::prelude` exports. `floem::muda`, `MudaMenu`, `MudaSubmenu` and `Menu::muda` are removed; code that used them imports from `floem::menu` instead. Building a menu with `Menu::new()`, `item`, `submenu` and `separator` is unchanged. A window turns the menu into a native one when it installs a window menu or shows a context menu, with the same items and ids as before. An accelerator on a key muda cannot name, such as `Code::KeyboardBacklightToggle`, shows no accelerator in the native menu and logs a warning once. `floem::menu::items` has the menu and item types a builder makes.
- `Application::new_headless` and `run_headless` run an app with no OS event loop, on any thread, test threads included. `run_headless` opens the app's windows on mock platform windows and returns a `HeadlessApp`, which lists the windows, sends a window winit window events, settles every window, moves the app's held clock, and reads a window's menu and the last context menu it showed. Its windows open and close through the same code as a real app's, and `new_window`, `close_window`, `quit_app` and timers reach the app of the thread that made them. A headless app never renders, creates no native menu, and has an in-memory clipboard of its own.
- `HeadlessHarness` is a window of its thread's headless app. Harnesses alive together on one thread share that app, so a harness's `settle` and `advance_clock` cover every window of the thread's harnesses. Its pointer, wheel, touch, key and text helpers send winit window events, which floem translates as it does a real window's: a key's location follows its code, a click at the same place within the double-click time of the last, on the window's held clock, counts as a second click, a wheel event first moves the pointer to where it turns, and a close request the window does not prevent closes it. `is_window_closed` reports a window the app closed, by a close request, `close_window` or `quit_app`; input, a frame or a read of its views then panics. The app ends only when the thread's last harness drops: `quit_app` and closing the last window close every harness window instead. `dispatch_event` still sends a floem event straight to the window. Starting a `HeadlessApp` on a thread where a harness is alive, or a harness where a `HeadlessApp` runs, panics.
- `floem::take_close_window_event_count`, a doc-hidden test helper, is removed. An app that a headless harness runs takes the close events it counted, so it always returned 0 there.
- Several threads can each run an app. `floem_reactive`'s UI thread is per thread: each app thread registers itself, and `set_sync_effect_waker` sets that thread's waker. A sync signal written from any thread queues each effect that reads it for the thread that effect belongs to and wakes that thread's app, and a scope or signal disposed from another thread stops each of its readers on its own thread. Automation handles and the diagnostics automation reads belong to the app of the thread that made them.
- floem_mcp's `snapshot` outline writes a node's description, quoted, after its name and value, and marks a node that can expand but is not expanded `collapsed`. Other lines are unchanged.
- `floem_reactive::on_diagnostic` reports to a hook each diagnostic raised on its thread, every occurrence: an effect, updater or memo whose signal was disposed with a scope it is outside of (`DiagnosticKind::DisposedReader`, debug builds only) and an effect skipped at its run limit (`DiagnosticKind::RunLimit`). The `tracing` output is unchanged.
- `HeadlessHarness` fails the test when it is dropped if a diagnostic was raised on its thread while it lived and the test did not expect it with `expect_diagnostic` or `expect_diagnostic_at`. `ignore_diagnostics` turns the check off, and it is skipped while the thread is already panicking. Diagnostics raised while a harness tears down its window, its own or another's, are not checked. `floem::diagnostics::DiagnosticsGuard` is the same check without a harness.
- An app or harness serving automation keeps the diagnostics raised on its UI thread, up to 100, counting any past that as dropped. `AutomationHandle::diagnostics` and floem_mcp's `diagnostics` tool return those raised since the last read.
- `HeadlessHarness::settle` repeats floem's work until none is left: queued effects, update messages and the passes they need, ext actions made on the harness's thread whose trigger has fired, and timers due on the harness clock. It does not move the clock. `AutomationHandle::settle` does the same for a window of a running app or a harness serving automation, and floem_mcp has a `settle` tool. Each fails with the items still pending once its bound has passed (10 seconds unless the call sets one).
- `floem::settle::PendingWork` lets an app register work a settle waits for: a guard made from the UI thread's handle, from any thread, holds that thread's settles until it is dropped. A settle of another thread ignores it.
- `exec_after` measures its delay on the window's clock, so in a headless harness a timer falls due as `advance_clock` moves the clock. In a running app that clock is the system clock, as before.
- Ext actions run on the thread that made them. An app or harness running ext actions leaves another thread's queued, for that thread to run. When a thread exits, the ext actions it made that are still queued are dropped, and so is any fired after.
- `AppConfig::activate(false)` opens an app's windows without taking focus. On macOS the app is not activated at launch while another app is active, and its windows open without activating it; on Windows windows open without being activated; on every platform `focus_window` does nothing. On X11 and Wayland windows open as before. The default, true, changes nothing.
- Each callback floem makes into app code runs as one `Effect::batch`: an event's dispatch (its listeners and views' own event handling), an ext action, a timer, an animation callback, a menu action, the app event listener (`Application::on_event`) and a deferred reactive set-up. The effects their writes reach run once, when the callback returns, with every write applied, before floem goes on, so the update after it sees the views they built; a row that one write adds to a `keyed_children` list and another fills is built from both. They used to run at each write. A write outside any floem callback still runs its effects at once. Code in a callback that writes and then reads what an effect keeps (a value it copies, views it builds) now reads the old value: read it after the callback, or call `Effect::flush()` after the write.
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
- A view outside floem can size itself from its content as floem's own leaf views do: `LayoutNodeCx`, `LayoutTree`, `MeasureFn`, `FinalizeFn`, `BaselineFn` and `MeasureCx` are public at `floem::view`, and `MeasureCx::leaf_input` gives what taffy asked of the leaf being measured.
- A `popout_menu` or `context_menu` on a view opens for clicks on its descendants too, as before the box tree event rework: the nearest enabled view with that kind of menu opens it. Only `prevent_default` on the click stops it; a handler that stops propagation no longer keeps its ancestors' menus shut.
- On the tiny-skia renderer, an antialiased rect under 2 device px wide is drawn with tiny-skia's path fill. Debug builds used to panic in tiny-skia's rect fill when such a rect crossed a pixel boundary. Its edge pixels can differ slightly from before.
- `create_ext_action`, `update_signal_from_channel` and `exec_after` work before any window opens. Their callbacks run with no current view instead of panicking with "view id must have been set before getting". With no current view, `exec_after_animation_frame` returns `TimerToken::INVALID`, `current_theme` returns `None`, and window commands in `floem::action` are dropped.
- In an app with several windows, a view's own requests (`request_layout`, `request_mark_view_layout_dirty`, the box tree requests, `request_all` and listener registration) go to the view's window. They used to go to whichever window was current. Views rebuilt by `dyn_view`, `children` with a closure, `derived_child`, `keyed_children`, `Container::derived` and `stateful_child` join the builder's window. They used to join the current window's box tree. In a single window nothing changes.
- `request_focus` and `clear_focus` take effect after the update's style pass, before it paints. Of the requests and clears made in one update, the last one wins. A view built, shown, enabled or made focusable in the same update as the request is focused; such a request used to be judged by the view's old state and focus went to a focusable ancestor or nowhere. Focus that floem sets itself on a press or on Tab and arrow keys is unchanged.
- A drag released over a drop target sends the target's `DragTargetDrop` first, then the source's `DragEnd`, then the `Leave` events, as the HTML drag-and-drop model fires `drop` before `dragend`. The source's `DragEnd` and the `Leave` events used to come first, so a target could not read drag state that the source clears on `DragEnd`.
- During its drag, a dragged view is hit-tested at its layout place, not where its preview is drawn, so a view under the preview can be entered and dropped on, and a release over the view's own place is still a drop on itself. `DragTargetEnter` and `DragTargetLeave` go to the views that pointer Enter and Leave would go to: the view under the pointer and its ancestors. A view under the target, or the preview, entering or leaving the area under the pointer used to send the target a `DragTargetLeave` and a `DragTargetEnter` though the pointer stayed on it.
- On the vger renderer, a clip inside a clip draws within both, and `clear_clip` returns to the clip before it. A clip used to replace the active one and `clear_clip` removed all clipping, so a view that clipped and cleared inside a scroll, such as a `TextInput`, left everything the scroll painted after it unclipped.
- On the vger and tiny-skia renderers, a glyph's cached raster is keyed by every input that changes it, the variation coordinates and embolden strength included, and on vger also the face index, hinting and exact size. Two instances of one variable font, such as regular and bold from one file, or two faces of one collection, used to share cache entries, so text could mix weights inside a word depending on which drew first. vger rasterises each glyph at its quarter-pixel bin's offset, as tiny-skia does.
- On macOS, `WindowConfig::show_titlebar(false)` hides the title, makes the titlebar transparent, extends the content under it and stops the background from moving the window, as before floem switched to floem-winit. A window without a `MacOSWindowConfig` used to drop these options and keep the native titlebar.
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
- In debug builds, both messages name the caller's line for the effects, updaters, memos and signals floem makes for a call into its API: a `Decorators` method such as `style`, a view constructor such as `List::new`, a view method such as `Scroll::ensure_visible`, or a `ParentView` call with a closure, whose effect floem makes after the call returns. What a closure passed to floem makes when floem runs it is named by the closure's own lines, and what floem makes for itself (a window's root, the inspector, the context menu) by floem's. A signal or boxed closure passed as a static child, to `children(..)` or `child(..)` alone or in a tuple or `Vec`, keeps floem's line; converting one directly with `into_view`, `into_any` or `into_intermediate`, or decorating one, names the caller's.
- A key event's `code` is the physical key winit reported, for every key. Meta, the media, mail, launch, brightness and other keys that `from_winit_code` had no arm for, such as `MetaLeft` and `MetaRight`, used to arrive as `Code::Unidentified`.
- `floem::action::reset_dead_keys` clears the dead key pressed in the window and not yet completed, so the next key types its own character. Called from a key event handler, it takes effect before winit hands over the next queued key; otherwise at the window's next update. It does nothing on macOS and the web, where winit cannot reset dead keys.
- `ChannelSignal` and `StreamSignal` on the std::thread and tokio executors, and `update_signal_from_channel`, deliver every value again: each is written in its own delivery, in arrival order, after the signal's readers have run for the one before, and an error or the end of a stream keeps its place after the last value. Readers saw only the last value of each burst, since the burst was written in one effect run, which holds its writes until it ends. The event loop executors still write only the newest value ready at each poll.

### Breaking: reactive children play remove and create animations

- When `children` with a closure, `stateful_children`, the deprecated `derived_children`, `derived_child` and `stateful_child`, or a `DynamicContainer` replaces its views, each replaced view plays its `run_on_remove` animations and those of its subtree, except ones that loop forever, in reverse. It stays in the tree, laid out and interactive, until they end; then it is removed, its scope disposed, and the newest views go in and play their `run_on_create` animations and those of their subtrees. A first build plays none, and a replacement with no remove animation to wait for happens at once, as before. The reactive calls used to replace their views at once and play neither. The newest views are built at the rerun and wait outside the tree. Requests made on a waiting view's id or a view under it, by its builder or by code holding the id, are held until it goes in and then act in the order made: `request_focus` and the `request_focus` decorator, `ViewId::clear_focus`, `scroll_to`, pointer capture and release, listener registration and removal, and events routed to it. A waiting view that never goes in drops them. Everything else acts at once, including requests on views already in the tree and window actions that name no view (window title, scale, menus, context menus, IME, overlays, the inspector, `action::clear_focus()`); for a `DynamicContainer`, whose new child used to be built after the wait, those two now act at the rerun.
- Views built while others are leaving are disposed without going in when a later rerun replaces them or their call goes away; only the newest go in. One call's wait does not hold back the view's other children or calls.
- `DynamicContainer` runs on the same code, which changes it in four ways. A rerun while its old child is leaving waits for that child, where it used to swap at once and show the newest child. The child it would have shown in between is disposed, where it used to stay valid with its effects running after it left the tree. Its child function runs when the value changes, while the old child is still shown, where it used to run after the old child's animations ended. And its new child's descendants play their `run_on_create` animations, which it used to skip because it started them before they were attached.
- Deprecated: `DynamicContainer`, `DynamicContainer::new`, `dyn_container` and `dyn_view!`. `Stack::new().stateful_children(..)` takes the same two closures and behaves the same way.
  - Before: `DynamicContainer::new(move || tab.get(), |tab| tab_view(tab))`
  - After: `Stack::new().stateful_children(move || tab.get(), |tab| tab_view(tab))`

### Breaking: `Checkbox` and `RadioButton` report a change by event

- `Checkbox` and `RadioButton<T>` are view types, and every constructor of each returns its type, the deprecated `checkbox`, `custom_checkbox`, `labeled_checkbox`, `custom_labeled_checkbox`, `radio_button` and `labeled_radio_button` included. An unlabeled checkbox or radio button is the box or circle, and a labeled one the row of box or circle and label. The closure forms used to return a `ValueContainer` wrapped around these, and the signal forms `impl IntoView`. Code that names `ValueContainer<bool>` or `ValueContainer<T>` as the type names `Checkbox` or `RadioButton<T>` instead. `RadioButton`'s value type is a parameter of the type, not of each constructor: `RadioButton::new::<u8, _>(..)` becomes `RadioButton::<u8>::new(..)`.
- When the user activates a checkbox, by pointer or by keyboard, it flips and fires `CheckboxChanged` with its new state, routed to the checkbox as `ToggleChanged` is. A labeled checkbox fires once wherever in the row it is clicked. A radio button fires `RadioButtonSelected<T>` with the value it represents on each activation, the selected one included; the `_get` forms do not respond to activation. The `_rw` forms fire too, and write their signal from the event. A disabled checkbox or radio button neither changes nor fires, and a change in what a closure reads fires nothing.
- `Checkbox::on_change(Fn(bool))` and `RadioButton::on_change(Fn(T))` run a handler on each of these events, with the new state or the represented value. Each call adds a handler, and on a `_rw` form it runs as well as the signal write.
  - Before: `Checkbox::labeled(move || on.get(), "Agree").on_update(move |checked| on.set(checked))`
  - After: `Checkbox::labeled(move || on.get(), "Agree").on_change(move |checked| on.set(checked))`
- Deprecated: `Checkbox::on_update` and `RadioButton::on_update`, which now call `on_change`, and `ValueContainer`, `ValueContainer::new`, `ValueContainer::on_update`, `value_container` and `create_value_container_signals`.

### Breaking: text with no family set draws in the platform's UI font

- Text with no family set, or an empty family list, draws in `system-ui, sans-serif`: San Francisco on macOS (it was Helvetica), Segoe UI on Windows (it was Arial), and fontconfig's `system-ui` on Linux. `floem::text::DEFAULT_FAMILIES` is that list, to build on: `Inter, system-ui, sans-serif`. A family set by style or `Attrs` is used as before, and the editor's own `sans-serif` is unchanged.
- `system-ui`, `ui-serif`, `ui-sans-serif`, `ui-monospace`, `ui-rounded`, `emoji`, `math` and `fangsong` are generic families anywhere in a family list. They used to be family names, which found nothing unless the keyword was alone. Quoted, they are family names, as in CSS, alone too.
- `FamilyOwned` has a variant for each of those keywords and is `#[non_exhaustive]`, so a match on it needs a wildcard arm.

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
- Each `ParentView` call keeps its own children in call order, after the children the view already held: `child`, `children` (with a value or a closure), `derived_child`, `stateful_child` and `keyed_children` each keep their place through every update of any call. `derived_children` (now `children` with a closure) and `keyed_children` used to replace all of the view's children, and two of them on one view shared state. A child a call drops is removed from the view tree, which `derived_children` (now `children` with a closure) used not to do. Removing the view stops every call's tracking; a source change after it used to panic or build a child for the removed view.
- Tuples, `Vec` and `()` are no longer views, only lists of children: `ParentView::children((a, b))` and `children(vec)` add each item, `children(())` adds none. Where one view is taken (`Container::new`, `Scroll::new`, a `dyn_*` closure, a function returning `impl IntoView`) and for `.style()` and the other decorators, use `Stack::new().children(items)`, which builds what the tuple or `Vec` built, and `Empty::new()` for `()`. Any view is also a one-item list, so `children`, its closure and the new `stateful_children` take one view as well as a list. `child`, `derived_child` and `stateful_child` are deprecated in favour of `children`, `children` with a closure and `stateful_children`. A child that a `children` closure builds keeps its own scope under its run, as the other reactive calls' children do, so the scope is disposed when the run is replaced or the parent removed; under a parent with its own scope, such as an `Overlay`, it used to outlive both.
- `Stack` is the one plain container. `Stack::new()`, `Stack::horizontal()`, `Stack::vertical()` and `Stack::with_id(id)` take no children: a Stack gets them from `ParentView` calls, and a mapped iterator such as `(0..n).map(f)` is a list of children. `Container` is deprecated, with `Container::new`, `Container::derived` and `Container::with_id`: use `Stack::new().children(..)`, with a closure for derived content. Also deprecated: `dyn_view` (use `Stack::new().children(..)` with a closure), `dyn_stack` (use `Stack::new().keyed_children(..)`), `Stack::from_iter`, `Stack::horizontal_from_iter`, `Stack::vertical_from_iter` and `Stack::from_iter_with_id`, and the `.container()`, `.stack(..)`, `.v_stack()` and `.h_stack()` shortcuts on views, tuples and iterators. `Stack::add_class_by_idx` is removed, since a Stack holds no children when it is built: style children by position with the `first_child`, `last_child` and `nth_child` selectors, or give each child its class when building it.
- `Button::new()` takes no child: a button gets its children from `ParentView` calls, as a `Stack` does, and keeps its class, keyboard focus and role. `Clip::new()` and `Overlay::new()` take no child either, and `Overlay::default()` holds no child.
  - Before: `Button::new("Save")`
  - After: `Button::new().children("Save")`
- `DragWindowArea::new()` and `DragResizeWindowArea::new(direction)` make the drag areas with no children, handling events and styled as `drag_window_area` and `drag_resize_window_area` do; they get their children from `ParentView` calls. Deprecated: `drag_window_area(child)` (use `DragWindowArea::new().children(child)`), `drag_resize_window_area(direction, child)` (use `DragResizeWindowArea::new(direction).children(child)`), `Overlay::base()` (use `Overlay::new()`), `Overlay::new_dyn(f)` (use `Overlay::new().children(f)`), and the `.clip()`, `.button()`, `.overlay()` and `.scroll()` shortcuts on views (use `Clip::new().children(..)`, `Button::new().children(..)`, `Overlay::new().children(..)` and `Scroll::new(..)`).
- Every view has a constructor: `Canvas::new`, `Img::new`, `Img::from_path`, `Svg::new`, `RichText::new`, `Tab::new`, `ValueContainer::new`, `DynamicContainer::new`, `Tooltip::new`, `List::new`, `TextEditor::new`, `TextEditor::with_key_handler`, `EditorView::new` and `EditorGutterView::new`, each taking its function's parameters. `VirtualStack::full` no longer needs `T: Clone`. Deprecated, each with its replacement:
  - `canvas`, `img`, `img_from_path`, `svg`, `rich_text`, `tab`, `value_container`, `dyn_container`, `tooltip`, `list`, `text_editor`, `text_editor_keys`, `editor_view` and `editor_gutter_view`: the constructors above;
  - `.tooltip(tip)`: `Tooltip::new(view, tip)`; `.list()`: `List::new(items)`;
  - `checkbox`, `custom_checkbox`, `labeled_checkbox` and `custom_labeled_checkbox`: `Checkbox::new`, `Checkbox::new_custom`, `Checkbox::labeled` and `Checkbox::custom_labeled`;
  - `radio_button` and `labeled_radio_button`: `RadioButton::new` and `RadioButton::new_labeled`;
  - `slider::slider`: `Slider::new`; `virtual_list` and `virtual_stack`: `VirtualList::full` and `VirtualStack::full`; `l10n`: `L10n::new`.
- Every deprecation in floem is since 0.3.0. `toggle_button`'s note names `ToggleButton::new`, and `resizable`'s names `Resizable::new`.
- `children` takes a closure for reactive children: a value (a view or a list of views) is static, and a closure or function returning one runs now and again whenever what it read changes, each run replacing that call's children. The argument's type picks the form, through the new `IntoChildren` trait; a `Box<dyn Fn() -> V>`, which is both, needs its form named: `boxed.into_any()` for a static view, `move || boxed()` for reactive children. `derived_children` is deprecated: use `children` with the same closure.
- Overlay content declared in a view's children joins the window root after the content the window already holds, so among views at one position it comes after them in Tab order. It used to come first, because a container attached its children when it was built, before the window held its content.
- Attaching a view to a parent under another window's root panics, naming both views. A view must be built under the window it is shown in. Such an attach used to put the view's box in the wrong window's box tree, which could hang at teardown. `children` with views converts them when it is called, so a view built under another root panics in that call.
- View constructors take the data a view shows as a value or a closure, as `children` does: a value is shown as given, and a closure is read when the view is built and again when what it read changes. The new traits `IntoValue<T, M>` (anything `Into<T>`, or a closure returning `T`) and `IntoText<M>` (anything `Display`, or a closure returning anything `Display`) take: `Label::new` and `Label::with_id`; the label of `Checkbox::labeled`, `custom_labeled`, `labeled_rw` and `custom_labeled_rw` and of `RadioButton::new_labeled`, `new_labeled_get` and `new_labeled_rw`; the checked state of `Checkbox::new`, `new_custom`, `labeled` and `custom_labeled`; `ToggleButton::new`; the value of `Slider::new_ranged`; the actual value of `RadioButton::new` and `new_labeled`; the active item of `Dropdown::new` and `Dropdown::custom`; the active index of `Tab::new`; `Img::new` and `Img::from_path`; and `RichText::new`, which takes one argument in place of its initial text, initial attrs and closure. `Slider::new` takes a `SliderPercent`: a `Pct`, `f32`, `f64` or `i32`, or a closure returning anything `Into<Pct>`. Given a closure, `Img::new` and `Img::from_path` reload the image when what it read changes; they used to read it once. `Label::derived` is deprecated: use `Label::new` with the same closure. A call that names these constructors' generic arguments, such as `Label::new::<String>(..)`, no longer compiles.
- `ViewRef` is a handle to a view, filled with its `ViewId` once the view exists: make one with `ViewRef::new()`, give it to a view with the `view_ref(r)` decorator, and read it with `get` (tracked) or `get_untracked`. It is cleared when the view is removed or disposed, if it still holds that view's id. `Stack::with_id`, `Empty::with_id` and `Overlay::with_id` are deprecated: build the view as usual and use `.view_ref(r)` where the id is needed later. The deprecation notes on `Stack::from_iter_with_id` and `Container::with_id` now name `.view_ref(r)`.
- `IntoView` has `type Intermediate`, the value a decorator returns, and a required `into_intermediate`; `into_view` and `into_any` have defaults. `Intermediate` has a `ViewId`, converts to the same `V`, and is its own intermediate, so a decorator keeps one type through a chain and the receiver's own methods chain after it: a view decorates as itself, a string or number as a `Label` built where the decorator is called, a signal or boxed closure as a `DynamicView`, and a `NavigationStack` builder as the builder, decorated on the id the stack is built on, so `key` and `view` may follow a decorator. A hand-written `IntoView` adds `type Intermediate = Self::V;` and an `into_intermediate` that returns `self.into_view()`; a type that is not a view can instead be its own intermediate by implementing `HasViewId` for the id its view will have. `Decorators` loses `DV`: code naming `<T as Decorators>::DV` names `<T as IntoView>::Intermediate`. `LazyView` and `Label::with_id` are deprecated: use `Label::new`, and `.view_ref(r)` where the id is needed before the view is in the tree.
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
