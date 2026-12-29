use std::sync::Arc;

use crate::mesh::Mesh;
use crate::model::Model;
use crate::model_uniform::ModelBuffer;
use crate::material::Material;
use crate::material_uniform::MaterialBuffer;
use crate::texture_bind_group::TextureBindGroup;

pub struct RenderObject {
    pub mesh: Arc<Mesh>,
    pub model: Model,
    pub model_buffer: ModelBuffer,
    pub material: Arc<Material>,
    pub material_buffer: MaterialBuffer,
    pub texture_bind_group: TextureBindGroup,
    pub(crate) last_model: [[f32; 4]; 4],
    pub(crate) last_material_color: [f32; 4],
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
        material_layout: &wgpu::BindGroupLayout,
        texture_layout: &wgpu::BindGroupLayout,
        mesh: Arc<Mesh>,
        model: Model,
        material: Arc<Material>,
        texture: &crate::texture::Texture,
        sampler: &crate::sampler::Sampler,
    ) {
        let model_buffer = ModelBuffer::new(device, model_layout);

        let material_buffer = MaterialBuffer::new(
            device,
            material_layout,
            &material,
        );

        let texture_bind_group = TextureBindGroup::new(
            device,
            texture_layout,
            texture,
            sampler,
        );

        // ModelBuffer starts with the identity matrix; match its actual GPU contents so
        // the first draw uploads non-identity transforms correctly.
        let last_model = glam::Mat4::IDENTITY.to_cols_array_2d();
        let last_material_color = material.base_color.to_array();
        self.objects.push(RenderObject {
            mesh,
            model,
            model_buffer,
            material,
            material_buffer,
            texture_bind_group,
            last_model,
            last_material_color,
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
