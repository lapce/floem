//! In debug builds, the effects, updaters and signals floem makes for a call into its API are
//! named by the caller's line: in the warning logged when disposing a signal stops such an
//! effect, and in the panic of an access to such a disposed signal. What a caller's closure makes
//! when floem runs it is named by the closure's own lines.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use floem::headless::TestRoot;
use floem::kurbo::Rect;
use floem::prelude::*;
use floem::reactive::{Effect, Scope};
use floem::views::editor::Editor;
use floem::views::editor::text::SimpleStyling;
use floem::views::editor::text_document::TextDocument;
use floem::views::{Empty, List, Scroll, Stack};
use floem_test::prelude::*;
use serial_test::serial;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};

/// While one tracing dispatcher exists, tracing-core takes a log site's interest from the first
/// thread to reach it, so a test thread with no subscriber could turn the site off for a capture
/// running alongside. Two idle dispatchers make it ask every live dispatcher under a lock that
/// waits for a capture's registration; with one, it skips the lock whenever no capture is alive.
fn keep_idle_dispatchers() {
    static IDLE: std::sync::OnceLock<[tracing::Dispatch; 2]> = std::sync::OnceLock::new();
    IDLE.get_or_init(|| {
        [(), ()].map(|()| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()))
    });
}

/// `file:line` of a line in this file, as a creation site prints it.
fn site(line: u32) -> String {
    format!("{}:{line}:", file!())
}

/// Collects the fields of every warning logged while `f` runs.
fn warnings(f: impl FnOnce()) -> Vec<String> {
    struct Warnings(Arc<Mutex<Vec<String>>>);
    struct Fields(String);
    impl Visit for Fields {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            self.0.push_str(&format!("{}={:?} ", field.name(), value));
        }
        fn record_str(&mut self, field: &Field, value: &str) {
            self.0.push_str(&format!("{}={} ", field.name(), value));
        }
    }
    impl<S: Subscriber> Layer<S> for Warnings {
        fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
            if *event.metadata().level() == Level::WARN {
                let mut fields = Fields(String::new());
                event.record(&mut fields);
                self.0.lock().unwrap().push(fields.0);
            }
        }
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::registry().with(Warnings(seen.clone()));
    keep_idle_dispatchers();
    tracing::subscriber::with_default(subscriber, f);
    seen.lock().unwrap().clone()
}

/// The one warning disposing `owner` logs names `line` as the effect's site, in debug builds.
fn assert_effect_named(what: &str, owner: Scope, line: u32) {
    let logged = warnings(|| owner.dispose());
    if cfg!(debug_assertions) {
        assert_eq!(logged.len(), 1, "{what}: one warning: {logged:?}");
        assert!(
            logged[0].contains(&format!("effect_created_at={}", site(line))),
            "{what}: the effect is named by line {line}: {logged:?}"
        );
    } else {
        assert!(logged.is_empty(), "{what}: release builds log nothing");
    }
}

/// A harness that expects the disposed-reader diagnostic each of its tests raises on purpose.
fn harness_for(root: TestRoot, view: impl IntoView + 'static) -> HeadlessHarness {
    let mut harness = HeadlessHarness::new_with_size(root, view, 200.0, 200.0);
    if cfg!(debug_assertions) {
        harness.expect_diagnostic(floem::diagnostics::DiagnosticKind::DisposedReader);
    }
    harness.rebuild();
    harness
}

#[test]
#[serial]
fn a_style_closure_is_named_by_the_style_call() {
    let root = TestRoot::new();
    let owner = Scope::new();
    let signal = owner.create_rw_signal(0.0);
    let (view, line) = (Empty::new().style(move |s| s.width(signal.get())), line!());
    let _harness = harness_for(root, view);
    assert_effect_named(".style(..)", owner, line);
}

#[test]
#[serial]
fn an_ensure_visible_closure_is_named_by_the_call() {
    let root = TestRoot::new();
    let owner = Scope::new();
    let signal = owner.create_rw_signal(0.0);
    let scroll = Scroll::new(Empty::new());
    let line = line!() + 1;
    let view = scroll.ensure_visible(move || Rect::new(0.0, signal.get(), 1.0, 1.0));
    let _harness = harness_for(root, view);
    assert_effect_named("Scroll::ensure_visible", owner, line);
}

#[test]
#[serial]
fn a_children_closure_floem_runs_after_the_call_is_named_by_the_call() {
    let root = TestRoot::new();
    let owner = Scope::new();
    let signal = owner.create_rw_signal(0);
    let line = line!() + 1;
    let view = Stack::new().children(move || {
        signal.track();
        Empty::new()
    });
    let _harness = harness_for(root, view);
    assert_effect_named("children with a closure", owner, line);
}

#[test]
#[serial]
fn a_signal_floem_made_for_a_call_is_named_by_the_call_when_accessed_disposed() {
    let _root = TestRoot::new();
    let owner = Scope::new();
    let (list, line) = owner.enter(|| (List::new([Empty::new()]), line!()));
    owner.dispose();
    let payload = catch_unwind(AssertUnwindSafe(|| list.selection().get()))
        .expect_err("reading a disposed signal panics");
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default();
    assert!(message.contains("disposed"), "{message}");
    if cfg!(debug_assertions) {
        assert!(
            message.contains(&format!("created at {}", site(line))),
            "the selection signal is named by line {line}: {message}"
        );
    }
}

#[test]
#[serial]
fn what_a_callers_closure_makes_is_named_by_the_closures_own_lines() {
    let root = TestRoot::new();
    let owner = Scope::new();
    let width = owner.create_rw_signal(0.0);
    let rerun = RwSignal::new(0);
    let reader = Scope::new();
    let lines = Arc::new(Mutex::new((0, 0)));
    let lines_in = lines.clone();
    let view = Stack::new().children(move || {
        rerun.track();
        let (made, made_line) = (RwSignal::new(0.0), line!());
        reader.enter(|| Effect::new(move |_| made.track()));
        let (child, style_line) = (Empty::new().style(move |s| s.width(width.get())), line!());
        *lines_in.lock().unwrap() = (made_line, style_line);
        child
    });
    let mut harness = harness_for(root, view);
    let (made_line, style_line) = *lines.lock().unwrap();

    let named = |logged: &[String], field: &str, line: u32| {
        logged
            .iter()
            .any(|w| w.contains(&format!("{field}={}", site(line))))
    };

    let logged = warnings(|| {
        rerun.set(1);
        harness.rebuild();
    });
    if cfg!(debug_assertions) {
        assert!(
            named(&logged, "signal_created_at", made_line),
            "the closure's RwSignal::new is named by its own line {made_line}: {logged:?}"
        );
    }

    let logged = warnings(|| owner.dispose());
    if cfg!(debug_assertions) {
        assert!(
            named(&logged, "effect_created_at", style_line),
            "the closure's .style(..) is named by its own line {style_line}: {logged:?}"
        );
    }
}

#[test]
#[serial]
fn the_effects_an_editor_remakes_are_named_by_the_call() {
    let _root = TestRoot::new();
    let owner = Scope::new();
    let doc = Rc::new(TextDocument::new(Scope::new(), "text"));
    let mut editor = Editor::new(Scope::new(), doc, Rc::new(SimpleStyling::new()), false);
    editor.cursor = owner.create_rw_signal(editor.cursor.get_untracked());
    let line = line!() + 1;
    editor.recreate_view_effects();

    let logged = warnings(|| owner.dispose());
    if cfg!(debug_assertions) {
        assert!(!logged.is_empty(), "the remade effects read the cursor");
        for warning in &logged {
            assert!(
                warning.contains(&format!("effect_created_at={}", site(line))),
                "each is named by line {line}: {warning}"
            );
        }
    }
}

#[test]
#[serial]
fn a_signal_converted_into_a_view_is_named_by_the_conversion() {
    let _root = TestRoot::new();
    let owner = Scope::new();
    let name = owner.create_rw_signal(String::from("name"));
    let line = line!() + 1;
    let _view = name.into_view();
    assert_effect_named("RwSignal::into_view", owner, line);
}

#[test]
#[serial]
fn a_signal_converted_into_any_view_is_named_by_the_conversion() {
    let _root = TestRoot::new();
    let owner = Scope::new();
    let name = owner.create_rw_signal(String::from("name"));
    let line = line!() + 1;
    let _view = name.into_any();
    assert_effect_named("RwSignal::into_any", owner, line);
}

#[test]
#[serial]
fn a_signal_passed_as_a_static_child_is_named_by_floems_line() {
    let _root = TestRoot::new();
    let owner = Scope::new();
    let name = owner.create_rw_signal(String::from("name"));
    let line = line!() + 1;
    let _view = Stack::new().children(name);
    let logged = warnings(|| owner.dispose());
    if cfg!(debug_assertions) {
        assert_eq!(logged.len(), 1, "one warning: {logged:?}");
        assert!(
            logged[0].contains(&format!(
                "effect_created_at=src{}",
                std::path::MAIN_SEPARATOR
            )) && !logged[0].contains(&format!("effect_created_at={}", site(line))),
            "the child's updater keeps floem's line, not the call's {line}: {logged:?}"
        );
    }
}

#[test]
#[serial]
fn a_view_constructor_given_a_closure_names_its_effect_by_the_call() {
    use floem::AnyView;
    use floem::text::AttrsList;
    use floem::views::slider::Slider;
    use floem::views::{Checkbox, Img, Label, RadioButton, RichText, ToggleButton};
    fn check(what: &str, make: impl FnOnce(RwSignal<i32>) -> (AnyView, u32)) {
        let root = TestRoot::new();
        let owner = Scope::new();
        let signal = owner.create_rw_signal(0);
        let (view, line) = make(signal);
        let _harness = harness_for(root, view);
        assert_effect_named(what, owner, line);
    }
    check("Label::new", |s| {
        (Label::new(move || s.get()).into_any(), line!())
    });
    check("Checkbox::new", |s| {
        (Checkbox::new(move || s.get() > 0).into_any(), line!())
    });
    check("ToggleButton::new", |s| {
        (ToggleButton::new(move || s.get() > 0).into_any(), line!())
    });
    check("RadioButton::new", |s| {
        (RadioButton::new(1, move || s.get()).into_any(), line!())
    });
    check("Slider::new", |s| {
        (Slider::new(move || s.get() as f64).into_any(), line!())
    });
    check("RichText::new", |s| {
        let text = move || (s.get().to_string(), AttrsList::new(Default::default()));
        (RichText::new(text).into_any(), line!())
    });
    check("Img::new", |s| {
        (Img::new(move || vec![s.get() as u8]).into_any(), line!())
    });
    #[allow(deprecated)]
    {
        use floem::views::{DynamicContainer, dyn_container};
        check("DynamicContainer::new", |s| {
            let view = DynamicContainer::new(move || s.get(), Label::new);
            (view.into_any(), line!() - 1)
        });
        check("dyn_container", |s| {
            let view = dyn_container(move || s.get(), Label::new);
            (view.into_any(), line!() - 1)
        });
    }
}

#[test]
#[serial]
fn a_view_ref_names_its_signal_by_the_call() {
    let _root = TestRoot::new();
    let owner = Scope::new();
    let (r, line) = owner.enter(|| (floem::ViewRef::new(), line!()));
    let reader = Scope::new();
    reader.enter(|| {
        Effect::new(move |_| {
            r.get();
        })
    });
    let logged = warnings(|| owner.dispose());
    if cfg!(debug_assertions) {
        assert_eq!(logged.len(), 1, "one warning: {logged:?}");
        assert!(
            logged[0].contains(&format!("signal_created_at={}", site(line))),
            "the signal is named by line {line}: {logged:?}"
        );
    }
    reader.dispose();
}

#[test]
#[serial]
fn a_decorated_signal_is_named_by_the_decorator_call() {
    let _root = TestRoot::new();
    let owner = Scope::new();
    let name = owner.create_rw_signal(String::from("name"));
    let line = line!() + 1;
    let _view = name.style(|s| s.padding(1.0));
    assert_effect_named("RwSignal::style", owner, line);
}

#[test]
#[serial]
fn a_decorated_boxed_closure_is_named_by_the_decorator_call() {
    let _root = TestRoot::new();
    let owner = Scope::new();
    let name = owner.create_rw_signal(String::from("name"));
    let closure: Box<dyn Fn() -> String> = Box::new(move || name.get());
    let line = line!() + 1;
    let _view = closure.style(|s| s.padding(1.0));
    assert_effect_named("Box<dyn Fn>::style", owner, line);
}
