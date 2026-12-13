use crate::asset::AssetStorage;
use crate::ecs::component::{
    ClipGroupSnapshot, ClipInstanceSnapshot, ClipSchedule, ClipTrackEntry, ClipTrackSnapshot,
};
use crate::ecs::resource::{BakedHumanoidClips, ClipLibrary};
use crate::ecs::systems::animation::collect::resolve_playable_asset;
use crate::ecs::systems::model_load_systems::find_active_model_nodes;
use crate::ecs::systems::{clip_schedule_spans, ScheduleSpans};
use crate::ecs::world::{Entity, MeshRef, Name, World};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_anim_core::{BoneId, Skeleton};

pub fn query_clip_tracks(
    world: &World,
    clip_library: &ClipLibrary,
    assets: &AssetStorage,
) -> ClipTrackSnapshot {
    let mut entries = Vec::new();

    for (entity, schedule) in world.iter_components::<ClipSchedule>() {
        let entity_name = world
            .get_component::<Name>(entity)
            .map(|n| n.0.clone())
            .unwrap_or_else(|| format!("Entity {}", entity));

        let first_source_id = schedule.instances.first().map(|i| i.source_id);
        let mesh_entity = world
            .find_child_mesh_entities(entity)
            .into_iter()
            .next()
            .unwrap_or(entity);
        let mesh_bone_id =
            resolve_mesh_bone_id(world, mesh_entity, assets, clip_library, first_source_id);

        let instances: Vec<ClipInstanceSnapshot> = schedule
            .instances
            .iter()
            .map(|inst| {
                let clip_name = clip_library
                    .get_source(inst.source_id)
                    .map(|s| s.name().to_string())
                    .unwrap_or_else(|| format!("Clip {}", inst.source_id));

                let group_id =
                    crate::ecs::systems::clip_schedule_find_group(schedule, inst.instance_id)
                        .map(|g| g.id);

                ClipInstanceSnapshot {
                    instance_id: inst.instance_id,
                    source_id: inst.source_id,
                    clip_name,
                    track: inst.track,
                    start_time: inst.start_time,
                    end_time: inst.end_time(),
                    clip_in: inst.clip_in,
                    clip_out: inst.clip_out,
                    muted: inst.muted,
                    weight: inst.weight,
                    blend_mode: inst.blend_mode,
                    extrapolation: inst.extrapolation,
                    group_id,
                }
            })
            .collect();

        let groups: Vec<ClipGroupSnapshot> = schedule
            .groups
            .iter()
            .map(|g| ClipGroupSnapshot {
                id: g.id,
                name: g.name.clone(),
                muted: g.muted,
                weight: g.weight,
                instance_ids: g.instance_ids.clone(),
            })
            .collect();

        if !instances.is_empty() {
            entries.push(ClipTrackEntry {
                entity,
                entity_name,
                mesh_bone_id,
                instances,
                groups,
            });
        }
    }

    ClipTrackSnapshot {
        entries,
        camera_switch_markers: crate::ecs::systems::camera_switch_markers(world),
    }
}

/// What each track of the entity's schedule shows up to `window_end`, as the animation evaluates it.
pub fn query_clip_schedule_spans(
    world: &World,
    clip_library: &ClipLibrary,
    entity: Entity,
    window_end: f32,
) -> ScheduleSpans {
    let Some(schedule) = world.get_component::<ClipSchedule>(entity) else {
        return ScheduleSpans::default();
    };
    let baked = world.get_resource::<BakedHumanoidClips>();

    clip_schedule_spans(schedule, 0.0, window_end, |instance| {
        match baked.as_deref() {
            Some(baked) => {
                resolve_playable_asset(instance.source_id, entity, clip_library, baked).is_some()
            }
            None => clip_library
                .get_asset_id_for_source(instance.source_id)
                .is_some(),
        }
    })
}

pub fn resolve_mesh_bone_id(
    world: &World,
    entity: Entity,
    assets: &AssetStorage,
    clip_library: &ClipLibrary,
    source_id: Option<SourceClipId>,
) -> Option<BoneId> {
    let mesh_ref = world.get_component::<MeshRef>(entity)?;
    let mesh_asset = assets.get_mesh(mesh_ref.mesh_asset_id)?;
    let skeleton_id = mesh_asset.skeleton_id?;
    let skeleton = assets.get_skeleton_by_skeleton_id(skeleton_id)?;
    let node_index = mesh_asset.node_index?;

    let node_name = find_node_name_by_index(world, node_index)?;
    let bone_id = *skeleton.bone_name_to_id.get(&node_name)?;

    let clip = source_id.and_then(|id| clip_library.get(id));
    match clip {
        Some(c) if c.tracks.contains_key(&bone_id) => Some(bone_id),
        Some(c) => find_ancestor_with_track(skeleton, bone_id, c),
        None => Some(bone_id),
    }
}

fn find_node_name_by_index(world: &World, node_index: usize) -> Option<String> {
    find_active_model_nodes(world)
        .iter()
        .find(|n| n.index == node_index)
        .map(|n| n.name.clone())
}

fn find_ancestor_with_track(
    skeleton: &Skeleton,
    bone_id: BoneId,
    clip: &thyllore_anim_core::editable::EditableAnimationClip,
) -> Option<BoneId> {
    let mut current = bone_id;
    for _ in 0..skeleton.bones.len() {
        let parent_id = skeleton.bones.get(current as usize)?.parent_id?;
        if clip.tracks.contains_key(&parent_id) {
            return Some(parent_id);
        }
        current = parent_id;
    }
    None
}
