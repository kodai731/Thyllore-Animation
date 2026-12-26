use crate::asset::AssetStorage;
use crate::ecs::resource::{
    EditCommand, EditCommandAfter, EditEntry, EditHistory, EntityRemovalCommand,
    EntityRemovalQueue, HierarchyState,
};
use crate::ecs::systems::hierarchy_deselect_all;
use crate::ecs::world::{Children, Entity, World};
use crate::scene::{
    add_scene_entities, capture_owned_scene_entities, find_scene_owner_entities, SceneEntity,
};

const REMOVAL_DESCRIPTION: &str = "Delete entities";

/// Removes `roots` with their children and records what the scene holds of them for undo.
pub fn remove_entity_trees(world: &mut World, roots: &[Entity]) {
    let removed = queue_entity_tree_removal(world, roots);
    if removed.is_empty() {
        return;
    }

    world
        .resource_mut::<EditHistory>()
        .push_entities_removed(removed, REMOVAL_DESCRIPTION);
}

/// Removes those of `roots` the scene holds, so that undo brings back everything the removal took.
pub fn remove_scene_held_entity_trees(world: &mut World, roots: &[Entity]) {
    let scene_owners = find_scene_owner_entities(world);
    let scene_held: Vec<Entity> = roots
        .iter()
        .copied()
        .filter(|root| scene_owners.contains(root))
        .collect();

    remove_entity_trees(world, &scene_held);
}

/// Adds the removed entities again and leaves the redo that removes them.
pub fn undo_entity_removal(
    world: &mut World,
    assets: &mut AssetStorage,
    removed: &[SceneEntity],
    description: &'static str,
) {
    let restored = add_scene_entities(world, assets, removed);

    world.resource_mut::<EditHistory>().push_to_redo(EditEntry {
        command: EditCommand::EntitiesRemoved {
            removed: removed.to_vec(),
            description,
        },
        after: EditCommandAfter::RestoredEntities(restored),
    });
}

/// Removes the restored entities that are still in the scene and leaves the undo that adds them again.
pub fn redo_entity_removal(world: &mut World, restored: &[Entity], description: &'static str) {
    let scene_owners = find_scene_owner_entities(world);
    let remaining: Vec<Entity> = restored
        .iter()
        .copied()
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

fn queue_entity_tree_removal(world: &mut World, roots: &[Entity]) -> Vec<SceneEntity> {
    let mut entities = Vec::new();
    for &root in roots {
        collect_entity_tree(world, root, &mut entities);
    }
    if entities.is_empty() {
        return Vec::new();
    }

    let removed = capture_owned_scene_entities(world, &entities);
    hierarchy_deselect_all(&mut world.resource_mut::<HierarchyState>());
    world
        .resource_mut::<EntityRemovalQueue>()
        .push(EntityRemovalCommand::DeleteEntities { entities });

    removed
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
    use crate::ecs::world::Name;
    use crate::hooks::scene::{entities_with, spawn_scene_owner};
    use crate::scene::test_support::ProbeOwner;
    use crate::scene::world_with_scene_hooks;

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

    fn undo_last_removal(world: &mut World, assets: &mut AssetStorage) {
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
        undo_entity_removal(world, assets, &removed, description);
    }

    fn redo_last_removal(world: &mut World) {
        let entry = world.resource_mut::<EditHistory>().pop_redo();
        let Some(EditEntry {
            command: EditCommand::EntitiesRemoved { description, .. },
            after: EditCommandAfter::RestoredEntities(restored),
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

        let restored = entities_with::<ProbeOwner>(&world);
        let [entity] = restored.as_slice() else {
            panic!("expected one restored probe, got {restored:?}");
        };
        assert_eq!(
            world.get_component::<ProbeOwner>(*entity).map(|p| p.level),
            Some(7.5)
        );
        assert_eq!(
            world.get_component::<Name>(*entity).map(|n| n.0.as_str()),
            Some("probe")
        );
    }

    #[test]
    fn redo_removes_the_entity_the_undo_added_and_can_be_undone_again() {
        let (mut world, probe) = world_with_a_probe(0.5);
        let mut assets = AssetStorage::new();
        remove_entity_trees(&mut world, &[probe]);
        apply_queued_removals(&mut world);
        undo_last_removal(&mut world, &mut assets);
        let restored = entities_with::<ProbeOwner>(&world);

        redo_last_removal(&mut world);

        assert_eq!(apply_queued_removals(&mut world), restored);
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
}
