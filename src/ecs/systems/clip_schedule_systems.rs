use crate::ecs::component::{AnimationMeta, ClipSchedule};
use crate::ecs::resource::{AnimationType, ClipLibrary, HierarchyState};
use crate::ecs::systems::find_clip_schedule_owner;
use crate::ecs::systems::spring_bone_bake_systems::find_clip_model;
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::editable::{
    BlendMode, ClipGroup, ClipGroupId, ClipInstance, ClipInstanceId, SourceClipId,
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
        .filter(|instance| instance.is_active_at(time) && !is_in_muted_group(schedule, instance))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldClipInstance<'a> {
    pub instance: &'a ClipInstance,
    pub clip_time: f32,
}

/// Hold extrapolation: the instances that pose the model while no Override instance plays.
pub fn clip_schedule_held_instances<'a>(
    schedule: &'a ClipSchedule,
    time: f32,
    is_playable: impl Fn(&ClipInstance) -> bool,
) -> Vec<HeldClipInstance<'a>> {
    let (overrides, additives): (Vec<&ClipInstance>, Vec<&ClipInstance>) = schedule
        .instances
        .iter()
        .filter(|instance| !instance.muted && !is_in_muted_group(schedule, instance))
        .filter(|instance| is_playable(instance))
        .partition(|instance| instance.blend_mode == BlendMode::Override);
    if overrides.iter().any(|instance| instance.is_active_at(time)) {
        return Vec::new();
    }
    let Some(override_hold) = find_override_hold(&overrides, time) else {
        return Vec::new();
    };

    let held_additives = additives
        .into_iter()
        .filter(|instance| {
            let end_time = instance.end_time();
            override_hold.began_at <= end_time && end_time <= time
        })
        .map(|instance| HeldClipInstance {
            instance,
            clip_time: instance.clip_time_at_end(),
        });

    std::iter::once(override_hold.held)
        .chain(held_additives)
        .collect()
}

struct OverrideHold<'a> {
    held: HeldClipInstance<'a>,
    began_at: f32,
}

fn find_override_hold<'a>(overrides: &[&'a ClipInstance], time: f32) -> Option<OverrideHold<'a>> {
    let last_ended = overrides
        .iter()
        .filter(|instance| instance.end_time() <= time)
        .max_by(|a, b| a.end_time().total_cmp(&b.end_time()));
    if let Some(&instance) = last_ended {
        return Some(OverrideHold {
            held: HeldClipInstance {
                instance,
                clip_time: instance.clip_time_at_end(),
            },
            began_at: instance.end_time(),
        });
    }

    let first_upcoming = overrides
        .iter()
        .min_by(|a, b| a.start_time.total_cmp(&b.start_time))?;
    Some(OverrideHold {
        held: HeldClipInstance {
            instance: first_upcoming,
            clip_time: first_upcoming.clip_in,
        },
        began_at: f32::NEG_INFINITY,
    })
}

fn is_in_muted_group(schedule: &ClipSchedule, instance: &ClipInstance) -> bool {
    clip_schedule_find_group(schedule, instance.instance_id).is_some_and(|group| group.muted)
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
    world
        .iter_components::<ClipSchedule>()
        .filter(|(_, schedule)| {
            schedule
                .instances
                .iter()
                .any(|instance| instance.source_id == clip_id)
        })
        .map(|(entity, _)| entity)
        .min()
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

    fn schedule_of(instances: Vec<ClipInstance>) -> ClipSchedule {
        let mut schedule = ClipSchedule::new();
        schedule.instances = instances;
        schedule
    }

    fn held_among(
        schedule: &ClipSchedule,
        time: f32,
        is_playable: impl Fn(&ClipInstance) -> bool,
    ) -> Vec<(ClipInstanceId, f32)> {
        clip_schedule_held_instances(schedule, time, is_playable)
            .into_iter()
            .map(|held| (held.instance.instance_id, held.clip_time))
            .collect()
    }

    fn held_at(schedule: &ClipSchedule, time: f32) -> Vec<(ClipInstanceId, f32)> {
        held_among(schedule, time, |_| true)
    }

    fn additive_spanning(id: ClipInstanceId, start_time: f32, end_time: f32) -> ClipInstance {
        let mut instance = instance_spanning(id, start_time, end_time);
        instance.blend_mode = BlendMode::Additive;
        instance
    }

    #[test]
    fn nothing_is_held_while_an_override_instance_plays() {
        let schedule = schedule_of(vec![instance_spanning(0, 1.0, 3.0)]);

        assert_eq!(held_at(&schedule, 1.0), []);
        assert_eq!(held_at(&schedule, 2.9), []);
    }

    #[test]
    fn the_last_ended_instance_holds_its_end() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 1.0),
            instance_spanning(1, 2.0, 5.0),
        ]);

        assert_eq!(held_at(&schedule, 1.0), [(0, 1.0)]);
        assert_eq!(held_at(&schedule, 1.5), [(0, 1.0)]);
        assert_eq!(held_at(&schedule, 9.0), [(1, 3.0)]);
    }

    #[test]
    fn the_first_instance_holds_its_start_before_any_has_begun() {
        let mut trimmed = instance_spanning(1, 2.0, 5.0);
        trimmed.clip_in = 0.5;
        trimmed.clip_out = 3.5;
        let schedule = schedule_of(vec![instance_spanning(0, 6.0, 7.0), trimmed]);

        assert_eq!(held_at(&schedule, 0.0), [(1, 0.5)]);
    }

    #[test]
    fn an_unfinished_cycle_holds_the_clip_time_it_stopped_at() {
        let mut cycled = instance_spanning(0, 0.0, 2.0);
        cycled.cycle_count = 1.25;
        let schedule = schedule_of(vec![cycled]);

        assert_eq!(held_at(&schedule, 3.0), [(0, 0.5)]);
    }

    #[test]
    fn muted_instances_are_never_held() {
        let mut muted = instance_spanning(0, 0.0, 1.0);
        muted.muted = true;
        let mut muted_additive = additive_spanning(1, 0.0, 1.0);
        muted_additive.muted = true;
        let grouped = instance_spanning(2, 0.0, 1.0);
        let mut schedule = schedule_of(vec![muted, muted_additive, grouped]);
        let group_id = clip_schedule_create_group(&mut schedule, "muted".to_string());
        clip_schedule_add_to_group(&mut schedule, group_id, 2);
        schedule.groups[0].muted = true;

        assert_eq!(held_at(&schedule, 4.0), []);
    }

    #[test]
    fn an_additive_instance_alone_is_never_held() {
        let schedule = schedule_of(vec![additive_spanning(0, 0.0, 1.0)]);

        assert_eq!(held_at(&schedule, 4.0), []);
    }

    #[test]
    fn an_unplayable_instance_leaves_the_hold_to_a_playable_one() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 1.0),
            instance_spanning(1, 2.0, 3.0),
        ]);
        let is_playable = |instance: &ClipInstance| instance.instance_id == 0;

        assert_eq!(held_among(&schedule, 2.5, is_playable), [(0, 1.0)]);
        assert_eq!(held_among(&schedule, 5.0, is_playable), [(0, 1.0)]);
    }

    #[test]
    fn an_additive_instance_that_ends_with_the_held_override_is_held_with_it() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 2.0),
            additive_spanning(1, 0.0, 2.0),
        ]);

        assert_eq!(held_at(&schedule, 2.0), [(0, 2.0), (1, 2.0)]);
        assert_eq!(held_at(&schedule, 9.0), [(0, 2.0), (1, 2.0)]);
    }

    #[test]
    fn an_additive_instance_that_ends_during_the_hold_is_held_from_its_end() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 2.0),
            additive_spanning(1, 1.0, 4.0),
        ]);

        assert_eq!(held_at(&schedule, 3.0), [(0, 2.0)]);
        assert_eq!(held_at(&schedule, 4.0), [(0, 2.0), (1, 3.0)]);
    }

    #[test]
    fn an_additive_instance_that_ended_before_the_held_override_is_not_held() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 3.0),
            additive_spanning(1, 0.0, 2.0),
        ]);

        assert_eq!(held_at(&schedule, 3.0), [(0, 3.0)]);
    }

    #[test]
    fn an_additive_instance_that_ended_before_the_first_override_is_held() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 2.0, 3.0),
            additive_spanning(1, 0.0, 1.0),
        ]);

        assert_eq!(held_at(&schedule, 0.5), [(0, 0.0)]);
        assert_eq!(held_at(&schedule, 1.5), [(0, 0.0), (1, 1.0)]);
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
