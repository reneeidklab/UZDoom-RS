//! Presets do AMD FidelityFX Super Resolution (FSR 3).
//!
//! Este módulo só calcula a resolução interna a partir do preset escolhido.
//! A integração com o SDK (ffx_api, backend Vulkan) fica em outra camada.
//!
//! Compatibilidade: somente Vulkan por enquanto (ver `is_backend_supported`).

/// Presets de qualidade do FSR 3, na ordem da tabela de referência.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fsr3Preset {
    Native = 0,
    UltraQuality = 1,
    Quality = 2,
    Balanced = 3,
    Performance = 4,
}

impl Fsr3Preset {
    /// Converte um índice vindo da C++ (cvar) para o preset. Índice desconhecido -> None.
    pub fn from_index(index: u32) -> Option<Self> {
        match index {
            0 => Some(Self::Native),
            1 => Some(Self::UltraQuality),
            2 => Some(Self::Quality),
            3 => Some(Self::Balanced),
            4 => Some(Self::Performance),
            _ => None,
        }
    }

    /// Fator de escala (saída / entrada) do preset.
    pub const fn scale(self) -> f32 {
        match self {
            Self::Native => 1.0,
            Self::UltraQuality => 1.3,
            Self::Quality => 1.5,
            Self::Balanced => 1.7,
            Self::Performance => 2.0,
        }
    }

    /// Resolução interna para uma resolução de saída.
    /// Arredonda para o inteiro mais próximo e nunca retorna zero.
    pub fn internal_resolution(self, output_width: u32, output_height: u32) -> (u32, u32) {
        let scale = self.scale() as f64;
        let w = ((output_width as f64) / scale).round() as u32;
        let h = ((output_height as f64) / scale).round() as u32;
        (w.max(1), h.max(1))
    }
}

/// O FSR 3 é liberado somente para o backend Vulkan nesta fase.
pub fn is_backend_supported(backend: wgpu::Backend) -> bool {
    backend == wgpu::Backend::Vulkan
}

#[cfg(test)]
mod tests {
    use super::*;

    // Valores de referência para 1080p (saída 1920x1080).
    #[test]
    fn internal_resolution_1080p_matches_reference_table() {
        let cases = [
            (Fsr3Preset::Native, (1920, 1080)),
            (Fsr3Preset::UltraQuality, (1477, 831)),
            (Fsr3Preset::Quality, (1280, 720)),
            (Fsr3Preset::Balanced, (1129, 635)),
            (Fsr3Preset::Performance, (960, 540)),
        ];
        for (preset, expected) in cases {
            assert_eq!(preset.internal_resolution(1920, 1080), expected, "{preset:?}");
        }
    }

    #[test]
    fn from_index_rejects_unknown_values() {
        assert_eq!(Fsr3Preset::from_index(2), Some(Fsr3Preset::Quality));
        assert_eq!(Fsr3Preset::from_index(5), None);
    }

    #[test]
    fn only_vulkan_is_supported() {
        assert!(is_backend_supported(wgpu::Backend::Vulkan));
        assert!(!is_backend_supported(wgpu::Backend::Dx12));
        assert!(!is_backend_supported(wgpu::Backend::Gl));
    }
}
