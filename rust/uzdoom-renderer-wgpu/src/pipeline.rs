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
    device.create_bind_group_layout(
        &BindGroupLayoutDescriptor {
            label: Some(label),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX,
                ty: BindingType::Buffer {
                    ty: BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        },
    )
}

pub fn create_pipeline(
    device: &Device,
    format: TextureFormat,
    camera_layout: &BindGroupLayout,
    model_layout: &BindGroupLayout,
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