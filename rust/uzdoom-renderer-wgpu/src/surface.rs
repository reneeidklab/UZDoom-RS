
use std::sync::Arc;

use wgpu::{
    Adapter,
    Device,
    Instance,
    Surface,
    SurfaceConfiguration,
    Texture,
    TextureView,
};

use winit::window::Window;

pub struct WgpuSurface {
    pub surface: Surface<'static>,
    pub config: SurfaceConfiguration,
    pub depth_texture: Texture,
    pub depth_view: TextureView,
}

impl WgpuSurface {
    pub fn new(
        instance: &Instance,
        adapter: &Adapter,
        device: &Device,
        window: Arc<Window>,
    ) -> Result<Self, String> {
        let size = window.inner_size();

        if size.width == 0 || size.height == 0 {
            return Err("Window has zero dimensions".into());
        }

        let surface = instance
            .create_surface(window)
            .map_err(|e| format!("Surface creation failed: {e}"))?;

        let config = surface
            .get_default_config(adapter, size.width, size.height)
            .ok_or("GPU does not support this surface")?;

        surface.configure(device, &config);

        let (depth_texture, depth_view) =
            create_depth_texture(device, size.width, size.height);

        println!("UZDoom-RS: Surface created successfully.");

        Ok(Self {
            surface,
            config,
            depth_texture,
            depth_view,
        })
    }

    pub fn resize(
        &mut self,
        device: &Device,
        width: u32,
        height: u32,
    ) {
        if width == 0 || height == 0 {
            return;
        }

        self.config.width = width;
        self.config.height = height;

        self.surface.configure(device, &self.config);

        let (depth_texture, depth_view) =
            create_depth_texture(device, width, height);

        self.depth_texture = depth_texture;
        self.depth_view = depth_view;
    }
}

fn create_depth_texture(
    device: &Device,
    width: u32,
    height: u32,
) -> (Texture, TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("UZDoom-RS Depth Texture"),

        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },

        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });

    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

    (texture, view)
}
