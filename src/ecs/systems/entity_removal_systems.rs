use crate::asset::AssetStorage;
use crate::ecs::component::{ClipScheduleRecord, ImportedModel};
use crate::ecs::resource::{
    EditCommand, EditCommandAfter, EditEntry, EditHistory, EntityRemovalCommand,
    EntityRemovalQueue, HierarchyState, RemovedEntity,
};
use crate::ecs::systems::{
    ensure_scalar_entity_clip, hierarchy_deselect_all, record_entity_clip_schedule,
    request_recorded_clip_schedule,
};
use crate::ecs::world::{Children, Entity, Transform, Visible, World};
use crate::hooks::effect_spawn::{find_effect_key, find_effect_without_room};
use crate::scene::{capture_owned_scene_entities, find_scene_owner_entities, restore_scene_entity};
use thyllore_scene_core::SceneComponent;

const REMOVAL_DESCRIPTION: &str = "Delete entities";

/// Why an undone removal cannot put its entities back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityRestoreError {
    InstanceLimitReached { effect_key: &'static str },
}

impl std::fmt::Display for EntityRestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EntityRestoreError::InstanceLimitReached { effect_key } => {
                write!(f, "the scene holds no room for another {effect_key}")
            }
        }
    }
}

/// Removes `roots` with their children and records what the scene holds of them for undo.
pub fn remove_entity_trees(world: &mut World, roots: &[Entity]) {
    warn_of_what_undo_cannot_restore(world, roots);

    let removed = queue_entity_tree_removal(world, roots);
    if removed.is_empty() {
        return;
    }

    world
        .resource_mut::<EditHistory>()
        .push_entities_removed(removed, REMOVAL_DESCRIPTION);
}

/// Removes those of `roots` the scene holds, the only ones an undo adds again.
pub fn remove_scene_held_entity_trees(world: &mut World, roots: &[Entity]) {
    let scene_owners = find_scene_owner_entities(world);
    let scene_held: Vec<Entity> = roots
        .iter()
        .copied()
        .filter(|root| scene_owners.contains(root))
        .collect();

    remove_entity_trees(world, &scene_held);
}

/// Puts the removed entities back under their ids and leaves the redo that removes them.
pub fn undo_entity_removal(
    world: &mut World,
    assets: &mut AssetStorage,
    removed: &[RemovedEntity],
    description: &'static str,
) -> Result<(), EntityRestoreError> {
    let effect_keys: Vec<&'static str> = removed
        .iter()
        .filter_map(|removed_entity| removed_entity.effect_key)
        .collect();
    if let Some(effect_key) = find_effect_without_room(world, &effect_keys) {
        return Err(EntityRestoreError::InstanceLimitReached { effect_key });
    }

    for removed_entity in removed {
        restore_removed_entity(world, assets, removed_entity);
    }

    world.resource_mut::<EditHistory>().push_to_redo(EditEntry {
        command: EditCommand::EntitiesRemoved {
            removed: removed.to_vec(),
            description,
        },
        after: EditCommandAfter::Empty,
    });
    Ok(())
}

/// Removes the restored entities that are still in the scene and leaves the undo that adds them again.
pub fn redo_entity_removal(
    world: &mut World,
    restored: &[RemovedEntity],
    description: &'static str,
) {
    let scene_owners = find_scene_owner_entities(world);
    let remaining: Vec<Entity> = restored
        .iter()
        .map(|removed_entity| removed_entity.entity)
        .filter(|entity| scene_owners.contains(entity))
        .collect();

    let removed = queue_entity_tree_removal(world, &remaining);
    if removed.is_empty() {
        return;
    }

    world.resource_mut::<EditHistory>().push_to_undo(EditEntry {
        command: EditCommand::EntitiesRemoved {
            removed,
            description,
        },
        after: EditCommandAfter::Empty,
    });
}

fn warn_of_what_undo_cannot_restore(world: &World, roots: &[Entity]) {
    let scene_owners = find_scene_owner_entities(world);
    let held_roots: Vec<Entity> = roots
        .iter()
        .copied()
        .filter(|root| scene_owners.contains(root))
        .collect();
    let held_entities = collect_entity_trees(world, &held_roots);

    let unheld_count = roots
        .iter()
        .filter(|root| !held_entities.contains(root))
        .count();
    if unheld_count > 0 {
        msg_warn!(
            "{} deleted entities are not part of the scene; undo cannot bring them back",
            unheld_count
        );
    }

    let edited_model_count = held_roots
        .iter()
        .filter(|root| has_skeleton_edits(world, **root))
        .count();
    if edited_model_count > 0 {
        msg_warn!(
            "{} deleted models had skeleton edits; undo reads their files again, without those edits",
            edited_model_count
        );
    }
}

fn has_skeleton_edits(world: &World, model_entity: Entity) -> bool {
    let Some(imported) = world.get_component::<ImportedModel>(model_entity) else {
        return false;
    };

    world
        .resource::<EditHistory>()
        .holds_skeleton_edits(&imported.skeleton_ids)
}

fn queue_entity_tree_removal(world: &mut World, roots: &[Entity]) -> Vec<RemovedEntity> {
    let entities = collect_entity_trees(world, roots);
    if entities.is_empty() {
        return Vec::new();
    }

    let removed = capture_removed_entities(world, &entities);
    hierarchy_deselect_all(&mut world.resource_mut::<HierarchyState>());
    world
        .resource_mut::<EntityRemovalQueue>()
        .push(EntityRemovalCommand::DeleteEntities { entities });

    removed
}

fn capture_removed_entities(world: &World, entities: &[Entity]) -> Vec<RemovedEntity> {
    capture_owned_scene_entities(world, entities)
        .into_iter()
        .map(|(entity, mut scene_entity)| {
            scene_entity.components.remove(ClipScheduleRecord::TYPE_KEY);

            RemovedEntity {
                entity,
                scene_entity,
                clip_schedule: record_entity_clip_schedule(world, entity),
                transform: world.get_component::<Transform>(entity).cloned(),
                visible: world.get_component::<Visible>(entity).cloned(),
                effect_key: find_effect_key(world, entity),
            }
        })
        .collect()
}

fn restore_removed_entity(world: &mut World, assets: &mut AssetStorage, removed: &RemovedEntity) {
    let entity = removed.entity;
    if !restore_scene_entity(world, assets, entity, &removed.scene_entity) {
        return;
    }

    if let Some(clip_schedule) = &removed.clip_schedule {
        request_recorded_clip_schedule(world, entity, clip_schedule.clone());
    }
    ensure_scalar_entity_clip(world, assets, entity);

    if let Some(transform) = &removed.transform {
        world.insert_component(entity, transform.clone());
    }
    if let Some(visible) = &removed.visible {
        world.insert_component(entity, visible.clone());
    }
}

fn collect_entity_trees(world: &World, roots: &[Entity]) -> Vec<Entity> {
    let mut entities = Vec::new();
    for &root in roots {
        collect_entity_tree(world, root, &mut entities);
    }

    entities
}

fn collect_entity_tree(world: &World, entity: Entity, out: &mut Vec<Entity>) {
    if out.contains(&entity) {
        return;
    }
    out.push(entity);

    let children = world
        .get_component::<Children>(entity)
        .map(|children| children.0.clone())
        .unwrap_or_default();

    for child in children {
        collect_entity_tree(world, child, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resource::ClipLibrary;
    use crate::ecs::systems::find_entity_clip_id;
    use crate::ecs::world::{Name, Visibility};
    use crate::hooks::effect_spawn::{spawn_effect_instance, EffectSpawnHooks};
    use crate::hooks::scene::{entities_with, spawn_scene_owner};
    use crate::scene::test_support::ProbeOwner;
    use crate::scene::world_with_scene_hooks;
    use glam::{Quat, Vec3};

    fn world_with_a_probe(level: f32) -> (World, Entity) {
        let mut world = world_with_scene_hooks();
        world.insert_resource(HierarchyState::default());
        world.insert_resource(EntityRemovalQueue::default());
        world.insert_resource(EditHistory::new(8));
        let probe = spawn_scene_owner(
            &mut world,
            "probe",
            ProbeOwner {
                position: [1.0, 2.0, 3.0],
                level,
            },
        );
        (world, probe)
    }

    fn apply_queued_removals(world: &mut World) -> Vec<Entity> {
        let removals = world.resource_mut::<EntityRemovalQueue>().take();
        let mut despawned = Vec::new();
        for EntityRemovalCommand::DeleteEntities { entities } in removals {
            for entity in entities {
                world.despawn(entity);
                despawned.push(entity);
            }
        }
        despawned
    }

    fn undo_last_removal(
        world: &mut World,
        assets: &mut AssetStorage,
    ) -> Result<(), EntityRestoreError> {
        let entry = world.resource_mut::<EditHistory>().pop_undo();
        let Some(EditEntry {
            command:
                EditCommand::EntitiesRemoved {
                    removed,
                    description,
                },
            ..
        }) = entry
        else {
            panic!("expected a recorded removal, got {entry:?}");
        };
        undo_entity_removal(world, assets, &removed, description)
    }

    fn redo_last_removal(world: &mut World) {
        let entry = world.resource_mut::<EditHistory>().pop_redo();
        let Some(EditEntry {
            command:
                EditCommand::EntitiesRemoved {
                    removed: restored,
                    description,
                },
            ..
        }) = entry
        else {
            panic!("expected an undone removal, got {entry:?}");
        };
        redo_entity_removal(world, &restored, description);
    }

    #[test]
    fn undo_adds_a_removed_scene_entity_again_with_its_values() {
        let (mut world, probe) = world_with_a_probe(7.5);
        let mut assets = AssetStorage::new();

        remove_entity_trees(&mut world, &[probe]);
        assert_eq!(apply_queued_removals(&mut world), vec![probe]);
        assert!(entities_with::<ProbeOwner>(&world).is_empty());
        undo_last_removal(&mut world, &mut assets).expect("restored");

        assert_eq!(entities_with::<ProbeOwner>(&world), vec![probe]);
        assert_eq!(
            world.get_component::<ProbeOwner>(probe).map(|p| p.level),
            Some(7.5)
        );
        assert_eq!(
            world.get_component::<Name>(probe).map(|n| n.0.as_str()),
            Some("probe")
        );
    }

    #[test]
    fn undo_gives_back_the_rotation_scale_and_visibility_the_scene_form_omits() {
        let (mut world, probe) = world_with_a_probe(0.5);
        let mut assets = AssetStorage::new();
        let rotation = Quat::from_rotation_y(1.0);
        let scale = Vec3::splat(3.0);
        let transform = world.get_component_mut::<Transform>(probe).expect("placed");
        transform.rotation = rotation;
        transform.scale = scale;
        world.insert_component(probe, Visible(Visibility::Hidden));

        remove_entity_trees(&mut world, &[probe]);
        apply_queued_removals(&mut world);
        undo_last_removal(&mut world, &mut assets).expect("restored");

        let restored = world.get_component::<Transform>(probe).expect("placed");
        assert_eq!((restored.rotation, restored.scale), (rotation, scale));
        assert_eq!(
            world
                .get_component::<Visible>(probe)
                .map(|visible| visible.0),
            Some(Visibility::Hidden)
        );
    }

    #[test]
    fn undo_gives_each_entity_its_own_clip_among_clips_of_one_name() {
        let (mut world, first) = world_with_a_probe(0.5);
        let mut assets = AssetStorage::new();
        let second = spawn_scene_owner(&mut world, "probe", ProbeOwner::default());
        ensure_scalar_entity_clip(&mut world, &mut assets, first);
        ensure_scalar_entity_clip(&mut world, &mut assets, second);
        let first_clip = find_entity_clip_id(&world, first).expect("first clip");
        let second_clip = find_entity_clip_id(&world, second).expect("second clip");

        remove_entity_trees(&mut world, &[first]);
        apply_queued_removals(&mut world);
        remove_entity_trees(&mut world, &[second]);
        apply_queued_removals(&mut world);
        undo_last_removal(&mut world, &mut assets).expect("restored");
        undo_last_removal(&mut world, &mut assets).expect("restored");

        assert_eq!(find_entity_clip_id(&world, first), Some(first_clip));
        assert_eq!(find_entity_clip_id(&world, second), Some(second_clip));
        assert_eq!(world.resource::<ClipLibrary>().source_clips.len(), 2);
    }

    #[test]
    fn undo_is_refused_while_the_scene_has_no_room_for_the_instance() {
        let mut world = world_with_scene_hooks();
        world.insert_resource(HierarchyState::default());
        world.insert_resource(EntityRemovalQueue::default());
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(EffectSpawnHooks::collect().expect("unique spawn keys"));
        let mut assets = AssetStorage::new();
        while spawn_effect_instance(&mut world, &mut assets, "probe").is_some() {}
        let probes_at_the_limit = entities_with::<ProbeOwner>(&world);
        let instance_limit = probes_at_the_limit.len();
        let removed_probe = probes_at_the_limit[0];

        remove_entity_trees(&mut world, &[removed_probe]);
        apply_queued_removals(&mut world);
        spawn_effect_instance(&mut world, &mut assets, "probe").expect("room for a probe");
        let refusal = undo_last_removal(&mut world, &mut assets);

        assert_eq!(
            refusal,
            Err(EntityRestoreError::InstanceLimitReached {
                effect_key: "probe"
            })
        );
        assert_eq!(entities_with::<ProbeOwner>(&world).len(), instance_limit);
        assert!(!world.resource::<EditHistory>().can_redo());
    }

    #[test]
    fn redo_removes_the_entity_the_undo_added_and_can_be_undone_again() {
        let (mut world, probe) = world_with_a_probe(0.5);
        let mut assets = AssetStorage::new();
        remove_entity_trees(&mut world, &[probe]);
        apply_queued_removals(&mut world);
        undo_last_removal(&mut world, &mut assets).expect("restored");

        redo_last_removal(&mut world);

        assert_eq!(apply_queued_removals(&mut world), vec![probe]);
        undo_last_removal(&mut world, &mut assets).expect("restored");
        assert_eq!(entities_with::<ProbeOwner>(&world).len(), 1);
    }

    #[test]
    fn removing_an_entity_the_scene_does_not_hold_records_nothing() {
        let (mut world, _) = world_with_a_probe(0.5);
        let prop = world.spawn();

        remove_entity_trees(&mut world, &[prop]);

        assert_eq!(apply_queued_removals(&mut world), vec![prop]);
        assert!(!world.resource::<EditHistory>().can_undo());
    }

    #[test]
    fn a_scene_held_removal_leaves_an_entity_the_scene_does_not_hold() {
        let (mut world, probe) = world_with_a_probe(0.5);
        let prop = world.spawn();

        remove_scene_held_entity_trees(&mut world, &[prop, probe]);

        assert_eq!(apply_queued_removals(&mut world), vec![probe]);
        assert!(world.resource::<EditHistory>().can_undo());
    }

    #[test]
    fn a_scene_held_removal_of_nothing_the_scene_holds_queues_nothing() {
        let (mut world, _) = world_with_a_probe(0.5);
        let prop = world.spawn();

        remove_scene_held_entity_trees(&mut world, &[prop]);

        assert!(apply_queued_removals(&mut world).is_empty());
        assert!(!world.resource::<EditHistory>().can_undo());
    }

    #[test]
    fn redo_after_the_restored_entity_left_the_scene_does_nothing() {
        let (mut world, probe) = world_with_a_probe(0.5);
        let mut assets = AssetStorage::new();
        remove_entity_trees(&mut world, &[probe]);
        apply_queued_removals(&mut world);
        undo_last_removal(&mut world, &mut assets).expect("restored");
        for entity in entities_with::<ProbeOwner>(&world) {
            world.despawn(entity);
        }

        redo_last_removal(&mut world);

        assert!(apply_queued_removals(&mut world).is_empty());
        assert!(!world.resource::<EditHistory>().can_undo());
    }
}
