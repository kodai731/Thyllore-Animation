use anyhow::{ensure, Result};

use super::clip_request::request_played_model_clip;
use super::clips::restart_batch_playback;
use super::release::release_model_contents;
use super::reload::{begin_model_reload, ModelReload};
use super::replace::{attach_loaded_model, read_model_file, ImportedFile};
use super::source::{begin_model_load, fail_model_load, resolve_model_file, ModelLoadOrigin};
use crate::asset::AssetStorage;
use crate::ecs::systems::rebuild_scene_acceleration;
use crate::ecs::systems::request_played_clip_schedule;
use crate::ecs::world::{Entity, World};
use crate::ecs::GpuSceneContext;
use thyllore_file_format_core::fbx::FbxModel;
use thyllore_importer_core::ModelLoadResult;
use thyllore_vulkan_core::core::RRSwapchain;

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
    let attached = attach_loaded_model(
        model_entity,
        imported_file,
        path,
        gpu,
        swapchain,
        world,
        assets,
    );
    match (&attached, reload) {
        (Ok(()), Some(reload)) => reload.record(world),
        (Ok(()), None) => {}
        (Err(_), reload) => {
            let failed_load = FailedLoad {
                model_entity,
                load_origin,
                reload,
            };
            undo_failed_load(failed_load, gpu, world, assets)?;
        }
    }
    let rebuilt = rebuild_scene_acceleration(gpu, world, assets);

    let loaded = attached.and(rebuilt);
    if loaded.is_ok() {
        msg_info!("Model loaded: {}", path);
    }
    loaded
}

struct FailedLoad {
    model_entity: Entity,
    load_origin: ModelLoadOrigin,
    reload: Option<ModelReload>,
}

/// What the load attached before it failed leaves; a reload gives the model the contents it replaced back.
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
            Ok(())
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

/// Puts an in-memory GLB where `replaced_model` stands, in place of it and of the generated models.
#[cfg(feature = "auto-rig")]
pub unsafe fn load_generated_mesh(
    glb_data: &[u8],
    replaced_model: Option<Entity>,
    gpu: &mut GpuSceneContext,
    swapchain: &RRSwapchain,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<Entity> {
    use super::entities::{spawn_model_root_entity, GENERATED_MODEL_NAME};
    use super::release::release_entity_contents;
    use super::source::has_model_glb;
    use crate::ecs::component::GeneratedGlb;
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
    replaced_entities.sort_unstable();
    replaced_entities.dedup();
    for replaced_entity in replaced_entities {
        release_entity_contents(replaced_entity, gpu, world, assets)?;
        world.despawn(replaced_entity);
    }

    let model_entity = spawn_model_root_entity(GENERATED_MODEL_NAME, replaced_placement, world);
    let attached = attach_loaded_model(
        model_entity,
        ImportedFile {
            load_result: &load_result,
            fbx_model: None,
        },
        GENERATED_MODEL_NAME,
        gpu,
        swapchain,
        world,
        assets,
    );
    match attached {
        Ok(()) => world.insert_component(
            model_entity,
            GeneratedGlb {
                bytes: glb_data.to_vec(),
            },
        ),
        Err(_) => {
            release_model_contents(model_entity, gpu, world, assets)?;
            world.despawn(model_entity);
        }
    }
    let rebuilt = rebuild_scene_acceleration(gpu, world, assets);

    attached.and(rebuilt).map(|()| model_entity)
}
