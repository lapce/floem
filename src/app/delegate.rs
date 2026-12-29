use std::ffi::{CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSApplicationDelegate, NSApplicationTerminateReply};
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSURL};

use super::UserEvent;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MyAppDelegate"]
    struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(
            &self,
            _sender: &Option<&AnyObject>,
            has_visible_windows: bool,
        ) -> bool {
            crate::Application::send_proxy_event(UserEvent::Reopen {
                has_visible_windows,
            });
            // return true to preserve the default behavior, such as showing the minimized window.
            true
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _sender: &NSApplication) -> NSApplicationTerminateReply {
            super::ended_by_system();
            NSApplicationTerminateReply::TerminateNow
        }
    }
);

define_class!(
    /// A class of its own: macOS takes an app whose delegate has the method below for one that
    /// opens files, and says nothing itself if it then does not.
    #[unsafe(super(AppDelegate, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MyFileAppDelegate"]
    struct FileAppDelegate;

    unsafe impl NSObjectProtocol for FileAppDelegate {}

    unsafe impl NSApplicationDelegate for FileAppDelegate {
        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _app: &NSApplication, urls: &NSArray<NSURL>) {
            let paths = file_paths(urls);
            if !paths.is_empty() {
                crate::Application::send_proxy_event(UserEvent::OpenFiles { paths });
            }
        }
    }
);

impl FileAppDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![super(mtm.alloc().set_ivars(())), init] }
    }
}

/// The paths of the files among `urls`.
fn file_paths(urls: &NSArray<NSURL>) -> Vec<PathBuf> {
    let files = urls.iter().filter(|url| url.isFileURL());
    files
        .map(|url| {
            let path = url.fileSystemRepresentation();
            // SAFETY: it ends with a nul, and lives as long as `url`, which outlives this copy.
            let path = unsafe { CStr::from_ptr(path.as_ptr()) };
            PathBuf::from(OsStr::from_bytes(path.to_bytes()))
        })
        .collect()
}

/// Has macOS give the app the files that are to be opened with it. Called before the app runs.
pub(crate) fn set_file_app_delegate() {
    let mtm = MainThreadMarker::new().unwrap();
    set_delegate(mtm, FileAppDelegate::new(mtm));
}

impl AppDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![super(mtm.alloc().set_ivars(())), init] }
    }
}

pub(crate) fn set_app_delegate() {
    let mtm = MainThreadMarker::new().unwrap();
    set_delegate(mtm, AppDelegate::new(mtm));
}

fn set_delegate<T>(mtm: MainThreadMarker, delegate: Retained<T>)
where
    T: NSApplicationDelegate + Message,
{
    // Important: Call `sharedApplication` after `EventLoop::new`,
    // doing it before is not yet supported.
    let app = NSApplication::sharedApplication(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // The application, which lasts as long as the process, holds it weakly.
    std::mem::forget(delegate);
}

#[cfg(test)]
mod tests {
    use objc2::{ClassType, sel};
    use objc2_foundation::NSString;

    use super::*;

    #[test]
    fn the_files_among_addresses_come_as_paths() {
        let url = |text: &str| NSURL::URLWithString(&NSString::from_str(text)).unwrap();
        let file = NSURL::fileURLWithPath(&NSString::from_str("/tmp/a b/文 #1.txt"));
        let urls = [
            url("https://example.com/c.txt"),
            file,
            url("file:///tmp/d%20e/"),
        ];
        let paths = file_paths(&NSArray::from_retained_slice(&urls));
        assert_eq!(
            paths,
            [PathBuf::from("/tmp/a b/文 #1.txt"), "/tmp/d e".into()]
        );
    }

    /// macOS asks for the method, and says itself that an app without it can't open a file.
    #[test]
    fn only_an_app_that_opens_files_says_so() {
        let opens = sel!(application:openURLs:);
        assert!(!AppDelegate::class().responds_to(opens));
        assert!(FileAppDelegate::class().responds_to(opens));
        let reopens = sel!(applicationShouldHandleReopen:hasVisibleWindows:);
        assert!(FileAppDelegate::class().responds_to(reopens));
    }
}
