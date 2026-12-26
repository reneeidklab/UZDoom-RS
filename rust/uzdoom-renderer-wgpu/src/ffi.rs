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

use wgpu::rwh::{RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle};

use crate::adapter::request_adapter_for_surface;
use crate::device::request_device;
use crate::draw2d::{BlendMode, BufferKind, DrawCommand, Renderer2D};
use crate::instance::create_instance;

/// Contexto opaco criado por `uzrs_wgpu_create`.
pub struct WgpuFfiContext {
    _instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer2D,
    depth_texture: wgpu::Texture,
    depth_view: wgpu::TextureView,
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

        let target = unsafe {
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

        let config = surface
            .get_default_config(&adapter, width.max(1), height.max(1))
            .ok_or_else(|| "A superfície não suporta a configuração padrão".to_string())?;

        surface.configure(&device, &config);

        let renderer = Renderer2D::new(&device, &queue, config.format);
        let (depth_texture, depth_view) = create_depth(&device, width.max(1), height.max(1));

        Ok(Self {
            _instance: instance,
            surface,
            device,
            queue,
            config,
            renderer,
            depth_texture,
            depth_view,
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
        let (depth_texture, depth_view) = create_depth(&self.device, width, height);
        self.depth_texture = depth_texture;
        self.depth_view = depth_view;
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
        let size = (self.config.width, self.config.height);

        self.renderer
            .render(&self.device, &self.queue, &view, size, clear, &self.depth_view);
        self.queue.present(frame);
    }
}

fn create_depth(device: &wgpu::Device, width: u32, height: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("UZDoom-RS Depth Buffer"),
        size: wgpu::Extent3d { width: width.max(1), height: height.max(1), depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth24Plus,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[], texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

/// Último erro da camada FFI. Lido pelo C++ com `uzrs_wgpu_last_error`,
/// porque o executável da UZDoom não tem console para o `eprintln!`.
static LAST_ERROR: Mutex<String> = Mutex::new(String::new());

fn set_last_error(message: impl Into<String>) {
    let message = message.into();
    eprintln!("UZDoom-RS wgpu: {message}");
    if let Ok(mut slot) = LAST_ERROR.lock() {
        *slot = message;
    }
}

fn guard<F: FnOnce()>(f: F) {
    let _ = catch_unwind(AssertUnwindSafe(f));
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
            c.present(wgpu::Color { r, g, b, a });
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
/// - `projection` aponta para 16 floats (matriz 4x4 em ordem de coluna).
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
            });
        }
    });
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
            blend: BlendMode::Alpha, projection: matrix, is_3d: true, indexed: true, strip: false });
    });
}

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
                is_3d: true, indexed: false, strip: true });
        } else if vertex_count >= 3 {
            // TriangleFan is expanded to an explicit index buffer by the
            // render pass. Keep the original vertex range here.
            c.renderer.push_command(DrawCommand { vertex_buffer, index_buffer: 0, texture,
                index_offset: vertex_offset, index_count: vertex_count, base_vertex: 0,
                scissor: None, blend: BlendMode::Alpha, projection: matrix,
                is_3d: true, indexed: false, strip: false });
        }
    });
}
