use std::path::Path;

use thyllore_avatar_core::expression::ExpressionLibrary;
use thyllore_avatar_core::expression::{apply_preset, capture_preset};
use thyllore_avatar_core::expression::{expression_library_path, load_library, save_library};
use thyllore_avatar_core::vrchat::gesture_template_library;

use crate::asset::AssetStorage;
use crate::ecs::component::{ModelExpressionLibrary, MorphWeights};
use crate::ecs::systems::find_model_path;
use crate::ecs::systems::model_load_systems::{
    find_active_model_component, find_active_model_entity, find_model_entity_holding,
    loaded_model_entities, model_sidecar_base,
};
use crate::ecs::systems::morph_weight_systems::{
    for_each_morph_sibling, set_morph_channel_weights, shown_morph_weights,
};
use crate::ecs::systems::without_history;
use crate::ecs::world::{Entity, World};
use thyllore_model_core::MeshMorph;
use thyllore_vulkan_core::resource::GraphicsResources;

/// Gives every loaded model that has none yet the expression library saved beside its file.
pub fn sync_expression_library(world: &mut World) {
    let unsynced_models: Vec<Entity> = loaded_model_entities(world)
        .into_iter()
        .filter(|entity| !world.has_component::<ModelExpressionLibrary>(*entity))
        .collect();

    without_history(world, |world| {
        for model_entity in unsynced_models {
            let library =
                load_expression_library_or_templates(&model_sidecar_base(world, model_entity));
            world.insert_component(model_entity, ModelExpressionLibrary { library });
        }
    });
}

fn find_active_expression_library_mut(world: &mut World) -> Option<&mut ExpressionLibrary> {
    let model_entity = find_active_model_entity(world)?;

    world
        .get_component_mut::<ModelExpressionLibrary>(model_entity)
        .map(|model_library| &mut model_library.library)
}

fn find_expression_library_of(world: &World, entity: Entity) -> Option<&ExpressionLibrary> {
    let model_entity = find_model_entity_holding(world, entity)?;

    world
        .get_component::<ModelExpressionLibrary>(model_entity)
        .map(|model_library| &model_library.library)
}

fn load_expression_library_or_templates(model_path: &Path) -> ExpressionLibrary {
    let library_path = expression_library_path(model_path);
    if !library_path.exists() {
        return gesture_template_library();
    }

    match load_library(&library_path) {
        Ok(library) => library,
        Err(error) => {
            log_warn!(
                "Failed to load expression library {}: {}",
                library_path.display(),
                error
            );
            gesture_template_library()
        }
    }
}

pub fn apply_expression_preset(
    world: &mut World,
    entity: Entity,
    preset_index: usize,
    morph: &MeshMorph,
) {
    let Some(application) = find_expression_library_of(world, entity).and_then(|library| {
        library
            .presets
            .get(preset_index)
            .map(|preset| apply_preset(preset, &morph.channel_names(), &morph.default_weights()))
    }) else {
        return;
    };

    if !application.unknown_channels.is_empty() {
        log_warn!(
            "Expression preset {} has unknown channels: {}",
            preset_index,
            application.unknown_channels.join(", ")
        );
    }

    let Some(channel_count) = world
        .get_component::<MorphWeights>(entity)
        .map(|authored| authored.weights.len())
    else {
        return;
    };
    if channel_count != application.weights.len() {
        log_warn!(
            "Cannot apply expression preset {}: {} weights for {} channels",
            preset_index,
            channel_count,
            application.weights.len()
        );
        return;
    }
    let preset_weights: Vec<(usize, f32)> = application.weights.into_iter().enumerate().collect();
    set_morph_channel_weights(world, entity, &preset_weights);
}

pub fn capture_expression_preset(
    world: &mut World,
    entity: Entity,
    name: &str,
    channel_names: &[String],
) {
    let Some(weights) = shown_morph_weights(world, entity) else {
        return;
    };
    if weights.len() != channel_names.len() {
        log_warn!(
            "Cannot capture expression preset {}: {} weights for {} channels",
            name,
            weights.len(),
            channel_names.len()
        );
        return;
    }

    let preset = capture_preset(name, channel_names, &weights);
    let Some(library) = find_model_entity_holding(world, entity)
        .and_then(|model_entity| world.get_component_mut::<ModelExpressionLibrary>(model_entity))
        .map(|model_library| &mut model_library.library)
    else {
        return;
    };
    let presets = &mut library.presets;
    match presets
        .iter_mut()
        .find(|existing| existing.name == preset.name)
    {
        Some(existing) => *existing = preset,
        None => presets.push(preset),
    }
}

pub fn remove_expression_preset(world: &mut World, preset_index: usize) {
    let Some(library) = find_active_expression_library_mut(world) else {
        return;
    };
    if preset_index >= library.presets.len() {
        log_warn!(
            "Cannot remove expression preset {}: out of range",
            preset_index
        );
        return;
    }
    let removed = library.presets.remove(preset_index);
    log!("Removed expression preset {}", removed.name);
}

pub fn save_expression_library(world: &World) {
    let Some(model_path) = find_model_path(world) else {
        log_warn!("Cannot save expression library: no model loaded");
        return;
    };
    let Some(state) = find_active_model_component::<ModelExpressionLibrary>(world) else {
        return;
    };

    let library_path = expression_library_path(Path::new(&model_path));
    match save_library(&library_path, &state.library) {
        Ok(()) => log!("Saved expression library to {}", library_path.display()),
        Err(error) => log_warn!(
            "Failed to save expression library {}: {}",
            library_path.display(),
            error
        ),
    }
}

pub fn apply_expression_preset_on_siblings(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    entity: Entity,
    preset_index: usize,
) {
    for_each_morph_sibling(world, assets, graphics, entity, |world, sibling, morph| {
        apply_expression_preset(world, sibling, preset_index, morph);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resource::EntitySelection;
    use crate::ecs::systems::model_load_systems::spawn_loaded_model_for_test;

    fn spawn_model_with_morph_mesh(world: &mut World, model_file: &str) -> (Entity, Entity) {
        let model_entity = spawn_loaded_model_for_test(world, model_file);
        world.insert_component(model_entity, ModelExpressionLibrary::default());
        let morph_mesh = world
            .entity()
            .with_name("face")
            .with_parent(model_entity)
            .build();
        world.insert_component(
            morph_mesh,
            MorphWeights {
                weights: vec![1.0],
                clip_override: None,
            },
        );

        (model_entity, morph_mesh)
    }

    fn preset_names(world: &World, model_entity: Entity) -> Vec<String> {
        world
            .get_component::<ModelExpressionLibrary>(model_entity)
            .map(|model_library| &model_library.library.presets)
            .into_iter()
            .flatten()
            .map(|preset| preset.name.clone())
            .collect()
    }

    #[test]
    fn a_captured_preset_goes_to_the_model_the_mesh_belongs_to() {
        let mut world = World::new();
        let (first_model, _) = spawn_model_with_morph_mesh(&mut world, "first.fbx");
        let (second_model, second_mesh) = spawn_model_with_morph_mesh(&mut world, "second.fbx");
        world.insert_resource(EntitySelection {
            selected_entity: Some(first_model),
            ..Default::default()
        });

        capture_expression_preset(&mut world, second_mesh, "smile", &["Smile".to_string()]);

        assert!(preset_names(&world, first_model).is_empty());
        assert_eq!(preset_names(&world, second_model), ["smile"]);
    }
}
