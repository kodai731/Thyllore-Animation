use glam::{UVec4, Vec3, Vec4};

use crate::SkeletonId;

/// Bone influences stored per vertex: the four slots of `bone_indices` / `bone_weights`.
pub const INFLUENCES_PER_VERTEX: usize = 4;

#[derive(Clone, Debug, thyllore_history_core::HeldMemory)]
pub struct SkinData {
    pub skeleton_id: SkeletonId,
    pub bone_indices: Vec<UVec4>,
    pub bone_weights: Vec<Vec4>,
    pub base_positions: Vec<Vec3>,
    pub base_normals: Vec<Vec3>,
}

impl Default for SkinData {
    fn default() -> Self {
        Self {
            skeleton_id: 0,
            bone_indices: Vec::new(),
            bone_weights: Vec::new(),
            base_positions: Vec::new(),
            base_normals: Vec::new(),
        }
    }
}
