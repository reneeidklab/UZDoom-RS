
pub struct Texture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
    pub mip_level_count: u32,
}

impl Texture {
    pub fn create(
        device: &wgpu::Device,
        width: u32,
        height: u32,
        mip_level_count: u32,
        label: &str,
    ) -> Self {
        let texture = device.create_texture(
            &wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            },
        );

        let view = texture.create_view(
            &wgpu::TextureViewDescriptor::default(),
        );

        Self {
            texture,
            view,
            width,
            height,
            mip_level_count,
        }
    }
}
