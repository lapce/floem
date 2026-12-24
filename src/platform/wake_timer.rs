//! A timer whose end reaches the event loop while Windows runs a loop of its own.
//!
//! That is so while a title bar is held, a window is resized or a menu bar is open. winit waits for
//! its times in its own loop only, but Windows' loops hand on every message.

use std::ffi::c_void;
use std::mem::transmute;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CancelWaitableTimer, CreateWaitableTimerExW, INFINITE,
    RegisterWaitForSingleObject, SetWaitableTimer, TIMER_ALL_ACCESS, UnregisterWaitEx,
    WT_EXECUTEINWAITTHREAD,
};

use super::Instant;

/// Calls a function on a thread of the system's when its time has come.
pub(crate) struct WakeTimer {
    timer: HANDLE,
    wait: HANDLE,
    set_to: Option<Instant>,
}

impl WakeTimer {
    /// `wake` is to be short: other waits of the process share its thread.
    pub(crate) fn new(wake: fn()) -> Option<Self> {
        let create = |flags| {
            // SAFETY: the timer has no name and the default security.
            unsafe { CreateWaitableTimerExW(null(), null(), flags, TIMER_ALL_ACCESS) }
        };
        let mut timer = create(CREATE_WAITABLE_TIMER_HIGH_RESOLUTION);
        if timer.is_null() {
            // Windows before 10 1803 has none of high resolution.
            timer = create(0);
        }
        if timer.is_null() {
            return None;
        }
        let mut wait = null_mut();
        // SAFETY: the timer is open until `drop` has ended the wait. The context is the function
        // `call` takes it for.
        let registered = unsafe {
            RegisterWaitForSingleObject(
                &mut wait,
                timer,
                Some(call),
                wake as *const c_void,
                INFINITE,
                WT_EXECUTEINWAITTHREAD,
            )
        };
        if registered == 0 {
            // SAFETY: nothing else has the handle.
            unsafe { CloseHandle(timer) };
            return None;
        }
        Some(Self {
            timer,
            wait,
            set_to: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn is_set(&self) -> bool {
        self.set_to.is_some()
    }

    /// Has it end at `at` in place of the time it was set to, or not at all.
    pub(crate) fn set(&mut self, at: Option<Instant>) {
        if self.set_to == at {
            return;
        }
        self.set_to = at;
        // SAFETY: the timer is open.
        unsafe {
            match at {
                Some(at) => {
                    let left = at.saturating_duration_since(Instant::now());
                    // Hundreds of nanoseconds, below zero for a time from now.
                    let left = -i64::try_from(left.as_nanos() / 100)
                        .unwrap_or(i64::MAX)
                        .max(1);
                    SetWaitableTimer(self.timer, &left, 0, None, null(), 0);
                }
                None => {
                    CancelWaitableTimer(self.timer);
                }
            }
        }
    }
}

impl Drop for WakeTimer {
    fn drop(&mut self) {
        // SAFETY: with this event handle the call returns once no `call` runs or can begin, so the
        // timer is closed after its last use.
        unsafe {
            UnregisterWaitEx(self.wait, INVALID_HANDLE_VALUE);
            CloseHandle(self.timer);
        }
    }
}

unsafe extern "system" fn call(wake: *mut c_void, _timed_out: bool) {
    // SAFETY: `WakeTimer::new` registered a `fn()` as the context.
    let wake = unsafe { transmute::<*mut c_void, fn()>(wake) };
    wake();
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread::sleep;

    use super::*;
    use crate::platform::Duration;

    #[test]
    fn it_ends_once_for_each_time_it_is_set_to_and_not_when_taken_back() {
        static ENDED: AtomicUsize = AtomicUsize::new(0);
        let ended = || ENDED.load(Ordering::SeqCst);
        let mut timer = WakeTimer::new(|| {
            ENDED.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
        for turn in 1..=3 {
            let start = Instant::now();
            timer.set(Some(start + Duration::from_millis(5)));
            while ended() < turn {
                assert!(start.elapsed() < Duration::from_secs(10), "turn {turn}");
                sleep(Duration::from_millis(1));
            }
        }
        timer.set(Some(Instant::now() + Duration::from_millis(200)));
        timer.set(None);
        sleep(Duration::from_millis(400));
        assert_eq!(ended(), 3);
    }
}
