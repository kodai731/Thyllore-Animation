use crate::asset::AssetStorage;
use crate::ecs::component::{scalar_domain_for_entity, ClipSchedule};
use crate::ecs::resource::{ClipLibrary, PoseLibrary, TimelineState};
use crate::ecs::systems::spring_bone_bake_systems::end_spring_bakes_of_clip;
use crate::ecs::systems::timeline::timeline_select_clip;
use crate::ecs::systems::{
    clip_library_register_empty_model_clip, clip_schedule_add_instance, select_first_animated_clip,
};
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::editable::SourceClipId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipDeletion {
    Deleted,
    NotInLibrary,
}

/// Deletes a clip even while schedules play it, with its bakes, its pose and its instances.
/// A model left without a clip takes the selected clip, else the first animated one, else a new empty clip.
/// Every write is one the open edit scope captures, so the deletion makes no entry of its own.
pub fn delete_library_clip(
    world: &mut World,
    assets: &mut AssetStorage,
    clip_id: SourceClipId,
) -> ClipDeletion {
    let shown_clip = world.resource::<TimelineState>().current_clip_id;
    if world
        .resource_mut::<ClipLibrary>()
        .remove(clip_id)
        .is_none()
    {
        return ClipDeletion::NotInLibrary;
    }
    let released_entities = release_clip_from_schedules(world, clip_id);
    remove_pose(world, clip_id);
    end_spring_bakes_of_clip(world, clip_id);

    let was_shown = shown_clip == Some(clip_id);
    let models_without_clip = find_models_without_clip(world, &released_entities);
    if !was_shown && models_without_clip.is_empty() {
        return ClipDeletion::Deleted;
    }

    let scalar_clip_ids = find_scalar_clip_ids(world);
    let kept_clip = shown_clip
        .filter(|_| !was_shown)
        .filter(|shown| !scalar_clip_ids.contains(shown));
    let successor = kept_clip
        .or_else(|| find_model_clip_candidate(world, &scalar_clip_ids))
        .or_else(|| {
            let model = models_without_clip.first()?;
            Some(clip_library_register_empty_model_clip(
                &mut world.resource_mut::<ClipLibrary>(),
                assets,
                *model,
            ))
        });

    if was_shown {
        show_successor_clip(world, successor);
    }
    if let Some(successor) = successor {
        schedule_clip_on(world, &models_without_clip, successor);
    }

    ClipDeletion::Deleted
}

fn remove_pose(world: &World, clip_id: SourceClipId) {
    if let Some(mut poses) = world.get_resource_mut::<PoseLibrary>() {
        poses.remove_pose(clip_id);
    }
}

/// Returns the entities whose schedule played the clip.
fn release_clip_from_schedules(world: &mut World, clip_id: SourceClipId) -> Vec<Entity> {
    let playing_entities: Vec<Entity> = world
        .iter_components::<ClipSchedule>()
        .filter(|(_, schedule)| schedule.instances.iter().any(|i| i.source_id == clip_id))
        .map(|(entity, _)| entity)
        .collect();

    for entity in &playing_entities {
        if let Some(schedule) = world.get_component_mut::<ClipSchedule>(*entity) {
            schedule.instances.retain(|i| i.source_id != clip_id);
        }
    }

    playing_entities
}

/// Scalar-domain entities play their own per-entity clip and may stay without one.
fn find_models_without_clip(world: &World, released_entities: &[Entity]) -> Vec<Entity> {
    released_entities
        .iter()
        .copied()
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

fn show_successor_clip(world: &mut World, successor: Option<SourceClipId>) {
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
    use crate::ecs::resource::{EditGesture, EditHistory, HistoryCommand, HistoryQueue, UiToast};
    use crate::ecs::systems::edit_history_systems::test_support::apply_history;
    use crate::ecs::systems::scalar_clip_systems::test_support::spawn_probe_with_clip;
    use crate::ecs::systems::{
        clip_library_register_and_activate, find_entity_clip_id, run_edit_scope,
        schedule_entity_clip,
    };
    use thyllore_anim_core::editable::EditableAnimationClip;

    fn world_with_model() -> (World, AssetStorage, Entity) {
        let mut world = World::new();
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(HistoryQueue::default());
        world.insert_resource(UiToast::default());
        world.insert_resource(EditGesture::default());
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(PoseLibrary::default());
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

    fn show_and_schedule(world: &mut World, model: Entity, clip_id: SourceClipId) {
        schedule_entity_clip(world, model, clip_id);
        world.resource_mut::<TimelineState>().current_clip_id = Some(clip_id);
    }

    fn shown_clip(world: &World) -> Option<SourceClipId> {
        world.resource::<TimelineState>().current_clip_id
    }

    fn is_in_library(world: &World, clip_id: SourceClipId) -> bool {
        world.resource::<ClipLibrary>().get(clip_id).is_some()
    }

    fn delete_in_scope(
        world: &mut World,
        assets: &mut AssetStorage,
        clip_id: SourceClipId,
    ) -> ClipDeletion {
        run_edit_scope(world, "delete clip", |world| {
            delete_library_clip(world, assets, clip_id)
        })
    }

    fn undo(world: &mut World, assets: &mut AssetStorage) {
        apply_history(world, assets, HistoryCommand::Undo);
    }

    fn redo(world: &mut World, assets: &mut AssetStorage) {
        apply_history(world, assets, HistoryCommand::Redo);
    }

    #[test]
    fn deleting_the_shown_clip_moves_the_model_to_another_clip() {
        let (mut world, mut assets, model) = world_with_model();
        let kept_clip = register_clip(&mut world, &mut assets, "kept");
        let deleted_clip = register_clip(&mut world, &mut assets, "deleted");
        show_and_schedule(&mut world, model, deleted_clip);

        delete_in_scope(&mut world, &mut assets, deleted_clip);

        assert!(!is_in_library(&world, deleted_clip));
        assert_eq!(shown_clip(&world), Some(kept_clip));
        assert_eq!(find_entity_clip_id(&world, model), Some(kept_clip));
    }

    #[test]
    fn deleting_the_last_clip_gives_the_model_an_empty_clip() {
        let (mut world, mut assets, model) = world_with_model();
        let only_clip = register_clip(&mut world, &mut assets, "only");
        show_and_schedule(&mut world, model, only_clip);

        delete_in_scope(&mut world, &mut assets, only_clip);

        let created_clip = find_entity_clip_id(&world, model).expect("an empty clip was created");
        assert_ne!(created_clip, only_clip);
        assert_eq!(shown_clip(&world), Some(created_clip));
        assert_eq!(world.resource::<ClipLibrary>().clip_count(), 1);
    }

    #[test]
    fn undo_of_a_deletion_puts_back_the_clip_the_schedule_and_the_shown_clip() {
        let (mut world, mut assets, model) = world_with_model();
        let only_clip = register_clip(&mut world, &mut assets, "only");
        show_and_schedule(&mut world, model, only_clip);
        delete_in_scope(&mut world, &mut assets, only_clip);

        undo(&mut world, &mut assets);

        let library = world.resource::<ClipLibrary>();
        assert_eq!(library.clip_count(), 1);
        assert_eq!(
            library.get(only_clip).map(|c| c.name.as_str()),
            Some("only")
        );
        assert_eq!(shown_clip(&world), Some(only_clip));
        assert_eq!(find_entity_clip_id(&world, model), Some(only_clip));
    }

    #[test]
    fn redo_of_a_deletion_gives_the_model_the_empty_clip_under_the_id_it_had() {
        let (mut world, mut assets, model) = world_with_model();
        let only_clip = register_clip(&mut world, &mut assets, "only");
        show_and_schedule(&mut world, model, only_clip);
        delete_in_scope(&mut world, &mut assets, only_clip);
        let created_clip = find_entity_clip_id(&world, model).expect("an empty clip was created");
        let schedule_after_deletion = world.get_component::<ClipSchedule>(model).cloned();

        undo(&mut world, &mut assets);
        let is_created_clip_held_after_undo = is_in_library(&world, created_clip);
        redo(&mut world, &mut assets);

        assert!(!is_created_clip_held_after_undo);
        assert!(!is_in_library(&world, only_clip));
        assert!(is_in_library(&world, created_clip));
        assert_eq!(shown_clip(&world), Some(created_clip));
        assert_eq!(
            world.get_component::<ClipSchedule>(model).cloned(),
            schedule_after_deletion
        );
    }

    #[test]
    fn a_clip_created_and_deleted_in_one_scope_leaves_no_entry() {
        let (mut world, mut assets, _) = world_with_model();

        run_edit_scope(&mut world, "replace clip", |world| {
            let created_clip = register_clip(world, &mut assets, "short lived");
            delete_library_clip(world, &mut assets, created_clip)
        });

        assert!(!world.resource::<EditHistory>().can_undo());
    }

    #[test]
    fn undo_of_a_clip_edited_and_deleted_in_one_scope_puts_back_the_clip_before_the_edit() {
        let (mut world, mut assets, _) = world_with_model();
        let clip_id = register_clip(&mut world, &mut assets, "edited");
        let duration_before = world
            .resource::<ClipLibrary>()
            .get(clip_id)
            .map(|clip| clip.duration);

        run_edit_scope(&mut world, "replace clip", |world| {
            world
                .resource_mut::<ClipLibrary>()
                .get_mut(clip_id)
                .expect("clip")
                .duration = 9.0;
            delete_library_clip(world, &mut assets, clip_id)
        });
        undo(&mut world, &mut assets);

        assert_eq!(
            world
                .resource::<ClipLibrary>()
                .get(clip_id)
                .map(|clip| clip.duration),
            duration_before
        );
    }

    #[test]
    fn redo_of_a_deletion_moves_the_model_to_a_clip_the_same_scope_created() {
        let (mut world, mut assets, model) = world_with_model();
        let played_clip = register_clip(&mut world, &mut assets, "played");
        show_and_schedule(&mut world, model, played_clip);

        let created_clip = run_edit_scope(&mut world, "replace clip", |world| {
            let created_clip = register_clip(world, &mut assets, "new");
            world.resource_mut::<TimelineState>().current_clip_id = Some(created_clip);
            delete_library_clip(world, &mut assets, played_clip);
            created_clip
        });
        let schedule_after_deletion = world.get_component::<ClipSchedule>(model).cloned();
        undo(&mut world, &mut assets);
        let clip_of_model_after_undo = find_entity_clip_id(&world, model);
        redo(&mut world, &mut assets);

        assert_eq!(clip_of_model_after_undo, Some(played_clip));
        assert!(is_in_library(&world, created_clip));
        assert_eq!(shown_clip(&world), Some(created_clip));
        assert_eq!(
            world.get_component::<ClipSchedule>(model).cloned(),
            schedule_after_deletion
        );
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
    fn deleting_a_baked_clip_ends_the_bake_and_its_undo_brings_the_bake_back() {
        let (mut world, mut assets, model) = world_with_model();
        let baked_clip = register_clip(&mut world, &mut assets, "take_spring_baked");
        show_and_schedule(&mut world, model, baked_clip);
        let bake = bake_model_into(&mut world, model, baked_clip);

        delete_in_scope(&mut world, &mut assets, baked_clip);
        let is_baked_after_deletion = world.has_component::<SpringBake>(model);
        undo(&mut world, &mut assets);

        assert!(!is_baked_after_deletion);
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
        show_and_schedule(&mut world, model, baked_clip);
        bake_model_into(&mut world, model, baked_clip);

        delete_in_scope(&mut world, &mut assets, other_clip);

        assert!(world.has_component::<SpringBake>(model));
    }

    #[test]
    fn deleting_a_clip_that_is_not_shown_keeps_the_shown_clip() {
        let (mut world, mut assets, model) = world_with_model();
        let shown = register_clip(&mut world, &mut assets, "shown");
        let other_clip = register_clip(&mut world, &mut assets, "other");
        show_and_schedule(&mut world, model, shown);

        delete_in_scope(&mut world, &mut assets, other_clip);

        assert_eq!(shown_clip(&world), Some(shown));
        assert_eq!(find_entity_clip_id(&world, model), Some(shown));
    }

    #[test]
    fn deleting_a_scalar_entity_clip_leaves_that_entity_without_a_clip() {
        let (mut world, mut assets, _) = world_with_model();
        let probe = spawn_probe_with_clip(&mut world, &mut assets, "probe");
        let probe_clip = find_entity_clip_id(&world, probe).expect("probe clip");
        let clip_count_before = world.resource::<ClipLibrary>().clip_count();

        delete_in_scope(&mut world, &mut assets, probe_clip);

        assert_eq!(find_entity_clip_id(&world, probe), None);
        assert_eq!(
            world.resource::<ClipLibrary>().clip_count(),
            clip_count_before - 1
        );
    }

    #[test]
    fn the_shown_clip_never_falls_on_a_scalar_entity_clip() {
        let (mut world, mut assets, model) = world_with_model();
        let probe = spawn_probe_with_clip(&mut world, &mut assets, "probe");
        let probe_clip = find_entity_clip_id(&world, probe).expect("probe clip");
        let model_clip = register_clip(&mut world, &mut assets, "model");
        show_and_schedule(&mut world, model, model_clip);

        delete_in_scope(&mut world, &mut assets, model_clip);

        assert_ne!(shown_clip(&world), Some(probe_clip));
        assert_eq!(shown_clip(&world), find_entity_clip_id(&world, model));
        assert_eq!(find_entity_clip_id(&world, probe), Some(probe_clip));
    }

    #[test]
    fn a_model_left_without_a_clip_never_takes_the_shown_scalar_entity_clip() {
        let (mut world, mut assets, model) = world_with_model();
        let model_clip = register_clip(&mut world, &mut assets, "model");
        schedule_entity_clip(&mut world, model, model_clip);
        let probe = spawn_probe_with_clip(&mut world, &mut assets, "probe");
        let probe_clip = find_entity_clip_id(&world, probe).expect("probe clip");
        world.resource_mut::<TimelineState>().current_clip_id = Some(probe_clip);

        delete_in_scope(&mut world, &mut assets, model_clip);

        let clip_of_model = find_entity_clip_id(&world, model);
        assert!(clip_of_model.is_some());
        assert_ne!(clip_of_model, Some(probe_clip));
        assert_eq!(shown_clip(&world), Some(probe_clip));
    }

    #[test]
    fn undo_of_a_deleted_pose_puts_it_back_in_the_pose_library_at_its_place() {
        let (mut world, mut assets, _) = world_with_model();
        let first_pose = register_clip(&mut world, &mut assets, "first");
        let second_pose = register_clip(&mut world, &mut assets, "second");
        world
            .resource_mut::<PoseLibrary>()
            .add_pose(first_pose, 1.5);
        world
            .resource_mut::<PoseLibrary>()
            .add_pose(second_pose, 2.5);

        delete_in_scope(&mut world, &mut assets, first_pose);
        let pose_ids_after_deletion = world.resource::<PoseLibrary>().pose_ids();
        undo(&mut world, &mut assets);

        let poses = world.resource::<PoseLibrary>();
        assert_eq!(pose_ids_after_deletion, vec![second_pose]);
        assert_eq!(poses.pose_ids(), vec![first_pose, second_pose]);
        assert_eq!(poses.poses[0].captured_time, 1.5);
    }

    #[test]
    fn deleting_an_unknown_clip_changes_nothing() {
        let (mut world, mut assets, model) = world_with_model();
        let only_clip = register_clip(&mut world, &mut assets, "only");
        show_and_schedule(&mut world, model, only_clip);

        let deletion = delete_in_scope(&mut world, &mut assets, only_clip + 100);

        assert_eq!(deletion, ClipDeletion::NotInLibrary);
        assert_eq!(shown_clip(&world), Some(only_clip));
        assert!(!world.resource::<EditHistory>().can_undo());
    }
}
