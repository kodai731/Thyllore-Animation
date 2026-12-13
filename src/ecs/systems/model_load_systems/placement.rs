use thyllore_scene_core::SceneComponent;

use crate::asset::AssetStorage;
use crate::ecs::component::ModelSource;
use crate::ecs::world::{Entity, Transform, World};
use crate::hooks::scene::{
    decode_component, encode_scene_value, entities_with, SceneComponentHook, SceneComponentRole,
    SceneValue,
};

inventory::submit! { MODEL_PLACEMENT_SCENE_COMPONENT }

/// Where a model stands in the scene: the `Transform` of its entity.
const MODEL_PLACEMENT_SCENE_COMPONENT: SceneComponentHook = SceneComponentHook {
    type_key: <Transform as SceneComponent>::TYPE_KEY,
    role: SceneComponentRole::Attachment,
    entities: entities_with::<ModelSource>,
    capture: capture_model_placement,
    apply: apply_model_placement,
};

fn capture_model_placement(world: &World, entity: Entity) -> Option<SceneValue> {
    if !world.has_component::<ModelSource>(entity) {
        return None;
    }
    let transform = world.get_component::<Transform>(entity)?;

    encode_scene_value(&*transform).ok()
}

fn apply_model_placement(
    world: &mut World,
    _assets: &mut AssetStorage,
    model_entity: Entity,
    value: &SceneValue,
) -> anyhow::Result<()> {
    let transform: Transform = decode_component(value)?;
    world.insert_component(model_entity, transform);
    Ok(())
}
