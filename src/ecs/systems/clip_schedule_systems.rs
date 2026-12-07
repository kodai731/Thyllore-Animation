use crate::ecs::component::{AnimationMeta, ClipSchedule};
use crate::ecs::resource::{AnimationType, ClipLibrary, HierarchyState};
use crate::ecs::systems::find_clip_schedule_owner;
use crate::ecs::systems::spring_bone_bake_systems::find_clip_model;
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::editable::{
    ClipGroup, ClipGroupId, ClipInstance, ClipInstanceId, SourceClipId,
};

pub fn clip_schedule_add_instance(
    schedule: &mut ClipSchedule,
    source_id: SourceClipId,
    duration: f32,
) -> ClipInstanceId {
    let id = schedule.next_instance_id;
    schedule.next_instance_id += 1;
    let instance = ClipInstance::new(id, source_id, duration);
    schedule.instances.push(instance);
    id
}

pub fn build_initial_clip_schedule(
    first_source_id: Option<SourceClipId>,
    world: &World,
) -> ClipSchedule {
    let mut schedule = ClipSchedule::new();

    let Some(source_id) = first_source_id else {
        return schedule;
    };

    let duration = world
        .resource::<ClipLibrary>()
        .get(source_id)
        .map(|c| c.duration)
        .unwrap_or(1.0);

    clip_schedule_add_instance(&mut schedule, source_id, duration);
    schedule
}

pub fn clip_schedule_remove_instance(
    schedule: &mut ClipSchedule,
    instance_id: ClipInstanceId,
) -> bool {
    let before = schedule.instances.len();
    schedule.instances.retain(|i| i.instance_id != instance_id);

    for group in &mut schedule.groups {
        group.remove_instance(instance_id);
    }

    schedule.instances.len() < before
}

pub fn clip_schedule_active_instances(schedule: &ClipSchedule, time: f32) -> Vec<&ClipInstance> {
    schedule
        .instances
        .iter()
        .filter(|i| {
            if !i.is_active_at(time) {
                return false;
            }
            if let Some(group) = clip_schedule_find_group(schedule, i.instance_id) {
                return !group.muted;
            }
            true
        })
        .collect()
}

pub fn clip_schedule_assign_lanes(instances: &[ClipInstance]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..instances.len()).collect();
    order.sort_by(|&a, &b| instances[a].start_time.total_cmp(&instances[b].start_time));

    let mut lane_end_times: Vec<f32> = Vec::new();
    let mut lanes = vec![0; instances.len()];

    for index in order {
        let instance = &instances[index];
        let free_lane = lane_end_times
            .iter()
            .position(|&lane_end| lane_end <= instance.start_time);

        let lane = match free_lane {
            Some(lane) => lane,
            None => {
                lane_end_times.push(0.0);
                lane_end_times.len() - 1
            }
        };
        lane_end_times[lane] = instance.end_time();
        lanes[index] = lane;
    }

    lanes
}

pub fn clip_schedule_create_group(schedule: &mut ClipSchedule, name: String) -> ClipGroupId {
    let id = schedule.next_group_id;
    schedule.next_group_id += 1;
    schedule.groups.push(ClipGroup::new(id, name));
    id
}

pub fn clip_schedule_remove_group(schedule: &mut ClipSchedule, group_id: ClipGroupId) {
    schedule.groups.retain(|g| g.id != group_id);
}

pub fn clip_schedule_add_to_group(
    schedule: &mut ClipSchedule,
    group_id: ClipGroupId,
    instance_id: ClipInstanceId,
) {
    for group in &mut schedule.groups {
        group.remove_instance(instance_id);
    }

    if let Some(group) = schedule.groups.iter_mut().find(|g| g.id == group_id) {
        group.add_instance(instance_id);
    }
}

pub fn clip_schedule_remove_from_group(
    schedule: &mut ClipSchedule,
    group_id: ClipGroupId,
    instance_id: ClipInstanceId,
) {
    if let Some(group) = schedule.groups.iter_mut().find(|g| g.id == group_id) {
        group.remove_instance(instance_id);
    }
}

pub fn clip_schedule_find_group(
    schedule: &ClipSchedule,
    instance_id: ClipInstanceId,
) -> Option<&ClipGroup> {
    schedule
        .groups
        .iter()
        .find(|g| g.contains_instance(instance_id))
}

/// Repoint the schedule's first instance at a newly selected clip. Reselecting
/// the clip the schedule already plays is a no-op, so user-trimmed `clip_out`
/// (e.g. a drag-extended effect clip) survives double-click / combo reselection.
pub fn clip_schedule_switch_source(
    schedule: &mut ClipSchedule,
    source_id: SourceClipId,
    duration: f32,
) {
    if let Some(first) = schedule.instances.first_mut() {
        if first.source_id == source_id {
            return;
        }
        first.source_id = source_id;
        first.clip_in = 0.0;
        first.clip_out = duration;
    }
}

pub fn clip_schedule_effective_weight(schedule: &ClipSchedule, instance_id: ClipInstanceId) -> f32 {
    let inst_weight = schedule
        .instances
        .iter()
        .find(|i| i.instance_id == instance_id)
        .map(|i| i.weight)
        .unwrap_or(0.0);

    match clip_schedule_find_group(schedule, instance_id) {
        Some(group) if group.muted => 0.0,
        Some(group) => inst_weight * group.weight,
        None => inst_weight,
    }
}

/// The entity that plays a clip; the lowest id when several schedule it, so the answer does not depend on order.
pub fn find_clip_scheduler(world: &World, clip_id: SourceClipId) -> Option<Entity> {
    find_clip_schedulers(world, clip_id).into_iter().min()
}

pub fn find_clip_schedulers(world: &World, clip_id: SourceClipId) -> Vec<Entity> {
    world
        .iter_components::<ClipSchedule>()
        .filter(|(_, schedule)| {
            schedule
                .instances
                .iter()
                .any(|instance| instance.source_id == clip_id)
        })
        .map(|(entity, _)| entity)
        .collect()
}

/// The model a solo preview of the clip poses: the clip's own model, otherwise the one the selection names.
pub fn find_preview_owner(world: &World, clip_id: SourceClipId) -> Option<Entity> {
    find_clip_model(world, clip_id).or_else(|| find_selected_schedule_owner(world))
}

/// The entity whose schedule the selection names, otherwise the only skeletal schedule.
pub fn find_selected_schedule_owner(world: &World) -> Option<Entity> {
    if let Some(selected) = world.resource::<HierarchyState>().selected_entity {
        return find_clip_schedule_owner(world, selected);
    }

    let candidates: Vec<Entity> = world
        .component_entities::<ClipSchedule>()
        .into_iter()
        .filter(|&entity| {
            world
                .get_component::<AnimationMeta>(entity)
                .is_some_and(|meta| meta.animation_type == AnimationType::Skeletal)
        })
        .collect();
    if candidates.len() != 1 {
        return None;
    }
    Some(candidates[0])
}

#[cfg(test)]
mod switch_source_tests {
    use super::*;

    fn schedule_with_instance(
        source_id: SourceClipId,
        clip_in: f32,
        clip_out: f32,
    ) -> ClipSchedule {
        let mut schedule = ClipSchedule::new();
        let mut inst = ClipInstance::new(1, source_id, 0.0);
        inst.clip_in = clip_in;
        inst.clip_out = clip_out;
        schedule.instances.push(inst);
        schedule
    }

    #[test]
    fn reselecting_same_source_preserves_trim() {
        let mut schedule = schedule_with_instance(3, 0.5, 3.0);
        clip_schedule_switch_source(&mut schedule, 3, 0.0);
        let inst = schedule.first_instance().unwrap();
        assert!((inst.clip_in - 0.5).abs() < 1e-6);
        assert!((inst.clip_out - 3.0).abs() < 1e-6);
    }

    #[test]
    fn switching_to_other_source_resets_range_to_new_duration() {
        let mut schedule = schedule_with_instance(3, 0.5, 3.0);
        clip_schedule_switch_source(&mut schedule, 7, 2.0);
        let inst = schedule.first_instance().unwrap();
        assert_eq!(inst.source_id, 7);
        assert!((inst.clip_in - 0.0).abs() < 1e-6);
        assert!((inst.clip_out - 2.0).abs() < 1e-6);
    }

    #[test]
    fn lane_assignment_stacks_overlapping_instances() {
        let overlapping = [
            instance_spanning(0, 0.0, 3.0),
            instance_spanning(1, 1.0, 4.0),
            instance_spanning(2, 2.0, 5.0),
        ];
        let lanes = clip_schedule_assign_lanes(&overlapping);
        assert_eq!(lanes, vec![0, 1, 2]);

        let disjoint = [
            instance_spanning(3, 2.0, 3.0),
            instance_spanning(4, 0.0, 2.0),
        ];
        assert_eq!(clip_schedule_assign_lanes(&disjoint), vec![0, 0]);
    }

    fn instance_spanning(id: ClipInstanceId, start_time: f32, end_time: f32) -> ClipInstance {
        let mut instance = ClipInstance::new(id, 0, end_time - start_time);
        instance.start_time = start_time;
        instance
    }
}

#[cfg(test)]
mod preview_owner_tests {
    use super::*;

    fn make_world(schedule_count: usize) -> World {
        let mut world = World::new();
        world.insert_resource(HierarchyState::default());
        for _ in 0..schedule_count {
            world
                .entity()
                .with_clip_schedule(ClipSchedule::new())
                .with_animation_meta(AnimationMeta {
                    animation_type: AnimationType::Skeletal,
                    node_animation_scale: 1.0,
                })
                .build();
        }
        world
    }

    #[test]
    fn preview_owner_none_when_ambiguous() {
        let world = make_world(2);
        let owner = find_preview_owner(&world, 1);
        assert!(
            owner.is_none(),
            "expected None with 2 skeletal clip schedules"
        );
    }

    #[test]
    fn preview_owner_single_skeletal_schedule() {
        let world = make_world(1);
        let entity = *world.component_entities::<ClipSchedule>().first().unwrap();
        let owner = find_preview_owner(&world, 1);
        assert_eq!(owner, Some(entity), "expected the single skeletal schedule");
    }

    #[test]
    fn preview_owner_is_the_model_that_brought_the_clip_whatever_is_selected() {
        let mut world = make_world(2);
        let models = world.component_entities::<ClipSchedule>();
        let mut library = ClipLibrary::default();
        library.adopt_clip_of_model(1, models[0]);
        world.insert_resource(library);
        world.insert_resource(HierarchyState {
            selected_entity: Some(models[1]),
            ..Default::default()
        });

        assert_eq!(find_preview_owner(&world, 1), Some(models[0]));
        assert_eq!(find_preview_owner(&world, 2), Some(models[1]));
    }
}
