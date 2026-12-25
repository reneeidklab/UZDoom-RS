use bytemuck::{Pod, Zeroable};
use crate::material::Material;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct MaterialUniform {
    pub base_color: [f32; 4],
}

impl MaterialUniform {
    pub fn from_material(material: &Material) -> Self {
        Self {
            base_color: material.base_color.to_array(),
        }
    }
}

pub struct MaterialBuffer {
    pub buffer: wgpu::Buffer,
    pub bind_group: wgpu::BindGroup,
}

impl MaterialBuffer {
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        material: &Material,
    ) -> Self {
        use wgpu::util::DeviceExt;

        let uniform = MaterialUniform::from_material(material);

        let buffer = device.create_buffer_init(
            &wgpu::util::BufferInitDescriptor {
                label: Some("UZDoom-RS Material Buffer"),
                contents: bytemuck::bytes_of(&uniform),
                usage: wgpu::BufferUsages::UNIFORM
                    | wgpu::BufferUsages::COPY_DST,
            },
        );

        let bind_group = device.create_bind_group(
            &wgpu::BindGroupDescriptor {
                label: Some("UZDoom-RS Material Bind Group"),
                layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            },
        );

        Self {
            buffer,
            bind_group,
        }
    }

    pub fn update(
        &self,
        queue: &wgpu::Queue,
        material: &Material,
    ) {
        let uniform = MaterialUniform::from_material(material);

        queue.write_buffer(
            &self.buffer,
            0,
            bytemuck::bytes_of(&uniform),
        );
    }
}