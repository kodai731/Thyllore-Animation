use crate::ecs::component::{ClipSchedule, SpringBake};
use crate::ecs::resource::{DetachedEntities, RemovedPose};
use crate::ecs::world::Entity;
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_history_core::{
    BoxedEntry, DynEntry, FailedSwap, GestureKey, HeldBytes, History, HistoryBudget, HistoryEntry,
};
use thyllore_vulkan_core::core::RRDevice;
use thyllore_vulkan_core::resource::GpuResource;

/// Whether deleting a clip moved the timeline to another one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, thyllore_history_core::HeldMemory)]
pub enum SelectionAfterDeletion {
    #[default]
    Unchanged,
    Moved(Option<SourceClipId>),
}

/// What a deletion gave the models it left without a clip and the timeline, decided once so that
/// deleting the clip again gives them the same.
#[derive(Clone, Debug, Default, thyllore_history_core::HeldMemory)]
pub struct ClipSuccession {
    pub schedules: Vec<(Entity, ClipSchedule)>,
    pub selection: SelectionAfterDeletion,
}

/// What deleting a clip changed besides the library, so an undo puts all of it back.
#[derive(Clone, Debug, Default, thyllore_history_core::HeldMemory)]
pub struct ClipDeletionEffects {
    pub schedules: Vec<(Entity, ClipSchedule)>,
    pub selected_clip: Option<SourceClipId>,
    pub created_clip: Option<SourceClipId>,
    pub succession: ClipSuccession,
    pub pose: Option<RemovedPose>,
    pub spring_bakes: Vec<(Entity, SpringBake)>,
}

pub const DEFAULT_MAX_HISTORY: usize = 100;

pub type EditEntry = DynEntry<SceneEditFamily>;

#[derive(Debug, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct EditHistory {
    entries: History<SceneEditFamily>,
    /// What entries that left the history kept out of the scene, until `App` destroys it.
    released_detached: Vec<DetachedEntities>,
}

crate::startup_resource!(EditHistory, Editor);
crate::gpu_resource!(EditHistory);

impl Default for EditHistory {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_HISTORY)
    }
}

impl EditHistory {
    pub fn new(max_history: usize) -> Self {
        Self {
            entries: History::new(HistoryBudget::of_entries(max_history)),
            released_detached: Vec::new(),
        }
    }

    pub fn record(&mut self, entry: impl HistoryEntry<SceneEditFamily>) {
        self.record_boxed(Box::new(entry));
    }

    pub fn record_boxed(&mut self, entry: BoxedEntry<SceneEditFamily>) {
        let released = self.entries.push(entry);
        self.release_entries(released);
    }

    /// True while the entry next to undo already holds the state before `gesture`.
    pub fn is_last_gesture(&self, gesture: &GestureKey) -> bool {
        self.entries.is_last_gesture(gesture)
    }

    /// Bounds the memory only the history keeps alive; the entries over it leave from the oldest.
    pub fn limit_held_memory(&mut self, cpu_bytes: Option<u64>, gpu_bytes: Option<u64>) {
        let budget = HistoryBudget {
            cpu_bytes,
            gpu_bytes,
            ..self.entries.budget()
        };
        let released = self.entries.set_budget(budget);
        self.release_entries(released);
    }

    pub fn held_bytes(&self) -> HeldBytes {
        self.entries.held_bytes()
    }

    /// An entry that left the history hands over what it kept out of the scene.
    pub fn release_entries(&mut self, entries: Vec<BoxedEntry<SceneEditFamily>>) {
        for mut entry in entries {
            self.released_detached.extend(entry.take_detached());
        }
    }

    pub fn take_released_detached(&mut self) -> Vec<DetachedEntities> {
        std::mem::take(&mut self.released_detached)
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

    pub fn next_undo(&self) -> Option<&EditEntry> {
        self.entries.next_undo()
    }
}

impl GpuResource for EditHistory {
    unsafe fn destroy_gpu(&mut self, rrdevice: &RRDevice) {
        let entries = self.entries.clear();
        self.release_entries(entries);

        for mut detached in self.released_detached.drain(..) {
            detached.destroy_gpu(rrdevice);
        }
    }

    fn is_destroyed(&self) -> bool {
        !self.can_undo()
            && !self.can_redo()
            && self.released_detached.iter().all(GpuResource::is_destroyed)
    }
}
