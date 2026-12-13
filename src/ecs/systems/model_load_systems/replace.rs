use std::path::Path;

use anyhow::{anyhow, Result};

use super::length_scale::bake_held_length_scale;
use super::{clips, entities, gpu};
use crate::asset::AssetStorage;
use crate::ecs::component::{ImportedFbx, ImportedModel};
use crate::ecs::systems::rebuild_scene_acceleration;
use crate::ecs::systems::resolve_requested_clip_schedule;
use crate::ecs::systems::vrm_humanoid_to_mapping;
use crate::ecs::world::{Entity, World};
use crate::ecs::GpuSceneContext;
use crate::hooks::model_load::{run_model_load_hooks, LoadedModel};
use thyllore_file_format_core::fbx::FbxModel;
use thyllore_importer_core::ModelLoadResult;
use thyllore_vulkan_core::core::RRSwapchain;
use thyllore_vulkan_core::resource::NodeData;

/// Adds meshes that have no file of their own to the scene, under a new parent entity.
pub(crate) unsafe fn append_model_to_scene(
    load_result: &ModelLoadResult,
    part_name: &str,
    gpu: &mut GpuSceneContext,
    swapchain: &RRSwapchain,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<Entity> {
    let mesh_indices = gpu::upload_model_meshes(
        load_result,
        part_name,
        gpu.instance,
        gpu.device,
        gpu.command_pool,
        swapchain,
        gpu.graphics,
    )?;

    let parent_entity = entities::spawn_model_part_entity(part_name, world);
    entities::spawn_mesh_entities(
        &entities::mesh_entity_names(part_name, &load_result.meshes),
        gpu.graphics,
        world,
        assets,
        parent_entity,
        &mesh_indices,
    );
    rebuild_scene_acceleration(gpu, world, assets)?;

    log!(
        "Additively loaded '{}': {} meshes, total entities={}",
        part_name,
        load_result.meshes.len(),
        world.entity_count()
    );

    Ok(parent_entity)
}

pub(super) unsafe fn read_model_file(path: &str) -> Result<(ModelLoadResult, Option<FbxModel>)> {
    let path_lower = path.to_lowercase();

    if path_lower.ends_with(".fbx") {
        let (result, fbx_model) =
            thyllore_importer_core::fbx::load_fbx_to_graphics_resources(path)?;
        Ok((ModelLoadResult::from_fbx(result), Some(fbx_model)))
    } else if super::source::is_gltf_file(path) {
        let result = thyllore_importer_core::gltf::load_gltf_file(path)?;
        Ok((ModelLoadResult::from_gltf(result), None))
    } else {
        Err(anyhow!(
            "Unsupported file format. Only FBX and glTF/GLB are supported."
        ))
    }
}

/// The importer's output for one model file; the FBX scene is kept only for FBX files.
pub(super) struct ImportedFile<'a> {
    pub(super) load_result: &'a ModelLoadResult,
    pub(super) fbx_model: Option<FbxModel>,
}

/// Uploads the file's meshes and makes `model_entity` their parent, with the file's skeletons and clips.
pub(super) unsafe fn attach_loaded_model(
    model_entity: Entity,
    imported_file: ImportedFile,
    model_file: &str,
    gpu: &mut GpuSceneContext,
    swapchain: &RRSwapchain,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<()> {
    let load_result = imported_file.load_result;
    let mesh_indices = gpu::upload_model_meshes(
        load_result,
        model_file,
        gpu.instance,
        gpu.device,
        gpu.command_pool,
        swapchain,
        gpu.graphics,
    )?;

    clips::register_imported_skeletons(load_result, assets);
    let first_clip_id = clips::register_loaded_clips(
        world,
        assets,
        model_entity,
        Path::new(model_file),
        load_result,
    );
    resolve_requested_clip_schedule(world, model_entity);

    attach_imported_data(model_entity, imported_file, &mesh_indices, world);
    entities::attach_model_entities(
        model_entity,
        first_clip_id,
        &mesh_indices,
        gpu.graphics,
        world,
        assets,
        load_result,
    );
    run_model_load_hooks(
        world,
        assets,
        &LoadedModel {
            entity: model_entity,
            load_result,
        },
    );

    bake_held_length_scale(model_entity, gpu, world, assets)
}

fn attach_imported_data(
    model_entity: Entity,
    imported_file: ImportedFile,
    mesh_indices: &[usize],
    world: &mut World,
) {
    let load_result = imported_file.load_result;
    let nodes = load_result
        .nodes
        .iter()
        .map(|node| NodeData {
            index: node.index,
            name: node.name.clone(),
            parent_index: node.parent_index,
            local_transform: node.local_transform,
        })
        .collect();

    world.insert_component(
        model_entity,
        ImportedModel {
            nodes,
            skeleton_ids: load_result
                .skeletons
                .iter()
                .map(|skeleton| skeleton.id)
                .collect(),
            has_skinned_meshes: load_result.has_skinned_meshes,
            imported_humanoid: load_result
                .vrm_humanoid
                .as_ref()
                .and_then(vrm_humanoid_to_mapping),
        },
    );
    if let Some(fbx_model) = imported_file.fbx_model {
        world.insert_component(
            model_entity,
            ImportedFbx::new(fbx_model, mesh_indices.to_vec()),
        );
    }
}
