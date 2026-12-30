use anyhow::{ensure, Result};

use crate::ecs::world::Resource;
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_history_core::{HistoryEntry, HistoryPolicy};

/// An edit of one resource: holds the resource on the other side of the edit.
#[derive(thyllore_history_core::HeldMemory)]
pub struct ResourceEdit<R: HistoryPolicy> {
    #[held(with = R::snapshot_held_bytes)]
    other: R,
    description: &'static str,
}

impl<R: HistoryPolicy> std::fmt::Debug for ResourceEdit<R> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ResourceEdit")
            .field("resource", &std::any::type_name::<R>())
            .field("description", &self.description)
            .finish()
    }
}

impl<R: Resource + HistoryPolicy> ResourceEdit<R> {
    pub fn holding(other: R, description: &'static str) -> Self {
        Self { other, description }
    }
}

impl<R: Resource + HistoryPolicy> HistoryEntry<SceneEditFamily> for ResourceEdit<R> {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, scene: &SceneEdit) -> Result<()> {
        ensure!(
            scene.world.contains_resource::<R>(),
            "resource {} left the world",
            std::any::type_name::<R>()
        );
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> Result<()> {
        std::mem::swap(&mut *scene.world.resource_mut::<R>(), &mut self.other);
        Ok(())
    }
}
