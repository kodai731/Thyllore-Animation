use std::collections::HashMap;

use glam::{UVec4, Vec4};
use thyllore_avatar_core::humanoid::HumanoidMapping;

use crate::ecs::component::{ConstraintSet, SpringBoneSetup};
use thyllore_anim_core::editable::{BoneTrack, SourceClipId};
use thyllore_anim_core::{BoneId, Skeleton, SkeletonId};

/// Skin weights of one graphics mesh, identified by its index in the graphics resources.
#[derive(Clone, Debug, thyllore_history_core::HeldMemory)]
pub struct SkinSnapshot {
    pub mesh_index: usize,
    pub bone_indices: Vec<UVec4>,
    pub bone_weights: Vec<Vec4>,
}

/// Everything a skeleton edit can change on the skeleton's model, taken before and after it for undo / redo.
#[derive(Clone, Debug, thyllore_history_core::HeldMemory)]
pub struct SkeletonSnapshot {
    pub skeleton_id: SkeletonId,
    pub skeleton: Skeleton,
    pub skins: Vec<SkinSnapshot>,
    pub spring_setup: Option<SpringBoneSetup>,
    pub constraint_set: Option<ConstraintSet>,
    pub clip_tracks: Vec<(SourceClipId, HashMap<BoneId, BoneTrack>)>,
    pub humanoid_mapping: HumanoidMapping,
}
