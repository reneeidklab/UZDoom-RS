use crate::geometry::Geometry;
use crate::vertex::Vertex;

pub struct Mesh {
    pub geometry: Geometry,
}

impl Mesh {
    pub fn new(
        device: &wgpu::Device,
        vertices: &[Vertex],
        indices: &[u16],
    ) -> Self {
        Self {
            geometry: Geometry::new(device, vertices, indices),
        }
    }
}