use wgpu::*;

pub fn create_camera_layout(
    device: &Device,
) -> BindGroupLayout {
    create_uniform_layout(device, "UZDoom-RS Camera Layout")
}

pub fn create_model_layout(
    device: &Device,
) -> BindGroupLayout {
    create_uniform_layout(device, "UZDoom-RS Model Layout")
}

fn create_uniform_layout(
    device: &Device,
    label: &str,
) -> BindGroupLayout {
    device.create_bind_group_layout(&BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[BindGroupLayoutEntry {
            binding: 0,
            visibility: ShaderStages::VERTEX_FRAGMENT,
            ty: BindingType::Buffer {
                ty: BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    })
}

pub fn create_pipeline(
    device: &Device,
    format: TextureFormat,
    camera_layout: &BindGroupLayout,
    model_layout: &BindGroupLayout,
    material_layout: &BindGroupLayout,
    texture_layout: &BindGroupLayout,
    light_layout: &BindGroupLayout,
) -> RenderPipeline {
    let shader = device.create_shader_module(
        ShaderModuleDescriptor {
            label: Some("UZDoom-RS Scene Shader"),
            source: ShaderSource::Wgsl(
                include_str!("shaders/triangle.wgsl").into()
            ),
        },
    );

    let layout = device.create_pipeline_layout(
        &PipelineLayoutDescriptor {
            label: Some("UZDoom-RS Pipeline Layout"),
            bind_group_layouts: &[
                Some(camera_layout),
                Some(model_layout),
                Some(material_layout),
                Some(texture_layout),
                Some(light_layout),
            ],
            immediate_size: 0,
        },
    );

    device.create_render_pipeline(
        &RenderPipelineDescriptor {
            label: Some("UZDoom-RS Scene Pipeline"),
            layout: Some(&layout),

            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[Some(crate::vertex::Vertex::layout())],
            },

            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
            }),

            primitive: PrimitiveState::default(),

            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::Less),
                stencil: StencilState::default(),
                bias: DepthBiasState::default(),
            }),

            multisample: MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        },
    )
}

pub fn create_material_layout(
    device: &wgpu::Device,
) -> wgpu::BindGroupLayout {
    create_uniform_layout(device, "UZDoom-RS Material Layout")
}

pub fn create_texture_layout(
    device: &wgpu::Device,
) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(
        &wgpu::BindGroupLayoutDescriptor {
            label: Some("UZDoom-RS Texture Layout"),
            entries: &[
                // Texture
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float {
                            filterable: true,
                        },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },

                // Sampler
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(
                        wgpu::SamplerBindingType::Filtering,
                    ),
                    count: None,
                },
            ],
        },
    )
}


pub fn create_light_layout(
    device: &wgpu::Device,
) -> wgpu::BindGroupLayout {
    create_uniform_layout(
        device,
        "UZDoom-RS Light Layout",
    )
}
