use crate::asset::AssetStorage;
use crate::ecs::component::{
    AwaitedClipSchedules, ClipSchedule, ClipScheduleRecord, ConstraintSet, ImportedModel,
    MaterialTextureSaveState, MaterialTextureState, MorphWeights, SpringBoneSetup,
};
use crate::ecs::resource::{
    ClipLibrary, EditHistory, EntityRemovalCommand, EntityRemovalQueue, HierarchyState,
    RemovedEntity,
};
use crate::ecs::systems::edit_history_release::holds_skeleton_edits;
use crate::ecs::systems::spring_bone_bake_systems::schedule_without_untouched_bake;
use crate::ecs::systems::{
    ensure_scalar_entity_clip, hierarchy_deselect_all, record_clip_schedule,
    record_entity_clip_schedule, request_recorded_clip_schedule, ScheduleRecordReader,
};
use crate::ecs::world::{Children, Entity, Parent, Transform, Visible, World};
use crate::ecs::{SceneEdit, SceneEditFamily};
use crate::hooks::effect_spawn::{find_effect_key, find_effect_without_room};
use crate::hooks::entity_removal::keep_registered_components;
use crate::scene::{capture_owned_scene_entities, find_scene_owner_entities, restore_scene_entity};
use anyhow::{ensure, Result};
use thyllore_history_core::HistoryEntry;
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
        .record(RecordedEntityRemoval {
            state: RemovalState::Removed(removed),
            description: REMOVAL_DESCRIPTION,
        });
}

#[derive(Debug)]
enum RemovalState {
    Removed(Vec<RemovedEntity>),
    Restored(Vec<RemovedEntity>),
}

/// A removal of scene entities: adds them again under their ids, or removes the added ones again.
#[derive(Debug)]
pub struct RecordedEntityRemoval {
    state: RemovalState,
    description: &'static str,
}

impl RecordedEntityRemoval {
    pub fn entities(&self) -> &[RemovedEntity] {
        match &self.state {
            RemovalState::Removed(entities) | RemovalState::Restored(entities) => entities,
        }
    }

    pub fn entities_mut(&mut self) -> &mut [RemovedEntity] {
        match &mut self.state {
            RemovalState::Removed(entities) | RemovalState::Restored(entities) => entities,
        }
    }
}

impl HistoryEntry<SceneEditFamily> for RecordedEntityRemoval {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, _: &SceneEdit) -> Result<()> {
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> Result<()> {
        self.state =
            match &self.state {
                RemovalState::Removed(removed) => RemovalState::Restored(
                    add_removed_entities_again(scene.world, scene.assets, removed)?,
                ),
                RemovalState::Restored(restored) => {
                    RemovalState::Removed(remove_restored_entities(scene.world, restored)?)
                }
            };
        Ok(())
    }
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

/// Puts the removed entities back under their ids and returns the ones that came back. A removal
/// that still waits in the queue is withdrawn instead, since its entities never left. An entity the
/// scene has no room for stays removed; the undo fails when none comes back.
fn add_removed_entities_again(
    world: &mut World,
    assets: &mut AssetStorage,
    removed: &[RemovedEntity],
) -> Result<Vec<RemovedEntity>> {
    if withdraw_queued_removal(world, removed) {
        return Ok(removed.to_vec());
    }

    let restoration = restore_removed_entities(world, assets, removed);
    let refused_effects = restoration.refused_effect_keys.join(", ");
    ensure!(
        !restoration.restored.is_empty(),
        "the scene holds no room for another {refused_effects}"
    );
    if !restoration.refused_effect_keys.is_empty() {
        msg_warn!(
            "The scene holds no room for another {}; those stay removed",
            refused_effects
        );
    }

    Ok(restoration.restored)
}

struct EntityRestoration {
    restored: Vec<RemovedEntity>,
    refused_effect_keys: Vec<&'static str>,
}

/// Removes the restored entities that are still in the scene and returns what the removal took.
fn remove_restored_entities(
    world: &mut World,
    restored: &[RemovedEntity],
) -> Result<Vec<RemovedEntity>> {
    let scene_owners = find_scene_owner_entities(world);
    let remaining: Vec<Entity> = restored
        .iter()
        .map(|removed_entity| removed_entity.entity)
        .filter(|entity| scene_owners.contains(entity))
        .collect();

    let removed = queue_entity_tree_removal(world, &remaining);
    ensure!(
        !removed.is_empty(),
        "the entities the undo added left the scene"
    );

    Ok(removed)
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

/// An effect whose instance limit is reached stays removed with the entities under it; every other
/// entity comes back.
fn restore_removed_entities(
    world: &mut World,
    assets: &mut AssetStorage,
    removed: &[RemovedEntity],
) -> EntityRestoration {
    let mut restoration = EntityRestoration {
        restored: Vec::new(),
        refused_effect_keys: Vec::new(),
    };

    let mut left_out: Vec<Entity> = Vec::new();

    for removed_entity in removed {
        let is_under_left_out = removed_entity
            .parent
            .is_some_and(|parent| left_out.contains(&parent));
        if is_under_left_out {
            left_out.push(removed_entity.entity);
            continue;
        }

        let effect_without_room = removed_entity
            .effect_key
            .and_then(|effect_key| find_effect_without_room(world, &[effect_key]));
        if let Some(effect_key) = effect_without_room {
            restoration.refused_effect_keys.push(effect_key);
            left_out.push(removed_entity.entity);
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

    let unsaved_texture_model_count = held_roots
        .iter()
        .filter(|root| has_unsaved_material_textures(world, **root))
        .count();
    if unsaved_texture_model_count > 0 {
        msg_warn!(
            "{} deleted models had material textures that were not saved; undo reads their files again, with the textures saved last",
            unsaved_texture_model_count
        );
    }
}

fn has_unsaved_material_textures(world: &World, model_entity: Entity) -> bool {
    world
        .get_component::<MaterialTextureState>(model_entity)
        .is_some_and(|textures| textures.save_state != MaterialTextureSaveState::Saved)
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

    holds_skeleton_edits(&world.resource::<EditHistory>(), &imported.skeleton_ids)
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
                runtime_components: keep_registered_components(world, entity),
                schedules_playing_its_clips: capture_schedules_playing_clips_of(
                    world, entity, entities,
                ),
            }
        })
        .collect()
}

/// The release of a model takes its clips out of every schedule; the entities that leave with it
/// hold their own record. A model that still waits for its load has no clip in a schedule yet and
/// holds the schedules that load was to give back.
fn capture_schedules_playing_clips_of(
    world: &World,
    model_entity: Entity,
    leaving_entities: &[Entity],
) -> Vec<(Entity, ClipSchedule)> {
    if let Some(awaited) = world.get_component::<AwaitedClipSchedules>(model_entity) {
        return awaited
            .schedules
            .iter()
            .filter(|(entity, _)| !leaving_entities.contains(entity))
            .cloned()
            .collect();
    }

    let Some(library) = world.get_resource::<ClipLibrary>() else {
        return Vec::new();
    };
    let plays_clip_of_model = |schedule: &ClipSchedule| {
        schedule
            .instances
            .iter()
            .any(|instance| library.model_clip_owner(instance.source_id) == Some(model_entity))
    };

    world
        .iter_components::<ClipSchedule>()
        .filter(|(entity, _)| !leaving_entities.contains(entity))
        .filter(|(_, schedule)| plays_clip_of_model(schedule))
        .map(|(entity, schedule)| (entity, schedule.clone()))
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
    for runtime_component in &removed.runtime_components {
        runtime_component.restore(world, entity);
    }
    if !removed.schedules_playing_its_clips.is_empty() {
        world.insert_component(
            entity,
            AwaitedClipSchedules {
                schedules: removed.schedules_playing_its_clips.clone(),
            },
        );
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
    use crate::ecs::resource::HistoryCommand;
    use crate::ecs::systems::edit_history_release::{
        entry_as, entry_as_mut, rebind_released_clips,
    };
    use crate::ecs::systems::edit_history_systems::test_support::apply_history;
    use crate::ecs::systems::{
        clip_library_register_and_activate, clip_schedule_add_instance, find_entity_clip_id,
        restore_awaited_clip_schedules,
    };
    use crate::ecs::world::{Name, Visibility};
    use crate::hooks::effect_spawn::{spawn_effect_instance, EffectSpawnHooks};
    use crate::hooks::scene::{entities_with, spawn_scene_owner};
    use crate::scene::test_support::ProbeOwner;
    use crate::scene::world_with_scene_hooks;
    use glam::{Quat, Vec3};
    use thyllore_anim_core::editable::{EditableAnimationClip, SourceClipId};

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

    #[derive(Clone, Debug, PartialEq)]
    struct ProbeRuntimeState(u32);

    crate::kept_across_removal!(ProbeRuntimeState);

    fn register_clip(world: &World, assets: &mut AssetStorage, name: &str) -> SourceClipId {
        clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            assets,
            EditableAnimationClip::new(0, name.to_string()),
        )
    }

    fn scheduled_clip_ids(world: &World, entity: Entity) -> Vec<SourceClipId> {
        world
            .get_component::<ClipSchedule>(entity)
            .expect("schedule")
            .instances
            .iter()
            .map(|instance| instance.source_id)
            .collect()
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
        apply_history(world, assets, HistoryCommand::Undo);
    }

    fn redo_last_removal(world: &mut World) {
        apply_history(world, &mut AssetStorage::new(), HistoryCommand::Redo);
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
    fn undo_gives_back_the_runtime_state_a_feature_registered_to_keep() {
        let (mut world, probe) = world_with_a_probe(0.5);
        let mut assets = AssetStorage::new();
        world.insert_component(probe, ProbeRuntimeState(7));

        remove_entity_trees(&mut world, &[probe]);
        apply_queued_removals(&mut world);
        undo_last_removal(&mut world, &mut assets);

        assert_eq!(
            world.get_component::<ProbeRuntimeState>(probe),
            Some(&ProbeRuntimeState(7))
        );
    }

    /// A model whose clip another entity plays next to a user clip.
    struct SharedModelClip {
        world: World,
        assets: AssetStorage,
        model: Entity,
        model_clip: SourceClipId,
        other_entity: Entity,
        user_clip: SourceClipId,
    }

    fn world_with_a_model_clip_another_entity_plays() -> SharedModelClip {
        let (mut world, model) = world_with_a_probe(0.5);
        let mut assets = AssetStorage::new();
        world.insert_resource(ClipLibrary::new());
        let model_clip = register_clip(&world, &mut assets, "Take 001");
        let user_clip = register_clip(&world, &mut assets, "user");
        world
            .resource_mut::<ClipLibrary>()
            .adopt_clip_of_model(model_clip, model);
        let other_entity = world.spawn();
        let mut schedule = ClipSchedule::new();
        clip_schedule_add_instance(&mut schedule, model_clip, 1.0);
        clip_schedule_add_instance(&mut schedule, user_clip, 1.0);
        world.insert_component(other_entity, schedule);

        SharedModelClip {
            world,
            assets,
            model,
            model_clip,
            other_entity,
            user_clip,
        }
    }

    fn remove_model_with_its_clip(scene: &mut SharedModelClip) {
        remove_entity_trees(&mut scene.world, &[scene.model]);
        apply_queued_removals(&mut scene.world);
        scene
            .world
            .resource_mut::<ClipLibrary>()
            .remove(scene.model_clip);
        scene
            .world
            .get_component_mut::<ClipSchedule>(scene.other_entity)
            .expect("schedule")
            .instances
            .retain(|instance| instance.source_id != scene.model_clip);
    }

    #[test]
    fn undo_gives_another_entity_the_clips_of_the_removed_model_back_once_they_are_loaded() {
        let mut scene = world_with_a_model_clip_another_entity_plays();
        remove_model_with_its_clip(&mut scene);
        let SharedModelClip {
            mut world,
            mut assets,
            model,
            model_clip,
            other_entity,
            user_clip,
        } = scene;

        undo_last_removal(&mut world, &mut assets);
        let reloaded_clip = register_clip(&world, &mut assets, "Take 001");
        restore_awaited_clip_schedules(&mut world, model, &[(model_clip, Some(reloaded_clip))]);

        assert_eq!(
            scheduled_clip_ids(&world, other_entity),
            vec![reloaded_clip, user_clip]
        );
        assert!(!world.has_component::<AwaitedClipSchedules>(model));
    }

    #[test]
    fn a_removal_redone_before_the_model_loaded_keeps_the_schedules_its_load_was_to_give_back() {
        let mut scene = world_with_a_model_clip_another_entity_plays();
        remove_model_with_its_clip(&mut scene);
        let SharedModelClip {
            mut world,
            mut assets,
            model,
            model_clip,
            other_entity,
            user_clip,
        } = scene;

        undo_last_removal(&mut world, &mut assets);
        redo_last_removal(&mut world);
        apply_queued_removals(&mut world);
        undo_last_removal(&mut world, &mut assets);

        let awaited = world
            .get_component::<AwaitedClipSchedules>(model)
            .expect("awaited schedules");
        let awaited_clip_ids: Vec<(Entity, Vec<SourceClipId>)> = awaited
            .schedules
            .iter()
            .map(|(entity, schedule)| {
                let clip_ids = schedule.instances.iter().map(|i| i.source_id).collect();
                (*entity, clip_ids)
            })
            .collect();
        assert_eq!(
            awaited_clip_ids,
            vec![(other_entity, vec![model_clip, user_clip])]
        );
    }

    #[test]
    fn a_recorded_removal_follows_the_clips_of_another_model_to_the_ids_of_its_reload() {
        let SharedModelClip {
            mut world,
            model,
            model_clip,
            user_clip: other_models_clip,
            ..
        } = world_with_a_model_clip_another_entity_plays();
        let reloaded_clip = other_models_clip + 100;
        let mut schedule_of_model = ClipSchedule::new();
        clip_schedule_add_instance(&mut schedule_of_model, other_models_clip, 1.0);
        world.insert_component(model, schedule_of_model);

        remove_entity_trees(&mut world, &[model]);
        rebind_released_clips(
            &mut world.resource_mut::<EditHistory>(),
            &[(other_models_clip, Some(reloaded_clip))],
        );

        let history = world.resource::<EditHistory>();
        let removed = history
            .next_undo()
            .and_then(entry_as::<RecordedEntityRemoval>)
            .expect("a recorded removal")
            .entities();
        let recorded_clip_of_model = removed[0]
            .clip_schedule
            .as_ref()
            .and_then(|record| record.instances[0].clip.library_clip);
        let clips_of_other_entity: Vec<SourceClipId> = removed[0].schedules_playing_its_clips[0]
            .1
            .instances
            .iter()
            .map(|instance| instance.source_id)
            .collect();
        assert_eq!(recorded_clip_of_model, Some(reloaded_clip));
        assert_eq!(clips_of_other_entity, vec![model_clip, reloaded_clip]);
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
        undo_last_removal(&mut world, &mut assets);

        assert_eq!(
            entities_with::<ProbeOwner>(&world).len(),
            probes_at_the_limit.len()
        );
        assert!(!entities_with::<ProbeOwner>(&world).contains(&removed_probe));
        let history = world.resource::<EditHistory>();
        assert!(!history.can_undo());
        assert!(!history.can_redo());
    }

    #[test]
    fn undo_adds_the_entities_the_scene_has_room_for_and_refuses_the_rest() {
        let (mut world, mut assets, probes_at_the_limit) = world_with_probes_at_the_limit();
        let removed_probes = [probes_at_the_limit[0], probes_at_the_limit[1]];

        remove_entity_trees(&mut world, &removed_probes);
        apply_queued_removals(&mut world);
        spawn_effect_instance(&mut world, &mut assets, "probe").expect("room for a probe");
        undo_last_removal(&mut world, &mut assets);

        assert!(entities_with::<ProbeOwner>(&world).contains(&removed_probes[0]));
        assert!(!entities_with::<ProbeOwner>(&world).contains(&removed_probes[1]));
        redo_last_removal(&mut world);
        assert_eq!(apply_queued_removals(&mut world), vec![removed_probes[0]]);
    }

    #[test]
    fn undo_leaves_out_what_was_under_an_entity_the_scene_has_no_room_for() {
        let (mut world, mut assets, probes_at_the_limit) = world_with_probes_at_the_limit();
        let refused_parent = probes_at_the_limit[0];
        let locator = spawn_scene_owner(&mut world, "locator", ProbeOwner::default());
        world.insert_component(locator, Parent(refused_parent));
        world.add_child(refused_parent, locator);

        remove_entity_trees(&mut world, &[refused_parent]);
        apply_queued_removals(&mut world);
        spawn_effect_instance(&mut world, &mut assets, "probe").expect("room for a probe");
        world
            .resource_mut::<EditHistory>()
            .release_matching(|_, entry| {
                let removal =
                    entry_as_mut::<RecordedEntityRemoval>(entry).expect("a recorded removal");
                removal.entities_mut()[1].effect_key = None;
                false
            });
        undo_last_removal(&mut world, &mut assets);

        assert!(!world.has_component::<ProbeOwner>(locator));
        assert!(!world.resource::<EditHistory>().can_redo());
    }

    #[test]
    fn a_model_with_unsaved_material_textures_is_told_apart_from_a_saved_one() {
        let (mut world, saved_model) = world_with_a_probe(0.5);
        let edited_model = world.spawn();
        world.insert_component(saved_model, MaterialTextureState::default());
        world.insert_component(
            edited_model,
            MaterialTextureState {
                slots: Vec::new(),
                save_state: MaterialTextureSaveState::Edited,
            },
        );

        assert!(!has_unsaved_material_textures(&world, saved_model));
        assert!(has_unsaved_material_textures(&world, edited_model));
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
