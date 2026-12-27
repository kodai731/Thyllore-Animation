use std::any::Any;

use crate::ecs::resource::{ClipEdit, ClipPresence, EditEntry, EditHistory};
use crate::ecs::systems::{
    ClipScheduleEdit, RecordedClipDeletion, RecordedModelScale, RecordedSkeletonEdit,
};
use crate::ecs::world::Entity;
use thyllore_anim_core::editable::SourceClipId;
use thyllore_anim_core::SkeletonId;
use thyllore_history_core::StackSide;

pub(crate) fn entry_as<T: Any>(entry: &EditEntry) -> Option<&T> {
    (entry as &dyn Any).downcast_ref()
}

pub(crate) fn entry_as_mut<T: Any>(entry: &mut EditEntry) -> Option<&mut T> {
    (entry as &mut dyn Any).downcast_mut()
}

/// A skeleton that left the scene cannot take a snapshot back, so its entries leave with it.
pub(crate) fn forget_skeleton_edits(
    history: &mut EditHistory,
    released_skeleton_ids: &[SkeletonId],
) {
    history.release_matching(|_, entry| names_skeleton(entry, released_skeleton_ids));
}

fn names_skeleton(entry: &EditEntry, skeleton_ids: &[SkeletonId]) -> bool {
    entry_as::<RecordedSkeletonEdit>(entry)
        .is_some_and(|edit| skeleton_ids.contains(&edit.skeleton_id()))
}

/// A reload gives a model's clips new ids. `reloaded` pairs the id each released clip had with
/// the id it has now; a schedule edit that names a clip the load did not bring back leaves.
pub(crate) fn rebind_released_clips(
    history: &mut EditHistory,
    reloaded: &[(SourceClipId, Option<SourceClipId>)],
) {
    history.release_matching(|_, entry| !rebind_entry_schedules(entry, reloaded));
}

/// `false` when a schedule edit the entry would write names a clip that did not come back.
fn rebind_entry_schedules(
    entry: &mut EditEntry,
    reloaded: &[(SourceClipId, Option<SourceClipId>)],
) -> bool {
    if let Some(schedule_edit) = entry_as_mut::<ClipScheduleEdit>(entry) {
        return schedule_edit.rebind_clips(reloaded);
    }
    if let Some(deletion) = entry_as_mut::<RecordedClipDeletion>(entry) {
        for (_, schedule) in deletion.released_schedules_mut() {
            schedule.rebind_clips(reloaded);
        }
    }

    true
}

/// A model whose contents left the scene has nothing a bake can be taken back from. A clip that stays
/// keeps the lengths of that bake, so its edits beneath the bake, reached only through it, leave too.
pub(crate) fn forget_model_scales(history: &mut EditHistory, released_model: Entity) {
    let mut scaled_clips_of_undo: Vec<SourceClipId> = Vec::new();
    let mut scaled_clips_of_redo: Vec<SourceClipId> = Vec::new();

    history.release_matching(|side, entry| {
        let clips_of_forgotten_scales = match side {
            StackSide::Undo => &mut scaled_clips_of_undo,
            StackSide::Redo => &mut scaled_clips_of_redo,
        };

        match entry_as::<RecordedModelScale>(entry) {
            Some(scale) if scale.model() == released_model => {
                clips_of_forgotten_scales.extend(scale.clips());
                true
            }
            Some(_) => false,
            None => find_edited_clip(entry)
                .is_some_and(|clip_id| clips_of_forgotten_scales.contains(&clip_id)),
        }
    });
}

fn find_edited_clip(entry: &EditEntry) -> Option<SourceClipId> {
    entry_as::<ClipEdit>(entry)
        .map(ClipEdit::clip_id)
        .or_else(|| entry_as::<ClipPresence>(entry).map(ClipPresence::clip_id))
        .or_else(|| entry_as::<RecordedClipDeletion>(entry).map(RecordedClipDeletion::clip_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::AssetStorage;
    use crate::ecs::component::ClipSchedule;
    use crate::ecs::resource::{
        ClipLibrary, ClipOrigin, ClipRevision, HistoryCommand, ModelScaleEdit,
    };
    use crate::ecs::systems::clip_schedule_add_instance;
    use crate::ecs::systems::edit_history_systems::test_support::apply_history;
    use crate::ecs::world::World;
    use glam::Vec3;
    use thyllore_anim_core::editable::EditableAnimationClip;

    const RELEASED_MODEL: Entity = 1;
    const STAYING_MODEL: Entity = 2;
    const SCALED_CLIP: SourceClipId = 7;
    const OTHER_CLIP: SourceClipId = 8;

    fn record_scale(history: &mut EditHistory, model: Entity, clips: &[SourceClipId]) {
        let edit = ModelScaleEdit {
            model,
            factor: 0.01,
            clips: clips.to_vec(),
        };
        history.record(RecordedModelScale::new(
            &edit,
            Vec3::splat(0.01),
            "Apply model scale",
        ));
    }

    fn record_clip_edit(
        history: &mut EditHistory,
        clip_id: SourceClipId,
        description: &'static str,
    ) {
        let before = ClipRevision {
            clip: EditableAnimationClip::new(clip_id, "before".to_string()),
            origin: ClipOrigin::User,
        };
        history.record(ClipEdit::new(clip_id, before, description));
    }

    /// Every clip edit is undone, so the redo stack holds them with the oldest edit next.
    fn undo_clip_edits(history: EditHistory, undo_count: usize) -> EditHistory {
        let mut world = World::new();
        let mut assets = AssetStorage::new();
        let mut library = ClipLibrary::new();
        for clip_id in [SCALED_CLIP, OTHER_CLIP] {
            library.restore(
                clip_id,
                crate::ecs::resource::RemovedClip {
                    source: thyllore_anim_core::editable::SourceClip::new(
                        clip_id,
                        EditableAnimationClip::new(clip_id, "clip".to_string()),
                    ),
                    origin: ClipOrigin::User,
                },
            );
        }
        world.insert_resource(library);
        world.insert_resource(history);

        for _ in 0..undo_count {
            apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        }
        world.remove_resource::<EditHistory>().expect("history")
    }

    #[test]
    fn released_model_takes_the_edits_of_its_scaled_clips_from_before_the_scale() {
        let mut history = EditHistory::default();
        record_clip_edit(&mut history, SCALED_CLIP, "scaled clip before the scale");
        record_clip_edit(&mut history, OTHER_CLIP, "other clip before the scale");
        record_scale(&mut history, RELEASED_MODEL, &[SCALED_CLIP]);
        record_clip_edit(&mut history, SCALED_CLIP, "scaled clip after the scale");

        forget_model_scales(&mut history, RELEASED_MODEL);

        assert_eq!(
            history.undo_descriptions(),
            ["scaled clip after the scale", "other clip before the scale"]
        );
    }

    #[test]
    fn released_model_takes_the_undone_edits_of_its_scaled_clips_from_after_the_undone_scale() {
        let mut history = EditHistory::default();
        record_scale(&mut history, RELEASED_MODEL, &[SCALED_CLIP]);
        record_clip_edit(&mut history, SCALED_CLIP, "scaled clip after the scale");
        record_clip_edit(&mut history, OTHER_CLIP, "other clip after the scale");
        let mut history = undo_clip_edits(history, 2);
        history.release_matching(|_, _| false);

        forget_model_scales(&mut history, RELEASED_MODEL);

        assert!(!history.can_undo());
        assert_eq!(
            history.redo_descriptions(),
            ["scaled clip after the scale", "other clip after the scale"]
        );
    }

    #[test]
    fn released_model_takes_the_added_entries_of_its_scaled_clips() {
        let mut history = EditHistory::default();
        history.record(ClipPresence::added(SCALED_CLIP, "scaled clip added"));
        history.record(ClipPresence::added(OTHER_CLIP, "other clip added"));
        record_scale(&mut history, RELEASED_MODEL, &[SCALED_CLIP]);

        forget_model_scales(&mut history, RELEASED_MODEL);

        assert_eq!(history.undo_descriptions(), ["other clip added"]);
    }

    #[test]
    fn scale_of_a_staying_model_keeps_its_entry_and_the_edits_of_its_clips() {
        let mut history = EditHistory::default();
        record_clip_edit(&mut history, SCALED_CLIP, "scaled clip before the scale");
        record_scale(&mut history, STAYING_MODEL, &[SCALED_CLIP]);
        record_scale(&mut history, RELEASED_MODEL, &[]);

        forget_model_scales(&mut history, RELEASED_MODEL);

        assert_eq!(
            history.undo_descriptions(),
            ["Apply model scale", "scaled clip before the scale"]
        );
        assert!(history
            .next_undo()
            .and_then(entry_as::<RecordedModelScale>)
            .is_some_and(|scale| scale.model() == STAYING_MODEL));
    }

    fn schedule_playing(clip_id: SourceClipId) -> ClipSchedule {
        let mut schedule = ClipSchedule::new();
        clip_schedule_add_instance(&mut schedule, clip_id, 1.0);
        schedule
    }

    #[test]
    fn a_schedule_edit_of_a_clip_the_reload_did_not_bring_back_leaves() {
        let mut history = EditHistory::default();
        history.record(ClipScheduleEdit::new(0, schedule_playing(5), "kept edit"));
        history.record(ClipScheduleEdit::new(0, schedule_playing(6), "lost clip"));

        rebind_released_clips(&mut history, &[(5, Some(8)), (6, None)]);

        assert_eq!(history.undo_descriptions(), ["kept edit"]);
    }
}
