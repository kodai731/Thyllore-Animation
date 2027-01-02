use glam::Mat4;
use thyllore_math_core::has_shear;

use crate::asset::AssetStorage;
use crate::ecs::component::{
    BoneEntity, BoneGizmoVisible, EditorDisplay, PendingTransformEdit, SkeletonBoneTable,
    SkeletonBones, StructureLocked,
};
use crate::ecs::systems::{
    collapse_entity, copy_bone_selection, copy_pending_bone_edits, expand_entity,
    restore_bone_selection, restore_pending_bone_edits, take_bone_selection,
    take_pending_bone_edits, CarriedBoneSelection,
};
use crate::ecs::world::{Children, Entity, GlobalTransform, Name, Parent, Transform, World};
use crate::hooks::model_load::LoadedModel;
use thyllore_anim_core::{
    compute_pose_global_transforms, create_pose_from_rest, decompose_transform, BoneId,
    BoneLocalPose, Skeleton, SkeletonId, SkeletonPose,
};

fn bone_transform(pose: &BoneLocalPose) -> Transform {
    Transform {
        translation: pose.translation,
        rotation: pose.rotation,
        scale: pose.scale,
    }
}

/// The entities a skeleton's root and bones had before a respawn. The respawn gives each bone id the
/// entity it had, so whatever names a bone entity (the selection, a history entry) names the same bone
/// whenever the skeleton is as it was.
#[derive(Default)]
struct BoneEntitySlots {
    root: Option<Entity>,
    bones: Vec<Entity>,
}

impl BoneEntitySlots {
    fn of_table(table: &SkeletonBoneTable) -> Self {
        Self {
            root: Some(table.root),
            bones: table
                .entities
                .iter()
                .chain(&table.spare_entities)
                .copied()
                .collect(),
        }
    }
}

fn spawn_skeleton_root(
    world: &mut World,
    owner: Entity,
    owner_global: Mat4,
    skeleton: &Skeleton,
    root: Entity,
) {
    let (translation, rotation, scale) = decompose_transform(&skeleton.root_transform);

    world.insert_component(root, Name(skeleton.name.clone()));
    world.insert_component(root, StructureLocked);

    world.insert_component(
        root,
        Transform {
            translation,
            rotation,
            scale,
        },
    );
    world.insert_component(
        root,
        GlobalTransform(owner_global * skeleton.root_transform),
    );

    world.insert_component(root, Parent(owner));
    world.add_child(owner, root);
}

fn spawn_bone_entities(
    world: &mut World,
    owner: Entity,
    skeleton: &Skeleton,
    slots: BoneEntitySlots,
) -> SkeletonBoneTable {
    let rest_pose = create_pose_from_rest(skeleton);
    let rest_globals = compute_pose_global_transforms(skeleton, &rest_pose);
    let owner_global = world
        .get_component::<GlobalTransform>(owner)
        .map_or(Mat4::IDENTITY, |global| global.0);
    let root = slots.root.unwrap_or_else(|| world.spawn());
    spawn_skeleton_root(world, owner, owner_global, skeleton, root);

    let mut slot_entities = slots.bones.into_iter();
    let mut entities: Vec<Entity> = Vec::with_capacity(skeleton.bones.len());

    for (bone, (local_pose, rest_global)) in skeleton
        .bones
        .iter()
        .zip(rest_pose.bone_poses.iter().zip(&rest_globals))
    {
        let entity = slot_entities.next().unwrap_or_else(|| world.spawn());

        world.insert_component(entity, Name(bone.name.clone()));

        world.insert_component(
            entity,
            BoneEntity {
                skeleton_id: skeleton.id,
                bone_id: bone.id,
            },
        );

        world.insert_component(entity, StructureLocked);
        world.insert_component(entity, EditorDisplay::default());
        world.insert_component(entity, BoneGizmoVisible::default());

        world.insert_component(entity, bone_transform(local_pose));
        world.insert_component(entity, GlobalTransform(owner_global * *rest_global));

        entities.push(entity);
    }
    parent_bone_entities(world, skeleton, root, &entities);

    SkeletonBoneTable {
        skeleton_id: skeleton.id,
        root,
        entities,
        spare_entities: slot_entities.collect(),
    }
}

/// Runs once every bone has its entity, so a bone may come before its parent in the skeleton.
fn parent_bone_entities(world: &mut World, skeleton: &Skeleton, root: Entity, entities: &[Entity]) {
    for (bone, &entity) in skeleton.bones.iter().zip(entities) {
        let parent = match bone.parent_id {
            Some(parent_bone_id) => entities.get(parent_bone_id as usize).copied(),
            None => Some(root),
        };
        let Some(parent) = parent else {
            log_error!(
                "Bone '{}' of skeleton '{}' names parent {:?}, which the skeleton does not have",
                bone.name,
                skeleton.name,
                bone.parent_id
            );
            continue;
        };

        world.insert_component(entity, Parent(parent));
        world.add_child(parent, entity);
    }
}

fn spawn_skeleton_bones(
    world: &mut World,
    assets: &AssetStorage,
    owner: Entity,
    skeleton_ids: &[SkeletonId],
) {
    let tables = skeleton_ids
        .iter()
        .filter_map(|skeleton_id| assets.get_skeleton_by_skeleton_id(*skeleton_id))
        .map(|skeleton| spawn_bone_entities(world, owner, skeleton, BoneEntitySlots::default()))
        .collect();

    world.insert_component(owner, SkeletonBones { tables });
}

#[cfg(test)]
pub(crate) fn spawn_skeleton_bones_for_test(
    world: &mut World,
    assets: &AssetStorage,
    owner: Entity,
    skeleton_ids: &[SkeletonId],
) {
    spawn_skeleton_bones(world, assets, owner, skeleton_ids);
}

fn warn_about_sheared_skeleton_roots(skeletons: &[Skeleton]) {
    for skeleton in skeletons {
        if has_shear(&skeleton.root_transform) {
            msg_warn!(
                "Skeleton '{}' has a sheared root transform; its bones are posed without the shear",
                skeleton.name
            );
        }
    }
}

fn bone_entities_attach_loaded(world: &mut World, assets: &AssetStorage, loaded: &LoadedModel) {
    warn_about_sheared_skeleton_roots(&loaded.load_result.skeletons);

    let skeleton_ids: Vec<SkeletonId> = loaded
        .load_result
        .skeletons
        .iter()
        .map(|skeleton| skeleton.id)
        .collect();

    spawn_skeleton_bones(world, assets, loaded.entity, &skeleton_ids);
}

crate::model_load_hook!("bone_entities", Rig, bone_entities_attach_loaded);

fn despawn_bone_entities(world: &mut World, owner: Entity, skeleton_bones: &SkeletonBones) {
    let skeleton_roots: Vec<Entity> = skeleton_bones
        .tables
        .iter()
        .map(|table| table.root)
        .collect();
    let bone_entities = skeleton_bones
        .tables
        .iter()
        .flat_map(|table| table.entities.iter().copied());

    if let Some(children) = world.get_component_mut::<Children>(owner) {
        children.0.retain(|child| !skeleton_roots.contains(child));
    }
    for entity in skeleton_roots.iter().copied().chain(bone_entities) {
        world.despawn(entity);
    }
}

fn copy_expanded_bones(world: &World) -> Vec<BoneEntity> {
    world
        .iter_components::<BoneEntity>()
        .filter(|(entity, _)| {
            world
                .get_component::<EditorDisplay>(*entity)
                .is_some_and(|display| display.expanded)
        })
        .map(|(_, bone)| bone.clone())
        .collect()
}

fn take_expanded_bones(world: &mut World) -> Vec<BoneEntity> {
    let expanded: Vec<(Entity, BoneEntity)> = world
        .iter_components::<BoneEntity>()
        .filter(|(entity, _)| {
            world
                .get_component::<EditorDisplay>(*entity)
                .is_some_and(|display| display.expanded)
        })
        .map(|(entity, bone)| (entity, bone.clone()))
        .collect();

    for (entity, _) in &expanded {
        collapse_entity(world, *entity);
    }
    expanded.into_iter().map(|(_, bone)| bone).collect()
}

fn expand_bones(world: &mut World, bones: &[BoneEntity]) {
    for bone in bones {
        if let Some(entity) = find_bone_entity(world, bone.skeleton_id, bone.bone_id) {
            expand_entity(world, entity);
        }
    }
}

/// What the user left on the bone entities, named by bone so that it outlives them.
#[derive(Clone, Debug, thyllore_history_core::HeldMemory)]
pub struct CarriedBoneState {
    selection: CarriedBoneSelection,
    expanded: Vec<BoneEntity>,
    pending_edits: Vec<(BoneEntity, PendingTransformEdit)>,
}

impl CarriedBoneState {
    /// The state after a renumbering of one skeleton's bones; what belongs to a bone it removes is dropped.
    pub fn renumbered_in(
        self,
        skeleton_id: SkeletonId,
        renumbered: impl Fn(BoneId) -> Option<BoneId>,
    ) -> Self {
        let renumber = |bone: BoneEntity| bone.renumbered_in(skeleton_id, &renumbered);

        Self {
            selection: self.selection.renumbered_in(skeleton_id, &renumbered),
            expanded: self.expanded.into_iter().filter_map(renumber).collect(),
            pending_edits: self
                .pending_edits
                .into_iter()
                .filter_map(|(bone, edit)| Some((renumber(bone)?, edit)))
                .collect(),
        }
    }

    /// The part of the state on the bones `is_kept` names.
    pub fn of_bones(self, is_kept: impl Fn(&BoneEntity) -> bool) -> Self {
        Self {
            selection: self.selection.of_bones(&is_kept),
            expanded: self.expanded.into_iter().filter(&is_kept).collect(),
            pending_edits: self
                .pending_edits
                .into_iter()
                .filter(|(bone, _)| is_kept(bone))
                .collect(),
        }
    }
}

/// The state as it is on the bone entities, which keep it.
pub fn copy_bone_state(world: &World) -> CarriedBoneState {
    CarriedBoneState {
        selection: copy_bone_selection(world),
        expanded: copy_expanded_bones(world),
        pending_edits: copy_pending_bone_edits(world),
    }
}

pub fn take_bone_state(world: &mut World) -> CarriedBoneState {
    CarriedBoneState {
        selection: take_bone_selection(world),
        expanded: take_expanded_bones(world),
        pending_edits: take_pending_bone_edits(world),
    }
}

/// Puts the state on the entities the bones have now; a bone without an entity loses its part.
pub fn restore_bone_state(world: &mut World, state: CarriedBoneState) {
    restore_bone_selection(world, state.selection);
    expand_bones(world, &state.expanded);
    restore_pending_bone_edits(world, state.pending_edits);
}

/// Moves the state of each bone of the skeleton to the entity of the bone `renumbered` names.
pub fn renumber_bone_state(
    world: &mut World,
    skeleton_id: SkeletonId,
    renumbered: impl Fn(BoneId) -> Option<BoneId>,
) {
    let state = take_bone_state(world).renumbered_in(skeleton_id, renumbered);

    restore_bone_state(world, state);
}

/// Respawns the bone entities of every skeleton; a bone whose id still exists keeps its entity, its
/// selection, its expansion and its pending edit.
pub fn rebuild_bone_entities(world: &mut World, assets: &AssetStorage) {
    let carried_state = take_bone_state(world);

    let owners: Vec<Entity> = world
        .iter_components::<SkeletonBones>()
        .map(|(owner, _)| owner)
        .collect();
    for owner in owners {
        respawn_bone_entities(world, assets, owner);
    }

    restore_bone_state(world, carried_state);
}

/// Respawns the bone entities of one model's skeletons, carrying the bone state like `rebuild_bone_entities`.
pub fn rebuild_model_bone_entities(world: &mut World, assets: &AssetStorage, owner: Entity) {
    let carried_state = take_bone_state(world);

    respawn_bone_entities(world, assets, owner);

    restore_bone_state(world, carried_state);
}

fn respawn_bone_entities(world: &mut World, assets: &AssetStorage, owner: Entity) {
    let Some(skeleton_bones) = world.get_component::<SkeletonBones>(owner).cloned() else {
        return;
    };
    despawn_bone_entities(world, owner, &skeleton_bones);

    let tables = skeleton_bones
        .tables
        .iter()
        .filter_map(|table| {
            let skeleton = assets.get_skeleton_by_skeleton_id(table.skeleton_id)?;
            let slots = BoneEntitySlots::of_table(table);

            Some(spawn_bone_entities(world, owner, skeleton, slots))
        })
        .collect();
    world.insert_component(owner, SkeletonBones { tables });
}

/// The transform a bone entity is spawned with: its rest pose local to the parent bone.
pub fn rest_bone_transform(
    world: &World,
    assets: &AssetStorage,
    bone_entity: Entity,
) -> Option<Transform> {
    let bone = world.get_component::<BoneEntity>(bone_entity)?;
    let skeleton = assets.get_skeleton_by_skeleton_id(bone.skeleton_id)?;
    let rest_local = skeleton.get_bone(bone.bone_id)?.local_transform;
    let (translation, rotation, scale) = decompose_transform(&rest_local);

    Some(Transform {
        translation,
        rotation,
        scale,
    })
}

pub fn write_bone_pose(
    world: &mut World,
    owner: Entity,
    skeleton_id: SkeletonId,
    pose: &SkeletonPose,
) {
    let Some(bone_entities) = world
        .get_component::<SkeletonBones>(owner)
        .and_then(|skeleton_bones| skeleton_bones.table(skeleton_id))
        .map(|table| table.entities.clone())
    else {
        return;
    };

    for (entity, local_pose) in bone_entities.into_iter().zip(&pose.bone_poses) {
        if let Some(transform) = world.get_component_mut::<Transform>(entity) {
            *transform = bone_transform(local_pose);
        }
    }
}

pub fn find_skeleton_owner(world: &World, skeleton_id: SkeletonId) -> Option<Entity> {
    world
        .iter_components::<SkeletonBones>()
        .find(|(_, skeleton_bones)| skeleton_bones.table(skeleton_id).is_some())
        .map(|(owner, _)| owner)
}

pub fn find_bone_entity(world: &World, skeleton_id: SkeletonId, bone_id: BoneId) -> Option<Entity> {
    world
        .iter_components::<SkeletonBones>()
        .find_map(|(_, skeleton_bones)| skeleton_bones.entity(skeleton_id, bone_id))
}

fn bone_globals_of_owner(
    world: &World,
    owner: Entity,
    skeleton_id: SkeletonId,
) -> Option<Vec<Mat4>> {
    let skeleton_bones = world.get_component::<SkeletonBones>(owner)?;
    let table = skeleton_bones.table(skeleton_id)?;

    table
        .entities
        .iter()
        .map(|entity| {
            world
                .get_component::<GlobalTransform>(*entity)
                .map(|global| global.0)
        })
        .collect()
}

pub fn skeleton_owner_world_transform(world: &World, skeleton_id: SkeletonId) -> Mat4 {
    find_skeleton_owner(world, skeleton_id)
        .and_then(|owner| world.get_component::<GlobalTransform>(owner))
        .map_or(Mat4::IDENTITY, |global| global.0)
}

pub fn bone_world_transforms(world: &World, skeleton_id: SkeletonId) -> Vec<Mat4> {
    find_skeleton_owner(world, skeleton_id)
        .and_then(|owner| bone_globals_of_owner(world, owner, skeleton_id))
        .unwrap_or_default()
}

pub fn bone_model_transforms(
    world: &World,
    owner: Entity,
    skeleton_id: SkeletonId,
) -> Option<Vec<Mat4>> {
    let world_from_model = world
        .get_component::<GlobalTransform>(owner)
        .map_or(Mat4::IDENTITY, |global| global.0);
    let model_from_world = world_from_model.inverse();

    let world_transforms = bone_globals_of_owner(world, owner, skeleton_id)?;
    Some(
        world_transforms
            .iter()
            .map(|world_from_bone| model_from_world * *world_from_bone)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use thyllore_anim_core::{Bone, BoneId};

    fn make_skeleton(bone_count: usize) -> Skeleton {
        let mut skeleton = Skeleton::new("test");
        skeleton.id = 0;

        for i in 0..bone_count {
            let parent_id = if i == 0 {
                None
            } else {
                Some((i - 1) as BoneId)
            };
            let bone = Bone {
                id: i as BoneId,
                name: format!("bone_{}", i),
                parent_id,
                children: Vec::new(),
                local_transform: Mat4::IDENTITY,
                inverse_bind_pose: Mat4::IDENTITY,
                node_index: None,
            };
            skeleton.bones.push(bone);
        }

        skeleton.root_bone_ids = vec![0];
        skeleton
    }

    #[test]
    fn spawn_bone_entities_parents_each_bone_under_its_parent_bone() {
        let mut world = World::new();
        let owner = world.spawn();
        let skeleton = make_skeleton(3);

        let result = spawn_bone_entities(&mut world, owner, &skeleton, BoneEntitySlots::default());

        assert_eq!(result.entities.len(), 3);

        let root_entity = result.entities[0];
        let mid_entity = result.entities[1];
        let tip_entity = result.entities[2];

        let root_parent = world.get_component::<Parent>(root_entity);
        assert!(root_parent.is_some());
        assert_eq!(
            root_parent.unwrap().0,
            result.root,
            "root bone's parent should be the skeleton root"
        );
        assert_eq!(world.get_component::<Parent>(result.root).unwrap().0, owner);

        let mid_parent = world.get_component::<Parent>(mid_entity);
        assert!(mid_parent.is_some());
        assert_eq!(
            mid_parent.unwrap().0,
            root_entity,
            "mid bone's parent should be root's entity"
        );

        let tip_parent = world.get_component::<Parent>(tip_entity);
        assert!(tip_parent.is_some());
        assert_eq!(
            tip_parent.unwrap().0,
            mid_entity,
            "tip bone's parent should be mid's entity"
        );
    }

    #[test]
    fn a_bone_listed_before_its_parent_hangs_under_its_parent() {
        let mut world = World::new();
        let owner = world.spawn();
        let mut skeleton = make_skeleton(2);
        skeleton.bones[0].parent_id = Some(1);
        skeleton.bones[1].parent_id = None;
        skeleton.bones[1].children = vec![0];
        skeleton.root_bone_ids = vec![1];

        let table = spawn_bone_entities(&mut world, owner, &skeleton, BoneEntitySlots::default());

        let child_listed_first = table.entities[0];
        let parent_listed_second = table.entities[1];
        assert_eq!(
            world.get_component::<Parent>(child_listed_first).unwrap().0,
            parent_listed_second
        );
        assert_eq!(
            world
                .get_component::<Parent>(parent_listed_second)
                .unwrap()
                .0,
            table.root
        );
    }

    #[test]
    fn spawned_bones_and_their_skeleton_root_are_structure_locked() {
        let mut world = World::new();
        let owner = world.spawn();

        let table = spawn_bone_entities(
            &mut world,
            owner,
            &make_skeleton(2),
            BoneEntitySlots::default(),
        );

        for entity in table.entities.iter().copied().chain([table.root]) {
            assert!(world.has_component::<StructureLocked>(entity));
        }
        assert!(!world.has_component::<StructureLocked>(owner));
    }

    #[test]
    fn propagated_bones_keep_the_skeleton_root_transform() {
        let mut world = World::new();
        let owner = world.spawn();
        world.insert_component(owner, Transform::default());
        world.insert_component(owner, GlobalTransform(Mat4::IDENTITY));

        let mut skeleton = make_skeleton(2);
        skeleton.root_transform = Mat4::from_scale(Vec3::splat(100.0));
        skeleton.bones[0].children = vec![1];
        skeleton.bones[1].local_transform = Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0));
        let table = spawn_bone_entities(&mut world, owner, &skeleton, BoneEntitySlots::default());
        world.insert_component(
            owner,
            SkeletonBones {
                tables: vec![table],
            },
        );

        crate::ecs::systems::transform_propagation_system(&mut world);

        let model_from_bone = bone_model_transforms(&world, owner, skeleton.id).unwrap();
        let expected = compute_pose_global_transforms(&skeleton, &create_pose_from_rest(&skeleton));
        assert!(model_from_bone[1].abs_diff_eq(expected[1], 1e-4));
        assert!(model_from_bone[1]
            .w_axis
            .abs_diff_eq(glam::Vec4::new(0.0, 100.0, 0.0, 1.0), 1e-4));
    }

    fn spawn_owner_with_chain(world: &mut World, owner_translation: Vec3) -> (Entity, Skeleton) {
        let owner = world.spawn();
        world.insert_component(
            owner,
            Transform {
                translation: owner_translation,
                ..Default::default()
            },
        );
        world.insert_component(
            owner,
            GlobalTransform(Mat4::from_translation(owner_translation)),
        );

        let mut skeleton = make_skeleton(3);
        let bone_count = skeleton.bones.len();
        for bone in &mut skeleton.bones {
            bone.local_transform = Mat4::from_translation(Vec3::Y);
            bone.children = Some(bone.id + 1)
                .filter(|child| (*child as usize) < bone_count)
                .into_iter()
                .collect();
        }
        let table = spawn_bone_entities(world, owner, &skeleton, BoneEntitySlots::default());
        world.insert_component(
            owner,
            SkeletonBones {
                tables: vec![table],
            },
        );

        (owner, skeleton)
    }

    #[test]
    fn spawned_bones_stand_in_the_rest_pose_under_the_owner() {
        let mut world = World::new();
        let (_, skeleton) = spawn_owner_with_chain(&mut world, Vec3::new(5.0, 0.0, 0.0));

        let world_from_bone = bone_world_transforms(&world, skeleton.id);

        let tip_position = world_from_bone[2].w_axis.truncate();
        assert_eq!(tip_position, Vec3::new(5.0, 3.0, 0.0));
    }

    #[test]
    fn written_pose_reaches_model_space_transforms_after_propagation() {
        let mut world = World::new();
        let (owner, skeleton) = spawn_owner_with_chain(&mut world, Vec3::new(5.0, 0.0, 0.0));
        let mut pose = create_pose_from_rest(&skeleton);
        pose.bone_poses[1].translation = Vec3::new(0.0, 0.0, 2.0);

        write_bone_pose(&mut world, owner, skeleton.id, &pose);
        crate::ecs::systems::transform_propagation_system(&mut world);

        let model_from_bone = bone_model_transforms(&world, owner, skeleton.id).unwrap();
        assert_eq!(
            model_from_bone,
            compute_pose_global_transforms(&skeleton, &pose)
        );
    }

    #[test]
    fn rebuild_keeps_the_entity_of_each_remaining_bone_and_takes_out_the_removed_one() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        let (owner, mut skeleton) = spawn_owner_with_chain(&mut world, Vec3::ZERO);
        let old_entities = world.get_component::<SkeletonBones>(owner).unwrap().tables[0]
            .entities
            .clone();
        skeleton.bones.truncate(2);
        skeleton.bones[1].children.clear();
        assets.add_skeleton(crate::asset::SkeletonAsset {
            id: 0,
            skeleton_id: skeleton.id,
            skeleton,
        });

        rebuild_bone_entities(&mut world, &assets);

        let rebuilt = world.get_component::<SkeletonBones>(owner).unwrap().tables[0].clone();
        assert_eq!(rebuilt.entities, old_entities[..2]);
        assert_eq!(rebuilt.spare_entities, old_entities[2..]);
        assert!(rebuilt
            .spare_entities
            .iter()
            .all(|entity| !world.is_alive(*entity)));
        assert_eq!(
            world.get_component::<Children>(owner).unwrap().0,
            vec![rebuilt.root]
        );
        assert_eq!(
            world.get_component::<Children>(rebuilt.root).unwrap().0,
            vec![rebuilt.entities[0]]
        );
    }

    fn expanded_bone_ids(world: &World, owner: Entity) -> Vec<usize> {
        let table = &world.get_component::<SkeletonBones>(owner).unwrap().tables[0];
        table
            .entities
            .iter()
            .enumerate()
            .filter(|(_, entity)| {
                world
                    .get_component::<EditorDisplay>(**entity)
                    .unwrap()
                    .expanded
            })
            .map(|(bone_id, _)| bone_id)
            .collect()
    }

    #[test]
    fn rebuild_keeps_the_expanded_bones_expanded() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        let (owner, skeleton) = spawn_owner_with_chain(&mut world, Vec3::ZERO);
        let bone_1 = find_bone_entity(&world, skeleton.id, 1).unwrap();
        expand_entity(&mut world, bone_1);
        assets.add_skeleton(crate::asset::SkeletonAsset {
            id: 0,
            skeleton_id: skeleton.id,
            skeleton,
        });

        rebuild_bone_entities(&mut world, &assets);

        assert_eq!(expanded_bone_ids(&world, owner), vec![1]);
    }

    #[test]
    fn renumbering_moves_the_expansion_and_drops_it_for_a_removed_bone() {
        let mut world = World::new();
        let (owner, skeleton) = spawn_owner_with_chain(&mut world, Vec3::ZERO);
        for bone_id in [0, 2] {
            let bone = find_bone_entity(&world, skeleton.id, bone_id).unwrap();
            expand_entity(&mut world, bone);
        }

        renumber_bone_state(&mut world, skeleton.id, |bone_id| bone_id.checked_sub(1));

        assert_eq!(expanded_bone_ids(&world, owner), vec![1]);
    }

    #[test]
    fn every_skeleton_of_a_model_keeps_its_own_bone_table_across_a_rebuild() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        let owner = world.spawn();
        let bone_counts = [3_usize, 2];
        for (skeleton_id, bone_count) in bone_counts.into_iter().enumerate() {
            let mut skeleton = make_skeleton(bone_count);
            skeleton.id = skeleton_id as SkeletonId;
            assets.add_skeleton(crate::asset::SkeletonAsset {
                id: skeleton_id as crate::asset::AssetId,
                skeleton_id: skeleton.id,
                skeleton,
            });
        }
        spawn_skeleton_bones(&mut world, &assets, owner, &[0, 1]);

        rebuild_bone_entities(&mut world, &assets);

        let skeleton_bones = world.get_component::<SkeletonBones>(owner).unwrap().clone();
        for (skeleton_id, bone_count) in bone_counts.into_iter().enumerate() {
            let table = skeleton_bones.table(skeleton_id as SkeletonId).unwrap();
            assert_eq!(table.entities.len(), bone_count);
            assert!(table.entities.iter().all(|entity| {
                world
                    .get_component::<BoneEntity>(*entity)
                    .unwrap()
                    .skeleton_id
                    == skeleton_id as SkeletonId
            }));
        }
        let skeleton_roots: Vec<Entity> = skeleton_bones
            .tables
            .iter()
            .map(|table| table.root)
            .collect();
        assert_eq!(
            world.get_component::<Children>(owner).unwrap().0,
            skeleton_roots
        );
    }

    #[test]
    fn skeleton_bones_maps_every_bone_id_to_its_entity() {
        let mut world = World::new();
        let owner = world.spawn();
        let skeleton = make_skeleton(3);

        let result = spawn_bone_entities(&mut world, owner, &skeleton, BoneEntitySlots::default());

        for (i, bone) in skeleton.bones.iter().enumerate() {
            let entity = result.entity(bone.id);
            assert!(entity.is_some(), "bone {} should have an entity", bone.id);
            assert_eq!(
                entity.unwrap(),
                result.entities[i],
                "bone {}'s entity should match the table at index {}",
                bone.id,
                i
            );
        }
    }
}
