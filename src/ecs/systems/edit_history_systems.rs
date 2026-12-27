use crate::ecs::resource::{
    ClipEdit, ClipRevision, EditHistory, HistoryCommand, ToastMessage, UiToast,
};
use crate::ecs::systems::edit_history_release::{entry_as, find_clip_load_state, ClipLoadState};
use crate::ecs::world::World;
use crate::ecs::SceneEdit;
use thyllore_anim_core::editable::SourceClipId;
use thyllore_history_core::{HistoryEntry, StackSide};

/// Steps of one continued edit of a clip stay one entry, which holds the clip before the first step.
pub fn record_clip_edit_mergeable(
    history: &mut EditHistory,
    clip_id: SourceClipId,
    before: ClipRevision,
    description: &'static str,
) {
    let continues_last_edit = history
        .next_undo()
        .and_then(entry_as::<ClipEdit>)
        .is_some_and(|last| last.clip_id() == clip_id && last.description() == description);
    if continues_last_edit {
        return;
    }

    history.record(ClipEdit::new(clip_id, before, description));
}

pub fn apply_history_command(scene: &mut SceneEdit, command: HistoryCommand) {
    let action = match command {
        HistoryCommand::Undo => "Undo",
        HistoryCommand::Redo => "Redo",
    };
    if !is_next_entry_loaded(scene.world, command, action) {
        return;
    }

    let Some(mut history) = scene.world.remove_resource::<EditHistory>() else {
        return;
    };
    let outcome = match command {
        HistoryCommand::Undo => history.undo(scene),
        HistoryCommand::Redo => history.redo(scene),
    };
    scene.world.insert_resource(history);

    match outcome {
        Ok(Some(description)) => {
            log!("{}: {}", action, description);
            show_toast(scene.world, format!("{action}: {description}"));
        }
        Ok(None) => {}
        Err(failed) => {
            let description = failed.entry.description();
            msg_error!("{} {} failed: {:#}", action, description, failed.error);
            show_toast(
                scene.world,
                format!(
                    "{action} {description} failed: {:#}. The edit left the history",
                    failed.error
                ),
            );
        }
    }
}

/// An entry whose clips are still loading stays where it is. A schedule edit of a model whose load
/// failed leaves the history, so the entries beneath it stay reachable.
fn is_next_entry_loaded(world: &World, command: HistoryCommand, action: &str) -> bool {
    let Some(mut history) = world.get_resource_mut::<EditHistory>() else {
        return true;
    };
    let (side, next_entry) = match command {
        HistoryCommand::Undo => (StackSide::Undo, history.next_undo()),
        HistoryCommand::Redo => (StackSide::Redo, history.next_redo()),
    };
    let Some(next_entry) = next_entry else {
        return true;
    };
    let description = next_entry.description();

    match find_clip_load_state(world, next_entry) {
        ClipLoadState::Loaded => true,
        ClipLoadState::Loading => {
            show_toast(
                world,
                format!("{action} waits for the model to load: {description}"),
            );
            false
        }
        ClipLoadState::Failed => {
            release_next_entry(&mut history, side);
            show_toast(
                world,
                format!(
                    "{action} {description}: the model did not load. The edit left the history"
                ),
            );
            false
        }
    }
}

fn release_next_entry(history: &mut EditHistory, side: StackSide) {
    let mut is_next_of_side = true;

    history.release_matching(|visited_side, _| {
        if visited_side != side {
            return false;
        }
        std::mem::replace(&mut is_next_of_side, false)
    });
}

fn show_toast(world: &World, text: String) {
    if let Some(mut toast) = world.get_resource_mut::<UiToast>() {
        toast.message = Some(ToastMessage::new(text));
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use crate::asset::AssetStorage;
    use thyllore_vulkan_core::resource::GraphicsResources;

    pub(crate) fn apply_history(
        world: &mut World,
        assets: &mut AssetStorage,
        command: HistoryCommand,
    ) {
        let mut graphics = GraphicsResources::default();
        apply_history_command(&mut SceneEdit::new(world, assets, &mut graphics), command);
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::apply_history;
    use super::*;
    use crate::asset::AssetStorage;
    use crate::ecs::component::{ClipSchedule, ClipScheduleRecord, ModelLoadMark};
    use crate::ecs::resource::{ClipDeletionEffects, ClipLibrary, ClipOrigin};
    use crate::ecs::systems::{
        clip_library_register_and_activate, ClipScheduleEdit, RecordedClipDeletion,
    };
    use thyllore_anim_core::editable::EditableAnimationClip;

    fn history_world() -> (World, AssetStorage) {
        let mut world = World::new();
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(UiToast::default());
        world.insert_resource(ClipLibrary::new());
        (world, AssetStorage::default())
    }

    fn register_clip(world: &World, assets: &mut AssetStorage, name: &str) -> SourceClipId {
        clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            assets,
            EditableAnimationClip::new(0, name.to_string()),
        )
    }

    fn dummy_revision(name: &str) -> ClipRevision {
        ClipRevision {
            clip: EditableAnimationClip::new(1, name.to_string()),
            origin: ClipOrigin::User,
        }
    }

    #[test]
    fn steps_of_one_continued_clip_edit_stay_one_entry_holding_the_clip_before_the_first() {
        let (mut world, mut assets) = history_world();
        let clip_id = register_clip(&world, &mut assets, "original");
        for step_name in ["mid", "final"] {
            let mut library = world.resource_mut::<ClipLibrary>();
            let before = library.revision(clip_id).expect("revision");
            library.get_mut(clip_id).expect("clip").name = step_name.to_string();
            record_clip_edit_mergeable(
                &mut world.resource_mut::<EditHistory>(),
                clip_id,
                before,
                "drag keyframe",
            );
        }

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let name_after_undo = world
            .resource::<ClipLibrary>()
            .get(clip_id)
            .map(|c| c.name.clone());
        let is_undo_left = world.resource::<EditHistory>().can_undo();
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        assert_eq!(name_after_undo.as_deref(), Some("original"));
        assert!(!is_undo_left);
        assert_eq!(
            world
                .resource::<ClipLibrary>()
                .get(clip_id)
                .map(|c| c.name.as_str()),
            Some("final")
        );
    }

    #[test]
    fn a_clip_edit_with_another_description_is_a_new_entry() {
        let mut history = EditHistory::default();

        record_clip_edit_mergeable(&mut history, 1, dummy_revision("a"), "drag keyframe");
        record_clip_edit_mergeable(&mut history, 1, dummy_revision("b"), "move tangent");
        record_clip_edit_mergeable(&mut history, 2, dummy_revision("c"), "move tangent");

        assert_eq!(
            history.undo_descriptions(),
            ["move tangent", "move tangent", "drag keyframe"]
        );
    }

    #[test]
    fn undo_of_the_first_edit_gives_a_model_clip_back_to_the_model() {
        let (mut world, mut assets) = history_world();
        let clip_id = register_clip(&world, &mut assets, "walk");
        {
            let mut library = world.resource_mut::<ClipLibrary>();
            library.adopt_model_clips_for_test([clip_id]);
            let before = library.revision(clip_id).expect("revision");
            library.get_mut(clip_id).expect("clip").duration = 2.0;
            world.resource_mut::<EditHistory>().record(ClipEdit::new(
                clip_id,
                before,
                "set duration",
            ));
        }

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let is_model_clip_after_undo = world.resource::<ClipLibrary>().is_model_clip(clip_id);
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        let library = world.resource::<ClipLibrary>();
        assert!(is_model_clip_after_undo);
        assert_eq!(library.origin(clip_id), ClipOrigin::User);
        assert_eq!(library.get(clip_id).expect("clip").duration, 2.0);
    }

    #[test]
    fn undo_of_a_schedule_edit_waits_until_the_clips_of_its_entity_are_loaded() {
        let (mut world, mut assets) = history_world();
        let loading_model = world.spawn();
        world.insert_component(loading_model, ClipScheduleRecord::default());
        world
            .resource_mut::<EditHistory>()
            .record(ClipScheduleEdit::new(
                loading_model,
                ClipSchedule::new(),
                "move clip",
            ));

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let is_kept_while_loading = {
            let history = world.resource::<EditHistory>();
            history.undo_description() == Some("move clip") && !history.can_redo()
        };
        world.remove_component::<ClipScheduleRecord>(loading_model);
        world.insert_component(loading_model, ClipSchedule::new());
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);

        assert!(is_kept_while_loading);
        let history = world.resource::<EditHistory>();
        assert!(!history.can_undo());
        assert_eq!(history.redo_description(), Some("move clip"));
    }

    #[test]
    fn a_schedule_edit_of_a_model_that_failed_to_load_leaves_so_older_edits_stay_reachable() {
        let (mut world, mut assets) = history_world();
        let other_entity = world.spawn();
        let failed_model = world.spawn();
        world.insert_component(failed_model, ClipScheduleRecord::default());
        world.insert_component(failed_model, ModelLoadMark::Failed);
        for (entity, description) in [(other_entity, "older edit"), (failed_model, "move clip")] {
            world
                .resource_mut::<EditHistory>()
                .record(ClipScheduleEdit::new(
                    entity,
                    ClipSchedule::new(),
                    description,
                ));
        }

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);

        let history = world.resource::<EditHistory>();
        assert_eq!(history.undo_description(), Some("older edit"));
        assert!(!history.can_redo());
    }

    #[test]
    fn undo_of_a_clip_deletion_waits_until_the_schedules_that_played_it_are_loaded() {
        let (mut world, mut assets) = history_world();
        let clip_id = register_clip(&world, &mut assets, "walk");
        let removed = world
            .resource_mut::<ClipLibrary>()
            .remove(clip_id)
            .expect("removed clip");
        let loading_model = world.spawn();
        world.insert_component(loading_model, ClipScheduleRecord::default());
        world
            .resource_mut::<EditHistory>()
            .record(RecordedClipDeletion::new(
                clip_id,
                removed,
                ClipDeletionEffects {
                    schedules: vec![(loading_model, ClipSchedule::new())],
                    ..Default::default()
                },
                "delete clip",
            ));

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);

        let history = world.resource::<EditHistory>();
        assert_eq!(history.undo_description(), Some("delete clip"));
        assert!(!history.can_redo());
        assert!(world.resource::<ClipLibrary>().get(clip_id).is_none());
    }

    #[test]
    fn an_entry_whose_target_left_the_scene_leaves_the_history_and_writes_nothing() {
        let (mut world, mut assets) = history_world();
        let kept_clip = register_clip(&world, &mut assets, "kept");
        let lost_clip = register_clip(&world, &mut assets, "lost");
        for (clip_id, description) in [(kept_clip, "older edit"), (lost_clip, "lost edit")] {
            world.resource_mut::<EditHistory>().record(ClipEdit::new(
                clip_id,
                dummy_revision("before"),
                description,
            ));
        }
        world.resource_mut::<ClipLibrary>().remove(lost_clip);

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);

        let history = world.resource::<EditHistory>();
        assert_eq!(history.undo_description(), Some("older edit"));
        assert!(!history.can_redo());
        assert_eq!(
            world
                .resource::<ClipLibrary>()
                .get(kept_clip)
                .map(|c| c.name.as_str()),
            Some("kept")
        );
    }
}
