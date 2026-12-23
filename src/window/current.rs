//! Which window code runs in, so that a function that acts on "the current window" finds it.
//!
//! floem_reactive keeps the place, since it has to know it for effects. Here a place is a window's
//! root view.

use std::cell::RefCell;

use floem_reactive::Scope;
use floem_reactive::place::{self, Place};
use slotmap::Key;

use crate::view::ViewId;

thread_local! {
    /// The windows on this thread. The view storage has their roots too, but it can be borrowed
    /// when a view asks which window is current, or as a view that opened an overlay drops.
    static OPEN: RefCell<Vec<OpenWindow>> = const { RefCell::new(Vec::new()) };
}

struct OpenWindow {
    root: ViewId,
    /// The window's own scope, once it has one.
    scope: Option<Scope>,
    /// What [`Window::add_overlay`](super::Window::add_overlay) added and is not removed.
    overlays: Vec<ViewId>,
}

/// Whether the code running now runs in a window, in none, or on a thread that has had none yet.
pub(crate) fn has_been_set() -> bool {
    place::place() != Place::Unset
}

/// The root of the window the code running now runs in, or `None` if it runs in none or the
/// window has closed.
pub(crate) fn current_root() -> Option<ViewId> {
    let Place::In(root) = place::place() else {
        return None;
    };
    let root = ViewId::from_number(root);
    is_open(root).then_some(root)
}

/// Whether there is a window with `root`.
pub(crate) fn is_open(root: ViewId) -> bool {
    with_open(root, |_| ()).is_some()
}

/// The roots of the windows on this thread, in the order they were made.
pub(crate) fn open_roots() -> Vec<ViewId> {
    OPEN.with_borrow(|open| open.iter().map(|window| window.root).collect())
}

/// Notes that there is a window with `root`.
pub(crate) fn root_opened(root: ViewId) {
    OPEN.with_borrow_mut(|open| {
        open.push(OpenWindow {
            root,
            scope: None,
            overlays: Vec::new(),
        });
    });
}

/// Notes that `root` is removed, if it is a window's.
pub(crate) fn root_removed(root: ViewId) {
    let _ = OPEN.try_with(|open| open.borrow_mut().retain(|window| window.root != root));
}

/// Notes the scope of the window with `root`.
pub(crate) fn scope_made(root: ViewId, scope: Scope) {
    with_open(root, |window| window.scope = Some(scope));
}

/// The scope of the window with `root`, which lasts as long as the window.
pub(crate) fn scope_of(root: ViewId) -> Option<Scope> {
    with_open(root, |window| window.scope).flatten()
}

/// Notes that the window with `root` has the overlay `id`.
pub(crate) fn overlay_added(root: ViewId, id: ViewId) {
    with_open(root, |window| window.overlays.push(id));
}

/// Forgets the overlay `id` of the window with `root`, and returns whether it had it.
pub(crate) fn forget_overlay(root: ViewId, id: ViewId) -> bool {
    with_open(root, |window| {
        let at = window.overlays.iter().position(|overlay| *overlay == id);
        at.map(|at| window.overlays.remove(at)).is_some()
    })
    .unwrap_or(false)
}

/// The root of the window that has the overlay `id`.
pub(crate) fn root_with_overlay(id: ViewId) -> Option<ViewId> {
    let find = |open: &RefCell<Vec<OpenWindow>>| {
        let open = open.borrow();
        let window = open.iter().find(|window| window.overlays.contains(&id))?;
        Some(window.root)
    };
    OPEN.try_with(find).ok().flatten()
}

fn with_open<R>(root: ViewId, f: impl FnOnce(&mut OpenWindow) -> R) -> Option<R> {
    // The list may be gone as the thread exits.
    OPEN.try_with(|open| {
        let mut open = open.borrow_mut();
        open.iter_mut().find(|window| window.root == root).map(f)
    })
    .ok()
    .flatten()
}

/// Makes the window of `root` current for the code that runs from now on, and the last one floem
/// handled.
pub(crate) fn set_current_root(root: ViewId) {
    place::set_place(place_of(root));
}

/// `f`, run in the window this is called in.
pub(crate) fn in_this_window<A, R>(f: impl FnOnce(A) -> R) -> impl FnOnce(A) -> R {
    let place = place::place();
    move |arg| place::run_at(place, || f(arg))
}

/// Runs `f` in the window of `root`.
pub(crate) fn in_window_of<R>(root: ViewId, f: impl FnOnce() -> R) -> R {
    place::run_at(place_of(root), f)
}

/// Runs `f` in no window.
pub(crate) fn outside_windows<R>(f: impl FnOnce() -> R) -> R {
    place::run_at(Place::Outside, f)
}

fn place_of(root: ViewId) -> Place {
    Place::In(root.data().as_ffi())
}

/// Makes the window of `root` current, or puts the thread back to where it has had no window.
#[cfg(test)]
pub(crate) fn set_or_unset(root: Option<ViewId>) {
    place::set_place(root.map_or(Place::Unset, place_of));
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::Arc;

    use floem_reactive::{
        Effect, Emitter, Memo, RwSignal, Scope, SignalGet, SignalUpdate, UpdaterEffect,
    };
    use peniko::kurbo::{Rect, Size, Vec2};
    use winit::window::{Theme, WindowId};

    use super::*;
    #[allow(deprecated)]
    use crate::ext_event::update_signal_from_channel;
    use crate::headless::{HeadlessHarness, TestRoot};
    use crate::platform::{Duration, Instant};
    use crate::prelude::*;
    use crate::timer::{PendingTimer, Timer};
    use crate::views::dropdown::Dropdown;
    use crate::views::{List, TextEditor, VirtualList};
    use crate::window::MockWindow;
    use crate::window::Window;
    use crate::window::handle::{HeadlessConfig, WindowHandle};
    use crate::{AppConfig, AppEvent, Application, HeadlessApp};

    pub(crate) type Log = Rc<RefCell<Vec<(&'static str, Option<WindowId>)>>>;

    fn here() -> Option<WindowId> {
        Window::current().id()
    }

    /// Two open windows of one app. What each does is run in it by [`Two::in_window`].
    pub(crate) struct Two {
        pub(crate) app: HeadlessApp,
        pub(crate) a: WindowId,
        pub(crate) b: WindowId,
        log: Log,
    }

    impl Two {
        pub(crate) fn open(view: impl Fn(&'static str, Window, &Log) + Clone + 'static) -> Self {
            Self::open_in(Application::new_headless(AppConfig::default()), view)
        }

        fn open_in(
            app: Application,
            view: impl Fn(&'static str, Window, &Log) + Clone + 'static,
        ) -> Self {
            let log = Log::default();
            let window = |name: &'static str| {
                let (view, log) = (view.clone(), log.clone());
                move |window: Window| {
                    view(name, window, &log);
                    Empty::new()
                }
            };
            let mut app = app
                .open_window(window("a"), None)
                .open_window(window("b"), None)
                .run_headless();
            app.settle().unwrap();
            let [a, b] = app.windows()[..] else {
                panic!("two windows")
            };
            log.borrow_mut().clear();
            Self { app, a, b, log }
        }

        /// Runs `f` as a handler of `window` runs, and settles.
        pub(crate) fn in_window(&mut self, window: WindowId, f: impl FnOnce() + 'static) {
            let f = Cell::new(Some(f));
            let root = self.app.window_mut(window).unwrap().id;
            with_root(root, || {
                Timer::after(Duration::ZERO, move || f.take().unwrap()());
            });
            self.settle();
        }

        pub(crate) fn settle(&mut self) {
            self.app.advance_clock(Duration::from_millis(1));
            self.app.settle().unwrap();
        }

        /// What the log has since the last call, sorted, since which window's effect was made
        /// first does not matter.
        fn take(&self) -> Vec<(&'static str, Option<WindowId>)> {
            let mut log = std::mem::take(&mut *self.log.borrow_mut());
            log.sort_by_key(|(name, _)| *name);
            log
        }

        fn told(&mut self, window: WindowId) -> Vec<String> {
            let handle = self.app.window_mut(window).unwrap();
            handle.window.cast_ref::<MockWindow>().unwrap().take_told()
        }
    }

    pub(crate) fn with_root<R>(root: ViewId, f: impl FnOnce() -> R) -> R {
        place::run_at(place_of(root), f)
    }

    fn from_another_thread(f: impl FnOnce() + Send + 'static) {
        std::thread::spawn(f).join().unwrap();
    }

    #[test]
    fn an_effect_a_memo_and_an_updater_run_in_the_window_they_were_made_in() {
        let shared = RwSignal::new(0);
        let (send, receive) = std::sync::mpsc::channel();
        let received = RwSignal::new(None);
        #[allow(deprecated)]
        update_signal_from_channel(received.write_only(), receive);
        let mut two = Two::open(move |name, _, log| {
            let read = move || {
                received.track();
                shared.get()
            };
            let [effect, updater, memo] = if name == "a" {
                ["a effect", "a updater", "a memo"]
            } else {
                ["b effect", "b updater", "b memo"]
            };
            let l = log.clone();
            Effect::new(move |_| {
                read();
                l.borrow_mut().push((effect, here()));
            });
            let l = log.clone();
            UpdaterEffect::new(read, move |_| l.borrow_mut().push((updater, here())));
            let l = log.clone();
            let computed = Memo::new(move |_| {
                l.borrow_mut().push((memo, here()));
                read()
            });
            Effect::new(move |_| {
                computed.get();
            });
        });
        let (a, b) = (two.a, two.b);
        let each_in_its_own = vec![
            ("a effect", Some(a)),
            ("a memo", Some(a)),
            ("a updater", Some(a)),
            ("b effect", Some(b)),
            ("b memo", Some(b)),
            ("b updater", Some(b)),
        ];
        for writer in [a, b] {
            two.in_window(writer, move || shared.update(|n| *n += 1));
            assert_eq!(two.take(), each_in_its_own, "written by a timer");
            let root = two.app.window_mut(writer).unwrap().id;
            let send = with_root(root, || {
                Scope::new().create_sender(move |()| shared.update(|n| *n += 1))
            });
            from_another_thread(move || send(()));
            two.settle();
            assert_eq!(
                two.take(),
                each_in_its_own,
                "written by the handler of a sent value"
            );
        }
        from_another_thread(move || send.send(()).unwrap());
        while two.log.borrow().is_empty() {
            two.settle();
        }
        assert_eq!(two.take(), each_in_its_own, "written from a channel");
    }

    #[test]
    fn an_effect_and_a_memo_made_outside_any_window_run_in_the_writers() {
        let shared = RwSignal::new(0);
        let seen = Log::default();
        let l = seen.clone();
        Effect::new(move |_| {
            shared.get();
            l.borrow_mut().push(("effect", here()));
        });
        let l = seen.clone();
        let computed = Memo::new(move |_| {
            l.borrow_mut().push(("memo", here()));
            shared.get()
        });
        Effect::new(move |_| {
            computed.get();
        });
        let (send, receive) = std::sync::mpsc::channel();
        let received = RwSignal::new(None);
        #[allow(deprecated)]
        update_signal_from_channel(received.write_only(), receive);
        let l = seen.clone();
        Effect::new(move |_| {
            received.get();
            l.borrow_mut().push(("channel", here()));
        });

        let mut two = Two::open(|_, _, _| {});
        two.log = seen.clone();
        two.take();
        for writer in [two.a, two.b, two.a] {
            two.in_window(writer, move || shared.update(|n| *n += 1));
            assert_eq!(
                two.take(),
                [("effect", Some(writer)), ("memo", Some(writer))]
            );
        }

        // Whichever window floem handles last while it settles.
        let last = here();
        assert!(last == Some(two.a) || last == Some(two.b));
        from_another_thread(move || send.send(()).unwrap());
        while floem_reactive::deliveries::waiting() == 0 {
            std::thread::yield_now();
        }
        floem_reactive::deliveries::run();
        assert_eq!(two.take(), [("channel", last)]);
    }

    #[test]
    fn a_memo_of_one_window_leaves_an_effect_made_outside_in_the_writers() {
        let number = RwSignal::new(0);
        let half = Rc::new(Cell::new(None));
        let made = half.clone();
        let mut two = Two::open(move |name, _, _| {
            if name == "b" {
                made.set(Some(Memo::new(move |_| number.get() / 2)));
            }
        });
        let half = half.get().unwrap();
        let seen = Rc::new(Cell::new(None));
        let s = seen.clone();
        outside_windows(|| {
            Effect::new(move |_| {
                half.get();
                s.set(here());
            })
        });
        for (writer, number_now) in [(two.a, 4), (two.b, 8), (two.a, 12)] {
            two.in_window(writer, move || number.set(number_now));
            assert_eq!(seen.get(), Some(writer));
        }
    }

    #[test]
    fn a_channel_read_in_a_window_leaves_an_effect_made_outside_in_the_last_one() {
        let received = RwSignal::new(None);
        let seen = Rc::new(Cell::new(None));
        let s = seen.clone();
        outside_windows(|| {
            Effect::new(move |_| {
                received.track();
                s.set(here());
            })
        });
        let mut two = Two::open(|_, _, _| {});
        let (send, receive) = std::sync::mpsc::channel();
        let [a, b] = [two.a, two.b].map(|id| two.app.window_mut(id).unwrap().id);
        #[allow(deprecated)]
        with_root(a, || {
            update_signal_from_channel(received.write_only(), receive)
        });
        set_current_root(b);
        from_another_thread(move || send.send(()).unwrap());
        while floem_reactive::deliveries::waiting() == 0 {
            std::thread::yield_now();
        }
        floem_reactive::deliveries::run();
        assert_eq!(seen.get(), Some(two.b));
    }

    #[test]
    fn an_effect_that_a_window_reaches_through_another_windows_effect_has_the_last_writer() {
        let (first, second) = (RwSignal::new(0), RwSignal::new(0));
        let seen = Rc::new(Cell::new(None));
        let s = seen.clone();
        Effect::new(move |_| {
            second.get();
            s.set(here());
        });
        let mut two = Two::open(move |name, _, _| {
            if name == "b" {
                Effect::new(move |_| second.set(first.get()));
            }
        });
        two.in_window(two.a, move || first.set(1));
        assert_eq!(seen.get(), Some(two.b), "b's effect wrote it");
    }

    #[test]
    fn a_handler_has_the_window_it_was_registered_in_else_the_emitters() {
        let emitter = Emitter::<()>::new();
        let seen = Log::default();
        let l = seen.clone();
        emitter.on(move |()| l.borrow_mut().push(("outside", here())));
        let mut two = Two::open(move |name, _, log| {
            let log = log.clone();
            emitter.on(move |()| log.borrow_mut().push((name, here())));
        });
        for emits in [two.a, two.b] {
            two.in_window(emits, move || emitter.emit(()));
            assert_eq!(two.take(), [("a", Some(two.a)), ("b", Some(two.b))]);
            assert_eq!(seen.take(), [("outside", Some(emits))]);
        }
    }

    /// What of a window can still run once it has closed.
    #[derive(Clone, Copy, Debug)]
    enum Left {
        Timer,
        ExtAction,
    }

    /// Runs `f` once `b` has closed, in what `b` left.
    fn once_closed(two: &mut Two, left: Left, f: impl FnOnce() + 'static) {
        let send = Rc::new(RefCell::new(None));
        let (s, b) = (send.clone(), two.b);
        two.in_window(b, move || {
            match left {
                Left::Timer => {
                    Timer::after(Duration::from_millis(50), f);
                }
                Left::ExtAction => {
                    *s.borrow_mut() = Some(Scope::new().create_sender(move |()| f()));
                }
            }
            Window::from(b).close();
        });
        assert!(!two.app.windows().contains(&b), "b has closed");
        let send = send.take();
        if let Some(send) = send {
            from_another_thread(move || send(()));
        }
        two.app.advance_clock(Duration::from_millis(60));
        two.settle();
    }

    #[test]
    fn code_of_a_closed_window_has_none_and_leaves_the_others_alone() {
        for left in [Left::Timer, Left::ExtAction] {
            let mut two = Two::open(|_, _, _| {});
            let a = two.a;
            two.told(a);
            let shared = RwSignal::new(0);
            let (log, outer) = (two.log.clone(), two.log.clone());
            outside_windows(|| {
                Effect::new(move |_| {
                    if shared.get() > 0 {
                        outer.borrow_mut().push(("effect", here()));
                    }
                })
            });
            let views = two.app.window_mut(a).unwrap().id.children();
            once_closed(&mut two, left, move || {
                log.borrow_mut().push(("code", here()));
                Window::current().set_title("from a closed window");
                Window::current().set_theme(Some(Theme::Dark));
                Window::current().focus();
                Window::current().add_overlay(Empty::new);
                shared.set(1);
            });
            assert_eq!(two.take(), [("code", None), ("effect", None)], "{left:?}");
            assert_eq!(two.told(a), Vec::<String>::new());
            assert_eq!(two.app.window_mut(a).unwrap().id.children(), views);
        }
    }

    #[test]
    fn what_waits_for_a_closed_windows_frame_is_dropped() {
        let mut two = Two::open(|_, _, _| {});
        let (a, b) = (two.a, two.b);
        // Asking for a frame leaves nothing here, since a headless window draws none.
        for window in [a, b] {
            let timer = PendingTimer {
                timer: Timer::new(),
                action: Box::new(|| panic!("a headless window has no frame")),
                deadline: Instant::now(),
                is_animation: true,
                window_id: Some(window),
            };
            two.app.timers().insert(timer.timer, timer);
        }
        two.in_window(a, move || Window::from(b).close());
        let waiting: Vec<_> = two.app.timers().values().map(|t| t.window_id).collect();
        assert_eq!(waiting, [Some(a)]);
    }

    /// Builds most kinds of view, with what an app does to them as it builds them.
    fn build_views() -> ViewId {
        let shown = RwSignal::new(true);
        let text = RwSignal::new(String::from("text"));
        let rows = RwSignal::new((0..20).collect::<imbl::Vector<i32>>());
        let view = Stack::vertical().children((
            Tooltip::new(Label::new(move || text.get()), || Label::new("tip")),
            Button::new()
                .children("press")
                .action(move || shown.set(false))
                .style(|s| s.hover(|s| s.color(palette::css::RED)))
                .animation(|a| a.duration(Duration::from_millis(5))),
            TextInput::new(text).placeholder("name"),
            TextEditor::new("fn main() {}\n"),
            Checkbox::new(move || shown.get()),
            Dropdown::new(|| 1, 0..3),
            List::new((0..3).map(|i| Label::new(i.to_string()))),
            VirtualList::full(
                move || rows.get(),
                |row| *row,
                |_, row| Label::new(row.to_string()),
            ),
            Scroll::new(Empty::new().style(|s| s.size(500.0, 500.0))).scroll_to(|| None),
            Stack::new().stateful_children(
                move || shown.get(),
                |shown| match shown {
                    true => Label::new("yes").into_any(),
                    false => Empty::new().into_any(),
                },
            ),
        ));
        let id = view.view_id();
        id.request_focus();
        id.request_layout();
        id.scroll_to(None);
        id.window_visible(false);
        assert_eq!(id.window().id(), None);
        shown.set(false);
        text.set("other".into());
        Window::current().add_overlay(|| view);
        id
    }

    #[test]
    fn views_can_be_built_in_no_window() {
        for last in [false, true] {
            let mut two = Two::open(|_, _, _| {});
            if last {
                Window::from(two.a).close();
                two.settle();
            }
            let built = Rc::new(Cell::new(None));
            let b = built.clone();
            once_closed(&mut two, Left::Timer, move || b.set(Some(build_views())));
            assert_eq!(two.app.windows().is_empty(), last);
            assert!(!built.get().expect("built").is_valid(), "last: {last}");
        }
    }

    #[test]
    fn the_apps_listener_runs_in_no_window() {
        let written = RwSignal::new(0);
        let seen = Log::default();
        let (l, effect) = (seen.clone(), seen.clone());
        Effect::new(move |_| {
            if written.get() > 0 {
                effect.borrow_mut().push(("effect", here()));
            }
        });
        let app = Application::new_headless(AppConfig::default()).on_event(move |event| {
            if let AppEvent::Reopen { .. } = event {
                l.borrow_mut().push(("listener", here()));
                Window::current().set_title("from the listener");
                assert!(!build_views().is_valid());
                written.set(1);
            }
        });
        let mut two = Two::open_in(app, |_, _, _| {});
        let (a, b) = (two.a, two.b);
        two.told(a);
        two.told(b);
        two.app.pump();
        let last = here();
        Application::reopen();
        two.settle();
        let seen = seen.take();
        assert_eq!(seen[0], ("listener", None));
        assert!(
            seen[1] == ("effect", Some(a)) || seen[1] == ("effect", Some(b)),
            "the last window floem handled, {last:?}: {seen:?}"
        );
        assert_eq!((two.told(a), two.told(b)), (vec![], vec![]));
    }

    #[test]
    fn a_window_can_be_asked_and_told_while_its_view_is_built() {
        let mut two = Two::open(|name, window, log| {
            log.borrow_mut().push((name, here()));
            assert_eq!(Window::current(), window, "the current window");
            assert!(window.is_visible());
            assert!(window.inner_bounds().is_some());
            assert_eq!(window.root_view(), current_root());
            Window::current().set_title(format!("title of {name}"));
            window.set_minimized(true);
        });
        for (window, name) in [(two.a, "a"), (two.b, "b")] {
            assert_eq!(
                two.told(window),
                [format!("title of {name}"), String::new()]
                    .iter()
                    .zip(["title ", "minimized true"])
                    .map(|(what, how)| format!("{how}{}", what))
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn a_window_has_its_scale_and_size_while_its_view_is_built() {
        let window = {
            let mut window = MockWindow::with_size(100, 80);
            window.set_scale_factor(2.0);
            Arc::new(window)
        };
        let root = ViewId::new_root();
        set_current_root(root);
        let build = move || {
            assert_eq!(Window::current().scale_factor(), 2.0);
            let bounds = Window::current().inner_bounds().unwrap();
            assert_eq!(bounds.size(), Size::new(50.0, 40.0));
            Empty::new().into_any()
        };
        WindowHandle::new_headless_on(
            root,
            build,
            window,
            (50.0, 40.0).into(),
            2.0,
            false,
            HeadlessConfig::default(),
        );
    }

    #[test]
    fn a_title_set_under_a_test_root_is_the_harnesss() {
        let root = TestRoot::new();
        Window::current().set_title("a harness's");
        let harness = HeadlessHarness::new(root, Empty::new());
        assert_eq!(
            harness.with_window(|window| window.window.title()),
            "a harness's"
        );
    }

    #[test]
    fn a_window_does_what_it_is_told_in_the_order_it_was_told() {
        type Tell = fn(WindowId);
        let calls: [(Tell, &str); 7] = [
            (|id| Window::from(id).set_visible(true), "visible true"),
            (|_| Window::current().focus(), "focus"),
            (|_| Window::current().set_title("t"), "title t"),
            (|id| Window::from(id).set_maximized(true), "maximized true"),
            (
                |_| Window::current().set_theme(Some(Theme::Light)),
                "theme Some(Light)",
            ),
            (
                |_| Application::set_global_theme(Theme::Dark),
                "theme Some(Dark)",
            ),
            (|_| Window::current().set_minimized(true), "minimized true"),
        ];
        let mut two = Two::open(|_, _, _| {});
        let (a, b) = (two.a, two.b);
        two.told(a);
        for (first, says_first) in calls {
            for (second, says_second) in calls {
                two.in_window(a, move || {
                    first(a);
                    second(a);
                });
                assert_eq!(two.told(a), [says_first, says_second]);
            }
        }
        two.told(b);
        two.in_window(a, || Application::set_global_theme(Theme::Dark));
        assert_eq!(two.told(b), ["theme Some(Dark)"], "every window is told");
        Window::open(|_| Empty::new(), None);
        two.settle();
        let third = *two.app.windows().last().unwrap();
        assert_eq!(
            two.app
                .window_mut(third)
                .unwrap()
                .window_state
                .light_dark_theme
                .get(),
            Theme::Dark,
            "a later window too"
        );
    }

    #[test]
    fn closing_a_window_is_done_in_order_with_what_else_it_is_told() {
        let mut two = Two::open(|_, _, _| {});
        let (a, b) = (two.a, two.b);
        let mock = two.app.window_mut(a).unwrap().window.clone();
        two.told(a);
        two.in_window(b, move || {
            Window::from(a).set_visible(false);
            Window::from(a).request_close();
            Window::from(a).set_visible(true);
        });
        assert_eq!(two.app.windows(), [b]);
        let told = mock.cast_ref::<MockWindow>().unwrap().take_told();
        assert_eq!(told[0], "visible false");

        let mock = two.app.window_mut(b).unwrap().window.clone();
        mock.cast_ref::<MockWindow>().unwrap().take_told();
        two.in_window(b, move || {
            Window::current().set_title("last words");
            Window::from(b).close();
            Window::current().set_title("too late");
        });
        assert_eq!(two.app.windows(), []);
        let told = mock.cast_ref::<MockWindow>().unwrap().take_told();
        assert_eq!(told, ["title last words"]);
    }

    /// A window of its own, with no app.
    pub(crate) fn open(mock: MockWindow) -> WindowHandle {
        let root = ViewId::new_root();
        set_current_root(root);
        WindowHandle::new_headless_on(
            root,
            || Empty::new().into_any(),
            Arc::new(mock),
            (100.0, 100.0).into(),
            1.0,
            false,
            HeadlessConfig::default(),
        )
    }

    #[test]
    fn a_window_moves_from_where_the_same_turn_put_it() {
        let mut handle = open(MockWindow::new());
        let id = handle.window_id();
        let there = Rect::new(30.0, 40.0, 230.0, 240.0);
        let by = |x, y| Window::current().move_by(Vec2::new(x, y));
        let mut asked = |tell: &dyn Fn()| {
            tell();
            handle.process_update_messages();
            handle.end_turn();
            let mock = handle.window.cast_ref::<MockWindow>().unwrap();
            let asked = mock.take_asked_positions().into_iter();
            asked
                .map(|at| {
                    let at = at.to_logical::<f64>(1.0);
                    (at.x, at.y)
                })
                .collect::<Vec<_>>()
        };

        let twice = asked(&|| {
            by(10.0, 5.0);
            by(10.0, 5.0);
        });
        assert_eq!(twice, [(10.0, 5.0), (20.0, 10.0)]);
        for (put, how) in [
            (
                &(|| Window::from(id).set_outer_bounds(there)) as &dyn Fn(),
                "outer bounds",
            ),
            (&|| Window::from(id).set_inner_bounds(there), "inner bounds"),
            (
                &|| Window::from(id).set_outer_position(there.origin()),
                "a location",
            ),
        ] {
            let then_by = asked(&|| {
                put();
                by(10.0, 5.0);
            });
            assert_eq!(then_by, [(30.0, 40.0), (40.0, 45.0)], "{how}, then a delta");
            let after_by = asked(&|| {
                by(10.0, 5.0);
                put();
            });
            assert_eq!(after_by, [(10.0, 5.0), (30.0, 40.0)], "a delta, then {how}");
        }
        assert_eq!(
            asked(&|| by(10.0, 5.0)),
            [(10.0, 5.0)],
            "a later turn asks the window"
        );
    }

    fn told(handle: &mut WindowHandle) -> Vec<String> {
        handle.process_update_messages();
        handle.window.cast_ref::<MockWindow>().unwrap().take_told()
    }

    #[test]
    fn a_window_about_to_close_does_nothing_more_that_it_is_told() {
        let mut window = open(MockWindow::new());
        let handle = crate::window::Window::from(window.window_id());
        handle.set_visible(true);
        handle.close();
        handle.set_maximized(true);
        assert_eq!(told(&mut window), ["visible true"]);
        handle.set_visible(false);
        assert_eq!(told(&mut window), Vec::<String>::new());
    }

    #[test]
    fn a_window_yet_to_be_made_opens_in_the_theme_it_was_told_last() {
        let root = TestRoot::new();
        Application::set_global_theme(Theme::Dark);
        crate::window::Window::current().set_theme(Some(Theme::Light));
        let mut harness = HeadlessHarness::new(root, Empty::new());
        harness.settle().unwrap();
        let window = crate::window::Window::of_root(harness.root_id());
        assert_eq!(window.theme(), Some(Theme::Light));
    }

    #[test]
    fn a_window_is_not_told_what_an_earlier_one_with_its_id_was() {
        let mut first = open(MockWindow::new());
        let id = first.window_id();
        Window::from(id).set_visible(true);
        assert_eq!(told(&mut first), ["visible true"]);
        Window::from(id).set_visible(false);
        first.destroy();
        Window::from(id).set_maximized(true);
        Window::from(id).close();
        Window::from(id).request_close();

        let mut second = open(MockWindow::with_id_of(id));
        assert_eq!(told(&mut second), Vec::<String>::new());
        Window::from(id).set_maximized(true);
        assert_eq!(told(&mut second), ["maximized true"]);
    }
}
