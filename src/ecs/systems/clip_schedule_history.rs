use anyhow::{anyhow, ensure, Result};

use crate::ecs::component::ClipSchedule;
use crate::ecs::systems::keep_instances_of_library_clips;
use crate::ecs::world::Entity;
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_history_core::HistoryEntry;

/// An edit of an entity's clip schedule: holds the schedule on the other side of the edit.
#[derive(Debug)]
pub struct ClipScheduleEdit {
    entity: Entity,
    other: ClipSchedule,
    description: &'static str,
}

impl ClipScheduleEdit {
    pub fn new(entity: Entity, before: ClipSchedule, description: &'static str) -> Self {
        Self {
            entity,
            other: before,
            description,
        }
    }

    pub fn entity(&self) -> Entity {
        self.entity
    }

    /// `false` when the held schedule names a clip that did not come back.
    pub fn rebind_clips(&mut self, reloaded: &[(SourceClipId, Option<SourceClipId>)]) -> bool {
        self.other.rebind_clips(reloaded)
    }
}

impl HistoryEntry<SceneEditFamily> for ClipScheduleEdit {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, scene: &SceneEdit) -> Result<()> {
        ensure!(
            scene.world.has_component::<ClipSchedule>(self.entity),
            "entity {} has no clip schedule",
            self.entity
        );
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> Result<()> {
        let playable = keep_instances_of_library_clips(scene.world, &self.other);
        let schedule = scene
            .world
            .get_component_mut::<ClipSchedule>(self.entity)
            .ok_or_else(|| anyhow!("entity {} has no clip schedule", self.entity))?;

        self.other = std::mem::replace(schedule, playable);
        Ok(())
    }
}
