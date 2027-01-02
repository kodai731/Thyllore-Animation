use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thyllore_scene_core::SceneComponent;

use super::scalar_clip_systems::schedule_entity_clip;
use crate::asset::AssetStorage;
use crate::ecs::component::{
    ClipGroupRecord, ClipInstanceRecord, ClipSchedule, ClipScheduleRecord, ScheduledClipRef,
};
use crate::ecs::resource::{ClipLibrary, TimelineState};
use crate::ecs::world::{Entity, World};
use crate::hooks::scene::{
    decode_component, encode_scene_value, SceneComponentHook, SceneComponentRole, SceneValue,
};
use crate::scene::find_scene_clip_file;
use thyllore_anim_core::editable::{
    BlendMode, ClipGroup, ClipInstance, ClipInstanceId, EaseType, Extrapolation, SourceClipId,
};

impl SceneComponent for ClipScheduleRecord {
    const TYPE_KEY: &'static str = "clip_schedule";
    const PERSISTED_FIELDS: &'static [&'static str] = &["instances", "groups"];
}

inventory::submit! { CLIP_SCHEDULE_SCENE_COMPONENT }

const CLIP_SCHEDULE_SCENE_COMPONENT: SceneComponentHook = SceneComponentHook {
    type_key: ClipScheduleRecord::TYPE_KEY,
    role: SceneComponentRole::Attachment,
    entities: entities_with_schedule_or_record,
    capture: capture_clip_schedule,
    apply: apply_clip_schedule,
};

fn entities_with_schedule_or_record(world: &World) -> Vec<Entity> {
    let entities: BTreeSet<Entity> = world
        .component_entities::<ClipSchedule>()
        .into_iter()
        .chain(world.component_entities::<ClipScheduleRecord>())
        .collect();

    entities.into_iter().collect()
}

/// A scene file names no schedule without instances: the entity starts with the schedule of its load.
fn capture_clip_schedule(world: &World, entity: Entity) -> Option<SceneValue> {
    let record = record_entity_clip_schedule(world, entity, ScheduleRecordReader::SceneFile)?;
    if record.instances.is_empty() {
        return None;
    }

    encode_scene_value(&record).ok()
}

/// Who reads a schedule record back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScheduleRecordReader {
    /// A later run, which finds a clip only by what a scene file can name.
    SceneFile,
    /// The scene that stays open, where a clip another model brought keeps its library id.
    OpenScene,
}

/// The entity's schedule with the library id of each clip, also when it holds no instance; an
/// entity whose clips are not loaded yet gives the schedule it still waits for.
pub fn record_entity_clip_schedule(
    world: &World,
    entity: Entity,
    reader: ScheduleRecordReader,
) -> Option<ClipScheduleRecord> {
    if let Some(schedule) = world.get_component::<ClipSchedule>(entity) {
        return Some(record_clip_schedule(world, entity, schedule, reader));
    }

    let awaited_record = world.get_component::<ClipScheduleRecord>(entity)?;
    Some(match reader {
        ScheduleRecordReader::OpenScene => awaited_record.clone(),
        ScheduleRecordReader::SceneFile => record_without_clips_of_other_models(awaited_record),
    })
}

/// A group names its instances by position, so it follows them to the positions that stay.
fn record_without_clips_of_other_models(record: &ClipScheduleRecord) -> ClipScheduleRecord {
    let kept_positions: Vec<usize> = record
        .instances
        .iter()
        .enumerate()
        .filter(|(_, instance)| !instance.clip.brought_by_another_model)
        .map(|(position, _)| position)
        .collect();

    let groups = record
        .groups
        .iter()
        .map(|group| ClipGroupRecord {
            instances: group
                .instances
                .iter()
                .filter_map(|position| kept_positions.iter().position(|kept| kept == position))
                .collect(),
            ..group.clone()
        })
        .collect();

    ClipScheduleRecord {
        instances: kept_positions
            .iter()
            .map(|position| record.instances[*position].clone())
            .collect(),
        groups,
    }
}

fn apply_clip_schedule(
    world: &mut World,
    _assets: &mut AssetStorage,
    entity: Entity,
    value: &SceneValue,
) -> anyhow::Result<()> {
    request_recorded_clip_schedule(world, entity, decode_component(value)?);
    Ok(())
}

/// Schedules what `record` holds on the entity; a record that names model clips waits for their load.
pub fn request_recorded_clip_schedule(
    world: &mut World,
    entity: Entity,
    record: ClipScheduleRecord,
) {
    let waits_for_model_clips = record
        .instances
        .iter()
        .any(|instance| instance.clip.brought_by_model);

    world.insert_component(entity, record);
    if !waits_for_model_clips {
        resolve_requested_clip_schedule(world, entity);
    }
}

/// Keeps the entity's schedule as a record, so a reload of its model file restores the layout.
/// A record the entity still waits for stays as it is.
pub fn request_played_clip_schedule(world: &mut World, entity: Entity) {
    if world.has_component::<ClipScheduleRecord>(entity) {
        return;
    }
    let Some(schedule) = world.get_component::<ClipSchedule>(entity) else {
        return;
    };

    let record = record_clip_schedule(world, entity, schedule, ScheduleRecordReader::OpenScene);
    world.insert_component(entity, record);
}

/// Replaces the entity's schedule with the one it waits for, now that its clips are loaded.
/// An instance whose clip is missing is left out; when every recorded instance is, the schedule is
/// not replaced. A record without instances gives a schedule without instances.
pub fn resolve_requested_clip_schedule(world: &mut World, entity: Entity) {
    let Some(record) = world.get_component::<ClipScheduleRecord>(entity).cloned() else {
        return;
    };
    world.remove_component::<ClipScheduleRecord>(entity);
    let replaced_schedule = world.get_component::<ClipSchedule>(entity).cloned();
    world.remove_component::<ClipSchedule>(entity);

    let schedule = build_recorded_schedule(world, entity, &record);
    let is_every_clip_missing = schedule.instances.is_empty() && !record.instances.is_empty();
    if is_every_clip_missing {
        if let Some(replaced_schedule) = replaced_schedule {
            world.insert_component(entity, replaced_schedule);
        }
        return;
    }

    if let Some(replaced_schedule) = replaced_schedule {
        remove_orphaned_user_clips(world, &replaced_schedule, &schedule);
    }
    world.insert_component(entity, schedule);
    deselect_clip_instances(world, entity);
}

/// The rebuilt schedule numbers its instances anew, so a selection in the replaced one names none.
fn deselect_clip_instances(world: &World, entity: Entity) {
    let Some(mut timeline) = world.get_resource_mut::<TimelineState>() else {
        return;
    };

    let selects_entity = timeline
        .selected_clip_instance
        .is_some_and(|(selected_entity, _)| selected_entity == entity);
    if selects_entity {
        timeline.selected_clip_instance = None;
    }
}

/// `schedule` as a record of `entity`, with the library id of each clip the entity's file did not bring.
pub fn record_clip_schedule(
    world: &World,
    entity: Entity,
    schedule: &ClipSchedule,
    reader: ScheduleRecordReader,
) -> ClipScheduleRecord {
    let recorded: Vec<(ClipInstanceId, ClipInstanceRecord)> = schedule
        .instances
        .iter()
        .filter_map(|instance| {
            let clip = record_clip_ref(world, entity, instance.source_id, reader)?;
            Some((instance.instance_id, record_clip_instance(instance, clip)))
        })
        .collect();

    let groups = schedule
        .groups
        .iter()
        .map(|group| ClipGroupRecord {
            name: group.name.clone(),
            instances: recorded
                .iter()
                .enumerate()
                .filter(|(_, (instance_id, _))| group.contains_instance(*instance_id))
                .map(|(position, _)| position)
                .collect(),
            muted: group.muted,
            weight: group.weight,
        })
        .collect();

    ClipScheduleRecord {
        instances: recorded.into_iter().map(|(_, record)| record).collect(),
        groups,
    }
}

/// `None` for a clip the library does not hold, and in a scene file for a clip another model brought:
/// a file cannot name it.
fn record_clip_ref(
    world: &World,
    entity: Entity,
    clip_id: SourceClipId,
    reader: ScheduleRecordReader,
) -> Option<ScheduledClipRef> {
    let library = world.get_resource::<ClipLibrary>()?;
    let clip_name = library.clip_name(clip_id)?;

    if library.model_clip_owner(clip_id) == Some(entity) {
        let same_name_position = library.same_name_position(clip_id)?;

        return Some(ScheduledClipRef {
            clip: clip_name.to_string(),
            file: None,
            brought_by_model: true,
            same_name_position,
            library_clip: None,
            brought_by_another_model: false,
        });
    }
    let brought_by_another_model = library.is_model_clip(clip_id);
    if brought_by_another_model && reader == ScheduleRecordReader::SceneFile {
        return None;
    }
    Some(ScheduledClipRef {
        clip: clip_name.to_string(),
        file: find_scene_clip_file(world, clip_id),
        brought_by_model: false,
        same_name_position: 0,
        library_clip: Some(clip_id),
        brought_by_another_model,
    })
}

fn record_clip_instance(instance: &ClipInstance, clip: ScheduledClipRef) -> ClipInstanceRecord {
    ClipInstanceRecord {
        clip,
        track: instance.track,
        start_time: instance.start_time,
        clip_in: instance.clip_in,
        clip_out: instance.clip_out,
        speed: instance.speed,
        cycle_count: instance.cycle_count,
        weight: instance.weight,
        blend_mode: instance.blend_mode.name().to_string(),
        extrapolation: instance.extrapolation.name().to_string(),
        ease_in: instance.ease_in.name().to_string(),
        ease_out: instance.ease_out.name().to_string(),
        muted: instance.muted,
    }
}

fn build_recorded_schedule(
    world: &World,
    entity: Entity,
    record: &ClipScheduleRecord,
) -> ClipSchedule {
    let mut schedule = ClipSchedule::new();
    let mut resolved_clips: Vec<(&ScheduledClipRef, Option<SourceClipId>)> = Vec::new();
    let mut instance_ids: Vec<Option<ClipInstanceId>> = Vec::new();

    for instance_record in &record.instances {
        let clip_ref = &instance_record.clip;
        let known_clip = resolved_clips
            .iter()
            .find(|(known_ref, _)| *known_ref == clip_ref)
            .map(|(_, clip_id)| *clip_id);
        let clip_id = known_clip.unwrap_or_else(|| {
            let clip_id = find_recorded_clip(world, entity, clip_ref);
            resolved_clips.push((clip_ref, clip_id));
            clip_id
        });

        let Some(clip_id) = clip_id else {
            log_warn!(
                "Scene schedules clip {} which is not loaded; the instance is left out",
                clip_ref.clip
            );
            instance_ids.push(None);
            continue;
        };
        let instance_id = schedule.next_instance_id;
        schedule.next_instance_id += 1;
        schedule.instances.push(build_recorded_instance(
            instance_id,
            clip_id,
            instance_record,
        ));
        instance_ids.push(Some(instance_id));
    }

    for group_record in &record.groups {
        let mut group = ClipGroup::new(schedule.next_group_id, group_record.name.clone());
        schedule.next_group_id += 1;
        group.muted = group_record.muted;
        group.weight = group_record.weight;
        group.instance_ids = group_record
            .instances
            .iter()
            .filter_map(|position| instance_ids.get(*position).copied().flatten())
            .collect();
        schedule.groups.push(group);
    }

    schedule
}

/// A name the engine does not know keeps the value a new instance starts with.
fn build_recorded_instance(
    instance_id: ClipInstanceId,
    clip_id: SourceClipId,
    record: &ClipInstanceRecord,
) -> ClipInstance {
    let mut instance = ClipInstance::new(instance_id, clip_id, 0.0);
    instance.track = record.track;
    instance.start_time = record.start_time;
    instance.clip_in = record.clip_in;
    instance.clip_out = record.clip_out;
    instance.speed = record.speed;
    instance.cycle_count = record.cycle_count;
    instance.weight = record.weight;
    instance.muted = record.muted;

    if let Some(blend_mode) = BlendMode::from_name(&record.blend_mode) {
        instance.blend_mode = blend_mode;
    }
    instance.extrapolation = Extrapolation::from_name(&record.extrapolation)
        .unwrap_or_else(|| Extrapolation::default_for(instance.blend_mode));
    if let Some(ease_in) = EaseType::from_name(&record.ease_in) {
        instance.ease_in = ease_in;
    }
    if let Some(ease_out) = EaseType::from_name(&record.ease_out) {
        instance.ease_out = ease_out;
    }

    instance
}

fn find_recorded_clip(
    world: &World,
    entity: Entity,
    clip_ref: &ScheduledClipRef,
) -> Option<SourceClipId> {
    let recorded_user_clip = clip_ref.library_clip.filter(|clip_id| {
        world
            .get_resource::<ClipLibrary>()
            .is_some_and(|library| library.get(*clip_id).is_some())
    });
    if recorded_user_clip.is_some() {
        return recorded_user_clip;
    }

    if !clip_ref.brought_by_model {
        return find_saved_clip(
            world,
            &clip_ref.clip,
            clip_ref.file.as_deref(),
            SavedClipChoice::PreferUnscheduled,
        );
    }

    let library = world.get_resource::<ClipLibrary>()?;
    library.find_model_clip_at(entity, &clip_ref.clip, clip_ref.same_name_position)
}

/// A user clip only the replaced schedule played leaves the library with it; a clip the record of
/// another entity waits for stays.
fn remove_orphaned_user_clips(world: &World, replaced: &ClipSchedule, schedule: &ClipSchedule) {
    let still_scheduled: BTreeSet<SourceClipId> = world
        .iter_components::<ClipSchedule>()
        .map(|(_, other)| other)
        .chain([schedule])
        .flat_map(|other| other.instances.iter().map(|instance| instance.source_id))
        .chain(find_awaited_clips(world))
        .collect();
    let Some(mut library) = world.get_resource_mut::<ClipLibrary>() else {
        return;
    };

    for instance in &replaced.instances {
        let clip_id = instance.source_id;
        if !still_scheduled.contains(&clip_id) && !library.is_model_clip(clip_id) {
            library.remove(clip_id);
        }
    }
}

fn find_awaited_clips(world: &World) -> Vec<SourceClipId> {
    world
        .iter_components::<ClipScheduleRecord>()
        .flat_map(|(waiting_entity, record)| {
            record.instances.iter().filter_map(move |instance| {
                find_recorded_clip(world, waiting_entity, &instance.clip)
            })
        })
        .collect()
}

/// What scene files held before `clip_schedule`: one clip, played from the start.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScheduledClip {
    pub clip: String,
    #[serde(default)]
    pub file: Option<String>,
}

impl SceneComponent for ScheduledClip {
    const TYPE_KEY: &'static str = "clip";
    const PERSISTED_FIELDS: &'static [&'static str] = &["clip", "file"];
}

inventory::submit! { SCHEDULED_CLIP_SCENE_COMPONENT }

const SCHEDULED_CLIP_SCENE_COMPONENT: SceneComponentHook = SceneComponentHook {
    type_key: ScheduledClip::TYPE_KEY,
    role: SceneComponentRole::Attachment,
    entities: entities_without_saved_clip,
    capture: capture_no_scheduled_clip,
    apply: apply_scheduled_clip,
};

fn entities_without_saved_clip(_: &World) -> Vec<Entity> {
    Vec::new()
}

fn capture_no_scheduled_clip(_: &World, _: Entity) -> Option<SceneValue> {
    None
}

fn apply_scheduled_clip(
    world: &mut World,
    _assets: &mut AssetStorage,
    entity: Entity,
    value: &SceneValue,
) -> anyhow::Result<()> {
    let scheduled: ScheduledClip = decode_component(value)?;
    let unscheduled_clip = find_saved_clip(
        world,
        &scheduled.clip,
        scheduled.file.as_deref(),
        SavedClipChoice::Unscheduled,
    );
    match unscheduled_clip {
        Some(clip_id) => schedule_entity_clip(world, entity, clip_id),
        None => log_warn!(
            "Scene references clip {} which is not loaded; an empty clip is scheduled instead",
            scheduled.clip
        ),
    }
    Ok(())
}

/// Which of the library clips a saved reference names may be taken.
#[derive(Clone, Copy)]
enum SavedClipChoice {
    /// Only a clip no entity schedules: the reference says nothing about who played it.
    Unscheduled,
    /// A clip no entity schedules when there is one, otherwise one another entity plays too.
    PreferUnscheduled,
}

/// Lowest-id library clip a saved reference names: the one from the saved file, otherwise by name.
fn find_saved_clip(
    world: &World,
    clip_name: &str,
    scene_file: Option<&str>,
    choice: SavedClipChoice,
) -> Option<SourceClipId> {
    let scheduled_clip_ids: BTreeSet<SourceClipId> = world
        .iter_components::<ClipSchedule>()
        .flat_map(|(_, schedule)| schedule.instances.iter().map(|i| i.source_id))
        .collect();
    let library = world.get_resource::<ClipLibrary>()?;
    let find_clip = |is_saved_clip: &dyn Fn(SourceClipId, &str) -> bool| {
        let named_clip_ids = || {
            library
                .source_clips
                .iter()
                .filter(|(id, source)| is_saved_clip(**id, source.name()))
                .map(|(id, _)| *id)
        };
        let unscheduled_clip = named_clip_ids()
            .filter(|id| !scheduled_clip_ids.contains(id))
            .min();

        match choice {
            SavedClipChoice::Unscheduled => unscheduled_clip,
            SavedClipChoice::PreferUnscheduled => {
                unscheduled_clip.or_else(|| named_clip_ids().min())
            }
        }
    };

    let clip_from_file = scene_file.and_then(|scene_file| {
        find_clip(&|clip_id, _| find_scene_clip_file(world, clip_id).as_deref() == Some(scene_file))
    });
    clip_from_file.or_else(|| find_clip(&|_, library_clip_name| library_clip_name == clip_name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::systems::{
        clip_library_register_and_activate, clip_schedule_add_to_group, clip_schedule_create_group,
        clip_schedule_place_instance, find_entity_clip_id,
    };
    use thyllore_anim_core::editable::EditableAnimationClip;

    fn world_with_clips_named_take(
        clip_files: &[&str],
    ) -> (World, AssetStorage, Vec<SourceClipId>) {
        let mut world = World::new();
        let mut assets = AssetStorage::new();
        let mut library = ClipLibrary::new();
        let clip_ids = clip_files
            .iter()
            .map(|clip_file| {
                let clip = EditableAnimationClip::new(0);
                let clip_id =
                    clip_library_register_and_activate(&mut library, &mut assets, "take", clip);
                library.bind_read_file(clip_id, std::path::Path::new(clip_file));
                clip_id
            })
            .collect();
        world.insert_resource(library);

        (world, assets, clip_ids)
    }

    fn register_clip(world: &World, assets: &mut AssetStorage, name: &str) -> SourceClipId {
        clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            assets,
            name,
            EditableAnimationClip::new(0),
        )
    }

    fn save_and_restore_on_a_new_entity(
        world: &mut World,
        assets: &mut AssetStorage,
        entity: Entity,
    ) -> Entity {
        let saved = capture_clip_schedule(world, entity).expect("clip schedule");
        let restored_entity = world.spawn();

        world.remove_component::<ClipSchedule>(entity);
        apply_clip_schedule(world, assets, restored_entity, &saved).unwrap();
        restored_entity
    }

    #[test]
    fn clips_sharing_a_name_are_told_apart_by_their_file() {
        let (mut world, mut assets, clip_ids) = world_with_clips_named_take(&[
            "assets/animations/take.anim.ron",
            "assets/animations/take_2.anim.ron",
        ]);
        let entity = world.spawn();
        schedule_entity_clip(&mut world, entity, clip_ids[1]);

        let restored_entity = save_and_restore_on_a_new_entity(&mut world, &mut assets, entity);

        assert_eq!(
            find_entity_clip_id(&world, restored_entity),
            Some(clip_ids[1])
        );
    }

    #[test]
    fn unsaved_clip_files_of_one_name_are_told_apart_by_their_directory() {
        let (mut world, mut assets, clip_ids) = world_with_clips_named_take(&[
            "thyllore_walk_clips/take.anim.ron",
            "thyllore_run_clips/take.anim.ron",
        ]);
        let entity = world.spawn();
        schedule_entity_clip(&mut world, entity, clip_ids[1]);

        let restored_entity = save_and_restore_on_a_new_entity(&mut world, &mut assets, entity);

        assert_eq!(
            find_entity_clip_id(&world, restored_entity),
            Some(clip_ids[1])
        );
    }

    #[test]
    fn clip_without_a_file_is_found_by_its_name() {
        let (world, mut assets, _) = world_with_clips_named_take(&[]);
        let unsaved_clip_id = register_clip(&world, &mut assets, "unsaved");

        assert_eq!(
            find_saved_clip(&world, "unsaved", None, SavedClipChoice::Unscheduled),
            Some(unsaved_clip_id)
        );
    }

    #[test]
    fn a_scene_from_before_clip_schedules_plays_its_clip_from_the_start() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let clip_id = register_clip(&world, &mut assets, "walk");
        let entity = world.spawn();
        let saved = encode_scene_value(&ScheduledClip {
            clip: "walk".to_string(),
            file: None,
        })
        .unwrap();

        apply_scheduled_clip(&mut world, &mut assets, entity, &saved).unwrap();

        let schedule = world.get_component::<ClipSchedule>(entity).unwrap();
        assert_eq!(schedule.instances.len(), 1);
        assert_eq!(schedule.instances[0].source_id, clip_id);
        assert_eq!(schedule.instances[0].start_time, 0.0);
    }

    #[test]
    fn the_layout_of_a_schedule_survives_the_scene_file() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let walk = register_clip(&world, &mut assets, "walk");
        let lean = register_clip(&world, &mut assets, "lean");
        let entity = world.spawn();
        let mut schedule = ClipSchedule::new();
        clip_schedule_place_instance(&mut schedule, walk, 0.0, 2.0);
        let lean_id = clip_schedule_place_instance(&mut schedule, lean, 0.5, 1.0);
        let repeated_lean_id = clip_schedule_place_instance(&mut schedule, lean, 2.0, 1.0);
        {
            let lean_instance = &mut schedule.instances[1];
            lean_instance.blend_mode = BlendMode::Additive;
            lean_instance.extrapolation = Extrapolation::Nothing;
            lean_instance.weight = 0.5;
            lean_instance.muted = true;
            lean_instance.ease_out = EaseType::EaseInOut;
        }
        let group_id = clip_schedule_create_group(&mut schedule, "upper body".to_string());
        clip_schedule_add_to_group(&mut schedule, group_id, lean_id);
        clip_schedule_add_to_group(&mut schedule, group_id, repeated_lean_id);
        world.insert_component(entity, schedule.clone());

        let restored_entity = save_and_restore_on_a_new_entity(&mut world, &mut assets, entity);

        assert_eq!(
            world.get_component::<ClipSchedule>(restored_entity),
            Some(&schedule)
        );
    }

    #[test]
    fn a_schedule_that_names_model_clips_waits_for_the_model() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let entity = world.spawn();
        let model_clip_id = register_clip(&world, &mut assets, "Take 001");
        world
            .resource_mut::<ClipLibrary>()
            .adopt_clip_of_model(model_clip_id, entity);
        let mut schedule = ClipSchedule::new();
        clip_schedule_place_instance(&mut schedule, model_clip_id, 1.0, 2.0);
        world.insert_component(entity, schedule.clone());
        let saved = capture_clip_schedule(&world, entity).expect("clip schedule");
        world.remove_component::<ClipSchedule>(entity);

        apply_clip_schedule(&mut world, &mut assets, entity, &saved).unwrap();
        assert!(!world.has_component::<ClipSchedule>(entity));
        assert_eq!(capture_clip_schedule(&world, entity), Some(saved));

        resolve_requested_clip_schedule(&mut world, entity);
        assert_eq!(world.get_component::<ClipSchedule>(entity), Some(&schedule));
        assert!(!world.has_component::<ClipScheduleRecord>(entity));
    }

    #[test]
    fn an_instance_whose_clip_is_missing_is_left_out() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let walk = register_clip(&world, &mut assets, "walk");
        let lean = register_clip(&world, &mut assets, "lean");
        let entity = world.spawn();
        let mut schedule = ClipSchedule::new();
        clip_schedule_place_instance(&mut schedule, lean, 0.0, 1.0);
        clip_schedule_place_instance(&mut schedule, walk, 1.0, 2.0);
        world.insert_component(entity, schedule);
        let saved = capture_clip_schedule(&world, entity).expect("clip schedule");
        world.remove_component::<ClipSchedule>(entity);
        world.resource_mut::<ClipLibrary>().remove(lean);

        apply_clip_schedule(&mut world, &mut assets, entity, &saved).unwrap();

        let restored = world.get_component::<ClipSchedule>(entity).unwrap();
        let restored_clips: Vec<SourceClipId> = restored
            .instances
            .iter()
            .map(|instance| instance.source_id)
            .collect();
        assert_eq!(restored_clips, [walk]);
    }

    #[test]
    fn a_saved_schedule_keeps_a_clip_another_entity_plays_too() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let walk = register_clip(&world, &mut assets, "walk");
        let other_entity = world.spawn();
        schedule_entity_clip(&mut world, other_entity, walk);
        let entity = world.spawn();
        schedule_entity_clip(&mut world, entity, walk);

        request_played_clip_schedule(&mut world, entity);
        resolve_requested_clip_schedule(&mut world, entity);

        assert_eq!(find_entity_clip_id(&world, entity), Some(walk));
    }

    #[test]
    fn clips_of_one_name_without_a_file_go_to_one_entity_each() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let first_clip = register_clip(&world, &mut assets, "walk");
        let second_clip = register_clip(&world, &mut assets, "walk");
        let first_entity = world.spawn();
        schedule_entity_clip(&mut world, first_entity, first_clip);
        let second_entity = world.spawn();
        schedule_entity_clip(&mut world, second_entity, second_clip);

        request_played_clip_schedule(&mut world, second_entity);
        resolve_requested_clip_schedule(&mut world, second_entity);

        assert_eq!(
            find_entity_clip_id(&world, second_entity),
            Some(second_clip)
        );
    }

    #[test]
    fn unsaved_clips_of_one_name_on_one_entity_survive_a_reload() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let first_clip = register_clip(&world, &mut assets, "walk");
        let second_clip = register_clip(&world, &mut assets, "walk");
        let entity = world.spawn();
        let mut schedule = ClipSchedule::new();
        clip_schedule_place_instance(&mut schedule, first_clip, 0.0, 1.0);
        clip_schedule_place_instance(&mut schedule, second_clip, 1.0, 1.0);
        world.insert_component(entity, schedule.clone());

        request_played_clip_schedule(&mut world, entity);
        resolve_requested_clip_schedule(&mut world, entity);

        assert_eq!(world.get_component::<ClipSchedule>(entity), Some(&schedule));
        let library = world.resource::<ClipLibrary>();
        assert!(library.get(first_clip).is_some());
        assert!(library.get(second_clip).is_some());
    }

    fn wait_for_model_clip_and(
        world: &mut World,
        assets: &mut AssetStorage,
        user_clip: SourceClipId,
    ) -> Entity {
        let entity = world.spawn();
        let model_clip = register_clip(world, assets, "Take 001");
        world
            .resource_mut::<ClipLibrary>()
            .adopt_clip_of_model(model_clip, entity);
        let mut schedule = ClipSchedule::new();
        clip_schedule_place_instance(&mut schedule, model_clip, 0.0, 2.0);
        clip_schedule_place_instance(&mut schedule, user_clip, 0.5, 1.0);
        world.insert_component(entity, schedule);
        let saved = capture_clip_schedule(world, entity).expect("clip schedule");
        world.remove_component::<ClipSchedule>(entity);

        apply_clip_schedule(world, assets, entity, &saved).unwrap();
        entity
    }

    #[test]
    fn a_record_the_entity_waits_for_is_not_replaced_by_the_schedule_left_on_it() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let lean = register_clip(&world, &mut assets, "lean");
        let entity = wait_for_model_clip_and(&mut world, &mut assets, lean);
        let waiting_record = world.get_component::<ClipScheduleRecord>(entity).cloned();
        schedule_entity_clip(&mut world, entity, lean);

        request_played_clip_schedule(&mut world, entity);

        assert_eq!(
            world.get_component::<ClipScheduleRecord>(entity).cloned(),
            waiting_record
        );
    }

    #[test]
    fn a_clip_the_record_of_another_entity_waits_for_stays_in_the_library() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let lean = register_clip(&world, &mut assets, "lean");
        let walk = register_clip(&world, &mut assets, "walk");
        wait_for_model_clip_and(&mut world, &mut assets, lean);
        let entity = world.spawn();
        schedule_entity_clip(&mut world, entity, walk);
        request_played_clip_schedule(&mut world, entity);
        let mut replaced_schedule = ClipSchedule::new();
        clip_schedule_place_instance(&mut replaced_schedule, lean, 0.0, 1.0);
        world.insert_component(entity, replaced_schedule);

        resolve_requested_clip_schedule(&mut world, entity);

        assert!(world.resource::<ClipLibrary>().get(lean).is_some());
    }

    #[test]
    fn a_record_whose_clip_left_the_library_finds_it_again_by_name() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let removed_clip = register_clip(&world, &mut assets, "walk");
        let entity = world.spawn();
        schedule_entity_clip(&mut world, entity, removed_clip);
        request_played_clip_schedule(&mut world, entity);
        world.remove_component::<ClipSchedule>(entity);
        world.resource_mut::<ClipLibrary>().remove(removed_clip);
        let same_name_clip = register_clip(&world, &mut assets, "walk");

        resolve_requested_clip_schedule(&mut world, entity);

        assert_eq!(find_entity_clip_id(&world, entity), Some(same_name_clip));
    }

    #[test]
    fn model_clips_of_one_name_are_told_apart_by_their_order_in_the_file() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let model = world.spawn();
        let model_clips: Vec<SourceClipId> = (0..2)
            .map(|_| {
                let clip_id = register_clip(&world, &mut assets, "Take 001");
                world
                    .resource_mut::<ClipLibrary>()
                    .adopt_clip_of_model(clip_id, model);
                clip_id
            })
            .collect();
        schedule_entity_clip(&mut world, model, model_clips[1]);

        let record = record_entity_clip_schedule(&world, model, ScheduleRecordReader::OpenScene)
            .expect("record");
        world.remove_component::<ClipSchedule>(model);
        request_recorded_clip_schedule(&mut world, model, record);
        resolve_requested_clip_schedule(&mut world, model);

        assert_eq!(find_entity_clip_id(&world, model), Some(model_clips[1]));
    }

    #[test]
    fn a_model_clip_keeps_its_place_in_the_file_when_an_earlier_one_of_its_name_is_edited() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let model = world.spawn();
        let model_clips: Vec<SourceClipId> = (0..2)
            .map(|_| {
                let clip_id = register_clip(&world, &mut assets, "Take 001");
                world
                    .resource_mut::<ClipLibrary>()
                    .adopt_clip_of_model(clip_id, model);
                clip_id
            })
            .collect();
        schedule_entity_clip(&mut world, model, model_clips[1]);

        world.resource_mut::<ClipLibrary>().get_mut(model_clips[0]);
        let record = record_entity_clip_schedule(&world, model, ScheduleRecordReader::SceneFile)
            .expect("record");

        assert_eq!(record.instances[0].clip.same_name_position, 1);
    }

    #[test]
    fn a_scene_file_leaves_the_clip_of_another_model_out_of_a_record_that_still_waits() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let other_model = world.spawn();
        let other_model_clip = register_clip(&world, &mut assets, "Take 001");
        let model = world.spawn();
        let own_clip = register_clip(&world, &mut assets, "walk");
        {
            let mut library = world.resource_mut::<ClipLibrary>();
            library.adopt_clip_of_model(other_model_clip, other_model);
            library.adopt_clip_of_model(own_clip, model);
        }
        let mut schedule = ClipSchedule::new();
        clip_schedule_place_instance(&mut schedule, other_model_clip, 0.0, 1.0);
        let own_instance = clip_schedule_place_instance(&mut schedule, own_clip, 1.0, 2.0);
        let group_id = clip_schedule_create_group(&mut schedule, "body".to_string());
        clip_schedule_add_to_group(&mut schedule, group_id, own_instance);
        world.insert_component(model, schedule);

        request_played_clip_schedule(&mut world, model);
        world.remove_component::<ClipSchedule>(model);
        let saved = record_entity_clip_schedule(&world, model, ScheduleRecordReader::SceneFile)
            .expect("record");
        let kept_open = record_entity_clip_schedule(&world, model, ScheduleRecordReader::OpenScene)
            .expect("record");

        let saved_clip_names: Vec<&str> = saved
            .instances
            .iter()
            .map(|instance| instance.clip.clip.as_str())
            .collect();
        assert_eq!(saved_clip_names, ["walk"]);
        assert_eq!(saved.groups[0].instances, [0]);
        assert_eq!(kept_open.instances.len(), 2);
        assert_eq!(kept_open.groups[0].instances, [1]);
    }

    fn schedule_clip_of_another_model(world: &mut World, assets: &mut AssetStorage) -> Entity {
        let other_model = world.spawn();
        let other_model_clip = register_clip(world, assets, "Take 001");
        world
            .resource_mut::<ClipLibrary>()
            .adopt_clip_of_model(other_model_clip, other_model);
        let entity = world.spawn();
        schedule_entity_clip(world, entity, other_model_clip);

        entity
    }

    #[test]
    fn a_reload_keeps_the_clip_another_model_brought() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let entity = schedule_clip_of_another_model(&mut world, &mut assets);
        let schedule = world.get_component::<ClipSchedule>(entity).cloned();

        request_played_clip_schedule(&mut world, entity);
        resolve_requested_clip_schedule(&mut world, entity);

        assert_eq!(
            world.get_component::<ClipSchedule>(entity).cloned(),
            schedule
        );
    }

    #[test]
    fn a_scene_file_does_not_name_the_clip_another_model_brought() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let entity = schedule_clip_of_another_model(&mut world, &mut assets);

        assert_eq!(capture_clip_schedule(&world, entity), None);
    }

    #[test]
    fn a_rebuilt_schedule_drops_the_selection_of_its_entity() {
        let (mut world, mut assets, _) = world_with_clips_named_take(&[]);
        let walk = register_clip(&world, &mut assets, "walk");
        let entity = world.spawn();
        let other_entity = world.spawn();
        schedule_entity_clip(&mut world, entity, walk);
        world.insert_resource(TimelineState::default());

        world.resource_mut::<TimelineState>().selected_clip_instance = Some((other_entity, 1));
        request_played_clip_schedule(&mut world, entity);
        resolve_requested_clip_schedule(&mut world, entity);
        assert_eq!(
            world.resource::<TimelineState>().selected_clip_instance,
            Some((other_entity, 1))
        );

        world.resource_mut::<TimelineState>().selected_clip_instance = Some((entity, 1));
        request_played_clip_schedule(&mut world, entity);
        resolve_requested_clip_schedule(&mut world, entity);
        assert_eq!(
            world.resource::<TimelineState>().selected_clip_instance,
            None
        );
    }

    #[test]
    fn a_recorded_schedule_without_instances_comes_back_without_instances() {
        let (mut world, _assets, _) = world_with_clips_named_take(&[]);
        let entity = world.spawn();
        let mut schedule = ClipSchedule::new();
        clip_schedule_create_group(&mut schedule, "upper body".to_string());
        world.insert_component(entity, schedule.clone());

        let record = record_entity_clip_schedule(&world, entity, ScheduleRecordReader::OpenScene)
            .expect("record");
        world.remove_component::<ClipSchedule>(entity);
        request_recorded_clip_schedule(&mut world, entity, record);

        assert_eq!(capture_clip_schedule(&world, entity), None);
        assert_eq!(world.get_component::<ClipSchedule>(entity), Some(&schedule));
    }
}
