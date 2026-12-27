use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
use crate::ecs::resource::{
    ClipDeletionEffects, ClipLibrary, ClipPresence, EditHistory, RemovedClip,
};
use crate::ecs::systems::{delete_library_clip, RecordedClipDeletion};
use crate::ecs::world::World;
use thyllore_anim_core::editable::SourceClipId;
use thyllore_vulkan_core::resource::GraphicsResources;

#[derive(Clone, Debug)]
pub enum ClipBrowserEvent {
    CreateEmpty,
    Duplicate(SourceClipId),
    Delete(SourceClipId),
    ResampleSelectedModelAnimations { fps: f32 },
}

impl UiCommand for ClipBrowserEvent {
    fn apply(self: Box<Self>, world: &mut World, assets: &mut AssetStorage, _: &GraphicsResources) {
        dispatch_clip_browser_events(&[*self], world, assets);
    }
}

fn dispatch_clip_browser_events(
    events: &[ClipBrowserEvent],
    world: &mut World,
    assets: &mut AssetStorage,
) {
    for event in events {
        match event {
            ClipBrowserEvent::CreateEmpty => {
                let mut clip_library = world.resource_mut::<ClipLibrary>();
                let editable = crate::ecs::systems::new_empty_clip("New Clip");
                let id = crate::ecs::systems::clip_library_register_and_activate(
                    &mut clip_library,
                    assets,
                    editable,
                );

                drop(clip_library);

                record_clip_added(world, id);
                log!("Created empty clip (id={})", id);
            }

            ClipBrowserEvent::Duplicate(source_id) => {
                let mut clip_library = world.resource_mut::<ClipLibrary>();
                if let Some(original) = clip_library.get(*source_id).cloned() {
                    let mut duplicate = original;
                    duplicate.name = format!("{} (copy)", duplicate.name);
                    duplicate.source_path = None;
                    let new_id = crate::ecs::systems::clip_library_register_and_activate(
                        &mut clip_library,
                        assets,
                        duplicate,
                    );

                    drop(clip_library);

                    record_clip_added(world, new_id);
                    log!("Duplicated clip {} -> {}", source_id, new_id);
                }
            }

            ClipBrowserEvent::Delete(source_id) => {
                let Some((removed, effects)) = delete_library_clip(world, assets, *source_id)
                else {
                    continue;
                };
                record_clip_removed(world, *source_id, removed, effects);
                log!("Deleted clip (id={})", source_id);
            }

            ClipBrowserEvent::ResampleSelectedModelAnimations { fps } => {
                match crate::ecs::systems::clip_library_resample_selected_model(world, assets, *fps)
                {
                    Some(count) => log!(
                        "Created {} resampled clip(s) of selected model at {} fps",
                        count,
                        fps
                    ),
                    None => log_warn!("Resample: no model with animations is selected"),
                }
            }
        }
    }
}

fn record_clip_added(world: &mut World, clip_id: SourceClipId) {
    if let Some(mut edit_history) = world.get_resource_mut::<EditHistory>() {
        edit_history.record(ClipPresence::added(clip_id, "add clip"));
    }
}

fn record_clip_removed(
    world: &mut World,
    clip_id: SourceClipId,
    removed: RemovedClip,
    effects: ClipDeletionEffects,
) {
    if let Some(mut edit_history) = world.get_resource_mut::<EditHistory>() {
        edit_history.record(RecordedClipDeletion::new(
            clip_id,
            removed,
            effects,
            "delete clip",
        ));
    }
}
