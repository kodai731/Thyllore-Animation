use anyhow::Result;
use thyllore_scene_core::SceneComponent;

use super::source::model_mesh_indices;
use crate::asset::AssetStorage;
use crate::ecs::component::{ModelLengthScale, ModelSource};
use crate::ecs::systems::{scale_loaded_model_lengths, validate_scale_factor};
use crate::ecs::world::{Entity, World};
use crate::ecs::GpuSceneContext;
use crate::hooks::scene::{
    decode_component, encode_scene_value, entities_with, SceneComponentHook, SceneComponentRole,
    SceneValue,
};

impl SceneComponent for ModelLengthScale {
    const TYPE_KEY: &'static str = "model_length_scale";
    const PERSISTED_FIELDS: &'static [&'static str] = &["factor"];
}

inventory::submit! { MODEL_LENGTH_SCALE_SCENE_COMPONENT }

const MODEL_LENGTH_SCALE_SCENE_COMPONENT: SceneComponentHook = SceneComponentHook {
    type_key: ModelLengthScale::TYPE_KEY,
    role: SceneComponentRole::Attachment,
    entities: entities_with::<ModelSource>,
    capture: capture_model_length_scale,
    apply: apply_model_length_scale,
};

fn capture_model_length_scale(world: &World, entity: Entity) -> Option<SceneValue> {
    if !world.has_component::<ModelSource>(entity) {
        return None;
    }
    let length_scale = world.get_component::<ModelLengthScale>(entity)?;

    encode_scene_value(&*length_scale).ok()
}

fn apply_model_length_scale(
    world: &mut World,
    _assets: &mut AssetStorage,
    model_entity: Entity,
    value: &SceneValue,
) -> Result<()> {
    let length_scale: ModelLengthScale = decode_component(value)?;
    validate_scale_factor(length_scale.factor)?;
    world.insert_component(model_entity, length_scale);
    Ok(())
}

/// A load brings the lengths of the file; the scale the model entity holds is baked into them again.
pub(super) unsafe fn bake_held_length_scale(
    model_entity: Entity,
    gpu: &mut GpuSceneContext,
    world: &mut World,
    assets: &mut AssetStorage,
) -> Result<()> {
    if !scale_loaded_model_lengths(world, assets, gpu.graphics, model_entity) {
        return Ok(());
    }

    for mesh_index in model_mesh_indices(world, assets, model_entity) {
        gpu.graphics.upload_mesh_vertices(
            gpu.instance,
            gpu.device,
            gpu.command_pool,
            mesh_index,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn_model_holding(world: &mut World, factor: f32) -> Entity {
        let model_entity = world.spawn();
        world.insert_component(model_entity, ModelSource::new("model.fbx"));
        world.insert_component(model_entity, ModelLengthScale { factor });
        model_entity
    }

    #[test]
    fn saved_length_scale_comes_back_on_the_model_entity_of_the_opened_scene() {
        let mut world = World::new();
        let saved_model = spawn_model_holding(&mut world, 0.01);
        let saved =
            capture_model_length_scale(&world, saved_model).expect("the model holds a scale");

        let opened_model = world.spawn();
        apply_model_length_scale(
            &mut world,
            &mut AssetStorage::default(),
            opened_model,
            &saved,
        )
        .expect("the saved factor is valid");

        assert_eq!(
            world.get_component::<ModelLengthScale>(opened_model),
            Some(&ModelLengthScale { factor: 0.01 })
        );
    }

    #[test]
    fn model_without_a_baked_scale_saves_none_and_a_factor_no_bake_can_make_is_refused() {
        let mut world = World::new();
        let unbaked_model = world.spawn();
        world.insert_component(unbaked_model, ModelSource::new("model.fbx"));
        let zero_model = spawn_model_holding(&mut world, 0.0);
        let zero = capture_model_length_scale(&world, zero_model).expect("the model holds a scale");

        let opened_model = world.spawn();
        let applied = apply_model_length_scale(
            &mut world,
            &mut AssetStorage::default(),
            opened_model,
            &zero,
        );

        assert!(capture_model_length_scale(&world, unbaked_model).is_none());
        assert!(applied.is_err());
        assert!(!world.has_component::<ModelLengthScale>(opened_model));
    }
}
