use std::sync::Arc;

use crate::mesh::Mesh;
use crate::model::Model;
use crate::model_uniform::ModelBuffer;

pub struct RenderObject {
    pub mesh: Arc<Mesh>,
    pub model: Model,
    pub model_buffer: ModelBuffer,
}

pub struct Scene {
    pub objects: Vec<RenderObject>,
}

impl Scene {
    pub fn new() -> Self {
        Self {
            objects: Vec::new(),
        }
    }

    pub fn add(
        &mut self,
        device: &wgpu::Device,
        model_layout: &wgpu::BindGroupLayout,
        mesh: Arc<Mesh>,
        model: Model,
    ) {
        let model_buffer = ModelBuffer::new(device, model_layout);

        self.objects.push(RenderObject {
            mesh,
            model,
            model_buffer,
        });
    }

    pub fn clear(&mut self) {
        self.objects.clear();
    }
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}