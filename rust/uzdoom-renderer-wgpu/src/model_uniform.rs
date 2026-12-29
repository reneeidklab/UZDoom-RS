use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use wgpu::util::DeviceExt;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ModelUniform {
    pub model: [[f32; 4]; 4],
}

impl ModelUniform {
    pub fn new() -> Self {
        Self {
            model: Mat4::IDENTITY.to_cols_array_2d(),
        }
    }

    pub fn update(&mut self, matrix: Mat4) {
        self.model = matrix.to_cols_array_2d();
    }
}

pub struct ModelBuffer {
    pub buffer: wgpu::Buffer,
    pub bind_group: wgpu::BindGroup,
}

impl ModelBuffer {
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let uniform = ModelUniform::new();

        let buffer = device.create_buffer_init(
            &wgpu::util::BufferInitDescriptor {
                label: Some("UZDoom-RS Model Buffer"),
                contents: bytemuck::bytes_of(&uniform),
                usage: wgpu::BufferUsages::UNIFORM
                    | wgpu::BufferUsages::COPY_DST,
            },
        );

        let bind_group = device.create_bind_group(
            &wgpu::BindGroupDescriptor {
                label: Some("UZDoom-RS Model Bind Group"),
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            },
        );

        Self { buffer, bind_group }
    }

    /// Uploads the transform only when its value changes.
    pub fn update_if_changed(
        &self,
        queue: &wgpu::Queue,
        uniform: &ModelUniform,
        last_model: &mut [[f32; 4]; 4],
    ) -> bool {
        if *last_model == uniform.model {
            return false;
        }
        queue.write_buffer(
            &self.buffer,
            0,
            bytemuck::bytes_of(uniform),
        );
        *last_model = uniform.model;
        true
    }
}
