//! Runs on the main thread (`harness = false`), where macOS lets muda build menus: a floem menu
//! becomes a native one with the same ids, texts, enabled and checked states, nesting and
//! predefined texts, and on macOS the same key equivalents, images and predefined actions.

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
        CheckMenuItem, Icon, IconMenuItem, Menu, MenuItem, NativeIcon, PredefinedMenuItem, Submenu,
    };
    use floem::menu::{AboutMetadataBuilder, Accelerator};

    let menu = Menu::with_id("root");
    let more = Submenu::with_id("more", "More", false);
    more.set_native_icon(Some(NativeIcon::Folder));
    more.append(&MenuItem::with_id("inner", "Inner", true, None))
        .unwrap();
    let pics = Submenu::with_id("pics", "Pics", true);
    pics.set_icon(Some(Icon::from_rgba(vec![255; 16], 2, 2).unwrap()));
    menu.append_items(&[
        &MenuItem::with_id(
            "open",
            "Open",
            true,
            Some("CmdOrCtrl+O".parse::<Accelerator>().unwrap()),
        ),
        &CheckMenuItem::with_id("wrap", "Wrap", false, true, None),
        &IconMenuItem::with_id_and_native_icon("add", "Add", true, Some(NativeIcon::Add), None),
        &IconMenuItem::with_id(
            "pic",
            "Pic",
            true,
            Some(Icon::from_rgba(vec![255; 16], 2, 2).unwrap()),
            Some("Shift+Alt+P".parse::<Accelerator>().unwrap()),
        ),
        &PredefinedMenuItem::cut(None),
        &PredefinedMenuItem::copy(Some("Copy it")),
        &PredefinedMenuItem::about(
            Some("About Demo"),
            Some(AboutMetadataBuilder::new().name(Some("Demo")).build()),
        ),
        &more,
        &pics,
    ])
    .unwrap();

    let native = floem::menu::__describe_native(&menu);
    let expected = [
        "item open Open enabled",
        "check wrap Wrap disabled checked=true",
        "icon add Add enabled",
        "icon pic Pic enabled",
        "predefined Cut",
        "predefined Copy it",
        "predefined About Demo",
        "submenu more More disabled [item inner Inner enabled]",
        "submenu pics Pics enabled []",
    ];
    assert_eq!(native, expected, "the native menu");
    #[cfg(target_os = "macos")]
    {
        let appkit = floem::menu::__describe_appkit(&menu);
        let expected = [
            "key=cmd+o image=false action=fireMenuItemAction:",
            "key= image=false action=fireMenuItemAction:",
            "key= image=true action=fireMenuItemAction:",
            "key=alt+shift+p image=true action=fireMenuItemAction:",
            "key=cmd+x image=false action=cut:",
            "key=cmd+c image=false action=copy:",
            "key= image=false action=fireMenuItemAction:",
            "key=cmd+ image=true action=submenuAction: [key= image=false action=fireMenuItemAction:]",
            "key=cmd+ image=true action=submenuAction: []",
        ];
        assert_eq!(appkit, expected, "what AppKit shows for the native menu");
    }
}

/// muda builds no native menus here, so the binary lists no test.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn main() {}
