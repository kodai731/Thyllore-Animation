use std::collections::HashMap;
use std::time::Instant;

use anyhow::Result;
use glam::Mat4;

use crate::ecs::resource::{PendingAnimatedMeshUploads, PhaseSubTimings};
use crate::ecs::systems::{bone_model_transforms, pose_skinned_mesh, PosedSkinnedMesh};
use crate::ecs::FrameContext;

pub const SKINNING_PHASE: &str = "skinning";

pub struct SkinningInputs {
    pub posed_skinned_meshes: Vec<PosedSkinnedMesh>,
    pub updated_meshes: Vec<usize>,
    pub recolored_meshes: Vec<usize>,
}

pub unsafe fn run_skinning_phase(
    ctx: &mut FrameContext,
    inputs: SkinningInputs,
) -> Result<Vec<usize>> {
    let mut sub: HashMap<String, f32> = HashMap::new();

    let t = Instant::now();
    let mut updated_meshes = inputs.updated_meshes;
    for mesh_idx in pose_skinned_meshes(ctx, &inputs.posed_skinned_meshes) {
        if !updated_meshes.contains(&mesh_idx) {
            updated_meshes.push(mesh_idx);
        }
    }
    sub.insert(
        "skin_palette".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let t = Instant::now();
    stage_mesh_uploads(ctx, &updated_meshes, &inputs.recolored_meshes)?;
    sub.insert("gpu_upload".to_string(), t.elapsed().as_secs_f32() * 1000.0);

    ctx.world
        .resource_mut::<PhaseSubTimings>()
        .phases
        .insert(SKINNING_PHASE, sub);

    Ok(updated_meshes)
}

fn pose_skinned_meshes(ctx: &mut FrameContext, posed: &[PosedSkinnedMesh]) -> Vec<usize> {
    let mut skin_palettes = HashMap::new();
    let mut updated_meshes = Vec::new();

    for posed_mesh in posed {
        let skin_palette = skin_palettes
            .entry((posed_mesh.entity, posed_mesh.skeleton_id))
            .or_insert_with(|| build_model_skin_palette(ctx, posed_mesh));
        let Some(skin_palette) = skin_palette else {
            continue;
        };

        if pose_skinned_mesh(ctx.graphics, posed_mesh.mesh_idx, skin_palette) {
            updated_meshes.push(posed_mesh.mesh_idx);
        }
    }

    updated_meshes
}

fn build_model_skin_palette(
    ctx: &FrameContext,
    posed_mesh: &PosedSkinnedMesh,
) -> Option<Vec<Mat4>> {
    let skeleton = ctx
        .assets
        .get_skeleton_by_skeleton_id(posed_mesh.skeleton_id)?;
    let model_from_bone =
        bone_model_transforms(ctx.world, posed_mesh.entity, posed_mesh.skeleton_id)?;

    Some(thyllore_model_core::build_skin_palette(
        skeleton,
        &model_from_bone,
    ))
}

unsafe fn stage_mesh_uploads(
    ctx: &mut FrameContext,
    updated_meshes: &[usize],
    recolored_meshes: &[usize],
) -> Result<()> {
    if !recolored_meshes.is_empty() {
        ctx.create_backend()
            .upload_mesh_attributes(recolored_meshes)?;
    }
    if updated_meshes.is_empty() {
        return Ok(());
    }

    let frame_slot = ctx.frame_slot;
    let uploads = ctx
        .create_backend()
        .stage_animated_meshes(updated_meshes, frame_slot)?;

    let mut pending = ctx.world.resource_mut::<PendingAnimatedMeshUploads>();
    for upload in uploads {
        pending.queue_upload(upload);
    }

    Ok(())
}
