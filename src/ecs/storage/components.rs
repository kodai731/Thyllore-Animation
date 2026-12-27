use std::any::TypeId;
use std::collections::HashMap;

use crate::ecs::world::Entity;

use super::component_storage::{Component, ComponentStorage};
use super::detached_entity::DetachedComponent;
use super::typed_storage::TypedStorage;

pub struct Components {
    storages: HashMap<TypeId, Box<dyn ComponentStorage>>,
}

impl std::fmt::Debug for Components {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Components")
            .field("storage_count", &self.storages.len())
            .finish()
    }
}

impl Default for Components {
    fn default() -> Self {
        Self::new()
    }
}

impl Components {
    pub fn new() -> Self {
        Self {
            storages: HashMap::new(),
        }
    }

    pub fn register<T: Component>(&mut self) {
        let type_id = TypeId::of::<T>();
        if !self.storages.contains_key(&type_id) {
            self.storages
                .insert(type_id, Box::new(TypedStorage::<T>::new()));
        }
    }

    pub fn register_with_capacity<T: Component>(&mut self, capacity: usize) {
        let type_id = TypeId::of::<T>();
        if !self.storages.contains_key(&type_id) {
            self.storages.insert(
                type_id,
                Box::new(TypedStorage::<T>::with_capacity(capacity)),
            );
        }
    }

    pub fn is_registered<T: Component>(&self) -> bool {
        self.storages.contains_key(&TypeId::of::<T>())
    }

    pub fn insert<T: Component>(&mut self, entity: Entity, component: T) {
        let type_id = TypeId::of::<T>();
        let storage = self
            .storages
            .entry(type_id)
            .or_insert_with(|| Box::new(TypedStorage::<T>::new()));
        let typed = storage
            .as_any_mut()
            .downcast_mut::<TypedStorage<T>>()
            .expect("Type mismatch in component storage");
        typed.insert(entity, component);
    }

    pub fn get<T: Component>(&self, entity: Entity) -> Option<&T> {
        let type_id = TypeId::of::<T>();
        self.storages.get(&type_id).and_then(|storage| {
            storage
                .as_any()
                .downcast_ref::<TypedStorage<T>>()
                .and_then(|typed| typed.get(entity))
        })
    }

    pub fn get_mut<T: Component>(&mut self, entity: Entity) -> Option<&mut T> {
        let type_id = TypeId::of::<T>();
        self.storages.get_mut(&type_id).and_then(|storage| {
            storage
                .as_any_mut()
                .downcast_mut::<TypedStorage<T>>()
                .and_then(|typed| typed.get_mut(entity))
        })
    }

    pub fn contains<T: Component>(&self, entity: Entity) -> bool {
        let type_id = TypeId::of::<T>();
        self.storages
            .get(&type_id)
            .map(|storage| storage.contains(entity))
            .unwrap_or(false)
    }

    pub fn remove<T: Component>(&mut self, entity: Entity) {
        let type_id = TypeId::of::<T>();
        if let Some(storage) = self.storages.get_mut(&type_id) {
            storage.remove(entity);
        }
    }

    pub fn remove_entity(&mut self, entity: Entity) {
        for storage in self.storages.values_mut() {
            storage.remove(entity);
        }
    }

    pub fn contains_entity(&self, entity: Entity) -> bool {
        self.storages
            .values()
            .any(|storage| storage.contains(entity))
    }

    pub fn take_entity(&mut self, entity: Entity) -> Vec<DetachedComponent> {
        self.storages
            .iter_mut()
            .filter_map(|(type_id, storage)| {
                let (position, value) = storage.take(entity)?;

                Some(DetachedComponent {
                    type_id: *type_id,
                    position,
                    value,
                })
            })
            .collect()
    }

    /// The components of `type_ids` the entity carries; its other components stay.
    pub fn take_components(
        &mut self,
        entity: Entity,
        type_ids: &[TypeId],
    ) -> Vec<DetachedComponent> {
        type_ids
            .iter()
            .filter_map(|type_id| {
                let (position, value) = self.storages.get_mut(type_id)?.take(entity)?;

                Some(DetachedComponent {
                    type_id: *type_id,
                    position,
                    value,
                })
            })
            .collect()
    }

    /// The storages of the components still exist: a storage is never dropped once a type was inserted.
    pub fn put_entity(&mut self, entity: Entity, components: Vec<DetachedComponent>) {
        for component in components {
            let storage = self
                .storages
                .get_mut(&component.type_id)
                .expect("the storage a component was taken from stays registered");
            storage.put(entity, component.value, component.position);
        }
    }

    pub fn entities<T: Component>(&self) -> Vec<Entity> {
        let type_id = TypeId::of::<T>();
        self.storages
            .get(&type_id)
            .map(|storage| storage.entities())
            .unwrap_or_default()
    }

    pub fn storage<T: Component>(&self) -> Option<&TypedStorage<T>> {
        let type_id = TypeId::of::<T>();
        self.storages
            .get(&type_id)
            .and_then(|storage| storage.as_any().downcast_ref::<TypedStorage<T>>())
    }

    pub fn storage_mut<T: Component>(&mut self) -> Option<&mut TypedStorage<T>> {
        let type_id = TypeId::of::<T>();
        self.storages
            .get_mut(&type_id)
            .and_then(|storage| storage.as_any_mut().downcast_mut::<TypedStorage<T>>())
    }

    pub fn clear(&mut self) {
        for storage in self.storages.values_mut() {
            storage.clear();
        }
    }

    pub fn storage_count(&self) -> usize {
        self.storages.len()
    }

    pub fn total_component_count(&self) -> usize {
        self.storages.values().map(|s| s.len()).sum()
    }
}
