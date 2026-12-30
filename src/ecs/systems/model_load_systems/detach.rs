use std::collections::HashSet;

use anyhow::{ensure, Result};

use super::release::{
    collect_descendants, deselect_clips, deselect_entities, loaded_component_types,
    release_baked_clips,
};
use crate::asset::{AssetStorage, MeshAsset, SkeletonAsset};
use crate::ecs::component::{ImportedModel, SpringBake};
use crate::ecs::resource::{
    ClipLibrary, DetachedEntities, DetachedModelClips, DetachedRoot, MeshMasks, ParentSlot,
    PoseApplyCache, RemovedClip, SpringBoneState, TimelineState, WeightHeatmapState,
};
use crate::ecs::storage::DetachedEntity;
use crate::ecs::world::{Children, Entity, MeshRef, Parent, World};
use crate::ecs::{AccelerationState, SceneEdit};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_vulkan_core::core::RRDevice;
use thyllore_vulkan_core::resource::{DetachedMesh, GraphicsResources};

/// `roots` with every entity under them, each once, a parent before its children.
pub fn collect_entity_trees(world: &World, roots: &[Entity]) -> Vec<Entity> {
    let mut seen = HashSet::new();
    let mut entities = Vec::new();

    for &root in roots {
        let tree = std::iter::once(root).chain(collect_descendants(world, root));
        entities.extend(tree.filter(|entity| seen.insert(*entity)));
    }

    entities
}

/// The clips that leave the library when `entities` are detached: what their model files brought and
/// the bakes the user did not edit.
pub fn find_clips_leaving_with(world: &World, entities: &[Entity]) -> Vec<SourceClipId> {
    let Some(library) = world.get_resource::<ClipLibrary>() else {
        return Vec::new();
    };

    entities
        .iter()
        .flat_map(|&entity| {
            let mut clip_ids = library.model_clip_ids(entity);
            clip_ids.extend(find_untouched_bake_clip(world, &library, entity));
            clip_ids
        })
        .collect()
}

fn find_untouched_bake_clip(
    world: &World,
    library: &ClipLibrary,
    entity: Entity,
) -> Option<SourceClipId> {
    let baked_clip_id = world.get_component::<SpringBake>(entity)?.baked_clip_id;

    library
        .is_unedited_bake_clip(baked_clip_id)
        .then_some(baked_clip_id)
}

/// Takes the trees under `roots` out of the scene with what they own. Nothing is destroyed: the meshes
/// stay on the device and every id stays theirs until `attach_entity_trees` or `destroy_detached_entities`.
pub fn detach_entity_trees(scene: &mut SceneEdit, roots: &[Entity]) -> DetachedEntities {
    let entities = collect_entity_trees(scene.world, roots);
    let primitive_count_before = count_gpu_primitives(scene.world);

    let meshes = detach_meshes(scene, &entities);
    let skeletons = detach_skeletons(scene.world, scene.assets, &entities);
    let clip_shown_before = find_timeline_clip(scene.world);
    let bake_clips = detach_untouched_bake_clips(scene.world, scene.assets, &entities);
    let model_clips = detach_model_clips(scene.world, scene.assets, &entities);
    let timeline_clip = clip_shown_before.filter(|_| find_timeline_clip(scene.world).is_none());
    forget_derived_state(scene.world, &entities, &meshes);
    let (detached_roots, detached_entities) = leave_scene(scene.world, &entities);

    mark_changed_instances_stale(scene, &meshes, primitive_count_before);
    DetachedEntities {
        roots: detached_roots,
        entities: detached_entities,
        staying_entity_components: Vec::new(),
        stale_vertex_meshes: take_pending_vertex_uploads(scene, &meshes),
        stale_hidden_masks: take_pending_hidden_masks(scene, &meshes),
        meshes,
        skeletons,
        model_clips,
        bake_clips,
        timeline_clip,
    }
}

/// Takes what a load gave `model_entity` out of the scene: its descendants, the components the load
/// attached and the assets the model owns. The entity stays with its other components, and so do the
/// clip of its bake and the clips the user made theirs.
pub(super) fn detach_model_contents(
    scene: &mut SceneEdit,
    model_entity: Entity,
) -> DetachedEntities {
    let loaded_entities = collect_descendants(scene.world, model_entity);
    let model = [model_entity];
    let primitive_count_before = count_gpu_primitives(scene.world);

    let meshes = detach_meshes(scene, &loaded_entities);
    let skeletons = detach_skeletons(scene.world, scene.assets, &model);
    let clip_shown_before = find_timeline_clip(scene.world);
    let model_clips = detach_model_clips(scene.world, scene.assets, &model);
    let timeline_clip = clip_shown_before.filter(|_| find_timeline_clip(scene.world).is_none());
    forget_derived_state(scene.world, &model, &meshes);
    let (detached_roots, detached_entities) = leave_scene(scene.world, &loaded_entities);
    let loaded_components = scene
        .world
        .detach_components(model_entity, &loaded_component_types());

    mark_changed_instances_stale(scene, &meshes, primitive_count_before);
    DetachedEntities {
        roots: detached_roots,
        entities: detached_entities,
        staying_entity_components: vec![loaded_components],
        stale_vertex_meshes: take_pending_vertex_uploads(scene, &meshes),
        stale_hidden_masks: take_pending_hidden_masks(scene, &meshes),
        meshes,
        skeletons,
        model_clips,
        bake_clips: Vec::new(),
        timeline_clip,
    }
}

fn count_gpu_primitives(world: &World) -> usize {
    crate::hooks::gpu_primitive::collect_all(world).len()
}

/// The acceleration structures hold one instance per mesh and per GPU primitive of the scene.
fn mark_changed_instances_stale(
    scene: &mut SceneEdit,
    moved_meshes: &[(MeshAsset, DetachedMesh)],
    primitive_count_before: usize,
) {
    let is_primitive_count_changed = count_gpu_primitives(scene.world) != primitive_count_before;

    if !moved_meshes.is_empty() || is_primitive_count_changed {
        scene.gpu_work.acceleration = AccelerationState::Stale;
    }
}

/// Takes `entities` out of the world, each tree off its parent; a tree is rooted where the parent stays.
fn leave_scene(world: &mut World, entities: &[Entity]) -> (Vec<DetachedRoot>, Vec<DetachedEntity>) {
    let leaving: HashSet<Entity> = entities.iter().copied().collect();
    deselect_entities(world, entities);

    let root_entities: Vec<Entity> = entities
        .iter()
        .copied()
        .filter(|entity| !hangs_under_any(world, *entity, &leaving))
        .collect();
    let detached_roots = root_entities
        .into_iter()
        .map(|root| DetachedRoot {
            entity: root,
            parent_slot: leave_parent(world, root),
        })
        .collect();
    let detached_entities = entities
        .iter()
        .map(|entity| world.detach_entity(*entity))
        .collect();

    (detached_roots, detached_entities)
}

fn find_timeline_clip(world: &World) -> Option<SourceClipId> {
    world.get_resource::<TimelineState>()?.current_clip_id
}

fn show_returned_clip(world: &World, returned_clip: Option<SourceClipId>) {
    let Some(mut timeline) = world.get_resource_mut::<TimelineState>() else {
        return;
    };
    if timeline.current_clip_id.is_none() {
        timeline.current_clip_id = returned_clip;
    }
}

fn hangs_under_any(world: &World, entity: Entity, parents: &HashSet<Entity>) -> bool {
    world
        .get_component::<Parent>(entity)
        .is_some_and(|parent| parents.contains(&parent.0))
}

fn leave_parent(world: &mut World, root: Entity) -> Option<ParentSlot> {
    let parent = world.get_component::<Parent>(root)?.0;
    let siblings = world.get_component_mut::<Children>(parent)?;
    let position = siblings.0.iter().position(|sibling| *sibling == root)?;
    siblings.0.remove(position);

    Some(ParentSlot { parent, position })
}

fn detach_meshes(scene: &mut SceneEdit, entities: &[Entity]) -> Vec<(MeshAsset, DetachedMesh)> {
    let mut meshes = Vec::new();

    for entity in entities {
        let Some(mesh_ref) = scene.world.get_component::<MeshRef>(*entity) else {
            continue;
        };
        let Some(mesh_asset) = scene.assets.meshes.remove(&mesh_ref.mesh_asset_id) else {
            continue;
        };
        let Some(mesh) = scene.graphics.take_mesh(mesh_asset.graphics_mesh_index) else {
            scene.assets.meshes.insert(mesh_asset.id, mesh_asset);
            continue;
        };

        meshes.push((mesh_asset, mesh));
    }

    meshes
}

/// A vertex upload waiting for a mesh that leaves waits with the mesh, until it is back in its slot.
fn take_pending_vertex_uploads(
    scene: &mut SceneEdit,
    meshes: &[(MeshAsset, DetachedMesh)],
) -> Vec<usize> {
    let detached_slots = mesh_slots(meshes);
    let pending = std::mem::take(&mut scene.gpu_work.stale_vertex_meshes);
    let (leaving, staying): (Vec<usize>, Vec<usize>) = pending
        .into_iter()
        .partition(|slot| detached_slots.contains(slot));

    scene.gpu_work.stale_vertex_meshes = staying;
    leaving
}

/// A hidden mask waiting for a mesh that leaves waits with the mesh, until it is back in its slot.
fn take_pending_hidden_masks(
    scene: &mut SceneEdit,
    meshes: &[(MeshAsset, DetachedMesh)],
) -> MeshMasks {
    let detached_slots = mesh_slots(meshes);
    let pending = std::mem::take(&mut scene.gpu_work.stale_hidden_masks);
    let (leaving, staying): (MeshMasks, MeshMasks) = pending
        .into_iter()
        .partition(|(slot, _)| detached_slots.contains(slot));

    scene.gpu_work.stale_hidden_masks = staying;
    leaving
}

fn mesh_slots(meshes: &[(MeshAsset, DetachedMesh)]) -> HashSet<usize> {
    meshes.iter().map(|(_, mesh)| mesh.mesh_index()).collect()
}

fn detach_skeletons(
    world: &World,
    assets: &mut AssetStorage,
    entities: &[Entity],
) -> Vec<SkeletonAsset> {
    let skeleton_ids: Vec<_> = entities
        .iter()
        .filter_map(|entity| world.get_component::<ImportedModel>(*entity))
        .flat_map(|imported| imported.skeleton_ids.iter().copied())
        .collect();

    let mut asset_ids: Vec<_> = assets
        .skeletons
        .iter()
        .filter(|(_, skeleton_asset)| skeleton_ids.contains(&skeleton_asset.skeleton_id))
        .map(|(asset_id, _)| *asset_id)
        .collect();
    asset_ids.sort_unstable();

    asset_ids
        .into_iter()
        .filter_map(|asset_id| assets.skeletons.remove(&asset_id))
        .collect()
}

/// The clip of a bake the user did not edit, for each of `entities` that baked one.
fn detach_untouched_bake_clips(
    world: &World,
    assets: &mut AssetStorage,
    entities: &[Entity],
) -> Vec<(SourceClipId, RemovedClip)> {
    let mut bake_clips = Vec::new();
    let Some(mut library) = world.get_resource_mut::<ClipLibrary>() else {
        return bake_clips;
    };

    for &entity in entities {
        let untouched_bake = find_untouched_bake_clip(world, &library, entity)
            .and_then(|clip_id| Some((clip_id, library.remove(clip_id)?)));
        let Some((clip_id, bake_clip)) = untouched_bake else {
            continue;
        };

        release_baked_clips(entity, world, assets, &[clip_id]);
        deselect_clips(world, &[clip_id]);
        bake_clips.push((clip_id, bake_clip));
    }

    bake_clips
}

/// The clips the files of `models` brought, with the load that owns them.
fn detach_model_clips(
    world: &World,
    assets: &mut AssetStorage,
    models: &[Entity],
) -> Vec<DetachedModelClips> {
    let mut model_clips = Vec::new();
    let Some(mut library) = world.get_resource_mut::<ClipLibrary>() else {
        return model_clips;
    };

    for &model in models {
        let clips_of_model = library.detach_model_clips(model);

        let left_clip_ids: Vec<SourceClipId> = clips_of_model.clip_ids().collect();
        release_baked_clips(model, world, assets, &left_clip_ids);
        deselect_clips(world, &left_clip_ids);
        if !clips_of_model.holds_nothing() {
            model_clips.push(clips_of_model);
        }
    }

    model_clips
}

/// State computed from the entities, built again when it is next needed.
fn forget_derived_state(world: &World, entities: &[Entity], meshes: &[(MeshAsset, DetachedMesh)]) {
    if let Some(mut spring_state) = world.get_resource_mut::<SpringBoneState>() {
        for entity in entities {
            spring_state.simulations.remove(entity);
        }
    }
    if let Some(mut pose_apply_cache) = world.get_resource_mut::<PoseApplyCache>() {
        for (_, mesh) in meshes {
            pose_apply_cache.node_cache.remove(&mesh.mesh_index());
        }
    }
}

/// Fails when the scene is not as the detach left it: a parent is gone, an id or a mesh slot is taken.
pub fn check_entity_trees_attachable(scene: &SceneEdit, detached: &DetachedEntities) -> Result<()> {
    for root in &detached.roots {
        let is_parent_alive = root
            .parent_slot
            .is_none_or(|slot| scene.world.is_alive(slot.parent));
        ensure!(
            is_parent_alive,
            "the parent of entity {} left the scene",
            root.entity
        );
    }
    for entity in &detached.entities {
        ensure!(
            !scene.world.is_alive(entity.entity()),
            "entity {} is in the scene already",
            entity.entity()
        );
    }
    for components in &detached.staying_entity_components {
        ensure!(
            scene.world.is_alive(components.entity()),
            "entity {} left the scene",
            components.entity()
        );
    }
    for (mesh_asset, mesh) in &detached.meshes {
        ensure!(
            scene.graphics.is_mesh_detached(mesh.mesh_index()),
            "mesh slot {} does not wait for its mesh",
            mesh.mesh_index()
        );
        ensure!(
            !scene.assets.meshes.contains_key(&mesh_asset.id),
            "mesh asset {} is in the scene already",
            mesh_asset.id
        );
    }

    Ok(())
}

/// Puts detached trees back as they were and returns their roots.
pub fn attach_entity_trees(scene: &mut SceneEdit, detached: DetachedEntities) -> Vec<Entity> {
    let root_entities = detached.root_entities();
    let DetachedEntities {
        roots,
        entities,
        staying_entity_components,
        meshes,
        stale_vertex_meshes,
        stale_hidden_masks,
        skeletons,
        model_clips,
        bake_clips,
        timeline_clip,
    } = detached;
    let primitive_count_before = count_gpu_primitives(scene.world);

    for entity in entities.into_iter().rev() {
        scene.world.attach_entity(entity);
    }
    for components in staying_entity_components {
        scene.world.attach_entity(components);
    }
    for root in roots.iter().rev() {
        if let Some(slot) = root.parent_slot {
            join_parent(scene.world, root.entity, slot);
        }
    }

    mark_changed_instances_stale(scene, &meshes, primitive_count_before);
    for (mesh_asset, mesh) in meshes {
        match scene.graphics.restore_mesh(mesh) {
            Ok(()) => {
                scene.assets.meshes.insert(mesh_asset.id, mesh_asset);
            }
            Err(unplaced_mesh) => {
                log_error!(
                    "Mesh slot {} was taken while its mesh was detached",
                    unplaced_mesh.mesh_index()
                );
                std::mem::forget(unplaced_mesh);
            }
        }
    }
    if let Some(mut heatmap) = scene.world.get_resource_mut::<WeightHeatmapState>() {
        heatmap.forget_last_applied();
    }
    scene
        .gpu_work
        .stale_vertex_meshes
        .extend(stale_vertex_meshes);
    scene.gpu_work.stale_hidden_masks.extend(stale_hidden_masks);
    for skeleton_asset in skeletons {
        scene
            .assets
            .skeletons
            .insert(skeleton_asset.id, skeleton_asset);
    }

    if let Some(mut library) = scene.world.get_resource_mut::<ClipLibrary>() {
        for clips_of_model in model_clips {
            library.attach_model_clips(clips_of_model);
        }
        for (clip_id, removed_clip) in bake_clips {
            library.restore(clip_id, removed_clip);
        }
    }
    show_returned_clip(scene.world, timeline_clip);

    root_entities
}

fn join_parent(world: &mut World, child: Entity, slot: ParentSlot) {
    match world.get_component_mut::<Children>(slot.parent) {
        Some(siblings) => {
            let position = slot.position.min(siblings.0.len());
            siblings.0.insert(position, child);
        }
        None => world.insert_component(slot.parent, Children(vec![child])),
    }
}

/// Destroys what detached trees kept alive on the device; the caller guarantees the device is idle.
pub unsafe fn destroy_detached_entities(
    graphics: &mut GraphicsResources,
    rrdevice: &RRDevice,
    detached: DetachedEntities,
) {
    for (_, mesh) in detached.meshes {
        graphics.destroy_detached_mesh(rrdevice, mesh);
    }
}
