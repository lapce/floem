//! Asynchronous GPU resource acquisition for rendering with wgpu.
//!
//! To support WebGPU on WASM, the GPU resources need to be acquired asynchronously because
//! the wgpu library provides only asynchronous methods for requesting adapters and devices.
//! In WASM, blocking the main thread is not an option, as the JavaScript
//! execution model does not support thread blocking. Consequently, we must use asynchronous
//! execution (via `wasm_bindgen_futures`) to handle these operations.
//!
//! Based on a [code snippet by Luke Petherbridge](https://github.com/rust-windowing/winit/issues/3560#issuecomment-2085754164).

use std::{future::Future, sync::Arc};

#[cfg(feature = "crossbeam")]
use crossbeam::channel::{Receiver, bounded as sync_channel};
#[cfg(not(feature = "crossbeam"))]
use std::sync::mpsc::{Receiver, sync_channel};
use wgpu::{Backends, InstanceFlags};

use winit::window::{Window, WindowId};

/// The acquired GPU resources needed for rendering with wgpu.
#[derive(Debug, Clone)]
pub struct GpuResources {
    /// The wgpu instance
    pub instance: wgpu::Instance,

    /// The adapter that represents the GPU or a rendering backend. It provides information about
    /// the capabilities of the hardware and is used to request a logical device (`wgpu::Device`).
    pub adapter: wgpu::Adapter,

    /// The logical device that serves as an interface to the GPU. It is responsible for creating
    /// resources such as buffers, textures, and pipelines, and manages the execution of commands.
    /// The `device` provides a connection to the physical hardware represented by the `adapter`.
    pub device: wgpu::Device,

    /// The command queue that manages the submission of command buffers to the GPU for execution.
    /// It is used to send rendering and computation commands to the device. The `queue` ensures
    /// that commands are executed in the correct order and manages synchronization.
    pub queue: wgpu::Queue,
}

impl GpuResources {
    /// Request GPU resources
    ///
    /// # Parameters
    /// - `on_result`: Function to notify upon completion or error.
    /// - `window`: The window to associate with the created surface.
    pub fn request<F: Fn(WindowId) + 'static>(
        on_result: F,
        required_features: wgpu::Features,
        backends: Option<Backends>,
        window: Arc<dyn Window>,
    ) -> Receiver<Result<(Self, wgpu::Surface<'static>), GpuResourceError>> {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: Backends::from_env().or(backends).unwrap_or(Backends::all()),
            flags: InstanceFlags::from_env_or_default(),
            ..Default::default()
        });
        // Channel passing to do async out-of-band within the winit event_loop since wasm can't
        // execute futures with a return value
        // On wasm the window can close, and drop the receiver, before a result is sent.
        let (tx, rx) = sync_channel(1);

        spawn({
            async move {
                let surface = match instance.create_surface(Arc::clone(&window)) {
                    Ok(surface) => surface,
                    Err(err) => {
                        let _ = tx.send(Err(GpuResourceError::SurfaceCreationError(err)));
                        on_result(window.id());
                        return;
                    }
                };

                let Ok(adapter) = instance
                    .request_adapter(&wgpu::RequestAdapterOptions {
                        power_preference: wgpu::PowerPreference::default(),
                        compatible_surface: Some(&surface),
                        force_fallback_adapter: false,
                    })
                    .await
                else {
                    let _ = tx.send(Err(GpuResourceError::AdapterNotFoundError));
                    on_result(window.id());
                    return;
                };

                let _ = tx.send(
                    request_device_with_fallback(|required_limits| {
                        adapter.request_device(&wgpu::DeviceDescriptor {
                            label: None,
                            required_features,
                            required_limits,
                            ..Default::default()
                        })
                    })
                    .await
                    .map_err(GpuResourceError::DeviceRequestError)
                    .map(|(device, queue)| Self {
                        adapter,
                        device,
                        queue,
                        instance,
                    })
                    .map(|res| (res, surface)),
                );
                on_result(window.id());
            }
        });
        rx
    }
}

/// Requests a device at wgpu's default limits, then at its downlevel defaults if the adapter
/// refuses those. The error is the downlevel refusal; the default-limits refusal is printed.
async fn request_device_with_fallback<T, E: std::fmt::Display, Fut>(
    mut request: impl FnMut(wgpu::Limits) -> Fut,
) -> Result<T, E>
where
    Fut: Future<Output = Result<T, E>>,
{
    match request(wgpu::Limits::default()).await {
        Ok(device) => return Ok(device),
        Err(err) => {
            eprintln!(
                "[Floem] GPU device refused at the default limits, asking at the downlevel limits: {err}"
            );
        }
    }
    request(wgpu::Limits::downlevel_defaults()).await
}

/// Possible errors during GPU resource setup.
#[derive(Debug)]
pub enum GpuResourceError {
    SurfaceCreationError(wgpu::CreateSurfaceError),
    AdapterNotFoundError,
    /// The adapter refused a device at wgpu's default limits and at its downlevel defaults; this
    /// is the downlevel refusal.
    DeviceRequestError(wgpu::RequestDeviceError),
}

impl std::fmt::Display for GpuResourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GpuResourceError::SurfaceCreationError(err) => {
                write!(f, "Surface creation error: {err}")
            }
            GpuResourceError::AdapterNotFoundError => {
                write!(f, "Failed to find a suitable GPU adapter")
            }
            GpuResourceError::DeviceRequestError(err) => write!(f, "Device request error: {err}"),
        }
    }
}

/// Spawns a future for execution, adapting to the target environment.
///
/// On WASM (`wasm32`), it uses `wasm_bindgen_futures::spawn_local` to avoid blocking
/// the main thread. On other targets, it uses `pollster::block_on` to synchronously
/// wait for the future to complete.
pub fn spawn<F>(future: F)
where
    F: Future<Output = ()> + 'static,
{
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(future);
    #[cfg(not(target_arch = "wasm32"))]
    futures::executor::block_on(future)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use futures::executor::block_on;
    use wgpu::Limits;

    use super::request_device_with_fallback;

    fn name(limits: &Limits) -> &'static str {
        if *limits == Limits::default() {
            "default"
        } else if *limits == Limits::downlevel_defaults() {
            "downlevel"
        } else {
            "other"
        }
    }

    /// Runs the fallback against an adapter that accepts only the limits named in `accepts`, and
    /// returns the device's limits or the refused limits it reports, and the limits it asked for.
    fn run(accepts: &[&str]) -> (Result<&'static str, &'static str>, Vec<&'static str>) {
        let asked = RefCell::new(Vec::new());
        let result = block_on(request_device_with_fallback(|limits: Limits| {
            let limits = name(&limits);
            asked.borrow_mut().push(limits);
            let accepted = accepts.contains(&limits);
            async move { if accepted { Ok(limits) } else { Err(limits) } }
        }));
        (result, asked.into_inner())
    }

    #[test]
    fn a_refused_device_is_requested_again_at_the_downlevel_limits() {
        let (result, asked) = run(&["downlevel"]);
        assert_eq!(result, Ok("downlevel"));
        assert_eq!(asked, ["default", "downlevel"]);
    }

    #[test]
    fn an_accepted_device_is_requested_once() {
        let (result, asked) = run(&["default", "downlevel"]);
        assert_eq!(result, Ok("default"));
        assert_eq!(asked, ["default"]);
    }

    #[test]
    fn a_device_refused_at_both_limits_is_the_downlevel_refusal() {
        let (result, asked) = run(&[]);
        assert_eq!(result, Err("downlevel"));
        assert_eq!(asked, ["default", "downlevel"]);
    }
}
