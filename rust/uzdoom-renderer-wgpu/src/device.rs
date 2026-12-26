use wgpu::{Adapter, Device, Queue, DeviceDescriptor};

pub async fn request_device(
    adapter: &Adapter,
) -> Result<(Device, Queue), String> {

    let descriptor = DeviceDescriptor {
        label: Some("UZDoom-RS Device"),
        required_features: {
            let mut features = wgpu::Features::empty();
            if adapter.features().contains(wgpu::Features::DEPTH_CLIP_CONTROL) {
                features |= wgpu::Features::DEPTH_CLIP_CONTROL;
            }
            // Preparado para medição de tempo na GPU (Fase 0). Só é pedido se o adapter oferecer.
            if adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
                features |= wgpu::Features::TIMESTAMP_QUERY;
            }
            features
        },
        required_limits: wgpu::Limits {
            max_bind_groups: 5,
            // Modelos com muitos frames passam de 256 MB (limite padrão do wgpu). Pede o máximo do adapter.
            max_buffer_size: adapter.limits().max_buffer_size,
            ..wgpu::Limits::default()
        },
        ..Default::default()
    };

    let (device, queue) = adapter
        .request_device(&descriptor)
        .await
        .map_err(|error| {
            format!("Failed to create GPU device: {error}")
        })?;

    if crate::debug_enabled() { println!("UZDoom-RS: Device created!"); }
    if crate::debug_enabled() { println!("UZDoom-RS: Queue created!"); }

    Ok((device, queue))
}