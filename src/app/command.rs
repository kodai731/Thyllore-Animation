use crate::app::{features::export_actions, App};
use crate::ecs::resource::{
    AssetEditCommand, ClipLibrary, CommandQueue, EntityRemovalCommand, ModelScaleEdit,
    OutputCommand, ScaleHistory, SceneLoadCommand,
};
use crate::ecs::systems::generate_and_apply_chain_bones;
#[cfg(feature = "auto-rig")]
use crate::ecs::systems::model_load_systems::load_generated_mesh;
use crate::ecs::systems::model_load_systems::{confirm_model_load_request, load_scene_model};
#[cfg(feature = "auto-rig")]
use crate::ecs::systems::phases::event_dispatch::ml::auto_rig::AutoRigEvent;

pub(crate) unsafe fn apply_queued_commands(app: &mut App) {
    for command in take_queued_commands::<EntityRemovalCommand>(app) {
        apply_entity_removal_command(app, command);
    }

    for command in take_queued_commands::<SceneLoadCommand>(app) {
        apply_scene_load_command(app, command);
    }

    for command in take_queued_commands::<AssetEditCommand>(app) {
        apply_asset_edit_command(app, command);
    }

    for command in take_queued_commands::<OutputCommand>(app) {
        apply_output_command(app, command);
    }
}

fn take_queued_commands<C: 'static>(app: &App) -> Vec<C> {
    app.data.ecs_world.resource_mut::<CommandQueue<C>>().take()
}

unsafe fn apply_entity_removal_command(app: &mut App, command: EntityRemovalCommand) {
    match command {
        EntityRemovalCommand::DeleteEntities { entities } => {
            if let Err(e) = app.delete_entities(&entities) {
                log_error!("Failed to delete entities: {:?}", e);
            }
        }
    }
}

unsafe fn apply_scene_load_command(app: &mut App, command: SceneLoadCommand) {
    match command {
        SceneLoadCommand::LoadModel { entity } => {
            if !confirm_model_load_request(&app.data.ecs_world, entity) {
                return;
            }

            let loaded = app.rebuild_scene(|gpu, swapchain, world, assets| {
                load_scene_model(entity, gpu, swapchain, world, assets)
            });
            if let Err(e) = loaded {
                msg_error!("Failed to load model: {:?}", e);
            }
        }

        #[cfg(feature = "auto-rig")]
        SceneLoadCommand::LoadModelFromMemory {
            glb_data,
            source,
            replaced_model,
        } => {
            let loaded = app.rebuild_scene(|gpu, swapchain, world, assets| {
                load_generated_mesh(&glb_data, replaced_model, gpu, swapchain, world, assets)
            });
            match loaded {
                Ok(entity) => {
                    msg_info!("Generated mesh loaded successfully");
                    log!(
                        "SceneLoadCommand::LoadModelFromMemory: load OK, sending ModelLoadedFromMemory({:?})",
                        source
                    );
                    app.data
                        .ecs_world
                        .send_command(AutoRigEvent::ModelLoadedFromMemory { source, entity });
                }
                Err(e) => {
                    log_error!("Failed to load generated mesh: {}", e);
                    let mut state = app
                        .data
                        .ecs_world
                        .resource_mut::<crate::ecs::resource::TextToMeshState>();
                    state.status = crate::ecs::resource::TextToMeshStatus::Error;
                    state.error_message = Some(format!("Failed to load GLB: {}", e));
                }
            }
        }

        SceneLoadCommand::SpawnDebugPrimitive { kind } => {
            if let Err(e) = app.spawn_debug_primitive(kind) {
                log_error!("Failed to spawn debug primitive: {:?}", e);
            }
        }
    }
}

unsafe fn apply_asset_edit_command(app: &mut App, command: AssetEditCommand) {
    match command {
        AssetEditCommand::LoadClipFromFile { path } => {
            let bone_name_to_id = crate::ecs::systems::engine_bone_name_to_id(
                &app.data.ecs_world,
                &app.data.ecs_assets,
            );

            let mut clip_library = app.data.ecs_world.resource_mut::<ClipLibrary>();
            match crate::ecs::systems::clip_library_load_from_file(
                &mut clip_library,
                &mut app.data.ecs_assets,
                &path,
                bone_name_to_id.as_ref(),
            ) {
                Ok(_) => {}
                Err(e) => msg_error!("Failed to load clip: {:?}", e),
            }
        }

        AssetEditCommand::AddBone {
            skeleton_id,
            parent,
            name,
            local_offset,
        } => {
            if let Err(e) = crate::ecs::systems::add_skeleton_bone(
                &mut app.data.ecs_world,
                &mut app.data.ecs_assets,
                &app.data.graphics_resources,
                skeleton_id,
                parent,
                &name,
                local_offset,
            ) {
                msg_error!("Failed to add bone: {}", e);
            }
        }
        AssetEditCommand::RemoveBones { skeleton_id, bones } => {
            if let Err(e) = crate::ecs::systems::remove_skeleton_bones(
                &mut app.data.ecs_world,
                &mut app.data.ecs_assets,
                &mut app.data.graphics_resources,
                skeleton_id,
                &bones,
            ) {
                msg_error!("Failed to remove bone: {}", e);
            }
        }
        AssetEditCommand::ReparentBones {
            skeleton_id,
            bones,
            parent,
        } => {
            if let Err(e) = crate::ecs::systems::reparent_skeleton_bones(
                &mut app.data.ecs_world,
                &mut app.data.ecs_assets,
                &mut app.data.graphics_resources,
                skeleton_id,
                &bones,
                parent,
            ) {
                msg_error!("Failed to reparent bone: {}", e);
            }
        }
        AssetEditCommand::SetBoneOffset {
            skeleton_id,
            bone,
            local_offset,
        } => {
            if let Err(e) = crate::ecs::systems::set_skeleton_bone_offset(
                &mut app.data.ecs_world,
                &mut app.data.ecs_assets,
                &app.data.graphics_resources,
                skeleton_id,
                bone,
                local_offset,
            ) {
                msg_error!("Failed to move bone: {}", e);
            }
        }
        AssetEditCommand::EditSkeletonByName(edit) => {
            let resolved = crate::ecs::systems::resolve_named_skeleton_edit(
                &app.data.ecs_world,
                &app.data.ecs_assets,
                edit,
            );
            match resolved {
                Ok(command) => apply_asset_edit_command(app, command),
                Err(e) => msg_error!("Skeleton edit failed: {}", e),
            }
        }
        AssetEditCommand::RestoreSkeletonSnapshot {
            snapshot,
            bones_in_snapshot,
        } => {
            crate::ecs::systems::restore_skeleton_snapshot(
                &mut app.data.ecs_world,
                &mut app.data.ecs_assets,
                &mut app.data.graphics_resources,
                *snapshot,
                &bones_in_snapshot,
            );
        }
        AssetEditCommand::ApplyModelScale { edit, history } => {
            if let Err(e) = apply_model_scale_command(app, edit, history) {
                msg_error!("Failed to apply model scale: {:?}", e);
            }
        }
        AssetEditCommand::AssignMaterialTexture { material, path } => {
            crate::ecs::systems::set_material_texture(
                &mut app.data.ecs_world,
                &material,
                Some(&path),
            );
        }
    }
}

unsafe fn apply_output_command(app: &mut App, command: OutputCommand) {
    match command {
        OutputCommand::TakeScreenshot => {
            log!("Taking screenshot...");
            let image_index = app.frame % crate::ecs::MAX_FRAMES_IN_FLIGHT;
            match app.save_screenshot(image_index) {
                Ok(path) => msg_info!("Screenshot saved: {}", path),
                Err(e) => log_error!("Screenshot failed: {:?}", e),
            }
        }

        #[cfg(debug_assertions)]
        OutputCommand::DebugShadowInfo => {
            crate::debugview::log_shadow_debug_info(
                &app.data.ecs_world,
                &app.data.raytracing,
                &app.data.graphics_resources,
            );
        }

        #[cfg(debug_assertions)]
        OutputCommand::DebugBillboardDepth => {
            crate::debugview::collect_and_log_billboard_debug(
                &app.data.ecs_world,
                &app.data.raytracing,
            );
        }

        OutputCommand::DumpDebugInfo => {
            app.dump_debug_info();
        }

        OutputCommand::CaptureNow(capture) => {
            app.capture_now(capture.as_ref());
        }

        OutputCommand::DumpAnimationDebug => {
            if let Err(e) = crate::ecs::systems::animation_debug_dump::dump_animation_debug(
                &app.data.ecs_world,
                &app.data.ecs_assets,
            ) {
                log_warn!("Animation debug dump failed: {:?}", e);
            }
        }

        OutputCommand::SaveClipToFile { source_id, path } => {
            use crate::ecs::systems::{
                clip_library_save_to_file, clip_library_update_save_metadata,
            };

            let new_name = export_actions::extract_clip_name_from_path(&path);
            let mut clip_library = app.data.ecs_world.resource_mut::<ClipLibrary>();
            clip_library_update_save_metadata(
                &mut clip_library,
                source_id,
                new_name.clone(),
                &path,
            );

            match clip_library_save_to_file(&clip_library, source_id, &path) {
                Ok(()) => msg_info!("Saved clip '{}' to {:?}", new_name, path),
                Err(e) => msg_error!("Failed to save clip: {:?}", e),
            }
        }

        OutputCommand::SaveSpringBoneBake { baked_id, path } => {
            use crate::ecs::systems::clip_library_save_to_file;

            let clip_library = app.data.ecs_world.resource::<ClipLibrary>();
            match clip_library_save_to_file(&clip_library, baked_id, &path) {
                Ok(()) => msg_info!("Saved spring bone bake to {:?}", path),
                Err(e) => msg_error!("Failed to save spring bone bake: {:?}", e),
            }
        }

        OutputCommand::ExportClipFbx { source_id, path } => {
            if can_export_clip_with_edited_model(app, source_id) {
                if let Some(baked_factor) = bake_entity_scale_for_export(app) {
                    export_actions::export_clip_fbx(app, source_id, &path, baked_factor)
                }
            }
        }

        OutputCommand::ExportClipGltf { source_id, path } => {
            if can_export_clip_with_edited_model(app, source_id) {
                export_actions::export_clip_gltf(app, source_id, &path)
            }
        }

        OutputCommand::ExportClipGltfAnimationOnly { source_id, path } => {
            if can_export_clip_with_edited_model(app, source_id) {
                export_actions::export_clip_gltf_animation_only(app, source_id, &path)
            }
        }

        OutputCommand::ExportModelGltf { path } => export_actions::export_model_gltf(app, &path),
        OutputCommand::ExportModelFbx { path } => {
            if bake_entity_scale_for_export(app).is_some() {
                export_actions::export_model_fbx(app, &path)
            }
        }

        OutputCommand::GenerateChainBones { request } => {
            if let Err(e) = generate_and_apply_chain_bones(
                &mut app.data.ecs_world,
                &mut app.data.ecs_assets,
                &mut app.data.graphics_resources,
                &request,
            ) {
                msg_error!("Failed to generate chain bones: {:?}", e);
            }
        }

        OutputCommand::ApplyHiddenTriangles { meshes } => {
            if let Err(e) = apply_hidden_triangles(app, meshes) {
                msg_error!("Failed to apply hidden triangles: {:?}", e);
            }
        }
    }
}

fn can_export_clip_with_edited_model(app: &App, source_id: u64) -> bool {
    let is_exportable =
        crate::ecs::systems::is_clip_exportable_with_edited_model(&app.data.ecs_world, source_id);
    if !is_exportable {
        msg_error!(
            "Clip export failed: clip {} belongs to another model; select the model whose clip to export",
            source_id
        );
    }

    is_exportable
}

/// An FBX carries no entity transform, so the edited model's entity scale is baked first; None stops the export.
unsafe fn bake_entity_scale_for_export(app: &mut App) -> Option<f32> {
    let edit = match crate::ecs::systems::pending_export_scale(&app.data.ecs_world) {
        Ok(Some(edit)) => edit,
        Ok(None) => return Some(export_actions::UNBAKED_EXPORT_FACTOR),
        Err(e) => {
            msg_error!("FBX export failed: {}", e);
            return None;
        }
    };

    let baked_factor = edit.factor;
    match apply_model_scale_command(app, edit, ScaleHistory::Record) {
        Ok(()) => Some(baked_factor),
        Err(e) => {
            msg_error!("FBX export failed: could not bake entity scale: {:?}", e);
            None
        }
    }
}

unsafe fn apply_model_scale_command(
    app: &mut App,
    edit: ModelScaleEdit,
    history: ScaleHistory,
) -> anyhow::Result<()> {
    app.rrdevice.wait_idle()?;
    let pool = app
        .resource::<thyllore_vulkan_core::core::CommandState>()
        .pool
        .clone();

    let entity_scale_before = crate::ecs::systems::apply_model_scale(
        &mut app.data.ecs_world,
        &mut app.data.ecs_assets,
        &mut app.data.graphics_resources,
        &edit,
    )?;

    let scaled_mesh_indices = crate::ecs::systems::model_load_systems::model_mesh_indices(
        &app.data.ecs_world,
        &app.data.ecs_assets,
        edit.model,
    );
    for mesh_index in scaled_mesh_indices {
        app.data.graphics_resources.upload_mesh_vertices(
            &app.instance,
            &app.rrdevice,
            &pool,
            mesh_index,
        )?;
    }
    let (mut gpu, world, assets) = app.data.scene_parts(&app.instance, &app.rrdevice, &pool);
    crate::ecs::systems::rebuild_scene_acceleration(&mut gpu, world, assets)?;

    msg_info!("Applied model scale {}", edit.factor);
    match history {
        ScaleHistory::Record => app
            .data
            .ecs_world
            .resource_mut::<crate::ecs::resource::EditHistory>()
            .push_model_scale(edit, entity_scale_before, "Apply model scale"),
        ScaleHistory::Replay => {}
        ScaleHistory::Revert { entity_scale } => crate::ecs::systems::set_model_entity_scale(
            &mut app.data.ecs_world,
            edit.model,
            entity_scale,
        ),
    }
    Ok(())
}

unsafe fn apply_hidden_triangles(
    app: &mut App,
    meshes: Vec<(usize, Vec<u32>)>,
) -> anyhow::Result<()> {
    use thyllore_avatar_core::cloth_setup::order_visible_triangles_first;

    app.rrdevice.wait_idle()?;
    let pool = app
        .resource::<thyllore_vulkan_core::core::CommandState>()
        .pool
        .clone();

    let mut total_hidden = 0u32;
    for (mesh_index, hidden) in &meshes {
        let mesh = &mut app.data.graphics_resources.meshes[*mesh_index];
        let (ordered, visible_count) =
            order_visible_triangles_first(&mesh.vertex_data.indices, hidden);
        total_hidden += hidden.len() as u32;
        mesh.index_buffer.overwrite(
            &app.instance,
            &app.rrdevice,
            &pool,
            &ordered,
            visible_count,
        )?;
    }

    let (mut gpu, world, assets) = app.data.scene_parts(&app.instance, &app.rrdevice, &pool);
    crate::ecs::systems::rebuild_scene_acceleration(&mut gpu, world, assets)?;

    msg_info!(
        "Applied hidden triangles to {} meshes ({} triangles hidden)",
        meshes.len(),
        total_hidden
    );
    Ok(())
}
