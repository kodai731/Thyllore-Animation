use crate::asset::AssetStorage;
use crate::ecs::systems::{blend_poses_override, sample_clip_to_pose};
use thyllore_anim_core::create_pose_from_rest;
use thyllore_anim_core::editable::BlendMode;
use thyllore_anim_core::SkeletonPose;

use super::AnimatedEntityInfo;
use crate::ecs::systems::pose_blend_systems::blend_poses_additive;

/// Composes the layers bottom track first; a model without an Override layer is not posed.
pub(crate) fn evaluate_entity_blend(
    info: &AnimatedEntityInfo,
    assets: &AssetStorage,
) -> Option<SkeletonPose> {
    let skeleton = assets.get_skeleton_by_skeleton_id(info.skeleton_id)?;
    let rest_pose = create_pose_from_rest(skeleton);

    let has_override_layer = info.active_instances.iter().any(|layer| {
        layer.blend_mode == BlendMode::Override
            && assets.animation_clips.contains_key(&layer.asset_id)
    });
    if !has_override_layer {
        return None;
    }

    let mut pose = rest_pose.clone();
    for layer in &info.active_instances {
        let Some(clip_asset) = assets.animation_clips.get(&layer.asset_id) else {
            continue;
        };

        let mut layer_pose = rest_pose.clone();
        sample_clip_to_pose(
            &clip_asset.clip,
            layer.local_time,
            skeleton,
            &mut layer_pose,
            info.looping,
        );

        pose = match layer.blend_mode {
            BlendMode::Override if layer.influence >= 1.0 => layer_pose,
            BlendMode::Override => blend_poses_override(&pose, &layer_pose, layer.influence),
            BlendMode::Additive => {
                blend_poses_additive(&pose, &layer_pose, &rest_pose, layer.influence)
            }
        };
    }

    Some(pose)
}
