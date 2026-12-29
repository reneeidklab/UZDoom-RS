//! C ABI do backend wgpu para a UZDoom (C++).
//!
//! Regras:
//! - Toda função exportada é `extern "C"` e usa apenas tipos C.
//! - Nenhum panic atravessa a fronteira FFI (`guard`).
//! - Ponteiros de janela e dados são copiados ou usados só durante a chamada.
//! - O contexto é opaco para o C++ (`*mut WgpuFfiContext`).

use std::num::NonZeroIsize;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Mutex;
use std::collections::HashMap;

use wgpu::rwh::{RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle};

use crate::adapter::request_adapter_for_surface;
use crate::device::request_device;
use crate::draw2d::{BlendMode, BufferKind, DrawCommand, LIST_MARK, RenderState3D, Renderer2D, SKY_MARK};
// CLEAR_MARK: limpeza de profundidade/stencil (ver uzrs_draw3d_clear).
use crate::model_loader::{load_model, Md3Animator};
use crate::instance::create_instance;

/// Contexto opaco criado por `uzrs_wgpu_create`.
pub struct WgpuFfiContext {
    _instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer2D,
    presenter: crate::present::Presenter,
    target: crate::present::Target,
    output_rect: [u32; 4],
    linear_scale: bool,
    color_settings: [f32; 8],
    md3: HashMap<u32, Md3Runtime>,
    next_md3: u32,
}

#[repr(C)]
pub struct WgpuRenderStats {
    pub commands: u64,
    pub draws: u64,
    pub pipeline_changes: u64,
    pub instances: u64,
    pub buffer_writes: u64,
}

/// Contadores do último frame enviado ao backend.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_render_stats(ctx: *const WgpuFfiContext, out: *mut WgpuRenderStats) -> bool {
    let (Some(ctx), Some(out)) = (unsafe { ctx.as_ref() }, unsafe { out.as_mut() }) else { return false; };
    let s = ctx.renderer.last_stats;
    *out = WgpuRenderStats {
        commands: s.commands as u64, draws: s.draws as u64,
        pipeline_changes: s.pipeline_changes as u64, instances: s.instances as u64,
        buffer_writes: s.buffer_writes as u64,
    };
    true
}

struct Md3Runtime { animator: Md3Animator, vertex_buffer: u32, index_buffer: u32, sphere: [f32; 4] }

/// Esfera que envolve todos os frames de um modelo, em espaço do modelo (centro xyz, raio em w).
/// Os frames são interpolados linearmente, então ficam dentro da esfera. Sem vértices, o raio é
/// infinito: o modelo nunca é descartado.
fn frames_sphere(frames: &[Vec<crate::vertex::Vertex>]) -> [f32; 4] {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for v in frames.iter().flatten() {
        for k in 0..3 {
            min[k] = min[k].min(v.position[k]);
            max[k] = max[k].max(v.position[k]);
        }
    }
    if !min[0].is_finite() {
        return [0.0, 0.0, 0.0, f32::INFINITY];
    }
    let center = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5, (min[2] + max[2]) * 0.5];
    let mut radius2 = 0f32;
    for v in frames.iter().flatten() {
        let d = [v.position[0] - center[0], v.position[1] - center[1], v.position[2] - center[2]];
        radius2 = radius2.max(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
    }
    // Pequena folga contra arredondamento na raiz.
    [center[0], center[1], center[2], radius2.sqrt() + 1e-4]
}

impl WgpuFfiContext {
    fn new(
        hwnd: *mut std::ffi::c_void,
        hinstance: *mut std::ffi::c_void,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let hwnd_value = NonZeroIsize::new(hwnd as isize).ok_or_else(|| "HWND nulo".to_string())?;

        let instance = create_instance();

        let mut win32 = Win32WindowHandle::new(hwnd_value);
        win32.hinstance = NonZeroIsize::new(hinstance as isize);

        let target = {
            wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(RawDisplayHandle::Windows(WindowsDisplayHandle::new())),
                raw_window_handle: RawWindowHandle::Win32(win32),
            }
        };

        let surface = unsafe {
            instance
                .create_surface_unsafe(target)
                .map_err(|e| format!("create_surface_unsafe falhou: {e}"))?
        };

        let adapter = pollster::block_on(request_adapter_for_surface(&instance, &surface))?;
        let (device, queue) = pollster::block_on(request_device(&adapter))?;

        // Sem handler, o wgpu faz panic num erro de validação e o guard do FFI
        // esconde o problema (a tela só para). Aqui o erro vai para o log e para
        // `uzrs_wgpu_last_error`.
        let uncaptured: std::sync::Arc<dyn wgpu::UncapturedErrorHandler> =
            std::sync::Arc::new(|error: wgpu::Error| {
                // Um erro repetido a cada frame não pode lotar o console (isso travava o jogo).
                // Mostra os primeiros 20 e depois um a cada 1000.
                static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if n < 20 || n % 1000 == 0 {
                    set_last_error(format!("erro wgpu #{}: {error}", n + 1));
                }
            });
        device.on_uncaptured_error(uncaptured);

        let caps = surface.get_capabilities(&adapter);
        let mut config = surface
            .get_default_config(&adapter, width.max(1), height.max(1))
            .ok_or_else(|| "A superfície não suporta a configuração padrão".to_string())?;

        // Formato não sRGB: draw2d.wgsl não converte cor, então uma superfície sRGB clareia tudo.
        if caps.formats.contains(&wgpu::TextureFormat::Bgra8Unorm) {
            config.format = wgpu::TextureFormat::Bgra8Unorm;
        } else if caps.formats.contains(&wgpu::TextureFormat::Rgba8Unorm) {
            config.format = wgpu::TextureFormat::Rgba8Unorm;
        }

        // Sem limite de FPS pelo vsync quando disponível. Fifo continua sendo o modo garantido.
        if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            config.present_mode = wgpu::PresentMode::Mailbox;
        } else if caps.present_modes.contains(&wgpu::PresentMode::Immediate) {
            config.present_mode = wgpu::PresentMode::Immediate;
        }
        if crate::debug_enabled() { eprintln!("UZDoom-RS wgpu: formato {:?}, apresentação {:?}", config.format, config.present_mode); }

        surface.configure(&device, &config);

        let mut renderer = Renderer2D::new(&device, &queue, config.format);
        renderer.warm_pipelines(&device);
        let presenter = crate::present::Presenter::new(&device, config.format);
        let target = presenter.target(&device, (width.max(1), height.max(1)));

        Ok(Self {
            _instance: instance,
            surface,
            device,
            queue,
            config,
            renderer,
            presenter, target,
            output_rect: [0, 0, width.max(1), height.max(1)],
            linear_scale: false,
            color_settings: [1.0 / 2.2, 1.0, 1.0, 0.0, 1.0, 2.0, 0.0, 0.0],
            md3: HashMap::new(), next_md3: 1,
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    /// Executa os comandos 2D pendentes e apresenta o frame.
    fn present(&mut self, clear: wgpu::Color) {
        use wgpu::CurrentSurfaceTexture;

        if self.config.width == 0 || self.config.height == 0 {
            self.renderer.clear_commands();
            return;
        }

        let frame = match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => frame,
            CurrentSurfaceTexture::Outdated | CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                self.renderer.clear_commands();
                return;
            }
            CurrentSurfaceTexture::Timeout
            | CurrentSurfaceTexture::Occluded
            | CurrentSurfaceTexture::Validation => {
                self.renderer.clear_commands();
                return;
            }
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        self.renderer.render(&self.device, &self.queue, &self.target.color, self.target.size, clear, &self.target.depth);
        self.presenter.present(&self.device, &self.queue, &self.target, &view, self.output_rect, self.linear_scale);
        self.queue.present(frame);
    }
}

/// Atualiza a correção de cor e o filtro de texturas usados nos próximos frames.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_wgpu_set_video_settings(ctx: *mut WgpuFfiContext, inv_gamma: f32,
    contrast: f32, saturation: f32, black: f32, white: f32, gray_formula: i32, texture_filter: i32) {
    guard(|| if let Some(c) = unsafe { ctx.as_mut() } {
        let values = [inv_gamma, contrast, saturation, black, white, gray_formula as f32, 0.0, 0.0];
        if values != c.color_settings {
            c.presenter.set_color_settings(&c.queue, &values);
            c.color_settings = values;
        }
        c.renderer.set_texture_filter(&c.device, texture_filter);
    });
}

fn projection32(p: *const f32) -> Option<[f32;32]> { if p.is_null(){return None} let mut a=[0.0;32]; unsafe{std::ptr::copy_nonoverlapping(p,a.as_mut_ptr(),32)} Some(a) }

/// Último erro da camada FFI. Lido pelo C++ com `uzrs_wgpu_last_error`,
/// porque o executável da UZDoom não tem console para o `eprintln!`.
static LAST_ERROR: Mutex<String> = Mutex::new(String::new());

fn set_last_error(message: impl Into<String>) {
    let message = message.into();
    if crate::debug_enabled() { eprintln!("UZDoom-RS wgpu: {message}"); }
    if let Ok(mut slot) = LAST_ERROR.lock() {
        *slot = message;
    }
}

fn guard<F: FnOnce()>(f: F) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(f)) {
        let message = payload.downcast_ref::<&str>().copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("panic desconhecido");
        set_last_error(format!("panic na FFI: {message}"));
    }
}

/// Copia a última mensagem de erro para `buffer` (terminada em NUL).
/// Retorna o número de bytes escritos, sem contar o NUL.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_wgpu_last_error(buffer: *mut std::ffi::c_char, capacity: u32) -> u32 {
    if buffer.is_null() || capacity == 0 {
        return 0;
    }
    let message = LAST_ERROR.lock().map(|s| s.clone()).unwrap_or_default();
    let bytes = message.as_bytes();
    let n = bytes.len().min(capacity as usize - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer as *mut u8, n);
        *buffer.add(n) = 0;
    }
    n as u32
}

/// Cria o contexto wgpu para uma janela Win32.
///
/// Retorna NULL em caso de falha; a causa pode ser lida com `uzrs_wgpu_last_error`.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_wgpu_create(
    hwnd: *mut std::ffi::c_void,
    hinstance: *mut std::ffi::c_void,
    width: u32,
    height: u32,
) -> *mut WgpuFfiContext {
    let result = catch_unwind(AssertUnwindSafe(|| {
        WgpuFfiContext::new(hwnd, hinstance, width, height)
    }));

    match result {
        Ok(Ok(ctx)) => Box::into_raw(Box::new(ctx)),
        Ok(Err(message)) => {
            set_last_error(message);
            std::ptr::null_mut()
        }
        Err(_) => {
            set_last_error("panic durante a criação do contexto");
            std::ptr::null_mut()
        }
    }
}

/// Redimensiona a superfície. Ignora dimensões zero (janela minimizada).
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_wgpu_resize(ctx: *mut WgpuFfiContext, width: u32, height: u32) {
    guard(|| {
        if let Some(c) = unsafe { ctx.as_mut() } {
            c.resize(width, height);
        }
    });
}

/// Executa os comandos 2D pendentes, limpa o frame com a cor dada
/// (componentes em 0.0..1.0) e apresenta.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_wgpu_end_frame(ctx: *mut WgpuFfiContext, r: f64, g: f64, b: f64, a: f64) {
    guard(|| {
        if let Some(c) = unsafe { ctx.as_mut() } {
            let result = catch_unwind(AssertUnwindSafe(|| c.present(wgpu::Color { r, g, b, a })));
            if let Err(payload) = result {
                c.renderer.clear_commands();
                std::panic::resume_unwind(payload);
            }
        }
    });
}

/// Quantidade de comandos 2D aguardando o próximo `uzrs_wgpu_end_frame`.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_wgpu_pending_commands(ctx: *mut WgpuFfiContext) -> u32 {
    let mut count = 0u32;
    guard(|| {
        if let Some(c) = unsafe { ctx.as_ref() } {
            count = c.renderer.pending_commands() as u32;
        }
    });
    count
}

/// Grava em `out[0..3]`: comandos pendentes, texturas e buffers vivos.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_wgpu_debug_stats(ctx: *mut WgpuFfiContext, out: *mut u32) {
    if out.is_null() {
        return;
    }
    guard(|| {
        if let Some(c) = unsafe { ctx.as_ref() } {
            let stats = c.renderer.stats();
            for (i, value) in stats.iter().enumerate() {
                unsafe { *out.add(i) = *value };
            }
        }
    });
}

/// Libera o contexto. Aceita NULL.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_wgpu_destroy(ctx: *mut WgpuFfiContext) {
    if ctx.is_null() {
        return;
    }
    guard(|| unsafe {
        drop(Box::from_raw(ctx));
    });
}

/// Cria um buffer. kind: 0 = vértice, 1 = índice, 2 = dados. Retorna 0 em erro.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_buffer_create(ctx: *mut WgpuFfiContext, kind: u32, size: u64) -> u32 {
    let Some(kind) = BufferKind::from_raw(kind) else {
        return 0;
    };
    let mut id = 0;
    guard(|| {
        if let Some(c) = unsafe { ctx.as_mut() } {
            id = c.renderer.create_buffer(&c.device, kind, size);
        }
    });
    id
}

/// Envia bytes para um buffer, a partir de `offset`.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_buffer_write(
    ctx: *mut WgpuFfiContext,
    id: u32,
    offset: u64,
    data: *const u8,
    len: u64,
) {
    if data.is_null() {
        return;
    }
    guard(|| {
        if let Some(c) = unsafe { ctx.as_ref() } {
            let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
            c.renderer.write_buffer(&c.queue, id, offset, bytes);
        }
    });
}

/// Recria um buffer em outro tamanho. O conteúdo anterior é perdido.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_buffer_resize(ctx: *mut WgpuFfiContext, id: u32, size: u64) {
    guard(|| {
        if let Some(c) = unsafe { ctx.as_mut() } {
            c.renderer.resize_buffer(&c.device, id, size);
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn uzrs_buffer_destroy(ctx: *mut WgpuFfiContext, id: u32) {
    guard(|| {
        if let Some(c) = unsafe { ctx.as_mut() } {
            c.renderer.destroy_buffer(id);
        }
    });
}

/// Cria uma textura RGBA8 (`width * height * 4` bytes). Retorna 0 em erro.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_texture_create(
    ctx: *mut WgpuFfiContext,
    width: u32,
    height: u32,
    rgba: *const u8,
) -> u32 {
    if rgba.is_null() || width == 0 || height == 0 {
        return 0;
    }
    let mut id = 0;
    guard(|| {
        if let Some(c) = unsafe { ctx.as_mut() } {
            let len = width as usize * height as usize * 4;
            let bytes = unsafe { std::slice::from_raw_parts(rgba, len) };
            id = c
                .renderer
                .create_texture(&c.device, &c.queue, width, height, bytes);
        }
    });
    id
}

#[unsafe(no_mangle)]
pub extern "C" fn uzrs_texture_destroy(ctx: *mut WgpuFfiContext, id: u32) {
    guard(|| {
        if let Some(c) = unsafe { ctx.as_mut() } {
            c.renderer.destroy_texture(id);
        }
    });
}

/// Registra um desenho indexado de triângulos para o próximo `uzrs_wgpu_end_frame`.
///
/// - `texture` 0 usa a textura branca.
/// - `scissor` aponta para 4 inteiros (x, y, w, h, origem inferior esquerda) ou NULL.
/// - `blend` 0 = alpha, 1 = aditivo.
/// - `projection` aponta para 32 floats: projeção e view, duas matrizes 4x4 em ordem de coluna.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_draw2d_indexed(
    ctx: *mut WgpuFfiContext,
    vertex_buffer: u32,
    index_buffer: u32,
    texture: u32,
    index_offset: u32,
    index_count: u32,
    base_vertex: i32,
    scissor: *const i32,
    blend: u32,
    projection: *const f32,
) {
    if projection.is_null() {
        return;
    }
    guard(|| {
        if let Some(c) = unsafe { ctx.as_mut() } {
            let mut matrix = [0f32; 32];
            unsafe { std::ptr::copy_nonoverlapping(projection, matrix.as_mut_ptr(), 32) };

            let scissor = if scissor.is_null() {
                None
            } else {
                let s = unsafe { std::slice::from_raw_parts(scissor, 4) };
                Some([s[0], s[1], s[2], s[3]])
            };

            c.renderer.push_command(DrawCommand {
                vertex_buffer,
                index_buffer,
                texture,
                index_offset,
                index_count,
                base_vertex,
                scissor,
                blend: BlendMode::from_raw(blend),
                projection: matrix,
                is_3d: false,
                indexed: true,
                strip: false,
                model_vertex: false,
            });
        }
    });
}

/// Como `uzrs_draw3d_indexed`, mas com a caixa dos vértices do desenho, em espaço do mundo.
/// `bounds` aponta para 6 floats: mínimo (x, y, z) e máximo (x, y, z). Um desenho fora do
/// frustum da câmera é descartado antes de ir para a GPU.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_draw3d_indexed_bounded(ctx: *mut WgpuFfiContext, vertex_buffer: u32,
    index_buffer: u32, texture: u32, index_offset: u32, index_count: u32,
    base_vertex: i32, projection: *const f32, bounds: *const f32) {
    if projection.is_null() || bounds.is_null() { return; }
    let b = unsafe { std::slice::from_raw_parts(bounds, 6) };
    let sphere = aabb_sphere([b[0], b[1], b[2]], [b[3], b[4], b[5]]);
    guard(|| if let Some(c) = unsafe { ctx.as_mut() } {
        let mut matrix = [0f32; 32];
        unsafe { std::ptr::copy_nonoverlapping(projection, matrix.as_mut_ptr(), 32); }
        c.renderer.push_command_bounded(DrawCommand { vertex_buffer, index_buffer, texture,
            index_offset, index_count, base_vertex, scissor: None, blend: BlendMode::Alpha,
            projection: matrix, is_3d: true, indexed: true, strip: false, model_vertex: false },
            sphere);
    });
}

/// Esfera que envolve uma caixa alinhada aos eixos: centro e meia diagonal, com uma pequena folga.
fn aabb_sphere(min: [f32; 3], max: [f32; 3]) -> [f32; 4] {
    let center = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5, (min[2] + max[2]) * 0.5];
    let half = [(max[0] - min[0]) * 0.5, (max[1] - min[1]) * 0.5, (max[2] - min[2]) * 0.5];
    let radius = (half[0] * half[0] + half[1] * half[1] + half[2] * half[2]).sqrt();
    [center[0], center[1], center[2], radius + 1e-3]
}

/// Registra um desenho do mundo usando FFlatVertex (stride de 32 bytes).
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_draw3d_indexed(ctx: *mut WgpuFfiContext, vertex_buffer: u32,
    index_buffer: u32, texture: u32, index_offset: u32, index_count: u32,
    base_vertex: i32, projection: *const f32) {
    if projection.is_null() { return; }
    guard(|| if let Some(c) = unsafe { ctx.as_mut() } {
        let mut matrix = [0f32; 32];
        unsafe { std::ptr::copy_nonoverlapping(projection, matrix.as_mut_ptr(), 32); }
        c.renderer.push_command(DrawCommand { vertex_buffer, index_buffer, texture,
            index_offset, index_count, base_vertex, scissor: None,
            blend: BlendMode::Alpha, projection: matrix, is_3d: true, indexed: true, strip: false, model_vertex: false });
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn uzrs_draw3d_model_indexed(ctx:*mut WgpuFfiContext, vertex_buffer:u32,index_buffer:u32,texture:u32,index_offset:u32,index_count:u32,base_vertex:i32,projection:*const f32){let Some(p)=projection32(projection)else{return};guard(||if let Some(c)=unsafe{ctx.as_mut()}{c.renderer.push_command(DrawCommand{vertex_buffer,index_buffer,texture,index_offset,index_count,base_vertex,scissor:None,blend:BlendMode::Alpha,projection:p,is_3d:true,indexed:true,strip:false,model_vertex:true});})}

#[unsafe(no_mangle)]
pub extern "C" fn uzrs_draw3d(ctx: *mut WgpuFfiContext, vertex_buffer: u32,
    texture: u32, vertex_offset: u32, vertex_count: u32, strip: bool, projection: *const f32) {
    if projection.is_null() || vertex_count == 0 { return; }
    guard(|| if let Some(c) = unsafe { ctx.as_mut() } {
        let mut matrix = [0f32; 32];
        unsafe { std::ptr::copy_nonoverlapping(projection, matrix.as_mut_ptr(), 32); }
        if strip {
            c.renderer.push_command(DrawCommand { vertex_buffer, index_buffer: 0, texture,
                index_offset: vertex_offset, index_count: vertex_count, base_vertex: 0,
                scissor: None, blend: BlendMode::Alpha, projection: matrix,
                is_3d: true, indexed: false, strip: true, model_vertex: false });
        } else if vertex_count >= 3 {
            // TriangleFan is expanded to an explicit index buffer by the
            // render pass. Keep the original vertex range here.
            c.renderer.push_command(DrawCommand { vertex_buffer, index_buffer: 0, texture,
                index_offset: vertex_offset, index_count: vertex_count, base_vertex: 0,
                scissor: None, blend: BlendMode::Alpha, projection: matrix,
                is_3d: true, indexed: false, strip: false, model_vertex: false });
        }
    });
}

/// Linhas 2D (automapa, DT_Lines). Usa o pipeline de linhas no render.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_draw2d_lines_indexed(ctx: *mut WgpuFfiContext, vertex_buffer: u32, index_buffer: u32, texture: u32, index_offset: u32, index_count: u32, base_vertex: i32, scissor: *const i32, projection: *const f32) {
    if projection.is_null() || index_count < 2 {
        return;
    }
    guard(|| {
        if let Some(c) = unsafe { ctx.as_mut() } {
            let mut matrix = [0f32; 32];
            unsafe { std::ptr::copy_nonoverlapping(projection, matrix.as_mut_ptr(), 32) };
            let scissor = if scissor.is_null() {
                None
            } else {
                let s = unsafe { std::slice::from_raw_parts(scissor, 4) };
                Some([s[0], s[1], s[2], s[3]])
            };
            c.renderer.push_command(DrawCommand {
                vertex_buffer,
                index_buffer,
                texture,
                index_offset,
                index_count,
                base_vertex,
                scissor,
                blend: BlendMode::Alpha,
                projection: matrix,
                is_3d: false,
                indexed: true,
                // Em 2D, `strip` marca topologia de linhas.
                strip: true,
                model_vertex: false,
            });
        }
    });
}

/// Céu (FSkyVertex, stride 36). `strip` = strip; senão lista/fan.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_draw3d_sky(ctx: *mut WgpuFfiContext, vertex_buffer: u32, texture: u32, vertex_offset: u32, vertex_count: u32, strip: bool, projection: *const f32) {
    if projection.is_null() || vertex_count < 3 {
        return;
    }
    guard(|| {
        if let Some(c) = unsafe { ctx.as_mut() } {
            let mut matrix = [0f32; 32];
            unsafe { std::ptr::copy_nonoverlapping(projection, matrix.as_mut_ptr(), 32) };
            c.renderer.push_command(DrawCommand {
                vertex_buffer,
                index_buffer: SKY_MARK,
                texture,
                index_offset: vertex_offset,
                index_count: vertex_count,
                base_vertex: 0,
                scissor: None,
                blend: BlendMode::Alpha,
                projection: matrix,
                is_3d: true,
                indexed: false,
                strip,
                model_vertex: false,
            });
        }
    });
}

/// Lista de triângulos sem índices (DT_Triangles): usa a faixa de vértices diretamente.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_draw3d_list(ctx: *mut WgpuFfiContext, vertex_buffer: u32, texture: u32, vertex_offset: u32, vertex_count: u32, projection: *const f32) {
    if projection.is_null() || vertex_count < 3 {
        return;
    }
    guard(|| {
        if let Some(c) = unsafe { ctx.as_mut() } {
            let mut matrix = [0f32; 32];
            unsafe { std::ptr::copy_nonoverlapping(projection, matrix.as_mut_ptr(), 32) };
            c.renderer.push_command(DrawCommand {
                vertex_buffer,
                index_buffer: LIST_MARK,
                texture,
                index_offset: vertex_offset,
                index_count: vertex_count,
                base_vertex: 0,
                scissor: None,
                blend: BlendMode::Alpha,
                projection: matrix,
                is_3d: true,
                indexed: false,
                strip: false,
                model_vertex: false,
            });
        }
    });
}

/// Estado 3D de um desenho, enviado pelo C++ (struct C `WgpuRenderStateC`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WgpuRenderStateC {
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_func: u32,
    pub alpha_threshold: f32,
    pub model: [f32; 16],
    pub light_level: f32,
    pub glob_vis: f32,
    pub pal_light: u32,
    pub vertex_color: [f32; 4],
    pub light_buffer: u32,
    pub light_index: i32,
    pub dyn_light: [f32; 3],
    pub camera: [f32; 3],
    pub stencil_test: bool,
    pub stencil_op: u32,
    pub stencil_ref: u32,
    pub color_mask: u32,
    pub depth_far: bool,
    pub clip_split: [f32; 2],
    pub clip_height: [f32; 2],
    pub clip_line: [f32; 4],
    pub blend: u32,
    /// Base de ossos (uBoneIndexBase). -1 = sem skinning.
    pub bone_base: i32,
    /// Id do buffer de ossos na GPU (0 = nenhum).
    pub bone_buffer: u32,
    pub material_layers: [u32; 8],
    pub material_flags: u32,
    pub glossiness: f32,
    pub specular_level: f32,
    pub detail_scale: [f32; 2],
}

/// Registra uma limpeza de profundidade e/ou stencil no meio do frame.
/// `targets`: bit 0 = profundidade (para 1.0), bit 1 = stencil (para 0).
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_draw3d_clear(ctx: *mut WgpuFfiContext, targets: u32) {
    if targets & 3 == 0 { return; }
    guard(|| if let Some(c) = unsafe { ctx.as_mut() } {
        c.renderer.push_clear(targets & 3);
    });
}

/// Define o estado 3D dos próximos desenhos (profundidade, alpha, modelo, luz e cor).
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_set_render_state(ctx: *mut WgpuFfiContext, state: *const WgpuRenderStateC) {
    if state.is_null() {
        return;
    }
    guard(|| {
        if let (Some(c), Some(s)) = (unsafe { ctx.as_mut() }, unsafe { state.as_ref() }) {
            c.renderer.set_render_state(RenderState3D {
                depth_test: s.depth_test,
                depth_write: s.depth_write,
                depth_func: s.depth_func,
                alpha_threshold: s.alpha_threshold,
                model: s.model,
                light_level: s.light_level,
                glob_vis: s.glob_vis,
                pal_light: s.pal_light,
                vertex_color: s.vertex_color,
                light_buffer: s.light_buffer,
                light_index: s.light_index,
                dyn_light: s.dyn_light,
                camera: s.camera,
                stencil_test: s.stencil_test,
                stencil_op: s.stencil_op,
                stencil_ref: s.stencil_ref,
                color_mask: s.color_mask,
                depth_far: s.depth_far,
                clip_split: s.clip_split,
                clip_height: s.clip_height,
                clip_line: s.clip_line,
                blend: s.blend,
                bone_base: s.bone_base,
                bone_buffer: s.bone_buffer,
                material_layers: s.material_layers,
                material_flags: s.material_flags,
                glossiness: s.glossiness,
                specular_level: s.specular_level,
                detail_scale: s.detail_scale,
                ..RenderState3D::default()
            });
        }
    });
}

/// Loads an MD3 animation and allocates its GPU vertex/index buffers.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_md3_create(ctx: *mut WgpuFfiContext, name: *const std::ffi::c_char,
    data: *const u8, len: u64, fps: f32) -> u32 {
    if data.is_null() || name.is_null() || len > isize::MAX as u64 { return 0; }
    let mut out = 0;
    guard(|| if let Some(c) = unsafe { ctx.as_mut() } {
        let Ok(name) = (unsafe { std::ffi::CStr::from_ptr(name) }).to_str() else { return; };
        let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
        let Ok(model) = load_model(name, bytes) else { set_last_error("md3: falha ao ler o modelo"); return; };
        let Ok(animator) = Md3Animator::new(model, fps) else { set_last_error("md3: animação inválida"); return; };
        let mut vertices = Vec::new();
        let frame_vertex_count = animator.model.frames.first().map_or(0, Vec::len);
        vertices.reserve(frame_vertex_count.saturating_mul(animator.model.frames.len()).saturating_mul(44));
        for frame in &animator.model.frames { crate::model_loader::append_model_vertex_bytes(&mut vertices, frame); }
        let vb = c.renderer.create_buffer(&c.device, BufferKind::Vertex, vertices.len() as u64);
        let ib = c.renderer.create_buffer(&c.device, BufferKind::Index, (animator.model.indices.len() * 4) as u64);
        c.renderer.write_buffer(&c.queue, vb, 0, &vertices);
        c.renderer.write_buffer(&c.queue, ib, 0, bytemuck::cast_slice(&animator.model.indices));
        let mut id = c.next_md3;
        while c.md3.contains_key(&id) { id = id.wrapping_add(1).max(1); }
        c.next_md3 = id.wrapping_add(1);
        let sphere = frames_sphere(&animator.model.frames);
        c.md3.insert(id, Md3Runtime { animator, vertex_buffer: vb, index_buffer: ib, sphere });
        out = id;
    });
    out
}

#[unsafe(no_mangle)]
pub extern "C" fn uzrs_md3_advance(ctx: *mut WgpuFfiContext, id: u32, seconds: f32) {
    guard(|| if let Some(c) = unsafe { ctx.as_mut() } {
        if let Some(m) = c.md3.get_mut(&id) { m.animator.advance(seconds); }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn uzrs_md3_draw(ctx: *mut WgpuFfiContext, id: u32, texture: u32, projection: *const f32) {
    let Some(p) = projection32(projection) else { return; };
    guard(|| if let Some(c) = unsafe { ctx.as_mut() } {
        if let Some(m) = c.md3.get(&id) {
            let frame = m.animator.frame();
            let n = m.animator.model.frames.len();
            let next = if frame + 1 < n { frame + 1 } else if m.animator.looping { 0 } else { frame };
            let stride = m.animator.model.frames[0].len();
            let t = (m.animator.time * m.animator.fps).fract();
            c.renderer.push_command_bounded(DrawCommand { vertex_buffer: m.vertex_buffer, index_buffer: m.index_buffer,
                texture, index_offset: 0, index_count: m.animator.model.indices.len() as u32,
                base_vertex: (frame * stride) as i32, scissor: None, blend: BlendMode::Alpha,
                projection: p, is_3d: true, indexed: true, strip: false, model_vertex: true }, m.sphere);
            c.renderer.set_last_model_frame((next * stride) as i32, t);
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn uzrs_md3_destroy(ctx:*mut WgpuFfiContext,id:u32){guard(||if let Some(c)=unsafe{ctx.as_mut()}{if let Some(m)=c.md3.remove(&id){c.renderer.destroy_buffer(m.vertex_buffer);c.renderer.destroy_buffer(m.index_buffer);}})}

/// Desenha dois frames já residentes na GPU.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_draw3d_model_frame_indexed(ctx: *mut WgpuFfiContext, vertex_buffer: u32,
    index_buffer: u32, texture: u32, index_offset: u32, index_count: u32,
    first_vertex: i32, next_vertex: i32, interpolation: f32, projection: *const f32) {
    let Some(p) = projection32(projection) else { return; };
    guard(|| if let Some(c) = unsafe { ctx.as_mut() } {
        c.renderer.push_command(DrawCommand { vertex_buffer, index_buffer, texture, index_offset,
            index_count, base_vertex: first_vertex, scissor: None, blend: BlendMode::Alpha,
            projection: p, is_3d: true, indexed: true, strip: false, model_vertex: true });
        c.renderer.set_last_model_frame(next_vertex, interpolation);
    });
}

/// Desenha instâncias de um MD3 com matrizes 4x4 em ordem de coluna.
/// A animação atual é compartilhada pelas instâncias.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_md3_draw_instanced(ctx: *mut WgpuFfiContext, id: u32, texture: u32,
    projection: *const f32, matrices: *const f32, count: u32) {
    let Some(p) = projection32(projection) else { return; };
    if matrices.is_null() || count == 0 || count as usize > isize::MAX as usize / 64 { return; }
    guard(|| if let Some(c) = unsafe { ctx.as_mut() } {
        if let Some(m) = c.md3.get(&id) {
            let frame = m.animator.frame();
            let n = m.animator.model.frames.len();
            let next = if frame + 1 < n { frame + 1 } else if m.animator.looping { 0 } else { frame };
            let stride = m.animator.model.frames[0].len();
            let t = (m.animator.time * m.animator.fps).fract();
            let matrices = unsafe { std::slice::from_raw_parts(matrices, count as usize * 16) };
            for matrix in matrices.chunks_exact(16) {
                c.renderer.push_command_bounded(DrawCommand {
                    vertex_buffer: m.vertex_buffer, index_buffer: m.index_buffer, texture,
                    index_offset: 0, index_count: m.animator.model.indices.len() as u32,
                    base_vertex: (frame * stride) as i32, scissor: None, blend: BlendMode::Alpha,
                    projection: p, is_3d: true, indexed: true, strip: false, model_vertex: true,
                }, m.sphere);
                c.renderer.set_last_model_frame((next * stride) as i32, t);
                c.renderer.set_last_model_matrix(matrix.try_into().unwrap());
            }
        }
    });
}

/// Cria uma textura BGRA8 com níveis de mip opcionais.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_texture_create_bgra(ctx: *mut WgpuFfiContext, width: u32,
    height: u32, pixels: *const u8, mipmap: bool) -> u32 {
    if pixels.is_null() || width == 0 || height == 0 { return 0; }
    let Some(len) = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4)) else { return 0; };
    let mut id = 0;
    guard(|| if let Some(c) = unsafe { ctx.as_mut() } {
        let bytes = unsafe { std::slice::from_raw_parts(pixels, len) };
        id = c.renderer.create_bgra_texture(&c.device, &c.queue, width, height, bytes, mipmap);
    });
    id
}

/// Controla os diagnósticos do backend.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_wgpu_set_debug(enabled: bool) { crate::set_debug(enabled); }

/// Lista de triângulos de modelo sem index buffer, usada por OBJ e outros modelos.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_draw3d_model_arrays(ctx: *mut WgpuFfiContext, vertex_buffer: u32,
    texture: u32, first_vertex: i32, next_vertex: i32, count: u32, interpolation: f32,
    projection: *const f32) {
    let Some(p) = projection32(projection) else { return; };
    if first_vertex < 0 || count == 0 { return; }
    guard(|| if let Some(c) = unsafe { ctx.as_mut() } {
        c.renderer.push_command(DrawCommand {
            vertex_buffer, index_buffer: LIST_MARK, texture, index_offset: 0, index_count: count,
            base_vertex: first_vertex, scissor: None, blend: BlendMode::Alpha, projection: p,
            is_3d: true, indexed: false, strip: false, model_vertex: true,
        });
        c.renderer.set_last_model_frame(next_vertex, interpolation);
    });
}

/// Define a resolução interna e o retângulo de apresentação em pixels da janela.
#[unsafe(no_mangle)]
pub extern "C" fn uzrs_wgpu_set_render_size(ctx: *mut WgpuFfiContext, width: u32, height: u32,
    left: i32, top: i32, out_width: u32, out_height: u32, linear: bool) {
    guard(|| if let Some(c) = unsafe { ctx.as_mut() } {
        if width == 0 || height == 0 { return; }
        let max = c.device.limits().max_texture_dimension_2d;
        let scale = (max as f64 / width.max(height) as f64).min(1.0);
        let size = (((width as f64 * scale) as u32).max(1), ((height as f64 * scale) as u32).max(1));
        if c.target.size != size { c.target = c.presenter.target(&c.device, size); }
        let x = (left as i64).clamp(0, c.config.width as i64) as u32;
        let y = (top as i64).clamp(0, c.config.height as i64) as u32;
        let right = (left as i64 + out_width as i64).clamp(x as i64, c.config.width as i64) as u32;
        let bottom = (top as i64 + out_height as i64).clamp(y as i64, c.config.height as i64) as u32;
        c.output_rect = [x, y, right - x, bottom - y];
        c.linear_scale = linear;
    });
}
