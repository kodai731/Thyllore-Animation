use crate::ecs::resource::{ClipEdit, ClipLibrary, ClipRevision, EditHistory, TimelineState};
use crate::ecs::systems::record_clip_edit_mergeable;
use crate::ecs::world::World;
use thyllore_anim_core::editable::SourceClipId;

/// The active clip as it was before an edit, so the edit can be pushed to the history afterwards.
pub(super) struct ClipSnapshot {
    clip_id: SourceClipId,
    before: ClipRevision,
}

impl ClipSnapshot {
    pub(super) fn capture(
        timeline_state: &TimelineState,
        clip_library: &ClipLibrary,
    ) -> Option<Self> {
        let clip_id = timeline_state.current_clip_id?;
        let before = clip_library.revision(clip_id)?;
        Some(Self { clip_id, before })
    }

    pub(super) fn record(self, world: &mut World, description: &'static str) {
        if !self.is_clip_in_library(world) {
            return;
        }
        if let Some(mut edit_history) = world.get_resource_mut::<EditHistory>() {
            edit_history.record(ClipEdit::new(self.clip_id, self.before, description));
        }
    }

    pub(super) fn record_mergeable(self, world: &mut World, description: &'static str) {
        if !self.is_clip_in_library(world) {
            return;
        }
        if let Some(mut edit_history) = world.get_resource_mut::<EditHistory>() {
            record_clip_edit_mergeable(&mut edit_history, self.clip_id, self.before, description);
        }
    }

    fn is_clip_in_library(&self, world: &World) -> bool {
        world.resource::<ClipLibrary>().get(self.clip_id).is_some()
    }
}
