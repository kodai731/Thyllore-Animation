use std::fmt::Debug;

use anyhow::{ensure, Result};

use crate::ecs::storage::Component;
use crate::ecs::world::{Entity, World};
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_history_core::HistoryEntry;

/// An edit of one component of an entity: holds the component on the other side of the edit, or
/// `None` when the entity did not carry it there.
#[derive(Debug)]
pub struct ComponentEdit<C> {
    entity: Entity,
    other: Option<C>,
    description: &'static str,
}

impl<C: Component + Clone> ComponentEdit<C> {
    /// Notes the component as it is now, before the edit writes it.
    pub fn capture(world: &World, entity: Entity, description: &'static str) -> Self {
        Self {
            entity,
            other: world.get_component::<C>(entity).cloned(),
            description,
        }
    }
}

impl<C: Component + Clone + Debug> HistoryEntry<SceneEditFamily> for ComponentEdit<C> {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, scene: &SceneEdit) -> Result<()> {
        ensure!(
            scene.world.is_alive(self.entity),
            "entity {} left the scene",
            self.entity
        );
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> Result<()> {
        let current = scene.world.get_component::<C>(self.entity).cloned();

        match self.other.take() {
            Some(other) => scene.world.insert_component(self.entity, other),
            None => scene.world.remove_component::<C>(self.entity),
        }
        self.other = current;
        Ok(())
    }
}
