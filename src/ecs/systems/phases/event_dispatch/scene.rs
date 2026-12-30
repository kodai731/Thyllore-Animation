use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
use crate::ecs::resource::SceneState;
use crate::ecs::systems::without_history;
use crate::ecs::world::World;
use crate::scene::default_scene_path;
use thyllore_vulkan_core::resource::GraphicsResources;

#[derive(Clone, Debug, thyllore_history_core::EditLabel)]
pub enum SceneEvent {
    SaveScene,
}

impl UiCommand for SceneEvent {
    fn apply(self: Box<Self>, world: &mut World, _: &mut AssetStorage, _: &GraphicsResources) {
        match *self {
            SceneEvent::SaveScene => save_open_scene(world),
        }
    }
}

/// The world's asset paths are relative to the open scene, so it is saved to its own file (default scene without one).
fn save_open_scene(world: &mut World) {
    let scene_path = world
        .get_resource::<SceneState>()
        .and_then(|scene_state| scene_state.current_scene_path.clone())
        .unwrap_or_else(default_scene_path);

    let saved = without_history(world, |world| crate::scene::save_scene(&scene_path, world));
    match saved {
        Ok(()) => {
            msg_info!("Scene saved to {:?}", scene_path);
        }
        Err(e) => {
            msg_error!("Failed to save scene: {:?}", e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resource::{ClipLibrary, EditGesture, EditHistory, HistoryQueue, UiToast};
    use crate::ecs::systems::{clip_library_register_and_activate, run_edit_scope};
    use thyllore_anim_core::editable::EditableAnimationClip;

    #[test]
    fn saving_a_scene_with_an_unsaved_clip_adds_no_undo_step() {
        let scenes_dir = std::env::temp_dir()
            .join(format!("thyllore_save_is_no_edit_{}", std::process::id()))
            .join("scenes");
        std::fs::create_dir_all(&scenes_dir).expect("scenes directory");
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(HistoryQueue::default());
        world.insert_resource(UiToast::default());
        world.insert_resource(EditGesture::default());
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(SceneState {
            current_scene_path: Some(scenes_dir.join("test.scene.ron")),
            ..SceneState::default()
        });
        let clip_id = clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            &mut assets,
            EditableAnimationClip::new(1, "unsaved".to_string()),
        );

        run_edit_scope(&mut world, "Save scene", save_open_scene);

        let library = world.resource::<ClipLibrary>();
        let is_clip_saved = library
            .get(clip_id)
            .is_some_and(|clip| clip.source_path.is_some());
        assert!(is_clip_saved);
        assert!(!world.resource::<EditHistory>().can_undo());
    }
}
