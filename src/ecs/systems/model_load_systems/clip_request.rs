use thyllore_scene_core::SceneComponent;

use crate::asset::AssetStorage;
use crate::ecs::component::{ModelClipRequest, ModelSource};
use crate::ecs::resource::ClipLibrary;
use crate::ecs::systems::find_entity_clip_id;
use crate::ecs::world::{Entity, World};
use crate::hooks::scene::{
    decode_component, encode_scene_value, entities_with, SceneComponentHook, SceneComponentRole,
    SceneValue,
};

impl SceneComponent for ModelClipRequest {
    const TYPE_KEY: &'static str = "model_clip";
    const PERSISTED_FIELDS: &'static [&'static str] = &["clip_name"];
}

inventory::submit! { MODEL_CLIP_SCENE_COMPONENT }

const MODEL_CLIP_SCENE_COMPONENT: SceneComponentHook = SceneComponentHook {
    type_key: ModelClipRequest::TYPE_KEY,
    role: SceneComponentRole::Attachment,
    entities: entities_with::<ModelSource>,
    capture: capture_model_clip_request,
    apply: apply_model_clip_request,
};

fn capture_model_clip_request(world: &World, entity: Entity) -> Option<SceneValue> {
    if !world.has_component::<ModelSource>(entity) {
        return None;
    }
    let request = find_model_clip_request(world, entity)?;

    encode_scene_value(&request).ok()
}

fn apply_model_clip_request(
    world: &mut World,
    _assets: &mut AssetStorage,
    model_entity: Entity,
    value: &SceneValue,
) -> anyhow::Result<()> {
    let request: ModelClipRequest = decode_component(value)?;
    world.insert_component(model_entity, request);
    Ok(())
}

/// The clip of its own file the model plays, or the one it still waits to play while it is not loaded.
fn find_model_clip_request(world: &World, model_entity: Entity) -> Option<ModelClipRequest> {
    let library = world.get_resource::<ClipLibrary>()?;
    let played_model_clip = find_entity_clip_id(world, model_entity)
        .filter(|clip_id| library.model_clip_owner(*clip_id) == Some(model_entity))
        .and_then(|clip_id| library.clip_name(clip_id))
        .map(|clip_name| ModelClipRequest {
            clip_name: clip_name.to_string(),
        });

    played_model_clip.or_else(|| {
        world
            .get_component::<ModelClipRequest>(model_entity)
            .cloned()
    })
}

/// A model that reads its file again starts on the model clip it was playing.
pub(super) fn request_played_model_clip(world: &mut World, model_entity: Entity) {
    if let Some(request) = find_model_clip_request(world, model_entity) {
        world.insert_component(model_entity, request);
    }
}
