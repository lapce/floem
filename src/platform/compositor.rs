//! What Windows tells of the refreshes of a window's screen.

use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
    QueryDisplayConfig,
};
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, HWND};
use windows_sys::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
};
use windows_sys::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use winit::window::Window;

use super::{Duration, Instant};
use crate::window::refresh::{Refresh, Refreshes, frame_at_rate, ticks_ago};

/// The compositor, asked for one window.
#[derive(Debug)]
pub(crate) struct Compositor {
    window: HWND,
}

impl Compositor {
    pub(crate) fn of(window: &dyn Window) -> Option<Self> {
        match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(Self {
                window: handle.hwnd.get() as HWND,
            }),
            _ => None,
        }
    }

    /// The name of the display the window is on, as GDI has it.
    fn display(&self) -> Option<[u16; 32]> {
        // SAFETY: the info is a plain struct whose size is set, and lives through the call. A window
        // or monitor that is gone fails the call.
        unsafe {
            let monitor = MonitorFromWindow(self.window, MONITOR_DEFAULTTONEAREST);
            let mut info: MONITORINFOEXW = zeroed();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            let told = GetMonitorInfoW(monitor, (&raw mut info).cast());
            (told != 0).then_some(info.szDevice)
        }
    }
}

impl Refreshes for Compositor {
    fn frame(&self) -> Option<Duration> {
        let display = self.display()?;
        let paths = active_paths()?;
        let path = paths
            .iter()
            .find(|path| source_name(path) == Some(display))?;
        let rate = path.targetInfo.refreshRate;
        frame_at_rate(rate.Numerator, rate.Denominator)
    }

    fn last(&self) -> Option<Refresh> {
        // SAFETY: the info is a plain struct whose size is set, and lives through the call.
        let info = unsafe {
            let mut info: DWM_TIMING_INFO = zeroed();
            info.cbSize = size_of::<DWM_TIMING_INFO>() as u32;
            // Since Windows 8.1 the call takes no window.
            (DwmGetCompositionTimingInfo(null_mut(), &mut info) >= 0).then_some(info)?
        };
        let (mut counter, mut per_second) = (0, 0);
        // SAFETY: both write the number they are given.
        let counts = unsafe {
            QueryPerformanceCounter(&mut counter) != 0
                && QueryPerformanceFrequency(&mut per_second) != 0
        };
        let now = Instant::now();
        let counts = counts.then_some((counter, per_second));
        let (counter, per_second) = counts?;
        let ago = ticks_ago(
            info.qpcVBlank,
            counter.try_into().ok()?,
            per_second.try_into().ok()?,
        )?;
        let rate = info.rateRefresh;
        Some(Refresh {
            at: now.checked_sub(ago)?,
            frame: frame_at_rate(rate.uiNumerator, rate.uiDenominator)?,
        })
    }
}

/// The paths from a desktop to a screen that are in use.
fn active_paths() -> Option<Vec<DISPLAYCONFIG_PATH_INFO>> {
    // The screens can change between the two calls.
    for _ in 0..3 {
        let (mut paths, mut modes) = (0, 0);
        // SAFETY: the call writes the two numbers it is given.
        let sizes =
            unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes) };
        if sizes != ERROR_SUCCESS {
            return None;
        }
        let mut path_buffer = Vec::<DISPLAYCONFIG_PATH_INFO>::with_capacity(paths as usize);
        let mut mode_buffer = Vec::<DISPLAYCONFIG_MODE_INFO>::with_capacity(modes as usize);
        // SAFETY: each buffer has room for as many as the number beside it says, and the call sets
        // the number of paths to how many it wrote.
        unsafe {
            match QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut paths,
                path_buffer.as_mut_ptr(),
                &mut modes,
                mode_buffer.as_mut_ptr(),
                null_mut(),
            ) {
                ERROR_SUCCESS => {
                    path_buffer.set_len(paths as usize);
                    return Some(path_buffer);
                }
                ERROR_INSUFFICIENT_BUFFER => {}
                _ => return None,
            }
        }
    }
    None
}

/// The name GDI has for the display `path` starts from.
fn source_name(path: &DISPLAYCONFIG_PATH_INFO) -> Option<[u16; 32]> {
    // SAFETY: the request is a plain struct that begins with its header, whose size covers all of
    // it, and lives through the call.
    unsafe {
        let mut name: DISPLAYCONFIG_SOURCE_DEVICE_NAME = zeroed();
        name.header = DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
            adapterId: path.sourceInfo.adapterId,
            id: path.sourceInfo.id,
        };
        let told = DisplayConfigGetDeviceInfo((&raw mut name).cast());
        (told == ERROR_SUCCESS as i32).then_some(name.viewGdiDeviceName)
    }
}
