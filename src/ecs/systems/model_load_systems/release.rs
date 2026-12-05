use anyhow::Result;

use crate::asset::AssetStorage;
use crate::ecs::component::{
    AnimationMeta, ClipSchedule, Constrained, ConstraintSet, ImportedFbx, ImportedModel,
    ModelHumanoidRig, SkeletonBones, SpringBoneSetup, WithSpringBone,
};
use crate::ecs::resource::{
    BakedHumanoidClips, ClipLibrary, EditHistory, HierarchyState, PoseApplyCache, SpringBoneState,
    TimelineState,
};
use crate::ecs::world::{Animator, Children, Entity, MeshRef, World};
use crate::ecs::GpuSceneContext;
use thyllore_anim_core::editable::SourceClipId;

/// Releases what an entity about to leave the scene holds: its own mesh and, for a model, its contents.
pub(crate) unsafe fn release_entity_contents(
    entity: Entity,
    gpu: &mut GpuSceneContext,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<()> {
    release_model_contents(entity, gpu, world, assets)?;

    if world.has_component::<MeshRef>(entity) {
        gpu.device.wait_idle()?;
        release_meshes(&[entity], gpu, world, assets);
    }
    Ok(())
}

/// Takes everything a load gave the model entity out of the scene: meshes, bones, skeletons and the clips
/// its file brought. The entity and what the scene saves of it stay, so the entity can load again.
pub(super) unsafe fn release_model_contents(
    model_entity: Entity,
    gpu: &mut GpuSceneContext,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<()> {
    let loaded_entities = collect_descendants(world, model_entity);
    if loaded_entities.is_empty() && !world.has_component::<ImportedModel>(model_entity) {
        return Ok(());
    }

    gpu.device.wait_idle()?;
    if let Some(mut onion_skin) = gpu.onion_skin.take() {
        onion_skin.destroy(gpu.device);
    }

    release_meshes(&loaded_entities, gpu, world, assets);
    deselect_entities(world, &loaded_entities);
    for entity in &loaded_entities {
        world.despawn(*entity);
    }
    world.remove_component::<Children>(model_entity);

    release_skeletons(model_entity, world, assets);
    release_model_clips(model_entity, world, assets);
    remove_loaded_components(model_entity, world);

    Ok(())
}

fn collect_descendants(world: &World, root: Entity) -> Vec<Entity> {
    let mut descendants = Vec::new();
    let mut pending = vec![root];

    while let Some(entity) = pending.pop() {
        let Some(children) = world.get_component::<Children>(entity) else {
            continue;
        };
        descendants.extend(children.0.iter().copied());
        pending.extend(children.0.iter().copied());
    }

    descendants
}

unsafe fn release_meshes(
    loaded_entities: &[Entity],
    gpu: &mut GpuSceneContext,
    world: &World,
    assets: &mut AssetStorage,
) {
    for entity in loaded_entities {
        let Some(mesh_ref) = world.get_component::<MeshRef>(*entity) else {
            continue;
        };
        let Some(mesh_asset) = assets.meshes.remove(&mesh_ref.mesh_asset_id) else {
            continue;
        };

        gpu.graphics
            .release_mesh(gpu.device, mesh_asset.graphics_mesh_index);
        if let Some(mut pose_apply_cache) = world.get_resource_mut::<PoseApplyCache>() {
            pose_apply_cache
                .node_cache
                .remove(&mesh_asset.graphics_mesh_index);
        }
    }
}

fn deselect_entities(world: &World, entities: &[Entity]) {
    let Some(mut hierarchy) = world.get_resource_mut::<HierarchyState>() else {
        return;
    };

    let left_scene = |entity: &Entity| entities.contains(entity);
    hierarchy
        .multi_selection
        .retain(|entity| !left_scene(entity));
    if hierarchy.selected_entity.as_ref().is_some_and(left_scene) {
        hierarchy.selected_entity = hierarchy.multi_selection.iter().min().copied();
    }
    if hierarchy.selection_anchor.as_ref().is_some_and(left_scene) {
        hierarchy.selection_anchor = None;
    }
}

fn release_skeletons(model_entity: Entity, world: &World, assets: &mut AssetStorage) {
    let Some(imported) = world.get_component::<ImportedModel>(model_entity) else {
        return;
    };

    assets
        .skeletons
        .retain(|_, skeleton_asset| !imported.skeleton_ids.contains(&skeleton_asset.skeleton_id));
    if let Some(mut edit_history) = world.get_resource_mut::<EditHistory>() {
        edit_history.forget_skeletons(&imported.skeleton_ids);
    }
}

/// The clips the file brought leave with the model; a schedule keeps only what is still in the library.
fn release_model_clips(model_entity: Entity, world: &mut World, assets: &mut AssetStorage) {
    let released_clip_ids = match world.get_resource_mut::<ClipLibrary>() {
        Some(mut library) => library.release_model_clips(model_entity),
        None => Vec::new(),
    };

    unschedule_clips(model_entity, world, &released_clip_ids);
    deselect_clips(world, &released_clip_ids);

    if let Some(mut baked_clips) = world.get_resource_mut::<BakedHumanoidClips>() {
        for asset_id in baked_clips.invalidate_entity(model_entity) {
            assets.animation_clips.remove(&asset_id);
        }
    }
}

fn unschedule_clips(model_entity: Entity, world: &mut World, released_clip_ids: &[SourceClipId]) {
    let Some(schedule) = world.get_component_mut::<ClipSchedule>(model_entity) else {
        return;
    };

    schedule
        .instances
        .retain(|instance| !released_clip_ids.contains(&instance.source_id));
    if schedule.instances.is_empty() {
        world.remove_component::<ClipSchedule>(model_entity);
    }
}

fn deselect_clips(world: &World, released_clip_ids: &[SourceClipId]) {
    let Some(mut timeline) = world.get_resource_mut::<TimelineState>() else {
        return;
    };
    let shows_released_clip = timeline
        .current_clip_id
        .is_some_and(|clip_id| released_clip_ids.contains(&clip_id));
    if !shows_released_clip {
        return;
    }

    timeline.current_clip_id = None;
    timeline.selected_keyframes.clear();
    timeline.expanded_tracks.clear();
}

fn remove_loaded_components(model_entity: Entity, world: &mut World) {
    world.remove_component::<ImportedModel>(model_entity);
    world.remove_component::<ImportedFbx>(model_entity);
    world.remove_component::<SkeletonBones>(model_entity);
    world.remove_component::<ModelHumanoidRig>(model_entity);
    world.remove_component::<Animator>(model_entity);
    world.remove_component::<AnimationMeta>(model_entity);
    world.remove_component::<SpringBoneSetup>(model_entity);
    world.remove_component::<WithSpringBone>(model_entity);
    world.remove_component::<ConstraintSet>(model_entity);
    world.remove_component::<Constrained>(model_entity);

    if let Some(mut spring_state) = world.get_resource_mut::<SpringBoneState>() {
        spring_state.simulations.remove(&model_entity);
    }
}
