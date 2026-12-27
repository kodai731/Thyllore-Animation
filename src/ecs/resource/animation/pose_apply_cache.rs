use std::collections::HashMap;

use glam::Mat4;

#[derive(Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct PoseApplyCache {
    pub node_cache: HashMap<usize, (Mat4, f32)>,
}
