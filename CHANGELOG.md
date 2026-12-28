# Changelog

## [0.3.1] - Unreleased

### Features
- `Application::set_menu` gives the app a menu of its own, which macOS shows while no window is open or the one in front has none. A test reads it with `HeadlessApp::app_menu`, and chooses an item of any menu with `HeadlessApp::choose_menu_item` [#1454](https://github.com/lapce/floem/pull/1454).
- `TextFieldHandle::move_to_end` puts the caret of a `TextInput` or a `TextArea` at the end of its text, with nothing selected [#1459](https://github.com/lapce/floem/pull/1459).

### Changes
- On macOS, an app that sets no menu of its own has Hide and Quit in the menu bar once its last window has closed, and no longer that window's menu, whose entries did nothing [#1454](https://github.com/lapce/floem/pull/1454).

### Bug Fixes
- A move of the focus by Tab or an arrow key scrolls to the view that has it, as in a browser [#1457](https://github.com/lapce/floem/pull/1457).
- `TextArea`: an input method's window is at the caret from the first letter on. Over a selection of several rows it stood at the old caret's row till the next paint, and stayed there while it composed [#1453](https://github.com/lapce/floem/pull/1453).
- Editor: an undo takes back what was typed since the caret last moved by a key, a click or a jump. It took back what was typed at two places together [#1456](https://github.com/lapce/floem/pull/1456).
- On macOS, Cmd+X, C, V, A, Z and Shift+Cmd+Z work in the fields of a `FileDialog`, whatever the app's menu has [#1458](https://github.com/lapce/floem/pull/1458).
- On macOS, a window behind another one no longer takes the menu bar as it sets its menu [#1454](https://github.com/lapce/floem/pull/1454).
- `AppEvent::WillTerminate` comes on macOS also when the app is quit from its menu, the Dock or at a logout with no window open [#1454](https://github.com/lapce/floem/pull/1454).

## [0.3.0] - 2026-12-28

[What changed](https://github.com/lapce/floem/compare/v0.2.0...v0.3.0)

[Upgrading an app from Floem 0.2 to 0.3](docs/upgrading-to-0.3.md) goes through what an app has to change, and lists every name that is gone or deprecated.

### Breaking Changes
- **Floem needs Rust 1.96** [#1185](https://github.com/lapce/floem/pull/1185). The features `futures`, `rfd-async-std` and `rfd-tokio` are gone, as they are always on [#1316](https://github.com/lapce/floem/pull/1316). See [Cargo.toml](docs/upgrading-to-0.3.md#cargotoml).
- **Tuples and `Vec`s are lists of children and no longer views.** Give them to `Stack::new().children(..)` [#1195](https://github.com/lapce/floem/pull/1195) [#1196](https://github.com/lapce/floem/pull/1196). See [Children](docs/upgrading-to-0.3.md#children).
- A view is made inside the function of the window that shows it. One that is made before, such as in `main`, panics [#1200](https://github.com/lapce/floem/pull/1200). See [Where a view is made](docs/upgrading-to-0.3.md#where-a-view-is-made).
- **`EventListener::Click` is `listener::Click`**, and a handler is given the event's context and its own data, already of the right type [#880](https://github.com/lapce/floem/pull/880) [#1033](https://github.com/lapce/floem/pull/1033) [#1037](https://github.com/lapce/floem/pull/1037) [#1325](https://github.com/lapce/floem/pull/1325) [#1331](https://github.com/lapce/floem/pull/1331). See [Listening to events](docs/upgrading-to-0.3.md#listening-to-events).
- `on_click` gives nothing back, and stops the click there [#1331](https://github.com/lapce/floem/pull/1331). See [Clicks](docs/upgrading-to-0.3.md#clicks).
- **`row_gap` and `column_gap` changed places**, and are now what they are in CSS [#769](https://github.com/lapce/floem/pull/769) [#773](https://github.com/lapce/floem/pull/773).
- `Color` comes from `peniko` 0.6: `css::RED`, `Color::from_rgb8` [#741](https://github.com/lapce/floem/pull/741). See [Colors](docs/upgrading-to-0.3.md#colors).
- `Button::new`, `Clip::new`, `Overlay::new` and the drag areas take no child: `Button::new().children("Save")` [#1197](https://github.com/lapce/floem/pull/1197).
- `List`, `VirtualList` and their classes are gone, and `virtual_stack` takes no direction and no size [#760](https://github.com/lapce/floem/pull/760) [#1230](https://github.com/lapce/floem/pull/1230) [#1330](https://github.com/lapce/floem/pull/1330). See [Lists](docs/upgrading-to-0.3.md#lists).
- Signals and effects belong to the UI thread and are not `Send` [#691](https://github.com/lapce/floem/pull/691) [#772](https://github.com/lapce/floem/pull/772). What brings a value from another thread is in `floem::reactive` [#882](https://github.com/lapce/floem/pull/882) [#964](https://github.com/lapce/floem/pull/964) [#1323](https://github.com/lapce/floem/pull/1323). See [Signals and other threads](docs/upgrading-to-0.3.md#signals-and-other-threads).
- `on_resize` is `listener::LayoutChanged`, and `on_move` is `listener::VisualChanged` [#1033](https://github.com/lapce/floem/pull/1033) [#1328](https://github.com/lapce/floem/pull/1328).
- Menus are built in one chain, `Menu::new().item("Copy", |i| ..)`, with floem's own types on every platform [#877](https://github.com/lapce/floem/pull/877) [#1237](https://github.com/lapce/floem/pull/1237).
- The `View` trait has no `layout`, `compute_layout` and `scroll_to`, and its event methods are `event` and `event_capture` [#1033](https://github.com/lapce/floem/pull/1033) [#1329](https://github.com/lapce/floem/pull/1329). A view gives the size of its content in `measure`. See [Views of your own](docs/upgrading-to-0.3.md#views-of-your-own).
- Text is laid out by `parley` in place of `cosmic-text`: `FontWeight`, `FontStyle` and `FontWidth` for `Weight`, `Style` and `Stretch`, and `FONT_CONTEXT` for `FONT_SYSTEM` [#1034](https://github.com/lapce/floem/pull/1034) [#1040](https://github.com/lapce/floem/pull/1040) [#1185](https://github.com/lapce/floem/pull/1185).
- `taffy` is 0.16, `wgpu` 27, and `winit` the upstream one: `AlignItems::CENTER` for `AlignItems::Center` [#679](https://github.com/lapce/floem/pull/679) [#741](https://github.com/lapce/floem/pull/741) [#767](https://github.com/lapce/floem/pull/767) [#833](https://github.com/lapce/floem/pull/833) [#879](https://github.com/lapce/floem/pull/879) [#1120](https://github.com/lapce/floem/pull/1120) [#1138](https://github.com/lapce/floem/pull/1138).
- `im` is `imbl`, as `floem::imbl`.
- Editor: `lapce-xi-rope` is the crate `floem_rope`, and `xi_rope` in `floem-editor-core` is `rope` [#1399](https://github.com/lapce/floem/pull/1399). See [`floem-editor-core`](docs/upgrading-to-0.3.md#floem-editor-core).
- **Many names changed**, so that each thing has one name, and in styles that is its CSS name [#1318](https://github.com/lapce/floem/pull/1318) [#1322](https://github.com/lapce/floem/pull/1322) [#1323](https://github.com/lapce/floem/pull/1323) [#1325](https://github.com/lapce/floem/pull/1325) [#1326](https://github.com/lapce/floem/pull/1326) [#1328](https://github.com/lapce/floem/pull/1328). An old name that a plain call can stand for still works, and its deprecation warning gives the new one. See [the deprecated names](docs/upgrading-to-0.3.md#every-name-that-is-deprecated).
- `Editor::screen_lines` is a memo and is read only [#1259](https://github.com/lapce/floem/pull/1259). Each region of an editor's selection has a `CursorAffinity` [#899](https://github.com/lapce/floem/pull/899).
- An angle says its unit: `rotate(x)`, in radians, is `rotate(x.rad())` [#1354](https://github.com/lapce/floem/pull/1354).
- A listener of the wheel reads how far it scrolls from `e.scroll_delta(None, None)`, which was `e.delta` [#1357](https://github.com/lapce/floem/pull/1357). See [Listening to events](docs/upgrading-to-0.3.md#listening-to-events).
- A renderer outside Floem says in `Renderer::finish` what became of its frame, and calls what it is given right before it presents one [#1355](https://github.com/lapce/floem/pull/1355).
- An svg takes only its own color, not that of the text around it [#739](https://github.com/lapce/floem/pull/739).

### Features
- **A new default theme, light and dark**, which follows the system [#920](https://github.com/lapce/floem/pull/920) [#941](https://github.com/lapce/floem/pull/941) [#943](https://github.com/lapce/floem/pull/943) [#945](https://github.com/lapce/floem/pull/945). An app can set it for a window or for all, and use it in its own styles by `with_theme` [#959](https://github.com/lapce/floem/pull/959) [#1063](https://github.com/lapce/floem/pull/1063) [#1295](https://github.com/lapce/floem/pull/1295) [#1299](https://github.com/lapce/floem/pull/1299).
- **Accessibility.** Every built-in view tells what it is and does, and an app adds to it with `semantics` and `accessible_label`. With the feature `accessibility` it reaches VoiceOver, Narrator and Orca [#1236](https://github.com/lapce/floem/pull/1236) [#1298](https://github.com/lapce/floem/pull/1298).
- **Tests without a window.** `HeadlessHarness` and the crate `floem_test` run a view or a whole app, with its events, its clock and its pictures, and nothing on the screen [#999](https://github.com/lapce/floem/pull/999) [#1184](https://github.com/lapce/floem/pull/1184) [#1233](https://github.com/lapce/floem/pull/1233) [#1237](https://github.com/lapce/floem/pull/1237) [#1240](https://github.com/lapce/floem/pull/1240) [#1243](https://github.com/lapce/floem/pull/1243) [#1287](https://github.com/lapce/floem/pull/1287) [#1290](https://github.com/lapce/floem/pull/1290) [#1294](https://github.com/lapce/floem/pull/1294) [#1327](https://github.com/lapce/floem/pull/1327). `HeadlessApp::drop_files` drops files on a window [#1365](https://github.com/lapce/floem/pull/1365).
- **An app that an agent can drive.** The crate `floem_mcp` serves an app's windows over MCP, and `AutomationHandle` does the same from Rust [#1236](https://github.com/lapce/floem/pull/1236) [#1245](https://github.com/lapce/floem/pull/1245) [#1246](https://github.com/lapce/floem/pull/1246) [#1247](https://github.com/lapce/floem/pull/1247) [#1285](https://github.com/lapce/floem/pull/1285).
- **`floem_store`**, a crate that holds an app's state as one value, whose parts are read and written on their own [#1215](https://github.com/lapce/floem/pull/1215) [#1216](https://github.com/lapce/floem/pull/1216) [#1218](https://github.com/lapce/floem/pull/1218) [#1220](https://github.com/lapce/floem/pull/1220) [#1221](https://github.com/lapce/floem/pull/1221) [#1231](https://github.com/lapce/floem/pull/1231).
- **`Window`**, a handle to a window by which any part of the app can ask it and tell it things, and `Application` for the app [#1318](https://github.com/lapce/floem/pull/1318) [#1322](https://github.com/lapce/floem/pull/1322). New on it are the theme and the menu, `request_close`, and `with_window_handle` for the platform's own handle [#1053](https://github.com/lapce/floem/pull/1053) [#1080](https://github.com/lapce/floem/pull/1080).
- `AppConfig` sets what holds for the app: whether it ends with its last window, its theme, its name for the desktop, and whether its windows take the focus [#852](https://github.com/lapce/floem/pull/852) [#855](https://github.com/lapce/floem/pull/855) [#1232](https://github.com/lapce/floem/pull/1232) [#1309](https://github.com/lapce/floem/pull/1309).
- `Timer` with `after`, `next_frame` and `debounce`, and `FileDialog` with files to open and to save [#1322](https://github.com/lapce/floem/pull/1322).
- **`children` takes a closure**, and builds its children again when a signal it read changes. `children_from` makes them from one value, and only that value counts. `keyed_children` is for a list, and keeps the rows that stay. Views leave and come in with their animations [#1194](https://github.com/lapce/floem/pull/1194) [#1199](https://github.com/lapce/floem/pull/1199) [#1206](https://github.com/lapce/floem/pull/1206).
- Every view has a constructor, which takes the value it shows or a closure that gives it [#994](https://github.com/lapce/floem/pull/994) [#1198](https://github.com/lapce/floem/pull/1198) [#1201](https://github.com/lapce/floem/pull/1201). Decorators keep a view's type, so its own methods can come after them [#1212](https://github.com/lapce/floem/pull/1212) [#1230](https://github.com/lapce/floem/pull/1230).
- Each widget has its own events, such as `CheckboxChanged`, and short names for them, such as `on_change`. `custom_event!` makes events for an app's own views [#1203](https://github.com/lapce/floem/pull/1203) [#1325](https://github.com/lapce/floem/pull/1325) [#1331](https://github.com/lapce/floem/pull/1331).
- `ViewRef` holds a view's id once the view is built [#1209](https://github.com/lapce/floem/pull/1209).
- `View::measure` sizes a view by its content. The docs of `floem::view` build a view from start to end, and the example `rating` is that view [#1351](https://github.com/lapce/floem/pull/1351).
- A view hears an event on its way in as well as out, and says which phase it wants [#1033](https://github.com/lapce/floem/pull/1033) [#1037](https://github.com/lapce/floem/pull/1037). Pointers can be captured [#1033](https://github.com/lapce/floem/pull/1033). `EventCx` tells more: the target, the phase, and the event that made a click [#1037](https://github.com/lapce/floem/pull/1037).
- Drag and drop with a threshold, a preview and data of the app's own [#942](https://github.com/lapce/floem/pull/942) [#1033](https://github.com/lapce/floem/pull/1033). Files dragged from outside are heard while they are over a view [#1037](https://github.com/lapce/floem/pull/1037).
- **Input methods** work in text inputs and as fully in the editor [#914](https://github.com/lapce/floem/pull/914) [#933](https://github.com/lapce/floem/pull/933) [#935](https://github.com/lapce/floem/pull/935) [#1022](https://github.com/lapce/floem/pull/1022) [#1126](https://github.com/lapce/floem/pull/1126). A key event has the key without its modifiers, and the accent of a dead key [#1219](https://github.com/lapce/floem/pull/1219) [#1222](https://github.com/lapce/floem/pull/1222) [#1224](https://github.com/lapce/floem/pull/1224).
- `focus_scope` keeps the Tab key inside a part of the window, and gives the focus back when that part closes [#1273](https://github.com/lapce/floem/pull/1273) [#1275](https://github.com/lapce/floem/pull/1275).
- Styles have lengths in `em`, `lh` and `pt` [#1047](https://github.com/lapce/floem/pull/1047); selectors for a view's place among its children, for dark mode and for a window's width [#796](https://github.com/lapce/floem/pull/796) [#1005](https://github.com/lapce/floem/pull/1005) [#1269](https://github.com/lapce/floem/pull/1269); `Position::Fixed` and `Position::Sticky` [#1149](https://github.com/lapce/floem/pull/1149) [#1151](https://github.com/lapce/floem/pull/1151); `object_fit` and `object_position` [#801](https://github.com/lapce/floem/pull/801); more cursors, shadows and radii of single corners [#836](https://github.com/lapce/floem/pull/836) [#840](https://github.com/lapce/floem/pull/840) [#907](https://github.com/lapce/floem/pull/907); and `unset_` and `transition_` for each property [#974](https://github.com/lapce/floem/pull/974).
- `text_align` [#854](https://github.com/lapce/floem/pull/854), and `text_box_edge` and `text_center_edge`, which put text by its capitals and not by its line [#1188](https://github.com/lapce/floem/pull/1188) [#1189](https://github.com/lapce/floem/pull/1189). Fonts use their optical size [#1192](https://github.com/lapce/floem/pull/1192).
- `border_progress` and `outline_progress` draw a part of a border, for animations [#777](https://github.com/lapce/floem/pull/777) [#778](https://github.com/lapce/floem/pull/778). Animations run in reverse [#780](https://github.com/lapce/floem/pull/780), and `DirectTransition` moves a value of the app's own [#919](https://github.com/lapce/floem/pull/919).
- New views: `Canvas` [#785](https://github.com/lapce/floem/pull/785), `Resizable` [#793](https://github.com/lapce/floem/pull/793), `NavigationStack` [#1042](https://github.com/lapce/floem/pull/1042), and a slider with a range and steps [#844](https://github.com/lapce/floem/pull/844) [#875](https://github.com/lapce/floem/pull/875).
- `ToggleButton`, `Checkbox` and `TextInput` can be styled further [#727](https://github.com/lapce/floem/pull/727) [#728](https://github.com/lapce/floem/pull/728), and `TextInput` tells of the Enter key [#819](https://github.com/lapce/floem/pull/819).
- **`TextInput` undoes and redoes**, and has the keys of each system and a caret that a finger's tap places. `on_change` and `on_enter` give the text, and an app can refuse or change what is typed [#1413](https://github.com/lapce/floem/pull/1413).
- **`TextArea`**, a text of several lines that is edited, such as a message. It wraps, grows with its text and then scrolls [#1414](https://github.com/lapce/floem/pull/1414). See [Text inputs](docs/upgrading-to-0.3.md#text-inputs).
- `TextInput` and `TextArea` have a `handle()`, by which a menu or a button cuts, copies, pastes, selects all, undoes and redoes [#1427](https://github.com/lapce/floem/pull/1427).
- `Scroll` can keep an area in view, and tells when its content changes size [#1000](https://github.com/lapce/floem/pull/1000). `VirtualStack` measures its items and scrolls to one [#760](https://github.com/lapce/floem/pull/760) [#1329](https://github.com/lapce/floem/pull/1329) [#1330](https://github.com/lapce/floem/pull/1330).
- **Scrolling as in a browser.** A mouse wheel glides to where a notch takes it, and rests there within a fifth of a second of the last one [#1358](https://github.com/lapce/floem/pull/1358). A swipe stays with the view it began over, and on its axis. On Wayland the content goes on after a swipe on a touchpad, as on macOS [#1359](https://github.com/lapce/floem/pull/1359). The wheel's event says what scrolls and where in a gesture it is, and `EventCx::pass_to` hands an event to another view [#1357](https://github.com/lapce/floem/pull/1357).
- **Fingers and pens.** A finger or a pen on the window is a pointer of its own, with the events that the mouse has [#1403](https://github.com/lapce/floem/pull/1403) [#1409](https://github.com/lapce/floem/pull/1409).
- A window paints at whole frames of its screen [#1355](https://github.com/lapce/floem/pull/1355), on macOS 14 and later at the display's own [#1356](https://github.com/lapce/floem/pull/1356), and on Windows at the screen's exact rate, also while a title bar is held [#1361](https://github.com/lapce/floem/pull/1361). Transitions, animations and `Timer::next_frame` read one time in a frame, `ViewId::now`.
- `Overlay`, and `Clip` with rounded corners [#884](https://github.com/lapce/floem/pull/884).
- `L10n` and the feature `localization` translate an app's text with Fluent [#948](https://github.com/lapce/floem/pull/948) [#950](https://github.com/lapce/floem/pull/950).
- `ChannelSignal`, `StreamSignal`, `FutureSignal` and `Resource` bring channels, streams and futures into signals, on the event loop, on a thread or on tokio [#881](https://github.com/lapce/floem/pull/881) [#882](https://github.com/lapce/floem/pull/882) [#964](https://github.com/lapce/floem/pull/964). A `ChannelSignal` lets go of its receiver with the scope it was made in, and a send then fails [#1373](https://github.com/lapce/floem/pull/1373). `ArcRwSignal` can be written from any thread [#864](https://github.com/lapce/floem/pull/864) [#985](https://github.com/lapce/floem/pull/985).
- `RwSignal::write` changes a value in place [#716](https://github.com/lapce/floem/pull/716), `DerivedRwSignal` is a part of a signal to read and write [#697](https://github.com/lapce/floem/pull/697), `Context` gives a value to the views below [#996](https://github.com/lapce/floem/pull/996), `RcRwSignal` lives as long as its clones [#1214](https://github.com/lapce/floem/pull/1214), and `Emitter` hands on every value, where a signal keeps the last [#1250](https://github.com/lapce/floem/pull/1250).
- In debug builds a use of a disposed signal names the line that made it [#1204](https://github.com/lapce/floem/pull/1204). The environment can ask for counts of effects, memos and writes [#1252](https://github.com/lapce/floem/pull/1252) [#1258](https://github.com/lapce/floem/pull/1258) [#1263](https://github.com/lapce/floem/pull/1263).
- The renderer Skia, by the feature `skia` [#1044](https://github.com/lapce/floem/pull/1044) [#1118](https://github.com/lapce/floem/pull/1118). Layers with blending and transparency [#790](https://github.com/lapce/floem/pull/790), which vger does not have: it draws what is in one straight into the window, without its blend, transparency and clip. A view can draw with `wgpu` by itself [#794](https://github.com/lapce/floem/pull/794) [#838](https://github.com/lapce/floem/pull/838).
- On Windows a window's corners, backdrop, border and place in the taskbar [#906](https://github.com/lapce/floem/pull/906) [#992](https://github.com/lapce/floem/pull/992), and window menus [#877](https://github.com/lapce/floem/pull/877). An icon from an app's own resources [#745](https://github.com/lapce/floem/pull/745). On macOS more of a window's looks, and its buttons where `traffic_lights_offset` puts them [#874](https://github.com/lapce/floem/pull/874). `min_size` and `max_size` for a window [#718](https://github.com/lapce/floem/pull/718).
- Pinch gestures [#707](https://github.com/lapce/floem/pull/707), and events for a window's scale [#862](https://github.com/lapce/floem/pull/862).
- An app hears when it is opened again from the dock [#876](https://github.com/lapce/floem/pull/876).
- `Style::map` and helpers for sides and pairs of a style [#800](https://github.com/lapce/floem/pull/800) [#865](https://github.com/lapce/floem/pull/865) [#975](https://github.com/lapce/floem/pull/975), more ways to load an image [#711](https://github.com/lapce/floem/pull/711), and `Editor::try_doc` for an editor whose document may be gone [#1048](https://github.com/lapce/floem/pull/1048).
- `flex_grow`, `flex_shrink`, `aspect_ratio` and `opacity` take any plain number: `1`, `1.0` or an `f32`, and `border` takes points too [#1354](https://github.com/lapce/floem/pull/1354).
- `RwSignal` has a `Default` [#868](https://github.com/lapce/floem/pull/868), and `Renderer` a `draw_text_with_layout` [#720](https://github.com/lapce/floem/pull/720).
- One of the editor's cursors can be taken away by itself [#936](https://github.com/lapce/floem/pull/936). `KeypressMap::handle_keypress` makes an app's own shortcuts for the editor [#1049](https://github.com/lapce/floem/pull/1049). `on_update` hears every change of its text [#1308](https://github.com/lapce/floem/pull/1308).

### Changes
- The effects of a handler's writes run once, when the handler returns [#1227](https://github.com/lapce/floem/pull/1227), no effect runs inside another [#1211](https://github.com/lapce/floem/pull/1211), and a memo computes when something reads it [#1210](https://github.com/lapce/floem/pull/1210) [#1264](https://github.com/lapce/floem/pull/1264).
- A line break inside a text that is pasted into a `TextInput` or set in it is a space [#1413](https://github.com/lapce/floem/pull/1413).
- `TextInput` follows `line_height`, and leaves Escape, and Enter where nothing listens for it, to the views around it [#1427](https://github.com/lapce/floem/pull/1427). See [Text inputs](docs/upgrading-to-0.3.md#text-inputs-1).
- Up and Down in a `TextInput` with a selection put the caret at its start and its end. The key goes on to the views around the input, as before [#1434](https://github.com/lapce/floem/pull/1434).
- A right click in a `TextInput` puts the caret there, unless it is on what is selected [#1427](https://github.com/lapce/floem/pull/1427).
- A click's count goes on past 4, up to 255, and every button has one [#1267](https://github.com/lapce/floem/pull/1267) [#1348](https://github.com/lapce/floem/pull/1348).
- The views are laid out and painted once for all the keys and moves that come together, and each of them still meets what the one before it did [#1418](https://github.com/lapce/floem/pull/1418). See [Events](docs/upgrading-to-0.3.md#events).
- A key that the focused view does not use goes to the views around it [#1037](https://github.com/lapce/floem/pull/1037).
- A view that listens to a resize, a move or its removal more than once hears each time in every listener [#955](https://github.com/lapce/floem/pull/955).
- `FocusLost` comes before `FocusGained`, and a view that keeps the focus hears neither [#932](https://github.com/lapce/floem/pull/932) [#1426](https://github.com/lapce/floem/pull/1426). See [Events](docs/upgrading-to-0.3.md#events).
- `cx.prevent_default()` in a `PointerDown` handler leaves the focus where it is, for a button that acts on what has it. Without that the focus moves once the press has been told, as in 0.2 [#1432](https://github.com/lapce/floem/pull/1432).
- Focus moves to a view around it when the focused view is hidden or removed [#1272](https://github.com/lapce/floem/pull/1272).
- `Application::quit` closes the windows first, and `WillTerminate` comes on every platform [#1239](https://github.com/lapce/floem/pull/1239) [#1320](https://github.com/lapce/floem/pull/1320).
- Text with no font family is drawn in the platform's own font [#1186](https://github.com/lapce/floem/pull/1186).
- A `text_overflow` holds for the labels inside a view too, not only for a label it is set on [#1040](https://github.com/lapce/floem/pull/1040).
- Bold text in a font that has no bold is drawn thicker, as in Chrome. The Skia and Vello renderers draw it at the font's own weight [#1380](https://github.com/lapce/floem/pull/1380).
- On macOS text is as thick as macOS draws its own, which goes by its size and color. It had one amount for all. `WindowConfig::font_embolden` still takes such an amount, now in logical pixels and grown to the left as to the right, and `FontEmbolden::Platform` is the default. The Skia renderer asks macOS for the same [#1382](https://github.com/lapce/floem/pull/1382).
- `ease_in` and the other curves are CSS's [#1155](https://github.com/lapce/floem/pull/1155).
- An `active` style holds until the button is let go, also when the pointer leaves the view [#954](https://github.com/lapce/floem/pull/954).
- A notch of the wheel goes 120 pixels on Linux and 100 on Windows, where the user's setting counts, and a line on macOS 40. It was 60 pixels everywhere. Shift turns a wheel sideways on every system [#1357](https://github.com/lapce/floem/pull/1357).
- At the end of an inner scroll view the wheel moves the outer one with the next gesture, not in the same one [#1359](https://github.com/lapce/floem/pull/1359).
- `z_index` orders a view among its siblings, for events as for painting. It used to lift the view over the whole window, in painting alone [#997](https://github.com/lapce/floem/pull/997) [#1003](https://github.com/lapce/floem/pull/1003).
- The Tab key passes over the views in a disabled view [#766](https://github.com/lapce/floem/pull/766).
- A `popout_menu` opens when the button is let go [#863](https://github.com/lapce/floem/pull/863).
- A GPU with low limits is used within them [#1023](https://github.com/lapce/floem/pull/1023).
- Linux needs no GTK.
- All of floem's crates but `floem-vger` have one version [#1316](https://github.com/lapce/floem/pull/1316).
- `crossbeam` is a feature, off by default [#775](https://github.com/lapce/floem/pull/775), and `serde` is on by default [#713](https://github.com/lapce/floem/pull/713).

### Performance
- A view's style is computed again only for what changed, and views with the same style share it [#829](https://github.com/lapce/floem/pull/829) [#1005](https://github.com/lapce/floem/pull/1005) [#1012](https://github.com/lapce/floem/pull/1012) [#1041](https://github.com/lapce/floem/pull/1041) [#1063](https://github.com/lapce/floem/pull/1063) [#1130](https://github.com/lapce/floem/pull/1130).
- The editor keeps the layouts of the text it paints [4390ffd5](https://github.com/lapce/floem/commit/4390ffd5), and painting on the CPU is faster [#1043](https://github.com/lapce/floem/pull/1043).
- Editor: a letter in a long file with wrapped lines costs no more than in a short one [#1394](https://github.com/lapce/floem/pull/1394).
- A `Tab` computes the styles of the tab it shows, and not of the hidden ones [#895](https://github.com/lapce/floem/pull/895).
- Editor: `rope_diff` takes at most 16 MB beside its texts. It took 1.6 GB for 20,000 changed lines on each side [#1392](https://github.com/lapce/floem/pull/1392).
- Editor: whether a buffer is as it was saved is known at once. It took longer with each edit since the last save [#1404](https://github.com/lapce/floem/pull/1404).
- Editor: `WordCursor::find_enclosing_pair` takes no longer with brackets inside brackets, and `find_enclosing_pair_within` looks no further than a limit [#1402](https://github.com/lapce/floem/pull/1402).
- Vello draws faster [#921](https://github.com/lapce/floem/pull/921), and a cursor key in a very long wrapped line of the editor is fast [#1321](https://github.com/lapce/floem/pull/1321).

### Bug Fixes
- Views that change their size in each layout, hand the focus to each other or fire an event again as they hear it no longer hold the window for ever. The log names them [#1433](https://github.com/lapce/floem/pull/1433).
- A request for the focus by a view that cannot have it leaves the focus where it is. It used to take it away [#1433](https://github.com/lapce/floem/pull/1433).
- A button that a key holds down is let go when the window loses the keyboard [#1433](https://github.com/lapce/floem/pull/1433).
- After a move of the focus by Tab, a view that Tab passes over still gets the focus when the app asks for it. Nothing had it then [#1427](https://github.com/lapce/floem/pull/1427).
- Editor: a jump to lines that were not shown yet, in wrapped text, leaves the caret in view, and the caret at the end of the widest line is whole [#1435](https://github.com/lapce/floem/pull/1435).
- Editor: `cursor_surrounding_lines` is held to what the view has room for. In a low one the caret was left below the view [#1438](https://github.com/lapce/floem/pull/1438).
- Editor: a click on phantom text goes to its nearer end, and the caret in a blank line with phantom line breaks alone stays in that line [#1435](https://github.com/lapce/floem/pull/1435).
- A `TextEditor` that is taken out leaves no effects behind [#1435](https://github.com/lapce/floem/pull/1435).
- Editor: moving, copying and pasting whole lines keeps every line a line, and edits on empty lines, at line ends and beside wide characters no longer panic [#1314](https://github.com/lapce/floem/pull/1314).
- Editor: a right click keeps the selection under it, and only the first button of the mouse selects. Only that one starts a drag, moves a slider or a `Resizable`, and sends `Click` and `DoubleClick` [#1406](https://github.com/lapce/floem/pull/1406).
- A menu that an app opens on a press ends that press, and the capture of the pointer with it. On macOS the view that opened it heard the next click on another view [#1415](https://github.com/lapce/floem/pull/1415).
- Editor: every editor on a document moves its cursors with the text [#1308](https://github.com/lapce/floem/pull/1308).
- Editor: a cursor does not get stuck at the end of a wrapped line [#894](https://github.com/lapce/floem/pull/894) [#901](https://github.com/lapce/floem/pull/901) [#911](https://github.com/lapce/floem/pull/911) [#912](https://github.com/lapce/floem/pull/912).
- A caret in wrapped text is in the row of its letter, also with a line height below the font's own and where the direction changes from one row to the next [#1407](https://github.com/lapce/floem/pull/1407).
- In a `TextInput` a double click selects the whole word, a space takes the place of a selection and nothing more, the caret stands in text that is centred or at the end, and a press near the edge selects no letter [#1413](https://github.com/lapce/floem/pull/1413).
- Editor: cursors do not overlap [#913](https://github.com/lapce/floem/pull/913).
- Editor: `\r\n` for a new line on Windows [#721](https://github.com/lapce/floem/pull/721).
- Editor: an edit that adds many lines to wrapped text no longer panics [#1394](https://github.com/lapce/floem/pull/1394).
- Editor: below a wrapped line that begins above the view, a wrapped line shows all its rows, and not the first alone [#1394](https://github.com/lapce/floem/pull/1394).
- Editor: in wrapped text, a cursor key, Home and End go by rows also at a line that has no layout yet, such as one above the view [#1420](https://github.com/lapce/floem/pull/1420).
- Editor: a click at the end of a wrapped line puts the cursor on that line [#897](https://github.com/lapce/floem/pull/897).
- Editor: `Buffer::reload` leaves alone the lines that did not change, so cursors and selections stay where they are. `line_delta` gives such a delta between any two texts [#1392](https://github.com/lapce/floem/pull/1392).
- Editor: the undo of an edit that was not made at the cursor, such as a format, puts it at the nearest change, and not at the end of the text [#1392](https://github.com/lapce/floem/pull/1392).
- Editor: a selection shows on empty lines [#708](https://github.com/lapce/floem/pull/708) [#892](https://github.com/lapce/floem/pull/892).
- Editor: a wrapped line above the view that gets its layout no longer has other lines painted than the editor is scrolled to [#1397](https://github.com/lapce/floem/pull/1397).
- Editor: an editor without the focus neither blinks nor takes text from an input method [#738](https://github.com/lapce/floem/pull/738) [#807](https://github.com/lapce/floem/pull/807) [#896](https://github.com/lapce/floem/pull/896).
- Editor: the current line's color stays out of the gutter [#891](https://github.com/lapce/floem/pull/891).
- Editor: a backtick is closed as a quote is [#723](https://github.com/lapce/floem/pull/723).
- Editor: each selection stays on its text when a bracket or a quote is typed around several, and typing on no longer replaces other text or panics [#1416](https://github.com/lapce/floem/pull/1416).
- Editor: a letter typed over selections that touch leaves a caret at each, and a closing bracket typed over a selection takes its place. An undo of several letters that came at once, as from an input method, puts the cursor back [#1431](https://github.com/lapce/floem/pull/1431).
- Editor: `InsertsValueIter` gives two inserts at one place, as an undo has them, the same `old_offset` [#1395](https://github.com/lapce/floem/pull/1395).
- Editor: a rope tells the right deletions and inserts of a delta that replaces text or inserts twice at one place, in `iter_deletions` and `iter_inserts`, and the right letter's end in `at_or_next_codepoint_boundary` [#1399](https://github.com/lapce/floem/pull/1399).
- Editor: it fills the room it is given when that grows [#893](https://github.com/lapce/floem/pull/893).
- Editor: taking a selection away no longer panics [#890](https://github.com/lapce/floem/pull/890).
- Editor: the commands to the next unmatched bracket go to the bracket, and not behind it [#1397](https://github.com/lapce/floem/pull/1397).
- Editor: `WordCursor::find_enclosing_pair` finds a pair that holds a bracket with no partner before the cursor [#1402](https://github.com/lapce/floem/pull/1402).
- Files that are dragged over the window leave a view that moves away or hides under them at once, and enter the one that comes there. They did at their next move [#1436](https://github.com/lapce/floem/pull/1436).
- The wheel, turned right after a click on a row that was cut off, scrolls. The list went back to the row [#1436](https://github.com/lapce/floem/pull/1436).
- Editor: the line under what an input method composes has the theme's text color. It was white on every theme [#1434](https://github.com/lapce/floem/pull/1434).
- An input method's window stays at the caret when the window's scale changes [#1434](https://github.com/lapce/floem/pull/1434).
- A press on a label's padding finds the right place in its text [#768](https://github.com/lapce/floem/pull/768).
- Text input: selecting with the keys and the pointer [#823](https://github.com/lapce/floem/pull/823) [#915](https://github.com/lapce/floem/pull/915), a paste of several lines [#924](https://github.com/lapce/floem/pull/924), a caret that stays where it was put [#922](https://github.com/lapce/floem/pull/922) [#930](https://github.com/lapce/floem/pull/930) [#931](https://github.com/lapce/floem/pull/931), shortcuts with caps lock on [#923](https://github.com/lapce/floem/pull/923), and a placeholder in its own style [#902](https://github.com/lapce/floem/pull/902).
- A view does not get an event meant for the view over it, or for the scroll bar over it [#885](https://github.com/lapce/floem/pull/885) [#997](https://github.com/lapce/floem/pull/997).
- An open dropdown stays inside its window and scrolls when it is long [#900](https://github.com/lapce/floem/pull/900) [#1346](https://github.com/lapce/floem/pull/1346).
- Selected text is drawn over its highlight, as in the editor [#1305](https://github.com/lapce/floem/pull/1305).
- A checkbox shows a change of its signal [#770](https://github.com/lapce/floem/pull/770), and a click on the current item of an open dropdown takes it [#1330](https://github.com/lapce/floem/pull/1330).
- `5.minutes()` is 5 minutes, and was 5 seconds [#993](https://github.com/lapce/floem/pull/993).
- An effect goes on hearing its signals after another effect ran inside it [#1202](https://github.com/lapce/floem/pull/1202).
- An updater runs again for what its first closure reads, and not for what its second one does [#1377](https://github.com/lapce/floem/pull/1377).
- Styles are applied in the right order [#795](https://github.com/lapce/floem/pull/795), and a tab does not take the style of the tab before it [#706](https://github.com/lapce/floem/pull/706).
- A virtual stack with a padding shows every item there is room for [#1329](https://github.com/lapce/floem/pull/1329).
- The wheel works in a window that opened under a resting pointer. It did nothing there until the pointer moved [#1360](https://github.com/lapce/floem/pull/1360).
- A scroll view in a tab keeps its place when another tab was shown [#722](https://github.com/lapce/floem/pull/722).
- A removed view's cleanup runs before its signals go [#1225](https://github.com/lapce/floem/pull/1225), also when its window closes [#1213](https://github.com/lapce/floem/pull/1213) or when it goes before it was attached [#1370](https://github.com/lapce/floem/pull/1370), and a message still on its way to it does no harm [#1306](https://github.com/lapce/floem/pull/1306).
- With several windows, what a view asks of its window reaches that window [#1317](https://github.com/lapce/floem/pull/1317). `Window::move_by` and `set_outer_bounds` do what they say [#1315](https://github.com/lapce/floem/pull/1315).
- A context menu on Linux opens its submenus [#735](https://github.com/lapce/floem/pull/735). Letting go of the button that opened it chooses no item [#1415](https://github.com/lapce/floem/pull/1415). When it closes, the focus is back where it was [#1430](https://github.com/lapce/floem/pull/1430).
- What is asked of the app before it is made comes through once it runs: a theme, a window, a timer [#1452](https://github.com/lapce/floem/pull/1452).
- A timer that is cancelled does not run, and a debounced action is not lost [#1322](https://github.com/lapce/floem/pull/1322).
- An image, a gradient and a stroke are drawn as given: curves [#834](https://github.com/lapce/floem/pull/834) [#839](https://github.com/lapce/floem/pull/839), clipped and transformed text [#842](https://github.com/lapce/floem/pull/842), svgs at their size and in their color [#740](https://github.com/lapce/floem/pull/740) [#797](https://github.com/lapce/floem/pull/797) [#886](https://github.com/lapce/floem/pull/886) [#1208](https://github.com/lapce/floem/pull/1208), a dropdown's arrow on Vello [#831](https://github.com/lapce/floem/pull/831), glyphs with ligatures [#939](https://github.com/lapce/floem/pull/939) and right-to-left text [#922](https://github.com/lapce/floem/pull/922).
- The edge of a box, a border or a line on a whole pixel is sharp on the GPU, and two boxes that touch show no line of what is behind them [#1384](https://github.com/lapce/floem/pull/1384).
- In text of two directions a selection covers no letters but the selected ones, and a click on the right half of a tab goes behind it [#1412](https://github.com/lapce/floem/pull/1412).
- An animation's delay and reverse, and the values outside its keyframes [#781](https://github.com/lapce/floem/pull/781) [#1152](https://github.com/lapce/floem/pull/1152).
- A closed or late window no longer ends the app with a panic [#887](https://github.com/lapce/floem/pull/887) [#1296](https://github.com/lapce/floem/pull/1296), and a lost surface on Wayland is made again [#1074](https://github.com/lapce/floem/pull/1074).
- A window does not flash white when it opens [#702](https://github.com/lapce/floem/pull/702).
- A border alike on all sides fills the corners of a square box. They were rounded off. With vger a border on some sides of a round box follows its corners [#1437](https://github.com/lapce/floem/pull/1437).
- vger draws a box that is rotated as it is, and cuts it off by the box around a rotated clip. It drew it upright, as it still does text, images and svgs [#1437](https://github.com/lapce/floem/pull/1437).
- The tiny-skia renderer draws text as see-through as its color. It drew it solid [#1441](https://github.com/lapce/floem/pull/1441).
- vger draws a linear gradient from where the shape is, at its scale. It counted from the corner of the window in pixels of the screen [#1446](https://github.com/lapce/floem/pull/1446).
- vger fills each part of a path, and by the nonzero rule. It took a path of several parts for one, and left out what a path went around twice. See [Layout and styles](docs/upgrading-to-0.3.md#layout-and-styles) [#1437](https://github.com/lapce/floem/pull/1437).
- `AppEvent::WillTerminate` comes on macOS when the system asks the app to quit, as from the Dock or at a logout. An app that keeps its state then lost that of every window but the last [#1450](https://github.com/lapce/floem/pull/1450).
- A window with `transparent(true)` shows what is behind it, with vger and vello, where the system can. It was black on macOS [#1437](https://github.com/lapce/floem/pull/1437).
- A screenshot has the right colors where something is half transparent and nothing is behind it, with vger and vello [#1437](https://github.com/lapce/floem/pull/1437).

### Internal Changes
- The style engine is the crate `floem_style` [#1108](https://github.com/lapce/floem/pull/1108) [#1110](https://github.com/lapce/floem/pull/1110) [#1111](https://github.com/lapce/floem/pull/1111) [#1112](https://github.com/lapce/floem/pull/1112) [#1113](https://github.com/lapce/floem/pull/1113), floem's crates are under `crates/` [#1116](https://github.com/lapce/floem/pull/1116) [#1119](https://github.com/lapce/floem/pull/1119), and the understory crates are floem's own copies [#1125](https://github.com/lapce/floem/pull/1125) [#1146](https://github.com/lapce/floem/pull/1146).
- The renderer vger is now in this repository, as the crate `floem-vger` 0.4.0. It has a version of its own [#1316](https://github.com/lapce/floem/pull/1316).
- Views' boxes are in a tree of their own, which places, clips and finds them [#752](https://github.com/lapce/floem/pull/752) [#1033](https://github.com/lapce/floem/pull/1033) [#1121](https://github.com/lapce/floem/pull/1121) [#1122](https://github.com/lapce/floem/pull/1122) [#1124](https://github.com/lapce/floem/pull/1124).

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
