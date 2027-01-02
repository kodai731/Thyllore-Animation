use std::any::{Any, TypeId};
use std::cell::{Ref, RefCell, RefMut};
use std::collections::HashMap;

use glam::{Mat4, Quat, Vec3};
use thyllore_history_core::{HistoryPolicy, Recording};

use crate::asset::AssetId;
use crate::ecs::component::{
    Animated, AnimationMeta, ClipSchedule, Constrained, ConstraintSet, EditorDisplay, EntityIcon,
    MeshHandle, Model, Skinned, SpringBoneSetup, WithSpringBone,
};
#[cfg(feature = "ml")]
use crate::ecs::component::{InferenceActorSetup, WithInferenceActor};
use crate::ecs::events::{UiCommand, UiCommandQueue};
use crate::ecs::{EditJournal, SceneEntry};

pub trait Resource: Any + 'static {
    /// Keeps the value in the journal of the open edit scope when its type is recorded.
    fn capture_before_write(&self, journal: &mut EditJournal)
    where
        Self: Sized;

    /// Notes in the journal of the open edit scope that the world holds no value of a recorded type.
    fn capture_absence_before_write(journal: &mut EditJournal)
    where
        Self: Sized;
}

impl<T: HistoryPolicy + Any> Resource for T {
    fn capture_before_write(&self, journal: &mut EditJournal) {
        if matches!(T::RECORDING, Recording::Recorded) {
            journal.capture_resource(self);
        }
    }

    fn capture_absence_before_write(journal: &mut EditJournal) {
        if matches!(T::RECORDING, Recording::Recorded) {
            journal.capture_absent_resource::<T>();
        }
    }
}

pub struct Resources {
    data: HashMap<TypeId, RefCell<Box<dyn Any>>>,
}

impl std::fmt::Debug for Resources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resources")
            .field("count", &self.data.len())
            .finish()
    }
}

impl Default for Resources {
    fn default() -> Self {
        Self::new()
    }
}

pub struct ResRef<'a, T: 'static>(Ref<'a, Box<dyn Any>>, std::marker::PhantomData<T>);
pub struct ResMut<'a, T: 'static> {
    value: RefMut<'a, Box<dyn Any>>,
    journal: &'a RefCell<Option<EditJournal>>,
    resource_type: std::marker::PhantomData<T>,
}

impl<'a, T: 'static> std::ops::Deref for ResRef<'a, T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        self.0
            .downcast_ref::<T>()
            .expect("type mismatch in ResRef: TypeId guarantees correct type")
    }
}

impl<'a, T: 'static> std::ops::Deref for ResMut<'a, T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        self.value
            .downcast_ref::<T>()
            .expect("type mismatch in ResMut: TypeId guarantees correct type")
    }
}

impl<'a, T: Resource> std::ops::DerefMut for ResMut<'a, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        let resource = self
            .value
            .downcast_mut::<T>()
            .expect("type mismatch in ResMut: TypeId guarantees correct type");
        capture_resource_before_write(self.journal, resource);

        resource
    }
}

fn capture_resource_before_write<R: Resource>(
    journal: &RefCell<Option<EditJournal>>,
    resource: &R,
) {
    if let Some(journal) = journal.borrow_mut().as_mut().filter(|j| j.is_capturing()) {
        resource.capture_before_write(journal);
    }
}

impl Resources {
    pub fn new() -> Self {
        Self {
            data: HashMap::new(),
        }
    }

    pub fn insert<R: Resource>(&mut self, resource: R) {
        let type_id = TypeId::of::<R>();
        self.data.insert(type_id, RefCell::new(Box::new(resource)));
    }

    pub fn get<R: Resource>(&self) -> Option<ResRef<'_, R>> {
        let type_id = TypeId::of::<R>();
        self.data
            .get(&type_id)
            .map(|cell| ResRef(cell.borrow(), std::marker::PhantomData))
    }

    fn borrow_mut<R: Resource>(&self) -> Option<RefMut<'_, Box<dyn Any>>> {
        self.data
            .get(&TypeId::of::<R>())
            .map(|cell| cell.borrow_mut())
    }

    pub fn remove<R: Resource>(&mut self) -> Option<R> {
        let type_id = TypeId::of::<R>();
        self.data
            .remove(&type_id)
            .and_then(|cell| cell.into_inner().downcast::<R>().ok())
            .map(|boxed| *boxed)
    }

    pub fn contains<R: Resource>(&self) -> bool {
        let type_id = TypeId::of::<R>();
        self.data.contains_key(&type_id)
    }
}

pub type Entity = u64;

#[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct Name(pub String);

#[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            translation: Vec3::new(0.0, 0.0, 0.0),
            rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 1.0),
            scale: Vec3::new(1.0, 1.0, 1.0),
        }
    }
}

impl Transform {
    pub fn to_matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

#[derive(Clone, Debug, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory)]
#[unrecorded(derived)]
pub struct GlobalTransform(pub Mat4);

impl Default for GlobalTransform {
    fn default() -> Self {
        Self(Mat4::IDENTITY)
    }
}

impl GlobalTransform {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thyllore_history_core::HeldMemory)]
pub enum Visibility {
    Shown,
    Hidden,
}

impl Visibility {
    pub fn is_visible(self) -> bool {
        self == Visibility::Shown
    }
}

impl From<bool> for Visibility {
    fn from(visible: bool) -> Self {
        if visible {
            Visibility::Shown
        } else {
            Visibility::Hidden
        }
    }
}

#[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct Visible(pub Visibility);

impl Default for Visible {
    fn default() -> Self {
        Self(Visibility::Shown)
    }
}

#[derive(Clone, Debug, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory)]
#[unrecorded(structure)]
pub struct Parent(pub Entity);

#[derive(
    Clone, Debug, Default, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory,
)]
#[unrecorded(structure)]
pub struct Children(pub Vec<Entity>);

#[derive(Clone, Debug, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory)]
#[unrecorded(derived)]
pub struct MeshRef {
    pub mesh_asset_id: AssetId,
    pub object_index: usize,
}

#[derive(Clone, Debug, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory)]
#[unrecorded(derived)]
pub struct MaterialRef(pub AssetId);

#[derive(Clone, Debug, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory)]
#[unrecorded(derived)]
pub struct SkeletonRef(pub AssetId);

#[derive(
    Clone, Debug, Default, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct Animator {
    pub time: f32,
    pub speed: f32,
    pub playing: bool,
    pub looping: bool,
}

impl Animator {
    pub fn new() -> Self {
        Self {
            time: 0.0,
            speed: 1.0,
            playing: true,
            looping: true,
        }
    }
}

#[derive(
    Clone, Debug, Default, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct LineRendering {
    pub line_width: f32,
}

impl LineRendering {
    pub fn new(line_width: f32) -> Self {
        Self { line_width }
    }
}

#[derive(
    Clone, Debug, Default, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct BillboardBehavior {
    pub always_face_camera: bool,
}

impl BillboardBehavior {
    pub fn new(always_face_camera: bool) -> Self {
        Self { always_face_camera }
    }
}

#[derive(Clone, Debug, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory)]
#[unrecorded(derived)]
pub struct NodeRef(pub AssetId);

#[derive(Clone, Debug, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory)]
#[unrecorded(derived)]
pub struct SkinRef {
    pub skeleton_asset_id: AssetId,
    pub joint_indices: Vec<u32>,
    pub inverse_bind_matrices: Vec<Mat4>,
}

pub struct World {
    next_entity: Entity,
    resources: Resources,
    components: crate::ecs::storage::Components,
    component_registry: crate::ecs::registry::ComponentRegistry,
    journal: RefCell<Option<EditJournal>>,
}

impl std::fmt::Debug for World {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("World")
            .field("entity_count", &self.entity_count())
            .field("resources", &self.resources)
            .field("components", &self.components)
            .finish()
    }
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

impl World {
    pub fn new() -> Self {
        Self {
            next_entity: 1,
            resources: Resources::new(),
            components: crate::ecs::storage::Components::new(),
            component_registry: crate::ecs::registry::ComponentRegistry::new(),
            journal: RefCell::new(None),
        }
    }

    /// Starts an edit scope: until it is closed, the first write of every recorded value keeps the value
    /// it replaces.
    pub fn open_edit_journal(&mut self) {
        *self.journal.get_mut() = Some(EditJournal::default());
    }

    pub fn close_edit_journal(&mut self) -> Option<EditJournal> {
        self.journal.get_mut().take()
    }

    pub(crate) fn pause_edit_journal(&mut self) {
        if let Some(journal) = self.journal.get_mut() {
            journal.pause();
        }
    }

    pub(crate) fn resume_edit_journal(&mut self) {
        if let Some(journal) = self.journal.get_mut() {
            journal.resume();
        }
    }

    /// The open scope records `entity`, spawned unrecorded by an earlier scope, as joining the scene.
    pub(crate) fn adopt_into_edit_scope(&mut self, entity: Entity) {
        if let Some(journal) = self.journal.get_mut() {
            journal.adopt_spawned(entity);
        }
    }

    /// An entry of the open scope holds the descendants of `owner` and its components of `kinds`.
    pub(crate) fn hold_contents_in_entry(&mut self, owner: Entity, kinds: Vec<std::any::TypeId>) {
        if let Some(journal) = self.journal.get_mut() {
            journal.hold_contents(owner, kinds);
        }
    }

    /// Hands an entry an edit made by itself to the open scope; without one the entry is given back.
    pub fn note_edit_entry(&self, entry: SceneEntry) -> Option<SceneEntry> {
        match self.journal.borrow_mut().as_mut() {
            Some(journal) => {
                journal.note_entry(entry);
                None
            }
            None => Some(entry),
        }
    }

    fn capture_component_before_write<T: crate::ecs::storage::Component>(&self, entity: Entity) {
        if !matches!(T::RECORDING, Recording::Recorded) {
            return;
        }

        if let Some(journal) = self
            .journal
            .borrow_mut()
            .as_mut()
            .filter(|j| j.is_capturing())
        {
            journal.capture_component(entity, || {
                self.components
                    .get::<T>(entity)
                    .and_then(T::snapshot_for_history)
            });
        }
    }

    fn capture_components_before_write<T: crate::ecs::storage::Component>(&self) {
        if !matches!(T::RECORDING, Recording::Recorded) {
            return;
        }
        if !self
            .journal
            .borrow()
            .as_ref()
            .is_some_and(|j| j.is_capturing())
        {
            return;
        }

        for entity in self.components.entities::<T>() {
            self.capture_component_before_write::<T>(entity);
        }
    }

    pub fn get_component<T: crate::ecs::storage::Component>(&self, entity: Entity) -> Option<&T> {
        self.components.get::<T>(entity)
    }

    pub fn get_component_mut<T: crate::ecs::storage::Component>(
        &mut self,
        entity: Entity,
    ) -> Option<&mut T> {
        self.capture_component_before_write::<T>(entity);
        self.components.get_mut::<T>(entity)
    }

    pub fn get_component_ref<T: crate::ecs::storage::Component>(
        &self,
        entity: Entity,
    ) -> Option<&T> {
        self.components.get::<T>(entity)
    }

    pub fn get_component_ref_mut<T: crate::ecs::storage::Component>(
        &mut self,
        entity: Entity,
    ) -> Option<&mut T> {
        self.capture_component_before_write::<T>(entity);
        self.components.get_mut::<T>(entity)
    }

    pub fn insert_component<T: crate::ecs::storage::Component>(
        &mut self,
        entity: Entity,
        component: T,
    ) {
        self.capture_component_before_write::<T>(entity);
        self.component_registry.register::<T>();
        self.components.insert(entity, component);
    }

    pub fn has_component<T: crate::ecs::storage::Component>(&self, entity: Entity) -> bool {
        self.components.contains::<T>(entity)
    }

    pub fn remove_component<T: crate::ecs::storage::Component>(&mut self, entity: Entity) {
        self.take_component::<T>(entity);
    }

    pub fn take_component<T: crate::ecs::storage::Component>(
        &mut self,
        entity: Entity,
    ) -> Option<T> {
        self.capture_component_before_write::<T>(entity);
        self.components.storage_mut::<T>()?.remove(entity)
    }

    pub fn component_entities<T: crate::ecs::storage::Component>(&self) -> Vec<Entity> {
        self.components.entities::<T>()
    }

    pub fn components(&self) -> &crate::ecs::storage::Components {
        &self.components
    }

    pub fn components_mut(&mut self) -> &mut crate::ecs::storage::Components {
        &mut self.components
    }

    pub fn component_registry(&self) -> &crate::ecs::registry::ComponentRegistry {
        &self.component_registry
    }

    pub fn storage<T: crate::ecs::storage::Component>(
        &self,
    ) -> Option<&crate::ecs::storage::TypedStorage<T>> {
        self.components.storage::<T>()
    }

    pub fn storage_mut<T: crate::ecs::storage::Component>(
        &mut self,
    ) -> Option<&mut crate::ecs::storage::TypedStorage<T>> {
        self.capture_components_before_write::<T>();
        self.components.storage_mut::<T>()
    }

    pub fn iter_components<T: crate::ecs::storage::Component>(
        &self,
    ) -> impl Iterator<Item = (Entity, &T)> {
        self.components
            .storage::<T>()
            .into_iter()
            .flat_map(|s| s.iter())
    }

    pub fn iter_components_mut<T: crate::ecs::storage::Component>(
        &mut self,
    ) -> impl Iterator<Item = (Entity, &mut T)> {
        self.capture_components_before_write::<T>();
        self.components
            .storage_mut::<T>()
            .into_iter()
            .flat_map(|s| s.iter_mut())
    }

    pub fn insert_resource<R: Resource>(&mut self, resource: R) {
        self.capture_resource_presence_before_write::<R>();
        self.resources.insert(resource);
    }

    fn capture_resource_presence_before_write<R: Resource>(&self) {
        if let Some(present) = self.resources.get::<R>() {
            capture_resource_before_write(&self.journal, &*present);
            return;
        }

        let mut journal = self.journal.borrow_mut();
        if let Some(journal) = journal.as_mut().filter(|j| j.is_capturing()) {
            R::capture_absence_before_write(journal);
        }
    }

    pub fn resource<R: Resource>(&self) -> ResRef<'_, R> {
        self.resources.get::<R>().expect(&format!(
            "resource<{}> not found: call insert_resource() first",
            std::any::type_name::<R>()
        ))
    }

    pub fn resource_mut<R: Resource>(&self) -> ResMut<'_, R> {
        self.get_resource_mut::<R>().expect(&format!(
            "resource_mut<{}> not found: call insert_resource() first",
            std::any::type_name::<R>()
        ))
    }

    pub fn get_resource<R: Resource>(&self) -> Option<ResRef<'_, R>> {
        self.resources.get::<R>()
    }

    pub fn get_resource_mut<R: Resource>(&self) -> Option<ResMut<'_, R>> {
        self.resources.borrow_mut::<R>().map(|value| ResMut {
            value,
            journal: &self.journal,
            resource_type: std::marker::PhantomData,
        })
    }

    pub fn remove_resource<R: Resource>(&mut self) -> Option<R> {
        self.capture_resource_presence_before_write::<R>();
        self.resources.remove::<R>()
    }

    pub fn contains_resource<R: Resource>(&self) -> bool {
        self.resources.contains::<R>()
    }

    pub fn send_command(&self, command: impl UiCommand + 'static) {
        self.resource_mut::<UiCommandQueue>()
            .send(Box::new(command));
    }

    pub fn send_boxed_command(&self, command: Box<dyn UiCommand>) {
        self.resource_mut::<UiCommandQueue>().send(command);
    }

    pub fn spawn(&mut self) -> Entity {
        let entity = self.next_entity;
        self.next_entity += 1;
        if let Some(journal) = self.journal.get_mut().as_mut().filter(|j| j.is_capturing()) {
            journal.note_spawned(entity);
        }
        entity
    }

    pub fn despawn(&mut self, entity: Entity) {
        self.detach_from_parent(entity);
        self.components.remove_entity(entity);
    }

    pub fn is_alive(&self, entity: Entity) -> bool {
        self.components.contains_entity(entity)
    }

    /// Takes every component of the entity out of the world; ids are never reused, so the entity can
    /// come back under its id. The `Children` of its parent are left as they are.
    pub fn detach_entity(&mut self, entity: Entity) -> crate::ecs::storage::DetachedEntity {
        crate::ecs::storage::DetachedEntity {
            entity,
            components: self.components.take_entity(entity),
        }
    }

    /// Takes the components of `type_ids` off an entity that stays in the world; `attach_entity` gives
    /// them back.
    pub fn detach_components(
        &mut self,
        entity: Entity,
        type_ids: &[TypeId],
    ) -> crate::ecs::storage::DetachedEntity {
        crate::ecs::storage::DetachedEntity {
            entity,
            components: self.components.take_components(entity, type_ids),
        }
    }

    pub fn attach_entity(&mut self, detached: crate::ecs::storage::DetachedEntity) {
        self.components
            .put_entity(detached.entity, detached.components);
    }

    fn detach_from_parent(&mut self, entity: Entity) {
        let Some(parent) = self.get_component::<Parent>(entity).map(|parent| parent.0) else {
            return;
        };

        if let Some(siblings) = self.get_component_mut::<Children>(parent) {
            siblings.0.retain(|sibling| *sibling != entity);
        }
    }

    pub fn query_renderable(&self) -> Vec<Entity> {
        self.iter_components::<MeshRef>()
            .filter(|(e, _)| self.is_hierarchy_visible(*e))
            .map(|(e, _)| e)
            .collect()
    }

    fn is_hierarchy_visible(&self, entity: Entity) -> bool {
        let mut current = entity;
        loop {
            let visible = self
                .get_component::<Visible>(current)
                .map(|v| v.0.is_visible())
                .unwrap_or(true);

            if !visible {
                return false;
            }

            match self.get_component::<Parent>(current) {
                Some(parent) => current = parent.0,
                None => return true,
            }
        }
    }

    pub fn has_mesh_entities(&self) -> bool {
        self.iter_components::<MeshRef>().next().is_some()
    }

    pub fn query_animated(&self) -> Vec<Entity> {
        self.iter_components::<Animator>().map(|(e, _)| e).collect()
    }

    pub fn query_skinned(&self) -> Vec<Entity> {
        self.iter_components::<SkinRef>().map(|(e, _)| e).collect()
    }

    pub fn query_line_rendering(&self) -> Vec<Entity> {
        self.iter_components::<LineRendering>()
            .map(|(e, _)| e)
            .collect()
    }

    pub fn query_billboards(&self) -> Vec<Entity> {
        self.iter_components::<BillboardBehavior>()
            .map(|(e, _)| e)
            .collect()
    }

    pub fn entities_with<C: crate::ecs::storage::Component + 'static>(&self) -> Vec<Entity> {
        let mut entities: Vec<Entity> = self.iter_components::<C>().map(|(e, _)| e).collect();
        entities.sort();
        entities
    }

    pub fn query_with_parent(&self) -> Vec<Entity> {
        self.iter_components::<Parent>().map(|(e, _)| e).collect()
    }

    pub fn get_root_entities(&self) -> Vec<Entity> {
        self.iter_components::<GlobalTransform>()
            .filter(|(e, _)| !self.has_component::<Parent>(*e))
            .map(|(e, _)| e)
            .collect()
    }

    pub fn iter_models(&self) -> impl Iterator<Item = (Entity, &MeshHandle)> {
        self.iter_components::<MeshHandle>()
            .filter(|(e, _)| self.has_component::<Model>(*e))
    }

    pub fn iter_animated_entities(&self) -> impl Iterator<Item = (Entity, &Animator)> {
        self.iter_components::<Animator>()
            .filter(|(e, _)| self.has_component::<Animated>(*e))
    }

    pub fn iter_skinned_entities(&self) -> impl Iterator<Item = (Entity, &SkinRef)> {
        self.iter_components::<SkinRef>()
            .filter(|(e, _)| self.has_component::<Skinned>(*e))
    }

    pub fn iter_constrained_entities(&self) -> impl Iterator<Item = (Entity, &ConstraintSet)> {
        self.iter_components::<ConstraintSet>()
            .filter(|(e, _)| self.has_component::<Constrained>(*e))
    }

    pub fn query_spring_bone_entities(&self) -> Vec<Entity> {
        self.iter_components::<WithSpringBone>()
            .map(|(e, _)| e)
            .collect()
    }

    pub fn entity_count(&self) -> usize {
        self.component_entities::<GlobalTransform>().len()
    }

    pub fn find_child_mesh_entities(&self, parent: Entity) -> Vec<Entity> {
        self.get_component::<Children>(parent)
            .map(|children| {
                children
                    .0
                    .iter()
                    .copied()
                    .filter(|&child| self.has_component::<MeshRef>(child))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn clear(&mut self) {
        self.components.clear();
    }

    pub fn add_child(&mut self, parent: Entity, child: Entity) {
        if let Some(children) = self.get_component_mut::<Children>(parent) {
            children.0.push(child);
        } else {
            self.insert_component(parent, Children(vec![child]));
        }
    }
}

pub struct EntityBuilder<'a> {
    world: &'a mut World,
    entity: Entity,
}

impl<'a> EntityBuilder<'a> {
    pub fn new(world: &'a mut World) -> Self {
        let entity = world.spawn();
        Self { world, entity }
    }

    pub fn with_name(self, name: &str) -> Self {
        self.world
            .insert_component(self.entity, Name(name.to_string()));
        self
    }

    pub fn with_transform(self, transform: Transform) -> Self {
        self.world.insert_component(self.entity, transform);
        self.world
            .insert_component(self.entity, GlobalTransform::new());
        self
    }

    pub fn with_global_transform(self) -> Self {
        self.world
            .insert_component(self.entity, GlobalTransform::new());
        self
    }

    pub fn with_visible(self, visible: bool) -> Self {
        self.world
            .insert_component(self.entity, Visible(Visibility::from(visible)));
        self
    }

    pub fn with_parent(self, parent: Entity) -> Self {
        self.world.insert_component(self.entity, Parent(parent));
        self.world.add_child(parent, self.entity);
        self
    }

    pub fn with_mesh(self, mesh_asset_id: AssetId, object_index: usize) -> Self {
        self.world.insert_component(
            self.entity,
            MeshRef {
                mesh_asset_id,
                object_index,
            },
        );
        self
    }

    pub fn with_material(self, material_asset_id: AssetId) -> Self {
        self.world
            .insert_component(self.entity, MaterialRef(material_asset_id));
        self
    }

    pub fn with_skeleton(self, skeleton_asset_id: AssetId) -> Self {
        self.world
            .insert_component(self.entity, SkeletonRef(skeleton_asset_id));
        self
    }

    pub fn with_animator(self, animator: Animator) -> Self {
        self.world.insert_component(self.entity, animator);
        self
    }

    pub fn with_line_rendering(self, line_width: f32) -> Self {
        self.world
            .insert_component(self.entity, LineRendering::new(line_width));
        self
    }

    pub fn with_billboard(self, always_face_camera: bool) -> Self {
        self.world
            .insert_component(self.entity, BillboardBehavior::new(always_face_camera));
        self
    }

    pub fn with_node(self, node_asset_id: AssetId) -> Self {
        self.world
            .insert_component(self.entity, NodeRef(node_asset_id));
        self
    }

    pub fn with_skin(
        self,
        skeleton_asset_id: AssetId,
        joint_indices: Vec<u32>,
        inverse_bind_matrices: Vec<Mat4>,
    ) -> Self {
        self.world.insert_component(
            self.entity,
            SkinRef {
                skeleton_asset_id,
                joint_indices,
                inverse_bind_matrices,
            },
        );
        self
    }

    pub fn with_clip_schedule(self, schedule: ClipSchedule) -> Self {
        self.world.insert_component(self.entity, schedule);
        self
    }

    pub fn with_animation_meta(self, meta: AnimationMeta) -> Self {
        self.world.insert_component(self.entity, meta);
        self
    }

    pub fn with_constraint_set(self, constraint_set: ConstraintSet) -> Self {
        self.world.insert_component(self.entity, constraint_set);
        self.world.insert_component(self.entity, Constrained);
        self
    }

    pub fn with_spring_bone_setup(self, setup: SpringBoneSetup) -> Self {
        self.world.insert_component(self.entity, setup);
        self.world.insert_component(self.entity, WithSpringBone);
        self
    }

    #[cfg(feature = "ml")]
    pub fn with_inference_actor(self, setup: InferenceActorSetup) -> Self {
        self.world.insert_component(self.entity, setup);
        self.world.insert_component(self.entity, WithInferenceActor);
        self
    }

    pub fn with_constrained(self) -> Self {
        self.world.insert_component(self.entity, Constrained);
        self
    }

    pub fn with_editor_display(self, icon: EntityIcon, expanded: bool) -> Self {
        self.world.insert_component(
            self.entity,
            EditorDisplay::new(icon).with_expanded(expanded),
        );
        self
    }

    pub fn build(self) -> Entity {
        self.entity
    }
}

impl World {
    pub fn entity(&mut self) -> EntityBuilder<'_> {
        EntityBuilder::new(self)
    }

    pub fn query<Q: crate::ecs::query::QueryData>(&self) -> crate::ecs::query::Query<'_, Q> {
        crate::ecs::query::Query::new(self)
    }

    pub fn query_filtered<Q: crate::ecs::query::QueryData, F: crate::ecs::query::QueryFilter>(
        &self,
    ) -> crate::ecs::query::QueryFiltered<'_, Q, F> {
        crate::ecs::query::QueryFiltered::new(self)
    }

    pub fn query_builder(&self) -> crate::ecs::query::QueryBuilder<'_, crate::ecs::query::HNil> {
        crate::ecs::query::QueryBuilder::new(self)
    }
}
