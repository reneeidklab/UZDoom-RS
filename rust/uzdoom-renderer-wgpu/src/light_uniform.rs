
use bytemuck::{Pod, Zeroable};
use glam::Vec3;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct LightUniform {
    pub direction: [f32; 4],
    pub color: [f32; 4],
    pub ambient: [f32; 4],
}

impl LightUniform {
    pub fn new(
        direction: Vec3,
        color: Vec3,
        intensity: f32,
        ambient_strength: f32,
    ) -> Self {
        let direction = direction.normalize_or_zero();

        Self {
            direction: [
                direction.x,
                direction.y,
                direction.z,
                0.0,
            ],
            color: [
                color.x,
                color.y,
                color.z,
                intensity,
            ],
            ambient: [
                ambient_strength,
                0.0,
                0.0,
                0.0,
            ],
        }
    }
}
