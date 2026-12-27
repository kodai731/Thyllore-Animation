use std::fmt::Debug;
use std::rc::Rc;

use crate::ecs::storage::Component;
use crate::ecs::world::{Entity, World};

/// A component a removal took from an entity, held so an undo inserts it again.
pub trait KeptComponent: Debug {
    fn restore(&self, world: &mut World, entity: Entity);
}

impl<C: Component + Clone + Debug> KeptComponent for C {
    fn restore(&self, world: &mut World, entity: Entity) {
        world.insert_component(entity, self.clone());
    }
}

pub type KeepComponentFn = fn(&World, Entity) -> Option<Rc<dyn KeptComponent>>;

/// A component the scene form of an entity does not hold and an undo of its removal gives back:
/// state a feature keeps on its entity at runtime. The removal never names the component.
#[derive(Clone, Copy)]
pub struct KeptComponentHook {
    pub keep: KeepComponentFn,
}

inventory::collect!(KeptComponentHook);

#[macro_export]
macro_rules! kept_across_removal {
    ($component:ty) => {
        inventory::submit! {
            $crate::hooks::entity_removal::KeptComponentHook {
                keep: $crate::hooks::entity_removal::keep_component::<$component>,
            }
        }
    };
}

pub fn keep_component<C: Component + Clone + Debug>(
    world: &World,
    entity: Entity,
) -> Option<Rc<dyn KeptComponent>> {
    let component = world.get_component::<C>(entity)?.clone();

    Some(Rc::new(component))
}

/// Every registered component `entity` carries.
pub fn keep_registered_components(world: &World, entity: Entity) -> Vec<Rc<dyn KeptComponent>> {
    inventory::iter::<KeptComponentHook>
        .into_iter()
        .filter_map(|hook| (hook.keep)(world, entity))
        .collect()
}
