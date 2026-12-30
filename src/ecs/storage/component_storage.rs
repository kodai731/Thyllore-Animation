use std::any::Any;

use thyllore_history_core::HistoryPolicy;

use crate::ecs::world::Entity;

pub trait Component: HistoryPolicy + Any {}
impl<T: HistoryPolicy + Any> Component for T {}

/// A component out of its storage, with its place in the storage's iteration order and its
/// `HistoryPolicy::heap_bytes`.
pub struct TakenComponent {
    pub(super) position: usize,
    pub(super) heap_bytes: u64,
    pub(super) value: Box<dyn Any>,
}

pub trait ComponentStorage: Any {
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn remove(&mut self, entity: Entity);
    fn take(&mut self, entity: Entity) -> Option<TakenComponent>;
    /// The component is of the type this storage holds; taken components return in reverse order.
    fn put(&mut self, entity: Entity, component: Box<dyn Any>, position: usize);
    fn contains(&self, entity: Entity) -> bool;
    fn entities(&self) -> Vec<Entity>;
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool;
    fn clear(&mut self);
}
