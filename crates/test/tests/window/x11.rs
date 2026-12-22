//! What an app's windows tell an X11 desktop, read from the X server.

use floem::prelude::*;
use floem::window::{WindowConfig, new_window};
use floem::{Application, action::inspect};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, Window};
use x11rb::rust_connection::RustConnection;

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
