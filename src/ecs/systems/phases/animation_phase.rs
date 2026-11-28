use std::collections::HashMap;
use std::time::Instant;

use crate::ecs::resource::BoneSelectionState;
use crate::ecs::resource::{
    AnimationType, BonePoseOverride, ClipLibrary, NodeAssets, PhaseSubTimings, PoseApplyCache,
    WeightHeatmapState,
};
use crate::ecs::systems::{
    apply_morph_weights, evaluate_morph_tracks, run_animation_pipeline, sync_avatar_setup,
    sync_expression_library, sync_humanoid_rig, sync_material_textures, update_weight_heatmap,
    write_bone_pose, PosedSkinnedMesh,
};
use crate::ecs::FrameContext;
use thyllore_anim_core::{BoneId, BoneLocalPose, SkeletonId};

pub struct AnimationUpdates {
    pub updated_meshes: Vec<usize>,
    pub recolored_meshes: Vec<usize>,
    pub posed_skinned_meshes: Vec<PosedSkinnedMesh>,
    pub displayed_skeleton: Option<(SkeletonId, AnimationType)>,
}

pub fn run_animation_phase_ecs(ctx: &mut FrameContext) -> AnimationUpdates {
    let mut sub: HashMap<String, f32> = HashMap::new();

    let pose_overrides: HashMap<BoneId, BoneLocalPose> = ctx
        .world
        .get_resource::<BonePoseOverride>()
        .map(|r| r.overrides.clone())
        .unwrap_or_default();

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
    sync_material_textures(ctx.world, ctx.graphics);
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
        let mut pose_apply_cache = ctx.world.resource_mut::<PoseApplyCache>();

        let mut node_assets = ctx.world.resource_mut::<NodeAssets>();

        run_animation_pipeline(
            ctx.world,
            ctx.graphics,
            &mut node_assets.nodes,
            &*clip_library,
            ctx.assets,
            ctx.delta_time,
            &pose_overrides,
            &mut pose_apply_cache,
            &mut sub,
        )
    };
    sub.insert(
        "run_animation_pipeline".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let t = Instant::now();
    for evaluated in &eval_result.skeleton_poses {
        write_bone_pose(
            ctx.world,
            evaluated.entity,
            evaluated.skeleton_id,
            &evaluated.pose,
        );
    }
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

    let mut updated_meshes = eval_result.updated_meshes;
    for mesh_index in morph_updated_meshes {
        if !updated_meshes.contains(&mesh_index) {
            updated_meshes.push(mesh_index);
        }
    }

    ctx.world
        .resource_mut::<PhaseSubTimings>()
        .phases
        .insert("animation", sub);

    AnimationUpdates {
        updated_meshes,
        recolored_meshes,
        posed_skinned_meshes: eval_result.posed_skinned_meshes,
        displayed_skeleton: eval_result.displayed_skeleton,
    }
}

fn apply_weight_heatmap_update(ctx: &mut FrameContext) -> Vec<usize> {
    let selection = match ctx.world.get_resource::<BoneSelectionState>() {
        Some(state) => state.clone(),
        None => return Vec::new(),
    };

    let Some(mut heatmap) = ctx.world.get_resource_mut::<WeightHeatmapState>() else {
        return Vec::new();
    };

    update_weight_heatmap(ctx.graphics, &mut heatmap, &selection)
}
