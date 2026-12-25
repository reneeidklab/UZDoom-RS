
use std::path::Path;

use crate::texture::Texture;

#[derive(Debug)]
pub enum TextureLoadError {
    Image(image::ImageError),
}

impl From<image::ImageError> for TextureLoadError {
    fn from(error: image::ImageError) -> Self {
        Self::Image(error)
    }
}

impl std::fmt::Display for TextureLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Image(error) => write!(f, "Image loading failed: {error}"),
        }
    }
}

impl std::error::Error for TextureLoadError {}

pub struct TextureLoader;

impl TextureLoader {
    pub fn load(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        path: impl AsRef<Path>,
    ) -> Result<Texture, TextureLoadError> {
        // Abre e decodifica a imagem.
        let image = image::open(path)?;
        let rgba = image.to_rgba8();

        let width = rgba.width();
        let height = rgba.height();

        // Cria a textura na GPU.
        let texture = Texture::create(
            device,
            width,
            height,
            1,
            "UZDoom-RS Loaded Texture",
        );

        // Envia os pixels para a GPU.
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba.as_raw(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        Ok(texture)
    }
}
