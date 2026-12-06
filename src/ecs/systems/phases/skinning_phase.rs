use std::collections::HashMap;
use std::time::Instant;

use anyhow::Result;
use glam::Mat4;

use crate::ecs::component::ImportedModel;
use crate::ecs::resource::{PendingAnimatedMeshUploads, PhaseSubTimings, PoseApplyCache};
use crate::ecs::systems::animation::apply_node_animation_to_single_mesh;
use crate::ecs::systems::{
    bone_model_transforms, node_model_transform, pose_skinned_mesh, PosedNodeMesh, PosedSkinnedMesh,
};
use crate::ecs::FrameContext;

pub const SKINNING_PHASE: &str = "skinning";

pub struct SkinningInputs {
    pub posed_skinned_meshes: Vec<PosedSkinnedMesh>,
    pub posed_node_meshes: Vec<PosedNodeMesh>,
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
    for mesh_idx in pose_node_meshes(ctx, &inputs.posed_node_meshes) {
        if !updated_meshes.contains(&mesh_idx) {
            updated_meshes.push(mesh_idx);
        }
    }
    sub.insert("node_apply".to_string(), t.elapsed().as_secs_f32() * 1000.0);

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

fn pose_node_meshes(ctx: &mut FrameContext, posed: &[PosedNodeMesh]) -> Vec<usize> {
    let mut bone_transforms = HashMap::new();
    let mut updated_meshes = Vec::new();

    for posed_mesh in posed {
        let model_from_bone = bone_transforms
            .entry((posed_mesh.entity, posed_mesh.skeleton_id))
            .or_insert_with(|| {
                bone_model_transforms(ctx.world, posed_mesh.entity, posed_mesh.skeleton_id)
            });
        let Some(model_from_bone) = model_from_bone else {
            continue;
        };
        let Some(model_from_node) = mesh_node_model_transform(ctx, posed_mesh, model_from_bone)
        else {
            continue;
        };

        let applied_pose = (model_from_node, posed_mesh.node_animation_scale);
        if !remember_applied_node_pose(ctx, posed_mesh.mesh_idx, applied_pose) {
            continue;
        }

        if apply_node_animation_to_single_mesh(
            ctx.graphics,
            posed_mesh.mesh_idx,
            model_from_node,
            posed_mesh.node_animation_scale,
        ) {
            updated_meshes.push(posed_mesh.mesh_idx);
        }
    }

    updated_meshes
}

fn mesh_node_model_transform(
    ctx: &FrameContext,
    posed_mesh: &PosedNodeMesh,
    model_from_bone: &[Mat4],
) -> Option<Mat4> {
    let skeleton = ctx
        .assets
        .get_skeleton_by_skeleton_id(posed_mesh.skeleton_id)?;
    let node_index = ctx.graphics.meshes.get(posed_mesh.mesh_idx)?.node_index?;
    let imported = ctx
        .world
        .get_component::<ImportedModel>(posed_mesh.entity)?;

    node_model_transform(&imported.nodes, skeleton, model_from_bone, node_index)
}

/// False when the mesh already holds this pose.
fn remember_applied_node_pose(
    ctx: &FrameContext,
    mesh_idx: usize,
    applied_pose: (Mat4, f32),
) -> bool {
    let mut pose_apply_cache = ctx.world.resource_mut::<PoseApplyCache>();
    if pose_apply_cache.node_cache.get(&mesh_idx) == Some(&applied_pose) {
        return false;
    }

    pose_apply_cache.node_cache.insert(mesh_idx, applied_pose);
    true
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
