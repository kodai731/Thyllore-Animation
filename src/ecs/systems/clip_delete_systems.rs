use crate::asset::AssetStorage;
use crate::ecs::component::{scalar_domain_for_entity, ClipSchedule};
use crate::ecs::resource::{
    BakedHumanoidClips, ClipDeletionEffects, ClipLibrary, ClipSuccession, PoseLibrary, RemovedClip,
    RemovedPose, SelectionAfterDeletion, TimelineState,
};
use crate::ecs::systems::spring_bone_bake_systems::{
    restore_spring_bakes, take_spring_bakes_of_clip,
};
use crate::ecs::systems::timeline::timeline_select_clip;
use crate::ecs::systems::without_history;
use crate::ecs::systems::{
    clip_library_register_empty_model_clip, clip_schedule_add_instance,
    keep_instances_of_library_clips, select_first_animated_clip,
};
use crate::ecs::world::{Entity, World};
use crate::ecs::{SceneEdit, SceneEditFamily};
use anyhow::{anyhow, ensure, Result};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_history_core::HistoryEntry;

/// The empty clip a deletion gave the models it left without one, while an undo keeps it out of the library.
#[derive(Debug, thyllore_history_core::HeldMemory)]
pub struct HeldReplacementClip {
    clip_id: SourceClipId,
    clip: RemovedClip,
}

#[derive(Debug, thyllore_history_core::HeldMemory)]
enum ClipDeletionState {
    Deleted {
        removed: RemovedClip,
        effects: ClipDeletionEffects,
    },
    Restored {
        replacement: Option<HeldReplacementClip>,
        succession: ClipSuccession,
    },
}

/// The deletion of a library clip: puts back what `delete_library_clip` took, or deletes the clip again.
#[derive(Debug, thyllore_history_core::HeldMemory)]
pub struct RecordedClipDeletion {
    clip_id: SourceClipId,
    state: ClipDeletionState,
    description: &'static str,
}

impl RecordedClipDeletion {
    pub fn new(
        clip_id: SourceClipId,
        removed: RemovedClip,
        effects: ClipDeletionEffects,
        description: &'static str,
    ) -> Self {
        Self {
            clip_id,
            state: ClipDeletionState::Deleted { removed, effects },
            description,
        }
    }

    pub fn clip_id(&self) -> SourceClipId {
        self.clip_id
    }
}

impl HistoryEntry<SceneEditFamily> for RecordedClipDeletion {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, scene: &SceneEdit) -> Result<()> {
        let is_in_library = scene
            .world
            .resource::<ClipLibrary>()
            .get(self.clip_id)
            .is_some();

        match self.state {
            ClipDeletionState::Deleted { .. } => ensure!(
                !is_in_library,
                "the library already holds a clip {}",
                self.clip_id
            ),
            ClipDeletionState::Restored { .. } => {
                ensure!(is_in_library, "clip {} is not in the library", self.clip_id)
            }
        }
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> Result<()> {
        let restored_without_succession = ClipDeletionState::Restored {
            replacement: None,
            succession: ClipSuccession::default(),
        };

        self.state = match std::mem::replace(&mut self.state, restored_without_succession) {
            ClipDeletionState::Deleted { removed, effects } => ClipDeletionState::Restored {
                replacement: restore_deleted_clip(scene.world, self.clip_id, &removed, &effects),
                succession: effects.succession,
            },
            ClipDeletionState::Restored {
                replacement,
                succession,
            } => {
                let clip_id = self.clip_id;
                let (removed, effects) = without_history(scene.world, |world| {
                    delete_clip_again(world, scene.assets, clip_id, replacement, succession)
                })
                .ok_or_else(|| anyhow!("clip {} is not in the library", clip_id))?;
                ClipDeletionState::Deleted { removed, effects }
            }
        };
        Ok(())
    }
}

/// Deletes a clip even while schedules play it; `None` for a clip the library does not hold.
pub fn delete_library_clip(
    world: &mut World,
    assets: &mut AssetStorage,
    clip_id: SourceClipId,
) -> Option<(RemovedClip, ClipDeletionEffects)> {
    without_history(world, |world| {
        delete_clip_with_effects(world, assets, clip_id)
    })
}

/// Deletes a clip the open edit scope created: the journals of the scope capture what the deletion
/// writes, so the scope closes as if the clip had never been there.
pub fn discard_clip_of_open_scope(
    world: &mut World,
    assets: &mut AssetStorage,
    clip_id: SourceClipId,
) {
    delete_clip_with_effects(world, assets, clip_id);
}

/// A model left without a clip takes the selected clip, else the first animated one, else a new empty clip.
fn delete_clip_with_effects(
    world: &mut World,
    assets: &mut AssetStorage,
    clip_id: SourceClipId,
) -> Option<(RemovedClip, ClipDeletionEffects)> {
    let (removed, mut effects) = release_clip(world, assets, clip_id)?;

    let was_selected = effects.selected_clip == Some(clip_id);
    let models_without_clip = find_models_without_clip(world, &effects.schedules);
    if !was_selected && models_without_clip.is_empty() {
        return Some((removed, effects));
    }

    let scalar_clip_ids = find_scalar_clip_ids(world);
    let kept_selection = effects
        .selected_clip
        .filter(|_| !was_selected)
        .filter(|selected| !scalar_clip_ids.contains(selected));
    let successor = kept_selection.or_else(|| find_model_clip_candidate(world, &scalar_clip_ids));
    let successor = match successor {
        Some(successor) => Some(successor),
        None if models_without_clip.is_empty() => None,
        None => {
            let created = clip_library_register_empty_model_clip(
                &mut world.resource_mut::<ClipLibrary>(),
                assets,
                models_without_clip[0],
            );
            effects.created_clip = Some(created);
            Some(created)
        }
    };

    if was_selected {
        select_successor_clip(world, successor);
        effects.succession.selection = SelectionAfterDeletion::Moved(successor);
    }
    if let Some(successor) = successor {
        schedule_clip_on(world, &models_without_clip, successor);
    }
    effects.succession.schedules = models_without_clip
        .iter()
        .filter_map(|entity| {
            let schedule = world.get_component::<ClipSchedule>(*entity)?;
            Some((*entity, schedule.clone()))
        })
        .collect();

    Some((removed, effects))
}

/// Deletes a clip an undo put back and gives the models and the timeline what `succession` holds;
/// `held_replacement` returns to the library under the id it had.
fn delete_clip_again(
    world: &mut World,
    assets: &mut AssetStorage,
    clip_id: SourceClipId,
    held_replacement: Option<HeldReplacementClip>,
    succession: ClipSuccession,
) -> Option<(RemovedClip, ClipDeletionEffects)> {
    let (removed, mut effects) = release_clip(world, assets, clip_id)?;

    if let Some(replacement) = held_replacement {
        world
            .resource_mut::<ClipLibrary>()
            .restore(replacement.clip_id, replacement.clip);
        effects.created_clip = Some(replacement.clip_id);
    }

    for (entity, schedule_after) in &succession.schedules {
        if let Some(schedule) = world.get_component_mut::<ClipSchedule>(*entity) {
            *schedule = schedule_after.clone();
        }
    }
    if let SelectionAfterDeletion::Moved(successor) = succession.selection {
        select_successor_clip(world, successor);
    }
    effects.succession = succession;

    Some((removed, effects))
}

/// Takes the clip out of the library with what belongs to it: its bakes, its pose and its instances.
fn release_clip(
    world: &mut World,
    assets: &mut AssetStorage,
    clip_id: SourceClipId,
) -> Option<(RemovedClip, ClipDeletionEffects)> {
    let selected_clip = world.resource::<TimelineState>().current_clip_id;
    let removed = world.resource_mut::<ClipLibrary>().remove(clip_id)?;
    release_baked_clips(world, assets, clip_id);
    let schedules = release_clip_from_schedules(world, clip_id);

    let effects = ClipDeletionEffects {
        schedules,
        selected_clip,
        created_clip: None,
        pose: take_pose(world, clip_id),
        spring_bakes: take_spring_bakes_of_clip(world, clip_id),
        succession: ClipSuccession::default(),
    };

    Some((removed, effects))
}

/// Puts back what `delete_library_clip` took: the clip, the schedules that played it, the selection
/// and the spring bakes of the clip.
/// Returns the empty clip the deletion created, so deleting again gives the models the same clip.
pub fn restore_deleted_clip(
    world: &mut World,
    clip_id: SourceClipId,
    removed: &RemovedClip,
    effects: &ClipDeletionEffects,
) -> Option<HeldReplacementClip> {
    let replacement = {
        let mut library = world.resource_mut::<ClipLibrary>();
        let replacement = effects.created_clip.and_then(|created_clip| {
            let clip = library.remove(created_clip)?;
            Some(HeldReplacementClip {
                clip_id: created_clip,
                clip,
            })
        });
        library.restore(clip_id, removed.clone());

        replacement
    };

    for (entity, schedule_before) in &effects.schedules {
        let restored = keep_instances_of_library_clips(world, schedule_before);
        if let Some(schedule) = world.get_component_mut::<ClipSchedule>(*entity) {
            *schedule = restored;
        }
    }

    if effects.selected_clip == Some(clip_id) {
        select_successor_clip(world, Some(clip_id));
    }
    if let (Some(pose), Some(mut poses)) = (&effects.pose, world.get_resource_mut::<PoseLibrary>())
    {
        poses.restore_pose(pose.clone());
    }
    restore_spring_bakes(world, &effects.spring_bakes);

    replacement
}

fn release_baked_clips(world: &World, assets: &mut AssetStorage, clip_id: SourceClipId) {
    let Some(mut baked_clips) = world.get_resource_mut::<BakedHumanoidClips>() else {
        return;
    };

    baked_clips.release_source(clip_id, assets);
}

fn take_pose(world: &World, clip_id: SourceClipId) -> Option<RemovedPose> {
    world.get_resource_mut::<PoseLibrary>()?.take_pose(clip_id)
}

fn release_clip_from_schedules(
    world: &mut World,
    clip_id: SourceClipId,
) -> Vec<(Entity, ClipSchedule)> {
    let mut schedules_before = Vec::new();

    for entity in world.component_entities::<ClipSchedule>() {
        let Some(schedule) = world.get_component_mut::<ClipSchedule>(entity) else {
            continue;
        };
        if !schedule.instances.iter().any(|i| i.source_id == clip_id) {
            continue;
        }

        schedules_before.push((entity, schedule.clone()));
        schedule.instances.retain(|i| i.source_id != clip_id);
    }

    schedules_before
}

/// Scalar-domain entities play their own per-entity clip and may stay without one.
fn find_models_without_clip(world: &World, released: &[(Entity, ClipSchedule)]) -> Vec<Entity> {
    released
        .iter()
        .map(|(entity, _)| *entity)
        .filter(|entity| scalar_domain_for_entity(world, *entity).is_none())
        .filter(|entity| {
            world
                .get_component::<ClipSchedule>(*entity)
                .is_some_and(|schedule| schedule.instances.is_empty())
        })
        .collect()
}

/// A clip a scalar-domain entity plays holds that entity's curves, so a model never takes it over.
fn find_scalar_clip_ids(world: &World) -> Vec<SourceClipId> {
    world
        .iter_components::<ClipSchedule>()
        .filter(|(entity, _)| scalar_domain_for_entity(world, *entity).is_some())
        .flat_map(|(_, schedule)| schedule.instances.iter().map(|i| i.source_id))
        .collect()
}

/// The first animated clip no scalar-domain entity plays, see `select_first_animated_clip`.
fn find_model_clip_candidate(
    world: &World,
    scalar_clip_ids: &[SourceClipId],
) -> Option<SourceClipId> {
    let library = world.resource::<ClipLibrary>();
    let mut candidate_ids: Vec<SourceClipId> = library
        .all_clip_ids()
        .copied()
        .filter(|id| !scalar_clip_ids.contains(id))
        .collect();
    candidate_ids.sort_unstable();

    select_first_animated_clip(&library, &candidate_ids)
}

fn select_successor_clip(world: &mut World, successor: Option<SourceClipId>) {
    let library = world.resource::<ClipLibrary>();
    let mut timeline = world.resource_mut::<TimelineState>();

    timeline.current_clip_id = None;
    if let Some(successor) = successor {
        timeline_select_clip(&mut timeline, &library, successor);
    }
}

fn schedule_clip_on(world: &mut World, entities: &[Entity], clip_id: SourceClipId) {
    let duration = world
        .resource::<ClipLibrary>()
        .get(clip_id)
        .map_or(1.0, |clip| clip.duration);

    for entity in entities {
        if let Some(schedule) = world.get_component_mut::<ClipSchedule>(*entity) {
            clip_schedule_add_instance(schedule, clip_id, duration);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::component::{SpringBake, SpringBakeSource};
    use crate::ecs::systems::scalar_clip_systems::test_support::spawn_probe_with_clip;
    use crate::ecs::systems::{
        clip_library_register_and_activate, find_entity_clip_id, schedule_entity_clip,
    };
    use thyllore_anim_core::editable::EditableAnimationClip;
    use thyllore_history_core::HeldMemory;

    fn world_with_model() -> (World, AssetStorage, Entity) {
        let mut world = World::new();
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(TimelineState::default());
        let model = world.spawn();
        (world, AssetStorage::new(), model)
    }

    fn register_clip(world: &mut World, assets: &mut AssetStorage, name: &str) -> SourceClipId {
        clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            assets,
            EditableAnimationClip::new(0, name.to_string()),
        )
    }

    fn select_and_schedule(world: &mut World, model: Entity, clip_id: SourceClipId) {
        schedule_entity_clip(world, model, clip_id);
        world.resource_mut::<TimelineState>().current_clip_id = Some(clip_id);
    }

    fn selected_clip(world: &World) -> Option<SourceClipId> {
        world.resource::<TimelineState>().current_clip_id
    }

    #[test]
    fn deleting_the_selected_clip_moves_the_model_to_another_clip() {
        let (mut world, mut assets, model) = world_with_model();
        let kept_clip = register_clip(&mut world, &mut assets, "kept");
        let deleted_clip = register_clip(&mut world, &mut assets, "deleted");
        select_and_schedule(&mut world, model, deleted_clip);

        let (_, effects) =
            delete_library_clip(&mut world, &mut assets, deleted_clip).expect("deleted");

        assert!(world.resource::<ClipLibrary>().get(deleted_clip).is_none());
        assert_eq!(selected_clip(&world), Some(kept_clip));
        assert_eq!(find_entity_clip_id(&world, model), Some(kept_clip));
        assert_eq!(effects.created_clip, None);
    }

    #[test]
    fn deleting_the_last_clip_gives_the_model_an_empty_clip() {
        let (mut world, mut assets, model) = world_with_model();
        let only_clip = register_clip(&mut world, &mut assets, "only");
        select_and_schedule(&mut world, model, only_clip);

        let (_, effects) =
            delete_library_clip(&mut world, &mut assets, only_clip).expect("deleted");

        let created_clip = effects.created_clip.expect("an empty clip was created");
        assert_eq!(selected_clip(&world), Some(created_clip));
        assert_eq!(find_entity_clip_id(&world, model), Some(created_clip));
        assert_eq!(world.resource::<ClipLibrary>().clip_count(), 1);
    }

    #[test]
    fn restoring_a_deleted_clip_puts_back_the_schedule_and_the_selection() {
        let (mut world, mut assets, model) = world_with_model();
        let only_clip = register_clip(&mut world, &mut assets, "only");
        select_and_schedule(&mut world, model, only_clip);
        let (removed, effects) =
            delete_library_clip(&mut world, &mut assets, only_clip).expect("deleted");

        restore_deleted_clip(&mut world, only_clip, &removed, &effects);

        let library = world.resource::<ClipLibrary>();
        assert_eq!(library.clip_count(), 1);
        assert_eq!(
            library.get(only_clip).map(|c| c.name.as_str()),
            Some("only")
        );
        assert_eq!(selected_clip(&world), Some(only_clip));
        assert_eq!(find_entity_clip_id(&world, model), Some(only_clip));
    }

    fn bake_model_into(world: &mut World, model: Entity, baked_clip: SourceClipId) -> SpringBake {
        let bake = SpringBake {
            baked_clip_id: baked_clip,
            source: SpringBakeSource::Clip(baked_clip),
            baked_bone_ids: Vec::new(),
        };
        world.insert_component(model, bake.clone());
        bake
    }

    #[test]
    fn deleting_a_baked_clip_ends_the_bake_and_restoring_it_brings_the_bake_back() {
        let (mut world, mut assets, model) = world_with_model();
        let baked_clip = register_clip(&mut world, &mut assets, "take_spring_baked");
        select_and_schedule(&mut world, model, baked_clip);
        let bake = bake_model_into(&mut world, model, baked_clip);

        let (removed, effects) =
            delete_library_clip(&mut world, &mut assets, baked_clip).expect("deleted");
        assert!(!world.has_component::<SpringBake>(model));

        restore_deleted_clip(&mut world, baked_clip, &removed, &effects);
        assert_eq!(
            world.get_component::<SpringBake>(model).as_deref(),
            Some(&bake)
        );
    }

    #[test]
    fn deleting_another_clip_keeps_the_bake() {
        let (mut world, mut assets, model) = world_with_model();
        let baked_clip = register_clip(&mut world, &mut assets, "take_spring_baked");
        let other_clip = register_clip(&mut world, &mut assets, "other");
        select_and_schedule(&mut world, model, baked_clip);
        bake_model_into(&mut world, model, baked_clip);

        delete_library_clip(&mut world, &mut assets, other_clip).expect("deleted");

        assert!(world.has_component::<SpringBake>(model));
    }

    #[test]
    fn restoring_a_deleted_clip_leaves_out_a_clip_that_left_the_library_since() {
        let (mut world, mut assets, model) = world_with_model();
        let deleted_clip = register_clip(&mut world, &mut assets, "deleted");
        let lost_clip = register_clip(&mut world, &mut assets, "lost");
        let mut schedule = ClipSchedule::new();
        clip_schedule_add_instance(&mut schedule, deleted_clip, 1.0);
        clip_schedule_add_instance(&mut schedule, lost_clip, 1.0);
        world.insert_component(model, schedule);
        let (removed, effects) =
            delete_library_clip(&mut world, &mut assets, deleted_clip).expect("deleted");
        world.resource_mut::<ClipLibrary>().remove(lost_clip);

        restore_deleted_clip(&mut world, deleted_clip, &removed, &effects);

        let scheduled_clips: Vec<SourceClipId> = world
            .get_component::<ClipSchedule>(model)
            .expect("schedule")
            .instances
            .iter()
            .map(|instance| instance.source_id)
            .collect();
        assert_eq!(scheduled_clips, [deleted_clip]);
    }

    #[test]
    fn deleting_an_unselected_clip_keeps_the_selection() {
        let (mut world, mut assets, model) = world_with_model();
        let selected = register_clip(&mut world, &mut assets, "selected");
        let unused_clip = register_clip(&mut world, &mut assets, "unused");
        select_and_schedule(&mut world, model, selected);

        let (_, effects) =
            delete_library_clip(&mut world, &mut assets, unused_clip).expect("deleted");

        assert_eq!(selected_clip(&world), Some(selected));
        assert_eq!(find_entity_clip_id(&world, model), Some(selected));
        assert!(effects.schedules.is_empty());
    }

    #[test]
    fn deleting_a_scalar_entity_clip_leaves_that_entity_without_a_clip() {
        let (mut world, mut assets, model) = world_with_model();
        let model_clip = register_clip(&mut world, &mut assets, "model");
        select_and_schedule(&mut world, model, model_clip);
        let probe = spawn_probe_with_clip(&mut world, &mut assets, "probe");
        let probe_clip = find_entity_clip_id(&world, probe).expect("probe clip");

        let (_, effects) =
            delete_library_clip(&mut world, &mut assets, probe_clip).expect("deleted");

        assert_eq!(find_entity_clip_id(&world, probe), None);
        assert_eq!(selected_clip(&world), Some(model_clip));
        assert_eq!(effects.created_clip, None);
    }

    #[test]
    fn deleted_selection_never_falls_on_a_scalar_entity_clip() {
        let (mut world, mut assets, model) = world_with_model();
        let probe = spawn_probe_with_clip(&mut world, &mut assets, "probe");
        let probe_clip = find_entity_clip_id(&world, probe).expect("probe clip");
        let model_clip = register_clip(&mut world, &mut assets, "model");
        select_and_schedule(&mut world, model, model_clip);

        let (_, effects) =
            delete_library_clip(&mut world, &mut assets, model_clip).expect("deleted");

        assert_ne!(selected_clip(&world), Some(probe_clip));
        assert_eq!(selected_clip(&world), effects.created_clip);
        assert_eq!(find_entity_clip_id(&world, probe), Some(probe_clip));
    }

    #[test]
    fn model_left_without_a_clip_never_takes_the_selected_scalar_entity_clip() {
        let (mut world, mut assets, model) = world_with_model();
        let model_clip = register_clip(&mut world, &mut assets, "model");
        schedule_entity_clip(&mut world, model, model_clip);
        let probe = spawn_probe_with_clip(&mut world, &mut assets, "probe");
        let probe_clip = find_entity_clip_id(&world, probe).expect("probe clip");
        world.resource_mut::<TimelineState>().current_clip_id = Some(probe_clip);

        let (_, effects) =
            delete_library_clip(&mut world, &mut assets, model_clip).expect("deleted");

        assert_eq!(find_entity_clip_id(&world, model), effects.created_clip);
        assert!(effects.created_clip.is_some());
        assert_eq!(selected_clip(&world), Some(probe_clip));
    }

    #[test]
    fn restoring_a_deleted_pose_puts_it_back_in_the_pose_library() {
        let (mut world, mut assets, _) = world_with_model();
        world.insert_resource(PoseLibrary::default());
        let pose_clip = register_clip(&mut world, &mut assets, "pose");
        world.resource_mut::<PoseLibrary>().add_pose(pose_clip, 1.5);

        let (removed, effects) =
            delete_library_clip(&mut world, &mut assets, pose_clip).expect("deleted");
        assert!(!world.resource::<PoseLibrary>().contains(pose_clip));

        restore_deleted_clip(&mut world, pose_clip, &removed, &effects);

        let poses = world.resource::<PoseLibrary>();
        assert_eq!(poses.pose_ids(), vec![pose_clip]);
        assert_eq!(poses.poses[0].captured_time, 1.5);
    }

    #[test]
    fn deleting_a_baked_clip_releases_its_bakes() {
        let (mut world, mut assets, model) = world_with_model();
        let baked_clip = register_clip(&mut world, &mut assets, "baked");
        let mut baked_clips = BakedHumanoidClips::default();
        baked_clips.failed.insert((baked_clip, model));
        world.insert_resource(baked_clips);

        delete_library_clip(&mut world, &mut assets, baked_clip).expect("deleted");

        assert!(world.resource::<BakedHumanoidClips>().failed.is_empty());
    }

    #[test]
    fn undo_of_a_recorded_deletion_restores_the_clip_and_redo_deletes_it_again() {
        use crate::ecs::resource::{EditHistory, HistoryCommand};
        use crate::ecs::systems::edit_history_systems::test_support::apply_history;

        let (mut world, mut assets, model) = world_with_model();
        world.insert_resource(EditHistory::new(8));
        let only_clip = register_clip(&mut world, &mut assets, "only");
        select_and_schedule(&mut world, model, only_clip);
        let (removed, effects) =
            delete_library_clip(&mut world, &mut assets, only_clip).expect("deleted");
        world
            .resource_mut::<EditHistory>()
            .record(RecordedClipDeletion::new(
                only_clip,
                removed,
                effects,
                "delete clip",
            ));

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let clip_of_model_after_undo = find_entity_clip_id(&world, model);
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        assert_eq!(clip_of_model_after_undo, Some(only_clip));
        assert!(world.resource::<ClipLibrary>().get(only_clip).is_none());
        assert_ne!(find_entity_clip_id(&world, model), Some(only_clip));
        assert_eq!(
            world.resource::<EditHistory>().undo_description(),
            Some("delete clip")
        );
    }

    #[test]
    fn redo_of_a_deletion_gives_the_model_the_replacement_clip_under_the_id_it_had() {
        use crate::ecs::resource::{EditHistory, HistoryCommand};
        use crate::ecs::systems::edit_history_systems::test_support::apply_history;

        let (mut world, mut assets, model) = world_with_model();
        world.insert_resource(EditHistory::new(8));
        let only_clip = register_clip(&mut world, &mut assets, "only");
        select_and_schedule(&mut world, model, only_clip);
        let (removed, effects) =
            delete_library_clip(&mut world, &mut assets, only_clip).expect("deleted");
        let replacement_clip = effects.created_clip.expect("an empty clip was created");
        let schedule_after_deletion = world.get_component::<ClipSchedule>(model).cloned();
        world
            .resource_mut::<EditHistory>()
            .record(RecordedClipDeletion::new(
                only_clip,
                removed,
                effects,
                "delete clip",
            ));

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let is_replacement_in_library_after_undo = world
            .resource::<ClipLibrary>()
            .get(replacement_clip)
            .is_some();
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        assert!(!is_replacement_in_library_after_undo);
        assert!(world
            .resource::<ClipLibrary>()
            .get(replacement_clip)
            .is_some());
        assert_eq!(selected_clip(&world), Some(replacement_clip));
        assert_eq!(
            world.get_component::<ClipSchedule>(model).cloned(),
            schedule_after_deletion
        );
    }

    #[test]
    fn redo_of_a_deletion_gives_the_model_the_successor_it_took_even_before_that_clip_is_back() {
        use crate::ecs::resource::{EditHistory, HistoryCommand};
        use crate::ecs::systems::edit_history_systems::test_support::apply_history;

        let (mut world, mut assets, model) = world_with_model();
        world.insert_resource(EditHistory::new(8));
        let played_clip = register_clip(&mut world, &mut assets, "played");
        select_and_schedule(&mut world, model, played_clip);
        let clip_of_same_scope = register_clip(&mut world, &mut assets, "new");
        world.resource_mut::<TimelineState>().current_clip_id = Some(clip_of_same_scope);
        let (removed, effects) =
            delete_library_clip(&mut world, &mut assets, played_clip).expect("deleted");
        let schedule_after_deletion = world.get_component::<ClipSchedule>(model).cloned();
        world
            .resource_mut::<EditHistory>()
            .record(RecordedClipDeletion::new(
                played_clip,
                removed,
                effects,
                "replace clip",
            ));

        world
            .resource_mut::<ClipLibrary>()
            .remove(clip_of_same_scope);
        world.resource_mut::<TimelineState>().current_clip_id = Some(played_clip);
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        assert_eq!(world.resource::<ClipLibrary>().all_clip_ids().count(), 0);
        assert_eq!(
            world.get_component::<ClipSchedule>(model).cloned(),
            schedule_after_deletion
        );
    }

    #[test]
    fn a_recorded_deletion_holds_the_bytes_of_the_clip_it_keeps_out_of_the_library() {
        let (mut world, mut assets, _) = world_with_model();
        let tracked_clip = register_clip(&mut world, &mut assets, "tracked");
        world
            .resource_mut::<ClipLibrary>()
            .get_mut(tracked_clip)
            .expect("clip")
            .add_track(0, "root".to_string());
        let (removed, effects) =
            delete_library_clip(&mut world, &mut assets, tracked_clip).expect("deleted");
        let removed_bytes = removed.held_bytes().cpu;

        let deletion = RecordedClipDeletion::new(tracked_clip, removed, effects, "delete clip");

        assert!(removed_bytes > 0);
        assert!(deletion.held_bytes().cpu >= removed_bytes);
    }

    #[test]
    fn deleting_an_unknown_clip_changes_nothing() {
        let (mut world, mut assets, _) = world_with_model();

        assert!(delete_library_clip(&mut world, &mut assets, 42).is_none());
    }
}
