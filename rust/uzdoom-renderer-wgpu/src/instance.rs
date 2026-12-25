pub fn create_instance() -> wgpu::Instance {
    let mut descriptor =
        wgpu::InstanceDescriptor::new_without_display_handle();

    descriptor.backends =
        wgpu::Backends::DX12 | wgpu::Backends::VULKAN;

    wgpu::Instance::new(descriptor)
}