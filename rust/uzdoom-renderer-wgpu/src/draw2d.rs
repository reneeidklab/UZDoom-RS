//! Renderer 2D e 3D do backend wgpu.
//!
//! O C++ registra buffers e texturas, e grava comandos de desenho indexados
//! durante a UZDoom. Cada comando guarda o estado de profundidade e o limiar
//! de alpha que estavam ativos quando foi gravado. `render` executa todos os
//! comandos pendentes num único render pass por etapa, com a cor de limpeza.

use std::collections::HashMap;
use wgpu::util::DeviceExt;

/// Bytes do uniform por comando: matriz de projeção + view (128) e limiar de alpha (16).
const PROJECTION_BYTES: u64 = 288;
/// Offset da matriz de modelo dentro do uniform (depois do limiar, alinhado a 16).
const MODEL_OFFSET: usize = 144;
/// Bytes ocupados pelas duas matrizes 4x4 no início do uniform.
const MATRIX_BYTES: usize = 128;
/// Passo do offset dinâmico do uniform (alinhamento típico do wgpu).
const UNIFORM_SLOT_BYTES: u64 = 512;
const INITIAL_SLOTS: u64 = 256;
/// Textura 0 é branca 1x1: usada quando o comando não tem textura.
const WHITE_TEXTURE_ID: u32 = 0;
/// Marca em `index_buffer` um desenho de lista de triângulos sem índices (DT_Triangles).
pub const LIST_MARK: u32 = u32::MAX;
/// Marca em `index_buffer` um desenho de céu (FSkyVertex, stride 36).
pub const SKY_MARK: u32 = u32::MAX - 1;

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

/// Estado 3D capturado por comando. Os campos seguem a engine:
/// `depth_func` usa EDepthFunc (0 = Less, 1 = LEqual, 2 = Always).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RenderState3D {
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_func: u32,
    pub alpha_threshold: f32,
    /// Matriz de modelo (16 floats, coluna). Identidade para mundo e sprites.
    pub model: [f32; 16],
    /// Nível de luz do setor (0..1, como uLightLevel). Negativo = sem luz de setor.
    pub light_level: f32,
    /// uGlobVis do viewpoint (visibilidade global do mapa).
    pub glob_vis: f32,
    /// uPalLightLevels do viewpoint (modo de luz e quantização).
    pub pal_light: u32,
    /// Cor do vértice (uVertexColor da engine).
    pub vertex_color: [f32; 4],
    /// Id do buffer de luzes da engine na GPU (0 = nenhum).
    pub light_buffer: u32,
    /// uLightIndex: início das luzes deste desenho no buffer (-1 = nenhuma).
    pub light_index: i32,
    /// uDynLightColor do desenho (cor fixa somada à luz).
    pub dyn_light: [f32; 3],
    /// Posição da câmera no mundo (uCameraPos).
    pub camera: [f32; 3],
}

impl Default for RenderState3D {
    fn default() -> Self {
        Self {
            depth_test: true,
            depth_write: true,
            depth_func: 0,
            alpha_threshold: 0.5,
            model: [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
            light_level: -1.0,
            glob_vis: 1.0,
            pal_light: 0,
            vertex_color: [1.0, 1.0, 1.0, 1.0],
            light_buffer: 0,
            light_index: -1,
            dyn_light: [0.0; 3],
            camera: [0.0; 3],
        }
    }
}

impl RenderState3D {
    /// Escrita efetiva: a GL só escreve profundidade com o teste ligado.
    fn writes(&self) -> bool {
        self.depth_test && self.depth_write
    }

    /// Índice da função de comparação efetiva (0 Less, 1 LEqual, 2 Always).
    fn compare_index(&self) -> u8 {
        if !self.depth_test {
            return 2;
        }
        match self.depth_func {
            1 => 1,
            2 => 2,
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Kind3D {
    World,
    Strip,
    Model,
    Sky,
    SkyStrip,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct PipeKey3D {
    kind: Kind3D,
    writes: bool,
    compare: u8,
}

fn compare_from_index(index: u8) -> wgpu::CompareFunction {
    match index {
        1 => wgpu::CompareFunction::LessEqual,
        2 => wgpu::CompareFunction::Always,
        _ => wgpu::CompareFunction::Less,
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
    /// Linhas 2D (automapa, DT_Lines).
    line_pipeline: wgpu::RenderPipeline,
    /// Layout do buffer de luzes (storage read-only, grupo 2).
    light_layout: wgpu::BindGroupLayout,
    /// Bind group vazio, usado quando o comando não tem luzes.
    dummy_light_group: wgpu::BindGroup,
    /// Pipelines 3D criados sob demanda para cada combinação de estado.
    pipelines_3d: HashMap<PipeKey3D, wgpu::RenderPipeline>,
    pipeline_layout: wgpu::PipelineLayout,
    world_shader: wgpu::ShaderModule,
    format: wgpu::TextureFormat,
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
    /// Estado 3D de cada comando pendente (mesmo índice de `commands`).
    command_states: Vec<RenderState3D>,
    /// Estado atual, copiado para cada comando ao ser registrado.
    state: RenderState3D,
    /// Padrão de índices de fan compartilhado: triângulo k = [0, k, k+1].
    /// Capacidade em triângulos. Criado uma vez e reaproveitado, sem alocar por frame.
    fan_index: Option<(wgpu::Buffer, u32)>,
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
                // Vertex e fragment: o fragment lê o limiar de alpha do mesmo uniform (discard no draw3d).
                visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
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

        let light_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("UZDoom-RS Light Layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let dummy_lights = make_buffer(device, BufferKind::Data, 16);
        let dummy_light_group = light_group(device, &light_layout, &dummy_lights);

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("UZDoom-RS 2D Pipeline Layout"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&texture_layout), Some(&light_layout)],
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
        let line_pipeline = make_line_pipeline(device, &shader, &pipeline_layout, format);
        let world_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("UZDoom-RS 3D Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/draw3d.wgsl").into()),
        });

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
            line_pipeline,
            light_layout,
            dummy_light_group,
            pipelines_3d: HashMap::new(),
            pipeline_layout,
            world_shader,
            format,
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
            command_states: Vec::new(),
            state: RenderState3D::default(),
            fan_index: None,
        }
    }

    fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn create_buffer(&mut self, device: &wgpu::Device, kind: BufferKind, size: u64) -> u32 {
        // Buffer maior que o limite do device seria inválido e derrubaria o frame inteiro.
        // Retorna 0 (id nulo): o C++ ignora desenhos com esse buffer.
        if size > device.limits().max_buffer_size {
            eprintln!("UZDoom-RS wgpu: buffer de {size} bytes excede o limite de {} bytes", device.limits().max_buffer_size);
            return 0;
        }
        let Some(buffer) = checked(device, || make_buffer(device, kind, size)) else {
            eprintln!("UZDoom-RS wgpu: falha ao criar buffer de {size} bytes (memória insuficiente?)");
            return 0;
        };
        let id = self.alloc_id();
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
        let Some(texture) = checked(device, || {
            make_texture(device, queue, &self.texture_layout, &self.sampler, width, height, rgba)
        }) else {
            eprintln!("UZDoom-RS wgpu: falha ao criar textura {width}x{height} (memória insuficiente?)");
            return 0;
        };
        let id = self.alloc_id();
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

    /// Atualiza o estado 3D usado pelos próximos comandos.
    pub fn set_render_state(&mut self, state: RenderState3D) {
        self.state = RenderState3D {
            // Limiar inválido (NaN ou fora de 0..1) descartaria todo o 3D: usa o padrão.
            alpha_threshold: if state.alpha_threshold.is_finite() { state.alpha_threshold.clamp(0.0, 1.0) } else { 0.5 },
            ..state
        };
    }

    pub fn push_command(&mut self, command: DrawCommand) {
        self.commands.push(command);
        self.command_states.push(self.state);
    }

    /// Descarta os comandos do frame sem desenhar (superfície indisponível).
    pub fn clear_commands(&mut self) {
        self.commands.clear();
        self.command_states.clear();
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

    fn build_3d(&self, device: &wgpu::Device, key: PipeKey3D) -> wgpu::RenderPipeline {
        let func = compare_from_index(key.compare);
        match key.kind {
            Kind3D::World => make_world_pipeline(
                device,
                &self.world_shader,
                &self.pipeline_layout,
                self.format,
                key.writes,
                func,
            ),
            Kind3D::Strip => make_world_strip_pipeline(
                device,
                &self.world_shader,
                &self.pipeline_layout,
                self.format,
                key.writes,
                func,
            ),
            Kind3D::Sky => make_sky_pipeline(device, &self.world_shader, &self.pipeline_layout, self.format, key.writes, func, false),
            Kind3D::SkyStrip => make_sky_pipeline(device, &self.world_shader, &self.pipeline_layout, self.format, key.writes, func, true),
            Kind3D::Model => make_model_pipeline(
                device,
                &self.world_shader,
                &self.pipeline_layout,
                self.format,
                key.writes,
                func,
            ),
        }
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
        let states = std::mem::take(&mut self.command_states);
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
                let threshold_at = base + MATRIX_BYTES;
                bytes[threshold_at..threshold_at + 4]
                    .copy_from_slice(&states[slot].alpha_threshold.to_ne_bytes());
                let model_at = base + MODEL_OFFSET;
                for (i, value) in states[slot].model.iter().enumerate() {
                    let at = model_at + i * 4;
                    bytes[at..at + 4].copy_from_slice(&value.to_ne_bytes());
                }
                // Luz: x = nível do setor, y = globVis (vec4 em 208). Modo de luz (u32) em 224.
                // Cor do vértice em 240.
                let st = &states[slot];
                let light_at = base + 208;
                bytes[light_at..light_at + 4].copy_from_slice(&st.light_level.to_ne_bytes());
                bytes[light_at + 4..light_at + 8].copy_from_slice(&st.glob_vis.to_ne_bytes());
                let pal_at = base + 224;
                bytes[pal_at..pal_at + 4].copy_from_slice(&st.pal_light.to_ne_bytes());
                for (i, value) in st.vertex_color.iter().enumerate() {
                    let at = base + 240 + i * 4;
                    bytes[at..at + 4].copy_from_slice(&value.to_ne_bytes());
                }
                // Luz dinâmica: xyz = uDynLightColor, w = uLightIndex (como f32).
                let dyn_at = base + 256;
                for (i, value) in st.dyn_light.iter().enumerate() {
                    let at = dyn_at + i * 4;
                    bytes[at..at + 4].copy_from_slice(&value.to_ne_bytes());
                }
                let index_value = st.light_index as f32;
                bytes[dyn_at + 12..dyn_at + 16].copy_from_slice(&index_value.to_ne_bytes());
                // Câmera no mundo (uCameraPos), em 272.
                let cam_at = base + 272;
                for (i, value) in st.camera.iter().enumerate() {
                    let at = cam_at + i * 4;
                    bytes[at..at + 4].copy_from_slice(&value.to_ne_bytes());
                }
            }
            queue.write_buffer(&self.uniform_buffer, 0, &bytes);
        }

        // Garante que todo pipeline 3D necessário exista antes de gravar o pass.
        for (i, command) in commands.iter().enumerate() {
            if !command.is_3d {
                continue;
            }
            let key = pipe_key_for(command, &states[i]);
            if !self.pipelines_3d.contains_key(&key) {
                let pipeline = self.build_3d(device, key);
                self.pipelines_3d.insert(key, pipeline);
            }
        }

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("UZDoom-RS 2D Encoder"),
        });
        // Buffer de fan compartilhado: cresce só quando precisa (dobrando a capacidade).
        let max_fan = commands
            .iter()
            .filter(|c| !c.indexed && !c.strip && c.index_buffer != LIST_MARK)
            .map(|c| c.index_count.saturating_sub(2))
            .max()
            .unwrap_or(0);
        let current_cap = self.fan_index.as_ref().map_or(0, |(_, cap)| *cap);
        if max_fan > current_cap {
            let cap = max_fan.max(current_cap * 2).max(256);
            let mut data: Vec<u32> = Vec::with_capacity(cap as usize * 3);
            for k in 1..=cap {
                data.extend_from_slice(&[0, k, k + 1]);
            }
            let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("UZDoom-RS Fan Index Pattern"),
                contents: bytemuck::cast_slice(&data),
                usage: wgpu::BufferUsages::INDEX,
            });
            self.fan_index = Some((buffer, cap));
        }

        // Um bind group por buffer de luzes em uso (normalmente um só por frame).
        let mut light_groups: HashMap<u32, wgpu::BindGroup> = HashMap::new();
        for state in states.iter() {
            let id = state.light_buffer;
            if id != 0 && !light_groups.contains_key(&id) {
                if let Some(gpu) = self.buffers.get(&id) {
                    light_groups.insert(id, light_group(device, &self.light_layout, &gpu.buffer));
                }
            }
        }

        // Busca antes e depois de destruídos no frame.
        let buffers = &self.buffers;
        let retired_buffers = &self.retired_buffers;
        let textures = &self.textures;
        let retired_textures = &self.retired_textures;
        let pipelines_3d = &self.pipelines_3d;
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
                if let Some(ib) = indices {
                    // Desenho fora do buffer de índices invalidaria o frame inteiro (tela preta).
                    if (command.index_offset as u64 + command.index_count as u64) * 4 > ib.size {
                        continue;
                    }
                }
                if command.indexed && indices.is_none() {
                    continue;
                }
                let texture = find_texture(command.texture)
                    .or_else(|| find_texture(WHITE_TEXTURE_ID));
                let Some(texture) = texture else {
                    continue;
                };

                if command.is_3d {
                    let key = pipe_key_for(command, &states[slot]);
                    let Some(pipeline) = pipelines_3d.get(&key) else { continue; };
                    pass.set_pipeline(pipeline);
                } else {
                    pass.set_pipeline(if command.strip {
                        &self.line_pipeline
                    } else {
                        match command.blend {
                            BlendMode::Alpha => &self.alpha_pipeline,
                            BlendMode::Additive => &self.additive_pipeline,
                        }
                    });
                }
                pass.set_bind_group(
                    0,
                    &self.uniform_bind_group,
                    &[(slot as u64 * UNIFORM_SLOT_BYTES) as u32],
                );
                pass.set_bind_group(1, &texture.bind_group, &[]);
                let light = light_groups
                    .get(&states[slot].light_buffer)
                    .unwrap_or(&self.dummy_light_group);
                pass.set_bind_group(2, light, &[]);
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
                } else if command.index_buffer == LIST_MARK {
                    // Lista de triângulos: a faixa de vértices já é a sequência correta.
                    pass.draw(command.index_offset..command.index_offset + command.index_count, 0..1);
                } else if let Some((fan_buffer, _)) = &self.fan_index {
                    // Fan sem índices próprios: usa o padrão compartilhado, com base no primeiro vértice.
                    let tris = command.index_count.saturating_sub(2);
                    if tris > 0 {
                        pass.set_index_buffer(fan_buffer.slice(..), wgpu::IndexFormat::Uint32);
                        pass.draw_indexed(0..tris * 3, command.index_offset as i32, 0..1);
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

fn kind_for(command: &DrawCommand) -> Kind3D {
    if command.index_buffer == SKY_MARK {
        return if command.strip { Kind3D::SkyStrip } else { Kind3D::Sky };
    }
    if command.model_vertex {
        Kind3D::Model
    } else if command.indexed {
        Kind3D::World
    } else if command.strip {
        Kind3D::Strip
    } else {
        Kind3D::World
    }
}

fn pipe_key_for(command: &DrawCommand, state: &RenderState3D) -> PipeKey3D {
    PipeKey3D {
        kind: kind_for(command),
        writes: state.writes(),
        compare: state.compare_index(),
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

/// Estado de profundidade de um pipeline 3D. Usa sempre Depth24Plus, o mesmo
/// formato do depth buffer do render pass.
fn depth_stencil_for(writes: bool, func: wgpu::CompareFunction) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: wgpu::TextureFormat::Depth24Plus,
        depth_write_enabled: Some(writes),
        depth_compare: Some(func),
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState::default(),
    }
}

fn make_model_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    writes: bool,
    func: wgpu::CompareFunction,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("UZDoom-RS MD3 Pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_model"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            // FModelVertex: pos (0), uv (12), packedNormal (20), 44 bytes no total.
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 44,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2,2=>Uint32],
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(ALPHA_BLEND),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(depth_stencil_for(writes, func)),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn make_world_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    writes: bool,
    func: wgpu::CompareFunction,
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
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(depth_stencil_for(writes, func)),
        multisample: wgpu::MultisampleState::default(), multiview_mask: None, cache: None,
    })
}

fn make_world_strip_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    writes: bool,
    func: wgpu::CompareFunction,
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
        depth_stencil: Some(depth_stencil_for(writes, func)),
        multisample: wgpu::MultisampleState::default(), multiview_mask: None, cache: None,
    })
}

/// Pipeline de linhas 2D (automapa): mesma mistura alpha, topologia LineList.
fn make_line_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("UZDoom-RS 2D Line Pipeline"),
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
                blend: Some(ALPHA_BLEND),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::LineList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// Pipeline do céu (FSkyVertex, stride 36: pos, uv, lu/lv/lindex, cor). Usa depth clip
/// control quando o device suporta: sem isso o céu é cortado no far plane e some.
fn make_sky_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    writes: bool,
    func: wgpu::CompareFunction,
    strip: bool,
) -> wgpu::RenderPipeline {
    let unclipped = device.features().contains(wgpu::Features::DEPTH_CLIP_CONTROL);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("UZDoom-RS Sky Pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 36,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2],
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(ALPHA_BLEND),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: if strip {
                wgpu::PrimitiveTopology::TriangleStrip
            } else {
                wgpu::PrimitiveTopology::TriangleList
            },
            cull_mode: None,
            unclipped_depth: unclipped,
            ..Default::default()
        },
        depth_stencil: Some(depth_stencil_for(writes, func)),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// Bind group do buffer de luzes (storage read-only).
fn light_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, buffer: &wgpu::Buffer) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("UZDoom-RS Light Bind Group"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    })
}

/// Cria um recurso dentro de error scopes. Se a criação gerar erro de validação ou falta de
/// memória, devolve None: o recurso não é registrado, então não falha em todo frame.
fn checked<T>(device: &wgpu::Device, create: impl FnOnce() -> T) -> Option<T> {
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let out_of_memory_scope = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let value = create();
    // Escopos aninhados: fecha o de memória (empilhado por último) antes do de validação.
    let out_of_memory = pollster::block_on(out_of_memory_scope.pop());
    let validation = pollster::block_on(validation.pop());
    if out_of_memory.is_some() || validation.is_some() {
        None
    } else {
        Some(value)
    }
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

/// Com offset dinâmico, o binding precisa ter tamanho fixo (matrizes + limiar),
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
