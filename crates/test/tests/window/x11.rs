//! What an app's windows tell an X11 desktop, read from the X server.

use std::sync::{Mutex, OnceLock};

use floem::kurbo::{Point, Rect, Vec2};
use floem::prelude::*;
use floem::window::{WindowConfig, WindowId};
use floem_test::accesskit::Role;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ChangeWindowAttributesAux,
    ConfigureWindowAux, ConnectionExt, CreateWindowAux, EventMask, ImageFormat,
    MOTION_NOTIFY_EVENT, StackMode, Window as XWindow, WindowClass,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT};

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
    app.open_window(
        |_| {
            let config = WindowConfig::default().title(SECOND);
            Window::open(|_| Empty::new(), Some(config.app_id("org.example.Tool")));
            Window::current().open_inspector();
            Empty::new()
        },
        Some(WindowConfig::default().title(FIRST)),
    )
}

/// Two windows given before the app runs.
pub fn given_two_windows(app: Application) -> Application {
    let titled = |title| Some(WindowConfig::default().title(title));
    app.open_window(|_| Empty::new(), titled(FIRST))
        .open_window(|_| Empty::new(), titled(SECOND))
}

/// The first window opens the second, which hides itself while its view is built, and shows it.
pub fn opens_a_hidden_window(app: Application) -> Application {
    static HIDDEN: OnceLock<WindowId> = OnceLock::new();
    app.open_window(
        |_| {
            let open = || {
                let hidden = |window: Window| {
                    window.set_visible(false);
                    HIDDEN.set(window.id().unwrap()).expect("one second window");
                    Empty::new()
                };
                Window::open(hidden, WindowConfig::default().title(SECOND));
            };
            let show = || Window::from(*HIDDEN.get().unwrap()).set_visible(true);
            Stack::horizontal().children((
                Button::new().children("open").on_click(move |_| open()),
                Button::new().children("show").on_click(move |_| show()),
            ))
        },
        Some(WindowConfig::default().title(FIRST)),
    )
}

/// The windows with a title that come up on the screen from now on, in order.
pub struct ComesUp {
    server: RustConnection,
}

impl ComesUp {
    pub fn watch() -> Self {
        let (server, screen) = x11rb::connect(None).expect("an X server");
        let root = server.setup().roots[screen].root;
        let events = ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY);
        let asked = server.change_window_attributes(root, &events).unwrap();
        asked.check().expect("the root's events");
        Self { server }
    }

    /// Whether the window with `title`, or the frame a window manager put it in, came up since
    /// the last call.
    pub fn has(&self, title: &str) -> bool {
        // The server sends the events there were before it answers.
        self.server.get_input_focus().unwrap().reply().unwrap();
        let mut came = false;
        while let Some(event) = self.server.poll_for_event().unwrap() {
            if let Event::MapNotify(event) = event {
                came |= find_under(&self.server, event.window, title).is_some();
            }
        }
        came
    }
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
    fn say(window: Window) {
        let said = (|| {
            let layout = window.screen_layout()?;
            let frame = window.outer_bounds()?;
            let content = window.inner_bounds()?;
            assert_eq!(window.outer_position()?, frame.origin());
            assert_eq!(window.inner_position()?, content.origin());
            let from_layout = layout.screen_location_from_view(Some(Point::new(7.0, 9.0)), None);
            assert_eq!(from_layout, content.origin() + (7.0, 9.0));
            assert_eq!(window.monitor_bounds()?, layout.monitor_bounds);
            Some([
                frame,
                content,
                layout.window_bounds,
                layout.window_content_bounds,
            ])
        })();
        *SAID.lock().unwrap() = said;
    }
    app.open_window(
        |id| {
            Stack::horizontal().children((
                Button::new().children("say").on_click(move |_| say(id)),
                Button::new()
                    .children("by")
                    .on_click(|_| Window::current().move_by(DELTA)),
                Button::new().children("twice").on_click(|_| {
                    Window::current().move_by(DELTA);
                    Window::current().move_by(DELTA);
                }),
                Button::new()
                    .children("outer")
                    .on_click(move |_| id.set_outer_bounds(OUTER)),
                Button::new()
                    .children("inner")
                    .on_click(move |_| id.set_inner_bounds(INNER)),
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

/// Moves the first window to `at` from outside the app.
pub fn move_as_a_user_does(at: Point, scale: f64) {
    let (server, window) = find(FIRST);
    let (x, y) = ((at.x * scale) as i32, (at.y * scale) as i32);
    let to = ConfigureWindowAux::new().x(x).y(y);
    let asked = server.configure_window(window, &to).unwrap();
    asked.check().expect("the window moves");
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
fn find(title: &str) -> (RustConnection, XWindow) {
    let (server, screen) = x11rb::connect(None).expect("an X server");
    let root = server.setup().roots[screen].root;
    let window = find_under(&server, root, title);
    let window = window.unwrap_or_else(|| panic!("no window has the title {title:?}"));
    (server, window)
}

fn find_under(server: &RustConnection, window: XWindow, title: &str) -> Option<XWindow> {
    let mut windows = vec![window];
    while let Some(window) = windows.pop() {
        if property(server, window, AtomEnum::WM_NAME.into()).as_deref() == Some(title) {
            return Some(window);
        }
        // A window can go while they are walked.
        if let Ok(tree) = server.query_tree(window).unwrap().reply() {
            windows.extend(tree.children);
        }
    }
    None
}

fn property(server: &RustConnection, window: XWindow, name: u32) -> Option<String> {
    let reply = server
        .get_property(false, window, name, AtomEnum::ANY, 0, 1024)
        .unwrap()
        .reply()
        .ok()?;
    (reply.type_ != 0).then(|| String::from_utf8(reply.value).unwrap())
}

/// A pixel of the screen that a window shows.
pub struct Spot {
    server: RustConnection,
    root: XWindow,
    at: (i16, i16),
}

/// A blue window over a [`Spot`], until it drops.
pub struct Cover<'a> {
    server: &'a RustConnection,
    window: XWindow,
}

impl Spot {
    /// The pixel at `at` in the window with `title`, which is raised.
    pub fn of(title: &str, at: (f64, f64)) -> Spot {
        let (server, window) = find(title);
        let root = server.query_tree(window).unwrap().reply().unwrap().root;
        let raise = ConfigureWindowAux::new().stack_mode(StackMode::ABOVE);
        server.configure_window(window, &raise).unwrap();
        let (x, y) = (at.0 as i16, at.1 as i16);
        let on_root = server.translate_coordinates(window, root, x, y).unwrap();
        let on_root = on_root.reply().unwrap();
        Spot {
            root,
            at: (on_root.dst_x, on_root.dst_y),
            server,
        }
    }

    /// Red, green and blue as the screen shows them.
    pub fn colour(&self) -> [u8; 3] {
        let (x, y) = self.at;
        let image = self
            .server
            .get_image(ImageFormat::Z_PIXMAP, self.root, x, y, 1, 1, !0);
        let data = image.unwrap().reply().unwrap().data;
        [data[2], data[1], data[0]]
    }

    /// Turns the wheel down by `notches` with the pointer here, all at once.
    pub fn turn_wheel(&self, notches: usize) {
        const DOWN: u8 = 5;
        let (x, y) = self.at;
        let send = |kind, detail| {
            let sent = self
                .server
                .xtest_fake_input(kind, detail, 0, self.root, x, y, 0);
            sent.unwrap();
        };
        send(MOTION_NOTIFY_EVENT, 0);
        for _ in 0..notches {
            send(BUTTON_PRESS_EVENT, DOWN);
            send(BUTTON_RELEASE_EVENT, DOWN);
        }
        self.server.get_input_focus().unwrap().reply().unwrap();
    }

    pub fn cover(&self) -> Cover<'_> {
        let window = self.server.generate_id().unwrap();
        let (x, y) = self.at;
        let look = CreateWindowAux::new()
            .override_redirect(1)
            .background_pixel(0x0000ff);
        self.server
            .create_window(
                COPY_DEPTH_FROM_PARENT,
                window,
                self.root,
                x - 30,
                y - 30,
                60,
                60,
                0,
                WindowClass::INPUT_OUTPUT,
                COPY_FROM_PARENT,
                &look,
            )
            .unwrap();
        self.server.map_window(window).unwrap().check().unwrap();
        Cover {
            server: &self.server,
            window,
        }
    }
}

impl Drop for Cover<'_> {
    fn drop(&mut self) {
        self.server.destroy_window(self.window).unwrap();
        self.server.flush().unwrap();
    }
}
