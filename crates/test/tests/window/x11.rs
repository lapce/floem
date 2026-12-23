//! What an app's windows tell an X11 desktop, read from the X server.

use std::sync::Mutex;

use floem::kurbo::{Point, Rect, Vec2};
use floem::prelude::*;
use floem::window::{WindowConfig, WindowId, WindowIdExt, new_window};
use floem::{
    Application,
    action::{inspect, set_window_delta},
};
use floem_test::accesskit::Role;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, Window};
use x11rb::rust_connection::RustConnection;

use crate::driver::App;

pub const FIRST: &str = "floem x11 first";
pub const SECOND: &str = "floem x11 second";
pub const INSPECTOR: &str = "Floem Inspector";

type Env = &'static [(&'static str, Option<&'static str>)];

/// Makes the app choose X11, and has it started by hand.
pub const ONLY: Env = &[
    ("WAYLAND_DISPLAY", None),
    ("WAYLAND_SOCKET", None),
    ("RESOURCE_NAME", None),
    ("DESKTOP_STARTUP_ID", None),
];

/// [`ONLY`], but started by a launcher.
pub const LAUNCHED: Env = &[
    ("WAYLAND_DISPLAY", None),
    ("WAYLAND_SOCKET", None),
    ("RESOURCE_NAME", None),
    ("DESKTOP_STARTUP_ID", Some("launch-1")),
];

/// [`ONLY`], on a screen of scale 1.
pub const AT_SCALE_1: Env = &[
    ("WAYLAND_DISPLAY", None),
    ("WAYLAND_SOCKET", None),
    ("WINIT_X11_SCALE_FACTOR", Some("1")),
];

/// [`ONLY`], on a screen of scale 2.
pub const AT_SCALE_2: Env = &[
    ("WAYLAND_DISPLAY", None),
    ("WAYLAND_SOCKET", None),
    ("WINIT_X11_SCALE_FACTOR", Some("2")),
];

/// The first window opens the second, which has an app id of its own, and the inspector's.
pub fn opens_a_named_window(app: Application) -> Application {
    app.window(
        |_| {
            let config = WindowConfig::default().title(SECOND);
            new_window(|_| Empty::new(), Some(config.app_id("org.example.Tool")));
            inspect();
            Empty::new()
        },
        Some(WindowConfig::default().title(FIRST)),
    )
}

/// Two windows given before the app runs.
pub fn given_two_windows(app: Application) -> Application {
    let titled = |title| Some(WindowConfig::default().title(title));
    app.window(|_| Empty::new(), titled(FIRST))
        .window(|_| Empty::new(), titled(SECOND))
}

pub const PLACED: Rect = Rect::new(120.0, 80.0, 420.0, 280.0);
pub const OUTER: Rect = Rect::new(200.0, 150.0, 550.0, 400.0);
pub const INNER: Rect = Rect::new(50.0, 60.0, 350.0, 280.0);

pub const DELTA: Vec2 = Vec2::new(10.0, 5.0);

/// What the app says of where its window is: the frame, the content, and both again from the
/// window's `ScreenLayout`.
static SAID: Mutex<Option<[Rect; 4]>> = Mutex::new(None);

/// A window at [`PLACED`] whose buttons move it by [`DELTA`], by that twice at once, to [`OUTER`]
/// and to [`INNER`].
pub fn moves_its_window(app: Application) -> Application {
    fn say(id: WindowId) {
        let said = (|| {
            let layout = id.screen_layout()?;
            let frame = id.bounds_on_screen_including_frame()?;
            let content = id.bounds_of_content_on_screen()?;
            assert_eq!(id.position_on_screen_including_frame()?, frame.origin());
            assert_eq!(id.position_of_content_on_screen()?, content.origin());
            let from_layout = layout.screen_location_from_view(Some(Point::new(7.0, 9.0)), None);
            assert_eq!(from_layout, content.origin() + (7.0, 9.0));
            Some([
                frame,
                content,
                layout.window_bounds,
                layout.window_content_bounds,
            ])
        })();
        *SAID.lock().unwrap() = said;
    }
    app.window(
        |id| {
            Stack::horizontal().children((
                Button::new().children("say").action(move || say(id)),
                Button::new()
                    .children("by")
                    .action(|| set_window_delta(DELTA)),
                Button::new().children("twice").action(|| {
                    set_window_delta(DELTA);
                    set_window_delta(DELTA);
                }),
                Button::new()
                    .children("outer")
                    .action(move || id.set_window_outer_bounds(OUTER)),
                Button::new()
                    .children("inner")
                    .action(move || id.set_window_inner_bounds(INNER)),
            ))
        },
        Some(
            WindowConfig::default()
                .title(FIRST)
                .position(PLACED.origin())
                .size(PLACED.size()),
        ),
    )
}

/// The window's content is at `place`, by the X server and by the app. With no window manager the
/// frame is the content.
pub fn is_at(app: &App, scale: f64, place: Rect) {
    app.until("the window is there", || {
        place_of(FIRST) == place.scale_from_origin(scale)
    });
    app.until("the app has heard", || {
        app.act(Role::Button, "say");
        SAID.lock()
            .unwrap()
            .is_some_and(|said| said[1].size() == place.size())
    });
    assert_eq!(*SAID.lock().unwrap(), Some([place; 4]));
}

/// Where the content of the window with `title` is on the screen, in physical pixels.
#[track_caller]
fn place_of(title: &str) -> Rect {
    let (server, window) = find(title);
    let size = server.get_geometry(window).unwrap().reply().unwrap();
    let at = server.translate_coordinates(window, size.root, 0, 0);
    let at = at.unwrap().reply().unwrap();
    let origin = Point::new(at.dst_x.into(), at.dst_y.into());
    Rect::from_origin_size(origin, (size.width.into(), size.height.into()))
}

/// Both parts of a `WM_CLASS`.
pub fn named(name: &str) -> String {
    format!("{name}\0{name}\0")
}

#[track_caller]
pub fn class_of(title: &str) -> String {
    let (server, window) = find(title);
    property(&server, window, AtomEnum::WM_CLASS.into()).expect("the window has a class")
}

#[track_caller]
pub fn startup_id_of(title: &str) -> Option<String> {
    let (server, window) = find(title);
    let atom = server.intern_atom(false, b"_NET_STARTUP_ID").unwrap();
    property(&server, window, atom.reply().unwrap().atom)
}

/// The window with `title`, wherever a window manager has put it.
#[track_caller]
fn find(title: &str) -> (RustConnection, Window) {
    let (server, screen) = x11rb::connect(None).expect("an X server");
    let mut windows = vec![server.setup().roots[screen].root];
    while let Some(window) = windows.pop() {
        if property(&server, window, AtomEnum::WM_NAME.into()).as_deref() == Some(title) {
            return (server, window);
        }
        // A window can go while they are walked.
        if let Ok(tree) = server.query_tree(window).unwrap().reply() {
            windows.extend(tree.children);
        }
    }
    panic!("no window has the title {title:?}");
}

fn property(server: &RustConnection, window: Window, name: u32) -> Option<String> {
    let reply = server
        .get_property(false, window, name, AtomEnum::ANY, 0, 1024)
        .unwrap()
        .reply()
        .ok()?;
    (reply.type_ != 0).then(|| String::from_utf8(reply.value).unwrap())
}
