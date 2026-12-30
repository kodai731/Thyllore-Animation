use std::collections::HashMap;

use glam::{UVec4, Vec4};
use thyllore_avatar_core::humanoid::HumanoidMapping;

use crate::ecs::component::{ConstraintSet, SpringBoneSetup};
use thyllore_anim_core::editable::{BoneTrack, SourceClipId};
use thyllore_anim_core::{BoneId, Skeleton, SkeletonId};

/// Skin weights of one graphics mesh, identified by its index in the graphics resources.
#[derive(Clone, Debug)]
pub struct SkinSnapshot {
    pub mesh_index: usize,
    pub bone_indices: Vec<UVec4>,
    pub bone_weights: Vec<Vec4>,
}

/// Everything a skeleton edit can change on the skeleton's model, taken before and after it for undo / redo.
#[derive(Clone, Debug)]
pub struct SkeletonSnapshot {
    pub skeleton_id: SkeletonId,
    pub skeleton: Skeleton,
    pub skins: Vec<SkinSnapshot>,
    pub spring_setup: Option<SpringBoneSetup>,
    pub constraint_set: Option<ConstraintSet>,
    pub clip_tracks: Vec<(SourceClipId, HashMap<BoneId, BoneTrack>)>,
    pub humanoid_mapping: HumanoidMapping,
}

impl SkeletonSnapshot {
    /// The memory of the skeleton, the skin weights and the clip tracks the snapshot holds.
    pub fn heap_bytes(&self) -> usize {
        let skin_bytes: usize = self
            .skins
            .iter()
            .map(|skin| {
                std::mem::size_of_val(skin.bone_indices.as_slice())
                    + std::mem::size_of_val(skin.bone_weights.as_slice())
            })
            .sum();
        let clip_track_bytes: usize = self
            .clip_tracks
            .iter()
            .flat_map(|(_, tracks)| tracks.values())
            .map(|track| std::mem::size_of::<BoneTrack>() + track.heap_bytes())
            .sum();

        self.skeleton.heap_bytes() + skin_bytes + clip_track_bytes
    }
}
