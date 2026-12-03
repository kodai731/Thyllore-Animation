use std::collections::HashMap;
use std::time::Instant;

use crate::asset::AssetStorage;
use crate::ecs::component::ConstraintSet;
use crate::ecs::resource::{AnimationType, ClipLibrary};
use crate::ecs::systems::{apply_pending_bone_edits, pending_bone_edits};
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::{Skeleton, SkeletonId, SkeletonPose};
use thyllore_vulkan_core::resource::GraphicsResources;

use super::collect::collect_animated_entities;
use super::evaluate::evaluate_entity_blend;
use super::post_process::{compute_spring_bone_result, find_shared_constraints};
use super::{
    AnimatedEntityInfo, AnimationEvalResult, EvaluatedSkeletonPose, PosedNodeMesh, PosedSkinnedMesh,
};
use crate::ecs::systems::constraint_solve_systems::apply_constraints;

pub fn run_animation_pipeline(
    world: &World,
    graphics: &GraphicsResources,
    clip_library: &ClipLibrary,
    assets: &AssetStorage,
    dt: f32,
    sub: &mut HashMap<String, f32>,
) -> AnimationEvalResult {
    let t = Instant::now();
    let entity_infos = collect_animated_entities(world, graphics, clip_library, assets);
    sub.insert(
        "pipeline.collect".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );
    if entity_infos.is_empty() {
        return AnimationEvalResult::default();
    }

    evaluate_blended_animations(&entity_infos, world, assets, dt, sub)
}

fn evaluate_blended_animations(
    entities: &[AnimatedEntityInfo],
    world: &World,
    assets: &AssetStorage,
    dt: f32,
    sub: &mut HashMap<String, f32>,
) -> AnimationEvalResult {
    let mut result = AnimationEvalResult::default();

    let shared_constraints = find_shared_constraints(entities, world);

    let t = Instant::now();
    let spring_result =
        compute_spring_bone_result(entities, world, assets, &shared_constraints, dt);
    sub.insert(
        "pipeline.spring".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let pose_inputs = SharedPoseInputs {
        assets,
        constraints: &shared_constraints,
        spring_result: &spring_result,
        world,
    };
    let mut pose_was_evaluated: HashMap<(Entity, SkeletonId), bool> = HashMap::new();

    for info in entities {
        let Some(skeleton) = assets.get_skeleton_by_skeleton_id(info.skeleton_id) else {
            continue;
        };

        let key = (info.entity, info.skeleton_id);
        if !pose_was_evaluated.contains_key(&key) {
            let t = Instant::now();
            let pose = evaluate_skeleton_pose(info, skeleton, &pose_inputs);
            add_elapsed_ms(sub, "pipeline.pose", t);

            pose_was_evaluated.insert(key, pose.is_some());
            result
                .skeleton_poses
                .extend(pose.map(|pose| EvaluatedSkeletonPose {
                    entity: info.entity,
                    skeleton_id: info.skeleton_id,
                    pose,
                }));
        }
        if pose_was_evaluated[&key] && result.displayed_skeleton.is_none() {
            result.displayed_skeleton = Some(info.skeleton_id);
        }

        match info.animation_type {
            AnimationType::Node => result.posed_node_meshes.push(PosedNodeMesh {
                entity: info.entity,
                skeleton_id: info.skeleton_id,
                mesh_idx: info.mesh_idx,
                node_animation_scale: info.node_animation_scale,
            }),
            AnimationType::Skeletal | AnimationType::None => {
                result.posed_skinned_meshes.push(PosedSkinnedMesh {
                    entity: info.entity,
                    skeleton_id: info.skeleton_id,
                    mesh_idx: info.mesh_idx,
                })
            }
        }
    }

    result
}

fn add_elapsed_ms(sub: &mut HashMap<String, f32>, label: &str, started: Instant) {
    *sub.entry(label.to_string()).or_insert(0.0) += started.elapsed().as_secs_f32() * 1000.0;
}

struct SharedPoseInputs<'a> {
    assets: &'a AssetStorage,
    constraints: &'a Option<ConstraintSet>,
    spring_result: &'a Option<(SkeletonId, SkeletonPose)>,
    world: &'a World,
}

fn evaluate_skeleton_pose(
    info: &AnimatedEntityInfo,
    skeleton: &Skeleton,
    inputs: &SharedPoseInputs,
) -> Option<SkeletonPose> {
    let spring_pose = inputs
        .spring_result
        .as_ref()
        .filter(|(skeleton_id, _)| *skeleton_id == info.skeleton_id)
        .map(|(_, pose)| pose.clone());

    match spring_pose {
        Some(pose) => Some(pose),
        None => evaluate_posed_blend(info, skeleton, inputs),
    }
}

fn evaluate_posed_blend(
    info: &AnimatedEntityInfo,
    skeleton: &Skeleton,
    inputs: &SharedPoseInputs,
) -> Option<SkeletonPose> {
    let mut pose = evaluate_entity_blend(info, inputs.assets)?;

    if let Some(constraints) = inputs.constraints {
        apply_constraints(constraints, skeleton, &mut pose);
    }

    let pending_edits = pending_bone_edits(inputs.world, info.entity, info.skeleton_id);
    apply_pending_bone_edits(&mut pose, &pending_edits);

    Some(pose)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::SkeletonAsset;

    const SKELETON: SkeletonId = 3;

    #[test]
    fn a_mesh_without_an_active_clip_is_still_posed_from_its_bones() {
        let mut world = World::new();
        let owner = world.spawn();
        let mut assets = AssetStorage::new();
        let mut skeleton = Skeleton::new("idle");
        skeleton.id = SKELETON;
        skeleton.add_bone("root", None);
        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id: SKELETON,
            skeleton,
        });
        let idle_mesh = AnimatedEntityInfo {
            entity: owner,
            active_instances: Vec::new(),
            skeleton_id: SKELETON,
            mesh_idx: 4,
            animation_type: AnimationType::Skeletal,
            node_animation_scale: 1.0,
            looping: false,
        };

        let result =
            evaluate_blended_animations(&[idle_mesh], &world, &assets, 0.0, &mut HashMap::new());

        assert!(result.skeleton_poses.is_empty());
        assert_eq!(result.displayed_skeleton, None);
        assert_eq!(
            result.posed_skinned_meshes,
            [PosedSkinnedMesh {
                entity: owner,
                skeleton_id: SKELETON,
                mesh_idx: 4,
            }]
        );
    }
}
