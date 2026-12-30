use std::path::{Path, PathBuf};

use anyhow::Result;

use super::entities::{find_entity_name, model_display_name, GENERATED_MODEL_NAME};
use crate::asset::{AssetStorage, MeshAsset};
use crate::ecs::component::{GeneratedGlb, ImportedModel, ModelLoadMark, ModelSource};
use crate::ecs::resource::{EntitySelection, SceneLoadCommand, SceneLoadQueue, SceneState};
use crate::ecs::storage::Component;
use crate::ecs::systems::without_history;
use crate::ecs::world::{Children, Entity, MeshRef, Parent, World};
use crate::hooks::scene::{entities_with, spawn_scene_owner};
use thyllore_vulkan_core::resource::NodeData;

/// Adds the entity of a model file to the scene; its meshes are loaded by the next dispatch, and the
/// load that succeeds records the addition.
pub fn spawn_model_source(world: &mut World, model_file: &str) -> Entity {
    let source_path = express_for_scene(world, Path::new(model_file));

    without_history(world, |world| {
        let model_entity = spawn_scene_owner(
            world,
            &model_display_name(model_file, "model"),
            ModelSource::new(&source_path.to_string_lossy()),
        );
        world.insert_component(model_entity, ModelLoadMark::Added);

        model_entity
    })
}

/// Whether the load serves a model the user just added or one the scene already holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ModelLoadOrigin {
    Added,
    InScene,
}

/// Has the next dispatch read the entity's file again; a generated model has no file and stays as it is.
pub fn request_model_reload(world: &mut World, model_entity: Entity) {
    if world.get_component::<ModelSource>(model_entity).is_none() {
        return;
    }
    world.insert_component(model_entity, ModelLoadMark::ReloadRequested);
}

/// The loader answers the request it is about to serve, whatever the outcome.
pub(super) fn begin_model_load(world: &mut World, model_entity: Entity) -> ModelLoadOrigin {
    let served_mark = world.get_component::<ModelLoadMark>(model_entity).copied();
    world.remove_component::<ModelLoadMark>(model_entity);

    match served_mark {
        Some(ModelLoadMark::Added) => ModelLoadOrigin::Added,
        Some(ModelLoadMark::ReloadRequested) | Some(ModelLoadMark::Failed) | None => {
            ModelLoadOrigin::InScene
        }
    }
}

/// A model the user added leaves when its file does not load; a model the scene names keeps its entity.
pub(super) fn fail_model_load(
    world: &mut World,
    model_entity: Entity,
    load_origin: ModelLoadOrigin,
) {
    if world.get_component::<Children>(model_entity).is_some() {
        return;
    }

    match load_origin {
        ModelLoadOrigin::Added => world.despawn(model_entity),
        ModelLoadOrigin::InScene => world.insert_component(model_entity, ModelLoadMark::Failed),
    }
}

/// The file a model entity loads: its path is relative to the scene's assets directory or absolute.
pub(super) fn resolve_model_file(world: &World, model_entity: Entity) -> Option<PathBuf> {
    let source = world.get_component::<ModelSource>(model_entity)?;
    let assets_dir = find_scene_assets_dir(world);

    Some(assets_dir.join(&source.path))
}

fn find_scene_assets_dir(world: &World) -> PathBuf {
    world
        .get_resource::<SceneState>()
        .map(|scene_state| scene_state.assets_dir())
        .unwrap_or_else(|| SceneState::new().assets_dir())
}

/// Every model whose meshes are in the scene: the file models that finished loading, then the generated ones.
pub fn loaded_model_entities(world: &World) -> Vec<Entity> {
    entities_with::<ModelSource>(world)
        .into_iter()
        .filter(|entity| world.get_component::<Children>(*entity).is_some())
        .chain(entities_with::<GeneratedGlb>(world))
        .collect()
}

/// The model the editor works on: the one the active selection belongs to, otherwise the only model.
pub fn find_active_model_entity(world: &World) -> Option<Entity> {
    let models = loaded_model_entities(world);
    let selected_model = world
        .get_resource::<EntitySelection>()
        .and_then(|hierarchy| hierarchy.selected_entity)
        .and_then(|selected| find_model_holding(world, &models, selected));

    selected_model.or(match models.as_slice() {
        [only_model] => Some(*only_model),
        _ => None,
    })
}

pub fn find_model_entity_holding(world: &World, entity: Entity) -> Option<Entity> {
    find_model_holding(world, &loaded_model_entities(world), entity)
}

fn find_model_holding(world: &World, models: &[Entity], entity: Entity) -> Option<Entity> {
    let mut ancestor = Some(entity);
    while let Some(current) = ancestor {
        if models.contains(&current) {
            return Some(current);
        }
        ancestor = world
            .get_component::<Parent>(current)
            .map(|parent| parent.0);
    }
    None
}

/// The path a model's sidecar files sit beside; a generated model uses its name.
pub fn model_sidecar_base(world: &World, model_entity: Entity) -> PathBuf {
    resolve_model_file(world, model_entity).unwrap_or_else(|| PathBuf::from(GENERATED_MODEL_NAME))
}

/// The mesh assets of the meshes a model entity holds, in child order.
pub fn model_mesh_assets<'a>(
    world: &World,
    assets: &'a AssetStorage,
    model_entity: Entity,
) -> Vec<&'a MeshAsset> {
    let Some(children) = world.get_component::<Children>(model_entity) else {
        return Vec::new();
    };

    children
        .0
        .iter()
        .filter_map(|child| world.get_component::<MeshRef>(*child))
        .filter_map(|mesh_ref| assets.get_mesh(mesh_ref.mesh_asset_id))
        .collect()
}

/// The slots in the graphics mesh list of the meshes a model entity holds, in child order.
pub fn model_mesh_indices(
    world: &World,
    assets: &AssetStorage,
    model_entity: Entity,
) -> Vec<usize> {
    model_mesh_assets(world, assets, model_entity)
        .into_iter()
        .map(|mesh_asset| mesh_asset.graphics_mesh_index)
        .collect()
}

/// The active model, when it carries the component.
pub fn find_active_model_with<C: Component>(world: &World) -> Option<Entity> {
    find_active_model_entity(world).filter(|entity| world.has_component::<C>(*entity))
}

/// A component the loader attached to the active model.
pub fn find_active_model_component<C: Component>(world: &World) -> Option<&C> {
    world.get_component::<C>(find_active_model_entity(world)?)
}

/// A component of the active model, to edit.
pub fn find_active_model_component_mut<C: Component>(world: &mut World) -> Option<&mut C> {
    let model_entity = find_active_model_entity(world)?;

    world.get_component_mut::<C>(model_entity)
}

/// The node hierarchy of the active model's file; empty without an active model.
pub fn find_active_model_nodes(world: &World) -> &[NodeData] {
    find_active_model_component::<ImportedModel>(world)
        .map(|imported| imported.nodes.as_slice())
        .unwrap_or_default()
}

/// The path the active model's sidecar files sit beside; a generated model uses its name.
pub fn find_active_model_file(world: &World) -> Option<PathBuf> {
    Some(model_sidecar_base(world, find_active_model_entity(world)?))
}

pub fn has_model_glb(world: &World, model_entity: Entity) -> bool {
    world.get_component::<ModelSource>(model_entity).is_some()
        || world.get_component::<GeneratedGlb>(model_entity).is_some()
}

/// The glTF bytes of the active model: a generated GLB or a `.gltf` / `.glb` file that can be read.
pub fn read_active_gltf_model(world: &World) -> Option<Vec<u8>> {
    let model_entity = find_active_model_entity(world)?;
    if !is_gltf_model(world, model_entity) {
        return None;
    }

    read_model_glb(world, model_entity)?.ok()
}

pub fn is_active_model_gltf(world: &World) -> bool {
    find_active_model_entity(world).is_some_and(|model_entity| is_gltf_model(world, model_entity))
}

fn is_gltf_model(world: &World, model_entity: Entity) -> bool {
    if world.has_component::<GeneratedGlb>(model_entity) {
        return true;
    }

    world
        .get_component::<ModelSource>(model_entity)
        .is_some_and(|source| is_gltf_file(&source.path))
}

pub(super) fn is_gltf_file(model_file: &str) -> bool {
    let lowercase_file = model_file.to_lowercase();
    lowercase_file.ends_with(".gltf") || lowercase_file.ends_with(".glb")
}

/// `None` when the entity is not a model.
pub fn read_model_glb(world: &World, model_entity: Entity) -> Option<Result<Vec<u8>>> {
    if let Some(generated) = world.get_component::<GeneratedGlb>(model_entity) {
        return Some(Ok(generated.bytes.clone()));
    }

    let model_file = resolve_model_file(world, model_entity)?;
    Some(std::fs::read(model_file).map_err(Into::into))
}

/// Relative to the scene's assets tree when the file lies inside it, absolute otherwise.
fn express_for_scene(world: &World, model_file: &Path) -> PathBuf {
    let scene_state = world.get_resource::<SceneState>();
    let assets_tree = match scene_state.as_deref() {
        Some(scene_state) => scene_state.assets_tree(),
        None => SceneState::new().assets_tree(),
    };

    match assets_tree {
        Some(assets_dir) => express_relative_to_assets(model_file, &assets_dir),
        None => locate_file_from_root(model_file),
    }
}

fn locate_file_from_root(model_file: &Path) -> PathBuf {
    model_file
        .canonicalize()
        .or_else(|_| std::path::absolute(model_file))
        .unwrap_or_else(|_| model_file.to_path_buf())
}

fn express_relative_to_assets(model_file: &Path, assets_dir: &Path) -> PathBuf {
    let named = locate_by_name(model_file, assets_dir);
    let linked = locate_through_links(model_file, assets_dir);

    let relative_file = [&named, &linked]
        .into_iter()
        .flatten()
        .find_map(|(file, dir)| file.strip_prefix(dir).ok());
    if let Some(relative_file) = relative_file {
        return relative_file.to_path_buf();
    }

    match linked.or(named) {
        Some((located_file, _)) => located_file,
        None => model_file.to_path_buf(),
    }
}

/// Both paths from the filesystem root as they are named, so a link inside the assets tree stays inside it.
fn locate_by_name(model_file: &Path, assets_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let file = std::path::absolute(model_file).ok()?;
    let dir = std::path::absolute(assets_dir).ok()?;

    Some((file, dir))
}

/// Both paths from the filesystem root with every link followed; `None` when either does not exist.
fn locate_through_links(model_file: &Path, assets_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let file = model_file.canonicalize().ok()?;
    let dir = assets_dir.canonicalize().ok()?;

    Some((file, dir))
}

fn find_pending_model_entities(world: &World) -> Vec<Entity> {
    entities_with::<ModelSource>(world)
        .into_iter()
        .filter(|entity| is_model_load_wanted(world, *entity))
        .collect()
}

fn is_model_load_wanted(world: &World, model_entity: Entity) -> bool {
    match world.get_component::<ModelLoadMark>(model_entity).copied() {
        Some(ModelLoadMark::Added) | Some(ModelLoadMark::ReloadRequested) => true,
        Some(ModelLoadMark::Failed) => false,
        None => world.get_component::<Children>(model_entity).is_none(),
    }
}

/// True while a model entity still waits for its meshes, so work that needs the model can wait too.
pub fn is_model_load_pending(world: &World) -> bool {
    !find_pending_model_entities(world).is_empty()
}

/// A request is served only while its model still waits: one loaded or removed since it was queued is skipped.
pub fn confirm_model_load_request(world: &World, model_entity: Entity) -> bool {
    let is_waiting = world.has_component::<ModelSource>(model_entity)
        && is_model_load_wanted(world, model_entity);
    if !is_waiting {
        log!(
            "Model load request for '{}' skipped: the model no longer waits for a load",
            find_entity_name(world, model_entity)
        );
    }

    is_waiting
}

fn request_pending_model_loads(world: &mut World, _: &mut AssetStorage) {
    let pending_entities = find_pending_model_entities(world);

    let mut scene_loads = world.resource_mut::<SceneLoadQueue>();
    for entity in pending_entities {
        scene_loads.push(SceneLoadCommand::LoadModel { entity });
    }
}

crate::dispatch_prep_hook!("model_load", request_pending_model_loads);

#[cfg(test)]
pub(crate) fn spawn_loaded_model_for_test(world: &mut World, model_file: &str) -> Entity {
    let model_entity = spawn_scene_owner(world, "model", ModelSource::new(model_file));
    world
        .entity()
        .with_name("mesh")
        .with_parent(model_entity)
        .build();
    model_entity
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::world_with_scene_hooks;

    fn world_with_load_queue() -> World {
        let mut world = world_with_scene_hooks();
        world.insert_resource(SceneState::new());
        world.insert_resource(SceneLoadQueue::default());
        world
    }

    fn queued_load_entities(world: &World) -> Vec<Entity> {
        world
            .resource_mut::<SceneLoadQueue>()
            .take()
            .into_iter()
            .filter_map(|command| match command {
                SceneLoadCommand::LoadModel { entity } => Some(entity),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn model_source_without_mesh_children_requests_a_load() {
        let mut world = world_with_load_queue();
        let mut assets = AssetStorage::new();
        let model_entity = spawn_model_source(&mut world, "models/avatar/avatar.fbx");

        request_pending_model_loads(&mut world, &mut assets);

        assert_eq!(queued_load_entities(&world), vec![model_entity]);
    }

    #[test]
    fn every_model_that_waits_is_requested_in_one_dispatch() {
        let mut world = world_with_load_queue();
        let mut assets = AssetStorage::new();
        let scene_model = spawn_scene_owner(
            &mut world,
            "model",
            ModelSource::new("models/avatar/avatar.fbx"),
        );
        let added_entity = spawn_model_source(&mut world, "models/avatar/added.fbx");
        let loaded_entity = spawn_loaded_model_for_test(&mut world, "models/avatar/loaded.fbx");
        let reloading_entity = spawn_loaded_model_for_test(&mut world, "models/avatar/reload.fbx");
        request_model_reload(&mut world, reloading_entity);

        request_pending_model_loads(&mut world, &mut assets);

        let requested = queued_load_entities(&world);
        assert_eq!(requested, vec![scene_model, added_entity, reloading_entity]);
        assert!(requested
            .iter()
            .all(|entity| confirm_model_load_request(&world, *entity)));
        assert!(!confirm_model_load_request(&world, loaded_entity));
    }

    #[test]
    fn request_for_a_model_that_left_the_scene_is_not_served() {
        let mut world = world_with_load_queue();
        let removed_entity = spawn_model_source(&mut world, "models/avatar/added.fbx");

        world.despawn(removed_entity);

        assert!(!confirm_model_load_request(&world, removed_entity));
    }

    #[test]
    fn request_for_a_model_that_already_loaded_is_no_longer_chosen() {
        let mut world = world_with_load_queue();
        let model_entity = spawn_loaded_model_for_test(&mut world, "models/avatar/avatar.fbx");

        assert!(!confirm_model_load_request(&world, model_entity));
    }

    #[test]
    fn reload_request_makes_a_loaded_model_pending_again() {
        let mut world = world_with_load_queue();
        let mut assets = AssetStorage::new();
        let model_entity = spawn_loaded_model_for_test(&mut world, "models/avatar/avatar.fbx");

        request_model_reload(&mut world, model_entity);
        request_pending_model_loads(&mut world, &mut assets);

        assert_eq!(queued_load_entities(&world), vec![model_entity]);
        assert_eq!(entities_with::<ModelSource>(&world), vec![model_entity]);
    }

    #[test]
    fn reload_request_keeps_the_meshes_until_the_file_is_read() {
        let mut world = world_with_load_queue();
        let model_entity = spawn_loaded_model_for_test(&mut world, "models/avatar/avatar.fbx");

        request_model_reload(&mut world, model_entity);

        assert_eq!(find_active_model_entity(&world), Some(model_entity));
    }

    #[test]
    fn failed_reload_leaves_the_loaded_model_as_it_was() {
        let mut world = world_with_load_queue();
        let mut assets = AssetStorage::new();
        let model_entity = spawn_loaded_model_for_test(&mut world, "models/avatar/avatar.fbx");
        request_model_reload(&mut world, model_entity);

        let load_origin = begin_model_load(&mut world, model_entity);
        fail_model_load(&mut world, model_entity, load_origin);
        request_pending_model_loads(&mut world, &mut assets);

        assert!(queued_load_entities(&world).is_empty());
        assert_eq!(find_active_model_entity(&world), Some(model_entity));
    }

    #[test]
    fn failed_load_keeps_the_model_entity_of_a_scene_file_without_requesting_it_again() {
        let mut world = world_with_load_queue();
        let mut assets = AssetStorage::new();
        let model_entity = spawn_scene_owner(
            &mut world,
            "model",
            ModelSource::new("models/avatar/missing.fbx"),
        );

        let load_origin = begin_model_load(&mut world, model_entity);
        fail_model_load(&mut world, model_entity, load_origin);
        request_pending_model_loads(&mut world, &mut assets);

        assert!(queued_load_entities(&world).is_empty());
        assert_eq!(entities_with::<ModelSource>(&world), vec![model_entity]);
        assert_eq!(find_active_model_entity(&world), None);
    }

    #[test]
    fn failed_load_removes_the_model_entity_the_user_added() {
        let mut world = world_with_load_queue();
        let added_entity = spawn_model_source(&mut world, "models/avatar/missing.fbx");

        let load_origin = begin_model_load(&mut world, added_entity);
        fail_model_load(&mut world, added_entity, load_origin);

        assert!(entities_with::<ModelSource>(&world).is_empty());
    }

    #[test]
    fn a_model_whose_load_fails_leaves_the_history_as_it_was() {
        use crate::ecs::resource::EditHistory;
        use crate::ecs::systems::run_edit_scope;

        let mut world = world_with_load_queue();
        world.insert_resource(EditHistory::default());
        let model_entity = run_edit_scope(&mut world, "Load model", |world| {
            spawn_model_source(world, "models/missing/missing.fbx")
        });

        run_edit_scope(&mut world, "Add to scene", |world| {
            let load_origin = begin_model_load(world, model_entity);
            fail_model_load(world, model_entity, load_origin);
        });

        assert!(!world.is_alive(model_entity));
        assert!(!world.resource::<EditHistory>().can_undo());
    }

    #[test]
    fn a_loaded_model_the_user_added_is_one_entry_of_the_history() {
        use crate::ecs::resource::EditHistory;
        use crate::ecs::systems::model_load_systems::scene_model::begin_model_addition;
        use crate::ecs::systems::run_edit_scope;

        let mut world = world_with_load_queue();
        world.insert_resource(EditHistory::default());
        let model_entity = spawn_model_source(&mut world, "models/avatar/avatar.fbx");

        run_edit_scope(&mut world, "Add to scene", |world| {
            let load_origin = begin_model_load(world, model_entity);
            let addition = begin_model_addition(world, load_origin).expect("an added model");
            addition.record(world, model_entity);
        });

        assert_eq!(
            world.resource::<EditHistory>().undo_descriptions(),
            ["Add model"]
        );
    }

    #[test]
    fn undo_of_an_added_model_gives_the_user_clips_its_load_rewrote_back() {
        use crate::asset::AssetStorage;
        use crate::ecs::resource::{
            ClipLibrary, EditHistory, EntitySelection, HistoryCommand, TimelineState,
        };
        use crate::ecs::systems::edit_history_systems::test_support::apply_history;
        use crate::ecs::systems::model_load_systems::scene_model::begin_model_addition;
        use crate::ecs::systems::{
            clip_library_register_and_activate, run_edit_scope, without_history,
        };
        use thyllore_anim_core::editable::EditableAnimationClip;

        let mut world = world_with_load_queue();
        let mut assets = AssetStorage::default();
        world.insert_resource(EditHistory::default());
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(EntitySelection::default());
        world.insert_resource(TimelineState::default());
        let user_clip_id = clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            &mut assets,
            EditableAnimationClip::new(0, "user".to_string()),
        );
        let duration_before_load = clip_duration(&world, user_clip_id);
        let model_entity = spawn_model_source(&mut world, "models/avatar/avatar.fbx");

        run_edit_scope(&mut world, "Add to scene", |world| {
            let load_origin = begin_model_load(world, model_entity);
            let addition = begin_model_addition(world, load_origin).expect("an added model");
            without_history(world, |world| {
                world
                    .entity()
                    .with_name("mesh")
                    .with_parent(model_entity)
                    .build();
                let mut library = world.resource_mut::<ClipLibrary>();
                library
                    .rebind_mut(user_clip_id)
                    .expect("user clip")
                    .duration += 1.0;
            });
            addition.record(world, model_entity);
        });
        let duration_after_load = clip_duration(&world, user_clip_id);
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);

        assert_ne!(duration_after_load, duration_before_load);
        assert_eq!(clip_duration(&world, user_clip_id), duration_before_load);
        assert!(!world.is_alive(model_entity));
    }

    fn clip_duration(
        world: &World,
        clip_id: thyllore_anim_core::editable::SourceClipId,
    ) -> Option<f32> {
        world
            .resource::<crate::ecs::resource::ClipLibrary>()
            .get(clip_id)
            .map(|clip| clip.duration)
    }

    #[test]
    fn failed_load_of_a_scene_model_leaves_the_other_models_as_they_are() {
        let mut world = world_with_load_queue();
        let loaded_entity = spawn_loaded_model_for_test(&mut world, "models/avatar/avatar.fbx");
        let broken_entity = spawn_scene_owner(
            &mut world,
            "broken",
            ModelSource::new("models/avatar/missing.fbx"),
        );

        let load_origin = begin_model_load(&mut world, broken_entity);
        fail_model_load(&mut world, broken_entity, load_origin);

        assert_eq!(
            entities_with::<ModelSource>(&world),
            vec![loaded_entity, broken_entity]
        );
        assert_eq!(
            world.get_component::<ModelLoadMark>(broken_entity).copied(),
            Some(ModelLoadMark::Failed)
        );
        assert_eq!(loaded_model_entities(&world), vec![loaded_entity]);
    }

    #[test]
    fn model_source_with_mesh_children_requests_nothing() {
        let mut world = world_with_load_queue();
        let mut assets = AssetStorage::new();
        spawn_loaded_model_for_test(&mut world, "models/avatar/avatar.fbx");

        request_pending_model_loads(&mut world, &mut assets);

        assert!(queued_load_entities(&world).is_empty());
    }

    #[test]
    fn model_file_inside_the_assets_directory_is_stored_relative_to_it() {
        let assets_dir = std::env::temp_dir().join("thyllore_model_source_inside");
        let model_file = assets_dir.join("models/avatar/avatar.fbx");
        std::fs::create_dir_all(model_file.parent().unwrap()).unwrap();
        std::fs::write(&model_file, b"stub").unwrap();

        let source_path = express_relative_to_assets(&model_file, &assets_dir);

        assert_eq!(source_path, PathBuf::from("models/avatar/avatar.fbx"));
        assert_eq!(
            assets_dir.join(&source_path).canonicalize().unwrap(),
            model_file.canonicalize().unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn model_file_under_a_linked_assets_subdirectory_is_stored_relative_to_it() {
        let root = std::env::temp_dir().join("thyllore_model_source_linked");
        let assets_dir = root.join("assets");
        let shared_models_dir = root.join("shared/models");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&assets_dir).unwrap();
        std::fs::create_dir_all(shared_models_dir.join("avatar")).unwrap();
        std::fs::write(shared_models_dir.join("avatar/avatar.fbx"), b"stub").unwrap();
        std::os::unix::fs::symlink(&shared_models_dir, assets_dir.join("models")).unwrap();

        let source_path =
            express_relative_to_assets(&assets_dir.join("models/avatar/avatar.fbx"), &assets_dir);

        assert_eq!(source_path, PathBuf::from("models/avatar/avatar.fbx"));
    }

    #[test]
    fn missing_model_file_inside_the_assets_directory_is_stored_relative_to_it() {
        let assets_dir = Path::new("thyllore_missing_assets");
        let model_file = assets_dir.join("models/avatar/missing.fbx");

        let source_path = express_relative_to_assets(&model_file, assets_dir);

        assert_eq!(source_path, PathBuf::from("models/avatar/missing.fbx"));
        assert_eq!(assets_dir.join(&source_path), model_file);
    }

    #[test]
    fn model_added_to_a_scene_outside_an_assets_tree_is_stored_absolute() {
        let mut world = world_with_load_queue();
        world.resource_mut::<SceneState>().current_scene_path =
            Some(std::env::temp_dir().join("thyllore_loose.scene.ron"));
        let model_file = std::env::temp_dir().join("thyllore_loose_model/avatar.fbx");

        let model_entity = spawn_model_source(&mut world, &model_file.to_string_lossy());

        let source = world.get_component::<ModelSource>(model_entity).unwrap();
        assert!(Path::new(&source.path).is_absolute());
        assert_eq!(
            resolve_model_file(&world, model_entity),
            Some(PathBuf::from(&source.path))
        );
    }

    #[test]
    fn model_file_outside_the_assets_directory_is_stored_absolute() {
        let root = std::env::temp_dir().join("thyllore_model_source_outside");
        let assets_dir = root.join("assets");
        let model_file = root.join("elsewhere/avatar.fbx");
        std::fs::create_dir_all(&assets_dir).unwrap();
        std::fs::create_dir_all(model_file.parent().unwrap()).unwrap();
        std::fs::write(&model_file, b"stub").unwrap();

        let source_path = express_relative_to_assets(&model_file, &assets_dir);

        assert!(source_path.is_absolute());
        assert_eq!(assets_dir.join(&source_path), source_path);
    }
}
