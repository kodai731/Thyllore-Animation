use anyhow::{ensure, Result};

use crate::ecs::resource::TimelineState;
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_history_core::HistoryEntry;

/// The clip the timeline showed on each side of an edit that changed what a model plays, so the clip on
/// display stays the clip the model plays whatever was shown in between.
#[derive(Debug, thyllore_history_core::HeldMemory)]
pub struct ShownClip {
    other_side: Option<SourceClipId>,
    this_side: Option<SourceClipId>,
    description: &'static str,
}

impl ShownClip {
    pub fn across(
        shown_before: Option<SourceClipId>,
        shown_after: Option<SourceClipId>,
        description: &'static str,
    ) -> Self {
        Self {
            other_side: shown_before,
            this_side: shown_after,
            description,
        }
    }
}

impl HistoryEntry<SceneEditFamily> for ShownClip {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, scene: &SceneEdit) -> Result<()> {
        ensure!(
            scene.world.contains_resource::<TimelineState>(),
            "the timeline left the world"
        );
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> Result<()> {
        let mut timeline = scene.world.resource_mut::<TimelineState>();

        timeline.replace_shown_clip(self.other_side);
        std::mem::swap(&mut self.other_side, &mut self.this_side);
        Ok(())
    }
}
