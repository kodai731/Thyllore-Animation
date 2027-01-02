use thyllore_vulkan_core::data::Vertex;

#[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct OnionSkinningConfig {
    pub enabled: bool,
    pub past_count: u32,
    pub future_count: u32,
    pub frame_step: f32,
    pub past_color: [f32; 3],
    pub future_color: [f32; 3],
    pub opacity: f32,
}

impl Default for OnionSkinningConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            past_count: 2,
            future_count: 2,
            frame_step: 1.0 / 30.0,
            past_color: [0.2, 0.4, 1.0],
            future_color: [1.0, 0.4, 0.2],
            opacity: 0.2,
        }
    }
}

crate::startup_resource!(OnionSkinningConfig, PostProcessing);

#[derive(Clone, Debug)]
pub struct GhostFrameInfo {
    pub time_offset: f32,
    pub tint_color: [f32; 3],
    pub opacity: f32,
}

#[derive(Clone, Debug)]
pub struct GhostMeshData {
    pub vertices: Vec<Vertex>,
    pub tint_color: [f32; 3],
    pub opacity: f32,
    pub mesh_index: usize,
}

pub struct OnionSkinningResult {
    pub ghost_meshes: Vec<GhostMeshData>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_config() {
        let config = OnionSkinningConfig::default();
        assert!(!config.enabled);
        assert_eq!(config.past_count, 2);
        assert_eq!(config.future_count, 2);
        assert!((config.frame_step - 1.0 / 30.0).abs() < f32::EPSILON);
        assert!((config.opacity - 0.2).abs() < f32::EPSILON);
    }
}
