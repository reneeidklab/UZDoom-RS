use wgpu::{
    Adapter,
    Instance,
    PowerPreference,
    RequestAdapterOptions,
};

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

    println!("========== UZDoom-RS GPU ==========");
    println!("Name: {}", info.name);
    println!("Vendor: {}", info.vendor);
    println!("Device: {}", info.device);
    println!("Backend: {:?}", info.backend);
    println!("Device type: {:?}", info.device_type);
    println!("===================================");

    Ok(adapter)
}