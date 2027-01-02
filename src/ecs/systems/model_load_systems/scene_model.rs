use anyhow::{ensure, Result};

use super::clip_request::request_played_model_clip;
use super::clips::restart_batch_playback;
use super::release::{holds_loaded_contents, release_model_contents, release_onion_skin};
use super::reload::{detach_replaced_contents, RELOAD_DESCRIPTION};
use super::replace::{attach_loaded_model, read_model_file, ImportedFile};
use super::source::{begin_model_load, fail_model_load, resolve_model_file, ModelLoadOrigin};
use crate::asset::AssetStorage;
use crate::ecs::systems::rebuild_scene_acceleration;
use crate::ecs::systems::request_played_clip_schedule;
use crate::ecs::systems::{pause_history, resume_history, roll_back_edit_scope};
use crate::ecs::world::{Entity, World};
use crate::ecs::{GpuSceneContext, SceneEdit};
use thyllore_file_format_core::fbx::FbxModel;
use thyllore_importer_core::ModelLoadResult;
use thyllore_vulkan_core::core::RRSwapchain;

const ADDITION_DESCRIPTION: &str = "Add model";

/// How the open edit scope takes the load of a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoadRecord {
    /// The user added the model: the scope records the model entity as joining the scene.
    Addition,
    /// The model holds what an earlier load gave it: the scope records those contents leaving.
    Reload,
    /// The scene named the model: opening a scene is not the user's edit.
    Unrecorded,
}

fn find_load_record(
    world: &World,
    model_entity: Entity,
    load_origin: ModelLoadOrigin,
) -> LoadRecord {
    if holds_loaded_contents(world, model_entity) {
        return LoadRecord::Reload;
    }

    match load_origin {
        ModelLoadOrigin::Added => LoadRecord::Addition,
        ModelLoadOrigin::InScene => LoadRecord::Unrecorded,
    }
}

/// What the history calls the load of `model_entity`.
pub fn describe_model_load(world: &World, model_entity: Entity) -> &'static str {
    if holds_loaded_contents(world, model_entity) {
        RELOAD_DESCRIPTION
    } else {
        ADDITION_DESCRIPTION
    }
}

/// Loads the file of one model entity in place of what an earlier load gave it; other entities stay.
/// The open edit scope records what the load writes, and a load that fails leaves the scene as it found it.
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

    let load = ModelFileLoad {
        model_entity,
        origin: load_origin,
        record: find_load_record(world, model_entity, load_origin),
        path,
    };
    let imported_file = ImportedFile {
        load_result: &load_result,
        fbx_model,
    };
    if load.record == LoadRecord::Unrecorded {
        pause_history(world);
    }
    let loaded = load_model_file(load, imported_file, gpu, swapchain, world, assets);
    if load.record == LoadRecord::Unrecorded {
        resume_history(world);
    }

    if loaded.is_ok() {
        msg_info!("Model loaded: {}", path);
    }
    loaded
}

#[derive(Clone, Copy)]
struct ModelFileLoad<'a> {
    model_entity: Entity,
    origin: ModelLoadOrigin,
    record: LoadRecord,
    path: &'a str,
}

/// A load that fails gives the model nothing: a reload takes back the contents it replaced, a model
/// the user added leaves, and what the scope recorded so far is taken back with it.
unsafe fn load_model_file(
    load: ModelFileLoad,
    imported_file: ImportedFile,
    gpu: &mut GpuSceneContext,
    swapchain: &RRSwapchain,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<()> {
    let loaded = replace_model_contents(load, imported_file, gpu, swapchain, world, assets);
    let Err(load_error) = loaded else {
        return Ok(());
    };

    if load.record != LoadRecord::Reload {
        fail_model_load(world, load.model_entity, load.origin);
    }
    if load.record != LoadRecord::Unrecorded {
        report_failed_cleanup(
            "taking back the edit scope",
            roll_back_edit_scope(&mut SceneEdit::new(world, assets, gpu.graphics)),
        );
    }
    report_failed_cleanup(
        "rebuilding the acceleration structures",
        rebuild_scene_acceleration(gpu, world, assets),
    );
    Err(load_error)
}

/// Every step of the cleanup after a failed load runs, and the error the caller gets is the load's own.
fn report_failed_cleanup(step: &str, outcome: Result<()>) {
    if let Err(error) = outcome {
        log_error!("After a failed model load, {} failed: {:#}", step, error);
    }
}

/// The contents of the file stand where the contents of the last load stood. A load that fails releases
/// only what it attached: until the former contents are in the edit scope, the model keeps them.
unsafe fn replace_model_contents(
    load: ModelFileLoad,
    imported_file: ImportedFile,
    gpu: &mut GpuSceneContext,
    swapchain: &RRSwapchain,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<()> {
    take_former_contents_into_edit_scope(load, gpu, world, assets)?;

    let attached = attach_file_contents(load, imported_file, gpu, swapchain, world, assets);
    if attached.is_err() {
        report_failed_cleanup(
            "releasing the loaded contents",
            release_model_contents(load.model_entity, gpu, world, assets),
        );
    }
    attached
}

unsafe fn take_former_contents_into_edit_scope(
    load: ModelFileLoad,
    gpu: &mut GpuSceneContext,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<()> {
    let model_entity = load.model_entity;

    match load.record {
        LoadRecord::Addition => world.adopt_into_edit_scope(model_entity),
        LoadRecord::Reload => {
            request_played_model_clip(world, model_entity);
            request_played_clip_schedule(world, model_entity);
            release_onion_skin(gpu)?;
            detach_replaced_contents(
                &mut SceneEdit::new(world, assets, gpu.graphics),
                model_entity,
            );
        }
        LoadRecord::Unrecorded => {}
    }
    Ok(())
}

/// The contents of the file join the model entity and the acceleration structures.
unsafe fn attach_file_contents(
    load: ModelFileLoad,
    imported_file: ImportedFile,
    gpu: &mut GpuSceneContext,
    swapchain: &RRSwapchain,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<()> {
    restart_batch_playback(world);

    attach_loaded_model(
        load.model_entity,
        imported_file,
        load.path,
        gpu,
        swapchain,
        world,
        assets,
    )?;
    rebuild_scene_acceleration(gpu, world, assets)
}

/// The scene takes back what the open edit scope wrote, and the acceleration structures follow it.
#[cfg(feature = "auto-rig")]
unsafe fn take_back_failed_load(
    gpu: &mut GpuSceneContext,
    world: &mut World,
    assets: &mut AssetStorage,
) {
    report_failed_cleanup(
        "taking back the edit scope",
        roll_back_edit_scope(&mut SceneEdit::new(world, assets, gpu.graphics)),
    );
    report_failed_cleanup(
        "rebuilding the acceleration structures",
        rebuild_scene_acceleration(gpu, world, assets),
    );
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
/// one edit: the models it replaces leave the scene, then the generated model joins it. A generated model
/// that does not load leaves the scene as it found it.
#[cfg(feature = "auto-rig")]
pub unsafe fn load_generated_mesh(
    glb_data: &[u8],
    replaced_model: Option<Entity>,
    gpu: &mut GpuSceneContext,
    swapchain: &RRSwapchain,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<Entity> {
    use super::source::has_model_glb;
    use crate::ecs::component::GeneratedGlb;
    use crate::ecs::systems::apply_entity_tree_removal;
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
    apply_entity_tree_removal(
        &mut SceneEdit::new(world, assets, gpu.graphics),
        &replaced_entities,
    );

    let generated = attach_generated_model(
        glb_data,
        &load_result,
        replaced_placement,
        gpu,
        swapchain,
        world,
        assets,
    );
    if generated.is_err() {
        take_back_failed_load(gpu, world, assets);
    }

    generated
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
            report_failed_cleanup(
                "releasing the generated contents",
                release_model_contents(model_entity, gpu, world, assets),
            );
            world.despawn(model_entity);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resource::{ClipLibrary, EditHistory, HistoryCommand, TimelineState};
    use crate::ecs::systems::edit_history_systems::test_support::apply_history;
    use crate::ecs::systems::{clip_library_register_and_activate, run_edit_scope};
    use thyllore_anim_core::editable::{EditableAnimationClip, SourceClipId};

    fn register_clip(world: &World, assets: &mut AssetStorage, name: &str) -> SourceClipId {
        clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            assets,
            name,
            EditableAnimationClip::new(0),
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

        let model_entity = world.entity().with_name("added model").build();

        run_edit_scope(&mut world, ADDITION_DESCRIPTION, |world| {
            world.adopt_into_edit_scope(model_entity);
            let clip_of_added_model = register_clip(world, &mut assets, "brought by the model");
            world
                .resource_mut::<ClipLibrary>()
                .adopt_clip_of_model(clip_of_added_model, model_entity);
            world.resource_mut::<TimelineState>().current_clip_id = Some(clip_of_added_model);
        });
        let clip_shown_after = world.resource::<TimelineState>().current_clip_id;

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        assert!(!world.is_alive(model_entity));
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
