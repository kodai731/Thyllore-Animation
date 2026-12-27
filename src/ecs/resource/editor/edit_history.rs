use crate::ecs::component::ClipSchedule;
use crate::ecs::resource::RemovedPose;
use crate::ecs::world::Entity;
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_history_core::{
    BoxedEntry, DynEntry, FailedSwap, History, HistoryBudget, HistoryEntry, StackSide,
};

/// What deleting a clip changed besides the library, so an undo puts all of it back.
#[derive(Clone, Debug, Default)]
pub struct ClipDeletionEffects {
    pub schedules: Vec<(Entity, ClipSchedule)>,
    pub selected_clip: Option<SourceClipId>,
    pub created_clip: Option<SourceClipId>,
    pub pose: Option<RemovedPose>,
}

pub const DEFAULT_MAX_HISTORY: usize = 100;

pub type EditEntry = DynEntry<SceneEditFamily>;

#[derive(Debug)]
pub struct EditHistory {
    entries: History<SceneEditFamily>,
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
            entries: History::new(HistoryBudget::of_entries(max_history)),
        }
    }

    pub fn record(&mut self, entry: impl HistoryEntry<SceneEditFamily>) {
        let released = self.entries.push(Box::new(entry));
        drop(released);
    }

    pub fn undo(
        &mut self,
        scene: &mut SceneEdit,
    ) -> Result<Option<&'static str>, FailedSwap<SceneEditFamily>> {
        self.entries.undo(scene)
    }

    pub fn redo(
        &mut self,
        scene: &mut SceneEdit,
    ) -> Result<Option<&'static str>, FailedSwap<SceneEditFamily>> {
        self.entries.redo(scene)
    }

    pub fn can_undo(&self) -> bool {
        self.entries.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.entries.can_redo()
    }

    pub fn undo_description(&self) -> Option<&'static str> {
        self.entries.undo_description()
    }

    pub fn redo_description(&self) -> Option<&'static str> {
        self.entries.redo_description()
    }

    /// Newest first.
    pub fn undo_descriptions(&self) -> Vec<&'static str> {
        self.entries.undo_descriptions().collect()
    }

    /// Next to redo first.
    pub fn redo_descriptions(&self) -> Vec<&'static str> {
        self.entries.redo_descriptions().collect()
    }

    pub fn entries(&self) -> impl Iterator<Item = &EditEntry> + '_ {
        self.entries.entries()
    }

    pub fn next_undo(&self) -> Option<&EditEntry> {
        self.entries.next_undo()
    }

    pub fn next_redo(&self) -> Option<&EditEntry> {
        self.entries.next_redo()
    }

    /// Visits each stack from the entry applied next; the entries `leaves` names leave the history.
    pub fn release_matching(&mut self, leaves: impl FnMut(StackSide, &mut EditEntry) -> bool) {
        let released: Vec<BoxedEntry<SceneEditFamily>> = self.entries.release_matching(leaves);
        drop(released);
    }
}
