use std::collections::HashMap;

use glam::Mat4;

use crate::asset::AssetStorage;
use crate::ecs::component::{ConstraintSet, SpringBoneSetup, WithSpringBone};
use crate::ecs::resource::{SpringBoneMode, SpringBoneState};
use crate::ecs::systems::spring_bone_systems::spring_space_for_entity;
use crate::ecs::systems::{apply_pending_bone_edits, pending_bone_edits};
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::spring_bone::SpringSpace;
use thyllore_anim_core::{compute_pose_global_transforms, create_pose_from_rest};
use thyllore_anim_core::{SkeletonId, SkeletonPose};

use super::evaluate::evaluate_entity_blend;
use super::AnimatedEntityInfo;
use crate::ecs::systems::constraint_solve_systems::apply_constraints;

/// The simulated pose of every model that carries spring bones, by model entity and skeleton.
pub(crate) fn compute_spring_bone_poses(
    entities: &[AnimatedEntityInfo],
    world: &World,
    assets: &AssetStorage,
    dt: f32,
) -> HashMap<(Entity, SkeletonId), SkeletonPose> {
    let mut spring_poses = HashMap::new();

    for info in entities {
        let key = (info.entity, info.skeleton_id);
        if spring_poses.contains_key(&key) || !world.has_component::<WithSpringBone>(info.entity) {
            continue;
        }
        if let Some(pose) = compute_spring_bone_pose(info, world, assets, dt) {
            spring_poses.insert(key, pose);
        }
    }

    spring_poses
}

fn compute_spring_bone_pose(
    info: &AnimatedEntityInfo,
    world: &World,
    assets: &AssetStorage,
    dt: f32,
) -> Option<SkeletonPose> {
    let setup = world.get_component::<SpringBoneSetup>(info.entity)?;
    let mut pose = evaluate_entity_blend(info, assets)?;
    let skeleton = assets.get_skeleton_by_skeleton_id(info.skeleton_id)?;

    if let Some(constraints) = world.get_component::<ConstraintSet>(info.entity) {
        apply_constraints(constraints, skeleton, &mut pose);
    }

    let pending_edits = pending_bone_edits(world, info.entity, info.skeleton_id);
    apply_pending_bone_edits(&mut pose, &pending_edits);

    let mut globals = compute_pose_global_transforms(skeleton, &pose);

    let space = spring_space_for_entity(world, info.entity);
    apply_spring_bone_simulation(
        world,
        info.entity,
        SpringSimulationInputs {
            setup,
            skeleton,
            space,
            dt,
        },
        &mut globals,
        &mut pose,
    );

    Some(pose)
}

struct SpringSimulationInputs<'a> {
    setup: &'a SpringBoneSetup,
    skeleton: &'a thyllore_anim_core::Skeleton,
    space: SpringSpace,
    dt: f32,
}

fn apply_spring_bone_simulation(
    world: &World,
    model_entity: Entity,
    inputs: SpringSimulationInputs,
    globals: &mut [Mat4],
    pose: &mut SkeletonPose,
) {
    use thyllore_anim_core::spring_bone::{
        collect_affected_bone_ids, spring_bone_initialize, spring_bone_reseat_tails,
        spring_bone_update, spring_bone_write_back_to_pose,
    };

    let SpringSimulationInputs {
        setup,
        skeleton,
        space,
        dt,
    } = inputs;

    let Some(mut spring_state) = world.get_resource_mut::<SpringBoneState>() else {
        return;
    };
    match spring_state.mode {
        SpringBoneMode::Realtime => {}
        SpringBoneMode::Baked | SpringBoneMode::BakedOverride => return,
    }

    let simulation = spring_state
        .simulations
        .entry(model_entity)
        .or_insert_with(|| {
            let rest_globals =
                compute_pose_global_transforms(skeleton, &create_pose_from_rest(skeleton));
            let mut simulation = spring_bone_initialize(setup, skeleton, &rest_globals, space);
            spring_bone_reseat_tails(setup, &mut simulation, skeleton, globals);
            simulation
        });
    spring_bone_update(setup, simulation, skeleton, globals, pose, dt, space);

    let affected_ids = collect_affected_bone_ids(setup);
    spring_bone_write_back_to_pose(skeleton, globals, pose, &affected_ids);
}
