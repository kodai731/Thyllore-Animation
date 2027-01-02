use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct GpuPassTimings {
    pub frame: u64,
    pub passes: Vec<(String, f32)>,
    pub frame_total_ms: Option<f32>,
}

impl Default for GpuPassTimings {
    fn default() -> Self {
        Self {
            frame: 0,
            passes: Vec::new(),
            frame_total_ms: None,
        }
    }
}
