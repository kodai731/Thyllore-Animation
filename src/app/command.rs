use crate::app::{features::export_actions, App};
use crate::ecs::resource::{
    AssetEditCommand, ClipLibrary, CommandQueue, EditHistory, EntityRemovalCommand, HistoryCommand,
    ModelScaleEdit, OutputCommand, SceneLoadCommand,
};
use crate::ecs::systems::model_load_systems::destroy_detached_entities;
#[cfg(feature = "auto-rig")]
use crate::ecs::systems::model_load_systems::load_generated_mesh;
use crate::ecs::systems::model_load_systems::{
    confirm_model_load_request, describe_model_load, load_scene_model,
};
#[cfg(feature = "auto-rig")]
use crate::ecs::systems::phases::event_dispatch::ml::auto_rig::AutoRigEvent;
use crate::ecs::systems::{
    apply_entity_tree_removal, apply_history_command, close_edit_scope,
    generate_and_apply_chain_bones, limit_history_memory, note_edit, open_edit_scope, MeshMasks,
    RecordedModelScale,
};
use crate::ecs::world::World;
use crate::ecs::{AccelerationDebt, AccelerationState, SceneEdit};
use thyllore_history_core::EditLabel;

pub(crate) unsafe fn apply_queued_commands(app: &mut App) {
    limit_history_memory(
        &app.data.ecs_world,
        app.rrdevice.query_device_local_memory_budget(&app.instance),
    );
    destroy_released_detached_entities(app);

    apply_entity_removal_commands(app, take_queued_commands::<EntityRemovalCommand>(app));

    for command in take_queued_commands::<SceneLoadCommand>(app) {
        let edit_label = describe_scene_load(&app.data.ecs_world, &command);
        open_edit_scope(&mut app.data.ecs_world);
        apply_scene_load_command(app, command);
        close_edit_scope(&mut app.data.ecs_world, edit_label);
    }

    for command in take_queued_commands::<AssetEditCommand>(app) {
        let edit_label = command.edit_label();
        open_edit_scope(&mut app.data.ecs_world);
        apply_asset_edit_command(app, command);
        close_edit_scope(&mut app.data.ecs_world, edit_label);
    }

    apply_history_commands(app, take_queued_commands::<HistoryCommand>(app));
    destroy_released_detached_entities(app);

    rewrite_stale_hidden_masks(app);
    bring_scene_gpu_state_up_to_date(app);

    for command in take_queued_commands::<OutputCommand>(app) {
        apply_output_command(app, command);
    }
}

/// The vertex buffers follow the rest geometry the commands of the frame rewrote, and a GPU primitive
/// one of them spawned gets its instance in the acceleration structures.
unsafe fn bring_scene_gpu_state_up_to_date(app: &mut App) {
    let acceleration = if app.data.raytracing.has_valid_tlas() {
        crate::ecs::systems::gpu_primitive_acceleration_state(&app.data.ecs_world)
    } else {
        AccelerationState::Current
    };

    if let Err(e) = finish_scene_gpu_work(app, acceleration) {
        msg_error!(
            "Failed to bring the device up to date with the scene: {:?}",
            e
        );
    }
}

/// The index buffers follow the avatar setups as the commands of the frame left them.
unsafe fn rewrite_stale_hidden_masks(app: &mut App) {
    let withdrawn_refusals = crate::ecs::systems::find_withdrawn_mask_refusals(
        &app.data.ecs_world,
        &app.data.ecs_assets,
        &app.data.graphics_resources,
    );
    for mesh_index in withdrawn_refusals {
        app.data.graphics_resources.meshes[mesh_index].refused_hidden_triangles = None;
    }

    let stale_masks = crate::ecs::systems::find_stale_hidden_masks(
        &app.data.ecs_world,
        &app.data.ecs_assets,
        &app.data.graphics_resources,
    );
    if stale_masks.is_empty() {
        return;
    }

    if let Err(e) = hide_triangles_of_meshes(app, stale_masks) {
        msg_error!("Failed to apply hidden triangles: {:?}", e);
    }
}

/// Orders the index buffer of each mesh so that its hidden triangles are past the drawn range. A mesh
/// keeps the mask the device refused, so the same mask is not asked of it again.
unsafe fn hide_triangles_of_meshes(app: &mut App, masks: MeshMasks) -> anyhow::Result<()> {
    use thyllore_avatar_core::cloth_setup::order_visible_triangles_first;

    if let Err(e) = app.rrdevice.wait_idle() {
        for (mesh_index, hidden) in masks {
            app.data.graphics_resources.meshes[mesh_index].refused_hidden_triangles = Some(hidden);
        }
        return Err(e);
    }
    let pool = app
        .resource::<thyllore_vulkan_core::core::CommandState>()
        .pool
        .clone();

    let mut first_refusal = Ok(());
    for (mesh_index, hidden) in masks {
        let mesh = &mut app.data.graphics_resources.meshes[mesh_index];
        let (ordered, visible_count) =
            order_visible_triangles_first(&mesh.vertex_data.indices, &hidden);
        let overwritten = mesh.index_buffer.overwrite(
            &app.instance,
            &app.rrdevice,
            &pool,
            &ordered,
            visible_count,
        );

        match overwritten {
            Ok(()) => {
                mesh.hidden_triangles = hidden;
                mesh.refused_hidden_triangles = None;
                app.data.acceleration = app
                    .data
                    .acceleration
                    .asked_for(AccelerationState::MeshesRewritten);
            }
            Err(e) => {
                mesh.refused_hidden_triangles = Some(hidden);
                first_refusal = first_refusal.and(Err(e));
            }
        }
    }
    first_refusal
}

unsafe fn apply_entity_removal_commands(app: &mut App, commands: Vec<EntityRemovalCommand>) {
    if commands.is_empty() {
        return;
    }

    let acceleration = {
        let mut scene = SceneEdit::new(
            &mut app.data.ecs_world,
            &mut app.data.ecs_assets,
            &mut app.data.graphics_resources,
        );
        for EntityRemovalCommand::DeleteEntities { roots } in commands {
            open_edit_scope(scene.world);
            apply_entity_tree_removal(&mut scene, &roots);
            close_edit_scope(scene.world, "Delete entities");
        }
        scene.acceleration
    };

    if let Err(e) = finish_scene_gpu_work(app, acceleration) {
        msg_error!("Failed to rebuild the scene after a removal: {:?}", e);
    }
}

/// What left the history for good kept meshes alive on the device; they are destroyed once it is idle.
unsafe fn destroy_released_detached_entities(app: &mut App) {
    if !app
        .data
        .ecs_world
        .resource::<EditHistory>()
        .has_released_detached()
    {
        return;
    }
    if let Err(e) = app.rrdevice.wait_idle() {
        log_error!(
            "Device did not become idle, released meshes are kept: {:?}",
            e
        );
        return;
    }

    let released = app
        .data
        .ecs_world
        .resource_mut::<EditHistory>()
        .take_released_detached();
    for detached in released {
        destroy_detached_entities(&mut app.data.graphics_resources, &app.rrdevice, detached);
    }
}

fn take_queued_commands<C: 'static>(app: &App) -> Vec<C> {
    app.data.ecs_world.resource_mut::<CommandQueue<C>>().take()
}

fn describe_scene_load(world: &World, command: &SceneLoadCommand) -> &'static str {
    match command {
        SceneLoadCommand::LoadModel { entity } => describe_model_load(world, *entity),
        #[cfg(feature = "auto-rig")]
        SceneLoadCommand::LoadModelFromMemory { .. } => "Add generated model",
        SceneLoadCommand::SpawnDebugPrimitive { .. } => "Add to scene",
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
        AssetEditCommand::ApplyModelScale { edit } => {
            if let Err(e) = apply_model_scale_command(app, edit) {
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
        AssetEditCommand::GenerateChainBones { request } => {
            if let Err(e) = generate_and_apply_chain_bones(
                &mut app.data.ecs_world,
                &mut app.data.ecs_assets,
                &mut app.data.graphics_resources,
                &request,
            ) {
                msg_error!("Failed to generate chain bones: {:?}", e);
            }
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
            use crate::ecs::systems::clip_library_save_as_user_file;

            let mut clip_library = app.data.ecs_world.resource_mut::<ClipLibrary>();

            match clip_library_save_as_user_file(&mut clip_library, source_id, &path) {
                Ok(()) => msg_info!("Saved clip to {:?}", path),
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
                export_actions::export_clip_fbx(app, source_id, &path)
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
        OutputCommand::ExportModelFbx { path } => export_actions::export_model_fbx(app, &path),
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

/// Undo and redo see every edit of the frame; the GPU work their entries noted follows once.
unsafe fn apply_history_commands(app: &mut App, commands: Vec<HistoryCommand>) {
    if commands.is_empty() {
        return;
    }

    let acceleration = {
        let mut scene = SceneEdit::new(
            &mut app.data.ecs_world,
            &mut app.data.ecs_assets,
            &mut app.data.graphics_resources,
        );
        for command in commands {
            apply_history_command(&mut scene, command);
        }
        scene.acceleration
    };

    if let Err(e) = finish_scene_gpu_work(app, acceleration) {
        msg_error!("Failed to rebuild the scene after an undo or redo: {:?}", e);
    }
}

/// Uploads the vertices of the meshes whose rest geometry was rewritten and rebuilds the acceleration
/// structures once. What the device refuses is asked of it again only once the scene changes.
unsafe fn finish_scene_gpu_work(
    app: &mut App,
    acceleration: AccelerationState,
) -> anyhow::Result<()> {
    let acceleration_after_upload = if app.data.graphics_resources.owes_vertex_upload() {
        AccelerationState::MeshesRewritten
    } else {
        AccelerationState::Current
    };
    app.data.acceleration = app
        .data
        .acceleration
        .asked_for(acceleration)
        .asked_for(acceleration_after_upload);
    let Some(owed) = app.data.acceleration.owed() else {
        return Ok(());
    };

    let (uploaded, rebuilt) = upload_vertices_and_rebuild_acceleration(app, owed);
    app.data.acceleration = match rebuilt {
        Ok(()) => AccelerationDebt::Settled,
        Err(_) => app.data.acceleration.refused_by_device(),
    };

    rebuilt.and(uploaded)
}

/// The outcome of the vertex upload and of the rebuild, which runs whether or not the upload succeeded.
unsafe fn upload_vertices_and_rebuild_acceleration(
    app: &mut App,
    owed: AccelerationState,
) -> (anyhow::Result<()>, anyhow::Result<()>) {
    if let Err(e) = app.rrdevice.wait_idle() {
        return (Ok(()), Err(e));
    }
    if owed == AccelerationState::Stale {
        if let Some(mut onion_skin) = app.data.onion_skin_gpu.take() {
            onion_skin.destroy(&app.rrdevice);
        }
    }

    let pool = app
        .resource::<thyllore_vulkan_core::core::CommandState>()
        .pool
        .clone();
    let uploaded =
        app.data
            .graphics_resources
            .upload_stale_mesh_vertices(&app.instance, &app.rrdevice, &pool);

    let (mut gpu, world, assets) = app.data.scene_parts(&app.instance, &app.rrdevice, &pool);
    let rebuilt = crate::ecs::systems::rebuild_scene_acceleration(&mut gpu, world, assets);

    (uploaded, rebuilt)
}

unsafe fn apply_model_scale_command(app: &mut App, edit: ModelScaleEdit) -> anyhow::Result<()> {
    let entity_scale_before = crate::ecs::systems::apply_model_scale(
        &mut app.data.ecs_world,
        &mut app.data.ecs_assets,
        &mut app.data.graphics_resources,
        &edit,
    )?;
    note_edit(
        &app.data.ecs_world,
        RecordedModelScale::new(&edit, entity_scale_before, "Apply model scale"),
    );

    finish_scene_gpu_work(app, AccelerationState::Current)?;

    msg_info!("Applied model scale {}", edit.factor);
    Ok(())
}
