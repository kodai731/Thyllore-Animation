use std::collections::{HashMap, HashSet};

use crate::asset::AssetStorage;
use crate::ecs::component::{BoneEntity, PendingTransformEdit, PosedByPendingEdit, SkeletonBones};
use crate::ecs::systems::spring_bone_systems::is_spring_simulated_bone;
use crate::ecs::systems::{find_bone_entity, rest_bone_transform};
use crate::ecs::world::{Entity, Transform, World};
use glam::Mat4;
use thyllore_anim_core::{BoneId, BoneLocalPose, SkeletonId, SkeletonPose};
use thyllore_math_core::decompose;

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

pub fn edited_local_transform(world: &World, entity: Entity) -> Option<Transform> {
    world
        .get_component::<PendingTransformEdit>(entity)
        .map(|pending| pending.0.clone())
        .or_else(|| world.get_component::<Transform>(entity).cloned())
}

pub fn edit_transform(world: &mut World, entity: Entity, edit: impl FnOnce(&mut Transform)) {
    let Some(mut edited) = edited_local_transform(world, entity) else {
        return;
    };

    edit(&mut edited);
    write_edited_transform(world, entity, edited);
}

fn pending_bone_entities(
    world: &World,
    owner: Entity,
    skeleton_id: SkeletonId,
) -> Vec<(Entity, BoneId)> {
    let Some(table) = world
        .get_component::<SkeletonBones>(owner)
        .and_then(|skeleton_bones| skeleton_bones.table(skeleton_id))
    else {
        return Vec::new();
    };

    world
        .component_entities::<PendingTransformEdit>()
        .into_iter()
        .filter_map(|entity| {
            let bone = world.get_component::<BoneEntity>(entity)?;
            let belongs_to_skeleton = table.entity(bone.bone_id) == Some(entity);

            belongs_to_skeleton.then_some((entity, bone.bone_id))
        })
        .collect()
}

pub fn pending_bone_edits(
    world: &World,
    owner: Entity,
    skeleton_id: SkeletonId,
) -> HashMap<BoneId, BoneLocalPose> {
    pending_bone_entities(world, owner, skeleton_id)
        .into_iter()
        .filter_map(|(entity, bone_id)| {
            let pending = world.get_component::<PendingTransformEdit>(entity)?;
            let local_pose = BoneLocalPose {
                translation: pending.0.translation,
                rotation: pending.0.rotation,
                scale: pending.0.scale,
            };

            Some((bone_id, local_pose))
        })
        .collect()
}

/// The pending edit of every bone entity, under the bone it belongs to.
pub fn copy_pending_bone_edits(world: &World) -> Vec<(BoneEntity, PendingTransformEdit)> {
    world
        .iter_components::<PendingTransformEdit>()
        .filter_map(|(entity, edit)| {
            let bone = world.get_component::<BoneEntity>(entity)?;
            Some((bone.clone(), edit.clone()))
        })
        .collect()
}

/// Removes the pending edit of every bone entity and returns it under the bone it belongs to.
pub fn take_pending_bone_edits(world: &mut World) -> Vec<(BoneEntity, PendingTransformEdit)> {
    let edits: Vec<(Entity, BoneEntity, PendingTransformEdit)> = world
        .iter_components::<PendingTransformEdit>()
        .filter_map(|(entity, edit)| {
            let bone = world.get_component::<BoneEntity>(entity)?;
            Some((entity, bone.clone(), edit.clone()))
        })
        .collect();

    edits
        .into_iter()
        .map(|(entity, bone, edit)| {
            world.remove_component::<PendingTransformEdit>(entity);
            (bone, edit)
        })
        .collect()
}

pub fn restore_pending_bone_edits(
    world: &mut World,
    edits: Vec<(BoneEntity, PendingTransformEdit)>,
) {
    for (bone, edit) in edits {
        if let Some(entity) = find_bone_entity(world, bone.skeleton_id, bone.bone_id) {
            world.insert_component(entity, edit);
        }
    }
}

/// Re-expresses the pending edit of a bone that moved under another parent; `parent_frame_change` takes a
/// transform local to the old parent to the same transform local to the new one.
pub fn pending_edit_change_parent_frame(
    world: &mut World,
    bone_entity: Entity,
    parent_frame_change: &Mat4,
) {
    let Some(pending) = world.get_component_mut::<PendingTransformEdit>(bone_entity) else {
        return;
    };

    let (translation, rotation, scale) = decompose(&(*parent_frame_change * pending.0.to_matrix()));
    pending.0 = Transform {
        translation,
        rotation,
        scale,
    };
}

/// A pending bone edit is local to the parent bone, in the lengths of the skeleton it was made on.
pub fn scale_pending_bone_edit_translations(
    world: &mut World,
    skeleton_ids: &[SkeletonId],
    factor: f32,
) {
    let bone_entities: Vec<Entity> = world
        .iter_components::<BoneEntity>()
        .filter(|(_, bone)| skeleton_ids.contains(&bone.skeleton_id))
        .map(|(entity, _)| entity)
        .collect();

    for entity in bone_entities {
        if let Some(pending) = world.get_component_mut::<PendingTransformEdit>(entity) {
            pending.0.translation *= factor;
        }
    }
}

/// A bone that loses its edit rests until a pose is evaluated for it.
fn discard_pending_edit(world: &mut World, assets: &AssetStorage, entity: Entity) {
    world.remove_component::<PendingTransformEdit>(entity);

    let Some(rest) = rest_bone_transform(world, assets, entity) else {
        return;
    };
    if let Some(transform) = world.get_component_mut::<Transform>(entity) {
        *transform = rest;
    }
}

pub fn discard_pending_transform_edits(world: &mut World, assets: &AssetStorage) {
    for entity in world.component_entities::<PendingTransformEdit>() {
        discard_pending_edit(world, assets, entity);
    }
}

pub fn discard_pending_bone_edits(
    world: &mut World,
    assets: &AssetStorage,
    owner: Entity,
    skeleton_id: SkeletonId,
) {
    for (entity, _) in pending_bone_entities(world, owner, skeleton_id) {
        discard_pending_edit(world, assets, entity);
    }
}

/// A bone no pose was evaluated for this frame is not animation-driven: its pending edit is its
/// transform, and a bone whose edit is gone (discarded, or taken back by an undo) rests.
pub fn write_pending_edits_of_unposed_bones(
    world: &mut World,
    assets: &AssetStorage,
    posed_skeletons: &[(Entity, SkeletonId)],
) {
    let posed_bones: HashSet<Entity> = posed_skeletons
        .iter()
        .filter_map(|&(owner, skeleton_id)| {
            let skeleton_bones = world.get_component::<SkeletonBones>(owner)?;
            Some(skeleton_bones.table(skeleton_id)?.entities.clone())
        })
        .flatten()
        .collect();

    rest_bones_that_lost_their_edit(world, assets, &posed_bones);

    let unposed_edits: Vec<(Entity, Transform)> = world
        .iter_components::<PendingTransformEdit>()
        .filter(|(entity, _)| !posed_bones.contains(entity))
        .filter(|(entity, _)| world.has_component::<BoneEntity>(*entity))
        .map(|(entity, pending)| (entity, pending.0.clone()))
        .collect();

    for (entity, edited) in unposed_edits {
        if let Some(transform) = world.get_component_mut::<Transform>(entity) {
            *transform = edited;
        }
        world.insert_component(entity, PosedByPendingEdit);
    }
}

fn rest_bones_that_lost_their_edit(
    world: &mut World,
    assets: &AssetStorage,
    posed_bones: &HashSet<Entity>,
) {
    let bones_without_their_edit: Vec<Entity> = world
        .component_entities::<PosedByPendingEdit>()
        .into_iter()
        .filter(|entity| !world.has_component::<PendingTransformEdit>(*entity))
        .collect();

    for entity in bones_without_their_edit {
        world.remove_component::<PosedByPendingEdit>(entity);
        if posed_bones.contains(&entity) {
            continue;
        }

        let Some(rest) = rest_bone_transform(world, assets, entity) else {
            continue;
        };
        if let Some(transform) = world.get_component_mut::<Transform>(entity) {
            *transform = rest;
        }
    }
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
    use crate::asset::SkeletonAsset;
    use crate::ecs::component::{SkeletonBoneTable, SpringBoneSetup, SpringChain, WithSpringBone};
    use crate::ecs::resource::SpringBoneState;
    use glam::Vec3;
    use thyllore_anim_core::spring_bone::SpringJointParam;
    use thyllore_anim_core::Skeleton;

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
                    spare_entities: Vec::new(),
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

    fn add_skeleton_with_one_bone(
        world: &mut World,
        owner: Entity,
        skeleton_id: SkeletonId,
    ) -> Entity {
        let bone = world.spawn();
        world.insert_component(bone, Transform::default());
        world.insert_component(
            bone,
            BoneEntity {
                skeleton_id,
                bone_id: BONE,
            },
        );
        let mut skeleton_bones = world.get_component::<SkeletonBones>(owner).unwrap().clone();
        skeleton_bones.tables.push(SkeletonBoneTable {
            skeleton_id,
            root: owner,
            entities: vec![bone],
            spare_entities: Vec::new(),
        });
        world.insert_component(owner, skeleton_bones);
        bone
    }

    #[test]
    fn discarding_the_edits_of_one_skeleton_keeps_those_of_the_other() {
        const OTHER_SKELETON: SkeletonId = 1;
        let (mut world, owner, bone) = world_with_one_bone();
        let other_bone = add_skeleton_with_one_bone(&mut world, owner, OTHER_SKELETON);
        write_edited_transform(&mut world, bone, moved_transform());
        write_edited_transform(&mut world, other_bone, moved_transform());

        discard_pending_bone_edits(&mut world, &AssetStorage::new(), owner, SKELETON);

        assert!(pending_bone_edits(&world, owner, SKELETON).is_empty());
        assert_eq!(pending_bone_edits(&world, owner, OTHER_SKELETON).len(), 1);
    }

    #[test]
    fn a_pending_edit_becomes_the_transform_of_a_bone_no_pose_was_evaluated_for() {
        let (mut world, _, bone) = world_with_one_bone();
        write_edited_transform(&mut world, bone, moved_transform());

        write_pending_edits_of_unposed_bones(&mut world, &AssetStorage::new(), &[]);

        let transform = world.get_component::<Transform>(bone).unwrap();
        assert_eq!(transform.translation, Vec3::new(1.0, 2.0, 3.0));
        assert!(world.has_component::<PendingTransformEdit>(bone));
    }

    #[test]
    fn a_pending_edit_of_a_posed_bone_is_left_to_the_evaluation() {
        let (mut world, owner, bone) = world_with_one_bone();
        write_edited_transform(&mut world, bone, moved_transform());

        write_pending_edits_of_unposed_bones(
            &mut world,
            &AssetStorage::new(),
            &[(owner, SKELETON)],
        );

        let transform = world.get_component::<Transform>(bone).unwrap();
        assert_eq!(transform.translation, Vec3::ZERO);
    }

    #[test]
    fn scaling_the_model_scales_the_translation_of_a_pending_bone_edit() {
        let (mut world, owner, bone) = world_with_one_bone();
        let mut edited = moved_transform();
        edited.scale = Vec3::splat(2.0);
        write_edited_transform(&mut world, bone, edited);

        scale_pending_bone_edit_translations(&mut world, &[SKELETON], 100.0);

        let pending_edits = pending_bone_edits(&world, owner, SKELETON);
        assert_eq!(
            pending_edits[&BONE].translation,
            Vec3::new(100.0, 200.0, 300.0)
        );
        assert_eq!(pending_edits[&BONE].scale, Vec3::splat(2.0));
    }

    #[test]
    fn discarding_removes_every_pending_edit() {
        let (mut world, owner, bone) = world_with_one_bone();
        write_edited_transform(&mut world, bone, moved_transform());

        discard_pending_transform_edits(&mut world, &AssetStorage::new());

        assert!(pending_bone_edits(&world, owner, SKELETON).is_empty());
    }

    fn assets_with_one_bone_resting_at(rest_translation: Vec3) -> AssetStorage {
        let mut skeleton = Skeleton::new("rig");
        skeleton.id = SKELETON;
        let bone_id = skeleton.add_bone("root", None);
        skeleton.bones[bone_id as usize].local_transform = Mat4::from_translation(rest_translation);

        let mut assets = AssetStorage::new();
        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id: SKELETON,
            skeleton,
        });
        assets
    }

    #[test]
    fn a_bone_no_pose_is_evaluated_for_rests_once_its_edit_is_discarded() {
        let rest_translation = Vec3::new(0.0, 4.0, 0.0);
        let assets = assets_with_one_bone_resting_at(rest_translation);
        let (mut world, _, bone) = world_with_one_bone();
        write_edited_transform(&mut world, bone, moved_transform());
        write_pending_edits_of_unposed_bones(&mut world, &assets, &[]);

        discard_pending_transform_edits(&mut world, &assets);

        let transform = world.get_component::<Transform>(bone).unwrap();
        assert_eq!(transform.translation, rest_translation);
    }

    #[test]
    fn setting_a_key_puts_the_unposed_bones_of_that_skeleton_back_to_rest() {
        let rest_translation = Vec3::new(0.0, 4.0, 0.0);
        let assets = assets_with_one_bone_resting_at(rest_translation);
        let (mut world, owner, bone) = world_with_one_bone();
        write_edited_transform(&mut world, bone, moved_transform());
        write_pending_edits_of_unposed_bones(&mut world, &assets, &[]);

        discard_pending_bone_edits(&mut world, &assets, owner, SKELETON);

        let transform = world.get_component::<Transform>(bone).unwrap();
        assert_eq!(transform.translation, rest_translation);
    }
}
