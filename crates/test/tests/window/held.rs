//! The frames and timers of a real window on Windows, also while Windows runs a loop of its own.
//!
//! Each test prints what it measured. nextest shows that for a test that passes too.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

use floem::prelude::*;
use floem::window::WindowConfig;
use floem::{Application, Timer};
use floem_test::accesskit::Role;
use floem_test::kittest::Queryable;
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use windows_sys::Win32::Foundation::{FILETIME, HWND, LPARAM};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetProcessTimes,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, SendInput,
    VK_ESCAPE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GUI_INMENUMODE, GUI_INMOVESIZE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE,
    GUITHREADINFO, GetGUIThreadInfo, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, PostMessageW, SC_KEYMENU, SC_MOVE, SC_SIZE, SetCursorPos, WM_CANCELMODE,
    WM_CONTEXTMENU, WM_KEYDOWN, WM_KEYUP, WM_SYSCOMMAND,
};

use crate::driver::App;
use crate::tests::TITLE;

/// The clock is what is measured, and not how fast this machine draws without a GPU.
pub const ENV: &[(&str, Option<&str>)] = &[("FLOEM_FORCE_TINY_SKIA", Some("1"))];

const MEASURED: Duration = Duration::from_secs(2);
const TIMER: Duration = Duration::from_millis(50);

/// How often a measurement may be made again: other programs run on the machine too.
const TRIES: usize = 3;

static MOVES: AtomicBool = AtomicBool::new(false);
static FRAMES: Mutex<Vec<Instant>> = Mutex::new(Vec::new());
static TIMERS: Mutex<Vec<Instant>> = Mutex::new(Vec::new());
static CLOCK: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A button that sets a box moving at each frame, and a timer going, until [`MOVES`] is false.
pub fn moving(app: Application) -> Application {
    let subscriber = tracing_subscriber::registry().with(ClockLog);
    tracing::subscriber::set_global_default(subscriber).expect("the first subscriber");
    let config = WindowConfig::default().title(TITLE).size((400., 200.));
    app.open_window(|_| view(), config)
}

fn view() -> impl IntoView {
    let x = RwSignal::new(0.0);
    let start = Button::new().children("start").on_click(move |_| {
        MOVES.store(true, Ordering::SeqCst);
        frame(x);
        timer();
    });
    let square =
        Empty::new().style(move |s| s.size(20., 20.).margin_left(x.get()).background(css::BLUE));
    Stack::vertical().children((start, square))
}

fn frame(x: RwSignal<f64>) {
    Timer::next_frame(move || {
        if MOVES.load(Ordering::SeqCst) {
            FRAMES.lock().unwrap().push(Instant::now());
            x.update(|x| *x = (*x + 1.0) % 300.0);
            frame(x);
        }
    });
}

fn timer() {
    Timer::after(TIMER, || {
        if MOVES.load(Ordering::SeqCst) {
            TIMERS.lock().unwrap().push(Instant::now());
            timer();
        }
    });
}

/// What floem says its frame clock stands on.
struct ClockLog;

impl<S: tracing::Subscriber> Layer<S> for ClockLog {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        struct Line;
        impl Visit for Line {
            fn record_debug(&mut self, _: &Field, value: &dyn std::fmt::Debug) {
                CLOCK.lock().unwrap().push(format!("{value:?}"));
            }
        }
        if event.metadata().target() == "floem::window::frame_clock" {
            event.record(&mut Line);
        }
    }
}

/// The length of a frame in ms by the clock's last line, `a frame of 16.6ms from ..`.
fn frame_length() -> f64 {
    let lines = CLOCK.lock().unwrap();
    println!("clock: {lines:?}");
    let last = lines.last().expect("the clock said what it stands on");
    let length = last.split_whitespace().nth(3).expect(last);
    let length = length.strip_suffix("ms").expect(last);
    length.parse().expect(last)
}

/// The times between two of `times`, in ms, from the shortest.
fn gaps(times: &[Instant]) -> Vec<f64> {
    let gap = |two: &[Instant]| (two[1] - two[0]).as_secs_f64() * 1e3;
    let mut gaps: Vec<_> = times.windows(2).map(gap).collect();
    gaps.sort_by(f64::total_cmp);
    gaps
}

/// Lets [`MEASURED`] pass with nothing asked of the app, which would wake it, and returns what is
/// wrong with the frames and timers it had.
fn measure(what: &str) -> Result<(), String> {
    FRAMES.lock().unwrap().clear();
    TIMERS.lock().unwrap().clear();
    let before = cpu_time();
    sleep(MEASURED);
    let cpu = cpu_time() - before;
    let frames = gaps(&std::mem::take(&mut *FRAMES.lock().unwrap()));
    let timers = gaps(&std::mem::take(&mut *TIMERS.lock().unwrap()));
    let frame = frame_length();
    let at = |gaps: &[f64], part: f64| {
        let index = (gaps.len() as f64 * part) as usize;
        gaps.get(index.min(gaps.len().saturating_sub(1)))
            .copied()
            .unwrap_or(f64::INFINITY)
    };
    let (middle, late, last) = (at(&frames, 0.5), at(&frames, 0.95), at(&frames, 1.0));
    let (timer, last_timer) = (at(&timers, 0.5), at(&timers, 1.0));
    println!(
        "{what}: {} frames in {MEASURED:?}, a frame is {frame:.3} ms; gaps in ms: middle \
         {middle:.3}, 95th percentile {late:.3}, longest {last:.3}; {} timers of {TIMER:?}, gaps: \
         middle {timer:.3}, longest {last_timer:.3}; CPU {:.1} %",
        frames.len() + 1,
        timers.len() + 1,
        cpu.as_secs_f64() / MEASURED.as_secs_f64() * 100.0,
    );
    let mut wrong = Vec::new();
    if (middle - frame).abs() > frame * 0.1 {
        wrong.push(format!("the middle gap is {middle:.3} ms, not {frame:.3}"));
    }
    if late >= frame * 1.5 {
        wrong.push(format!("the 95th percentile is {late:.3} ms"));
    }
    if timer > TIMER.as_secs_f64() * 1e3 + 2.0 * frame {
        wrong.push(format!("a timer of {TIMER:?} comes after {timer:.3} ms"));
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(format!("{what}: {}", wrong.join(", ")))
    }
}

/// Measures until all is right, [`TRIES`] times at most.
fn holds(what: &str) {
    let mut wrong = String::new();
    for _ in 0..TRIES {
        match measure(what) {
            Ok(()) => return,
            Err(error) => wrong = error,
        }
    }
    panic!("{TRIES} times in a row, the last time {wrong}");
}

fn start(app: &App) -> HWND {
    let window = the_window();
    app.click_that_starts_endless_work(Role::Button, "start");
    sleep(Duration::from_millis(500));
    window
}

/// The test's window: winit has one of its own in this process, which says it is visible too.
fn the_window() -> HWND {
    unsafe extern "system" fn each(window: HWND, found: LPARAM) -> i32 {
        let mut process = 0;
        let mut title = [0; 64];
        // SAFETY: `found` is the vector `EnumWindows` was called with below, which waits for this,
        // and the title's length is given.
        unsafe {
            GetWindowThreadProcessId(window, &mut process);
            if process == GetCurrentProcessId() && IsWindowVisible(window) != 0 {
                let length = GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32);
                let title = String::from_utf16_lossy(&title[..length as usize]);
                (*(found as *mut Vec<(HWND, String)>)).push((window, title));
            }
        }
        1
    }
    let mut found: Vec<(HWND, String)> = Vec::new();
    // SAFETY: the vector lives through the call.
    unsafe { EnumWindows(Some(each), (&raw mut found) as LPARAM) };
    let shown = found.iter().find(|(_, title)| title == TITLE);
    let Some((window, _)) = shown else {
        panic!("no window {TITLE:?} shows on this desktop, but {found:?}");
    };
    *window
}

pub fn an_animation_has_every_frame_of_its_screen(app: &App) {
    start(app);
    holds("free");
}

/// A loop of Windows' own that a window can be in.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Loop {
    Move,
    Size,
    Menu,
}

impl Loop {
    /// Whether the thread of `window` is in it.
    fn runs(self, window: HWND) -> bool {
        let flag = match self {
            Loop::Move | Loop::Size => GUI_INMOVESIZE,
            Loop::Menu => GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE,
        };
        // SAFETY: the info is a plain struct whose size is set, and lives through the call.
        let info = unsafe {
            let mut info: GUITHREADINFO = std::mem::zeroed();
            info.cbSize = size_of::<GUITHREADINFO>() as u32;
            let thread = GetWindowThreadProcessId(window, std::ptr::null_mut());
            assert_ne!(GetGUIThreadInfo(thread, &mut info), 0, "the app's thread");
            info
        };
        info.flags & flag != 0
    }

    /// Waits a second for [`Self::runs`] to be `runs`, and returns whether it came to that.
    fn comes_to(self, window: HWND, runs: bool) -> bool {
        let end = Instant::now() + Duration::from_secs(1);
        while self.runs(window) != runs {
            if Instant::now() > end {
                return false;
            }
            sleep(Duration::from_millis(5));
        }
        true
    }

    /// Puts `window` in this loop, or returns `None` for a menu that does not open here.
    fn enter(self, window: HWND) -> Option<Held> {
        let mut held = Held {
            window,
            by: self,
            pressed: false,
        };
        let command = match self {
            Loop::Move => SC_MOVE,
            Loop::Size => SC_SIZE,
            Loop::Menu => SC_KEYMENU,
        };
        // The window's own menu opens at a space.
        let key = if self == Loop::Menu { ' ' as LPARAM } else { 0 };
        post(window, WM_SYSCOMMAND, command as usize, key);
        let mut by = "a command";
        if !self.comes_to(window, true) {
            match self {
                // Wine ends this loop at once with no button down.
                Loop::Move => {
                    by = "a press";
                    press_the_title_bar(window);
                    held.pressed = true;
                }
                // Windows opens no menu at a key for a window that is not in front.
                Loop::Menu => {
                    by = "a right click";
                    let (x, y) = on_the_title_bar(window);
                    let point = (y as u16 as u32) << 16 | x as u16 as u32;
                    post(window, WM_CONTEXTMENU, window as usize, point as LPARAM);
                }
                Loop::Size => {}
            }
        }
        if !self.comes_to(window, true) {
            assert_eq!(self, Loop::Menu, "Windows did not begin its loop");
            println!("not measured: the window's menu does not open on this desktop");
            return None;
        }
        println!("{self:?} entered by {by}");
        Some(held)
    }
}

/// A window in a loop of Windows' own.
struct Held {
    window: HWND,
    by: Loop,
    /// Whether the mouse's button is down for it.
    pressed: bool,
}

impl Held {
    fn leave(mut self) {
        let mut by = "the button let go";
        if self.pressed {
            self.let_go();
        } else {
            by = "escape";
            post(self.window, WM_KEYDOWN, VK_ESCAPE.into(), 1);
            post(self.window, WM_KEYUP, VK_ESCAPE.into(), 1);
        }
        if !self.by.comes_to(self.window, false) {
            by = "a cancel";
            post(self.window, WM_CANCELMODE, 0, 0);
        }
        let left = self.by.comes_to(self.window, false);
        assert!(left, "Windows stays in {:?}", self.by);
        println!("{:?} left by {by}", self.by);
    }

    fn let_go(&mut self) {
        if std::mem::take(&mut self.pressed) {
            mouse(MOUSEEVENTF_LEFTUP);
        }
    }
}

impl Drop for Held {
    /// A test that fails leaves no button down for the rest of the desktop.
    fn drop(&mut self) {
        self.let_go();
    }
}

fn post(window: HWND, message: u32, w: usize, l: LPARAM) {
    // SAFETY: the messages posted here have numbers in them and no pointers.
    let posted = unsafe { PostMessageW(window, message, w, l) };
    assert_ne!(posted, 0, "a message to the window");
}

fn on_the_title_bar(window: HWND) -> (i32, i32) {
    // SAFETY: the call writes the rect it is given.
    let rect = unsafe {
        let mut rect = std::mem::zeroed();
        assert_ne!(GetWindowRect(window, &mut rect), 0);
        rect
    };
    ((rect.left + rect.right) / 2, rect.top + 12)
}

fn press_the_title_bar(window: HWND) {
    let (x, y) = on_the_title_bar(window);
    // SAFETY: it takes numbers.
    unsafe { SetCursorPos(x, y) };
    mouse(MOUSEEVENTF_LEFTDOWN);
}

fn mouse(event: MOUSE_EVENT_FLAGS) {
    // SAFETY: an input is numbers, and the size of the one input is given.
    unsafe {
        let mut input: INPUT = std::mem::zeroed();
        input.r#type = INPUT_MOUSE;
        input.Anonymous.mi.dwFlags = event;
        SendInput(1, &input, size_of::<INPUT>() as i32);
    }
}

fn goes_on_in(app: &App, held: Loop) {
    let window = start(app);
    let Some(in_loop) = held.enter(window) else {
        return;
    };
    holds(&format!("{held:?}"));
    assert!(held.runs(window), "it was over before the measurement was");
    in_loop.leave();
    holds("after it");
    MOVES.store(false, Ordering::SeqCst);
    // It answers, and has work no more.
    app.let_pass(Duration::from_millis(100));
    app.tree().get_by_role_and_label(Role::Button, "start");
}

pub fn frames_and_timers_go_on_while_the_title_bar_is_held(app: &App) {
    goes_on_in(app, Loop::Move);
}

pub fn frames_and_timers_go_on_while_an_edge_is_held(app: &App) {
    goes_on_in(app, Loop::Size);
}

pub fn frames_and_timers_go_on_while_the_window_menu_is_open(app: &App) {
    goes_on_in(app, Loop::Menu);
}

/// The time all threads of this process have run for.
fn cpu_time() -> Duration {
    let hundreds =
        |time: FILETIME| u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    // SAFETY: the call writes the four times it is given.
    unsafe {
        let [mut created, mut ended, mut kernel, mut user] = std::mem::zeroed::<[FILETIME; 4]>();
        let told = GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut ended,
            &mut kernel,
            &mut user,
        );
        assert_ne!(told, 0);
        Duration::from_nanos((hundreds(kernel) + hundreds(user)) * 100)
    }
}

/// Wine has no wait that winit can use, so it asks for messages without a pause there.
fn on_wine() -> bool {
    let ntdll: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
    // SAFETY: both names end with a 0, and ntdll is in every process.
    unsafe {
        let ntdll: *mut c_void = GetModuleHandleW(ntdll.as_ptr());
        GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_some()
    }
}

pub fn an_app_at_rest_paints_nothing_and_takes_no_time(app: &App) {
    start(app);
    MOVES.store(false, Ordering::SeqCst);
    app.let_pass(Duration::from_millis(300));
    app.counts();
    // Windows counts this time in steps of 15.6 ms.
    let passes = 2 * MEASURED;
    let mut share = f64::INFINITY;
    for _ in 0..TRIES {
        let before = cpu_time();
        sleep(passes);
        share = (cpu_time() - before).as_secs_f64() / passes.as_secs_f64() * 100.0;
        println!("at rest: CPU {share:.2} % in {passes:?}");
        if share < 1.0 {
            break;
        }
    }
    let paints = app.counts().paints;
    println!("at rest: {paints} paints");
    assert_eq!(paints, 0);
    assert!(share < 1.0 || on_wine(), "{share:.2} % at rest");
}
