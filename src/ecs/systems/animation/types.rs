use crate::ecs::resource::AnimationType;
use crate::ecs::world::Entity;
use thyllore_anim_core::{SkeletonId, SkeletonPose};

pub struct EvaluatedSkeletonPose {
    pub entity: Entity,
    pub skeleton_id: SkeletonId,
    pub pose: SkeletonPose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PosedSkinnedMesh {
    pub entity: Entity,
    pub skeleton_id: SkeletonId,
    pub mesh_idx: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PosedNodeMesh {
    pub entity: Entity,
    pub skeleton_id: SkeletonId,
    pub mesh_idx: usize,
    pub node_animation_scale: f32,
}

#[derive(Default)]
pub struct AnimationEvalResult {
    pub skeleton_poses: Vec<EvaluatedSkeletonPose>,
    pub posed_skinned_meshes: Vec<PosedSkinnedMesh>,
    pub posed_node_meshes: Vec<PosedNodeMesh>,
    pub displayed_skeleton: Option<SkeletonId>,
}

#[derive(Clone)]
pub(crate) struct ActiveInstanceInfo {
    pub(crate) asset_id: crate::asset::AssetId,
    pub(crate) local_time: f32,
    pub(crate) weight: f32,
    pub(crate) blend_mode: thyllore_anim_core::editable::BlendMode,
    pub(crate) ease_out: thyllore_anim_core::editable::EaseType,
    pub(crate) start_time: f32,
    pub(crate) end_time: f32,
}

pub(crate) struct AnimatedEntityInfo {
    pub(crate) entity: Entity,
    pub(crate) active_instances: Vec<ActiveInstanceInfo>,
    pub(crate) skeleton_id: SkeletonId,
    pub(crate) mesh_idx: usize,
    pub(crate) animation_type: AnimationType,
    pub(crate) node_animation_scale: f32,
    pub(crate) looping: bool,
}
