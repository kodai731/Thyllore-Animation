use crate::ecs::component::ClipSchedule;
use crate::ecs::resource::{ClipLibrary, HierarchyState, TimelineState};
use crate::ecs::systems::humanoid_rig_systems::find_model_rig;
use crate::ecs::systems::timeline::timeline_select_clip;
use crate::ecs::systems::unresolved_clip_roles;
use crate::ecs::systems::{
    clip_schedule_duplicate_instance, clip_schedule_place_instance, clip_schedule_remove_instance,
    clip_schedule_settle_instance_track, find_clip_schedule_owner, hierarchy_select,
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
    speed: f32,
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
    let instance_id = clip_schedule_place_instance(schedule, source_id, start_time, duration);
    if let Some(instance) = schedule
        .instances
        .iter_mut()
        .find(|instance| instance.instance_id == instance_id)
    {
        instance.speed = speed;
    }
    clip_schedule_settle_instance_track(schedule, instance_id);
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
        let current_track = instance.track;
        instance.start_time = new_start_time;
        instance.track = if new_track == current_track {
            current_track
        } else {
            new_track.min(first_empty_track)
        };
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

    select_schedule_owner(world, entity);
    let mut timeline_state = world.resource_mut::<TimelineState>();
    timeline_state.selected_clip_instance = Some((entity, instance_id));
    if let Some(source_id) = source_id {
        let clip_library = world.resource::<ClipLibrary>();
        timeline_select_clip(&mut timeline_state, &clip_library, source_id);
    }
}

/// Keeps a selection that already names the schedule (a bone of the model); any other gives way to its entity.
fn select_schedule_owner(world: &World, schedule_entity: Entity) {
    let Some(mut hierarchy) = world.get_resource_mut::<HierarchyState>() else {
        return;
    };

    let names_schedule = hierarchy
        .selected_entity
        .and_then(|selected| find_clip_schedule_owner(world, selected))
        == Some(schedule_entity);
    if !names_schedule {
        hierarchy_select(&mut hierarchy, schedule_entity);
    }
}

/// The selected clip instance while the hierarchy selection names its schedule.
pub fn find_inspected_clip_instance(world: &World) -> Option<(Entity, ClipInstanceId)> {
    let (schedule_entity, instance_id) = world
        .get_resource::<TimelineState>()?
        .selected_clip_instance?;
    let selected_entity = world.get_resource::<HierarchyState>()?.selected_entity?;

    (find_clip_schedule_owner(world, selected_entity) == Some(schedule_entity))
        .then_some((schedule_entity, instance_id))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::world::Parent;

    fn world_with_two_schedules() -> (World, Entity, Entity) {
        let mut world = World::new();
        world.insert_resource(TimelineState::default());
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(HierarchyState::default());
        let scheduled_entities = [world.spawn(), world.spawn()];
        for entity in scheduled_entities {
            let mut schedule = ClipSchedule::new();
            clip_schedule_place_instance(&mut schedule, 1, 0.0, 1.0);
            world.insert_component(entity, schedule);
        }

        (world, scheduled_entities[0], scheduled_entities[1])
    }

    fn selected_entity(world: &World) -> Option<Entity> {
        world.resource::<HierarchyState>().selected_entity
    }

    #[test]
    fn selecting_an_instance_selects_the_entity_that_schedules_it() {
        let (mut world, first, second) = world_with_two_schedules();
        hierarchy_select(&mut world.resource_mut::<HierarchyState>(), second);

        select_clip_instance(&mut world, first, 0);

        assert_eq!(selected_entity(&world), Some(first));
        assert_eq!(find_inspected_clip_instance(&world), Some((first, 0)));
    }

    #[test]
    fn selecting_an_instance_keeps_a_selected_descendant_of_its_entity() {
        let (mut world, first, _) = world_with_two_schedules();
        let bone = world.spawn();
        world.insert_component(bone, Parent(first));
        hierarchy_select(&mut world.resource_mut::<HierarchyState>(), bone);

        select_clip_instance(&mut world, first, 0);

        assert_eq!(selected_entity(&world), Some(bone));
        assert_eq!(find_inspected_clip_instance(&world), Some((first, 0)));
    }

    #[test]
    fn an_instance_is_not_inspected_once_another_entity_is_selected() {
        let (mut world, first, second) = world_with_two_schedules();
        select_clip_instance(&mut world, first, 0);

        hierarchy_select(&mut world.resource_mut::<HierarchyState>(), second);

        assert_eq!(find_inspected_clip_instance(&world), None);
    }

    #[test]
    fn clicking_an_instance_above_an_empty_track_keeps_its_track() {
        let mut world = World::new();
        world.insert_resource(TimelineState::default());
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(HierarchyState::default());

        let entity = world.spawn();
        let mut schedule = ClipSchedule::new();

        let _a_id: ClipInstanceId = clip_schedule_place_instance(&mut schedule, 1, 0.0, 1.0);
        let b_id: ClipInstanceId = clip_schedule_place_instance(&mut schedule, 2, 0.0, 1.0);
        let c_id: ClipInstanceId = clip_schedule_place_instance(&mut schedule, 3, 0.0, 1.0);

        clip_schedule_remove_instance(&mut schedule, b_id);

        world.insert_component(entity, schedule);

        move_clip_instance(&mut world, entity, c_id, 0.0, 2);

        let schedule = world.get_component::<ClipSchedule>(entity).unwrap();
        let instance = schedule
            .instances
            .iter()
            .find(|i| i.instance_id == c_id)
            .unwrap();

        assert_eq!(instance.track, 2);
        assert_eq!(instance.start_time, 0.0);
    }
}
