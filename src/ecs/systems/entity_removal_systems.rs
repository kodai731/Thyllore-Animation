use crate::asset::AssetStorage;
use crate::ecs::component::{
    ClipScheduleRecord, ConstraintSet, ImportedModel, MorphWeights, SpringBoneSetup,
};
use crate::ecs::resource::{
    EditCommand, EditCommandAfter, EditEntry, EditHistory, EntityRemovalCommand,
    EntityRemovalQueue, HierarchyState, RemovedEntity,
};
use crate::ecs::systems::spring_bone_bake_systems::schedule_without_untouched_bake;
use crate::ecs::systems::{
    ensure_scalar_entity_clip, hierarchy_deselect_all, record_clip_schedule,
    record_entity_clip_schedule, request_recorded_clip_schedule, ScheduleRecordReader,
};
use crate::ecs::world::{Children, Entity, Parent, Transform, Visible, World};
use crate::hooks::effect_spawn::{find_effect_key, find_effect_without_room};
use crate::scene::{capture_owned_scene_entities, find_scene_owner_entities, restore_scene_entity};
use thyllore_scene_core::SceneComponent;

const REMOVAL_DESCRIPTION: &str = "Delete entities";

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

/// Puts the removed entities back under their ids and leaves the redo that removes them. A removal
/// that still waits in the queue is withdrawn instead, since its entities never left. Returns the
/// effect key of each entity the scene had no room for; those stay removed and leave the history.
pub fn undo_entity_removal(
    world: &mut World,
    assets: &mut AssetStorage,
    removed: &[RemovedEntity],
    description: &'static str,
) -> Vec<&'static str> {
    let restoration = if withdraw_queued_removal(world, removed) {
        EntityRestoration {
            restored: removed.to_vec(),
            refused_effect_keys: Vec::new(),
        }
    } else {
        restore_removed_entities(world, assets, removed)
    };

    if !restoration.restored.is_empty() {
        world.resource_mut::<EditHistory>().push_to_redo(EditEntry {
            command: EditCommand::EntitiesRemoved {
                removed: restoration.restored,
                description,
            },
            after: EditCommandAfter::Empty,
        });
    }
    restoration.refused_effect_keys
}

struct EntityRestoration {
    restored: Vec<RemovedEntity>,
    refused_effect_keys: Vec<&'static str>,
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

fn withdraw_queued_removal(world: &World, removed: &[RemovedEntity]) -> bool {
    let mut is_withdrawn = false;
    world.resource_mut::<EntityRemovalQueue>().retain(
        |EntityRemovalCommand::DeleteEntities { entities }| {
            let removes_them = !is_withdrawn
                && removed
                    .iter()
                    .all(|removed_entity| entities.contains(&removed_entity.entity));
            is_withdrawn |= removes_them;

            !removes_them
        },
    );

    is_withdrawn
}

/// An effect whose instance limit is reached stays removed; every other entity comes back.
fn restore_removed_entities(
    world: &mut World,
    assets: &mut AssetStorage,
    removed: &[RemovedEntity],
) -> EntityRestoration {
    let mut restoration = EntityRestoration {
        restored: Vec::new(),
        refused_effect_keys: Vec::new(),
    };

    for removed_entity in removed {
        let effect_without_room = removed_entity
            .effect_key
            .and_then(|effect_key| find_effect_without_room(world, &[effect_key]));
        if let Some(effect_key) = effect_without_room {
            restoration.refused_effect_keys.push(effect_key);
            continue;
        }

        restore_removed_entity(world, assets, removed_entity);
        restoration.restored.push(removed_entity.clone());
    }

    restoration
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

    let rigged_model_count = held_roots
        .iter()
        .filter(|root| has_constraints_or_spring_bones(world, **root))
        .count();
    if rigged_model_count > 0 {
        msg_warn!(
            "{} deleted models had constraints or spring bones; undo reads their files again, without the edits made to those",
            rigged_model_count
        );
    }

    let changed_mesh_model_count = held_roots
        .iter()
        .filter(|root| has_hidden_meshes_or_blend_shape_weights(world, **root))
        .count();
    if changed_mesh_model_count > 0 {
        msg_warn!(
            "{} deleted models had hidden meshes or blend shape weights; undo shows every mesh of their files again, with the weights of the files",
            changed_mesh_model_count
        );
    }
}

fn has_constraints_or_spring_bones(world: &World, model_entity: Entity) -> bool {
    let has_constraints = world
        .get_component::<ConstraintSet>(model_entity)
        .is_some_and(|constraint_set| !constraint_set.constraints.is_empty());
    let has_spring_bones = world
        .get_component::<SpringBoneSetup>(model_entity)
        .is_some_and(|setup| !setup.chains.is_empty() || !setup.colliders.is_empty());

    has_constraints || has_spring_bones
}

fn has_hidden_meshes_or_blend_shape_weights(world: &World, model_entity: Entity) -> bool {
    if !world.has_component::<ImportedModel>(model_entity) {
        return false;
    }

    collect_entity_trees(world, &[model_entity])
        .into_iter()
        .filter(|entity| *entity != model_entity)
        .any(|entity| {
            let is_hidden = world
                .get_component::<Visible>(entity)
                .is_some_and(|visible| !visible.0.is_visible());
            let has_weights = world
                .get_component::<MorphWeights>(entity)
                .is_some_and(|morph| morph.weights.iter().any(|weight| *weight != 0.0));

            is_hidden || has_weights
        })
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
                clip_schedule: record_surviving_clip_schedule(world, entity),
                parent: world.get_component::<Parent>(entity).map(|parent| parent.0),
                transform: world.get_component::<Transform>(entity).cloned(),
                visible: world.get_component::<Visible>(entity).cloned(),
                effect_key: find_effect_key(world, entity),
            }
        })
        .collect()
}

/// The schedule the entity plays once its removal released what leaves with it.
fn record_surviving_clip_schedule(world: &World, entity: Entity) -> Option<ClipScheduleRecord> {
    match schedule_without_untouched_bake(world, entity) {
        Some(schedule) => Some(record_clip_schedule(
            world,
            entity,
            &schedule,
            ScheduleRecordReader::OpenScene,
        )),
        None => record_entity_clip_schedule(world, entity, ScheduleRecordReader::OpenScene),
    }
}

fn restore_removed_entity(world: &mut World, assets: &mut AssetStorage, removed: &RemovedEntity) {
    let entity = removed.entity;
    if !restore_scene_entity(world, assets, entity, &removed.scene_entity) {
        return;
    }
    if let Some(parent) = removed.parent {
        restore_parent_link(world, parent, entity);
    }

    match &removed.clip_schedule {
        Some(clip_schedule) => request_recorded_clip_schedule(world, entity, clip_schedule.clone()),
        None => ensure_scalar_entity_clip(world, assets, entity),
    }

    if let Some(transform) = &removed.transform {
        world.insert_component(entity, transform.clone());
    }
    if let Some(visible) = &removed.visible {
        world.insert_component(entity, visible.clone());
    }
}

/// A parent that left the scene and did not come back leaves the entity a root.
fn restore_parent_link(world: &mut World, parent: Entity, child: Entity) {
    if !world.has_component::<Transform>(parent) {
        return;
    }

    world.insert_component(child, Parent(parent));
    world.add_child(parent, child);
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
    use crate::ecs::component::ClipSchedule;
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

    fn undo_last_removal(world: &mut World, assets: &mut AssetStorage) -> Vec<&'static str> {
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
        undo_last_removal(&mut world, &mut assets);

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
        undo_last_removal(&mut world, &mut assets);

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
        undo_last_removal(&mut world, &mut assets);
        undo_last_removal(&mut world, &mut assets);

        assert_eq!(find_entity_clip_id(&world, first), Some(first_clip));
        assert_eq!(find_entity_clip_id(&world, second), Some(second_clip));
        assert_eq!(world.resource::<ClipLibrary>().source_clips.len(), 2);
    }

    fn world_with_probes_at_the_limit() -> (World, AssetStorage, Vec<Entity>) {
        let mut world = world_with_scene_hooks();
        world.insert_resource(HierarchyState::default());
        world.insert_resource(EntityRemovalQueue::default());
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(EffectSpawnHooks::collect().expect("unique spawn keys"));
        let mut assets = AssetStorage::new();
        while spawn_effect_instance(&mut world, &mut assets, "probe").is_some() {}
        let probes_at_the_limit = entities_with::<ProbeOwner>(&world);

        (world, assets, probes_at_the_limit)
    }

    #[test]
    fn undo_is_refused_while_the_scene_has_no_room_for_the_instance() {
        let (mut world, mut assets, probes_at_the_limit) = world_with_probes_at_the_limit();
        let removed_probe = probes_at_the_limit[0];

        remove_entity_trees(&mut world, &[removed_probe]);
        apply_queued_removals(&mut world);
        spawn_effect_instance(&mut world, &mut assets, "probe").expect("room for a probe");
        let refused_effect_keys = undo_last_removal(&mut world, &mut assets);

        assert_eq!(refused_effect_keys, vec!["probe"]);
        assert_eq!(
            entities_with::<ProbeOwner>(&world).len(),
            probes_at_the_limit.len()
        );
        assert!(!world.resource::<EditHistory>().can_redo());
    }

    #[test]
    fn undo_adds_the_entities_the_scene_has_room_for_and_refuses_the_rest() {
        let (mut world, mut assets, probes_at_the_limit) = world_with_probes_at_the_limit();
        let removed_probes = [probes_at_the_limit[0], probes_at_the_limit[1]];

        remove_entity_trees(&mut world, &removed_probes);
        apply_queued_removals(&mut world);
        spawn_effect_instance(&mut world, &mut assets, "probe").expect("room for a probe");
        let refused_effect_keys = undo_last_removal(&mut world, &mut assets);

        assert_eq!(refused_effect_keys, vec!["probe"]);
        assert!(entities_with::<ProbeOwner>(&world).contains(&removed_probes[0]));
        assert!(!entities_with::<ProbeOwner>(&world).contains(&removed_probes[1]));
        redo_last_removal(&mut world);
        assert_eq!(apply_queued_removals(&mut world), vec![removed_probes[0]]);
    }

    #[test]
    fn undo_of_an_entity_removed_without_a_clip_gives_it_none() {
        let (mut world, probe) = world_with_a_probe(0.5);
        let mut assets = AssetStorage::new();
        ensure_scalar_entity_clip(&mut world, &mut assets, probe);
        let clip_id = find_entity_clip_id(&world, probe).expect("clip");
        world.resource_mut::<ClipLibrary>().remove(clip_id);
        world
            .get_component_mut::<ClipSchedule>(probe)
            .expect("schedule")
            .instances
            .clear();

        remove_entity_trees(&mut world, &[probe]);
        apply_queued_removals(&mut world);
        undo_last_removal(&mut world, &mut assets);

        assert!(world.resource::<ClipLibrary>().source_clips.is_empty());
        assert!(world
            .get_component::<ClipSchedule>(probe)
            .is_some_and(|schedule| schedule.instances.is_empty()));
    }

    #[test]
    fn redo_removes_the_entity_the_undo_added_and_can_be_undone_again() {
        let (mut world, probe) = world_with_a_probe(0.5);
        let mut assets = AssetStorage::new();
        remove_entity_trees(&mut world, &[probe]);
        apply_queued_removals(&mut world);
        undo_last_removal(&mut world, &mut assets);

        redo_last_removal(&mut world);

        assert_eq!(apply_queued_removals(&mut world), vec![probe]);
        undo_last_removal(&mut world, &mut assets);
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
        undo_last_removal(&mut world, &mut assets);
        for entity in entities_with::<ProbeOwner>(&world) {
            world.despawn(entity);
        }

        redo_last_removal(&mut world);

        assert!(apply_queued_removals(&mut world).is_empty());
        assert!(!world.resource::<EditHistory>().can_undo());
    }

    #[test]
    fn undo_in_the_frame_of_the_removal_withdraws_it_and_the_entity_stays() {
        let (mut world, probe) = world_with_a_probe(0.5);
        let mut assets = AssetStorage::new();

        remove_entity_trees(&mut world, &[probe]);
        undo_last_removal(&mut world, &mut assets);

        assert!(apply_queued_removals(&mut world).is_empty());
        assert_eq!(entities_with::<ProbeOwner>(&world), vec![probe]);
        assert!(world.resource::<EditHistory>().can_redo());
    }

    #[test]
    fn undo_puts_a_removed_child_back_under_its_parent_once() {
        let (mut world, parent) = world_with_a_probe(0.5);
        let mut assets = AssetStorage::new();
        let child = spawn_scene_owner(&mut world, "child", ProbeOwner::default());
        world.insert_component(child, Parent(parent));
        world.add_child(parent, child);
        let children_of_parent = |world: &World| {
            world
                .get_component::<Children>(parent)
                .map(|children| children.0.clone())
        };

        remove_entity_trees(&mut world, &[child]);
        apply_queued_removals(&mut world);
        let children_after_removal = children_of_parent(&world);
        undo_last_removal(&mut world, &mut assets);

        assert_eq!(children_after_removal, Some(Vec::new()));
        assert_eq!(children_of_parent(&world), Some(vec![child]));
        assert_eq!(
            world.get_component::<Parent>(child).map(|parent| parent.0),
            Some(parent)
        );
    }
}
