use crate::ecs::component::ClipSchedule;
use crate::ecs::resource::{ClipLibrary, TimelineState};
use crate::ecs::systems::humanoid_rig_systems::find_model_rig;
use crate::ecs::systems::timeline::timeline_select_clip;
use crate::ecs::systems::unresolved_clip_roles;
use crate::ecs::systems::{
    clip_schedule_duplicate_instance, clip_schedule_place_instance, clip_schedule_remove_instance,
    clip_schedule_settle_instance_track,
};
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::editable::{
    ClipGroup, ClipGroupId, ClipInstance, ClipInstanceId, ClipTrackIndex, EditableAnimationClip,
    SourceClipId,
};

pub fn add_clip_instance(
    world: &mut World,
    entity: Entity,
    source_id: SourceClipId,
    start_time: f32,
) {
    let duration = {
        let library = world.resource::<ClipLibrary>();
        let clip = library.get(source_id);
        if let Some(clip) = clip {
            warn_unresolved_roles(world, entity, clip);
        }
        clip.map(|c| c.duration).unwrap_or(1.0)
    };

    let Some(schedule) = world.get_component_mut::<ClipSchedule>(entity) else {
        return;
    };
    clip_schedule_place_instance(schedule, source_id, start_time, duration);
}

/// Moves an instance in time, to the wanted track or the first free one above it.
pub fn move_clip_instance(
    world: &mut World,
    entity: Entity,
    instance_id: ClipInstanceId,
    new_start_time: f32,
    new_track: ClipTrackIndex,
) {
    let Some(schedule) = world.get_component_mut::<ClipSchedule>(entity) else {
        return;
    };
    let first_empty_track = schedule
        .instances
        .iter()
        .filter(|instance| instance.instance_id != instance_id)
        .map(|instance| instance.track + 1)
        .max()
        .unwrap_or(0);

    if let Some(instance) = schedule
        .instances
        .iter_mut()
        .find(|instance| instance.instance_id == instance_id)
    {
        instance.start_time = new_start_time;
        instance.track = new_track.min(first_empty_track);
    }
    clip_schedule_settle_instance_track(schedule, instance_id);
}

pub fn duplicate_clip_instance(world: &mut World, entity: Entity, instance_id: ClipInstanceId) {
    let duplicate_id = world
        .get_component_mut::<ClipSchedule>(entity)
        .and_then(|schedule| clip_schedule_duplicate_instance(schedule, instance_id));

    if let Some(duplicate_id) = duplicate_id {
        select_clip_instance(world, entity, duplicate_id);
    }
}

fn warn_unresolved_roles(world: &World, entity: Entity, clip: &EditableAnimationClip) {
    let Some(rig) = find_model_rig(world, entity) else {
        return;
    };
    let unresolved = unresolved_clip_roles(clip, Some(&rig.mapping));
    if !unresolved.is_empty() {
        log_warn!(
            "clip '{}' has unresolved roles: {:?}",
            clip.name,
            unresolved
        );
    }
}

pub fn select_clip_instance(world: &mut World, entity: Entity, instance_id: ClipInstanceId) {
    let source_id = world
        .get_component::<ClipSchedule>(entity)
        .and_then(|schedule| {
            schedule
                .instances
                .iter()
                .find(|i| i.instance_id == instance_id)
        })
        .map(|instance| instance.source_id);

    let mut timeline_state = world.resource_mut::<TimelineState>();
    timeline_state.selected_clip_instance = Some((entity, instance_id));
    if let Some(source_id) = source_id {
        let clip_library = world.resource::<ClipLibrary>();
        timeline_select_clip(&mut timeline_state, &clip_library, source_id);
    }
}

pub fn remove_clip_instance(world: &mut World, entity: Entity, instance_id: ClipInstanceId) {
    if let Some(schedule) = world.get_component_mut::<ClipSchedule>(entity) {
        clip_schedule_remove_instance(schedule, instance_id);
    }

    let mut timeline_state = world.resource_mut::<TimelineState>();
    if timeline_state.selected_clip_instance == Some((entity, instance_id)) {
        timeline_state.selected_clip_instance = None;
    }
}

pub fn modify_clip_instance(
    world: &mut World,
    entity: Entity,
    instance_id: ClipInstanceId,
    edit: impl FnOnce(&mut ClipInstance),
) {
    let Some(schedule) = world.get_component_mut::<ClipSchedule>(entity) else {
        return;
    };
    if let Some(instance) = schedule
        .instances
        .iter_mut()
        .find(|i| i.instance_id == instance_id)
    {
        edit(instance);
    }
    clip_schedule_settle_instance_track(schedule, instance_id);
}

pub fn modify_clip_group(
    world: &mut World,
    entity: Entity,
    group_id: ClipGroupId,
    edit: impl FnOnce(&mut ClipGroup),
) {
    let Some(schedule) = world.get_component_mut::<ClipSchedule>(entity) else {
        return;
    };
    if let Some(group) = schedule.groups.iter_mut().find(|g| g.id == group_id) {
        edit(group);
    }
}
