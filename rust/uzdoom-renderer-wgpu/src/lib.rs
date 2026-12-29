pub mod instance;
pub mod adapter;
pub mod device;
pub mod renderer;
pub mod surface;
pub mod pipeline;
pub mod draw;
pub mod vertex;
pub mod geometry;
pub mod camera;
pub mod camera_uniform;
pub mod mesh;
pub mod model;
pub mod scene;
pub mod model_uniform;
pub mod material;
pub mod material_uniform;
pub mod texture;
pub mod texture_loader;
pub mod sampler;
pub mod texture_bind_group;
pub mod light_uniform;
pub mod light_buffer;
pub mod ffi;
pub mod draw2d;
pub mod model_loader;
pub mod upscale;
mod present;

use std::sync::atomic::{AtomicBool, Ordering};
static WGPU_DEBUG: AtomicBool = AtomicBool::new(false);
pub fn debug_enabled() -> bool { WGPU_DEBUG.load(Ordering::Relaxed) }
pub fn set_debug(enabled: bool) { WGPU_DEBUG.store(enabled, Ordering::Relaxed); }
