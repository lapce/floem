//! Runs on the main thread (`harness = false`), where macOS lets muda build menus: a floem menu
//! becomes a native one with the same ids, texts, enabled and checked states, nesting and
//! predefined texts.

/// The one test this binary runs.
#[cfg(any(target_os = "windows", target_os = "macos"))]
const NAME: &str = "a_floem_menu_converts_to_a_native_menu_with_its_ids_and_fields";

/// Answers `--list` as libtest does, so cargo test and nextest both find the test, and runs it
/// unless a name filter leaves it out.
#[cfg(any(target_os = "windows", target_os = "macos"))]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--list") {
        if !args.iter().any(|a| a == "--ignored") {
            println!("{NAME}: test");
        }
        return;
    }
    let exact = args.iter().any(|a| a == "--exact");
    let filters: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
    let selected = filters.is_empty()
        || filters.iter().any(|f| {
            if exact {
                f.as_str() == NAME
            } else {
                NAME.contains(f.as_str())
            }
        });
    if selected {
        run();
        println!("test {NAME} ... ok");
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn run() {
    use floem::menu::items::{
        CheckMenuItem, IconMenuItem, Menu, MenuItem, NativeIcon, PredefinedMenuItem, Submenu,
    };
    use floem::menu::{AboutMetadataBuilder, Accelerator};

    let menu = Menu::with_id("root");
    let more = Submenu::with_id("more", "More", false);
    more.append(&MenuItem::with_id("inner", "Inner", true, None))
        .unwrap();
    menu.append_items(&[
        &MenuItem::with_id(
            "open",
            "Open",
            true,
            Some("CmdOrCtrl+O".parse::<Accelerator>().unwrap()),
        ),
        &CheckMenuItem::with_id("wrap", "Wrap", false, true, None),
        &IconMenuItem::with_id_and_native_icon("add", "Add", true, Some(NativeIcon::Add), None),
        &PredefinedMenuItem::copy(Some("Copy it")),
        &PredefinedMenuItem::about(
            Some("About Demo"),
            Some(AboutMetadataBuilder::new().name(Some("Demo")).build()),
        ),
        &more,
    ])
    .unwrap();

    let native = floem::menu::__describe_native(&menu);
    let expected = [
        "item open Open enabled",
        "check wrap Wrap disabled checked=true",
        "icon add Add enabled",
        "predefined Copy it",
        "predefined About Demo",
        "submenu more More disabled [item inner Inner enabled]",
    ];
    assert_eq!(native, expected, "the native menu");
}

/// muda builds no native menus here, so the binary lists no test.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn main() {}
