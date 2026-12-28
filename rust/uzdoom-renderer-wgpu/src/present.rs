//! Scaled render target and presentation to the window's letterbox.
pub struct Presenter {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    nearest: wgpu::Sampler,
    linear: wgpu::Sampler,
    color_settings: wgpu::Buffer,
    format: wgpu::TextureFormat,
}

pub struct Target {
    _color: wgpu::Texture,
    pub color: wgpu::TextureView,
    _depth: wgpu::Texture,
    pub depth: wgpu::TextureView,
    nearest: wgpu::BindGroup,
    linear: wgpu::BindGroup,
    pub size: (u32, u32),
}

impl Presenter {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Presentation layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None },
                wgpu::BindGroupLayoutEntry { binding: 1, visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None },
                wgpu::BindGroupLayoutEntry { binding: 2, visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false, min_binding_size: None }, count: None },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Presentation shader"),
            source: wgpu::ShaderSource::Wgsl(r#"
                @group(0) @binding(0) var image: texture_2d<f32>;
                @group(0) @binding(1) var image_sampler: sampler;
                struct ColorSettings {
                    // Inverse gamma, contrast, saturation and black point.
                    values: vec4<f32>,
                    // White point and grayscale formula.
                    extra: vec4<f32>,
                };
                @group(0) @binding(2) var<uniform> settings: ColorSettings;
                struct VertexOut { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> };
                @vertex fn vs(@builtin(vertex_index) i: u32) -> VertexOut {
                    let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
                    var out: VertexOut;
                    out.position = vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 0.0, 1.0);
                    out.uv = uv;
                    return out;
                }
                @fragment fn fs(in: VertexOut) -> @location(0) vec4<f32> {
                    let color = textureSample(image, image_sampler, in.uv);
                    var value = pow(clamp(color.rgb, vec3<f32>(0.0), vec3<f32>(2.0)), vec3<f32>(2.2));
                    var weights = vec3<f32>(1.0 / 3.0);
                    if (settings.extra.y == 2.0) { weights = vec3<f32>(0.2126, 0.7152, 0.0722); }
                    else if (settings.extra.y == 1.0) { weights = vec3<f32>(0.3, 0.56, 0.14); }
                    let luminance = dot(value, weights);
                    value = mix(vec3<f32>(luminance), value, settings.values.z);
                    value = value * settings.values.y - (settings.values.y - 1.0) * 0.5;
                    value = value * (settings.extra.x - settings.values.w) + settings.values.w;
                    return vec4<f32>(pow(max(value, vec3<f32>(0.0)), vec3<f32>(settings.values.x)), color.a);
                }
            "#.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Presentation pipeline layout"), bind_group_layouts: &[Some(&layout)], immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Presentation pipeline"), layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs"), buffers: &[],
                compilation_options: Default::default() },
            fragment: Some(wgpu::FragmentState { module: &shader, entry_point: Some("fs"),
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: Default::default() }),
            primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
            multiview_mask: None, cache: None,
        });
        let nearest = device.create_sampler(&wgpu::SamplerDescriptor::default());
        let linear = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear, min_filter: wgpu::FilterMode::Linear, ..Default::default()
        });
        let color_settings = wgpu::util::DeviceExt::create_buffer_init(device, &wgpu::util::BufferInitDescriptor {
            label: Some("Presentation color settings"),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            contents: bytemuck::cast_slice(&[1.0f32 / 2.2, 1.0, 1.0, 0.0, 1.0, 2.0, 0.0, 0.0]),
        });
        Self { pipeline, layout, nearest, linear, color_settings, format }
    }

    pub fn set_color_settings(&self, queue: &wgpu::Queue, values: &[f32; 8]) {
        queue.write_buffer(&self.color_settings, 0, bytemuck::cast_slice(values));
    }

    pub fn target(&self, device: &wgpu::Device, size: (u32, u32)) -> Target {
        let extent = wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 };
        let color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Scaled color"), size: extent, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[], texture_binding_view_dimension: None,
        });
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Scaled depth"), size: extent, mip_level_count: 1, sample_count: 1,
            dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Depth24PlusStencil8,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT, view_formats: &[], texture_binding_view_dimension: None,
        });
        let color_view = color.create_view(&Default::default());
        let depth_view = depth.create_view(&Default::default());
        let group = |sampler: &wgpu::Sampler| device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Presentation group"), layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&color_view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: self.color_settings.as_entire_binding() },
            ],
        });
        let nearest = group(&self.nearest);
        let linear = group(&self.linear);
        Target { _color: color, color: color_view, _depth: depth, depth: depth_view, nearest, linear, size }
    }

    pub fn present(&self, device: &wgpu::Device, queue: &wgpu::Queue, target: &Target,
        view: &wgpu::TextureView, rect: [u32; 4], linear: bool) {
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Present scaled image"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view, depth_slice: None,
                    resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None, multiview_mask: None,
            });
            if rect[2] != 0 && rect[3] != 0 {
                pass.set_viewport(rect[0] as f32, rect[1] as f32, rect[2] as f32, rect[3] as f32, 0.0, 1.0);
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, if linear { &target.linear } else { &target.nearest }, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        queue.submit(Some(encoder.finish()));
    }
}
