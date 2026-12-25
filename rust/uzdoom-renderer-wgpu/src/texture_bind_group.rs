pub struct TextureBindGroup {
    pub bind_group: wgpu::BindGroup,
}

impl TextureBindGroup {
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        texture: &crate::texture::Texture,
        sampler: &crate::sampler::Sampler,
    ) -> Self {
        let bind_group = device.create_bind_group(
            &wgpu::BindGroupDescriptor {
                label: Some("UZDoom-RS Texture Bind Group"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(
                            &texture.view,
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(
                            &sampler.sampler,
                        ),
                    },
                ],
            },
        );

        Self { bind_group }
    }
}