use anyhow::{ensure, Result};

use crate::ecs::storage::Component;
use crate::ecs::world::{Entity, World};
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_history_core::{HeldBytes, HistoryEntry};

/// An edit of one component of an entity: holds the component on the other side of the edit, or
/// `None` when the entity did not carry it there.
pub struct ComponentEdit<C> {
    entity: Entity,
    other: Option<C>,
    description: &'static str,
}

impl<C> std::fmt::Debug for ComponentEdit<C> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ComponentEdit")
            .field("component", &std::any::type_name::<C>())
            .field("entity", &self.entity)
            .field("holds_value", &self.other.is_some())
            .field("description", &self.description)
            .finish()
    }
}

impl<C: Component> ComponentEdit<C> {
    pub fn holding(entity: Entity, other: Option<C>, description: &'static str) -> Self {
        Self {
            entity,
            other,
            description,
        }
    }
}

impl<C: Component + Clone> ComponentEdit<C> {
    /// Notes the component as it is now, before the edit writes it.
    pub fn capture(world: &World, entity: Entity, description: &'static str) -> Self {
        Self::holding(
            entity,
            world.get_component::<C>(entity).cloned(),
            description,
        )
    }
}

impl<C: Component> HistoryEntry<SceneEditFamily> for ComponentEdit<C> {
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
        let live = scene.world.get_component_mut::<C>(self.entity);

        match (live, self.other.take()) {
            (Some(live), Some(mut other)) => {
                std::mem::swap(live, &mut other);
                self.other = Some(other);
            }
            (None, Some(other)) => scene.world.insert_component(self.entity, other),
            (Some(_), None) => self.other = scene.world.take_component::<C>(self.entity),
            (None, None) => {}
        }
        Ok(())
    }

    fn held_bytes(&self) -> HeldBytes {
        HeldBytes {
            cpu: self.other.as_ref().map_or(0, C::heap_bytes),
            gpu: 0,
        }
    }
}
