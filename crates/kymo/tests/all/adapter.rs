//! Which graphics adapter draws: wgpu's order by device type, ties broken by backend.

use eframe::egui_wgpu::wgpu::{Backend, DeviceType, PowerPreference};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use kymo::render::adapter_rank;

const HIGH: PowerPreference = PowerPreference::HighPerformance;
const LOW: PowerPreference = PowerPreference::LowPower;

/// The backends of `candidates` in the order Kymo ranks them for `power`.
fn ranked(
    candidates: &[(Backend, DeviceType)],
    power: PowerPreference,
) -> Vec<(Backend, DeviceType)> {
    let mut sorted = candidates.to_vec();
    sorted.sort_by_key(|&(backend, device)| adapter_rank(backend, device, power));
    sorted
}

#[test]
fn directx_12_draws_before_vulkan_on_the_same_gpu() {
    // As wgpu lists them: Vulkan, then DX12, then OpenGL.
    let gpu = DeviceType::IntegratedGpu;
    let order = ranked(
        &[
            (Backend::Vulkan, gpu),
            (Backend::Dx12, gpu),
            (Backend::Gl, gpu),
        ],
        HIGH,
    );
    assert_eq!(
        order,
        [
            (Backend::Dx12, gpu),
            (Backend::Vulkan, gpu),
            (Backend::Gl, gpu)
        ]
    );
}

#[test]
fn vulkan_draws_before_opengl_on_the_same_gpu() {
    let gpu = DeviceType::DiscreteGpu;
    let order = ranked(&[(Backend::Gl, gpu), (Backend::Vulkan, gpu)], HIGH);
    assert_eq!(order, [(Backend::Vulkan, gpu), (Backend::Gl, gpu)]);
}

#[test]
fn the_device_type_comes_before_the_backend() {
    let candidates = [
        (Backend::Dx12, DeviceType::Cpu),
        (Backend::Dx12, DeviceType::IntegratedGpu),
        (Backend::Vulkan, DeviceType::DiscreteGpu),
        (Backend::Gl, DeviceType::Other),
    ];
    assert_eq!(
        ranked(&candidates, HIGH),
        [
            (Backend::Vulkan, DeviceType::DiscreteGpu),
            (Backend::Dx12, DeviceType::IntegratedGpu),
            (Backend::Gl, DeviceType::Other),
            (Backend::Dx12, DeviceType::Cpu),
        ]
    );
    assert_eq!(
        ranked(&candidates, LOW)[..2],
        [
            (Backend::Dx12, DeviceType::IntegratedGpu),
            (Backend::Vulkan, DeviceType::DiscreteGpu),
        ]
    );
}

#[test]
fn without_a_power_preference_only_the_backend_counts() {
    let candidates = [
        (Backend::Vulkan, DeviceType::DiscreteGpu),
        (Backend::Dx12, DeviceType::Cpu),
    ];
    assert_eq!(
        ranked(&candidates, PowerPreference::None)[0],
        (Backend::Dx12, DeviceType::Cpu)
    );
}

#[test]
fn about_names_the_graphics_adapter() {
    let harness = Harness::builder()
        .build_ui(|ui| kymo::ui::menus::about_window(ui.ctx(), &mut true, Some("Test GPU (Dx12)")));
    harness.get_by_label("Graphics: Test GPU (Dx12)");
}
