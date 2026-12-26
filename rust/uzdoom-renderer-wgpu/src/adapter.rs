use wgpu::{
    Adapter,
    Instance,
    PowerPreference,
    RequestAdapterOptions,
};

/// Seleciona um adaptador compatível com a superfície dada.
/// Usado pela integração com a UZDoom, onde a surface já existe antes do adaptador.
pub async fn request_adapter_for_surface(
    instance: &Instance,
    surface: &wgpu::Surface<'_>,
) -> Result<Adapter, String> {
    let adapter = instance
        .request_adapter(&RequestAdapterOptions {
            power_preference: PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(surface),
            ..Default::default()
        })
        .await
        .map_err(|error| format!("Failed to find GPU adapter: {error}"))?;

    let info = adapter.get_info();
    if crate::debug_enabled() { println!("UZDoom-RS wgpu adapter: {} ({:?})", info.name, info.backend); }

    Ok(adapter)
}

pub async fn request_adapter(
    instance: &Instance,
) -> Result<Adapter, String> {
    let adapter = instance
        .request_adapter(&RequestAdapterOptions {
            power_preference: PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            ..Default::default()
        })
        .await
        .map_err(|error| format!("Failed to find GPU adapter: {error}"))?;

    let info = adapter.get_info();

    if crate::debug_enabled() { println!("========== UZDoom-RS GPU =========="); }
    if crate::debug_enabled() { println!("Name: {}", info.name); }
    if crate::debug_enabled() { println!("Vendor: {}", info.vendor); }
    if crate::debug_enabled() { println!("Device: {}", info.device); }
    if crate::debug_enabled() { println!("Backend: {:?}", info.backend); }
    if crate::debug_enabled() { println!("Device type: {:?}", info.device_type); }
    if crate::debug_enabled() { println!("==================================="); }

    Ok(adapter)
}