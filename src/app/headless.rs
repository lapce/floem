//! A floem app run with no OS event loop, on any thread, driven by its caller.

use std::time::Duration;

use winit::window::WindowId;

use super::Application;

/// A running headless app: floem's own app code, with mock platform windows and no event
/// loop. Each step runs when the caller asks for it.
pub struct HeadlessApp {
    _app: Application,
}

impl HeadlessApp {
    pub(crate) fn start(app: Application) -> Self {
        Self { _app: app }
    }

    /// The app's open windows, in the order they were opened.
    pub fn windows(&self) -> Vec<WindowId> {
        Vec::new()
    }

    /// Repeats the app's work until none is left in any window, as
    /// [`crate::settle`] describes, waiting at most
    /// [`DEFAULT_SETTLE_BOUND`](crate::settle::DEFAULT_SETTLE_BOUND).
    pub fn settle(&mut self) -> Result<(), crate::settle::SettleError> {
        self.settle_within(crate::settle::DEFAULT_SETTLE_BOUND)
    }

    /// [`Self::settle`], failing with what is still pending once `bound` has passed.
    pub fn settle_within(&mut self, _bound: Duration) -> Result<(), crate::settle::SettleError> {
        Ok(())
    }

    /// Moves the app's clock, which every window, timer and animation of the app reads, forward
    /// by `by`. It stands still otherwise.
    pub fn advance_clock(&mut self, _by: Duration) {}
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Duration;

    use super::HeadlessApp;
    use crate::action::exec_after;
    use crate::views::{Decorators, Empty};
    use crate::{AppConfig, Application};

    fn app() -> Application {
        Application::new_headless(AppConfig::default())
    }

    #[test]
    fn an_app_built_with_two_windows_lists_both_and_new_window_opens_a_third() {
        let mut app: HeadlessApp = app()
            .window(|_| Empty::new(), None)
            .window(|_| Empty::new(), None)
            .run_headless();
        assert_eq!(app.windows().len(), 2, "initial windows");
        crate::new_window(|_| Empty::new(), None);
        app.settle().unwrap();
        assert_eq!(app.windows().len(), 3, "after new_window");
    }

    #[test]
    fn close_window_closes_one_and_runs_its_views_cleanup() {
        let cleaned = Rc::new(Cell::new(false));
        let mut app = app()
            .window(
                {
                    let cleaned = cleaned.clone();
                    move |_| Empty::new().on_cleanup(move || cleaned.set(true))
                },
                None,
            )
            .window(|_| Empty::new(), None)
            .run_headless();
        let first = app.windows()[0];
        crate::close_window(first);
        app.settle().unwrap();
        assert_eq!(
            (app.windows().contains(&first), cleaned.get()),
            (false, true)
        );
    }

    #[test]
    fn a_timer_fires_within_settle_once_the_clock_reaches_it_and_not_before() {
        let fired = Rc::new(Cell::new(false));
        let mut app = app()
            .window(
                {
                    let fired = fired.clone();
                    move |_| {
                        exec_after(Duration::from_secs(1), move |_| fired.set(true));
                        Empty::new()
                    }
                },
                None,
            )
            .run_headless();
        app.settle().unwrap();
        app.advance_clock(Duration::from_millis(999));
        app.settle().unwrap();
        assert!(!fired.get(), "fired before its time");
        app.advance_clock(Duration::from_millis(1));
        app.settle().unwrap();
        assert!(fired.get(), "not fired at its time");
    }
}
