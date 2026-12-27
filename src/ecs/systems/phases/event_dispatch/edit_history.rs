use crate::asset::AssetStorage;
use crate::ecs::component::{ClipSchedule, ClipScheduleRecord, ModelLoadMark};
use crate::ecs::events::UiCommand;
use crate::ecs::resource::{
    AssetEditCommand, AssetEditQueue, ClipLibrary, ClipOrigin, ClipRevision, EditCommand,
    EditCommandAfter, EditEntry, EditHistory, ModelScaleEdit, RemovedClip, ScaleHistory,
    SkeletonSnapshot, ToastMessage, UiToast,
};
use crate::ecs::systems::{
    delete_library_clip, keep_instances_of_library_clips, redo_entity_removal,
    restore_deleted_clip, undo_entity_removal,
};
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::editable::{EditableAnimationClip, SourceClip};
use thyllore_model_core::BoneRemap;
use thyllore_vulkan_core::resource::GraphicsResources;

#[derive(Clone, Debug)]
pub enum EditHistoryEvent {
    Undo,
    Redo,
}

impl UiCommand for EditHistoryEvent {
    fn apply(self: Box<Self>, world: &mut World, assets: &mut AssetStorage, _: &GraphicsResources) {
        match *self {
            EditHistoryEvent::Undo => dispatch_undo(world, assets),
            EditHistoryEvent::Redo => dispatch_redo(world, assets),
        }
    }
}

fn dispatch_undo(world: &mut World, assets: &mut AssetStorage) {
    let entry = {
        let mut edit_history = world.resource_mut::<EditHistory>();
        if !edit_history.can_undo() {
            return;
        }
        edit_history.pop_undo()
    };
    let Some(entry) = entry.and_then(|entry| {
        take_entry_with_loaded_clips(world, "Undo", entry, EditHistory::push_to_undo)
    }) else {
        return;
    };

    match &entry.command {
        EditCommand::ClipModified {
            clip_id,
            before,
            description,
        } => {
            let current = {
                let mut clip_library = world.resource_mut::<ClipLibrary>();
                let current = clip_library
                    .revision(*clip_id)
                    .unwrap_or_else(|| before.clone());
                clip_library.restore_revision(*clip_id, before.clone());
                current
            };

            let redo_entry = EditEntry {
                command: EditCommand::ClipModified {
                    clip_id: *clip_id,
                    before: current,
                    description,
                },
                after: entry.after.clone(),
            };

            world.resource_mut::<EditHistory>().push_to_redo(redo_entry);
            log!("Undo: {}", description);
        }

        EditCommand::ScheduleModified {
            entity,
            before,
            description,
        } => {
            let current = world
                .get_component::<ClipSchedule>(*entity)
                .cloned()
                .unwrap_or_else(|| before.clone());
            let restored = keep_instances_of_library_clips(world, before);
            if let Some(schedule) = world.get_component_mut::<ClipSchedule>(*entity) {
                *schedule = restored;
            }

            let redo_entry = EditEntry {
                command: EditCommand::ScheduleModified {
                    entity: *entity,
                    before: current,
                    description,
                },
                after: entry.after.clone(),
            };

            world.resource_mut::<EditHistory>().push_to_redo(redo_entry);
            log!("Undo: {}", description);
        }

        EditCommand::ClipAdded {
            clip_id,
            description,
        } => {
            let removed_source = world
                .resource_mut::<ClipLibrary>()
                .remove(*clip_id)
                .map(|removed| removed.source);

            let redo_entry = EditEntry {
                command: EditCommand::ClipAdded {
                    clip_id: *clip_id,
                    description,
                },
                after: match removed_source {
                    Some(source) => EditCommandAfter::ClipCreated(source),
                    None => entry.after.clone(),
                },
            };

            world.resource_mut::<EditHistory>().push_to_redo(redo_entry);
            log!("Undo: {}", description);
        }

        EditCommand::ClipRemoved {
            clip_id,
            removed,
            effects,
            description,
        } => {
            restore_deleted_clip(world, *clip_id, removed, effects);
            world
                .resource_mut::<EditHistory>()
                .push_to_redo(entry.clone());
            log!("Undo: {}", description);
        }

        EditCommand::SkeletonModified {
            before,
            remap,
            description,
        } => {
            let EditCommandAfter::Skeleton(after) = &entry.after else {
                return;
            };
            let bones_before_edit = remap.inverse(after.skeleton.bone_count());
            queue_skeleton_restore(world, before, bones_before_edit);
            world
                .resource_mut::<EditHistory>()
                .push_to_redo(entry.clone());
            log!("Undo: {}", description);
        }

        EditCommand::ModelScaled {
            edit,
            entity_scale,
            description,
        } => {
            queue_model_scale(
                world,
                edit.inverse(),
                ScaleHistory::Revert {
                    entity_scale: *entity_scale,
                },
            );
            world
                .resource_mut::<EditHistory>()
                .push_to_redo(entry.clone());
            log!("Undo: {}", description);
        }

        EditCommand::EntitiesRemoved {
            removed,
            description,
        } => {
            let refused_effect_keys = undo_entity_removal(world, assets, removed, description);
            if !refused_effect_keys.is_empty() {
                show_toast(
                    world,
                    format!(
                        "Undo {description}: the scene holds no room for another {}. Those left the undo history",
                        refused_effect_keys.join(", ")
                    ),
                );
                return;
            }
            log!("Undo: {}", description);
        }
    }

    show_history_toast(world, "Undo", entry.command.description());
}

fn dispatch_redo(world: &mut World, assets: &mut AssetStorage) {
    let entry = {
        let mut edit_history = world.resource_mut::<EditHistory>();
        if !edit_history.can_redo() {
            return;
        }
        edit_history.pop_redo()
    };
    let Some(entry) = entry.and_then(|entry| {
        take_entry_with_loaded_clips(world, "Redo", entry, EditHistory::push_to_redo)
    }) else {
        return;
    };

    match (&entry.command, &entry.after) {
        (
            EditCommand::ClipModified {
                clip_id,
                description,
                ..
            },
            EditCommandAfter::Clip(after_clip),
        ) => {
            redo_clip_modified(world, *clip_id, after_clip, &entry.after, description);
        }

        (
            EditCommand::ScheduleModified {
                entity,
                description,
                ..
            },
            EditCommandAfter::Schedule(after_schedule),
        ) => {
            redo_schedule_modified(world, *entity, after_schedule, &entry.after, description);
        }

        (
            EditCommand::ClipAdded {
                clip_id,
                description,
            },
            EditCommandAfter::ClipCreated(source),
        ) => {
            redo_clip_added(world, *clip_id, source, description);
        }

        (
            EditCommand::ClipRemoved {
                clip_id,
                description,
                ..
            },
            EditCommandAfter::Empty,
        ) => {
            redo_clip_removed(world, assets, *clip_id, description);
        }

        (
            EditCommand::SkeletonModified {
                remap, description, ..
            },
            EditCommandAfter::Skeleton(after),
        ) => {
            queue_skeleton_restore(world, after, remap.clone());
            world
                .resource_mut::<EditHistory>()
                .push_to_undo(entry.clone());
            log!("Redo: {}", description);
        }

        (
            EditCommand::ModelScaled {
                edit, description, ..
            },
            EditCommandAfter::Empty,
        ) => {
            queue_model_scale(world, edit.clone(), ScaleHistory::Replay);
            world
                .resource_mut::<EditHistory>()
                .push_to_undo(entry.clone());
            log!("Redo: {}", description);
        }

        (
            EditCommand::EntitiesRemoved {
                removed,
                description,
            },
            EditCommandAfter::Empty,
        ) => {
            redo_entity_removal(world, removed, description);
            log!("Redo: {}", description);
        }

        _ => return,
    }

    show_history_toast(world, "Redo", entry.command.description());
}

/// Whether the library holds the clips the schedules of a history entry name.
enum ClipLoadState {
    Loaded,
    Loading,
    Failed,
}

/// The entry when it can run now. One whose clips are still loading goes back through `put_back`;
/// a schedule edit of a model whose load failed leaves the history, so the entries beneath it stay
/// reachable.
fn take_entry_with_loaded_clips(
    world: &World,
    action: &str,
    entry: EditEntry,
    put_back: fn(&mut EditHistory, EditEntry),
) -> Option<EditEntry> {
    let description = entry.command.description();

    match find_clip_load_state(world, &entry) {
        ClipLoadState::Loaded => Some(entry),
        ClipLoadState::Loading => {
            show_toast(
                world,
                format!("{action} waits for the model to load: {description}"),
            );
            put_back(&mut world.resource_mut::<EditHistory>(), entry);
            None
        }
        ClipLoadState::Failed => {
            show_toast(
                world,
                format!(
                    "{action} {description}: the model did not load. The edit left the history"
                ),
            );
            None
        }
    }
}

/// A schedule edit names clips the load of its entity brings. Undoing a clip deletion writes the
/// schedules that played the clip, so it waits for each of them; a model that failed to load plays
/// nothing and holds no deletion back.
fn find_clip_load_state(world: &World, entry: &EditEntry) -> ClipLoadState {
    match &entry.command {
        EditCommand::ScheduleModified { entity, .. } => find_entity_clip_load_state(world, *entity),
        EditCommand::ClipRemoved { effects, .. } => {
            let is_any_schedule_loading = effects.schedules.iter().any(|(entity, _)| {
                matches!(
                    find_entity_clip_load_state(world, *entity),
                    ClipLoadState::Loading
                )
            });
            if is_any_schedule_loading {
                ClipLoadState::Loading
            } else {
                ClipLoadState::Loaded
            }
        }
        EditCommand::ClipModified { .. }
        | EditCommand::ClipAdded { .. }
        | EditCommand::SkeletonModified { .. }
        | EditCommand::ModelScaled { .. }
        | EditCommand::EntitiesRemoved { .. } => ClipLoadState::Loaded,
    }
}

fn find_entity_clip_load_state(world: &World, entity: Entity) -> ClipLoadState {
    if !world.has_component::<ClipScheduleRecord>(entity) {
        return ClipLoadState::Loaded;
    }

    match world.get_component::<ModelLoadMark>(entity) {
        Some(ModelLoadMark::Failed) => ClipLoadState::Failed,
        Some(ModelLoadMark::Added) | Some(ModelLoadMark::ReloadRequested) | None => {
            ClipLoadState::Loading
        }
    }
}

/// A skeleton restore rewrites assets and skin data, so it is queued for `App` like the edit itself.
fn queue_skeleton_restore(
    world: &mut World,
    target: &SkeletonSnapshot,
    bones_in_snapshot: BoneRemap,
) {
    world
        .resource_mut::<AssetEditQueue>()
        .push(AssetEditCommand::RestoreSkeletonSnapshot {
            snapshot: Box::new(target.clone()),
            bones_in_snapshot,
        });
}

fn queue_model_scale(world: &mut World, edit: ModelScaleEdit, history: ScaleHistory) {
    world
        .resource_mut::<AssetEditQueue>()
        .push(AssetEditCommand::ApplyModelScale { edit, history });
}

fn show_history_toast(world: &World, action: &str, description: &str) {
    show_toast(world, format!("{action}: {description}"));
}

fn show_toast(world: &World, text: String) {
    world.resource_mut::<UiToast>().message = Some(ToastMessage::new(text));
}

fn redo_clip_modified(
    world: &mut World,
    clip_id: u64,
    after_clip: &EditableAnimationClip,
    after: &EditCommandAfter,
    description: &'static str,
) {
    let current = {
        let mut clip_library = world.resource_mut::<ClipLibrary>();
        let current = clip_library
            .revision(clip_id)
            .unwrap_or_else(|| ClipRevision {
                clip: after_clip.clone(),
                origin: ClipOrigin::User,
            });
        if let Some(clip) = clip_library.get_mut(clip_id) {
            *clip = after_clip.clone();
        }
        current
    };

    let undo_entry = EditEntry {
        command: EditCommand::ClipModified {
            clip_id,
            before: current,
            description,
        },
        after: after.clone(),
    };

    world.resource_mut::<EditHistory>().push_to_undo(undo_entry);
    log!("Redo: {}", description);
}

fn redo_schedule_modified(
    world: &mut World,
    entity: Entity,
    after_schedule: &ClipSchedule,
    after: &EditCommandAfter,
    description: &'static str,
) {
    let current = world
        .get_component::<ClipSchedule>(entity)
        .cloned()
        .unwrap_or_else(|| after_schedule.clone());
    let restored = keep_instances_of_library_clips(world, after_schedule);
    if let Some(schedule) = world.get_component_mut::<ClipSchedule>(entity) {
        *schedule = restored;
    }

    let undo_entry = EditEntry {
        command: EditCommand::ScheduleModified {
            entity,
            before: current,
            description,
        },
        after: after.clone(),
    };

    world.resource_mut::<EditHistory>().push_to_undo(undo_entry);
    log!("Redo: {}", description);
}

fn redo_clip_added(
    world: &mut World,
    clip_id: u64,
    source: &SourceClip,
    description: &'static str,
) {
    world.resource_mut::<ClipLibrary>().restore(
        clip_id,
        RemovedClip {
            source: source.clone(),
            origin: ClipOrigin::User,
        },
    );

    let undo_entry = EditEntry {
        command: EditCommand::ClipAdded {
            clip_id,
            description,
        },
        after: EditCommandAfter::ClipCreated(source.clone()),
    };

    world.resource_mut::<EditHistory>().push_to_undo(undo_entry);
    log!("Redo: {}", description);
}

fn redo_clip_removed(
    world: &mut World,
    assets: &mut AssetStorage,
    clip_id: u64,
    description: &'static str,
) {
    let Some((removed, effects)) = delete_library_clip(world, assets, clip_id) else {
        return;
    };

    let undo_entry = EditEntry {
        command: EditCommand::ClipRemoved {
            clip_id,
            removed,
            effects,
            description,
        },
        after: EditCommandAfter::Empty,
    };

    world.resource_mut::<EditHistory>().push_to_undo(undo_entry);
    log!("Redo: {}", description);
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use thyllore_anim_core::editable::SourceClipId;

    const SCALED_CLIP: SourceClipId = 7;

    fn world_with_a_recorded_scale(entity_scale: Vec3) -> (World, ModelScaleEdit) {
        let mut world = World::new();
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(AssetEditQueue::default());
        world.insert_resource(UiToast::default());
        let edit = ModelScaleEdit {
            model: world.spawn(),
            factor: 0.01,
            clips: vec![SCALED_CLIP],
        };
        world.resource_mut::<EditHistory>().push_model_scale(
            edit.clone(),
            entity_scale,
            "Apply model scale",
        );
        (world, edit)
    }

    fn take_queued_model_scale(world: &World) -> (ModelScaleEdit, ScaleHistory) {
        let queued = world.resource_mut::<AssetEditQueue>().take();
        let [AssetEditCommand::ApplyModelScale { edit, history }] = queued.as_slice() else {
            panic!("expected one ApplyModelScale, got {queued:?}");
        };
        (edit.clone(), history.clone())
    }

    #[test]
    fn undo_of_a_model_scale_reverts_the_scaled_model_and_its_entity_scale() {
        let entity_scale = Vec3::new(0.01, 0.01, 0.01);
        let (mut world, recorded) = world_with_a_recorded_scale(entity_scale);

        dispatch_undo(&mut world, &mut AssetStorage::default());

        let (edit, history) = take_queued_model_scale(&world);
        assert_eq!(edit.model, recorded.model);
        assert_eq!(edit.clips, recorded.clips);
        assert!((edit.factor - 100.0).abs() < 1e-3);
        assert_eq!(history, ScaleHistory::Revert { entity_scale });
    }

    #[test]
    fn undo_of_the_first_edit_gives_a_model_clip_back_to_the_model() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(UiToast::default());
        let mut library = ClipLibrary::new();
        let clip_id = crate::ecs::systems::clip_library_register_and_activate(
            &mut library,
            &mut assets,
            EditableAnimationClip::new(0, "walk".to_string()),
        );
        library.adopt_model_clips_for_test([clip_id]);
        let before = library.revision(clip_id).expect("revision");
        library.get_mut(clip_id).expect("clip").duration = 2.0;
        let after = library.get(clip_id).cloned().expect("clip");
        world.insert_resource(library);
        world
            .resource_mut::<EditHistory>()
            .push_clip_edit(clip_id, before, after, "set duration");

        dispatch_undo(&mut world, &mut assets);
        let is_model_clip_after_undo = world.resource::<ClipLibrary>().is_model_clip(clip_id);
        dispatch_redo(&mut world, &mut assets);

        let library = world.resource::<ClipLibrary>();
        assert!(is_model_clip_after_undo);
        assert_eq!(library.origin(clip_id), ClipOrigin::User);
        assert_eq!(library.get(clip_id).expect("clip").duration, 2.0);
    }

    #[test]
    fn undo_of_a_schedule_edit_waits_until_the_clips_of_its_entity_are_loaded() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(UiToast::default());
        let loading_model = world.spawn();
        world.insert_component(loading_model, ClipScheduleRecord::default());
        world.resource_mut::<EditHistory>().push_schedule_edit(
            loading_model,
            ClipSchedule::new(),
            ClipSchedule::new(),
            "move clip",
        );

        dispatch_undo(&mut world, &mut assets);
        let is_kept_while_loading = {
            let history = world.resource::<EditHistory>();
            history.undo_description() == Some("move clip") && !history.can_redo()
        };
        world.remove_component::<ClipScheduleRecord>(loading_model);
        world.insert_component(loading_model, ClipSchedule::new());
        dispatch_undo(&mut world, &mut assets);

        assert!(is_kept_while_loading);
        let history = world.resource::<EditHistory>();
        assert!(!history.can_undo());
        assert_eq!(history.redo_description(), Some("move clip"));
    }

    #[test]
    fn a_schedule_edit_of_a_model_that_failed_to_load_leaves_so_older_edits_stay_reachable() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(UiToast::default());
        let other_entity = world.spawn();
        let failed_model = world.spawn();
        world.insert_component(failed_model, ClipScheduleRecord::default());
        world.insert_component(failed_model, ModelLoadMark::Failed);
        for (entity, description) in [(other_entity, "older edit"), (failed_model, "move clip")] {
            world.resource_mut::<EditHistory>().push_schedule_edit(
                entity,
                ClipSchedule::new(),
                ClipSchedule::new(),
                description,
            );
        }

        dispatch_undo(&mut world, &mut assets);

        let history = world.resource::<EditHistory>();
        assert_eq!(history.undo_description(), Some("older edit"));
        assert!(!history.can_redo());
    }

    #[test]
    fn undo_of_a_clip_deletion_waits_until_the_schedules_that_played_it_are_loaded() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(UiToast::default());
        let mut library = ClipLibrary::new();
        let clip_id = crate::ecs::systems::clip_library_register_and_activate(
            &mut library,
            &mut assets,
            EditableAnimationClip::new(0, "walk".to_string()),
        );
        let removed = library.remove(clip_id).expect("removed clip");
        world.insert_resource(library);
        let loading_model = world.spawn();
        world.insert_component(loading_model, ClipScheduleRecord::default());
        world.resource_mut::<EditHistory>().push_clip_removed(
            clip_id,
            removed,
            crate::ecs::resource::ClipDeletionEffects {
                schedules: vec![(loading_model, ClipSchedule::new())],
                ..Default::default()
            },
            "delete clip",
        );

        dispatch_undo(&mut world, &mut assets);

        let history = world.resource::<EditHistory>();
        assert_eq!(history.undo_description(), Some("delete clip"));
        assert!(!history.can_redo());
        assert!(world.resource::<ClipLibrary>().get(clip_id).is_none());
    }

    #[test]
    fn redo_of_a_model_scale_replays_the_bake_on_the_same_model() {
        let (mut world, recorded) = world_with_a_recorded_scale(Vec3::new(0.01, 0.01, 0.01));
        dispatch_undo(&mut world, &mut AssetStorage::default());
        world.resource_mut::<AssetEditQueue>().take();

        dispatch_redo(&mut world, &mut AssetStorage::default());

        let (edit, history) = take_queued_model_scale(&world);
        assert_eq!(edit, recorded);
        assert_eq!(history, ScaleHistory::Replay);
    }

    #[test]
    fn a_refused_undo_of_a_removal_leaves_the_history_so_older_edits_stay_reachable() {
        use crate::ecs::resource::{EntityRemovalCommand, EntityRemovalQueue, HierarchyState};
        use crate::ecs::systems::remove_entity_trees;
        use crate::hooks::effect_spawn::{spawn_effect_instance, EffectSpawnHooks};
        use crate::hooks::scene::entities_with;
        use crate::scene::test_support::ProbeOwner;

        let mut world = crate::scene::world_with_scene_hooks();
        let mut assets = AssetStorage::default();
        world.insert_resource(HierarchyState::default());
        world.insert_resource(EntityRemovalQueue::default());
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(UiToast::default());
        world.insert_resource(EffectSpawnHooks::collect().expect("unique spawn keys"));
        while spawn_effect_instance(&mut world, &mut assets, "probe").is_some() {}
        let edited_entity = world.spawn();
        world.resource_mut::<EditHistory>().push_schedule_edit(
            edited_entity,
            ClipSchedule::new(),
            ClipSchedule::new(),
            "older edit",
        );

        let removed_probe = entities_with::<ProbeOwner>(&world)[0];
        remove_entity_trees(&mut world, &[removed_probe]);
        let queued_removals = world.resource_mut::<EntityRemovalQueue>().take();
        for EntityRemovalCommand::DeleteEntities { entities } in queued_removals {
            entities
                .into_iter()
                .for_each(|entity| world.despawn(entity));
        }
        spawn_effect_instance(&mut world, &mut assets, "probe").expect("room for a probe");
        dispatch_undo(&mut world, &mut assets);

        let history = world.resource::<EditHistory>();
        assert_eq!(history.undo_description(), Some("older edit"));
        assert!(!history.can_redo());
    }
}
