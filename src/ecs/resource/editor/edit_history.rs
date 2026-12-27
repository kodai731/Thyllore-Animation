use glam::Vec3;

use crate::ecs::component::ClipSchedule;
use crate::ecs::resource::{
    ClipRevision, ModelScaleEdit, RemovedClip, RemovedEntity, RemovedPose, SkeletonSnapshot,
};
use crate::ecs::world::Entity;
use thyllore_anim_core::editable::{EditableAnimationClip, SourceClip, SourceClipId};
use thyllore_anim_core::SkeletonId;
use thyllore_model_core::BoneRemap;

/// What deleting a clip changed besides the library, so an undo puts all of it back.
#[derive(Clone, Debug, Default)]
pub struct ClipDeletionEffects {
    pub schedules: Vec<(Entity, ClipSchedule)>,
    pub selected_clip: Option<SourceClipId>,
    pub created_clip: Option<SourceClipId>,
    pub pose: Option<RemovedPose>,
}

#[derive(Clone, Debug)]
pub enum EditCommand {
    ClipModified {
        clip_id: SourceClipId,
        before: ClipRevision,
        description: &'static str,
    },
    ScheduleModified {
        entity: Entity,
        before: ClipSchedule,
        description: &'static str,
    },
    ClipAdded {
        clip_id: SourceClipId,
        description: &'static str,
    },
    ClipRemoved {
        clip_id: SourceClipId,
        removed: RemovedClip,
        effects: ClipDeletionEffects,
        description: &'static str,
    },
    /// `remap` tells where the edit moved every bone of `before`.
    SkeletonModified {
        before: SkeletonSnapshot,
        remap: BoneRemap,
        description: &'static str,
    },
    /// `entity_scale` is the model entity's scale before the bake set it to 1.
    ModelScaled {
        edit: ModelScaleEdit,
        entity_scale: Vec3,
        description: &'static str,
    },
    EntitiesRemoved {
        removed: Vec<RemovedEntity>,
        description: &'static str,
    },
}

#[derive(Clone, Debug)]
pub enum EditCommandAfter {
    Clip(EditableAnimationClip),
    Schedule(ClipSchedule),
    ClipCreated(SourceClip),
    Skeleton(SkeletonSnapshot),
    Empty,
}

#[derive(Clone, Debug)]
pub struct EditEntry {
    pub command: EditCommand,
    pub after: EditCommandAfter,
}

pub const DEFAULT_MAX_HISTORY: usize = 100;

#[derive(Debug)]
pub struct EditHistory {
    undo_stack: Vec<EditEntry>,
    redo_stack: Vec<EditEntry>,
    max_history: usize,
}

crate::startup_resource!(EditHistory, Editor);

impl Default for EditHistory {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_HISTORY)
    }
}

impl EditHistory {
    pub fn new(max_history: usize) -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_history,
        }
    }

    pub fn push_clip_edit(
        &mut self,
        clip_id: SourceClipId,
        before: ClipRevision,
        after: EditableAnimationClip,
        description: &'static str,
    ) {
        let entry = EditEntry {
            command: EditCommand::ClipModified {
                clip_id,
                before,
                description,
            },
            after: EditCommandAfter::Clip(after),
        };
        self.push_entry(entry);
    }

    pub fn last_undo_mut(&mut self) -> Option<&mut EditEntry> {
        self.undo_stack.last_mut()
    }

    pub fn push_schedule_edit(
        &mut self,
        entity: Entity,
        before: ClipSchedule,
        after: ClipSchedule,
        description: &'static str,
    ) {
        let entry = EditEntry {
            command: EditCommand::ScheduleModified {
                entity,
                before,
                description,
            },
            after: EditCommandAfter::Schedule(after),
        };
        self.push_entry(entry);
    }

    pub fn push_clip_added(
        &mut self,
        clip_id: SourceClipId,
        source: SourceClip,
        description: &'static str,
    ) {
        let entry = EditEntry {
            command: EditCommand::ClipAdded {
                clip_id,
                description,
            },
            after: EditCommandAfter::ClipCreated(source),
        };
        self.push_entry(entry);
    }

    pub fn push_clip_removed(
        &mut self,
        clip_id: SourceClipId,
        removed: RemovedClip,
        effects: ClipDeletionEffects,
        description: &'static str,
    ) {
        let entry = EditEntry {
            command: EditCommand::ClipRemoved {
                clip_id,
                removed,
                effects,
                description,
            },
            after: EditCommandAfter::Empty,
        };
        self.push_entry(entry);
    }

    pub fn push_skeleton_edit(
        &mut self,
        before: SkeletonSnapshot,
        after: SkeletonSnapshot,
        remap: BoneRemap,
        description: &'static str,
    ) {
        let entry = EditEntry {
            command: EditCommand::SkeletonModified {
                before,
                remap,
                description,
            },
            after: EditCommandAfter::Skeleton(after),
        };
        self.push_entry(entry);
    }

    /// A skeleton that left the scene cannot take a snapshot back, so its entries leave with it.
    pub fn forget_skeletons(&mut self, released_skeleton_ids: &[SkeletonId]) {
        for stack in [&mut self.undo_stack, &mut self.redo_stack] {
            stack.retain(|entry| !names_skeleton(entry, released_skeleton_ids));
        }
    }

    /// A reload gives a model's clips new ids. `reloaded` pairs the id each released clip had with
    /// the id it has now; a schedule edit that names a clip the load did not bring back leaves.
    pub fn rebind_released_clips(&mut self, reloaded: &[(SourceClipId, Option<SourceClipId>)]) {
        for stack in [&mut self.undo_stack, &mut self.redo_stack] {
            stack.retain_mut(|entry| rebind_entry_schedules(entry, reloaded));
        }
    }

    pub fn holds_skeleton_edits(&self, skeleton_ids: &[SkeletonId]) -> bool {
        self.undo_stack
            .iter()
            .chain(&self.redo_stack)
            .any(|entry| names_skeleton(entry, skeleton_ids))
    }

    /// True while an undo or a redo names `entity` among the entities a removal took.
    pub fn holds_removed_entity(&self, entity: Entity) -> bool {
        self.undo_stack
            .iter()
            .chain(&self.redo_stack)
            .any(|entry| match &entry.command {
                EditCommand::EntitiesRemoved { removed, .. } => removed
                    .iter()
                    .any(|removed_entity| removed_entity.entity == entity),
                EditCommand::ClipModified { .. }
                | EditCommand::ScheduleModified { .. }
                | EditCommand::ClipAdded { .. }
                | EditCommand::ClipRemoved { .. }
                | EditCommand::SkeletonModified { .. }
                | EditCommand::ModelScaled { .. } => false,
            })
    }

    pub fn push_model_scale(
        &mut self,
        edit: ModelScaleEdit,
        entity_scale: Vec3,
        description: &'static str,
    ) {
        self.push_entry(EditEntry {
            command: EditCommand::ModelScaled {
                edit,
                entity_scale,
                description,
            },
            after: EditCommandAfter::Empty,
        });
    }

    pub fn push_entities_removed(
        &mut self,
        removed: Vec<RemovedEntity>,
        description: &'static str,
    ) {
        self.push_entry(EditEntry {
            command: EditCommand::EntitiesRemoved {
                removed,
                description,
            },
            after: EditCommandAfter::Empty,
        });
    }

    /// A model whose contents left the scene has nothing a bake can be taken back from. A clip that stays
    /// keeps the lengths of that bake, so its edits beneath the bake, reached only through it, leave too.
    pub fn forget_model_scales(&mut self, released_model: Entity) {
        for stack in [&mut self.undo_stack, &mut self.redo_stack] {
            forget_model_scales_in(stack, released_model);
        }
    }

    fn push_entry(&mut self, entry: EditEntry) {
        self.redo_stack.clear();
        self.undo_stack.push(entry);

        if self.undo_stack.len() > self.max_history {
            self.undo_stack.remove(0);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn pop_undo(&mut self) -> Option<EditEntry> {
        self.undo_stack.pop()
    }

    pub fn push_to_redo(&mut self, entry: EditEntry) {
        self.redo_stack.push(entry);
    }

    pub fn pop_redo(&mut self) -> Option<EditEntry> {
        self.redo_stack.pop()
    }

    pub fn push_to_undo(&mut self, entry: EditEntry) {
        self.undo_stack.push(entry);
    }

    pub fn undo_description(&self) -> Option<&str> {
        self.undo_stack.last().map(|e| e.command.description())
    }

    pub fn redo_description(&self) -> Option<&str> {
        self.redo_stack.last().map(|e| e.command.description())
    }
}

fn names_skeleton(entry: &EditEntry, skeleton_ids: &[SkeletonId]) -> bool {
    match &entry.command {
        EditCommand::SkeletonModified { before, .. } => skeleton_ids.contains(&before.skeleton_id),
        EditCommand::ClipModified { .. }
        | EditCommand::ScheduleModified { .. }
        | EditCommand::ClipAdded { .. }
        | EditCommand::ClipRemoved { .. }
        | EditCommand::ModelScaled { .. }
        | EditCommand::EntitiesRemoved { .. } => false,
    }
}

/// `false` when a schedule the entry would write names a clip that did not come back.
fn rebind_entry_schedules(
    entry: &mut EditEntry,
    reloaded: &[(SourceClipId, Option<SourceClipId>)],
) -> bool {
    let mut is_every_clip_back = true;

    if let EditCommand::ScheduleModified { before, .. } = &mut entry.command {
        is_every_clip_back &= rebind_schedule_clips(before, reloaded);
    }
    if let EditCommandAfter::Schedule(after) = &mut entry.after {
        is_every_clip_back &= rebind_schedule_clips(after, reloaded);
    }
    if let EditCommand::ClipRemoved { effects, .. } = &mut entry.command {
        for (_, schedule) in &mut effects.schedules {
            rebind_schedule_clips(schedule, reloaded);
        }
    }

    is_every_clip_back
}

fn rebind_schedule_clips(
    schedule: &mut ClipSchedule,
    reloaded: &[(SourceClipId, Option<SourceClipId>)],
) -> bool {
    let mut is_every_clip_back = true;

    for instance in &mut schedule.instances {
        let reloaded_clip = reloaded
            .iter()
            .find(|(released_id, _)| *released_id == instance.source_id);
        match reloaded_clip {
            Some((_, Some(reloaded_id))) => instance.source_id = *reloaded_id,
            Some((_, None)) => is_every_clip_back = false,
            None => {}
        }
    }

    is_every_clip_back
}

fn forget_model_scales_in(stack: &mut Vec<EditEntry>, released_model: Entity) {
    let mut clips_of_forgotten_scales: Vec<SourceClipId> = Vec::new();
    let mut kept_from_top: Vec<EditEntry> = Vec::with_capacity(stack.len());

    while let Some(entry) = stack.pop() {
        match &entry.command {
            EditCommand::ModelScaled { edit, .. } if edit.model == released_model => {
                clips_of_forgotten_scales.extend(&edit.clips);
            }
            EditCommand::ClipModified { clip_id, .. }
            | EditCommand::ClipAdded { clip_id, .. }
            | EditCommand::ClipRemoved { clip_id, .. }
                if clips_of_forgotten_scales.contains(clip_id) => {}
            EditCommand::ModelScaled { .. }
            | EditCommand::ClipModified { .. }
            | EditCommand::ScheduleModified { .. }
            | EditCommand::ClipAdded { .. }
            | EditCommand::ClipRemoved { .. }
            | EditCommand::SkeletonModified { .. }
            | EditCommand::EntitiesRemoved { .. } => kept_from_top.push(entry),
        }
    }

    kept_from_top.reverse();
    *stack = kept_from_top;
}

impl EditCommand {
    pub fn description(&self) -> &'static str {
        match self {
            EditCommand::ClipModified { description, .. } => description,
            EditCommand::ScheduleModified { description, .. } => description,
            EditCommand::ClipAdded { description, .. } => description,
            EditCommand::ClipRemoved { description, .. } => description,
            EditCommand::SkeletonModified { description, .. } => description,
            EditCommand::ModelScaled { description, .. } => description,
            EditCommand::EntitiesRemoved { description, .. } => description,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resource::ClipOrigin;

    fn make_dummy_clip(name: &str) -> EditableAnimationClip {
        EditableAnimationClip::new(1, name.to_string())
    }

    fn make_dummy_revision(name: &str) -> ClipRevision {
        ClipRevision {
            clip: make_dummy_clip(name),
            origin: ClipOrigin::User,
        }
    }

    #[test]
    fn test_push_and_undo_clip_edit() {
        let mut history = EditHistory::default();
        let before = make_dummy_revision("before");
        let after = make_dummy_clip("after");

        history.push_clip_edit(1, before, after, "test edit");

        assert!(history.can_undo());
        assert!(!history.can_redo());
        assert_eq!(history.undo_description(), Some("test edit"));

        let entry = history.pop_undo().unwrap();
        match &entry.command {
            EditCommand::ClipModified {
                clip_id,
                before,
                description,
            } => {
                assert_eq!(*clip_id, 1);
                assert_eq!(before.clip.name, "before");
                assert_eq!(*description, "test edit");
            }
            _ => panic!("unexpected command type"),
        }
    }

    #[test]
    fn test_push_and_redo() {
        let mut history = EditHistory::default();
        let before = make_dummy_revision("before");
        let after = make_dummy_clip("after");

        history.push_clip_edit(1, before, after, "edit");

        let entry = history.pop_undo().unwrap();
        history.push_to_redo(entry);

        assert!(!history.can_undo());
        assert!(history.can_redo());
        assert_eq!(history.redo_description(), Some("edit"));
    }

    #[test]
    fn test_redo_cleared_on_new_edit() {
        let mut history = EditHistory::default();
        let before = make_dummy_revision("b1");
        let after = make_dummy_clip("a1");
        history.push_clip_edit(1, before, after, "first");

        let entry = history.pop_undo().unwrap();
        history.push_to_redo(entry);
        assert!(history.can_redo());

        let before2 = make_dummy_revision("b2");
        let after2 = make_dummy_clip("a2");
        history.push_clip_edit(1, before2, after2, "second");

        assert!(!history.can_redo());
    }

    #[test]
    fn test_max_history_limit() {
        let mut history = EditHistory::new(3);

        for i in 0..5 {
            let before = make_dummy_revision(&format!("b{}", i));
            let after = make_dummy_clip(&format!("a{}", i));
            history.push_clip_edit(1, before, after, "edit");
        }

        let mut count = 0;
        while history.pop_undo().is_some() {
            count += 1;
        }
        assert_eq!(count, 3);
    }

    #[test]
    fn test_last_undo_mut_returns_entry() {
        let mut history = EditHistory::default();
        let before = make_dummy_revision("before");
        let after = make_dummy_clip("after");
        history.push_clip_edit(1, before, after, "edit");

        assert!(history.last_undo_mut().is_some());
    }

    #[test]
    fn test_last_undo_mut_empty() {
        let mut history = EditHistory::default();
        assert!(history.last_undo_mut().is_none());
    }

    #[test]
    fn test_description_returns_each_variant_description() {
        let commands = [
            EditCommand::ClipModified {
                clip_id: 1,
                before: make_dummy_revision("before"),
                description: "Move keyframe",
            },
            EditCommand::ScheduleModified {
                entity: 1,
                before: ClipSchedule::new(),
                description: "Move clip",
            },
            EditCommand::ClipAdded {
                clip_id: 1,
                description: "Add clip",
            },
            EditCommand::ClipRemoved {
                clip_id: 1,
                removed: RemovedClip {
                    source: SourceClip::new(1, make_dummy_clip("removed")),
                    origin: ClipOrigin::User,
                },
                effects: ClipDeletionEffects::default(),
                description: "Remove clip",
            },
            EditCommand::SkeletonModified {
                before: SkeletonSnapshot {
                    skeleton_id: 0,
                    skeleton: thyllore_anim_core::Skeleton::new("s"),
                    skins: Vec::new(),
                    spring_setup: None,
                    constraint_set: None,
                    clip_tracks: Vec::new(),
                    humanoid_mapping: Default::default(),
                },
                remap: BoneRemap::identity(0),
                description: "Remove bone",
            },
        ];

        let descriptions: Vec<&str> = commands.iter().map(EditCommand::description).collect();
        assert_eq!(
            descriptions,
            [
                "Move keyframe",
                "Move clip",
                "Add clip",
                "Remove clip",
                "Remove bone"
            ]
        );
    }

    fn make_skeleton_snapshot(skeleton_id: SkeletonId) -> SkeletonSnapshot {
        SkeletonSnapshot {
            skeleton_id,
            skeleton: thyllore_anim_core::Skeleton::new("s"),
            skins: Vec::new(),
            spring_setup: None,
            constraint_set: None,
            clip_tracks: Vec::new(),
            humanoid_mapping: Default::default(),
        }
    }

    fn push_bone_edit(history: &mut EditHistory, skeleton_id: SkeletonId) {
        history.push_skeleton_edit(
            make_skeleton_snapshot(skeleton_id),
            make_skeleton_snapshot(skeleton_id),
            BoneRemap::identity(0),
            "Add bone",
        );
    }

    #[test]
    fn released_skeleton_takes_its_entries_out_of_both_stacks() {
        let mut history = EditHistory::default();
        push_bone_edit(&mut history, 0);
        history.push_clip_edit(
            1,
            make_dummy_revision("before"),
            make_dummy_clip("after"),
            "Move keyframe",
        );
        push_bone_edit(&mut history, 1);
        push_bone_edit(&mut history, 0);
        let undone = history.pop_undo().expect("the last bone edit");
        history.push_to_redo(undone);

        history.forget_skeletons(&[0]);

        assert!(!history.can_redo());
        assert_eq!(history.undo_description(), Some("Add bone"));
        history.pop_undo();
        assert_eq!(history.undo_description(), Some("Move keyframe"));
        history.pop_undo();
        assert!(!history.can_undo());
    }

    fn push_scale_of(history: &mut EditHistory, model: Entity) {
        push_scale_with_clips(history, model, &[]);
    }

    fn push_scale_with_clips(history: &mut EditHistory, model: Entity, clips: &[SourceClipId]) {
        let edit = ModelScaleEdit {
            model,
            factor: 0.01,
            clips: clips.to_vec(),
        };
        history.push_model_scale(edit, Vec3::new(0.01, 0.01, 0.01), "Apply model scale");
    }

    fn push_edit_of_clip(
        history: &mut EditHistory,
        clip_id: SourceClipId,
        description: &'static str,
    ) {
        history.push_clip_edit(
            clip_id,
            make_dummy_revision("before"),
            make_dummy_clip("after"),
            description,
        );
    }

    fn undo_once(history: &mut EditHistory) {
        let undone = history.pop_undo().expect("an entry to undo");
        history.push_to_redo(undone);
    }

    fn drain_undo_descriptions(history: &mut EditHistory) -> Vec<&'static str> {
        std::iter::from_fn(|| history.pop_undo())
            .map(|entry| entry.command.description())
            .collect()
    }

    fn drain_redo_descriptions(history: &mut EditHistory) -> Vec<&'static str> {
        std::iter::from_fn(|| history.pop_redo())
            .map(|entry| entry.command.description())
            .collect()
    }

    const RELEASED_MODEL: Entity = 1;
    const SCALED_CLIP: SourceClipId = 7;
    const OTHER_CLIP: SourceClipId = 8;

    #[test]
    fn released_model_takes_the_edits_of_its_scaled_clips_from_before_the_scale() {
        let mut history = EditHistory::default();
        push_edit_of_clip(&mut history, SCALED_CLIP, "scaled clip before the scale");
        push_edit_of_clip(&mut history, OTHER_CLIP, "other clip before the scale");
        push_scale_with_clips(&mut history, RELEASED_MODEL, &[SCALED_CLIP]);
        push_edit_of_clip(&mut history, SCALED_CLIP, "scaled clip after the scale");

        history.forget_model_scales(RELEASED_MODEL);

        assert_eq!(
            drain_undo_descriptions(&mut history),
            ["scaled clip after the scale", "other clip before the scale"]
        );
    }

    #[test]
    fn released_model_takes_the_undone_edits_of_its_scaled_clips_from_after_the_undone_scale() {
        let mut history = EditHistory::default();
        push_edit_of_clip(&mut history, SCALED_CLIP, "scaled clip before the scale");
        push_scale_with_clips(&mut history, RELEASED_MODEL, &[SCALED_CLIP]);
        push_edit_of_clip(&mut history, SCALED_CLIP, "scaled clip after the scale");
        push_edit_of_clip(&mut history, OTHER_CLIP, "other clip after the scale");
        undo_once(&mut history);
        undo_once(&mut history);
        undo_once(&mut history);
        undo_once(&mut history);

        history.forget_model_scales(RELEASED_MODEL);

        assert_eq!(
            drain_redo_descriptions(&mut history),
            ["scaled clip before the scale", "other clip after the scale"]
        );
    }

    #[test]
    fn released_model_takes_the_added_and_removed_entries_of_its_scaled_clips() {
        let mut history = EditHistory::default();
        let added = |clip_id| SourceClip::new(clip_id, make_dummy_clip("added"));
        history.push_clip_added(SCALED_CLIP, added(SCALED_CLIP), "scaled clip added");
        history.push_clip_added(OTHER_CLIP, added(OTHER_CLIP), "other clip added");
        push_scale_with_clips(&mut history, RELEASED_MODEL, &[SCALED_CLIP]);

        history.forget_model_scales(RELEASED_MODEL);

        assert_eq!(drain_undo_descriptions(&mut history), ["other clip added"]);
    }

    #[test]
    fn scale_of_a_staying_model_keeps_the_edits_of_its_clips() {
        const STAYING_MODEL: Entity = 2;
        let mut history = EditHistory::default();
        push_edit_of_clip(&mut history, SCALED_CLIP, "scaled clip before the scale");
        push_scale_with_clips(&mut history, STAYING_MODEL, &[SCALED_CLIP]);

        history.forget_model_scales(RELEASED_MODEL);

        assert_eq!(
            drain_undo_descriptions(&mut history),
            ["Apply model scale", "scaled clip before the scale"]
        );
    }

    #[test]
    fn released_model_takes_its_scale_entries_out_of_both_stacks() {
        const STAYING_MODEL: Entity = 2;
        let mut history = EditHistory::default();
        push_scale_of(&mut history, RELEASED_MODEL);
        push_scale_of(&mut history, STAYING_MODEL);
        push_scale_of(&mut history, RELEASED_MODEL);
        let undone = history.pop_undo().expect("the last scale");
        history.push_to_redo(undone);

        history.forget_model_scales(RELEASED_MODEL);

        assert!(!history.can_redo());
        let Some(EditEntry {
            command: EditCommand::ModelScaled { edit, .. },
            ..
        }) = history.pop_undo()
        else {
            panic!("the staying model keeps its scale entry");
        };
        assert_eq!(edit.model, STAYING_MODEL);
        assert!(!history.can_undo());
    }

    fn schedule_playing(clip_id: SourceClipId) -> ClipSchedule {
        let mut schedule = ClipSchedule::new();
        schedule
            .instances
            .push(thyllore_anim_core::editable::ClipInstance::new(
                1, clip_id, 0.0,
            ));
        schedule
    }

    #[test]
    fn a_schedule_edit_follows_its_clips_to_the_ids_of_a_reload() {
        let mut history = EditHistory::default();
        history.push_schedule_edit(0, schedule_playing(5), schedule_playing(6), "move clip");

        history.rebind_released_clips(&[(5, Some(8)), (6, Some(9))]);

        let entry = history.pop_undo().expect("entry");
        let EditCommand::ScheduleModified { before, .. } = &entry.command else {
            panic!("unexpected command {:?}", entry.command);
        };
        let EditCommandAfter::Schedule(after) = &entry.after else {
            panic!("unexpected after state {:?}", entry.after);
        };
        assert_eq!(before.instances[0].source_id, 8);
        assert_eq!(after.instances[0].source_id, 9);
    }

    #[test]
    fn a_schedule_edit_of_a_clip_the_reload_did_not_bring_back_leaves() {
        let mut history = EditHistory::default();
        history.push_schedule_edit(0, schedule_playing(5), schedule_playing(6), "move clip");
        history.push_schedule_edit(0, schedule_playing(7), schedule_playing(7), "other clip");

        history.rebind_released_clips(&[(5, Some(8)), (6, None)]);

        assert_eq!(history.undo_description(), Some("other clip"));
        history.pop_undo();
        assert!(!history.can_undo());
    }
}
