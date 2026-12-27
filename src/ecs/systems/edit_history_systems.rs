use crate::ecs::resource::{EditHistory, HistoryCommand, HistoryQueue, ToastMessage, UiToast};
use crate::ecs::systems::model_load_systems::is_model_load_pending;
use crate::ecs::world::World;
use crate::ecs::SceneEdit;

/// A model that waits for its load is in the scene the frame after it was added; undo and redo wait for
/// it, so every entry finds the scene its edit left.
pub fn apply_history_command(scene: &mut SceneEdit, command: HistoryCommand) {
    if is_model_load_pending(scene.world) {
        scene.world.resource_mut::<HistoryQueue>().push(command);
        return;
    }

    let action = match command {
        HistoryCommand::Undo => "Undo",
        HistoryCommand::Redo => "Redo",
    };
    let Some(mut history) = scene.world.remove_resource::<EditHistory>() else {
        return;
    };
    let outcome = match command {
        HistoryCommand::Undo => history.undo(scene),
        HistoryCommand::Redo => history.redo(scene),
    };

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
            history.release_entries(vec![failed.entry]);
        }
    }
    scene.world.insert_resource(history);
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
    use crate::ecs::component::ModelSource;
    use crate::ecs::resource::{ClipEdit, ClipRevision};
    use crate::ecs::resource::{ClipLibrary, ClipOrigin};
    use crate::ecs::systems::clip_library_register_and_activate;
    use crate::ecs::world::Children;
    use thyllore_anim_core::editable::EditableAnimationClip;
    use thyllore_anim_core::editable::SourceClipId;

    fn history_world() -> (World, AssetStorage) {
        let mut world = World::new();
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(HistoryQueue::default());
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
    fn undo_waits_in_the_queue_while_a_model_waits_for_its_load() {
        let (mut world, mut assets) = history_world();
        let clip_id = register_clip(&world, &mut assets, "walk");
        world.resource_mut::<EditHistory>().record(ClipEdit::new(
            clip_id,
            dummy_revision("before"),
            "rename",
        ));
        let waiting_model = world.spawn();
        world.insert_component(waiting_model, ModelSource::new("model.glb"));

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let waiting_commands = world.resource_mut::<HistoryQueue>().take();
        let is_kept_while_waiting = world.resource::<EditHistory>().can_undo();
        let loaded_mesh = world.spawn();
        world.insert_component(waiting_model, Children(vec![loaded_mesh]));
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);

        assert_eq!(waiting_commands, [HistoryCommand::Undo]);
        assert!(is_kept_while_waiting);
        assert!(!world.resource::<EditHistory>().can_undo());
        assert!(world.resource_mut::<HistoryQueue>().take().is_empty());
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
