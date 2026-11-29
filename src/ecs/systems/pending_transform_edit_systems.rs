use std::collections::HashMap;

use glam::{Mat4, Quat, Vec3};

use super::bone_entity_systems::bone_transform;
use crate::ecs::component::{BoneEntity, PendingTransformEdit, SkeletonBones};
use crate::ecs::systems::find_bone_entity;
use crate::ecs::systems::spring_bone_systems::is_spring_simulated_bone;
use crate::ecs::world::{Entity, Transform, World};
use thyllore_anim_core::{
    compose_transform, decompose_transform, BoneId, BoneLocalPose, Skeleton, SkeletonId,
    SkeletonPose,
};

pub fn is_animation_driven(world: &World, entity: Entity) -> bool {
    world.has_component::<BoneEntity>(entity)
}

fn is_simulation_driven(world: &World, entity: Entity) -> bool {
    world
        .get_component::<BoneEntity>(entity)
        .is_some_and(|bone| is_spring_simulated_bone(world, bone.skeleton_id, bone.bone_id))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformEditTarget {
    Transform,
    PendingEdit,
    ReadOnly,
}

pub fn transform_edit_target(world: &World, entity: Entity) -> TransformEditTarget {
    if is_simulation_driven(world, entity) {
        return TransformEditTarget::ReadOnly;
    }
    if is_animation_driven(world, entity) {
        return TransformEditTarget::PendingEdit;
    }
    TransformEditTarget::Transform
}

pub fn write_edited_transform(world: &mut World, entity: Entity, edited: Transform) {
    match transform_edit_target(world, entity) {
        TransformEditTarget::ReadOnly => {}
        TransformEditTarget::PendingEdit => {
            world.insert_component(entity, PendingTransformEdit(edited));
        }
        TransformEditTarget::Transform => {
            if let Some(transform) = world.get_component_mut::<Transform>(entity) {
                *transform = edited;
            }
        }
    }
}

pub fn edit_transform(world: &mut World, entity: Entity, edit: impl FnOnce(&mut Transform)) {
    let displayed = world
        .get_component::<PendingTransformEdit>(entity)
        .map(|pending| pending.0.clone())
        .or_else(|| world.get_component::<Transform>(entity).cloned());
    let Some(mut edited) = displayed else {
        return;
    };

    edit(&mut edited);
    write_edited_transform(world, entity, edited);
}

pub fn write_edited_bone_pose(
    world: &mut World,
    skeleton_id: SkeletonId,
    bone_id: BoneId,
    local_pose: &BoneLocalPose,
) {
    if let Some(bone_entity) = find_bone_entity(world, skeleton_id, bone_id) {
        write_edited_transform(world, bone_entity, bone_transform(local_pose));
    }
}

pub fn pending_bone_edits(
    world: &World,
    owner: Entity,
    skeleton_id: SkeletonId,
) -> HashMap<BoneId, BoneLocalPose> {
    let Some(table) = world
        .get_component::<SkeletonBones>(owner)
        .and_then(|skeleton_bones| skeleton_bones.table(skeleton_id))
    else {
        return HashMap::new();
    };

    world
        .iter_components::<PendingTransformEdit>()
        .filter_map(|(entity, pending)| {
            let bone = world.get_component::<BoneEntity>(entity)?;
            let belongs_to_skeleton = table.entity(bone.bone_id) == Some(entity);

            belongs_to_skeleton.then(|| {
                let local_pose = BoneLocalPose {
                    translation: pending.0.translation,
                    rotation: pending.0.rotation,
                    scale: pending.0.scale,
                };
                (bone.bone_id, local_pose)
            })
        })
        .collect()
}

pub fn discard_pending_transform_edits(world: &mut World) {
    for entity in world.component_entities::<PendingTransformEdit>() {
        world.remove_component::<PendingTransformEdit>(entity);
    }
}

pub fn compute_bone_local_from_global_translation(
    skeleton: &Skeleton,
    cached_globals: &[Mat4],
    bone_id: BoneId,
    new_global_pos: Vec3,
) -> Option<BoneLocalPose> {
    let idx = bone_id as usize;
    if idx >= cached_globals.len() {
        return None;
    }

    let current_global = cached_globals[idx];
    let (_, current_rot, current_scale) = decompose_transform(&current_global);

    let new_global = compose_transform(new_global_pos, current_rot, current_scale);
    compute_local_from_global(skeleton, cached_globals, bone_id, new_global)
}

pub fn compute_bone_local_from_global_rotation(
    skeleton: &Skeleton,
    cached_globals: &[Mat4],
    bone_id: BoneId,
    gizmo_pos: Vec3,
    rotation: Quat,
) -> Option<BoneLocalPose> {
    let idx = bone_id as usize;
    if idx >= cached_globals.len() {
        return None;
    }

    let current_global = cached_globals[idx];
    let rot_mat = Mat4::from_quat(rotation);
    let translate_to_origin = Mat4::from_translation(-gizmo_pos);
    let translate_back = Mat4::from_translation(gizmo_pos);
    let new_global = translate_back * rot_mat * translate_to_origin * current_global;

    compute_local_from_global(skeleton, cached_globals, bone_id, new_global)
}

pub fn compute_bone_local_from_global_scale(
    skeleton: &Skeleton,
    cached_globals: &[Mat4],
    bone_id: BoneId,
    scale: Vec3,
) -> Option<BoneLocalPose> {
    let idx = bone_id as usize;
    if idx >= cached_globals.len() {
        return None;
    }

    let current_global = cached_globals[idx];
    let scale_mat = Mat4::from_scale(Vec3::new(scale.x, scale.y, scale.z));
    let new_global = current_global * scale_mat;

    compute_local_from_global(skeleton, cached_globals, bone_id, new_global)
}

fn compute_local_from_global(
    skeleton: &Skeleton,
    cached_globals: &[Mat4],
    bone_id: BoneId,
    new_global: Mat4,
) -> Option<BoneLocalPose> {
    let bone = skeleton.get_bone(bone_id)?;

    let parent_global = match bone.parent_id {
        Some(parent_id) => {
            let parent_idx = parent_id as usize;
            if parent_idx < cached_globals.len() {
                cached_globals[parent_idx]
            } else {
                skeleton.root_transform
            }
        }
        None => skeleton.root_transform,
    };

    let parent_inverse = parent_global.try_inverse().unwrap_or(Mat4::IDENTITY);
    let local_matrix = parent_inverse * new_global;
    let (translation, rotation, scale) = decompose_transform(&local_matrix);

    Some(BoneLocalPose {
        translation,
        rotation,
        scale,
    })
}

pub fn apply_pending_bone_edits(pose: &mut SkeletonPose, edits: &HashMap<BoneId, BoneLocalPose>) {
    for (&bone_id, local_pose) in edits {
        let idx = bone_id as usize;
        if idx < pose.bone_poses.len() {
            pose.bone_poses[idx] = local_pose.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::component::{SkeletonBoneTable, SpringBoneSetup, SpringChain, WithSpringBone};
    use crate::ecs::resource::SpringBoneState;
    use thyllore_anim_core::spring_bone::SpringJointParam;

    const SKELETON: SkeletonId = 0;
    const BONE: BoneId = 0;

    fn moved_transform() -> Transform {
        Transform {
            translation: Vec3::new(1.0, 2.0, 3.0),
            ..Default::default()
        }
    }

    fn world_with_one_bone() -> (World, Entity, Entity) {
        let mut world = World::new();
        let owner = world.spawn();
        let bone = world.spawn();

        world.insert_component(bone, Transform::default());
        world.insert_component(
            bone,
            BoneEntity {
                skeleton_id: SKELETON,
                bone_id: BONE,
            },
        );
        world.insert_component(
            owner,
            SkeletonBones {
                tables: vec![SkeletonBoneTable {
                    skeleton_id: SKELETON,
                    root: owner,
                    entities: vec![bone],
                }],
            },
        );

        (world, owner, bone)
    }

    #[test]
    fn an_edit_of_a_driven_entity_stays_pending_and_leaves_its_transform() {
        let (mut world, owner, bone) = world_with_one_bone();

        write_edited_transform(&mut world, bone, moved_transform());

        let transform = world.get_component::<Transform>(bone).unwrap();
        assert_eq!(transform.translation, Vec3::ZERO);

        let pending_edits = pending_bone_edits(&world, owner, SKELETON);
        assert_eq!(pending_edits[&BONE].translation, Vec3::new(1.0, 2.0, 3.0));
    }

    #[test]
    fn an_edit_of_an_undriven_entity_writes_its_transform() {
        let mut world = World::new();
        let entity = world.spawn();
        world.insert_component(entity, Transform::default());

        write_edited_transform(&mut world, entity, moved_transform());

        let transform = world.get_component::<Transform>(entity).unwrap();
        assert_eq!(transform.translation, Vec3::new(1.0, 2.0, 3.0));
        assert!(!world.has_component::<PendingTransformEdit>(entity));
    }

    #[test]
    fn a_second_edit_continues_from_the_pending_value() {
        let (mut world, owner, bone) = world_with_one_bone();
        write_edited_transform(&mut world, bone, moved_transform());

        edit_transform(&mut world, bone, |transform| {
            transform.scale = Vec3::splat(2.0)
        });

        let pending_edits = pending_bone_edits(&world, owner, SKELETON);
        assert_eq!(pending_edits[&BONE].translation, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(pending_edits[&BONE].scale, Vec3::splat(2.0));
    }

    #[test]
    fn an_edit_of_a_spring_simulated_bone_is_ignored() {
        let (mut world, owner, bone) = world_with_one_bone();
        world.insert_resource(SpringBoneState::default());
        world.insert_component(owner, WithSpringBone);
        world.insert_component(
            owner,
            SpringBoneSetup {
                chains: vec![SpringChain {
                    joints: vec![SpringJointParam {
                        bone_id: BONE,
                        ..Default::default()
                    }],
                    enabled: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );

        write_edited_transform(&mut world, bone, moved_transform());

        assert_eq!(
            transform_edit_target(&world, bone),
            TransformEditTarget::ReadOnly
        );
        assert!(pending_bone_edits(&world, owner, SKELETON).is_empty());
    }

    #[test]
    fn discarding_removes_every_pending_edit() {
        let (mut world, owner, bone) = world_with_one_bone();
        write_edited_transform(&mut world, bone, moved_transform());

        discard_pending_transform_edits(&mut world);

        assert!(pending_bone_edits(&world, owner, SKELETON).is_empty());
    }
}
