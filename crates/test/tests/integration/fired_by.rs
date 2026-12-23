//! Which views an event can be listened to on: what compiles, and what an app is told of the rest.

use std::path::{Path, PathBuf};
use std::process::Command;

use floem::custom_event;
use floem::event::listener;
use floem::prelude::*;
use floem::style::Style;
use floem::text::{Attrs, AttrsList};
use floem::views::dropdown::{Dropdown, DropdownAccept, DropdownOpenChanged};
use floem::views::slider::Slider;
use floem::views::{RichText, TextInputEnter};
use floem_test::prelude::*;

struct Star(ViewId);
struct Pick<T>(ViewId, Option<T>);

impl View for Star {
    fn id(&self) -> ViewId {
        self.0
    }
}

impl<T> View for Pick<T> {
    fn id(&self) -> ViewId {
        self.0
    }
}

#[derive(Clone)]
struct Saved;
custom_event!(Saved);

#[derive(Clone)]
struct Rated(u8);
custom_event!(Rated for Star, u8, |rated| &rated.0, allow_disabled = |_| true);

#[derive(Clone)]
struct Picked<T>(T);
custom_event!(Picked<T> for Pick<T>);

#[derive(Clone)]
struct Opened;
custom_event!(Opened for Star, Pick<T>, allow_disabled = |_| true);

#[test]
fn an_event_is_heard_on_the_views_it_names_and_on_any_view() {
    let _root = TestRoot::new();
    let style = |s: Style| s.width(10.0);

    let star = Star(ViewId::new())
        .on_event_cont(Rated::listener(), |_, stars: &u8| _ = *stars)
        .style(style)
        .on_event_cont(Opened::listener(), |_, _| {})
        .on_event_cont(Saved::listener(), |_, _| {})
        .disable_default_event(Rated::listener(), || true);
    star.into_any()
        .on_event_cont(Rated::listener(), |_, _| {})
        .on_event_cont(Picked::<i32>::listener(), |_, _| {})
        .on_event_cont(CheckboxChanged::listener(), |_, _| {})
        .on_event_cont(Saved::listener(), |_, _| {})
        .disable_default_event(TextInputEnter::listener(), || true);
    Pick(ViewId::new(), Some(3u8))
        .on_event_cont(Picked::listener(), |_, picked| _ = picked.0.count_ones())
        .on_event_cont(Opened::listener(), |_, _| {});

    Checkbox::new(true)
        .style(style)
        .on_event_cont(CheckboxChanged::listener(), |_, checked: &bool| {
            _ = *checked
        });
    Dropdown::new(1u8, 0..3u8)
        .on_event_cont(
            DropdownAccept::listener(),
            |_, taken: &DropdownAccept<u8>| _ = taken.value.count_ones(),
        )
        .on_event_cont(DropdownOpenChanged::listener(), |_, _| {});
    TextInput::new(RwSignal::new(String::new()))
        .on_event_cont(TextInputEnter::listener(), |_, _| {})
        .on_event_cont(listener::TextOverflowChanged, |_, _| {});
    "a string is a label".on_event_cont(listener::TextOverflowChanged, |_, _| {});
    RichText::new(("rich".to_string(), AttrsList::new(Attrs::new())))
        .on_event_cont(listener::TextOverflowChanged, |_, _| {});
}

#[test]
fn a_listener_of_the_listener_module_fits_every_view() {
    fn listen<V: IntoView>(view: V) {
        view.on_event_cont(listener::Click, |_, _| {})
            .on_event_cont(listener::LayoutChanged, |_, _| {})
            .on_event_cont(Saved::listener(), |_, _| {})
            .disable_default_event(listener::KeyDown, || false);
    }
    let _root = TestRoot::new();
    listen("a string");
    listen(7);
    listen(Star(ViewId::new()));
    listen(Pick(ViewId::new(), Some(1)));
    listen(Empty::new().into_any());
    listen(Slider::new(20.0));
    listen(Scroll::new(Empty::new()));
}

/// Compiles `body` in an app against the floem library at `floem`, and gives what rustc says if it
/// does not compile.
fn compile(floem: &Path, body: &str) -> Result<(), String> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("fired_by");
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("app.rs");
    let app = format!(
        "use floem::{{custom_event, event::listener, prelude::*, views::*, views::slider::Slider}};
        #[derive(Clone)] struct Rated; custom_event!(Rated for Label);
        #[derive(Clone)] struct Picked<T>(T); custom_event!(Picked<T> for RadioButton<T>);
        fn hidden() -> impl IntoView {{ Checkbox::new(true) }}
        fn main() {{ {body}; }}"
    );
    std::fs::write(&source, app).unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or("rustc".into());
    let path = |path: &Path| path.to_str().expect("a path in UTF-8").to_owned();
    let mut arguments = vec![
        "--edition=2024".to_owned(),
        "--crate-type=bin".to_owned(),
        "--emit=metadata".to_owned(),
        format!("--out-dir={}", path(&dir)),
        format!("--extern=floem={}", path(floem)),
        path(&source),
    ];
    arguments.extend(libraries().iter().map(|dir| format!("-L{}", path(dir))));
    // Windows takes 32,767 characters for a command, and there is a library path for each package.
    let file = dir.join("arguments");
    std::fs::write(&file, arguments.join("\n")).unwrap();
    let output = Command::new(rustc)
        .arg(format!("@{}", path(&file)))
        .output()
        .expect("rustc runs");
    match output.status.success() {
        true => Ok(()),
        false => Err(String::from_utf8_lossy(&output.stderr).into_owned()),
    }
}

/// Where cargo put the libraries this test was built with: beside it in `deps`, or each in an `out`
/// of its own at `build/<package>/<hash>/out`.
fn libraries() -> Vec<PathBuf> {
    let list = |dir: &Path| -> Vec<PathBuf> {
        let entries = std::fs::read_dir(dir).into_iter().flatten();
        entries.map(|entry| entry.unwrap().path()).collect()
    };
    let test = std::env::current_exe().unwrap();
    let beside = test.parent().unwrap();
    if !beside.ends_with("out") {
        return vec![beside.to_path_buf()];
    }
    let packages = list(beside.ancestors().nth(3).unwrap());
    let built = packages.iter().flat_map(|package| list(package));
    built.map(|hash| hash.join("out")).collect()
}

/// The floem this test was built with, among those of other features or older ones.
fn floem_built_here() -> PathBuf {
    let mut built: Vec<_> = libraries()
        .iter()
        .flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten())
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            name.starts_with("libfloem-") && name.ends_with(".rlib")
        })
        .collect();
    built.sort_by_key(|path| std::cmp::Reverse(path.metadata().unwrap().modified().unwrap()));
    let right = r#"
        "a".on_event_cont(Rated::listener(), |_, _| {});
        RadioButton::new(1, 2).on_event_cont(Picked::listener(), |_, _: &Picked<i32>| {});
        hidden().on_event_cont(listener::Click, |_, _| {});
        hidden().into_any().on_event_cont(CheckboxChanged::listener(), |_, _| {});
        Label::new("a").disable_default_event(Rated::listener(), || true)
    "#;
    let mut said = Vec::new();
    for floem in built {
        match compile(&floem, right) {
            Ok(()) => return floem,
            Err(error) => said.push(error),
        }
    }
    panic!("no floem that the right app compiles with: {said:#?}");
}

#[test]
#[cfg_attr(target_arch = "wasm32", ignore = "there is no compiler")]
fn an_event_listened_to_where_it_never_comes_does_not_compile() {
    let floem = floem_built_here();
    let wrong = [
        // Another view, before and after a decorator.
        r#"Slider::new(1.0).on_event_cont(CheckboxChanged::listener(), |_, _| {})"#,
        r#"Slider::new(1.0).style(|s| s).on_event(CheckboxChanged::listener(), |_, _| todo!())"#,
        r#"Checkbox::new(true).on_event_stop(listener::TextOverflowChanged, |_, _| {})"#,
        r#"Empty::new().on_event_cont(Rated::listener(), |_, _| {})"#,
        // Another type of value.
        r#"RadioButton::new(1i32, 2).on_event_cont(Picked::<u8>::listener(), |_, _| {})"#,
        r#"RadioButton::new(1i32, 2).on_event_cont(RadioButtonSelected::<u8>::listener(), |_, _| {})"#,
        // A view behind `impl IntoView`.
        r#"hidden().on_event_cont(CheckboxChanged::listener(), |_, _| {})"#,
        r#"Slider::new(1.0).disable_default_event(CheckboxChanged::listener(), || true)"#,
    ];
    for body in wrong {
        let said = compile(&floem, body).expect_err(body);
        assert!(said.contains("error[E0277]"), "{body}: {said}");
        assert!(said.contains("never fires"), "{body}: {said}");
    }
    let said = compile(&floem, wrong[0]).unwrap_err();
    let ours = said.lines().find(|line| line.contains("never fires"));
    let ours = ours.unwrap();
    let ends = |name: &str| ours.contains(&format!("{name}`"));
    assert!(ends("Slider") && ends("CheckboxChanged"), "{ours}");
}
