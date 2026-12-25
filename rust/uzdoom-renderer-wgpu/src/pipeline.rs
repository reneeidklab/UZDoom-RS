use wgpu::*;

pub fn create_pipeline(
    device: &Device,
    format: TextureFormat,
    camera_layout: &BindGroupLayout,
) -> RenderPipeline {
    let shader = device.create_shader_module(
        ShaderModuleDescriptor {
            label: Some("UZDoom-RS Triangle Shader"),
            source: ShaderSource::Wgsl(
                include_str!("shaders/triangle.wgsl").into()
            ),
        }
    );

    let layout = device.create_pipeline_layout(
        &PipelineLayoutDescriptor {
            label: Some("UZDoom-RS Pipeline Layout"),
            bind_group_layouts: &[Some(camera_layout)],
            immediate_size: 0,
        }
    );

    device.create_render_pipeline(
        &RenderPipelineDescriptor {
            label: Some("UZDoom-RS Triangle Pipeline"),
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
        }
    )
}

pub fn create_camera_layout(
    device: &wgpu::Device,
) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(
        &wgpu::BindGroupLayoutDescriptor {
            label: Some("UZDoom-RS Camera Layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        },
    )
}
