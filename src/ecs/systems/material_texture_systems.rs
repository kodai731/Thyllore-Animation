use std::path::{Path, PathBuf};

use thyllore_avatar_core::material::MaterialTextureRemap;
use thyllore_avatar_core::material::{
    load_material_texture_remap, make_model_relative_path, material_texture_remap_path,
    save_material_texture_remap,
};

use crate::asset::AssetStorage;
use crate::ecs::component::{
    FailedMaterialTextureSave, MaterialTextureSaveState, MaterialTextureSlot, MaterialTextureState,
    SavedMaterialTextures,
};
use crate::ecs::systems::model_load_systems::{
    find_active_model_entity, loaded_model_entities, model_mesh_indices, model_sidecar_base,
    request_model_reload,
};
use crate::ecs::systems::without_history;
use crate::ecs::world::{Entity, World};
use thyllore_vulkan_core::resource::GraphicsResources;

pub fn load_model_texture_remap(model_path: &str) -> MaterialTextureRemap {
    if Path::new(model_path).file_stem().is_none() {
        return MaterialTextureRemap::default();
    }
    let remap_path = material_texture_remap_path(Path::new(model_path));
    if !remap_path.exists() {
        return MaterialTextureRemap::default();
    }

    load_material_texture_remap(&remap_path).unwrap_or_else(|error| {
        log_warn!(
            "Failed to load material textures {}: {}",
            remap_path.display(),
            error
        );
        MaterialTextureRemap::default()
    })
}

/// Gives every loaded model that has none yet the texture remap saved beside its file.
pub fn sync_material_textures(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
) {
    let unsynced_models: Vec<Entity> = loaded_model_entities(world)
        .into_iter()
        .filter(|entity| !world.has_component::<MaterialTextureState>(*entity))
        .collect();

    without_history(world, |world| {
        for model_entity in unsynced_models {
            read_model_material_textures(world, assets, graphics, model_entity);
        }
    });
}

fn read_model_material_textures(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    model_entity: Entity,
) {
    let model_path = model_sidecar_base(world, model_entity);
    let remap = load_model_texture_remap(&model_path.to_string_lossy());
    let mesh_indices = model_mesh_indices(world, assets, model_entity);
    let slots: Vec<MaterialTextureSlot> = collect_material_names(graphics, &mesh_indices)
        .into_iter()
        .map(|material| MaterialTextureSlot {
            texture: remap.textures.get(&material).cloned(),
            material,
        })
        .collect();

    world.insert_component(
        model_entity,
        SavedMaterialTextures {
            slots: slots.clone(),
            failed_save: None,
        },
    );
    world.insert_component(model_entity, MaterialTextureState { slots });
}

/// Whether the textures of the model the editor works on are as its remap file holds them.
pub fn find_active_material_save_state(world: &World) -> MaterialTextureSaveState {
    let Some(model_entity) = find_active_model_entity(world) else {
        return MaterialTextureSaveState::Saved;
    };
    let edited = world.get_component::<MaterialTextureState>(model_entity);
    let saved = world.get_component::<SavedMaterialTextures>(model_entity);

    match (edited, saved) {
        (Some(edited), Some(saved)) => saved.save_state(edited),
        (Some(_), None) | (None, Some(_)) | (None, None) => MaterialTextureSaveState::Saved,
    }
}

fn collect_material_names(graphics: &GraphicsResources, mesh_indices: &[usize]) -> Vec<String> {
    let mut material_names: Vec<String> = Vec::new();
    for mesh_index in mesh_indices {
        let material = graphics
            .mesh_material_ids
            .get(*mesh_index)
            .and_then(|material_id| graphics.materials.get(*material_id));
        let Some(material) = material else {
            continue;
        };
        if !material_names.contains(&material.name) {
            material_names.push(material.name.clone());
        }
    }
    material_names
}

/// The texture remap of the model the editor works on, with the file its paths are relative to.
fn find_active_material_textures(
    world: &mut World,
) -> Option<(PathBuf, &mut MaterialTextureState)> {
    let model_entity = find_active_model_entity(world)?;
    let model_path = model_sidecar_base(world, model_entity);
    let state = world.get_component_mut::<MaterialTextureState>(model_entity)?;

    Some((model_path, state))
}

pub fn set_material_texture(world: &mut World, material: &str, texture_file: Option<&Path>) {
    let Some((model_path, state)) = find_active_material_textures(world) else {
        msg_error!("Cannot assign texture: no model is being edited");
        return;
    };

    let texture = match texture_file {
        Some(texture_file) => match make_model_relative_path(texture_file, &model_path) {
            Ok(relative_path) => Some(relative_path),
            Err(error) => {
                msg_error!(
                    "Cannot assign texture {} to material {}: {}",
                    texture_file.display(),
                    material,
                    error
                );
                return;
            }
        },
        None => None,
    };

    let Some(slot) = state
        .slots
        .iter_mut()
        .find(|slot| slot.material == material)
    else {
        msg_error!("Cannot assign texture: no material named {}", material);
        return;
    };
    if slot.texture == texture {
        return;
    }
    slot.texture = texture;
}

pub fn save_material_textures(world: &mut World) {
    let Some(model_entity) = find_active_model_entity(world) else {
        msg_warn!("Cannot save material textures: no model loaded");
        return;
    };
    let slots = world
        .get_component::<MaterialTextureState>(model_entity)
        .map(|state| state.slots.clone())
        .unwrap_or_default();
    let slots_in_file = world
        .get_component::<SavedMaterialTextures>(model_entity)
        .map(|saved| saved.slots.clone())
        .unwrap_or_default();

    let remap_path = material_texture_remap_path(&model_sidecar_base(world, model_entity));
    let saved = match save_material_texture_remap(&remap_path, &build_texture_remap(&slots)) {
        Ok(()) => {
            msg_info!("Saved material textures to {}", remap_path.display());
            SavedMaterialTextures {
                slots,
                failed_save: None,
            }
        }
        Err(error) => {
            let reason = format!("Cannot write {}: {}", remap_path.display(), error);
            msg_error!("{}", reason);
            SavedMaterialTextures {
                slots: slots_in_file,
                failed_save: Some(FailedMaterialTextureSave { slots, reason }),
            }
        }
    };
    let is_written = saved.failed_save.is_none();

    world.insert_component(model_entity, saved);
    if is_written {
        request_model_reload(world, model_entity);
    }
}

fn build_texture_remap(slots: &[MaterialTextureSlot]) -> MaterialTextureRemap {
    MaterialTextureRemap {
        textures: slots
            .iter()
            .filter_map(|slot| {
                slot.texture
                    .as_ref()
                    .map(|texture| (slot.material.clone(), texture.clone()))
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::systems::model_load_systems::{
        find_active_model_component, spawn_loaded_model_for_test,
    };

    fn world_with_model_at(model_file: &str, slots: Vec<MaterialTextureSlot>) -> World {
        let mut world = World::new();
        let model_entity = spawn_loaded_model_for_test(&mut world, model_file);
        world.insert_component(
            model_entity,
            SavedMaterialTextures {
                slots: slots.clone(),
                failed_save: None,
            },
        );
        world.insert_component(model_entity, MaterialTextureState { slots });
        world
    }

    fn make_world(slots: Vec<MaterialTextureSlot>) -> World {
        world_with_model_at("/models/avatar/FBX/avatar.fbx", slots)
    }

    fn edited_textures(world: &World) -> &MaterialTextureState {
        find_active_model_component::<MaterialTextureState>(world).expect("material textures")
    }

    fn make_slot(material: &str, texture: Option<&str>) -> MaterialTextureSlot {
        MaterialTextureSlot {
            material: material.to_string(),
            texture: texture.map(str::to_string),
        }
    }

    #[test]
    fn test_set_material_texture_stores_model_relative_path() {
        let mut world = make_world(vec![make_slot("skin", None)]);

        set_material_texture(
            &mut world,
            "skin",
            Some(Path::new("/models/avatar/Textures/skin.png")),
        );

        let state = edited_textures(&world);
        assert_eq!(
            state.slots,
            vec![make_slot("skin", Some("../Textures/skin.png"))]
        );
        assert_eq!(
            find_active_material_save_state(&world),
            MaterialTextureSaveState::Edited
        );
    }

    #[test]
    fn a_texture_assigned_in_an_edit_scope_is_undone_and_counts_as_saved_again() {
        use crate::asset::AssetStorage;
        use crate::ecs::resource::{EditHistory, HistoryCommand, HistoryQueue, UiToast};
        use crate::ecs::systems::edit_history_systems::test_support::apply_history;
        use crate::ecs::systems::run_edit_scope;

        let mut world = make_world(vec![make_slot("skin", None)]);
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(HistoryQueue::default());
        world.insert_resource(UiToast::default());
        let state_before = edited_textures(&world).clone();

        run_edit_scope(&mut world, "assign", |world| {
            set_material_texture(
                world,
                "skin",
                Some(Path::new("/models/avatar/Textures/skin.png")),
            )
        });
        let state_after = edited_textures(&world).clone();
        apply_history(
            &mut world,
            &mut AssetStorage::default(),
            HistoryCommand::Undo,
        );
        let state_after_undo = edited_textures(&world).clone();
        apply_history(
            &mut world,
            &mut AssetStorage::default(),
            HistoryCommand::Redo,
        );

        assert_ne!(state_after, state_before);
        assert_eq!(state_after_undo, state_before);
        assert_eq!(*edited_textures(&world), state_after);
    }

    #[test]
    fn undoing_an_assignment_the_file_already_holds_leaves_unsaved_changes() {
        use crate::asset::AssetStorage;
        use crate::ecs::resource::{EditHistory, HistoryCommand, HistoryQueue, UiToast};
        use crate::ecs::systems::edit_history_systems::test_support::apply_history;
        use crate::ecs::systems::run_edit_scope;

        let mut world = make_world(vec![make_slot("skin", None)]);
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(HistoryQueue::default());
        world.insert_resource(UiToast::default());
        run_edit_scope(&mut world, "assign", |world| {
            set_material_texture(
                world,
                "skin",
                Some(Path::new("/models/avatar/Textures/skin.png")),
            )
        });
        let model_entity = find_active_model_entity(&world).expect("model");
        let slots_written_to_file = edited_textures(&world).slots.clone();
        world.insert_component(
            model_entity,
            SavedMaterialTextures {
                slots: slots_written_to_file,
                failed_save: None,
            },
        );
        let save_state_after_save = find_active_material_save_state(&world);

        apply_history(
            &mut world,
            &mut AssetStorage::default(),
            HistoryCommand::Undo,
        );

        assert_eq!(save_state_after_save, MaterialTextureSaveState::Saved);
        assert_eq!(
            find_active_material_save_state(&world),
            MaterialTextureSaveState::Edited
        );
    }

    #[test]
    fn test_clearing_an_empty_slot_is_not_an_edit() {
        let mut world = make_world(vec![make_slot("skin", None)]);

        set_material_texture(&mut world, "skin", None);

        assert_eq!(
            find_active_material_save_state(&world),
            MaterialTextureSaveState::Saved
        );
    }

    #[test]
    fn test_unknown_material_is_ignored() {
        let mut world = make_world(vec![make_slot("skin", None)]);

        set_material_texture(
            &mut world,
            "hair",
            Some(Path::new("/models/avatar/hair.png")),
        );

        let state = edited_textures(&world);
        assert_eq!(state.slots, vec![make_slot("skin", None)]);
        assert_eq!(
            find_active_material_save_state(&world),
            MaterialTextureSaveState::Saved
        );
    }

    #[test]
    fn test_save_failure_is_kept_in_state_without_reload() {
        let mut world = world_with_model_at(
            "/missing_material_texture_dir/avatar.fbx",
            vec![make_slot("skin", Some("skin.png"))],
        );

        save_material_textures(&mut world);

        assert!(world
            .iter_components::<crate::ecs::component::ModelLoadMark>()
            .next()
            .is_none());
        assert!(matches!(
            find_active_material_save_state(&world),
            MaterialTextureSaveState::SaveFailed { .. }
        ));
    }

    #[test]
    fn test_save_failure_is_shown_only_for_the_slots_it_tried_to_write() {
        let mut world = world_with_model_at(
            "/missing_material_texture_dir/avatar.fbx",
            vec![make_slot("skin", None)],
        );
        set_material_texture(
            &mut world,
            "skin",
            Some(Path::new("/missing_material_texture_dir/skin.png")),
        );
        save_material_textures(&mut world);
        let save_state_after_failure = find_active_material_save_state(&world);

        set_material_texture(
            &mut world,
            "skin",
            Some(Path::new("/missing_material_texture_dir/other.png")),
        );
        let save_state_after_edit = find_active_material_save_state(&world);
        set_material_texture(&mut world, "skin", None);

        assert!(matches!(
            save_state_after_failure,
            MaterialTextureSaveState::SaveFailed { .. }
        ));
        assert_eq!(save_state_after_edit, MaterialTextureSaveState::Edited);
        assert_eq!(
            find_active_material_save_state(&world),
            MaterialTextureSaveState::Saved
        );
    }

    #[test]
    fn test_remap_keeps_assigned_slots_only() {
        let remap = build_texture_remap(&[
            make_slot("skin", Some("../Textures/skin.png")),
            make_slot("hair", None),
        ]);

        assert_eq!(remap.textures.len(), 1);
        assert_eq!(
            remap.textures.get("skin").map(String::as_str),
            Some("../Textures/skin.png")
        );
    }
}
