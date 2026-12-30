use std::any::TypeId;

use crate::ecs::world::Entity;

use super::component_storage::TakenComponent;

/// One component taken out of its storage, of the type `type_id` names, from `position` in its iteration order.
pub struct DetachedComponent {
    pub(super) type_id: TypeId,
    pub(super) taken: TakenComponent,
}

/// Every component an entity carried, held outside the world until the entity is attached again under its id.
#[must_use]
pub struct DetachedEntity {
    pub(crate) entity: Entity,
    pub(crate) components: Vec<DetachedComponent>,
}

impl DetachedEntity {
    pub fn entity(&self) -> Entity {
        self.entity
    }

    /// The memory the components keep outside their own structs.
    pub fn heap_bytes(&self) -> u64 {
        self.components
            .iter()
            .map(|component| component.taken.heap_bytes)
            .sum()
    }
}

impl std::fmt::Debug for DetachedEntity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DetachedEntity")
            .field("entity", &self.entity)
            .field("component_count", &self.components.len())
            .finish()
    }
}
