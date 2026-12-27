use crate::ecs::component::{AnimationMeta, AwaitedClipSchedules, ClipSchedule};
use crate::ecs::resource::{AnimationType, ClipLibrary, HierarchyState};
use crate::ecs::systems::compute_crossfade_factor;
use crate::ecs::systems::find_clip_schedule_owner;
use crate::ecs::systems::spring_bone_bake_systems::find_clip_model;
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::editable::{
    BlendMode, ClipGroup, ClipGroupId, ClipInstance, ClipInstanceId, ClipTrackIndex, SourceClipId,
};

pub fn clip_schedule_add_instance(
    schedule: &mut ClipSchedule,
    source_id: SourceClipId,
    duration: f32,
) -> ClipInstanceId {
    clip_schedule_place_instance(schedule, source_id, 0.0, duration)
}

/// Adds an instance at `start_time` on the lowest track that is free for its length; only a
/// schedule's first instance holds before its start.
pub fn clip_schedule_place_instance(
    schedule: &mut ClipSchedule,
    source_id: SourceClipId,
    start_time: f32,
    duration: f32,
) -> ClipInstanceId {
    let id = schedule.next_instance_id;
    schedule.next_instance_id += 1;

    let mut instance = ClipInstance::new(id, source_id, duration);
    if !schedule.instances.is_empty() {
        instance.extrapolation = instance.extrapolation.without_start_hold();
    }
    instance.start_time = start_time;
    instance.track = clip_schedule_lowest_free_track(schedule, &instance);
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

/// How the instance that occupies a track relates to the time it is evaluated at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackPhase {
    Playing,
    HeldAtStart,
    HeldAtEnd,
}

/// One track's contribution to the pose; `influence` is the weight an Override replaces the layers
/// below with and the weight an Additive is added with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScheduleLayer<'a> {
    pub instance: &'a ClipInstance,
    pub phase: TrackPhase,
    pub influence: f32,
}

/// The instances that pose the model at `time`: at most one per track, bottom track first.
pub fn clip_schedule_layers<'a>(
    schedule: &'a ClipSchedule,
    time: f32,
    is_playable: impl Fn(&ClipInstance) -> bool,
) -> Vec<ScheduleLayer<'a>> {
    let candidates = find_layer_candidates(schedule, is_playable);
    let occupants: Vec<(&ClipInstance, TrackPhase)> = occupied_tracks(&candidates)
        .into_iter()
        .filter_map(|track| find_track_occupant(&candidates, track, time))
        .collect();
    let shown_instances: Vec<&ClipInstance> =
        occupants.iter().map(|(instance, _)| *instance).collect();

    stack_instances(schedule, &shown_instances, time)
        .into_iter()
        .zip(occupants)
        .map(|(stacked, (instance, phase))| ScheduleLayer {
            instance,
            phase,
            influence: stacked.influence,
        })
        .collect()
}

struct StackedInstance<'a> {
    override_below: Option<&'a ClipInstance>,
    influence: f32,
}

/// Stacks the instances the tracks show at `time`, bottom track first; an instance fades in over
/// the nearest Override below it that has influence.
fn stack_instances<'a>(
    schedule: &ClipSchedule,
    shown_instances: &[&'a ClipInstance],
    time: f32,
) -> Vec<StackedInstance<'a>> {
    let mut stacked = Vec::with_capacity(shown_instances.len());
    let mut override_below: Option<&ClipInstance> = None;

    for instance in shown_instances.iter().copied() {
        let weight = clip_schedule_effective_weight(schedule, instance.instance_id);
        let crossfade = compute_crossfade_over(override_below, instance, time);
        let influence = weight * crossfade;

        stacked.push(StackedInstance {
            override_below,
            influence,
        });
        if instance.blend_mode == BlendMode::Override && influence > 0.0 {
            override_below = Some(instance);
        }
    }

    stacked
}

fn find_layer_candidates<'a>(
    schedule: &'a ClipSchedule,
    is_playable: impl Fn(&ClipInstance) -> bool,
) -> Vec<&'a ClipInstance> {
    schedule
        .instances
        .iter()
        .filter(|instance| !instance.muted && !is_in_muted_group(schedule, instance))
        .filter(|instance| is_playable(instance))
        .collect()
}

fn occupied_tracks(candidates: &[&ClipInstance]) -> Vec<ClipTrackIndex> {
    let mut tracks: Vec<ClipTrackIndex> =
        candidates.iter().map(|instance| instance.track).collect();
    tracks.sort_unstable();
    tracks.dedup();
    tracks
}

/// A track shows the instance that plays; otherwise the last ended one holds its end, and when that
/// one holds nothing the next one holds its start.
fn find_track_occupant<'a>(
    candidates: &[&'a ClipInstance],
    track: ClipTrackIndex,
    time: f32,
) -> Option<(&'a ClipInstance, TrackPhase)> {
    let on_track = || {
        candidates
            .iter()
            .copied()
            .filter(move |instance| instance.track == track)
    };

    let playing = on_track()
        .filter(|instance| instance.is_active_at(time))
        .max_by(|a, b| a.start_time.total_cmp(&b.start_time));
    if let Some(instance) = playing {
        return Some((instance, TrackPhase::Playing));
    }

    let last_ended = on_track()
        .filter(|instance| instance.end_time() <= time)
        .max_by(|a, b| a.end_time().total_cmp(&b.end_time()));
    if let Some(instance) = last_ended.filter(|instance| instance.extrapolation.holds_end()) {
        return Some((instance, TrackPhase::HeldAtEnd));
    }

    let next = on_track()
        .filter(|instance| instance.start_time > time)
        .min_by(|a, b| a.start_time.total_cmp(&b.start_time))?;
    next.extrapolation
        .holds_start()
        .then_some((next, TrackPhase::HeldAtStart))
}

/// An Override fades in over the stretch it shares with the Override below it.
fn compute_crossfade_over(
    override_below: Option<&ClipInstance>,
    instance: &ClipInstance,
    time: f32,
) -> f32 {
    let faded_in_over =
        override_below.and_then(|below| Some((below, find_fade_end(below, instance)?)));
    let Some((below, fade_end)) = faded_in_over else {
        return 1.0;
    };

    compute_crossfade_factor(
        time,
        fade_end,
        instance.start_time,
        below.ease_out,
        instance.blend_mode.default_ease_in(),
    )
}

/// A stretch of time one instance occupies its track for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackSpan {
    pub instance_id: ClipInstanceId,
    pub track: ClipTrackIndex,
    pub phase: TrackPhase,
    pub start_time: f32,
    pub end_time: f32,
}

/// A stretch of a track that a fully weighted Override on a track above replaces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaskedSpan {
    pub track: ClipTrackIndex,
    pub start_time: f32,
    pub end_time: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScheduleSpans {
    pub occupied: Vec<TrackSpan>,
    pub masked: Vec<MaskedSpan>,
}

/// What every track shows between `window_start` and `window_end`, and where a track above hides it.
pub fn clip_schedule_spans(
    schedule: &ClipSchedule,
    window_start: f32,
    window_end: f32,
    is_playable: impl Fn(&ClipInstance) -> bool,
) -> ScheduleSpans {
    let candidates = find_layer_candidates(schedule, is_playable);
    let occupied: Vec<TrackSpan> = occupied_tracks(&candidates)
        .into_iter()
        .flat_map(|track| collect_track_spans(&candidates, track, window_start, window_end))
        .collect();

    let masked = collect_masked_spans(schedule, &candidates, &occupied);

    ScheduleSpans { occupied, masked }
}

/// A fully weighted Override masks every track below it once it has faded in over the Override
/// `stack_instances` crossfades it with.
fn collect_masked_spans(
    schedule: &ClipSchedule,
    candidates: &[&ClipInstance],
    occupied: &[TrackSpan],
) -> Vec<MaskedSpan> {
    let mut boundaries: Vec<f32> = occupied
        .iter()
        .flat_map(|span| [span.start_time, span.end_time])
        .collect();
    boundaries.sort_by(f32::total_cmp);
    boundaries.dedup();

    let mut masked: Vec<MaskedSpan> = Vec::new();
    for interval in boundaries.windows(2) {
        let (interval_start, interval_end) = (interval[0], interval[1]);
        let shown_instances: Vec<&ClipInstance> = occupied
            .iter()
            .filter(|span| span.start_time <= interval_start && interval_end <= span.end_time)
            .filter_map(|span| {
                candidates
                    .iter()
                    .copied()
                    .find(|instance| instance.instance_id == span.instance_id)
            })
            .collect();

        let masked_tracks =
            find_masked_tracks(schedule, &shown_instances, interval_start, interval_end);
        for (track, masked_from) in masked_tracks {
            if masked_from < interval_end {
                extend_masked_span(&mut masked, track, masked_from, interval_end);
            }
        }
    }

    masked.sort_by(|a, b| {
        a.track
            .cmp(&b.track)
            .then(a.start_time.total_cmp(&b.start_time))
    });
    masked
}

/// The tracks an interval's instances (bottom track first) hide, each with the time it is hidden from.
fn find_masked_tracks(
    schedule: &ClipSchedule,
    shown_instances: &[&ClipInstance],
    interval_start: f32,
    interval_end: f32,
) -> Vec<(ClipTrackIndex, f32)> {
    let time_inside_interval = (interval_start + interval_end) * 0.5;
    let stacked = stack_instances(schedule, shown_instances, time_inside_interval);

    let replaced_from: Vec<Option<f32>> = shown_instances
        .iter()
        .zip(&stacked)
        .map(|(instance, stacked)| {
            let replaces_tracks_below = instance.blend_mode == BlendMode::Override
                && clip_schedule_effective_weight(schedule, instance.instance_id) >= 1.0;
            let fade_end = stacked
                .override_below
                .and_then(|below| find_fade_end(below, instance));

            replaces_tracks_below
                .then(|| fade_end.map_or(interval_start, |fade_end| fade_end.max(interval_start)))
        })
        .collect();

    shown_instances
        .iter()
        .enumerate()
        .filter_map(|(layer, instance)| {
            let masked_from = replaced_from[layer + 1..]
                .iter()
                .flatten()
                .copied()
                .min_by(f32::total_cmp)?;
            Some((instance.track, masked_from))
        })
        .collect()
}

fn extend_masked_span(
    masked: &mut Vec<MaskedSpan>,
    track: ClipTrackIndex,
    start_time: f32,
    end_time: f32,
) {
    let previous = masked.iter_mut().rev().find(|span| span.track == track);
    match previous {
        Some(previous) if previous.end_time == start_time => previous.end_time = end_time,
        Some(_) | None => masked.push(MaskedSpan {
            track,
            start_time,
            end_time,
        }),
    }
}

fn find_fade_end(below: &ClipInstance, above: &ClipInstance) -> Option<f32> {
    fades_in_over(below, above).then(|| below.end_time().min(above.end_time()))
}

fn fades_in_over(below: &ClipInstance, above: &ClipInstance) -> bool {
    below.blend_mode == BlendMode::Override
        && above.blend_mode == BlendMode::Override
        && below.start_time <= above.start_time
        && above.start_time < below.end_time()
}

fn collect_track_spans(
    candidates: &[&ClipInstance],
    track: ClipTrackIndex,
    window_start: f32,
    window_end: f32,
) -> Vec<TrackSpan> {
    let mut boundaries: Vec<f32> = candidates
        .iter()
        .filter(|instance| instance.track == track)
        .flat_map(|instance| [instance.start_time, instance.end_time()])
        .filter(|time| window_start < *time && *time < window_end)
        .chain([window_start, window_end])
        .collect();
    boundaries.sort_by(f32::total_cmp);
    boundaries.dedup();

    let mut spans: Vec<TrackSpan> = Vec::new();
    for interval in boundaries.windows(2) {
        let (start_time, end_time) = (interval[0], interval[1]);
        let midpoint = (start_time + end_time) * 0.5;
        let Some((instance, phase)) = find_track_occupant(candidates, track, midpoint) else {
            continue;
        };

        match spans.last_mut() {
            Some(previous)
                if previous.instance_id == instance.instance_id
                    && previous.phase == phase
                    && previous.end_time == start_time =>
            {
                previous.end_time = end_time;
            }
            Some(_) | None => spans.push(TrackSpan {
                instance_id: instance.instance_id,
                track,
                phase,
                start_time,
                end_time,
            }),
        }
    }

    spans
}

fn is_in_muted_group(schedule: &ClipSchedule, instance: &ClipInstance) -> bool {
    clip_schedule_find_group(schedule, instance.instance_id).is_some_and(|group| group.muted)
}

/// A track is free for an instance when nothing on it overlaps it or blends another way.
fn is_track_free_for(
    schedule: &ClipSchedule,
    track: ClipTrackIndex,
    instance: &ClipInstance,
) -> bool {
    schedule
        .instances
        .iter()
        .filter(|other| other.track == track && other.instance_id != instance.instance_id)
        .all(|other| {
            other.blend_mode == instance.blend_mode
                && !other.overlaps(instance.start_time, instance.end_time())
        })
}

/// The lowest track that is free for the instance.
pub fn clip_schedule_lowest_free_track(
    schedule: &ClipSchedule,
    instance: &ClipInstance,
) -> ClipTrackIndex {
    find_free_track_from(schedule, 0, instance)
}

fn find_free_track_from(
    schedule: &ClipSchedule,
    lowest_track: ClipTrackIndex,
    instance: &ClipInstance,
) -> ClipTrackIndex {
    let above_every_track = lowest_track + schedule.instances.len();

    (lowest_track..above_every_track)
        .find(|track| is_track_free_for(schedule, *track, instance))
        .unwrap_or(above_every_track)
}

/// Moves an edited instance to the first track at or above its own that is free for it.
pub fn clip_schedule_settle_instance_track(
    schedule: &mut ClipSchedule,
    instance_id: ClipInstanceId,
) {
    let Some(settled_track) = schedule
        .instances
        .iter()
        .find(|instance| instance.instance_id == instance_id)
        .map(|instance| find_free_track_from(schedule, instance.track, instance))
    else {
        return;
    };

    if let Some(instance) = schedule
        .instances
        .iter_mut()
        .find(|instance| instance.instance_id == instance_id)
    {
        instance.track = settled_track;
    }
}

/// Copies an instance to the end of the original, into its group and onto the first track at or
/// above its own that is free for the copy.
pub fn clip_schedule_duplicate_instance(
    schedule: &mut ClipSchedule,
    instance_id: ClipInstanceId,
) -> Option<ClipInstanceId> {
    let original = schedule
        .instances
        .iter()
        .find(|instance| instance.instance_id == instance_id)?;

    let mut duplicate = original.clone();
    duplicate.instance_id = schedule.next_instance_id;
    duplicate.start_time = original.end_time();
    duplicate.extrapolation = original.extrapolation.without_start_hold();
    duplicate.track = find_free_track_from(schedule, original.track, &duplicate);

    let duplicate_id = duplicate.instance_id;
    let group_id = clip_schedule_find_group(schedule, instance_id).map(|group| group.id);
    schedule.next_instance_id += 1;
    schedule.instances.push(duplicate);
    if let Some(group_id) = group_id {
        clip_schedule_add_to_group(schedule, group_id, duplicate_id);
    }
    Some(duplicate_id)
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

/// Repoint the schedule's first instance at a newly selected clip and settle it on a free track.
/// Reselecting the clip the schedule already plays is a no-op, so user-trimmed `clip_out`
/// (e.g. a drag-extended effect clip) survives double-click / combo reselection.
pub fn clip_schedule_switch_source(
    schedule: &mut ClipSchedule,
    source_id: SourceClipId,
    duration: f32,
) {
    let Some(first) = schedule.instances.first_mut() else {
        return;
    };
    if first.source_id == source_id {
        return;
    }
    first.source_id = source_id;
    first.clip_in = 0.0;
    first.clip_out = duration;

    let first_id = first.instance_id;
    clip_schedule_settle_instance_track(schedule, first_id);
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

/// A schedule of the history can name a clip that left the library since; the entity plays the rest.
pub fn keep_instances_of_library_clips(world: &World, schedule: &ClipSchedule) -> ClipSchedule {
    let Some(library) = world.get_resource::<ClipLibrary>() else {
        return schedule.clone();
    };
    let mut playable = schedule.clone();
    playable
        .instances
        .retain(|instance| library.get(instance.source_id).is_some());

    playable
}

/// Gives the entities that played the clips of `model_entity` before it left their schedules back,
/// on the ids its load gave those clips.
pub fn restore_awaited_clip_schedules(
    world: &mut World,
    model_entity: Entity,
    reloaded: &[(SourceClipId, Option<SourceClipId>)],
) {
    let Some(awaited) = world
        .get_component::<AwaitedClipSchedules>(model_entity)
        .cloned()
    else {
        return;
    };
    world.remove_component::<AwaitedClipSchedules>(model_entity);

    for (entity, mut schedule_before) in awaited.schedules {
        schedule_before.rebind_clips(reloaded);
        let restored = keep_instances_of_library_clips(world, &schedule_before);
        if let Some(schedule) = world.get_component_mut::<ClipSchedule>(entity) {
            *schedule = restored;
        }
    }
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
    use thyllore_anim_core::editable::Extrapolation;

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
    fn an_instance_that_grew_with_its_new_source_leaves_the_track_of_its_neighbour() {
        let mut schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 1.0),
            instance_spanning(1, 1.0, 2.0),
        ]);

        clip_schedule_switch_source(&mut schedule, 7, 1.5);

        assert_eq!(schedule.instances[0].track, 1);
        assert_eq!(schedule.instances[1].track, 0);
    }

    fn schedule_of(instances: Vec<ClipInstance>) -> ClipSchedule {
        let mut schedule = ClipSchedule::new();
        schedule.next_instance_id = instances.len() as ClipInstanceId;
        schedule.instances = instances;
        schedule
    }

    fn instance_spanning(id: ClipInstanceId, start_time: f32, end_time: f32) -> ClipInstance {
        let mut instance = ClipInstance::new(id, 0, end_time - start_time);
        instance.start_time = start_time;
        instance
    }

    fn on_track(mut instance: ClipInstance, track: ClipTrackIndex) -> ClipInstance {
        instance.track = track;
        instance
    }

    fn extrapolating(mut instance: ClipInstance, extrapolation: Extrapolation) -> ClipInstance {
        instance.extrapolation = extrapolation;
        instance
    }

    fn additive(mut instance: ClipInstance) -> ClipInstance {
        instance.blend_mode = BlendMode::Additive;
        instance.extrapolation = Extrapolation::default_for(BlendMode::Additive);
        instance
    }

    fn layers_among(
        schedule: &ClipSchedule,
        time: f32,
        is_playable: impl Fn(&ClipInstance) -> bool,
    ) -> Vec<(ClipInstanceId, TrackPhase)> {
        clip_schedule_layers(schedule, time, is_playable)
            .into_iter()
            .map(|layer| (layer.instance.instance_id, layer.phase))
            .collect()
    }

    fn layers_at(schedule: &ClipSchedule, time: f32) -> Vec<(ClipInstanceId, TrackPhase)> {
        layers_among(schedule, time, |_| true)
    }

    #[test]
    fn hold_keeps_both_ends_of_an_instance() {
        let schedule = schedule_of(vec![instance_spanning(0, 1.0, 2.0)]);

        assert_eq!(layers_at(&schedule, 0.5), [(0, TrackPhase::HeldAtStart)]);
        assert_eq!(layers_at(&schedule, 1.5), [(0, TrackPhase::Playing)]);
        assert_eq!(layers_at(&schedule, 2.5), [(0, TrackPhase::HeldAtEnd)]);
    }

    #[test]
    fn hold_forward_keeps_only_the_end() {
        let schedule = schedule_of(vec![extrapolating(
            instance_spanning(0, 1.0, 2.0),
            Extrapolation::HoldForward,
        )]);

        assert_eq!(layers_at(&schedule, 0.5), []);
        assert_eq!(layers_at(&schedule, 2.5), [(0, TrackPhase::HeldAtEnd)]);
    }

    #[test]
    fn nothing_contributes_only_while_the_instance_plays() {
        let schedule = schedule_of(vec![extrapolating(
            instance_spanning(0, 1.0, 2.0),
            Extrapolation::Nothing,
        )]);

        assert_eq!(layers_at(&schedule, 0.5), []);
        assert_eq!(layers_at(&schedule, 1.5), [(0, TrackPhase::Playing)]);
        assert_eq!(layers_at(&schedule, 2.5), []);
    }

    #[test]
    fn the_next_instance_of_a_track_ends_the_hold_of_the_previous_one() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 1.0),
            instance_spanning(1, 2.0, 3.0),
        ]);

        assert_eq!(layers_at(&schedule, 1.5), [(0, TrackPhase::HeldAtEnd)]);
        assert_eq!(layers_at(&schedule, 2.5), [(1, TrackPhase::Playing)]);
        assert_eq!(layers_at(&schedule, 3.5), [(1, TrackPhase::HeldAtEnd)]);
    }

    #[test]
    fn an_instance_that_holds_nothing_leaves_the_gap_to_the_start_of_the_next_one() {
        let schedule = schedule_of(vec![
            extrapolating(instance_spanning(0, 0.0, 1.0), Extrapolation::Nothing),
            instance_spanning(1, 2.0, 3.0),
        ]);

        assert_eq!(layers_at(&schedule, 1.5), [(1, TrackPhase::HeldAtStart)]);
    }

    #[test]
    fn a_held_additive_keeps_adding_while_an_override_plays() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 2.0),
            on_track(additive(instance_spanning(1, 0.0, 1.0)), 1),
        ]);

        assert_eq!(
            layers_at(&schedule, 1.5),
            [(0, TrackPhase::Playing), (1, TrackPhase::HeldAtEnd)]
        );
    }

    #[test]
    fn additives_on_separate_tracks_stack_their_held_ends() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 2.0),
            on_track(additive(instance_spanning(1, 2.0, 3.0)), 1),
            on_track(additive(instance_spanning(2, 3.0, 4.0)), 2),
        ]);

        assert_eq!(
            layers_at(&schedule, 3.5),
            [
                (0, TrackPhase::HeldAtEnd),
                (1, TrackPhase::HeldAtEnd),
                (2, TrackPhase::Playing)
            ]
        );
    }

    #[test]
    fn additives_on_one_track_replace_each_other() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 2.0),
            on_track(additive(instance_spanning(1, 2.0, 3.0)), 1),
            on_track(additive(instance_spanning(2, 3.0, 4.0)), 1),
        ]);

        assert_eq!(
            layers_at(&schedule, 3.5),
            [(0, TrackPhase::HeldAtEnd), (2, TrackPhase::Playing)]
        );
    }

    #[test]
    fn an_override_that_holds_nothing_shows_the_hold_of_the_track_below() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 1.0),
            on_track(
                extrapolating(instance_spanning(1, 1.0, 2.0), Extrapolation::Nothing),
                1,
            ),
        ]);

        assert_eq!(layers_at(&schedule, 2.5), [(0, TrackPhase::HeldAtEnd)]);
    }

    #[test]
    fn muted_and_unplayable_instances_are_not_layers() {
        let mut muted = instance_spanning(0, 0.0, 1.0);
        muted.muted = true;
        let schedule = schedule_of(vec![
            muted,
            on_track(instance_spanning(1, 0.0, 1.0), 1),
            on_track(instance_spanning(2, 0.0, 1.0), 2),
        ]);

        assert_eq!(
            layers_among(&schedule, 1.5, |instance| instance.instance_id != 1),
            [(2, TrackPhase::HeldAtEnd)]
        );
    }

    #[test]
    fn an_instance_of_a_muted_group_is_not_a_layer() {
        let mut schedule = schedule_of(vec![instance_spanning(0, 0.0, 1.0)]);
        let group_id = clip_schedule_create_group(&mut schedule, "muted".to_string());
        clip_schedule_add_to_group(&mut schedule, group_id, 0);
        schedule.groups[0].muted = true;

        assert_eq!(layers_at(&schedule, 0.5), []);
    }

    #[test]
    fn an_override_fades_in_over_the_override_it_overlaps() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 2.0),
            on_track(instance_spanning(1, 1.0, 3.0), 1),
        ]);

        let influence_at = |time: f32| clip_schedule_layers(&schedule, time, |_| true)[1].influence;

        assert!(influence_at(1.25) < influence_at(1.75));
        assert_eq!(influence_at(2.5), 1.0);
    }

    #[test]
    fn an_override_that_ends_first_has_faded_in_by_its_own_end() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 10.0),
            on_track(instance_spanning(1, 2.0, 4.0), 1),
        ]);

        let influence_at = |time: f32| clip_schedule_layers(&schedule, time, |_| true)[1].influence;
        let spans = clip_schedule_spans(&schedule, 0.0, 12.0, |_| true);

        assert!(influence_at(2.5) < influence_at(3.5));
        assert_eq!(influence_at(5.0), 1.0);
        assert_eq!(
            spans.masked,
            [MaskedSpan {
                track: 0,
                start_time: 4.0,
                end_time: 12.0
            }]
        );
    }

    #[test]
    fn a_held_override_replaces_an_override_that_plays_below_it() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 3.0, 5.0),
            on_track(instance_spanning(1, 1.0, 2.0), 1),
        ]);

        let layers = clip_schedule_layers(&schedule, 4.0, |_| true);

        assert_eq!(layers[1].phase, TrackPhase::HeldAtEnd);
        assert_eq!(layers[1].influence, 1.0);
    }

    fn schedule_with_a_held_start_between_two_overrides() -> ClipSchedule {
        schedule_of(vec![
            instance_spanning(0, 0.0, 10.0),
            on_track(instance_spanning(1, 2.0, 4.0), 1),
            on_track(
                extrapolating(instance_spanning(2, 1.0, 3.0), Extrapolation::HoldForward),
                2,
            ),
        ])
    }

    #[test]
    fn an_override_without_influence_is_not_what_the_override_above_fades_in_over() {
        let schedule = schedule_with_a_held_start_between_two_overrides();
        let top_influence = |playable: fn(&ClipInstance) -> bool| {
            clip_schedule_layers(&schedule, 1.5, playable)
                .into_iter()
                .find(|layer| layer.instance.instance_id == 2)
                .map(|layer| layer.influence)
        };

        let layers = clip_schedule_layers(&schedule, 1.5, |_| true);
        assert_eq!(layers[1].phase, TrackPhase::HeldAtStart);
        assert_eq!(layers[1].influence, 0.0);

        let without_the_held_start = top_influence(|instance| instance.instance_id != 1);
        assert!(without_the_held_start < Some(1.0));
        assert_eq!(top_influence(|_| true), without_the_held_start);
    }

    #[test]
    fn an_override_without_influence_does_not_start_the_mask_of_the_override_above() {
        let schedule = schedule_with_a_held_start_between_two_overrides();

        let spans = clip_schedule_spans(&schedule, 0.0, 12.0, |_| true);

        let masked: Vec<(ClipTrackIndex, f32, f32)> = spans
            .masked
            .iter()
            .map(|span| (span.track, span.start_time, span.end_time))
            .collect();
        assert_eq!(masked, [(0, 2.0, 12.0), (1, 2.0, 12.0)]);
    }

    #[test]
    fn spans_follow_the_instance_each_track_shows() {
        let schedule = schedule_of(vec![
            extrapolating(instance_spanning(0, 1.0, 2.0), Extrapolation::HoldForward),
            instance_spanning(1, 3.0, 4.0),
        ]);

        let spans = clip_schedule_spans(&schedule, 0.0, 5.0, |_| true);

        let shown: Vec<(ClipInstanceId, TrackPhase, f32, f32)> = spans
            .occupied
            .iter()
            .map(|span| (span.instance_id, span.phase, span.start_time, span.end_time))
            .collect();
        assert_eq!(
            shown,
            [
                (0, TrackPhase::Playing, 1.0, 2.0),
                (0, TrackPhase::HeldAtEnd, 2.0, 3.0),
                (1, TrackPhase::Playing, 3.0, 4.0),
                (1, TrackPhase::HeldAtEnd, 4.0, 5.0),
            ]
        );
        assert!(spans.masked.is_empty());
    }

    #[test]
    fn a_full_weight_override_masks_the_tracks_below_it() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 4.0),
            on_track(
                extrapolating(instance_spanning(1, 1.0, 2.0), Extrapolation::HoldForward),
                1,
            ),
        ]);

        let spans = clip_schedule_spans(&schedule, 0.0, 5.0, |_| true);

        let masked: Vec<(ClipTrackIndex, f32, f32)> = spans
            .masked
            .iter()
            .map(|span| (span.track, span.start_time, span.end_time))
            .collect();
        assert_eq!(masked, [(0, 2.0, 5.0)]);
    }

    #[test]
    fn a_held_override_masks_the_instance_that_plays_below_it() {
        let schedule = schedule_of(vec![
            extrapolating(instance_spanning(0, 3.0, 4.0), Extrapolation::Nothing),
            on_track(
                extrapolating(instance_spanning(1, 1.0, 2.0), Extrapolation::HoldForward),
                1,
            ),
        ]);

        let spans = clip_schedule_spans(&schedule, 0.0, 5.0, |_| true);

        let masked: Vec<(ClipTrackIndex, f32, f32)> = spans
            .masked
            .iter()
            .map(|span| (span.track, span.start_time, span.end_time))
            .collect();
        assert_eq!(masked, [(0, 3.0, 4.0)]);
    }

    #[test]
    fn an_override_masks_every_track_below_once_it_replaced_the_override_under_it() {
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 10.0),
            on_track(instance_spanning(1, 0.0, 2.0), 1),
            on_track(instance_spanning(2, 1.0, 4.0), 2),
        ]);
        assert_eq!(
            clip_schedule_layers(&schedule, 3.0, |_| true)[2].influence,
            1.0
        );

        let spans = clip_schedule_spans(&schedule, 0.0, 12.0, |_| true);

        let masked: Vec<(ClipTrackIndex, f32, f32)> = spans
            .masked
            .iter()
            .map(|span| (span.track, span.start_time, span.end_time))
            .collect();
        assert_eq!(masked, [(0, 2.0, 12.0), (1, 2.0, 12.0)]);
    }

    #[test]
    fn additives_and_partial_overrides_mask_nothing() {
        let mut partial = on_track(instance_spanning(1, 0.0, 4.0), 1);
        partial.weight = 0.5;
        let schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 4.0),
            partial,
            on_track(additive(instance_spanning(2, 0.0, 4.0)), 2),
        ]);

        assert!(clip_schedule_spans(&schedule, 0.0, 5.0, |_| true)
            .masked
            .is_empty());
    }

    #[test]
    fn a_placed_instance_takes_the_lowest_track_free_for_its_length() {
        let mut schedule = ClipSchedule::new();
        let first = clip_schedule_place_instance(&mut schedule, 0, 0.0, 2.0);
        let overlapping = clip_schedule_place_instance(&mut schedule, 0, 1.0, 2.0);
        let following = clip_schedule_place_instance(&mut schedule, 0, 2.0, 1.0);

        let track_of = |instance_id: ClipInstanceId| {
            schedule
                .instances
                .iter()
                .find(|instance| instance.instance_id == instance_id)
                .map(|instance| instance.track)
        };
        assert_eq!(track_of(first), Some(0));
        assert_eq!(track_of(overlapping), Some(1));
        assert_eq!(track_of(following), Some(0));
    }

    #[test]
    fn an_instance_that_grew_into_its_neighbour_settles_on_the_track_above() {
        let mut schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 4.0),
            instance_spanning(1, 3.0, 5.0),
            on_track(instance_spanning(2, 0.0, 5.0), 1),
        ]);

        clip_schedule_settle_instance_track(&mut schedule, 0);

        assert_eq!(schedule.instances[0].track, 2);
        assert_eq!(schedule.instances[1].track, 0);
    }

    #[test]
    fn an_instance_on_a_free_track_stays_where_it_is() {
        let mut schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 1.0),
            on_track(instance_spanning(1, 2.0, 3.0), 3),
        ]);

        clip_schedule_settle_instance_track(&mut schedule, 1);

        assert_eq!(schedule.instances[1].track, 3);
    }

    #[test]
    fn an_additive_leaves_the_track_of_the_override_it_adds_to() {
        let mut schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 2.0),
            additive(instance_spanning(1, 5.0, 6.0)),
        ]);

        clip_schedule_settle_instance_track(&mut schedule, 1);

        assert_eq!(
            layers_at(&schedule, 5.5),
            [(0, TrackPhase::HeldAtEnd), (1, TrackPhase::Playing)]
        );
    }

    #[test]
    fn a_duplicated_additive_does_not_take_the_track_of_an_override() {
        let mut schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 2.0),
            on_track(additive(instance_spanning(1, 2.0, 3.0)), 1),
            on_track(additive(instance_spanning(2, 3.0, 4.0)), 1),
        ]);

        clip_schedule_duplicate_instance(&mut schedule, 1);

        assert_eq!(schedule.instances[3].track, 2);
    }

    #[test]
    fn a_duplicate_never_lands_below_the_original() {
        let mut schedule = schedule_of(vec![
            instance_spanning(0, 1.0, 2.0),
            on_track(instance_spanning(1, 0.0, 1.0), 2),
            on_track(instance_spanning(2, 1.0, 2.0), 2),
        ]);

        clip_schedule_duplicate_instance(&mut schedule, 1);

        assert_eq!(schedule.instances[3].track, 3);
    }

    #[test]
    fn a_duplicate_joins_the_group_of_the_original() {
        let mut schedule = schedule_of(vec![instance_spanning(0, 0.0, 1.0)]);
        let group_id = clip_schedule_create_group(&mut schedule, "upper body".to_string());
        clip_schedule_add_to_group(&mut schedule, group_id, 0);
        schedule.groups[0].muted = true;

        let duplicate_id = clip_schedule_duplicate_instance(&mut schedule, 0).unwrap();

        assert_eq!(
            clip_schedule_find_group(&schedule, duplicate_id).map(|group| group.id),
            Some(group_id)
        );
        assert_eq!(clip_schedule_effective_weight(&schedule, duplicate_id), 0.0);
    }

    #[test]
    fn only_the_first_placed_instance_holds_before_its_start() {
        let mut schedule = ClipSchedule::new();

        clip_schedule_place_instance(&mut schedule, 0, 1.0, 2.0);
        clip_schedule_place_instance(&mut schedule, 0, 3.0, 1.0);

        assert_eq!(schedule.instances[0].extrapolation, Extrapolation::Hold);
        assert_eq!(
            schedule.instances[1].extrapolation,
            Extrapolation::HoldForward
        );
    }

    #[test]
    fn a_duplicate_leaves_the_original_playing_before_it_starts() {
        let mut schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 1.0),
            instance_spanning(1, 1.0, 2.0),
        ]);

        clip_schedule_duplicate_instance(&mut schedule, 0);

        assert_eq!(
            layers_among(&schedule, 0.5, |_| true),
            [(0, TrackPhase::Playing)]
        );
    }

    #[test]
    fn a_duplicate_follows_the_original_and_keeps_its_settings() {
        let mut schedule = schedule_of(vec![on_track(additive(instance_spanning(0, 1.0, 2.0)), 3)]);
        schedule.next_instance_id = 1;

        let duplicate_id = clip_schedule_duplicate_instance(&mut schedule, 0).unwrap();

        let duplicate = &schedule.instances[1];
        assert_eq!(duplicate.instance_id, duplicate_id);
        assert_eq!(duplicate.start_time, 2.0);
        assert_eq!(duplicate.track, 3);
        assert_eq!(duplicate.blend_mode, BlendMode::Additive);
        assert_eq!(duplicate.extrapolation, Extrapolation::HoldForward);
    }

    #[test]
    fn a_duplicate_moves_to_a_free_track_when_the_original_is_followed() {
        let mut schedule = schedule_of(vec![
            instance_spanning(0, 0.0, 1.0),
            instance_spanning(1, 1.0, 2.0),
        ]);

        clip_schedule_duplicate_instance(&mut schedule, 0);

        assert_eq!(schedule.instances[2].track, 1);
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
