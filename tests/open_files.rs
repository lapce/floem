//! Runs on the main thread (`harness = false`), where macOS has an application: its delegate stays,
//! and says that the app opens files once it does.

/// The one test this binary runs.
#[cfg(target_os = "macos")]
const NAME: &str = "the_delegate_of_an_app_stays_and_opens_files_once_the_app_does";

/// Answers `--list` as libtest does, so cargo test and nextest both find the test, and runs it
/// unless a name filter leaves it out.
#[cfg(target_os = "macos")]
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

#[cfg(target_os = "macos")]
fn run() {
    use floem::Application;
    use objc2::rc::autoreleasepool;
    use objc2::runtime::NSObjectProtocol;
    use objc2::{MainThreadMarker, sel};

    let opens_files = || {
        let mtm = MainThreadMarker::new().unwrap();
        let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
        let delegate = app.delegate().expect("the app has a delegate");
        delegate.respondsToSelector(sel!(application:openURLs:))
    };
    // An app may set itself up in a pool of its own, that ends before the app runs.
    let app = autoreleasepool(|_| Application::new());
    assert!(!opens_files());
    let _app = autoreleasepool(|_| app.on_open_files(|_| {}));
    assert!(opens_files());
}

#[cfg(not(target_os = "macos"))]
fn main() {}
