use glam::Vec4;

pub struct Material {
    pub base_color: Vec4,
}

impl Material {
    pub fn new() -> Self {
        Self {
            base_color: Vec4::ONE,
        }
    }

    pub fn with_color(color: Vec4) -> Self {
        Self {
            base_color: color,
        }
    }

    pub fn set_color(&mut self, color: Vec4) {
        self.base_color = color;
    }
}

impl Default for Material {
    fn default() -> Self {
        Self::new()
    }
}