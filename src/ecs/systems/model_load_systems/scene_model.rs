use anyhow::{ensure, Result};

use super::clip_request::request_played_model_clip;
use super::clips::restart_batch_playback;
use super::release::release_model_contents;
use super::reload::{begin_model_reload, ModelReload};
use super::replace::{attach_loaded_model, read_model_file, ImportedFile};
use super::rewritten_clips::UserClipsBeforeLoad;
use super::source::{begin_model_load, fail_model_load, resolve_model_file, ModelLoadOrigin};
use crate::asset::AssetStorage;
use crate::ecs::resource::{ShownClip, TimelineState};
use crate::ecs::systems::rebuild_scene_acceleration;
use crate::ecs::systems::request_played_clip_schedule;
use crate::ecs::systems::{note_edit, scene_without_history, EntityPresence};
#[cfg(feature = "auto-rig")]
use crate::ecs::systems::{pause_history, resume_history};
use crate::ecs::world::{Entity, World};
use crate::ecs::{GpuSceneContext, SceneEdit};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_file_format_core::fbx::FbxModel;
use thyllore_history_core::HistoryEntry;
use thyllore_importer_core::ModelLoadResult;
use thyllore_vulkan_core::core::RRSwapchain;

const ADDITION_DESCRIPTION: &str = "Add model";

/// Loads the file of one model entity in place of what an earlier load gave it; other entities stay.
pub unsafe fn load_scene_model(
    model_entity: Entity,
    gpu: &mut GpuSceneContext,
    swapchain: &RRSwapchain,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<()> {
    let Some(model_file) = resolve_model_file(world, model_entity) else {
        return Ok(());
    };
    let model_path = model_file.to_string_lossy().into_owned();
    let path = model_path.as_str();

    log!("Loading new model from: {}", path);
    let load_origin = begin_model_load(world, model_entity);
    let (mut load_result, fbx_model) = match read_model_with_meshes(path) {
        Ok(model_file) => model_file,
        Err(error) => {
            fail_model_load(world, model_entity, load_origin);
            return Err(error);
        }
    };
    load_result.assign_skeleton_ids(|| assets.allocate_skeleton_id());

    let addition = begin_model_addition(world, load_origin);
    let mut reload = begin_model_reload(world, model_entity);
    request_played_model_clip(world, model_entity);
    request_played_clip_schedule(world, model_entity);
    if let Some(reload) = &mut reload {
        reload.detach_contents(gpu, world, assets)?;
    }
    restart_batch_playback(world);

    let imported_file = ImportedFile {
        load_result: &load_result,
        fbx_model,
    };
    let loaded = attach_loaded_model(
        model_entity,
        imported_file,
        path,
        gpu,
        swapchain,
        world,
        assets,
    )
    .and_then(|()| rebuild_scene_acceleration(gpu, world, assets));

    match loaded {
        Ok(()) => {
            record_load(world, model_entity, reload, addition);
            msg_info!("Model loaded: {}", path);
            Ok(())
        }
        Err(load_error) => {
            let failed_load = FailedLoad {
                model_entity,
                load_origin,
                reload,
                addition,
            };
            undo_failed_load(failed_load, gpu, world, assets)?;
            rebuild_scene_acceleration(gpu, world, assets)?;
            Err(load_error)
        }
    }
}

/// The load is an edit once its contents are in the scene and in the acceleration structures.
fn record_load(
    world: &World,
    model_entity: Entity,
    reload: Option<ModelReload>,
    addition: Option<ModelAddition>,
) {
    match (reload, addition) {
        (Some(reload), _) => reload.record(world),
        (None, Some(addition)) => addition.record(world, model_entity),
        (None, None) => {}
    }
}

/// The load of a model the user added, as one edit: the model's tree, the user clips the load bound to
/// the model's bones as they were before it, then the clip the timeline showed before it.
pub(super) struct ModelAddition {
    user_clips: UserClipsBeforeLoad,
    clip_shown_before: Option<SourceClipId>,
}

/// `None` for a model the scene already held: its load is not the user's edit.
pub(super) fn begin_model_addition(
    world: &World,
    load_origin: ModelLoadOrigin,
) -> Option<ModelAddition> {
    match load_origin {
        ModelLoadOrigin::Added => Some(ModelAddition::begin(world)),
        ModelLoadOrigin::InScene => None,
    }
}

impl ModelAddition {
    fn begin(world: &World) -> Self {
        Self {
            user_clips: UserClipsBeforeLoad::copy(world),
            clip_shown_before: find_shown_clip(world),
        }
    }

    /// The model is in the scene with its contents: its undo takes the whole tree out.
    pub(super) fn record(self, world: &World, model_entity: Entity) {
        note_edit(
            world,
            EntityPresence::attached(vec![model_entity], ADDITION_DESCRIPTION),
        );
        for clip_edit in self
            .user_clips
            .into_edits_of_rewritten_clips(world, ADDITION_DESCRIPTION)
        {
            note_edit(world, clip_edit);
        }

        let clip_shown_after = find_shown_clip(world);
        if clip_shown_after != self.clip_shown_before {
            note_edit(
                world,
                ShownClip::across(
                    self.clip_shown_before,
                    clip_shown_after,
                    ADDITION_DESCRIPTION,
                ),
            );
        }
    }

    /// The load gave the scene nothing: the user clips take back the tracks it bound to its bones and
    /// the timeline shows the clip it showed.
    fn take_back(self, scene: &mut SceneEdit) -> Result<()> {
        let mut clip_edits = self
            .user_clips
            .into_edits_of_rewritten_clips(scene.world, ADDITION_DESCRIPTION);

        scene_without_history(scene, |scene| {
            clip_edits
                .iter_mut()
                .try_for_each(|clip_edit| clip_edit.swap(scene))
        })?;
        if let Some(mut timeline) = scene.world.get_resource_mut::<TimelineState>() {
            timeline.replace_shown_clip(self.clip_shown_before);
        }
        Ok(())
    }
}

fn find_shown_clip(world: &World) -> Option<SourceClipId> {
    world.get_resource::<TimelineState>()?.current_clip_id
}

struct FailedLoad {
    model_entity: Entity,
    load_origin: ModelLoadOrigin,
    reload: Option<ModelReload>,
    addition: Option<ModelAddition>,
}

/// What the load attached before it failed leaves; a reload gives the model the contents it replaced back.
/// The acceleration structures are rebuilt by the caller.
unsafe fn undo_failed_load(
    failed_load: FailedLoad,
    gpu: &mut GpuSceneContext,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<()> {
    release_model_contents(failed_load.model_entity, gpu, world, assets)?;

    match failed_load.reload {
        Some(reload) => reload.take_back(gpu, world, assets),
        None => {
            fail_model_load(world, failed_load.model_entity, failed_load.load_origin);

            match failed_load.addition {
                Some(addition) => {
                    addition.take_back(&mut SceneEdit::new(world, assets, gpu.graphics))
                }
                None => Ok(()),
            }
        }
    }
}

/// A model entity without mesh children counts as not loaded, so a file without meshes is refused.
unsafe fn read_model_with_meshes(path: &str) -> Result<(ModelLoadResult, Option<FbxModel>)> {
    let (load_result, fbx_model) = read_model_file(path)?;
    ensure!(
        !load_result.meshes.is_empty(),
        "The model file has no meshes: {}",
        path
    );

    Ok((load_result, fbx_model))
}

/// Puts an in-memory GLB where `replaced_model` stands, in place of it and of the generated models, as
/// one edit: the models it replaces leave the scene, then the generated model joins it.
#[cfg(feature = "auto-rig")]
pub unsafe fn load_generated_mesh(
    glb_data: &[u8],
    replaced_model: Option<Entity>,
    gpu: &mut GpuSceneContext,
    swapchain: &RRSwapchain,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<Entity> {
    use super::release::release_onion_skin;
    use super::source::has_model_glb;
    use crate::ecs::component::GeneratedGlb;
    use crate::ecs::resource::EntitySelection;
    use crate::ecs::systems::detach_entity_tree_removal;
    use crate::ecs::world::Transform;
    use crate::hooks::scene::entities_with;

    log!("Loading generated mesh from GLB ({} bytes)", glb_data.len());
    let mut load_result = ModelLoadResult::from_gltf(
        thyllore_importer_core::gltf::load_gltf_from_slice(glb_data)?,
    );
    load_result.assign_skeleton_ids(|| assets.allocate_skeleton_id());

    let replaced_placement = replaced_model
        .and_then(|model| world.get_component::<Transform>(model))
        .cloned()
        .unwrap_or_default();
    let mut replaced_entities = entities_with::<GeneratedGlb>(world);
    replaced_entities.extend(replaced_model.filter(|model| has_model_glb(world, *model)));

    if !replaced_entities.is_empty() {
        release_onion_skin(gpu)?;
    }
    let replacement = GeneratedReplacement {
        addition: ModelAddition::begin(world),
        selection_before: world
            .get_resource::<EntitySelection>()
            .map(|selection| (*selection).clone()),
        removal: detach_entity_tree_removal(
            &mut SceneEdit::new(world, assets, gpu.graphics),
            &replaced_entities,
        ),
    };

    pause_history(world);
    let generated = attach_generated_model(
        glb_data,
        &load_result,
        replaced_placement,
        gpu,
        swapchain,
        world,
        assets,
    );
    resume_history(world);

    match generated {
        Ok(model_entity) => {
            replacement.record(world, model_entity);
            Ok(model_entity)
        }
        Err(load_error) => {
            replacement.take_back(gpu, world, assets)?;
            rebuild_scene_acceleration(gpu, world, assets)?;
            Err(load_error)
        }
    }
}

/// The entities a generated model replaces, held out of the scene while it loads, so the user clips they
/// played are free for it; an edit only once the generated model stands in the acceleration structures.
#[cfg(feature = "auto-rig")]
struct GeneratedReplacement {
    addition: ModelAddition,
    selection_before: Option<crate::ecs::resource::EntitySelection>,
    removal: Option<thyllore_history_core::HistoryGroup<crate::ecs::SceneEditFamily>>,
}

#[cfg(feature = "auto-rig")]
impl GeneratedReplacement {
    fn record(self, world: &World, model_entity: Entity) {
        if let Some(removal) = self.removal {
            note_edit(world, removal);
        }
        self.addition.record(world, model_entity);
    }

    /// The generated model did not load: the replaced entities stand in the scene again, selected as
    /// they were.
    unsafe fn take_back(
        self,
        gpu: &mut GpuSceneContext,
        world: &mut World,
        assets: &mut AssetStorage,
    ) -> Result<()> {
        pause_history(world);
        let taken_back = self.take_back_without_history(gpu, world, assets);
        resume_history(world);

        taken_back
    }

    unsafe fn take_back_without_history(
        self,
        gpu: &mut GpuSceneContext,
        world: &mut World,
        assets: &mut AssetStorage,
    ) -> Result<()> {
        if let Some(mut removal) = self.removal {
            removal.swap(&mut SceneEdit::new(world, assets, gpu.graphics))?;
        }
        if let Some(selection_before) = self.selection_before {
            world.insert_resource(selection_before);
        }

        self.addition
            .take_back(&mut SceneEdit::new(world, assets, gpu.graphics))
    }
}

/// A generated model entity with the contents of `load_result`, in the acceleration structures; an upload
/// or a rebuild that fails leaves no entity.
#[cfg(feature = "auto-rig")]
unsafe fn attach_generated_model(
    glb_data: &[u8],
    load_result: &ModelLoadResult,
    placement: crate::ecs::world::Transform,
    gpu: &mut GpuSceneContext,
    swapchain: &RRSwapchain,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<Entity> {
    use super::entities::{spawn_model_root_entity, GENERATED_MODEL_NAME};
    use crate::ecs::component::GeneratedGlb;

    let model_entity = spawn_model_root_entity(GENERATED_MODEL_NAME, placement, world);
    let attached = attach_loaded_model(
        model_entity,
        ImportedFile {
            load_result,
            fbx_model: None,
        },
        GENERATED_MODEL_NAME,
        gpu,
        swapchain,
        world,
        assets,
    )
    .and_then(|()| rebuild_scene_acceleration(gpu, world, assets));

    match attached {
        Ok(()) => {
            world.insert_component(
                model_entity,
                GeneratedGlb {
                    bytes: glb_data.to_vec(),
                },
            );
            Ok(model_entity)
        }
        Err(error) => {
            release_model_contents(model_entity, gpu, world, assets)?;
            world.despawn(model_entity);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resource::{ClipLibrary, EditHistory, HistoryCommand};
    use crate::ecs::systems::edit_history_systems::test_support::apply_history;
    use crate::ecs::systems::{clip_library_register_and_activate, run_edit_scope};
    use thyllore_anim_core::editable::EditableAnimationClip;

    fn register_clip(world: &World, assets: &mut AssetStorage, name: &str) -> SourceClipId {
        clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            assets,
            EditableAnimationClip::new(0, name.to_string()),
        )
    }

    #[test]
    fn undoing_an_added_model_shows_the_clip_the_timeline_showed_before_it() {
        let mut world = World::new();
        let mut assets = AssetStorage::new();
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(TimelineState::default());
        world.insert_resource(EditHistory::new(8));
        let clip_shown_before = register_clip(&world, &mut assets, "shown before");
        world.resource_mut::<TimelineState>().current_clip_id = Some(clip_shown_before);

        let addition = ModelAddition::begin(&world);
        let model_entity = world.entity().with_name("added model").build();
        let clip_of_added_model = register_clip(&world, &mut assets, "brought by the model");
        world
            .resource_mut::<ClipLibrary>()
            .adopt_clip_of_model(clip_of_added_model, model_entity);
        world.resource_mut::<TimelineState>().current_clip_id = Some(clip_of_added_model);
        run_edit_scope(&mut world, ADDITION_DESCRIPTION, |world| {
            addition.record(world, model_entity);
        });
        let clip_shown_after = world.resource::<TimelineState>().current_clip_id;

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        assert_eq!(
            world.resource::<TimelineState>().current_clip_id,
            Some(clip_shown_before)
        );

        apply_history(&mut world, &mut assets, HistoryCommand::Redo);
        assert_ne!(clip_shown_after, Some(clip_shown_before));
        assert_eq!(
            world.resource::<TimelineState>().current_clip_id,
            clip_shown_after
        );
    }
}
