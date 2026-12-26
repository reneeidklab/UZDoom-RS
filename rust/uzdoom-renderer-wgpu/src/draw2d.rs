//! Renderer 2D do backend wgpu.
//!
//! O C++ registra buffers e texturas, e grava comandos de desenho indexados
//! durante o `Draw2D` da UZDoom. `render` executa todos os comandos pendentes
//! num único render pass, com a cor de limpeza do frame.

use std::collections::HashMap;
use wgpu::util::DeviceExt;

/// Bytes da matriz de projeção de cada comando (mat4x4<f32>).
const PROJECTION_BYTES: u64 = 128;
/// Passo do offset dinâmico do uniform (alinhamento típico do wgpu).
const UNIFORM_SLOT_BYTES: u64 = 256;
const INITIAL_SLOTS: u64 = 256;
/// Textura 0 é branca 1x1: usada quando o comando não tem textura.
const WHITE_TEXTURE_ID: u32 = 0;

/// sizeof(F2DDrawer::TwoDVertex): x, y, z (12) + u, v (8) + PalEntry (4).
#[allow(dead_code)]
const VERTEX_STRIDE: u64 = 24;
const VERTEX3D_STRIDE: u64 = 32; // FFlatVertex

const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 3] = [
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x3,
        offset: 0,
        shader_location: 0,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x2,
        offset: 12,
        shader_location: 1,
    },
    wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Unorm8x4,
        offset: 20,
        shader_location: 2,
    },
];

const ALPHA_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::SrcAlpha,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};

const ADDITIVE_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::SrcAlpha,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BufferKind {
    Vertex,
    Index,
    Data,
}

impl BufferKind {
    pub fn from_raw(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::Vertex),
            1 => Some(Self::Index),
            2 => Some(Self::Data),
            _ => None,
        }
    }

    fn usage(self) -> wgpu::BufferUsages {
        match self {
            Self::Vertex => wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            Self::Index => wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            Self::Data => {
                wgpu::BufferUsages::UNIFORM
                    | wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_DST
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlendMode {
    Alpha,
    Additive,
}

impl BlendMode {
    pub fn from_raw(raw: u32) -> Self {
        if raw == 1 {
            Self::Additive
        } else {
            Self::Alpha
        }
    }
}

/// Um desenho indexado de triângulos.
pub struct DrawCommand {
    pub vertex_buffer: u32,
    pub index_buffer: u32,
    pub texture: u32,
    pub index_offset: u32,
    pub index_count: u32,
    pub base_vertex: i32,
    /// Scissor no sistema do GL (origem inferior esquerda): x, y, largura, altura.
    pub scissor: Option<[i32; 4]>,
    pub blend: BlendMode,
    pub projection: [f32; 32],
    pub is_3d: bool,
    pub indexed: bool,
    pub strip: bool,
    pub model_vertex: bool,
}

struct GpuBuffer {
    buffer: wgpu::Buffer,
    size: u64,
    kind: BufferKind,
}

struct GpuTexture {
    _texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

pub struct Renderer2D {
    alpha_pipeline: wgpu::RenderPipeline,
    additive_pipeline: wgpu::RenderPipeline,
    world_pipeline: wgpu::RenderPipeline,
    world_strip_pipeline: wgpu::RenderPipeline,
    model_pipeline: wgpu::RenderPipeline,
    uniform_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform_buffer: wgpu::Buffer,
    uniform_capacity: u64,
    uniform_bind_group: wgpu::BindGroup,
    buffers: HashMap<u32, GpuBuffer>,
    textures: HashMap<u32, GpuTexture>,
    /// Recursos destruídos durante o frame. Comandos já gravados ainda os
    /// referenciam, então só são liberados depois do `submit`.
    retired_buffers: HashMap<u32, GpuBuffer>,
    retired_textures: HashMap<u32, GpuTexture>,
    next_id: u32,
    commands: Vec<DrawCommand>,
}

impl Renderer2D {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Self {
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("UZDoom-RS 2D Uniform Layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("UZDoom-RS 2D Texture Layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("UZDoom-RS 2D Sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            ..Default::default()
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("UZDoom-RS 2D Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/draw2d.wgsl").into()),
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("UZDoom-RS 2D Pipeline Layout"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&texture_layout)],
            immediate_size: 0,
        });

        let alpha_pipeline = make_pipeline(
            device,
            &shader,
            &pipeline_layout,
            format,
            ALPHA_BLEND,
            "UZDoom-RS 2D Alpha Pipeline",
        );
        let additive_pipeline = make_pipeline(
            device,
            &shader,
            &pipeline_layout,
            format,
            ADDITIVE_BLEND,
            "UZDoom-RS 2D Additive Pipeline",
        );
        let world_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("UZDoom-RS 3D Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/draw3d.wgsl").into()),
        });
        let world_pipeline = make_world_pipeline(device, &world_shader, &pipeline_layout, format);
        let world_strip_pipeline = make_world_strip_pipeline(device, &world_shader, &pipeline_layout, format);
        let model_pipeline = make_model_pipeline(device, &world_shader, &pipeline_layout, format);

        let uniform_capacity = UNIFORM_SLOT_BYTES * INITIAL_SLOTS;
        let uniform_buffer = make_uniform_buffer(device, uniform_capacity);
        let uniform_bind_group =
            make_uniform_bind_group(device, &uniform_layout, &uniform_buffer);

        let mut textures = HashMap::new();
        let white = make_texture(
            device,
            queue,
            &texture_layout,
            &sampler,
            1,
            1,
            &[255, 255, 255, 255],
        );
        textures.insert(WHITE_TEXTURE_ID, white);

        Self {
            alpha_pipeline,
            additive_pipeline,
            world_pipeline,
            world_strip_pipeline,
            model_pipeline,
            uniform_layout,
            texture_layout,
            sampler,
            uniform_buffer,
            uniform_capacity,
            uniform_bind_group,
            buffers: HashMap::new(),
            textures,
            retired_buffers: HashMap::new(),
            retired_textures: HashMap::new(),
            next_id: 1,
            commands: Vec::new(),
        }
    }

    fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn create_buffer(&mut self, device: &wgpu::Device, kind: BufferKind, size: u64) -> u32 {
        let id = self.alloc_id();
        let buffer = make_buffer(device, kind, size);
        self.buffers.insert(id, GpuBuffer { buffer, size, kind });
        id
    }

    pub fn write_buffer(&self, queue: &wgpu::Queue, id: u32, offset: u64, data: &[u8]) {
        if let Some(gpu) = self.buffers.get(&id) {
            if offset + data.len() as u64 <= gpu.size {
                queue.write_buffer(&gpu.buffer, offset, data);
            }
        }
    }

    /// Recria o buffer no novo tamanho. O conteúdo anterior é perdido;
    /// quem chama reenvia os dados.
    pub fn resize_buffer(&mut self, device: &wgpu::Device, id: u32, size: u64) {
        if let Some(gpu) = self.buffers.get_mut(&id) {
            gpu.buffer = make_buffer(device, gpu.kind, size);
            gpu.size = size;
        }
    }

    pub fn destroy_buffer(&mut self, id: u32) {
        if let Some(gpu) = self.buffers.remove(&id) {
            self.retired_buffers.insert(id, gpu);
        }
    }

    pub fn create_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> u32 {
        let id = self.alloc_id();
        let texture = make_texture(
            device,
            queue,
            &self.texture_layout,
            &self.sampler,
            width,
            height,
            rgba,
        );
        self.textures.insert(id, texture);
        id
    }

    pub fn destroy_texture(&mut self, id: u32) {
        if id != WHITE_TEXTURE_ID {
            if let Some(texture) = self.textures.remove(&id) {
                self.retired_textures.insert(id, texture);
            }
        }
    }

    pub fn push_command(&mut self, command: DrawCommand) {
        self.commands.push(command);
    }

    /// Descarta os comandos do frame sem desenhar (superfície indisponível).
    pub fn clear_commands(&mut self) {
        self.commands.clear();
    }

    pub fn pending_commands(&self) -> usize {
        self.commands.len()
    }

    /// Retorna [comandos pendentes, texturas, buffers].
    pub fn stats(&self) -> [u32; 3] {
        [
            self.commands.len() as u32,
            self.textures.len() as u32,
            self.buffers.len() as u32,
        ]
    }

    /// Executa os comandos pendentes em `target`, com limpeza `clear`.
    pub fn render(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::TextureView,
        surface_size: (u32, u32),
        clear: wgpu::Color,
        depth_view: &wgpu::TextureView,
    ) {
        let commands = std::mem::take(&mut self.commands);
        let (width, height) = surface_size;

        let needed = commands.len() as u64 * UNIFORM_SLOT_BYTES;
        if needed > self.uniform_capacity {
            let capacity = needed
                .next_power_of_two()
                .max(INITIAL_SLOTS * UNIFORM_SLOT_BYTES);
            self.uniform_buffer = make_uniform_buffer(device, capacity);
            self.uniform_capacity = capacity;
            self.uniform_bind_group =
                make_uniform_bind_group(device, &self.uniform_layout, &self.uniform_buffer);
        }

        if !commands.is_empty() {
            let mut bytes = vec![0u8; needed as usize];
            for (slot, command) in commands.iter().enumerate() {
                let base = slot * UNIFORM_SLOT_BYTES as usize;
                for (i, value) in command.projection.iter().enumerate() {
                    let at = base + i * 4;
                    bytes[at..at + 4].copy_from_slice(&value.to_ne_bytes());
                }
            }
            queue.write_buffer(&self.uniform_buffer, 0, &bytes);
        }

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("UZDoom-RS 2D Encoder"),
        });
        let mut fan_buffers = Vec::new();

        // Busca antes e depois de destruídos no frame.
        let buffers = &self.buffers;
        let retired_buffers = &self.retired_buffers;
        let textures = &self.textures;
        let retired_textures = &self.retired_textures;
        let find_buffer = |id: u32| buffers.get(&id).or_else(|| retired_buffers.get(&id));
        let find_texture = |id: u32| textures.get(&id).or_else(|| retired_textures.get(&id));

        for (pass_index, want_3d) in [(0u32, true), (1u32, false)] {
            let color_attachments = [Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: if pass_index == 0 { wgpu::LoadOp::Clear(clear) } else { wgpu::LoadOp::Load },
                    store: wgpu::StoreOp::Store,
                },
            })];

            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("UZDoom-RS 2D Pass"),
                color_attachments: &color_attachments,
                depth_stencil_attachment: if pass_index == 0 { Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }) } else { None },
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            for (slot, command) in commands.iter().enumerate() {
                if command.is_3d != want_3d { continue; }
                let Some(scissor) = scissor_rect(command.scissor, width, height) else {
                    continue;
                };
                let Some(vertices) = find_buffer(command.vertex_buffer) else { continue; };
                let indices = if command.indexed { find_buffer(command.index_buffer) } else { None };
                if command.indexed && indices.is_none() {
                    continue;
                }
                let texture = find_texture(command.texture)
                    .or_else(|| find_texture(WHITE_TEXTURE_ID));
                let Some(texture) = texture else {
                    continue;
                };

                pass.set_pipeline(if command.is_3d {
                    if command.model_vertex { &self.model_pipeline } else if command.indexed { &self.world_pipeline } else if command.strip { &self.world_strip_pipeline } else { &self.world_pipeline }
                } else {
                    match command.blend {
                        BlendMode::Alpha => &self.alpha_pipeline,
                        BlendMode::Additive => &self.additive_pipeline,
                    }
                });
                pass.set_bind_group(
                    0,
                    &self.uniform_bind_group,
                    &[(slot as u64 * UNIFORM_SLOT_BYTES) as u32],
                );
                pass.set_bind_group(1, &texture.bind_group, &[]);
                pass.set_vertex_buffer(0, vertices.buffer.slice(..));
                if let Some(indices) = indices {
                    pass.set_index_buffer(indices.buffer.slice(..), wgpu::IndexFormat::Uint32);
                }
                pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
                if command.indexed {
                    pass.draw_indexed(
                        command.index_offset..command.index_offset + command.index_count,
                        command.base_vertex,
                        0..1,
                    );
                } else if command.strip {
                    pass.draw(command.index_offset..command.index_offset + command.index_count, 0..1);
                } else {
                    let mut fan_indices = Vec::with_capacity(command.index_count.saturating_sub(2) as usize * 3);
                    for n in 1..command.index_count.saturating_sub(1) {
                        fan_indices.extend_from_slice(&[
                            command.index_offset,
                            command.index_offset + n,
                            command.index_offset + n + 1,
                        ]);
                    }
                    if !fan_indices.is_empty() {
                        let fan_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("UZDoom-RS Triangle Fan Indices"),
                            contents: bytemuck::cast_slice(&fan_indices),
                            usage: wgpu::BufferUsages::INDEX,
                        });
                        pass.set_index_buffer(fan_buffer.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..fan_indices.len() as u32, 0, 0..1);
                        fan_buffers.push(fan_buffer);
                    }
                }
            }
        }

        queue.submit(Some(encoder.finish()));

        // O submit já referencia esses recursos; agora podem ser liberados.
        self.retired_buffers.clear();
        self.retired_textures.clear();
    }
}

/// Converte o scissor do GL (origem inferior esquerda) para a superfície do wgpu
/// (origem superior esquerda). Sem scissor, usa a superfície inteira.
fn scissor_rect(scissor: Option<[i32; 4]>, width: u32, height: u32) -> Option<[u32; 4]> {
    let (w, h) = (width as i32, height as i32);
    let Some([x, y, sw, sh]) = scissor else {
        return Some([0, 0, width, height]);
    };

    let left = x.clamp(0, w);
    let right = (x + sw).clamp(0, w);
    let top = (h - (y + sh)).clamp(0, h);
    let bottom = (h - y).clamp(0, h);

    if right <= left || bottom <= top {
        return None;
    }
    Some([
        left as u32,
        top as u32,
        (right - left) as u32,
        (bottom - top) as u32,
    ])
}

fn make_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    blend: wgpu::BlendState,
    label: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: VERTEX_STRIDE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &VERTEX_ATTRIBUTES,
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn make_model_pipeline(device:&wgpu::Device, shader:&wgpu::ShaderModule, layout:&wgpu::PipelineLayout, format:wgpu::TextureFormat)->wgpu::RenderPipeline {
 device.create_render_pipeline(&wgpu::RenderPipelineDescriptor{label:Some("UZDoom-RS MD3 Pipeline"),layout:Some(layout),vertex:wgpu::VertexState{module:shader,entry_point:Some("vs_model"),compilation_options:wgpu::PipelineCompilationOptions::default(),buffers:&[Some(wgpu::VertexBufferLayout{array_stride:44,step_mode:wgpu::VertexStepMode::Vertex,attributes:&wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2,2=>Uint32]})]},fragment:Some(wgpu::FragmentState{module:shader,entry_point:Some("fs_main"),compilation_options:wgpu::PipelineCompilationOptions::default(),targets:&[Some(wgpu::ColorTargetState{format,blend:Some(ALPHA_BLEND),write_mask:wgpu::ColorWrites::ALL})]}),primitive:wgpu::PrimitiveState::default(),depth_stencil:None,multisample:wgpu::MultisampleState::default(),multiview_mask:None,cache:None})
}

fn make_world_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("UZDoom-RS 3D Pipeline"), layout: Some(layout),
        vertex: wgpu::VertexState { module: shader, entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout { array_stride: VERTEX3D_STRIDE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &[wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
                    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 12, shader_location: 1 }] })] },
        fragment: Some(wgpu::FragmentState { module: shader, entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: Some(ALPHA_BLEND), write_mask: wgpu::ColorWrites::ALL })] }),
        primitive: wgpu::PrimitiveState::default(), depth_stencil: Some(wgpu::DepthStencilState { format: wgpu::TextureFormat::Depth24Plus, depth_write_enabled: Some(true), depth_compare: Some(wgpu::CompareFunction::Less), stencil: wgpu::StencilState::default(), bias: wgpu::DepthBiasState::default() }),
        multisample: wgpu::MultisampleState::default(), multiview_mask: None, cache: None,
    })
}

fn make_world_strip_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("UZDoom-RS 3D Strip Pipeline"), layout: Some(layout),
        vertex: wgpu::VertexState { module: shader, entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout { array_stride: VERTEX3D_STRIDE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &[wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
                    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 12, shader_location: 1 }] })] },
        fragment: Some(wgpu::FragmentState { module: shader, entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState { format, blend: Some(ALPHA_BLEND), write_mask: wgpu::ColorWrites::ALL })] }),
        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, cull_mode: None, ..Default::default() },
        depth_stencil: Some(wgpu::DepthStencilState { format: wgpu::TextureFormat::Depth24Plus, depth_write_enabled: Some(true), depth_compare: Some(wgpu::CompareFunction::Less), stencil: wgpu::StencilState::default(), bias: wgpu::DepthBiasState::default() }), multisample: wgpu::MultisampleState::default(), multiview_mask: None, cache: None,
    })
}

fn make_buffer(device: &wgpu::Device, kind: BufferKind, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("UZDoom-RS 2D Buffer"),
        size: size.max(4),
        usage: kind.usage(),
        mapped_at_creation: false,
    })
}

fn make_uniform_buffer(device: &wgpu::Device, capacity: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("UZDoom-RS 2D Projection Uniforms"),
        size: capacity,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Com offset dinâmico, o binding precisa ter tamanho fixo (a matriz),
/// senão a faixa passa do fim do buffer.
fn make_uniform_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("UZDoom-RS 2D Uniform Bind Group"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer,
                offset: 0,
                size: wgpu::BufferSize::new(PROJECTION_BYTES),
            }),
        }],
    })
}

fn make_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> GpuTexture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("UZDoom-RS 2D Texture"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });

    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );

    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("UZDoom-RS 2D Texture Bind Group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    });

    GpuTexture {
        _texture: texture,
        bind_group,
    }
}
