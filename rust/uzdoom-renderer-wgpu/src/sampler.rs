
pub struct Sampler {
    pub sampler: wgpu::Sampler,
}

impl Sampler {
    pub fn new(device: &wgpu::Device) -> Self {
        let sampler = device.create_sampler(
            &wgpu::SamplerDescriptor {
                label: Some("UZDoom-RS Linear Sampler"),

                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                address_mode_w: wgpu::AddressMode::Repeat,

                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::MipmapFilterMode::Linear,

                ..Default::default()
            },
        );

        Self { sampler }
    }

    pub fn nearest(device: &wgpu::Device) -> Self {
        let sampler = device.create_sampler(
            &wgpu::SamplerDescriptor {
                label: Some("UZDoom-RS Nearest Sampler"),

                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                address_mode_w: wgpu::AddressMode::Repeat,

                mag_filter: wgpu::FilterMode::Nearest,
                min_filter: wgpu::FilterMode::Nearest,
                mipmap_filter: wgpu::MipmapFilterMode::Nearest,

                ..Default::default()
            },
        );

        Self { sampler }
    }
}
