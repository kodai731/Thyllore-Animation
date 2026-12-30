use anyhow::{anyhow, ensure, Result};

use crate::ecs::resource::{ClipLibrary, ClipRevision};
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_history_core::{HeldBytes, HistoryEntry};

/// An edit of a clip's keys: holds the revision on the other side of the edit.
#[derive(Debug)]
pub struct ClipEdit {
    clip_id: SourceClipId,
    other: ClipRevision,
    description: &'static str,
}

impl ClipEdit {
    pub fn new(clip_id: SourceClipId, before: ClipRevision, description: &'static str) -> Self {
        Self {
            clip_id,
            other: before,
            description,
        }
    }

    pub fn clip_id(&self) -> SourceClipId {
        self.clip_id
    }
}

impl HistoryEntry<SceneEditFamily> for ClipEdit {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, scene: &SceneEdit) -> Result<()> {
        let library = scene.world.resource::<ClipLibrary>();
        ensure!(
            library.get(self.clip_id).is_some(),
            "clip {} is not in the library",
            self.clip_id
        );
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> Result<()> {
        let mut library = scene.world.resource_mut::<ClipLibrary>();
        let current = library
            .revision(self.clip_id)
            .ok_or_else(|| anyhow!("clip {} is not in the library", self.clip_id))?;

        let other = std::mem::replace(&mut self.other, current);
        library.restore_revision(self.clip_id, other);
        Ok(())
    }

    fn held_bytes(&self) -> HeldBytes {
        HeldBytes {
            cpu: self.other.clip.heap_bytes() as u64,
            gpu: 0,
        }
    }
}
