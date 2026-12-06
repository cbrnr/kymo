//! Which graphics adapter draws. wgpu ranks adapters by device type alone and, within a
//! type, by the order it lists backends in (Vulkan before DirectX 12), so on Windows a GPU
//! with both drivers would run on Vulkan, whose drivers there are the less used and, on
//! older Intel GPUs, crash. Kymo keeps wgpu's order by device type and breaks ties by
//! backend: DirectX 12 and Metal, then Vulkan, then OpenGL (which can't draw traces).

use eframe::egui_wgpu::wgpu::{self, Backend, DeviceType, PowerPreference};

/// Where an adapter ranks, lower first: by device type as wgpu ranks them for
/// `power`, then by backend.
pub fn adapter_rank(backend: Backend, device_type: DeviceType, power: PowerPreference) -> (u8, u8) {
    let device = match (device_type, power) {
        (_, PowerPreference::None) => 0,
        (DeviceType::DiscreteGpu, PowerPreference::HighPerformance) => 1,
        (DeviceType::IntegratedGpu, PowerPreference::HighPerformance) => 2,
        (DeviceType::IntegratedGpu, _) => 1,
        (DeviceType::DiscreteGpu, _) => 2,
        (DeviceType::Other, _) => 3,
        (DeviceType::VirtualGpu, _) => 4,
        (DeviceType::Cpu, _) => 5,
    };
    let backend = match backend {
        Backend::Dx12 | Backend::Metal => 0,
        Backend::Vulkan => 1,
        Backend::Gl => 2,
        Backend::BrowserWebGpu | Backend::Noop => 3,
    };
    (device, backend)
}

/// The adapter to draw with among `adapters`: the first by [`adapter_rank`] that can
/// present to `surface`. The backends to choose from are the instance's, so
/// `WGPU_BACKEND` still restricts them.
pub fn select_adapter(
    adapters: &[wgpu::Adapter],
    surface: Option<&wgpu::Surface<'_>>,
    power: PowerPreference,
) -> Result<wgpu::Adapter, String> {
    adapters
        .iter()
        .filter(|adapter| surface.is_none_or(|surface| adapter.is_surface_supported(surface)))
        .min_by_key(|adapter| {
            let info = adapter.get_info();
            adapter_rank(info.backend, info.device_type, power)
        })
        .cloned()
        .ok_or_else(|| "no graphics adapter can draw to the window".to_owned())
}

/// eframe's wgpu setup with Kymo's adapter choice (eframe adds the display handle).
pub fn wgpu_setup() -> eframe::egui_wgpu::WgpuSetup {
    let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    // DirectX 12 presents through DirectComposition: with a swapchain made from the
    // window itself, Windows shows stale frames (and a white edge) while the window
    // is resized. `WGPU_DX12_PRESENTATION_SYSTEM=Hwnd` still selects the latter.
    let dx12 = &mut setup.instance_descriptor.backend_options.dx12;
    dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual.with_env();
    let power = setup.power_preference;
    setup.native_adapter_selector = Some(std::sync::Arc::new(move |adapters, surface| {
        select_adapter(adapters, surface, power)
    }));
    eframe::egui_wgpu::WgpuSetup::CreateNew(setup)
}

/// The adapter a window draws with, for the About window: "AMD Radeon RX 7600 (DX12)".
pub fn adapter_label(info: &wgpu::AdapterInfo) -> String {
    let backend = match info.backend {
        Backend::Dx12 => "DX12",
        Backend::Vulkan => "Vulkan",
        Backend::Metal => "Metal",
        Backend::Gl => "OpenGL",
        Backend::BrowserWebGpu => "WebGPU",
        Backend::Noop => "none",
    };
    format!("{} ({backend})", info.name)
}
