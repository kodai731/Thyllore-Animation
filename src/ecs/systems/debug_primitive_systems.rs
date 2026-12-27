use serde::{Deserialize, Serialize};
use thyllore_scene_core::SceneComponent;

use crate::asset::AssetStorage;
use crate::ecs::component::{DebugPrimitiveTag, EditorDisplay, EntityIcon};
use crate::ecs::events::DebugPrimitiveKind;
use crate::ecs::world::{
    Children, Entity, GlobalTransform, MeshRef, Name, Transform, Visibility, Visible, World,
};
use crate::hooks::scene::{
    decode_component, encode_scene_value, entities_with, SceneComponentHook, SceneComponentRole,
    SceneValue,
};
use glam::Vec3;

/// Persisted form of a debug primitive: its kind and where it stands.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DebugPrimitiveRecord {
    pub kind: String,
    pub position: [f32; 3],
}

impl DebugPrimitiveRecord {
    pub fn kind(&self) -> anyhow::Result<DebugPrimitiveKind> {
        DebugPrimitiveKind::from_name(&self.kind)
            .ok_or_else(|| anyhow::anyhow!("unknown debug primitive kind {}", self.kind))
    }
}

impl SceneComponent for DebugPrimitiveRecord {
    const TYPE_KEY: &'static str = "debug_primitive";
    const PERSISTED_FIELDS: &'static [&'static str] = &["kind", "position"];
}

inventory::submit! { DEBUG_PRIMITIVE_SCENE_COMPONENT }

const DEBUG_PRIMITIVE_SCENE_COMPONENT: SceneComponentHook = SceneComponentHook {
    type_key: DebugPrimitiveRecord::TYPE_KEY,
    role: SceneComponentRole::Owner,
    entities: entities_with::<DebugPrimitiveTag>,
    capture: capture_debug_primitive,
    apply: apply_debug_primitive,
};

fn capture_debug_primitive(world: &World, entity: Entity) -> Option<SceneValue> {
    let tag = world.get_component::<DebugPrimitiveTag>(entity)?;
    let transform = world.get_component::<Transform>(entity)?;
    encode_scene_value(&DebugPrimitiveRecord {
        kind: tag.kind.name().to_string(),
        position: transform.translation.into(),
    })
    .ok()
}

/// The mesh needs the GPU, so the app attaches it later to the entities
/// `find_debug_primitives_awaiting_mesh` reports.
fn apply_debug_primitive(
    world: &mut World,
    _assets: &mut AssetStorage,
    entity: Entity,
    value: &SceneValue,
) -> anyhow::Result<()> {
    let record: DebugPrimitiveRecord = decode_component(value)?;
    attach_debug_primitive(world, entity, record.kind()?, record.position.into());
    Ok(())
}

/// Adds the entity of a debug primitive, without its mesh.
pub fn spawn_debug_primitive_entity(
    world: &mut World,
    name: &str,
    kind: DebugPrimitiveKind,
    position: Vec3,
) -> Entity {
    let entity = world.spawn();
    world.insert_component(entity, Name(name.to_string()));
    attach_debug_primitive(world, entity, kind, position);

    entity
}

fn attach_debug_primitive(
    world: &mut World,
    entity: Entity,
    kind: DebugPrimitiveKind,
    position: Vec3,
) {
    world.insert_component(entity, DebugPrimitiveTag { kind });
    world.insert_component(
        entity,
        Transform {
            translation: position,
            ..Default::default()
        },
    );
    world.insert_component(entity, GlobalTransform::new());
    world.insert_component(entity, Visible(Visibility::Shown));
    world.insert_component(
        entity,
        EditorDisplay::new(EntityIcon::Model).with_expanded(true),
    );
}

/// Every debug primitive whose tree carries no mesh yet.
pub fn find_debug_primitives_awaiting_mesh(world: &World) -> Vec<(Entity, DebugPrimitiveKind)> {
    entities_with::<DebugPrimitiveTag>(world)
        .into_iter()
        .filter(|entity| !has_mesh_in_tree(world, *entity))
        .filter_map(|entity| {
            let tag = world.get_component::<DebugPrimitiveTag>(entity)?;
            Some((entity, tag.kind))
        })
        .collect()
}

fn has_mesh_in_tree(world: &World, entity: Entity) -> bool {
    if world.has_component::<MeshRef>(entity) {
        return true;
    }
    world
        .get_component::<Children>(entity)
        .map(|children| children.0.clone())
        .unwrap_or_default()
        .into_iter()
        .any(|child| has_mesh_in_tree(world, child))
}
