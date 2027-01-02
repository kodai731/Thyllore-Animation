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
use super::post_process::compute_spring_bone_poses;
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

    let t = Instant::now();
    let spring_poses = compute_spring_bone_poses(entities, world, assets, dt);
    sub.insert(
        "pipeline.spring".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let pose_inputs = SharedPoseInputs {
        assets,
        spring_poses: &spring_poses,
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
    spring_poses: &'a HashMap<(Entity, SkeletonId), SkeletonPose>,
    world: &'a World,
}

fn evaluate_skeleton_pose(
    info: &AnimatedEntityInfo,
    skeleton: &Skeleton,
    inputs: &SharedPoseInputs,
) -> Option<SkeletonPose> {
    match inputs.spring_poses.get(&(info.entity, info.skeleton_id)) {
        Some(spring_pose) => Some(spring_pose.clone()),
        None => evaluate_posed_blend(info, skeleton, inputs),
    }
}

fn evaluate_posed_blend(
    info: &AnimatedEntityInfo,
    skeleton: &Skeleton,
    inputs: &SharedPoseInputs,
) -> Option<SkeletonPose> {
    let mut pose = evaluate_entity_blend(info, inputs.assets)?;

    if let Some(constraints) = inputs.world.get_component::<ConstraintSet>(info.entity) {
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

    fn add_one_bone_skeleton(assets: &mut AssetStorage, skeleton_id: SkeletonId) {
        let mut skeleton = Skeleton::new("model");
        skeleton.id = skeleton_id;
        skeleton.add_bone("root", None);
        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id,
            skeleton,
        });
    }

    fn playing_spring_model(
        world: &mut World,
        assets: &mut AssetStorage,
        skeleton_id: SkeletonId,
    ) -> AnimatedEntityInfo {
        use crate::asset::AnimationClipAsset;
        use crate::ecs::component::{SpringBoneSetup, WithSpringBone};
        use crate::ecs::systems::animation::ActiveInstanceInfo;
        use thyllore_anim_core::editable::BlendMode;
        use thyllore_anim_core::AnimationClip;

        add_one_bone_skeleton(assets, skeleton_id);
        let asset_id = assets.add_animation_clip(AnimationClipAsset {
            id: 0,
            clip: AnimationClip::new("idle"),
        });

        let model_entity = world.spawn();
        world.insert_component(model_entity, SpringBoneSetup::default());
        world.insert_component(model_entity, WithSpringBone);

        AnimatedEntityInfo {
            entity: model_entity,
            active_instances: vec![ActiveInstanceInfo {
                asset_id,
                local_time: 0.0,
                influence: 1.0,
                blend_mode: BlendMode::Override,
            }],
            skeleton_id,
            mesh_idx: 0,
            animation_type: AnimationType::Skeletal,
            node_animation_scale: 1.0,
            looping: false,
        }
    }

    #[test]
    fn scene_without_an_animated_model_keeps_no_simulation() {
        use crate::ecs::component::SpringBoneSetup;
        use crate::ecs::resource::SpringBoneState;

        let mut world = World::new();
        let removed_model = world.spawn();
        let mut spring_state = SpringBoneState::default();
        spring_state.simulation_of(
            removed_model,
            &SpringBoneSetup::default(),
            &Skeleton::default(),
            Default::default,
        );
        world.insert_resource(spring_state);

        run_animation_pipeline(
            &world,
            &GraphicsResources::default(),
            &ClipLibrary::default(),
            &AssetStorage::default(),
            1.0 / 60.0,
            &mut HashMap::new(),
        );

        assert!(world.resource::<SpringBoneState>().simulations.is_empty());
    }

    #[test]
    fn every_model_with_spring_bones_runs_its_own_simulation() {
        use crate::ecs::resource::SpringBoneState;

        let mut world = World::new();
        world.insert_resource(SpringBoneState::default());
        let mut assets = AssetStorage::new();
        let first_model = playing_spring_model(&mut world, &mut assets, 3);
        let second_model = playing_spring_model(&mut world, &mut assets, 4);
        let model_entities = [first_model.entity, second_model.entity];

        let result = evaluate_blended_animations(
            &[first_model, second_model],
            &world,
            &assets,
            0.016,
            &mut HashMap::new(),
        );

        let simulated_entities: Vec<Entity> = model_entities
            .into_iter()
            .filter(|entity| {
                world
                    .resource::<SpringBoneState>()
                    .simulations
                    .contains_key(entity)
            })
            .collect();
        assert_eq!(simulated_entities, model_entities);
        assert_eq!(result.skeleton_poses.len(), 2);
    }

    #[test]
    fn a_model_that_starts_playing_a_bake_drops_its_running_simulation() {
        use crate::ecs::component::{SpringBake, SpringBakeSource};
        use crate::ecs::resource::SpringBoneState;

        let mut world = World::new();
        world.insert_resource(SpringBoneState::default());
        let mut assets = AssetStorage::new();
        let model = playing_spring_model(&mut world, &mut assets, 3);
        let model_entity = model.entity;
        let models = [model];
        let evaluate = |world: &World| {
            evaluate_blended_animations(&models, world, &assets, 0.016, &mut HashMap::new());
            world
                .resource::<SpringBoneState>()
                .simulations
                .contains_key(&model_entity)
        };

        let is_simulated_before_bake = evaluate(&world);
        world.insert_component(
            model_entity,
            SpringBake {
                baked_clip_id: 1,
                source: SpringBakeSource::Clip(0),
                baked_bone_ids: Vec::new(),
            },
        );
        let is_simulated_while_baked = evaluate(&world);

        assert!(is_simulated_before_bake);
        assert!(!is_simulated_while_baked);
    }

    #[test]
    fn a_model_no_layer_poses_returns_to_its_rest_pose() {
        let mut world = World::new();
        let owner = world.spawn();
        let mut assets = AssetStorage::new();
        add_one_bone_skeleton(&mut assets, SKELETON);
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

        let rest_pose = thyllore_anim_core::create_pose_from_rest(
            assets.get_skeleton_by_skeleton_id(SKELETON).unwrap(),
        );
        let posed_bone = &result.skeleton_poses[0].pose.bone_poses[0];
        assert_eq!(result.skeleton_poses.len(), 1);
        assert_eq!(posed_bone.translation, rest_pose.bone_poses[0].translation);
        assert_eq!(posed_bone.rotation, rest_pose.bone_poses[0].rotation);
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
