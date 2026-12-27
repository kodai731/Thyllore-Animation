use anyhow::Result;

use crate::asset::AssetStorage;
use crate::ecs::component::{
    AnimationMeta, AvatarSetupState, ClipSchedule, Constrained, ConstraintSet, ImportedFbx,
    ImportedModel, MaterialTextureState, ModelHumanoidRig, ModelSource, SkeletonBones,
    SpringBoneSetup, WithSpringBone,
};
use crate::ecs::resource::{
    BakedHumanoidClips, ClipLibrary, EditHistory, HierarchyState, PoseApplyCache, SpringBoneState,
    TimelineState,
};
use crate::ecs::systems::edit_history_release::{
    forget_model_scales, forget_skeleton_edits, holds_removed_entity,
};
use crate::ecs::systems::spring_bone_bake_systems::{
    release_spring_bake_source, release_untouched_spring_bake,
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
    release_spring_bake_clip(entity, world);

    if world.has_component::<MeshRef>(entity) {
        gpu.device.wait_idle()?;
        release_meshes(&[entity], gpu, world, assets);
    }
    Ok(())
}

/// Takes what a load gave the model entity out of the scene; the entity stays and can load again.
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
    forget_scales_of_model(model_entity, world);
    release_spring_bake_source(world, model_entity);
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
        forget_skeleton_edits(&mut edit_history, &imported.skeleton_ids);
    }
}

fn forget_scales_of_model(model_entity: Entity, world: &World) {
    if let Some(mut edit_history) = world.get_resource_mut::<EditHistory>() {
        forget_model_scales(&mut edit_history, model_entity);
    }
}

/// The clips the file brought leave with the model, out of every schedule that plays them.
fn release_model_clips(model_entity: Entity, world: &mut World, assets: &mut AssetStorage) {
    let released_clip_ids = match world.get_resource_mut::<ClipLibrary>() {
        Some(mut library) => library.release_model_clips(model_entity),
        None => Vec::new(),
    };
    forget_released_clips_of_lost_models(world);

    unschedule_clips(world, &released_clip_ids);
    if is_schedule_empty(world, model_entity) {
        world.remove_component::<ClipSchedule>(model_entity);
    }
    deselect_clips(world, &released_clip_ids);
    release_baked_clips(model_entity, world, assets, &released_clip_ids);
}

/// A model loads again while the scene holds it or the history can bring it back.
fn forget_released_clips_of_lost_models(world: &World) {
    let Some(mut library) = world.get_resource_mut::<ClipLibrary>() else {
        return;
    };
    let edit_history = world.get_resource::<EditHistory>();

    library.keep_released_clips_of(|model_entity| {
        world.has_component::<ModelSource>(model_entity)
            || edit_history
                .as_ref()
                .is_some_and(|history| holds_removed_entity(history, model_entity))
    });
}

fn release_spring_bake_clip(model_entity: Entity, world: &mut World) {
    if let Some(baked_clip_id) = release_untouched_spring_bake(world, model_entity) {
        deselect_clips(world, &[baked_clip_id]);
    }
}

fn unschedule_clips(world: &mut World, released_clip_ids: &[SourceClipId]) {
    for entity in world.component_entities::<ClipSchedule>() {
        let Some(schedule) = world.get_component_mut::<ClipSchedule>(entity) else {
            continue;
        };

        schedule
            .instances
            .retain(|instance| !released_clip_ids.contains(&instance.source_id));
    }
}

fn is_schedule_empty(world: &World, entity: Entity) -> bool {
    world
        .get_component::<ClipSchedule>(entity)
        .is_some_and(|schedule| schedule.instances.is_empty())
}

fn release_baked_clips(
    model_entity: Entity,
    world: &World,
    assets: &mut AssetStorage,
    released_clip_ids: &[SourceClipId],
) {
    let Some(mut baked_clips) = world.get_resource_mut::<BakedHumanoidClips>() else {
        return;
    };

    let mut released_asset_ids = baked_clips.invalidate_entity(model_entity);
    for clip_id in released_clip_ids {
        released_asset_ids.extend(baked_clips.invalidate_source(*clip_id));
    }
    for asset_id in released_asset_ids {
        assets.animation_clips.remove(&asset_id);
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
    world.remove_component::<AvatarSetupState>(model_entity);
    world.remove_component::<MaterialTextureState>(model_entity);

    if let Some(mut spring_state) = world.get_resource_mut::<SpringBoneState>() {
        spring_state.simulations.remove(&model_entity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::systems::{clip_library_register_and_activate, clip_schedule_add_instance};
    use thyllore_anim_core::editable::EditableAnimationClip;

    fn register_clip(world: &World, assets: &mut AssetStorage, name: &str) -> SourceClipId {
        let clip = EditableAnimationClip::new(0, name.to_string());
        clip_library_register_and_activate(&mut world.resource_mut::<ClipLibrary>(), assets, clip)
    }

    fn schedule_clips(world: &mut World, entity: Entity, clip_ids: &[SourceClipId]) {
        let mut schedule = ClipSchedule::new();
        for clip_id in clip_ids {
            clip_schedule_add_instance(&mut schedule, *clip_id, 1.0);
        }
        world.insert_component(entity, schedule);
    }

    fn scheduled_clip_ids(world: &World, entity: Entity) -> Vec<SourceClipId> {
        world
            .get_component::<ClipSchedule>(entity)
            .expect("schedule")
            .instances
            .iter()
            .map(|instance| instance.source_id)
            .collect()
    }

    #[test]
    fn released_model_clip_leaves_the_schedule_of_another_model() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(ClipLibrary::default());
        world.insert_resource(BakedHumanoidClips::default());
        let releasing_model = world.spawn();
        let other_model = world.spawn();

        let model_clip_id = register_clip(&world, &mut assets, "take");
        let user_clip_id = register_clip(&world, &mut assets, "user");
        world
            .resource_mut::<ClipLibrary>()
            .adopt_clip_of_model(model_clip_id, releasing_model);
        schedule_clips(&mut world, releasing_model, &[model_clip_id]);
        schedule_clips(&mut world, other_model, &[model_clip_id, user_clip_id]);
        world
            .resource_mut::<BakedHumanoidClips>()
            .failed
            .insert((model_clip_id, other_model));

        release_model_clips(releasing_model, &mut world, &mut assets);

        assert!(!world.has_component::<ClipSchedule>(releasing_model));
        assert_eq!(scheduled_clip_ids(&world, other_model), vec![user_clip_id]);
        assert!(world.resource::<BakedHumanoidClips>().failed.is_empty());
    }
}
