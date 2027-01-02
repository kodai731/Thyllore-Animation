use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
use crate::ecs::resource::{HistoryCommand, HistoryQueue};
use crate::ecs::world::World;
use thyllore_vulkan_core::resource::GraphicsResources;

#[derive(Clone, Debug, thyllore_history_core::EditLabel)]
pub enum EditHistoryEvent {
    Undo,
    Redo,
}

impl UiCommand for EditHistoryEvent {
    fn apply(self: Box<Self>, world: &mut World, _: &mut AssetStorage, _: &GraphicsResources) {
        let command = match *self {
            EditHistoryEvent::Undo => HistoryCommand::Undo,
            EditHistoryEvent::Redo => HistoryCommand::Redo,
        };

        world.resource_mut::<HistoryQueue>().push(command);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_and_redo_are_queued_in_the_order_they_were_sent() {
        let mut world = World::new();
        world.insert_resource(HistoryQueue::default());
        let mut assets = AssetStorage::default();
        let graphics = GraphicsResources::default();

        Box::new(EditHistoryEvent::Undo).apply(&mut world, &mut assets, &graphics);
        Box::new(EditHistoryEvent::Redo).apply(&mut world, &mut assets, &graphics);

        assert_eq!(
            world.resource_mut::<HistoryQueue>().take(),
            [HistoryCommand::Undo, HistoryCommand::Redo]
        );
    }
}
