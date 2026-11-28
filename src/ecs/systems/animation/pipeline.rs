use std::collections::HashMap;
use std::time::Instant;

use glam::Mat4;

use crate::asset::AssetStorage;
use crate::ecs::component::ConstraintSet;
use crate::ecs::resource::{AnimationType, ClipLibrary, PoseApplyCache};
use crate::ecs::systems::apply_pose_overrides;
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::{BoneId, BoneLocalPose, Skeleton, SkeletonId, SkeletonPose};
use thyllore_vulkan_core::resource::{GraphicsResources, NodeData};

use super::apply::{apply_node_animation_to_single_mesh, compute_node_global_transforms};
use super::collect::collect_animated_entities;
use super::evaluate::evaluate_entity_blend;
use super::post_process::{compute_spring_bone_result, find_shared_constraints};
use super::{AnimatedEntityInfo, AnimationEvalResult, EvaluatedSkeletonPose, PosedSkinnedMesh};
use crate::ecs::systems::constraint_solve_systems::apply_constraints;

pub fn run_animation_pipeline(
    world: &World,
    graphics: &mut GraphicsResources,
    nodes: &mut [NodeData],
    clip_library: &ClipLibrary,
    assets: &AssetStorage,
    dt: f32,
    pose_overrides: &HashMap<BoneId, BoneLocalPose>,
    pose_apply_cache: &mut PoseApplyCache,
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

    apply_blended_animations(
        &entity_infos,
        world,
        graphics,
        nodes,
        assets,
        dt,
        pose_overrides,
        pose_apply_cache,
        sub,
    )
}

fn apply_blended_animations(
    entities: &[AnimatedEntityInfo],
    world: &World,
    graphics: &mut GraphicsResources,
    nodes: &mut [NodeData],
    assets: &AssetStorage,
    dt: f32,
    pose_overrides: &HashMap<BoneId, BoneLocalPose>,
    pose_apply_cache: &mut PoseApplyCache,
    sub: &mut HashMap<String, f32>,
) -> AnimationEvalResult {
    let mut result = AnimationEvalResult::default();

    let shared_constraints = find_shared_constraints(entities, world);

    let t = Instant::now();
    let spring_result = compute_spring_bone_result(
        entities,
        world,
        assets,
        &shared_constraints,
        pose_overrides,
        dt,
    );
    sub.insert(
        "pipeline.spring".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let pose_inputs = SharedPoseInputs {
        assets,
        constraints: &shared_constraints,
        spring_result: &spring_result,
        pose_overrides,
    };
    let mut pose_was_evaluated: HashMap<(Entity, SkeletonId), bool> = HashMap::new();

    for info in entities {
        let Some(skeleton) = assets.get_skeleton_by_skeleton_id(info.skeleton_id) else {
            continue;
        };

        let key = (info.entity, info.skeleton_id);
        if !pose_was_evaluated.contains_key(&key) {
            let t = Instant::now();
            let pose = evaluate_skeleton_pose(info, skeleton, nodes, &pose_inputs);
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
        if !pose_was_evaluated[&key] {
            continue;
        }

        if result.displayed_skeleton.is_none() {
            result.displayed_skeleton = Some((info.skeleton_id, info.animation_type.clone()));
        }

        match info.animation_type {
            AnimationType::Node => {
                let mesh_updated =
                    apply_node_animation(info, graphics, nodes, pose_apply_cache, sub);
                if mesh_updated && !result.updated_meshes.contains(&info.mesh_idx) {
                    result.updated_meshes.push(info.mesh_idx);
                }
            }
            _ => result.posed_skinned_meshes.push(PosedSkinnedMesh {
                entity: info.entity,
                skeleton_id: info.skeleton_id,
                mesh_idx: info.mesh_idx,
            }),
        }
    }

    result
}

fn add_elapsed_ms(sub: &mut HashMap<String, f32>, label: &str, started: Instant) {
    *sub.entry(label.to_string()).or_insert(0.0) += started.elapsed().as_secs_f32() * 1000.0;
}

fn apply_node_animation(
    info: &AnimatedEntityInfo,
    graphics: &mut GraphicsResources,
    nodes: &[NodeData],
    pose_apply_cache: &mut PoseApplyCache,
    sub: &mut HashMap<String, f32>,
) -> bool {
    let mesh_node = graphics.meshes[info.mesh_idx]
        .node_index
        .and_then(|idx| nodes.iter().find(|n| n.index == idx));
    if let Some(node) = mesh_node {
        let current_value = (node.global_transform, info.node_animation_scale);
        if should_skip_node(pose_apply_cache, info.mesh_idx, current_value) {
            return false;
        }
        pose_apply_cache
            .node_cache
            .insert(info.mesh_idx, current_value);
    }

    let t = Instant::now();
    let updated = apply_node_animation_to_single_mesh(
        graphics,
        info.mesh_idx,
        nodes,
        info.node_animation_scale,
    );
    add_elapsed_ms(sub, "pipeline.node_apply", t);

    updated
}

struct SharedPoseInputs<'a> {
    assets: &'a AssetStorage,
    constraints: &'a Option<ConstraintSet>,
    spring_result: &'a Option<(SkeletonId, SkeletonPose)>,
    pose_overrides: &'a HashMap<BoneId, BoneLocalPose>,
}

fn evaluate_skeleton_pose(
    info: &AnimatedEntityInfo,
    skeleton: &Skeleton,
    nodes: &mut [NodeData],
    inputs: &SharedPoseInputs,
) -> Option<SkeletonPose> {
    let spring_pose = inputs
        .spring_result
        .as_ref()
        .filter(|(skeleton_id, _)| *skeleton_id == info.skeleton_id)
        .map(|(_, pose)| pose.clone());

    let pose = match spring_pose {
        Some(pose) => pose,
        None => evaluate_posed_blend(info, skeleton, inputs)?,
    };

    if info.animation_type == AnimationType::Node {
        compute_node_global_transforms(nodes, skeleton, &pose);
    }

    Some(pose)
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

    if !inputs.pose_overrides.is_empty() {
        apply_pose_overrides(&mut pose, inputs.pose_overrides);
    }

    Some(pose)
}

#[inline]
fn should_skip_node(cache: &PoseApplyCache, mesh_idx: usize, current_value: (Mat4, f32)) -> bool {
    if let Some(cached) = cache.node_cache.get(&mesh_idx) {
        if cached == &current_value {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resource::PoseApplyCache;
    use glam::Vec3;

    #[test]
    fn test_should_skip_node_same_value() {
        let mut cache = PoseApplyCache::default();
        let value: (Mat4, f32) = (Mat4::IDENTITY, 1.0);
        cache.node_cache.insert(0, value);

        assert!(should_skip_node(&cache, 0, value));
    }

    #[test]
    fn test_should_skip_node_different_value() {
        let mut cache = PoseApplyCache::default();
        let cached_value: (Mat4, f32) = (Mat4::IDENTITY, 1.0);
        let new_value: (Mat4, f32) = (Mat4::from_translation(Vec3::new(1.0, 0.0, 0.0)), 1.0);
        cache.node_cache.insert(0, cached_value);

        assert!(!should_skip_node(&cache, 0, new_value));
    }

    #[test]
    fn test_should_skip_node_uncached_mesh() {
        let cache = PoseApplyCache::default();
        let value: (Mat4, f32) = (Mat4::IDENTITY, 1.0);

        assert!(!should_skip_node(&cache, 0, value));
    }
}
