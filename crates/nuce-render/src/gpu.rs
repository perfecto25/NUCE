//! GPU context: instance, adapter selection (hardware first, software fallback), device, queue.

use std::time::{Duration, Instant};

use crate::error::RenderError;

/// Test-only hook: when set to `1` adapter selection behaves as if no adapter exists, so the
/// "no compatible graphics adapter" path can be exercised on any machine.
pub const ENV_FORCE_NO_ADAPTER: &str = "NUCE_TEST_NO_ADAPTER";

/// Test-only hook: when set to `1` only a software adapter is considered, which simulates a
/// machine that has no hardware GPU (the "software adapter fallback" scenario).
pub const ENV_FORCE_SOFTWARE: &str = "NUCE_TEST_FORCE_SOFTWARE";

/// Whether the selected adapter is a GPU or a software rasterizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterKind {
    Hardware,
    /// `DeviceType::Cpu`, for example Mesa llvmpipe/lavapipe or WARP.
    Software,
}

/// Options for adapter selection.
#[derive(Debug, Clone, Copy, Default)]
pub struct GpuOptions {
    /// Use only a software adapter (golden tests; no effect on correctness, only determinism).
    pub force_software: bool,
}

/// Timings of GPU initialization, for `--measure-startup`.
#[derive(Debug, Clone, Copy, Default)]
pub struct GpuTimings {
    /// Instance + adapter + device + first surface configuration.
    pub gpu_init: Duration,
}

pub(crate) struct Gpu {
    /// Kept alive for the lifetime of the device and surface.
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl Gpu {
    /// Create the instance (and surface) via `make` and select a device. The primary backends
    /// (Vulkan, Metal, DX12) are tried first; the secondary ones (GL) only when they yield no
    /// adapter, which also avoids their start-up cost and driver noise on the common path.
    pub fn create<F>(
        options: GpuOptions,
        mut make: F,
    ) -> Result<(Self, Option<wgpu::Surface<'static>>), RenderError>
    where
        F: FnMut(
            wgpu::Backends,
        ) -> Result<(wgpu::Instance, Option<wgpu::Surface<'static>>), RenderError>,
    {
        let mut result = Err(RenderError::NoAdapter);
        for backends in [wgpu::Backends::PRIMARY, wgpu::Backends::all()] {
            let (instance, surface) = make(backends)?;
            result = Self::select(instance, surface.as_ref(), options).map(|gpu| (gpu, surface));
            if !matches!(result, Err(RenderError::NoAdapter)) {
                break;
            }
        }
        result
    }

    /// Select an adapter (optionally compatible with `surface`) and create the device.
    fn select(
        instance: wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
        options: GpuOptions,
    ) -> Result<Self, RenderError> {
        if std::env::var_os(ENV_FORCE_NO_ADAPTER).is_some_and(|v| v == "1") {
            return Err(RenderError::NoAdapter);
        }
        let force_software = options.force_software
            || std::env::var_os(ENV_FORCE_SOFTWARE).is_some_and(|v| v == "1");
        let request = |fallback: bool| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: fallback,
                compatible_surface: surface,
                apply_limit_buckets: false,
            }))
        };
        let adapter = if force_software {
            request(true)
        } else {
            // Prefer hardware; only when none works ask for the software fallback adapter.
            request(false).or_else(|_| request(true))
        }
        .map_err(|_| RenderError::NoAdapter)?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("nuce"),
            ..wgpu::DeviceDescriptor::default()
        }))
        .map_err(|e| RenderError::Device(e.to_string()))?;
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
        })
    }

    pub fn kind(&self) -> AdapterKind {
        if self.adapter.get_info().device_type == wgpu::DeviceType::Cpu {
            AdapterKind::Software
        } else {
            AdapterKind::Hardware
        }
    }
}

pub(crate) fn timed<T>(f: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let v = f();
    (v, start.elapsed())
}
