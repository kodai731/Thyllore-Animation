use std::any::Any;

use thyllore_history_core::HistoryPolicy;

use crate::ecs::world::Entity;

pub trait Component: HistoryPolicy + Any {}
impl<T: HistoryPolicy + Any> Component for T {}

pub trait ComponentStorage: Any {
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn remove(&mut self, entity: Entity);
    /// The component with its place in the storage's iteration order.
    fn take(&mut self, entity: Entity) -> Option<(usize, Box<dyn Any>)>;
    /// The component is of the type this storage holds; taken components return in reverse order.
    fn put(&mut self, entity: Entity, component: Box<dyn Any>, position: usize);
    fn contains(&self, entity: Entity) -> bool;
    fn entities(&self) -> Vec<Entity>;
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool;
    fn clear(&mut self);
}
