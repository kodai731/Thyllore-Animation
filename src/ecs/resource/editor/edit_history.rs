use std::collections::HashMap;

use glam::Vec3;

use crate::ecs::component::ClipSchedule;
use crate::ecs::resource::{ClipRevision, RemovedClip, RemovedPose, SkeletonSnapshot};
use crate::ecs::world::Entity;
use thyllore_anim_core::editable::{EditableAnimationClip, SourceClip, SourceClipId};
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
    ModelScaled {
        factor: f32,
        root_scales: Vec<(Entity, Vec3)>,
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

impl EditEntry {
    fn follow_respawned_entities(self, respawned: &HashMap<Entity, Entity>) -> Option<Self> {
        let command = match self.command {
            EditCommand::ScheduleModified {
                entity,
                before,
                description,
            } => EditCommand::ScheduleModified {
                entity: *respawned.get(&entity)?,
                before,
                description,
            },
            EditCommand::ClipRemoved {
                clip_id,
                removed,
                effects,
                description,
            } => EditCommand::ClipRemoved {
                clip_id,
                removed,
                effects: ClipDeletionEffects {
                    schedules: follow_respawned_owners(effects.schedules, respawned),
                    ..effects
                },
                description,
            },
            EditCommand::ModelScaled {
                factor,
                root_scales,
                description,
            } => EditCommand::ModelScaled {
                factor,
                root_scales: follow_respawned_owners(root_scales, respawned),
                description,
            },
            command @ (EditCommand::ClipModified { .. }
            | EditCommand::ClipAdded { .. }
            | EditCommand::SkeletonModified { .. }) => command,
        };

        Some(Self {
            command,
            after: self.after,
        })
    }
}

fn follow_respawned_owners<T>(
    owned: Vec<(Entity, T)>,
    respawned: &HashMap<Entity, Entity>,
) -> Vec<(Entity, T)> {
    owned
        .into_iter()
        .filter_map(|(owner, value)| Some((*respawned.get(&owner)?, value)))
        .collect()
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

    pub fn push_model_scale(
        &mut self,
        factor: f32,
        root_scales: Vec<(Entity, Vec3)>,
        description: &'static str,
    ) {
        self.push_entry(EditEntry {
            command: EditCommand::ModelScaled {
                factor,
                root_scales,
                description,
            },
            after: EditCommandAfter::Empty,
        });
    }

    fn push_entry(&mut self, entry: EditEntry) {
        self.redo_stack.clear();
        self.undo_stack.push(entry);

        if self.undo_stack.len() > self.max_history {
            self.undo_stack.remove(0);
        }
    }

    /// A scene rebuild respawns its entities: entries follow them and forget the entities that left.
    pub fn follow_respawned_entities(&mut self, respawned: &HashMap<Entity, Entity>) {
        for stack in [&mut self.undo_stack, &mut self.redo_stack] {
            *stack = std::mem::take(stack)
                .into_iter()
                .filter_map(|entry| entry.follow_respawned_entities(respawned))
                .collect();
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

impl EditCommand {
    pub fn description(&self) -> &'static str {
        match self {
            EditCommand::ClipModified { description, .. } => description,
            EditCommand::ScheduleModified { description, .. } => description,
            EditCommand::ClipAdded { description, .. } => description,
            EditCommand::ClipRemoved { description, .. } => description,
            EditCommand::SkeletonModified { description, .. } => description,
            EditCommand::ModelScaled { description, .. } => description,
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
                    spring_setups: Vec::new(),
                    constraint_sets: Vec::new(),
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
}
