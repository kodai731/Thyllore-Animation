use std::collections::HashMap;
use std::time::Instant;

use crate::ecs::resource::{ClipLibrary, PhaseSubTimings, PoseApplyCache, WeightHeatmapState};
use crate::ecs::systems::{
    apply_morph_weights, evaluate_morph_tracks, run_animation_pipeline, sync_avatar_setup,
    sync_expression_library, sync_humanoid_rig, sync_material_textures, update_weight_heatmap,
    without_history, write_bone_pose, write_pending_edits_of_unposed_bones, PosedNodeMesh,
    PosedSkinnedMesh,
};
use crate::ecs::world::Entity;
use crate::ecs::FrameContext;
use thyllore_anim_core::SkeletonId;

pub struct AnimationUpdates {
    pub updated_meshes: Vec<usize>,
    pub recolored_meshes: Vec<usize>,
    pub posed_skinned_meshes: Vec<PosedSkinnedMesh>,
    pub posed_node_meshes: Vec<PosedNodeMesh>,
}

pub fn run_animation_phase_ecs(ctx: &mut FrameContext) -> AnimationUpdates {
    let mut sub: HashMap<String, f32> = HashMap::new();

    if !ctx.world.contains_resource::<PoseApplyCache>() {
        ctx.world.insert_resource(PoseApplyCache::default());
    }

    let t = Instant::now();
    sync_expression_library(ctx.world);
    sub.insert(
        "sync_expression_library".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let t = Instant::now();
    sync_avatar_setup(ctx.world, ctx.assets, ctx.graphics);
    sub.insert(
        "sync_avatar_setup".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let t = Instant::now();
    sync_humanoid_rig(ctx.world, ctx.assets);
    sub.insert(
        "sync_humanoid_rig".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let t = Instant::now();
    sync_material_textures(ctx.world, ctx.assets, ctx.graphics);
    sub.insert(
        "sync_material_textures".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let t = Instant::now();
    evaluate_morph_tracks(ctx.world, ctx.assets, ctx.graphics);
    sub.insert(
        "evaluate_morph_tracks".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let t = Instant::now();
    let morph_updated_meshes = apply_morph_weights(ctx.world, ctx.assets, ctx.graphics);
    sub.insert(
        "apply_morph_weights".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );
    {
        let mut pose_apply_cache = ctx.world.resource_mut::<PoseApplyCache>();
        for mesh_index in &morph_updated_meshes {
            pose_apply_cache.node_cache.remove(mesh_index);
        }
    }

    let t = Instant::now();
    let eval_result = {
        let clip_library = ctx.world.resource::<ClipLibrary>();

        run_animation_pipeline(
            ctx.world,
            ctx.graphics,
            &clip_library,
            ctx.assets,
            ctx.delta_time,
            &mut sub,
        )
    };
    sub.insert(
        "run_animation_pipeline".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let t = Instant::now();
    let posed_skeletons: Vec<(Entity, SkeletonId)> = eval_result
        .skeleton_poses
        .iter()
        .map(|evaluated| (evaluated.entity, evaluated.skeleton_id))
        .collect();
    without_history(ctx.world, |world| {
        for evaluated in &eval_result.skeleton_poses {
            write_bone_pose(
                world,
                evaluated.entity,
                evaluated.skeleton_id,
                &evaluated.pose,
            );
        }
        write_pending_edits_of_unposed_bones(world, ctx.assets, &posed_skeletons);
    });
    sub.insert(
        "write_bone_pose".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let t = Instant::now();
    let recolored_meshes = apply_weight_heatmap_update(ctx);
    sub.insert(
        "apply_weight_heatmap_update".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    ctx.world
        .resource_mut::<PhaseSubTimings>()
        .phases
        .insert("animation", sub);

    AnimationUpdates {
        updated_meshes: morph_updated_meshes,
        recolored_meshes,
        posed_skinned_meshes: eval_result.posed_skinned_meshes,
        posed_node_meshes: eval_result.posed_node_meshes,
    }
}

fn apply_weight_heatmap_update(ctx: &mut FrameContext) -> Vec<usize> {
    let active_bone = crate::ecs::systems::active_selected_bone(ctx.world);

    let Some(heatmap) = ctx.world.get_resource::<WeightHeatmapState>() else {
        return Vec::new();
    };

    update_weight_heatmap(ctx.graphics, &heatmap, active_bone)
}
