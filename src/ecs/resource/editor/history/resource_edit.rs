use anyhow::Result;

use crate::ecs::world::Resource;
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_history_core::{HeldBytes, HistoryEntry, HistoryPolicy};

/// An edit of one resource: holds the resource on the other side of the edit, or `None` when the world
/// did not hold it there.
#[derive(thyllore_history_core::HeldMemory)]
pub struct ResourceEdit<R: HistoryPolicy> {
    #[held(with = measure_other_side::<R>)]
    other: Option<R>,
    description: &'static str,
}

fn measure_other_side<R: HistoryPolicy>(other: &Option<R>) -> HeldBytes {
    other
        .as_ref()
        .map_or_else(HeldBytes::default, R::snapshot_held_bytes)
}

impl<R: HistoryPolicy> std::fmt::Debug for ResourceEdit<R> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ResourceEdit")
            .field("resource", &std::any::type_name::<R>())
            .field("holds_value", &self.other.is_some())
            .field("description", &self.description)
            .finish()
    }
}

impl<R: Resource + HistoryPolicy> ResourceEdit<R> {
    pub fn holding(other: Option<R>, description: &'static str) -> Self {
        Self { other, description }
    }
}

impl<R: Resource + HistoryPolicy> HistoryEntry<SceneEditFamily> for ResourceEdit<R> {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, _: &SceneEdit) -> Result<()> {
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> Result<()> {
        let live = scene.world.remove_resource::<R>();
        if let Some(other) = self.other.take() {
            scene.world.insert_resource(other);
        }
        self.other = live;

        Ok(())
    }
}
