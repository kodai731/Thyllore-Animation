use std::path::Path;

use thyllore_avatar_core::humanoid::humanoid_mapping_path;

use crate::app::App;
use crate::ecs::component::ImportedFbx;
use crate::ecs::resource::{ClipLibrary, TimelineState};
use crate::ecs::systems::model_load_systems::{
    find_active_model_component, read_active_gltf_model,
};
use crate::ecs::systems::{
    bake_to_bone_clip, exported_length_factor, find_active_model_rig, find_active_skeleton,
    scale_fbx_export_copy, vrm_humanoid_bones, FbxExportCopy,
};
use thyllore_anim_core::editable::EditableAnimationClip;
use thyllore_anim_core::Skeleton;

pub(crate) fn export_clip_fbx(app: &App, source_id: u64, path: &Path) {
    let Some((bone_clip, skeleton)) = clip_with_skeleton(app, source_id) else {
        return;
    };

    match write_edited_model_fbx(app, skeleton, Some(bone_clip), path) {
        Ok(()) => {
            msg_info!("FBX exported: {:?}", path);
            copy_humanoid_sidecar(app, path);
        }
        Err(e) => msg_error!("FBX export failed: {:#}", e),
    }
}

/// An FBX carries no entity transform, so the file takes the entity scale in its lengths; the scene is only read.
fn write_edited_model_fbx(
    app: &App,
    skeleton: Skeleton,
    bone_clip: Option<EditableAnimationClip>,
    path: &Path,
) -> anyhow::Result<()> {
    let world = &app.data.ecs_world;
    let length_factor = exported_length_factor(world)?;
    let mut copy = FbxExportCopy {
        fbx_model: find_active_model_component::<ImportedFbx>(world)
            .map(|imported_fbx| imported_fbx.fbx_model.clone()),
        skeleton,
        bone_clip,
    };
    scale_fbx_export_copy(&mut copy, length_factor);

    match (&copy.fbx_model, &copy.bone_clip) {
        (Some(fbx_model), bone_clip) => thyllore_exporter_core::fbx::export_full_fbx(
            fbx_model,
            bone_clip.as_ref(),
            &copy.skeleton,
            path,
        ),
        (None, Some(bone_clip)) => thyllore_exporter_core::fbx::export_animation_fbx(
            bone_clip,
            &copy.skeleton,
            path,
            false,
            thyllore_file_format_core::fbx::FbxAxesInfo::default(),
            24.0,
        ),
        (None, None) => anyhow::bail!("the loaded model did not come from an FBX file"),
    }
}

fn copy_humanoid_sidecar(app: &App, output_path: &Path) {
    let Some(model_path) = crate::ecs::systems::find_model_path(&app.data.ecs_world) else {
        return;
    };
    let sidecar_path = humanoid_mapping_path(Path::new(&model_path));
    if !sidecar_path.exists() {
        return;
    }

    let output_sidecar_path = humanoid_mapping_path(output_path);
    if let Err(e) = std::fs::copy(&sidecar_path, &output_sidecar_path) {
        msg_warn!(
            "Humanoid sidecar copy to {:?} failed: {:?}",
            output_sidecar_path,
            e
        );
    }
}

fn current_vrm_humanoid_bones(app: &App) -> Vec<(String, usize)> {
    find_active_model_rig(&app.data.ecs_world)
        .map(vrm_humanoid_bones)
        .unwrap_or_default()
}

pub(crate) fn export_current_clip_fbx(app: &App, path: &Path) {
    let timeline_state = app
        .data
        .ecs_world
        .resource::<crate::ecs::resource::TimelineState>();
    let clip_id = timeline_state.current_clip_id;
    drop(timeline_state);
    if let Some(source_id) = clip_id {
        export_clip_fbx(app, source_id, path);
    }
}

pub(crate) fn export_clip_gltf(app: &App, source_id: u64, path: &Path) {
    let Some((clip, skeleton)) = clip_with_skeleton(app, source_id) else {
        return;
    };

    let Some(source_bytes) = read_active_gltf_model(&app.data.ecs_world) else {
        msg_error!("glTF export failed: no source glTF/GLB model loaded");
        return;
    };

    match thyllore_exporter_core::gltf::export_gltf_animation_from_bytes(
        &source_bytes,
        &clip,
        &skeleton,
        path,
        &current_vrm_humanoid_bones(app),
    ) {
        Ok(()) => msg_info!("glTF exported: {:?}", path),
        Err(e) => msg_error!("glTF export failed: {:?}", e),
    }
}

pub(crate) fn export_clip_gltf_animation_only(app: &App, source_id: u64, path: &Path) {
    let Some((clip, skeleton)) = clip_with_skeleton(app, source_id) else {
        return;
    };

    match thyllore_exporter_core::gltf::export_gltf_animation_only(
        &clip,
        &skeleton,
        path,
        &current_vrm_humanoid_bones(app),
    ) {
        Ok(()) => msg_info!("Animation-only glTF exported: {:?}", path),
        Err(e) => msg_error!("Animation-only glTF export failed: {:?}", e),
    }
}

/// The loaded FBX model with its current skeleton and skin weights, without any clip.
pub(crate) fn export_model_fbx(app: &App, path: &Path) {
    let Some(skeleton) = find_active_skeleton(&app.data.ecs_world, &app.data.ecs_assets).cloned()
    else {
        msg_error!("FBX export failed: no skeleton is loaded");
        return;
    };

    match write_edited_model_fbx(app, skeleton, None, path) {
        Ok(()) => {
            msg_info!("FBX exported: {:?}", path);
            copy_humanoid_sidecar(app, path);
            crate::ecs::systems::export_avatar_sidecar_beside(
                &app.data.ecs_world,
                &app.data.ecs_assets,
                &app.data.graphics_resources,
                path,
            );
        }
        Err(e) => msg_error!("FBX export failed: {:#}", e),
    }
}

pub(crate) fn export_model_gltf(app: &App, path: &Path) {
    let Some(glb_bytes) = read_active_gltf_model(&app.data.ecs_world) else {
        msg_error!("glTF export failed: no model data available");
        return;
    };

    match std::fs::write(path, &glb_bytes) {
        Ok(()) => msg_info!("Model exported: {:?}", path),
        Err(e) => msg_error!("Model export failed: {:?}", e),
    }
}

pub(crate) fn clip_with_skeleton(
    app: &App,
    source_id: u64,
) -> Option<(EditableAnimationClip, Skeleton)> {
    let clip = app
        .data
        .ecs_world
        .resource::<ClipLibrary>()
        .get(source_id)
        .cloned()?;

    bone_clip_with_skeleton(app, clip)
}

fn bone_clip_with_skeleton(
    app: &App,
    clip: EditableAnimationClip,
) -> Option<(EditableAnimationClip, Skeleton)> {
    let skeleton = find_active_skeleton(&app.data.ecs_world, &app.data.ecs_assets).cloned()?;

    let Some(rig) = find_active_model_rig(&app.data.ecs_world) else {
        return Some((clip, skeleton));
    };

    let fps = app
        .data
        .ecs_world
        .resource::<TimelineState>()
        .snap_settings
        .frame_rate
        .round() as u32;
    match bake_to_bone_clip(&clip, &skeleton, rig, fps) {
        Ok(baked) => Some((baked, skeleton)),
        Err(e) => {
            msg_error!("Role clip bake failed: {:?}", e);
            None
        }
    }
}

pub(crate) fn extract_clip_name_from_path(path: &Path) -> String {
    let filename = path.file_name().and_then(|n| n.to_str()).unwrap_or("clip");

    filename
        .strip_suffix(".anim.ron")
        .or_else(|| filename.strip_suffix(".ron"))
        .unwrap_or(filename)
        .to_string()
}
