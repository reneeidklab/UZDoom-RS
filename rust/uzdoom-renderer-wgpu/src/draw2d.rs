//! Renderer 2D e 3D do backend wgpu.
//!
//! O C++ registra buffers e texturas, e grava comandos de desenho indexados
//! durante a UZDoom. Cada comando guarda o estado de profundidade, stencil,
//! máscara de cor, blend (render style) e recortes que estavam ativos quando
//! foi gravado. `render` executa todos os comandos pendentes num único render
//! pass por etapa.

use std::collections::HashMap;
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;

const DRAW_BYTES: u64 = 144;
const FRAME_BYTES: u64 = 224;
const INITIAL_SLOTS: u64 = 256;
/// Textura 0 é branca 1x1: usada quando o comando não tem textura.
const WHITE_TEXTURE_ID: u32 = 0;
/// Marca em `index_buffer` um desenho de lista de triângulos sem índices (DT_Triangles).
pub const LIST_MARK: u32 = u32::MAX;
/// Marca em `index_buffer` um desenho de céu (FSkyVertex, stride 36).
pub const SKY_MARK: u32 = u32::MAX - 1;
/// Marca em `index_buffer` uma limpeza de profundidade/stencil. `index_offset` guarda os alvos:
/// bit 0 = profundidade (para 1.0), bit 1 = stencil (para 0).
pub const CLEAR_MARK: u32 = u32::MAX - 2;

/// Blend padrão (alpha), empacotado: src = SrcAlpha (2), dst = OneMinusSrcAlpha (3), op = Add (1).
/// Formato do `blend` de RenderState3D: bits 0..8 = fator de origem, 8..16 = fator de destino,
/// 16..24 = operação. Os índices de fator seguem a tabela blendstyles do GL (ver `blend_factor`).
pub const DEFAULT_BLEND: u32 = 2 | (3 << 8) | (1 << 16);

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

/// Fator de blend a partir do índice da tabela blendstyles do GL (gl_renderstate.cpp).
fn blend_factor(index: u32) -> wgpu::BlendFactor {
    match index {
        1 => wgpu::BlendFactor::One,
        2 => wgpu::BlendFactor::SrcAlpha,
        3 => wgpu::BlendFactor::OneMinusSrcAlpha,
        4 => wgpu::BlendFactor::Src,
        5 => wgpu::BlendFactor::OneMinusSrc,
        6 => wgpu::BlendFactor::Dst,
        7 => wgpu::BlendFactor::OneMinusDst,
        8 => wgpu::BlendFactor::DstAlpha,
        9 => wgpu::BlendFactor::OneMinusDstAlpha,
        _ => wgpu::BlendFactor::Zero,
    }
}

/// Estado de blend de um pipeline 3D a partir do valor empacotado em `RenderState3D::blend`.
/// Igual ao GL: a mesma função de blend vale para cor e alpha (glBlendFunc / glBlendEquation).
fn blend_state_for(packed: u32) -> wgpu::BlendState {
    let component = wgpu::BlendComponent {
        src_factor: blend_factor(packed & 0xff),
        dst_factor: blend_factor((packed >> 8) & 0xff),
        operation: match (packed >> 16) & 0xff {
            2 => wgpu::BlendOperation::Subtract,
            3 => wgpu::BlendOperation::ReverseSubtract,
            _ => wgpu::BlendOperation::Add,
        },
    };
    wgpu::BlendState { color: component, alpha: component }
}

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
    /// Teste de stencil ativo. Falso = o stencil não é testado (sempre passa).
    pub stencil_test: bool,
    /// Operação no stencil quando o desenho passa: 0 Keep, 1 Incrementa, 2 Decrementa.
    pub stencil_op: u32,
    /// Valor de referência do teste de stencil (stencilValue + offs, como no GL).
    pub stencil_ref: u32,
    /// Máscara de cor: bits 1 = R, 2 = G, 4 = B, 8 = A. 15 = todas.
    pub color_mask: u32,
    /// Profundidade forçada em 1.0 (glDepthRange(1,1)).
    pub depth_far: bool,
    /// Faixa de translucidez (uClipSplit): y mínimo e máximo.
    pub clip_split: [f32; 2],
    /// Plano de clipe de altura (uClipHeight, uClipHeightDirection). Direção 0 = sem plano.
    pub clip_height: [f32; 2],
    /// Linha de clipe de portal de linha e espelho (uClipLine).
    pub clip_line: [f32; 4],
    /// Blend do render style (RenderStyle do GL), empacotado. Ver `DEFAULT_BLEND`.
    pub blend: u32,
    pub next_vertex: i32,
    pub interpolation: f32,
    /// Base de ossos (uBoneIndexBase): primeiro osso do desenho no buffer. -1 = sem skinning.
    pub bone_base: i32,
    /// Buffer de ossos da engine na GPU (0 = nenhum).
    pub bone_buffer: u32,
    pub material_layers: [u32; 8],
    pub material_flags: u32,
    pub glossiness: f32,
    pub specular_level: f32,
    pub detail_scale: [f32; 2],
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
            stencil_test: false,
            stencil_op: 0,
            stencil_ref: 0,
            color_mask: 15,
            depth_far: false,
            clip_split: [-1000000.0, 1000000.0],
            clip_height: [0.0, 0.0],
            clip_line: [-10000000.0, 0.0, 0.0, 0.0],
            blend: DEFAULT_BLEND,
            next_vertex: -1,
            interpolation: 0.0,
            bone_base: -1,
            bone_buffer: 0,
            material_layers: [0; 8],
            material_flags: 0,
            glossiness: 0.0,
            specular_level: 0.0,
            detail_scale: [1.0, 1.0],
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

    /// Modo de stencil da chave de pipeline (ver `PipeKey3D::stencil`).
    fn stencil_mode(&self) -> u8 {
        if !self.stencil_test {
            return 0;
        }
        match self.stencil_op {
            1 => 2,
            2 => 3,
            _ => 1,
        }
    }

    /// Modo de máscara de cor da chave de pipeline (ver `PipeKey3D::color`).
    fn color_mode(&self) -> u8 {
        match self.color_mask & 15 {
            0 => 0,
            8 => 2,
            _ => 1,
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
    Clear,
}

/// Chave de pipeline 3D. Cada combinação gera um pipeline próprio, criado sob demanda.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct PipeKey3D {
    kind: Kind3D,
    writes: bool,
    compare: u8,
    /// 0 = sem teste de stencil; 1 = igual/mantém; 2 = igual/incrementa;
    /// 3 = igual/decrementa; 4 = sempre/substitui pela referência (limpeza).
    stencil: u8,
    /// 0 = nenhuma cor; 1 = tudo; 2 = só alpha.
    color: u8,
    /// Blend empacotado (ver `DEFAULT_BLEND`).
    blend: u32,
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
    world_bind_group: wgpu::BindGroup,
}

#[derive(Default, Debug, Clone, Copy)]
pub struct RenderStats {
    pub commands: usize,
    pub draws: usize,
    pub pipeline_changes: usize,
    pub instances: usize,
    pub buffer_writes: usize,
    /// Desenhos descartados pelo culling por frustum neste frame.
    pub culled: usize,
}

pub struct Renderer2D {
    pub last_stats: RenderStats,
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
    /// Layout do pipeline de modelo: os quatro grupos do 2D/mundo mais o grupo 4 (ossos).
    model_pipeline_layout: wgpu::PipelineLayout,
    bone_layout: wgpu::BindGroupLayout,
    /// Bind group de ossos vazio, usado quando o desenho não tem skinning.
    dummy_bone_group: wgpu::BindGroup,
    /// Bind group por buffer de ossos, mantido entre frames. Invalidado em resize e destroy.
    bone_cache: HashMap<u32, wgpu::BindGroup>,
    world_shader: wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    uniform_layout: wgpu::BindGroupLayout,
    texture_layout: wgpu::BindGroupLayout,
    material_cache: HashMap<(u32, [u32; 8]), wgpu::BindGroup>,
    sampler: wgpu::Sampler,
    world_sampler: wgpu::Sampler,
    texture_filter: i32,
    uniform_buffer: wgpu::Buffer,
    uniform_stride: u64,
    frame_stride: u64,
    frame_layout: wgpu::BindGroupLayout,
    frame_buffer: wgpu::Buffer,
    frame_groups: Vec<wgpu::BindGroup>,
    frame_capacity: u64,
    instance_buffer: wgpu::Buffer,
    instance_capacity: u64,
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
    /// Esfera local (centro xyz, raio em w) de cada comando pendente, ou None se não tem bounds.
    /// Mesmo índice de `commands`.
    command_bounds: Vec<Option<[f32; 4]>>,
    /// Estado atual, copiado para cada comando ao ser registrado.
    state: RenderState3D,
    /// Padrão de índices de fan compartilhado: triângulo k = [0, k, k+1].
    /// Capacidade em triângulos. Criado uma vez e reaproveitado, sem alocar por frame.
    fan_index: Option<(wgpu::Buffer, u32)>,
    /// Bind group por buffer de luzes, mantido entre frames. Invalidado em resize e destroy.
    light_cache: HashMap<u32, wgpu::BindGroup>,
    /// Área de escrita reaproveitada para os uniforms do frame.
    uniform_staging: Vec<u8>,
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

        let alignment = u64::from(device.limits().min_uniform_buffer_offset_alignment);
        let align = |n: u64| n.div_ceil(alignment) * alignment;
        let uniform_stride = align(DRAW_BYTES);
        let frame_stride = align(FRAME_BYTES);
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Frame uniform layout"), entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0, visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false, min_binding_size: wgpu::BufferSize::new(FRAME_BYTES) }, count: None,
            }],
        });
        let mut texture_entries = vec![
            wgpu::BindGroupLayoutEntry {
                binding: 0, visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1, visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), count: None,
            },
        ];
        for binding in 2..10 {
            texture_entries.push(wgpu::BindGroupLayoutEntry {
                binding, visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2, multisampled: false }, count: None,
            });
        }
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("UZDoom-RS 2D Texture Layout"),
            entries: &texture_entries,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("UZDoom-RS 2D Sampler"),
            lod_max_clamp: 0.0,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            ..Default::default()
        });

        let world_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("World texture sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 16,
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
            bind_group_layouts: &[Some(&uniform_layout), Some(&texture_layout), Some(&light_layout), Some(&frame_layout)],
            immediate_size: 0,
        });

        // Ossos (skinning do IQM): grupo 4, só no pipeline de modelo. O buffer é o BoneBuffer da engine.
        let bone_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("UZDoom-RS Bone Layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let dummy_bones = make_buffer(device, BufferKind::Data, 64);
        let dummy_bone_group = bone_group(device, &bone_layout, &dummy_bones);
        let model_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("UZDoom-RS Model Pipeline Layout"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&texture_layout), Some(&light_layout), Some(&frame_layout), Some(&bone_layout)],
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

        let uniform_capacity = uniform_stride * INITIAL_SLOTS;
        let frame_capacity = frame_stride * INITIAL_SLOTS;
        let frame_buffer = make_uniform_buffer(device, frame_capacity);
        let uniform_buffer = make_uniform_buffer(device, uniform_capacity);
        let uniform_bind_group =
            make_uniform_bind_group(device, &uniform_layout, &uniform_buffer);

        let mut textures = HashMap::new();
        let white = make_texture(
            device,
            queue,
            &texture_layout,
            &sampler,
            &world_sampler,
            false, false,
            1,
            1,
            &[255, 255, 255, 255],
        );
        textures.insert(WHITE_TEXTURE_ID, white);

        Self {
            last_stats: RenderStats::default(),
            alpha_pipeline,
            additive_pipeline,
            line_pipeline,
            light_layout,
            dummy_light_group,
            pipelines_3d: HashMap::new(),
            pipeline_layout,
            model_pipeline_layout,
            bone_layout,
            dummy_bone_group,
            bone_cache: HashMap::new(),
            world_shader,
            format,
            uniform_layout,
            texture_layout,
            material_cache: HashMap::new(),
            sampler,
            world_sampler,
            texture_filter: -1,
            uniform_buffer,
            uniform_stride, frame_stride, frame_layout, frame_buffer,
            frame_groups: Vec::new(), frame_capacity,
            instance_buffer: make_instance_buffer(device, INITIAL_SLOTS * 64),
            instance_capacity: INITIAL_SLOTS * 64,
            uniform_capacity,
            uniform_bind_group,
            buffers: HashMap::new(),
            textures,
            retired_buffers: HashMap::new(),
            retired_textures: HashMap::new(),
            next_id: 1,
            commands: Vec::new(),
            command_states: Vec::new(),
            command_bounds: Vec::new(),
            state: RenderState3D::default(),
            fan_index: None,
            light_cache: HashMap::new(),
            uniform_staging: Vec::new(),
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
        self.light_cache.remove(&id);
        self.bone_cache.remove(&id);
        if let Some(gpu) = self.buffers.get_mut(&id) {
            gpu.buffer = make_buffer(device, gpu.kind, size);
            gpu.size = size;
        }
    }

    pub fn destroy_buffer(&mut self, id: u32) {
        self.light_cache.remove(&id);
        self.bone_cache.remove(&id);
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
            make_texture(device, queue, &self.texture_layout, &self.sampler, &self.world_sampler, false, false, width, height, rgba)
        }) else {
            eprintln!("UZDoom-RS wgpu: falha ao criar textura {width}x{height} (memória insuficiente?)");
            return 0;
        };
        let id = self.alloc_id();
        self.textures.insert(id, texture);
        id
    }

    pub fn create_bgra_texture(&mut self, device: &wgpu::Device, queue: &wgpu::Queue,
        width: u32, height: u32, pixels: &[u8], mipmap: bool) -> u32 {
        let Some(texture) = checked(device, || make_texture(device, queue, &self.texture_layout,
            &self.sampler, &self.world_sampler, true, mipmap, width, height, pixels)) else { return 0; };
        let id = self.alloc_id();
        self.textures.insert(id, texture);
        id
    }

    pub fn destroy_texture(&mut self, id: u32) {
        if id != WHITE_TEXTURE_ID {
            self.material_cache.clear();
            if let Some(texture) = self.textures.remove(&id) {
                self.retired_textures.insert(id, texture);
            }
        }
    }

    /// Atualiza o estado 3D usado pelos próximos comandos.
    pub fn set_texture_filter(&mut self, device: &wgpu::Device, filter: i32) {
        let filter = if (0..=6).contains(&filter) { filter } else { 6 };
        if filter == self.texture_filter { return; }
        self.material_cache.clear();
        // Match the seven OpenGL minification, magnification and mip modes.
        let nearest = wgpu::FilterMode::Nearest;
        let linear = wgpu::FilterMode::Linear;
        let (min, mag, mip, lod) = match filter {
            0 => (nearest, nearest, wgpu::MipmapFilterMode::Nearest, 0.0),
            1 => (nearest, nearest, wgpu::MipmapFilterMode::Nearest, 32.0),
            2 => (linear, linear, wgpu::MipmapFilterMode::Nearest, 0.0),
            3 => (linear, linear, wgpu::MipmapFilterMode::Nearest, 32.0),
            4 => (linear, linear, wgpu::MipmapFilterMode::Linear, 32.0),
            5 => (nearest, nearest, wgpu::MipmapFilterMode::Linear, 32.0),
            _ => (linear, nearest, wgpu::MipmapFilterMode::Linear, 32.0),
        };
        self.world_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("World texture sampler"), min_filter: min, mag_filter: mag,
            mipmap_filter: mip, lod_max_clamp: lod,
            address_mode_u: wgpu::AddressMode::Repeat, address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat, ..Default::default()
        });
        for texture in self.textures.values_mut().chain(self.retired_textures.values_mut()) {
            let view = texture._texture.create_view(&Default::default());
            texture.world_bind_group = material_group(device, &self.texture_layout, &self.world_sampler, &view, &[&view; 8]);
        }
        self.texture_filter = filter;
    }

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
        self.command_bounds.push(None);
    }

    /// Como `push_command`, mas com a esfera do modelo (centro xyz, raio em w), em espaço do modelo.
    /// O render descarta o desenho se a esfera ficar fora do frustum da câmera.
    pub fn push_command_bounded(&mut self, command: DrawCommand, local_sphere: [f32; 4]) {
        self.commands.push(command);
        self.command_states.push(self.state);
        self.command_bounds.push(Some(local_sphere));
    }

    /// Registra uma limpeza de profundidade e/ou stencil no meio do frame (ver `CLEAR_MARK`).
    pub fn push_clear(&mut self, targets: u32) {
        self.commands.push(DrawCommand {
            vertex_buffer: 0,
            index_buffer: CLEAR_MARK,
            texture: WHITE_TEXTURE_ID,
            index_offset: targets,
            index_count: 3,
            base_vertex: 0,
            scissor: None,
            blend: BlendMode::Alpha,
            projection: [0.0; 32],
            is_3d: true,
            indexed: false,
            strip: false,
            model_vertex: false,
        });
        self.command_states.push(self.state);
        self.command_bounds.push(None);
    }

    pub fn set_last_model_frame(&mut self, next_vertex: i32, interpolation: f32) {
        if let Some(state) = self.command_states.last_mut() {
            state.next_vertex = next_vertex;
            state.interpolation = interpolation;
        }
    }

    pub fn set_last_model_matrix(&mut self, matrix: [f32; 16]) {
        if let Some(state) = self.command_states.last_mut() {
            state.model = matrix;
        }
    }

    /// Descarta os comandos do frame sem desenhar (superfície indisponível).
    pub fn clear_commands(&mut self) {
        self.commands.clear();
        self.command_states.clear();
        self.command_bounds.clear();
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

    /// Cria antecipadamente os pipelines 3D mais comuns, para não compilar no meio do frame.
    pub fn warm_pipelines(&mut self, device: &wgpu::Device) {
        const KINDS: [Kind3D; 5] = [Kind3D::World, Kind3D::Strip, Kind3D::Model, Kind3D::Sky, Kind3D::SkyStrip];
        for kind in KINDS {
            for writes in [true, false] {
                for compare in 0u8..3 {
                    let key = PipeKey3D { kind, writes, compare, stencil: 0, color: 1, blend: DEFAULT_BLEND };
                    if !self.pipelines_3d.contains_key(&key) {
                        let pipeline = self.build_3d(device, key);
                        self.pipelines_3d.insert(key, pipeline);
                    }
                }
            }
        }
    }

    fn build_3d(&self, device: &wgpu::Device, key: PipeKey3D) -> wgpu::RenderPipeline {
        match key.kind {
            Kind3D::World => make_world_pipeline(
                device,
                &self.world_shader,
                &self.pipeline_layout,
                self.format,
                key,
            ),
            Kind3D::Strip => make_world_strip_pipeline(
                device,
                &self.world_shader,
                &self.pipeline_layout,
                self.format,
                key,
            ),
            Kind3D::Sky => make_sky_pipeline(device, &self.world_shader, &self.pipeline_layout, self.format, key, false),
            Kind3D::SkyStrip => make_sky_pipeline(device, &self.world_shader, &self.pipeline_layout, self.format, key, true),
            Kind3D::Model => make_model_pipeline(
                device,
                &self.world_shader,
                &self.model_pipeline_layout,
                self.format,
                key,
            ),
            Kind3D::Clear => make_clear_pipeline(device, &self.world_shader, &self.pipeline_layout, self.format, key),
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
        let mut commands = std::mem::take(&mut self.commands);
        let mut states = std::mem::take(&mut self.command_states);
        let mut bounds = std::mem::take(&mut self.command_bounds);

        // Culling por frustum: descarta desenhos cuja esfera ficou fora da câmera.
        // Desenhos sem esfera (mundo, céu, listas, limpezas) sempre passam. A ordem é mantida.
        let before = commands.len();
        let visible: Vec<bool> = (0..commands.len())
            .map(|i| match (bounds.get(i).copied().flatten(), states.get(i)) {
                (Some(local), Some(state)) => command_visible(&commands[i].projection, &state.model, local),
                _ => true,
            })
            .collect();
        let mut flags = visible.iter();
        commands.retain(|_| *flags.next().unwrap_or(&true));
        let mut flags = visible.iter();
        states.retain(|_| *flags.next().unwrap_or(&true));
        let mut flags = visible.iter();
        bounds.retain(|_| *flags.next().unwrap_or(&true));
        self.last_stats = RenderStats {
            commands: commands.len(),
            culled: before - commands.len(),
            ..Default::default()
        };
        let (width, height) = surface_size;

        let needed = commands.len() as u64 * self.uniform_stride;
        if needed > self.uniform_capacity {
            let capacity = needed
                .next_power_of_two()
                .max(INITIAL_SLOTS * self.uniform_stride);
            self.uniform_buffer = make_uniform_buffer(device, capacity);
            self.uniform_capacity = capacity;
            self.uniform_bind_group =
                make_uniform_bind_group(device, &self.uniform_layout, &self.uniform_buffer);
        }

        // Projeção, iluminação global e recortes podem variar entre câmeras no mesmo frame.
        let mut frame_slots = Vec::with_capacity(commands.len());
        if !commands.is_empty() {
            let mut frames: HashMap<[u8; FRAME_BYTES as usize], usize> = HashMap::new();
            let mut bytes = std::mem::take(&mut self.uniform_staging);
            bytes.resize(needed as usize, 0);
            for (slot, command) in commands.iter().enumerate() {
                let st = &states[slot];
                let base = slot * self.uniform_stride as usize;
                let draw = &mut bytes[base..base + DRAW_BYTES as usize];
                draw.fill(0);
                draw[..64].copy_from_slice(bytemuck::cast_slice(&st.model));
                draw[64..68].copy_from_slice(&st.alpha_threshold.to_ne_bytes());
                draw[68..72].copy_from_slice(&st.interpolation.to_ne_bytes());
                draw[80..84].copy_from_slice(&st.light_level.to_ne_bytes());
                draw[84..88].copy_from_slice(&(st.light_index as f32).to_ne_bytes());
                draw[88..92].copy_from_slice(&(st.material_flags as f32).to_ne_bytes());
                draw[92..96].copy_from_slice(&st.glossiness.to_ne_bytes());
                draw[76..80].copy_from_slice(&st.specular_level.to_ne_bytes());
                draw[96..112].copy_from_slice(bytemuck::cast_slice(&st.vertex_color));
                // alpha.z: 1 = desenho de modelo, que usa a normal do vértice (ver draw3d.wgsl).
                draw[72..76].copy_from_slice(&(if command.model_vertex { 1.0f32 } else { 0.0f32 }).to_ne_bytes());
                // flags.w: uBoneIndexBase (-1 = sem skinning).
                draw[124..128].copy_from_slice(&(st.bone_base as f32).to_ne_bytes());
                draw[128..136].copy_from_slice(bytemuck::cast_slice(&st.detail_scale));
                // flags: x = profundidade em 1.0; y, z = faixa de translucidez.
                let depth_far = if st.depth_far { 1.0f32 } else { 0.0f32 };
                draw[112..116].copy_from_slice(&depth_far.to_ne_bytes());
                draw[116..120].copy_from_slice(&st.clip_split[0].to_ne_bytes());
                draw[120..124].copy_from_slice(&st.clip_split[1].to_ne_bytes());
                let mut frame = [0u8; FRAME_BYTES as usize];
                frame[..128].copy_from_slice(bytemuck::cast_slice(&command.projection));
                frame[132..136].copy_from_slice(&st.glob_vis.to_ne_bytes());
                frame[144..148].copy_from_slice(&st.pal_light.to_ne_bytes());
                frame[160..172].copy_from_slice(bytemuck::cast_slice(&st.dyn_light));
                frame[176..188].copy_from_slice(bytemuck::cast_slice(&st.camera));
                frame[192..196].copy_from_slice(&st.clip_height[0].to_ne_bytes());
                frame[196..200].copy_from_slice(&st.clip_height[1].to_ne_bytes());
                frame[208..224].copy_from_slice(bytemuck::cast_slice(&st.clip_line));
                let next = frames.len();
                frame_slots.push(*frames.entry(frame).or_insert(next));
            }
            queue.write_buffer(&self.uniform_buffer, 0, &bytes);
            self.last_stats.buffer_writes += 1;
            self.uniform_staging = bytes;
            let frame_needed = frames.len() as u64 * self.frame_stride;
            if frame_needed > self.frame_capacity {
                self.frame_capacity = frame_needed.next_power_of_two();
                self.frame_buffer = make_uniform_buffer(device, self.frame_capacity);
                self.frame_groups.clear();
            }
            while self.frame_groups.len() < frames.len() {
                let offset = self.frame_groups.len() as u64 * self.frame_stride;
                self.frame_groups.push(make_fixed_uniform_group(device, &self.frame_layout, &self.frame_buffer, offset, FRAME_BYTES));
            }
            let mut frame_bytes = vec![0u8; frame_needed as usize];
            for (frame, slot) in frames {
                let offset = slot * self.frame_stride as usize;
                frame_bytes[offset..offset + FRAME_BYTES as usize].copy_from_slice(&frame);
            }
            queue.write_buffer(&self.frame_buffer, 0, &frame_bytes);
            self.last_stats.buffer_writes += 1;
        }

        let mut instance_slots = Vec::with_capacity(commands.len());
        let mut matrices = Vec::new();
        for (command, state) in commands.iter().zip(&states) {
            instance_slots.push(matrices.len() as u64);
            if command.model_vertex {
                matrices.extend_from_slice(bytemuck::cast_slice(&state.model));
            }
        }
        let instance_needed = matrices.len() as u64;
        if instance_needed > self.instance_capacity {
            self.instance_capacity = instance_needed.next_power_of_two();
            self.instance_buffer = make_instance_buffer(device, self.instance_capacity);
        }
        if instance_needed != 0 {
            queue.write_buffer(&self.instance_buffer, 0, &matrices);
            self.last_stats.buffer_writes += 1;
            self.last_stats.buffer_writes += 1;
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
            .filter(|c| !c.indexed && !c.strip && c.index_buffer != LIST_MARK && c.index_buffer != CLEAR_MARK)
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

        // Bind group por buffer de luzes, mantido entre frames (invalidado em resize/destroy).
        for state in states.iter() {
            let id = state.light_buffer;
            if id != 0 && !self.light_cache.contains_key(&id) {
                if let Some(gpu) = self.buffers.get(&id) {
                    let group = light_group(device, &self.light_layout, &gpu.buffer);
                    self.light_cache.insert(id, group);
                }
            }
        }

        // Bind group dos ossos por buffer, mantido entre frames (como o de luzes).
        for state in states.iter() {
            let id = state.bone_buffer;
            if id != 0 && !self.bone_cache.contains_key(&id) {
                if let Some(gpu) = self.buffers.get(&id) {
                    let group = bone_group(device, &self.bone_layout, &gpu.buffer);
                    self.bone_cache.insert(id, group);
                }
            }
        }

        // Reuse material bindings across draws and frames. Missing layers
        // bind the base texture; the shader only samples enabled layers.
        for (command, state) in commands.iter().zip(states.iter()) {
            if !command.is_3d || state.material_flags == 0 { continue; }
            let key = (command.texture, state.material_layers);
            if self.material_cache.contains_key(&key) { continue; }
            let lookup = |id: u32| self.textures.get(&id).or_else(|| self.retired_textures.get(&id));
            let Some(base) = lookup(command.texture).or_else(|| lookup(WHITE_TEXTURE_ID)) else { continue; };
            let base_view = base._texture.create_view(&Default::default());
            let views = state.material_layers.map(|id| lookup(id).map(|t| t._texture.create_view(&Default::default())));
            let layers = views.each_ref().map(|v| v.as_ref().unwrap_or(&base_view));
            let group = material_group(device, &self.texture_layout, &self.world_sampler, &base_view, &layers);
            self.material_cache.insert(key, group);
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
                // Stencil limpo em 0 no início de cada frame; as limpezas no meio do frame são comandos.
                depth_stencil_attachment: if pass_index == 0 { Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
                }) } else { None },
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            let mut last_pipeline = None;
            let mut last_texture = None;
            let mut last_light = None;
            let mut last_vertex = None;
            let mut last_index = None;
            let mut last_frame = None;
            let mut last_stencil_ref: Option<u32> = None;
            let mut consumed = 0;
            for (slot, command) in commands.iter().enumerate() {
                if slot < consumed { continue; }
                if command.is_3d != want_3d { continue; }
                let Some(scissor) = scissor_rect(command.scissor, width, height) else {
                    continue;
                };
                if command.index_buffer == CLEAR_MARK {
                    // Limpeza: triângulo de tela cheia. Não usa vértices nem texturas.
                    let key = pipe_key_for(command, &states[slot]);
                    if let Some(pipeline) = pipelines_3d.get(&key) {
                        pass.set_pipeline(pipeline);
                        // O layout do pipeline tem os quatro grupos e o wgpu exige todos ligados,
                        // mesmo que o shader de limpeza não os leia. Usa o uniform deste slot,
                        // a textura branca, luz vazia e o frame do slot.
                        pass.set_bind_group(0, &self.uniform_bind_group, &[(slot as u64 * self.uniform_stride) as u32]);
                        if let Some(white) = find_texture(WHITE_TEXTURE_ID) {
                            pass.set_bind_group(1, &white.world_bind_group, &[]);
                        }
                        pass.set_bind_group(2, &self.dummy_light_group, &[]);
                        pass.set_bind_group(3, &self.frame_groups[frame_slots[slot]], &[]);
                        pass.set_stencil_reference(0);
                        pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
                        pass.draw(0..3, 0..1);
                        self.last_stats.draws += 1;
                    }
                    // O pipeline mudou: o cache de pipeline e de referência de stencil precisa ser refeito.
                    last_pipeline = None;
                    last_stencil_ref = Some(0);
                    // Os grupos 1, 2 e 3 foram trocados: o cache precisa ser refeito no próximo desenho.
                    last_texture = None;
                    last_light = None;
                    last_frame = None;
                    continue;
                }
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

                // Mantém a ordem original. Apenas draws indexados contíguos com
                // estado e uniforms idênticos podem compartilhar um draw.
                let pipeline_key = if command.is_3d {
                    (0u8, Some(pipe_key_for(command, &states[slot])))
                } else {
                    (if command.strip { 1 } else if command.blend == BlendMode::Alpha { 2 } else { 3 }, None)
                };
                if last_pipeline != Some(pipeline_key) {
                    if let Some(key) = pipeline_key.1 {
                        let Some(pipeline) = pipelines_3d.get(&key) else { continue; };
                        pass.set_pipeline(pipeline);
                    } else {
                        pass.set_pipeline(match pipeline_key.0 {
                            1 => &self.line_pipeline,
                            2 => &self.alpha_pipeline,
                            _ => &self.additive_pipeline,
                        });
                    }
                    last_pipeline = Some(pipeline_key);
                    self.last_stats.pipeline_changes += 1;
                }
                if command.is_3d && last_stencil_ref != Some(states[slot].stencil_ref) {
                    pass.set_stencil_reference(states[slot].stencil_ref);
                    last_stencil_ref = Some(states[slot].stencil_ref);
                }
                pass.set_bind_group(0, &self.uniform_bind_group,
                    &[(slot as u64 * self.uniform_stride) as u32]);
                // Grupo 4 (ossos) só existe no pipeline de modelo. Sem skinning, usa o grupo vazio.
                if command.model_vertex {
                    let bones = if states[slot].bone_base >= 0 {
                        self.bone_cache.get(&states[slot].bone_buffer).unwrap_or(&self.dummy_bone_group)
                    } else {
                        &self.dummy_bone_group
                    };
                    pass.set_bind_group(4, bones, &[]);
                }
                if last_frame != Some(frame_slots[slot]) {
                    pass.set_bind_group(3, &self.frame_groups[frame_slots[slot]], &[]);
                    last_frame = Some(frame_slots[slot]);
                }
                let material_key = (command.texture, if want_3d { states[slot].material_layers } else { [0; 8] });
                if last_texture != Some(material_key) {
                    let group = if want_3d {
                        self.material_cache.get(&material_key).unwrap_or(&texture.world_bind_group)
                    } else { &texture.bind_group };
                    pass.set_bind_group(1, group, &[]);
                    last_texture = Some(material_key);
                }
                let light_id = states[slot].light_buffer;
                if last_light != Some(light_id) {
                    let light = self.light_cache.get(&light_id).unwrap_or(&self.dummy_light_group);
                    pass.set_bind_group(2, light, &[]);
                    last_light = Some(light_id);
                }
                let model = command.model_vertex;
                let first = if model { command.base_vertex.max(0) as u64 * 44 } else { 0 };
                let next = if model && states[slot].next_vertex >= 0 {
                    states[slot].next_vertex as u64 * 44
                } else { first };
                if first >= vertices.size || next >= vertices.size { continue; }
                let vertex_key = (command.vertex_buffer, first, next, model);
                if last_vertex != Some(vertex_key) {
                    pass.set_vertex_buffer(0, vertices.buffer.slice(first..));
                    if model { pass.set_vertex_buffer(1, vertices.buffer.slice(next..)); }
                    last_vertex = Some(vertex_key);
                }
                if let Some(indices) = indices {
                    if last_index != Some(command.index_buffer) {
                        pass.set_index_buffer(indices.buffer.slice(..), wgpu::IndexFormat::Uint32);
                        last_index = Some(command.index_buffer);
                    }
                }
                pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
                // Instâncias adjacentes compartilham geometria e todo o estado exceto a matriz.
                let mut instance_count = 1u32;
                if model {
                    let stride = self.uniform_stride as usize;
                    let tail = &self.uniform_staging[slot * stride + 64..slot * stride + DRAW_BYTES as usize];
                    for next_slot in slot + 1..commands.len() {
                        if !command.indexed { break; }
                        let c = &commands[next_slot];
                        if !c.model_vertex || !c.is_3d || !c.indexed
                            || c.vertex_buffer != command.vertex_buffer || c.index_buffer != command.index_buffer
                            || c.texture != command.texture || c.index_offset != command.index_offset
                            || states[next_slot].material_layers != states[slot].material_layers
                            || c.index_count != command.index_count || c.base_vertex != command.base_vertex
                            || c.scissor != command.scissor || c.blend != command.blend
                            || frame_slots[next_slot] != frame_slots[slot]
                            || states[next_slot].light_buffer != light_id
                            || states[next_slot].bone_buffer != states[slot].bone_buffer
                            || states[next_slot].stencil_ref != states[slot].stencil_ref
                            || states[next_slot].next_vertex != states[slot].next_vertex
                            || pipe_key_for(c, &states[next_slot]) != pipeline_key.1.unwrap()
                            || self.uniform_staging[next_slot * stride + 64..next_slot * stride + DRAW_BYTES as usize] != *tail {
                            break;
                        }
                        instance_count += 1;
                        consumed = next_slot + 1;
                    }
                    pass.set_vertex_buffer(2, self.instance_buffer.slice(instance_slots[slot]..));
                }
                let mut index_count = command.index_count;
                if command.indexed && !model && !command.strip && index_count % 3 == 0 {
                    let stride = self.uniform_stride as usize;
                    let bytes = &self.uniform_staging[slot * stride..slot * stride + DRAW_BYTES as usize];
                    for next in slot + 1..commands.len() {
                        let c = &commands[next];
                        if !c.indexed || c.strip || c.index_count % 3 != 0
                            || c.is_3d != command.is_3d || c.blend != command.blend
                            || c.vertex_buffer != command.vertex_buffer || c.index_buffer != command.index_buffer
                            || c.texture != command.texture || c.base_vertex != command.base_vertex
                            || states[next].material_layers != states[slot].material_layers
                            || c.model_vertex != command.model_vertex || c.scissor != command.scissor
                            || c.index_offset as u64 != command.index_offset as u64 + index_count as u64
                            || frame_slots[next] != frame_slots[slot]
                            || (command.model_vertex && states[next].next_vertex != states[slot].next_vertex)
                            || states[next].light_buffer != light_id
                            || states[next].stencil_ref != states[slot].stencil_ref
                            || (command.is_3d && pipe_key_for(c, &states[next]) != pipeline_key.1.unwrap())
                            || self.uniform_staging[next * stride..next * stride + DRAW_BYTES as usize] != *bytes
                            || (c.index_offset as u64 + c.index_count as u64) * 4 > indices.unwrap().size {
                            break;
                        }
                        let Some(total) = index_count.checked_add(c.index_count) else { break; };
                        if command.index_offset.checked_add(total).is_none() { break; }
                        index_count = total;
                        consumed = next + 1;
                    }
                }
                if command.indexed {
                    self.last_stats.draws += 1;
                    self.last_stats.instances += instance_count as usize;
                    pass.draw_indexed(
                        command.index_offset..command.index_offset + index_count,
                        if command.model_vertex { 0 } else { command.base_vertex },
                        0..instance_count,
                    );
                } else if command.strip {
                    self.last_stats.draws += 1;
                    pass.draw(command.index_offset..command.index_offset + command.index_count, 0..1);
                } else if command.index_buffer == LIST_MARK {
                    self.last_stats.draws += 1;
                    // Lista de triângulos: a faixa de vértices já é a sequência correta.
                    pass.draw(command.index_offset..command.index_offset + command.index_count, 0..1);
                } else if let Some((fan_buffer, _)) = &self.fan_index {
                    // Fan sem índices próprios: usa o padrão compartilhado, com base no primeiro vértice.
                    let tris = command.index_count.saturating_sub(2);
                    if tris > 0 {
                        self.last_stats.draws += 1;
                        pass.set_index_buffer(fan_buffer.slice(..), wgpu::IndexFormat::Uint32);
                        last_index = None;
                        pass.draw_indexed(0..tris * 3, command.index_offset as i32, 0..1);
                    }
                }
            }
        }

        queue.submit(Some(encoder.finish()));

        // O submit já referencia esses recursos; agora podem ser liberados.
        self.retired_buffers.clear();
        self.retired_textures.clear();

        // Devolve os Vecs com a capacidade já alocada, para o próximo frame não realocar.
        commands.clear();
        states.clear();
        bounds.clear();
        self.commands = commands;
        self.command_states = states;
        self.command_bounds = bounds;
    }
}

/// Teste de frustum de uma esfera (centro xyz, raio em w, em espaço do modelo).
/// `projection` são os 32 floats do comando: projeção e depois view, em colunas.
/// Usa só os quatro planos laterais, que valem qualquer que seja a convenção de
/// profundidade. O teste é conservador: sem certeza (NaN, matriz degenerada), o desenho passa.
fn command_visible(projection: &[f32; 32], model: &[f32; 16], local: [f32; 4]) -> bool {
    let mut p = [0f32; 16];
    let mut v = [0f32; 16];
    p.copy_from_slice(&projection[..16]);
    v.copy_from_slice(&projection[16..]);
    let view_projection = Mat4::from_cols_array(&p) * Mat4::from_cols_array(&v);
    let model = Mat4::from_cols_array(model);

    let center = model.transform_point3(Vec3::new(local[0], local[1], local[2]));
    let scale = model
        .x_axis
        .truncate()
        .length()
        .max(model.y_axis.truncate().length())
        .max(model.z_axis.truncate().length());
    let radius = local[3] * scale;

    // Planos laterais: -w <= x <= w e -w <= y <= w, em coordenadas do mundo.
    let row3 = view_projection.row(3);
    let planes = [
        row3 + view_projection.row(0),
        row3 - view_projection.row(0),
        row3 + view_projection.row(1),
        row3 - view_projection.row(1),
    ];
    for plane in planes {
        let normal = plane.truncate();
        let length = normal.length();
        // `!(x > eps)` também cobre NaN: sem plano confiável, não descarta.
        if !(length > f32::EPSILON) {
            continue;
        }
        if (normal.dot(center) + plane.w) / length < -radius {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod culling_tests {
    use super::*;

    fn frustum(view: Mat4) -> [f32; 32] {
        let proj = Mat4::perspective_rh_gl(70f32.to_radians(), 1.0, 0.1, 100.0);
        let mut out = [0f32; 32];
        out[..16].copy_from_slice(&proj.to_cols_array());
        out[16..].copy_from_slice(&view.to_cols_array());
        out
    }

    #[test]
    fn culls_only_spheres_outside_the_frustum() {
        let f = frustum(Mat4::IDENTITY);
        let model = Mat4::IDENTITY.to_cols_array();
        // À frente, no centro da tela.
        assert!(command_visible(&f, &model, [0.0, 0.0, -10.0, 1.0]));
        // Atrás da câmera.
        assert!(!command_visible(&f, &model, [0.0, 0.0, 10.0, 1.0]));
        // Fora pela direita.
        assert!(!command_visible(&f, &model, [100.0, 0.0, -10.0, 1.0]));
        // Esfera grande que engloba o frustum: não pode ser descartada.
        assert!(command_visible(&f, &model, [100.0, 0.0, -10.0, 1000.0]));
    }
}

fn kind_for(command: &DrawCommand) -> Kind3D {
    if command.index_buffer == CLEAR_MARK {
        return Kind3D::Clear;
    }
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

/// Chave de pipeline de uma limpeza: profundidade (bit 0) e/ou stencil (bit 1), sem cor.
fn clear_key(targets: u32) -> PipeKey3D {
    PipeKey3D {
        kind: Kind3D::Clear,
        writes: (targets & 1) != 0,
        compare: 2,
        stencil: if (targets & 2) != 0 { 4 } else { 0 },
        color: 0,
        blend: DEFAULT_BLEND,
    }
}

fn pipe_key_for(command: &DrawCommand, state: &RenderState3D) -> PipeKey3D {
    if command.index_buffer == CLEAR_MARK {
        return clear_key(command.index_offset);
    }
    PipeKey3D {
        kind: kind_for(command),
        writes: state.writes(),
        compare: state.compare_index(),
        stencil: state.stencil_mode(),
        color: state.color_mode(),
        blend: state.blend,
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

/// Estado de stencil de um pipeline 3D, por modo (ver `PipeKey3D::stencil`).
/// Igual ao GL: glStencilFunc(GL_EQUAL, ref, ~0) e glStencilOp(KEEP, KEEP, op).
fn stencil_for(mode: u8) -> wgpu::StencilState {
    let (compare, pass_op) = match mode {
        1 => (wgpu::CompareFunction::Equal, wgpu::StencilOperation::Keep),
        2 => (wgpu::CompareFunction::Equal, wgpu::StencilOperation::IncrementClamp),
        3 => (wgpu::CompareFunction::Equal, wgpu::StencilOperation::DecrementClamp),
        4 => (wgpu::CompareFunction::Always, wgpu::StencilOperation::Replace),
        _ => return wgpu::StencilState::default(),
    };
    let face = wgpu::StencilFaceState {
        compare,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op,
    };
    wgpu::StencilState {
        front: face,
        back: face,
        read_mask: 0xff,
        write_mask: 0xff,
    }
}

/// Máscara de escrita de cor de um pipeline 3D (ver `PipeKey3D::color`).
fn color_write_for(mode: u8) -> wgpu::ColorWrites {
    match mode {
        0 => wgpu::ColorWrites::empty(),
        2 => wgpu::ColorWrites::ALPHA,
        _ => wgpu::ColorWrites::ALL,
    }
}

/// Estado de profundidade e stencil de um pipeline 3D. Usa sempre Depth24PlusStencil8,
/// o mesmo formato do depth buffer do render pass.
fn depth_stencil_for(key: PipeKey3D) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format: wgpu::TextureFormat::Depth24PlusStencil8,
        depth_write_enabled: Some(key.writes),
        depth_compare: Some(compare_from_index(key.compare)),
        stencil: stencil_for(key.stencil),
        bias: wgpu::DepthBiasState::default(),
    }
}

// Atributos do FModelVertex (44 bytes) no pipeline de modelo. Offsets conferidos com
// FModelVertex e FModelVertexBuffer (hw_modelvertexbuffer.cpp).
const MODEL_ATTRIBUTES: [wgpu::VertexAttribute; 5] = [
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 0 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 12, shader_location: 1 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint32, offset: 20, shader_location: 2 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint8x4, offset: 36, shader_location: 8 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Unorm8x4, offset: 40, shader_location: 9 },
];
// Buffer 1 (morph): posição e normal do próximo frame, na mesma stride de 44 bytes.
const MODEL_MORPH_ATTRIBUTES: [wgpu::VertexAttribute; 2] = [
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 0, shader_location: 3 },
    wgpu::VertexAttribute { format: wgpu::VertexFormat::Uint32, offset: 20, shader_location: 10 },
];

fn make_model_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    key: PipeKey3D,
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
                attributes: &MODEL_ATTRIBUTES,
            }), Some(wgpu::VertexBufferLayout {
                array_stride: 44, step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &MODEL_MORPH_ATTRIBUTES,
            }), Some(wgpu::VertexBufferLayout {
                array_stride: 64, step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![4=>Float32x4,5=>Float32x4,6=>Float32x4,7=>Float32x4],
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend_state_for(key.blend)),
                write_mask: color_write_for(key.color),
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(depth_stencil_for(key)),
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
    key: PipeKey3D,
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
            targets: &[Some(wgpu::ColorTargetState { format, blend: Some(blend_state_for(key.blend)), write_mask: color_write_for(key.color) })] }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(depth_stencil_for(key)),
        multisample: wgpu::MultisampleState::default(), multiview_mask: None, cache: None,
    })
}

fn make_world_strip_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    key: PipeKey3D,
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
            targets: &[Some(wgpu::ColorTargetState { format, blend: Some(blend_state_for(key.blend)), write_mask: color_write_for(key.color) })] }),
        primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, cull_mode: None, ..Default::default() },
        depth_stencil: Some(depth_stencil_for(key)),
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
    key: PipeKey3D,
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
                blend: Some(blend_state_for(key.blend)),
                write_mask: color_write_for(key.color),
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
        depth_stencil: Some(depth_stencil_for(key)),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// Pipeline de limpeza: triângulo de tela cheia sem vértices (vs_clear/fs_clear).
/// Escreve profundidade 1.0 e/ou stencil 0 (modo 4 da chave) e não escreve cor.
fn make_clear_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    key: PipeKey3D,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("UZDoom-RS 3D Clear Pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_clear"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_clear"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: color_write_for(key.color),
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(depth_stencil_for(key)),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// Bind group do buffer de ossos (storage read-only, grupo 4).
fn bone_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, buffer: &wgpu::Buffer) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("UZDoom-RS Bone Bind Group"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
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
    // Em release, o escopo de erro com block_on forçaria sincronização a cada recurso criado.
    // Erros de validação continuam indo para o handler de erros do device.
    if !cfg!(debug_assertions) {
        return Some(create());
    }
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

fn make_instance_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor { label: Some("Model instances"), size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false })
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
                size: wgpu::BufferSize::new(DRAW_BYTES),
            }),
        }],
    })
}

fn make_fixed_uniform_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer, offset: u64, size: u64) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("Frame uniform group"), layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer, offset, size: wgpu::BufferSize::new(size),
        }) }],
    })
}

#[cfg(test)]
mod gpu_tests {
    use super::*;

    #[test]
    fn render_model_instances() {
        let instance = wgpu::Instance::default();
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
            eprintln!("Sem adaptador GPU disponível para o teste.");
            return;
        };
        let (device, queue) = pollster::block_on(crate::device::request_device(&adapter)).unwrap();
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut renderer = Renderer2D::new(&device, &queue, format);
        for filter in 0..=6 {
            renderer.set_texture_filter(&device, filter);
        }
        renderer.warm_pipelines(&device);
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None, size: wgpu::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format, usage: wgpu::TextureUsages::RENDER_ATTACHMENT, view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: None, size: wgpu::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 },
            mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth24PlusStencil8, usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[], texture_binding_view_dimension: None,
        });
        let vb = renderer.create_buffer(&device, BufferKind::Vertex, 44 * 6);
        let ib = renderer.create_buffer(&device, BufferKind::Index, 12);
        renderer.write_buffer(&queue, ib, 0, bytemuck::cast_slice(&[0u32, 1, 2]));
        let mut projection = [0.0; 32];
        for i in [0, 5, 10, 15, 16, 21, 26, 31] { projection[i] = 1.0; }
        for _ in 0..2 {
            renderer.push_command(DrawCommand {
                vertex_buffer: vb, index_buffer: ib, texture: 0, index_offset: 0,
                index_count: 3, base_vertex: 0, scissor: None, blend: BlendMode::Alpha,
                projection, is_3d: true, indexed: true, strip: false, model_vertex: true,
            });
            renderer.set_last_model_frame(3, 0.5);
        }
        renderer.render(&device, &queue, &target.create_view(&Default::default()), (16, 16),
            wgpu::Color::BLACK, &depth.create_view(&Default::default()));
        assert_eq!(renderer.last_stats.draws, 1);
        assert_eq!(renderer.last_stats.instances, 2);
        renderer.push_command(DrawCommand {
            vertex_buffer: vb, index_buffer: LIST_MARK, texture: 0, index_offset: 0,
            index_count: 3, base_vertex: 0, scissor: None, blend: BlendMode::Alpha,
            projection, is_3d: true, indexed: false, strip: false, model_vertex: true,
        });
        renderer.set_last_model_frame(0, 0.0);
        renderer.render(&device, &queue, &target.create_view(&Default::default()), (16, 16),
            wgpu::Color::BLACK, &depth.create_view(&Default::default()));
        assert_eq!(renderer.last_stats.draws, 1);
        // Exercise the material bind group and the PBR shader path.
        renderer.set_render_state(RenderState3D {
            material_layers: [WHITE_TEXTURE_ID; 8],
            material_flags: 1 | 4 | 8 | 16 | 32,
            detail_scale: [2.0, 2.0],
            ..RenderState3D::default()
        });
        renderer.push_command(DrawCommand {
            vertex_buffer: vb, index_buffer: ib, texture: WHITE_TEXTURE_ID, index_offset: 0,
            index_count: 3, base_vertex: 0, scissor: None, blend: BlendMode::Alpha,
            projection, is_3d: true, indexed: true, strip: false, model_vertex: true,
        });
        renderer.render(&device, &queue, &target.create_view(&Default::default()), (16, 16),
            wgpu::Color::BLACK, &depth.create_view(&Default::default()));
        let presenter = crate::present::Presenter::new(&device, format);
        presenter.set_color_settings(&queue, &[1.0 / 2.2, 1.2, 1.0, 0.0, 1.1, 2.0, 0.0, 0.0]);
        let scaled = presenter.target(&device, (8, 8));
        presenter.present(&device, &queue, &scaled, &target.create_view(&Default::default()), [0, 0, 16, 16], true);
        let error = pollster::block_on(scope.pop());
        assert!(error.is_none(), "{error:?}");
    }
}

fn material_group(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, sampler: &wgpu::Sampler,
    base: &wgpu::TextureView, layers: &[&wgpu::TextureView; 8]) -> wgpu::BindGroup {
    let mut entries = vec![
        wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(base) },
        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
    ];
    for (i, layer) in layers.iter().enumerate() {
        entries.push(wgpu::BindGroupEntry { binding: i as u32 + 2, resource: wgpu::BindingResource::TextureView(layer) });
    }
    device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("Material textures"), layout, entries: &entries })
}

fn make_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    world_sampler: &wgpu::Sampler,
    bgra: bool,
    mipmap: bool,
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
        mip_level_count: if mipmap { 32 - width.max(height).leading_zeros() } else { 1 },
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: if bgra { wgpu::TextureFormat::Bgra8Unorm } else { wgpu::TextureFormat::Rgba8Unorm },
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });

    // Ping-pong two CPU buffers while building mip levels. A fresh allocation
    // per level caused avoidable allocator churn for large texture sets.
    let mut mip_a = Vec::new();
    let mut mip_b = Vec::new();
    let mut current_is_a = false;
    let (mut w, mut h) = (width, height);
    let levels = if mipmap { 32 - width.max(height).leading_zeros() } else { 1 };
    for level in 0..levels {
        let pixels: &[u8] = if level == 0 { rgba } else if current_is_a { &mip_a } else { &mip_b };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: level,
                origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            &pixels,
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        if level + 1 == levels { break; }
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        if level == 0 {
            downsample_rgba(rgba, &mut mip_a, w, h, nw, nh);
            current_is_a = true;
        } else if current_is_a {
            downsample_rgba(&mip_a, &mut mip_b, w, h, nw, nh);
            current_is_a = false;
        } else {
            downsample_rgba(&mip_b, &mut mip_a, w, h, nw, nh);
            current_is_a = true;
        }
        w = nw; h = nh;
    }

    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let bind_group = material_group(device, layout, sampler, &view, &[&view; 8]);
    let world_bind_group = material_group(device, layout, world_sampler, &view, &[&view; 8]);
    GpuTexture {
        _texture: texture,
        bind_group,
        world_bind_group,
    }
}

fn downsample_rgba(source: &[u8], destination: &mut Vec<u8>, width: u32, height: u32, out_width: u32, out_height: u32) {
    destination.resize(out_width as usize * out_height as usize * 4, 0);
    for y in 0..out_height { for x in 0..out_width {
        let x0 = x * width / out_width; let x1 = (x + 1) * width / out_width;
        let y0 = y * height / out_height; let y1 = (y + 1) * height / out_height;
        for c in 0..4 {
            let mut sum = 0u32;
            for sy in y0..y1 { for sx in x0..x1 {
                sum += u32::from(source[((sy * width + sx) * 4 + c) as usize]);
            }}
            destination[((y * out_width + x) * 4 + c) as usize] = (sum / ((x1-x0)*(y1-y0))) as u8;
        }
    }}
}

#[cfg(test)]
mod mipmap_tests {
    use super::downsample_rgba;

    #[test]
    fn reused_mipmap_buffers_match_reference_for_odd_dimensions() {
        let (mut width, mut height) = (5u32, 3u32);
        let mut source: Vec<u8> = (0..width * height * 4).map(|v| (v * 37 % 256) as u8).collect();
        let mut scratch_a = Vec::new();
        let mut scratch_b = Vec::new();
        let mut current_is_a = false;

        while width > 1 || height > 1 {
            let (next_width, next_height) = ((width / 2).max(1), (height / 2).max(1));
            let mut reference = vec![0; next_width as usize * next_height as usize * 4];
            for y in 0..next_height { for x in 0..next_width {
                let (x0, x1) = (x * width / next_width, (x + 1) * width / next_width);
                let (y0, y1) = (y * height / next_height, (y + 1) * height / next_height);
                for channel in 0..4 {
                    let sum: u32 = (y0..y1).flat_map(|sy| (x0..x1).map(move |sx| sy * width + sx))
                        .map(|pixel| u32::from(source[(pixel * 4 + channel) as usize])).sum();
                    reference[((y * next_width + x) * 4 + channel) as usize] = (sum / ((x1-x0)*(y1-y0))) as u8;
                }
            }}

            if current_is_a {
                downsample_rgba(&source, &mut scratch_b, width, height, next_width, next_height);
                assert_eq!(scratch_b, reference);
                source.clone_from(&scratch_b);
            } else {
                downsample_rgba(&source, &mut scratch_a, width, height, next_width, next_height);
                assert_eq!(scratch_a, reference);
                source.clone_from(&scratch_a);
            }
            current_is_a = !current_is_a;
            width = next_width;
            height = next_height;
        }
    }
}
