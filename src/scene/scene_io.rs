use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use thyllore_anim_core::editable::{EditableAnimationClip, SourceClipId};

use super::clip_io::{load_animation_clip, save_animation_clip};
use super::entities::{apply_scene_entities, capture_scene_entities};
use super::error::{SceneError, SceneResult};
use super::file::{
    is_file_in_directory, AnimationClipRef, SceneFile, ANIMATIONS_DIR_NAME, SCENE_FORMAT_VERSION,
};
use crate::ecs::resource::{ClipLibrary, SceneState};
use crate::ecs::world::World;
use crate::hooks::scene::SceneValue;
use crate::hooks::scene_resource::SceneResourceHooks;

const SCENES_DIR_NAME: &str = "scenes";

/// The directory a scene's relative asset paths start from: a scene file sits in `<assets>/scenes/`.
pub fn scene_assets_dir(scene_path: &Path) -> PathBuf {
    scene_path
        .parent()
        .and_then(Path::parent)
        .unwrap_or(Path::new("."))
        .to_path_buf()
}

/// A scene file outside a `scenes` directory has no assets tree a path could be relative to.
pub fn is_scene_in_assets_tree(scene_path: &Path) -> bool {
    scene_path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|scenes_dir| scenes_dir == SCENES_DIR_NAME)
}

pub fn save_scene(scene_path: &Path, world: &World) -> SceneResult<()> {
    let animations_dir = scene_assets_dir(scene_path).join(ANIMATIONS_DIR_NAME);
    fs::create_dir_all(&animations_dir)?;
    let animation_clips = save_animation_clips(world, &animations_dir)?;

    let scene = build_scene_file(animation_clips, world);
    write_scene_file(scene_path, &scene)?;

    log!("Saved scene to: {}", scene_path.display());
    Ok(())
}

fn build_scene_file(animation_clips: Vec<AnimationClipRef>, world: &World) -> SceneFile {
    let previous_metadata = world
        .get_resource::<SceneState>()
        .and_then(|s| s.previous_metadata.clone());
    let scene_name = previous_metadata
        .as_ref()
        .map(|m| m.name.clone())
        .unwrap_or_else(|| "Untitled Scene".to_string());

    let mut scene = SceneFile::new(&scene_name);
    scene.animation_clips = animation_clips;
    scene.resources = capture_scene_resources(world);
    scene.entities = capture_scene_entities(world);

    if let Some(prev) = previous_metadata {
        scene.metadata.created_at = prev.created_at;
    }
    scene.metadata.update_modified();
    scene
}

/// Every registered resource present in the world, keyed by type key.
pub fn capture_scene_resources(world: &World) -> BTreeMap<String, SceneValue> {
    let Some(hooks) = world.get_resource::<SceneResourceHooks>() else {
        log_warn!("SceneResourceHooks resource missing: no scene resources captured");
        return BTreeMap::new();
    };
    hooks
        .iter()
        .filter_map(|hook| (hook.capture)(world).map(|value| (hook.type_key.to_string(), value)))
        .collect()
}

pub fn apply_scene_resources(world: &mut World, resources: &BTreeMap<String, SceneValue>) {
    let hooks: Vec<_> = match world.get_resource::<SceneResourceHooks>() {
        Some(hooks) => hooks.iter().copied().collect(),
        None => {
            log_warn!("SceneResourceHooks resource missing: scene resources not applied");
            return;
        }
    };

    for (type_key, value) in resources {
        match hooks.iter().find(|hook| hook.type_key == type_key) {
            Some(hook) => {
                if let Err(error) = (hook.apply)(world, value) {
                    log_warn!("Failed to apply scene resource {}: {:#}", type_key, error);
                }
            }
            None => log_warn!("Unknown scene resource type key: {}", type_key),
        }
    }
}

fn save_animation_clips(
    world: &World,
    animations_dir: &Path,
) -> SceneResult<Vec<AnimationClipRef>> {
    let Some(mut clip_library) = world.get_resource_mut::<ClipLibrary>() else {
        return Ok(Vec::new());
    };

    let mut animation_clips = Vec::new();
    let mut claimed_files = HashSet::new();

    for clip_id in clip_library.user_clip_ids() {
        let Some(source) = clip_library.get_source(clip_id) else {
            continue;
        };
        let owned_file = clip_library
            .clip_file(clip_id)
            .and_then(|file| find_owned_clip_file(Path::new(file), animations_dir));

        let clip_file = choose_clip_file(source.name(), owned_file, animations_dir, &claimed_files);
        save_animation_clip(&clip_file, &source.editable_clip)?;
        clip_library.bind_saved_file(clip_id, &clip_file);

        animation_clips.extend(AnimationClipRef::for_clip_file(&clip_file));
        claimed_files.insert(clip_file);
    }

    Ok(animation_clips)
}

/// A clip keeps the file it was loaded from; a clip without one takes the first unused name.
fn choose_clip_file(
    clip_name: &str,
    owned_file: Option<PathBuf>,
    animations_dir: &Path,
    claimed_files: &HashSet<PathBuf>,
) -> PathBuf {
    if let Some(owned_file) = owned_file.filter(|file| !claimed_files.contains(file)) {
        return owned_file;
    }

    let file_stem = sanitize_filename(clip_name);
    let mut candidate = animations_dir.join(format!("{file_stem}.anim.ron"));
    let mut next_suffix = 2;
    while claimed_files.contains(&candidate) || candidate.exists() {
        candidate = animations_dir.join(format!("{file_stem}_{next_suffix}.anim.ron"));
        next_suffix += 1;
    }
    candidate
}

fn find_owned_clip_file(source_file: &Path, animations_dir: &Path) -> Option<PathBuf> {
    let file_name = source_file.file_name()?;

    is_file_in_directory(source_file, animations_dir).then(|| animations_dir.join(file_name))
}

/// How the open scene names the file of a clip; two clips never share a name, saved or not.
/// `None` for a clip without a file.
pub fn find_scene_clip_file(world: &World, clip_id: SourceClipId) -> Option<String> {
    let clip_library = world.get_resource::<ClipLibrary>()?;
    let clip_file = Path::new(clip_library.clip_file(clip_id)?);
    let assets_dir = match world.get_resource::<SceneState>() {
        Some(scene_state) => scene_state.assets_dir(),
        None => SceneState::new().assets_dir(),
    };

    AnimationClipRef::for_file_of_clip(clip_file, &assets_dir).map(|clip_ref| clip_ref.path)
}

fn write_scene_file(scene_path: &Path, scene: &SceneFile) -> SceneResult<()> {
    let config = ron::ser::PrettyConfig::new()
        .depth_limit(8)
        .separate_tuple_members(true)
        .enumerate_arrays(false);

    let content = ron::ser::to_string_pretty(scene, config)?;

    if let Some(parent) = scene_path.parent() {
        fs::create_dir_all(parent)?;
    }

    fs::write(scene_path, content)?;
    Ok(())
}

pub fn load_scene(scene_path: &Path) -> SceneResult<LoadedScene> {
    if !scene_path.exists() {
        return Err(SceneError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("Scene file not found: {}", scene_path.display()),
        )));
    }

    let content = fs::read_to_string(scene_path)?;
    let scene: SceneFile = ron::from_str(&content)?;
    if scene.version != SCENE_FORMAT_VERSION {
        return Err(SceneError::VersionMismatch {
            expected: SCENE_FORMAT_VERSION,
            found: scene.version,
        });
    }

    let assets_dir = scene_assets_dir(scene_path);

    let mut clips = Vec::new();
    let mut loaded_paths = HashSet::new();
    for clip_ref in &scene.animation_clips {
        if !loaded_paths.insert(clip_ref.path.clone()) {
            continue;
        }
        let clip_path = assets_dir.join(&clip_ref.path);
        clips.push(LoadedClip {
            clip: load_animation_clip(&clip_path)?,
            file: clip_path,
        });
    }

    log!("Loaded scene from: {}", scene_path.display());

    Ok(LoadedScene { scene, clips })
}

pub fn default_scene_path() -> PathBuf {
    PathBuf::from("assets/scenes/default.scene.ron")
}

pub fn find_default_scene() -> Option<PathBuf> {
    let path = default_scene_path();
    if path.exists() {
        Some(path)
    } else {
        None
    }
}

#[derive(Clone, Debug)]
pub struct LoadedClip {
    pub clip: EditableAnimationClip,
    pub file: PathBuf,
}

pub struct LoadedScene {
    pub scene: SceneFile,
    pub clips: Vec<LoadedClip>,
}

fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Clips referenced by the scene must already be registered in the `ClipLibrary`.
pub fn apply_loaded_scene_to_world(
    loaded: &LoadedScene,
    world: &mut World,
    assets: &mut crate::asset::AssetStorage,
) {
    apply_scene_resources(world, &loaded.scene.resources);
    apply_scene_entities(world, assets, &loaded.scene.entities);
}

#[cfg(test)]
mod tests {
    use super::super::entities::test_support::ProbeOwner;
    use super::super::entities::world_with_scene_hooks;
    use super::*;
    use crate::ecs::component::MotionPath;
    use crate::ecs::events::DebugPrimitiveKind;
    use crate::ecs::resource::{Camera, PanelLayout, TimelineState};
    use crate::ecs::world::{Name, Transform};
    use crate::hooks::scene::{decode_scene_value, SceneOwner};
    use glam::Vec3;
    use thyllore_scene_core::SceneComponent;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("thyllore_scene_{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn scene_path_in(name: &str) -> PathBuf {
        let scenes_dir = temp_dir(name).join("scenes");
        fs::create_dir_all(&scenes_dir).unwrap();
        scenes_dir.join("test.scene.ron")
    }

    fn world_with_resources() -> World {
        let mut world = world_with_scene_hooks();
        world.insert_resource(Camera::default());
        world.insert_resource(PanelLayout::default());
        world.insert_resource(TimelineState::default());
        world
    }

    #[test]
    fn older_format_versions_are_rejected() {
        let scene_path = scene_path_in("old_version");
        fs::write(&scene_path, r#"(version: 6)"#).unwrap();

        assert!(matches!(
            load_scene(&scene_path),
            Err(SceneError::VersionMismatch {
                expected: SCENE_FORMAT_VERSION,
                found: 6
            })
        ));
    }

    #[test]
    fn registered_resources_roundtrip_through_the_file() {
        let scene_path = scene_path_in("resources");
        let world = world_with_resources();
        {
            let mut camera = world.resource_mut::<Camera>();
            camera.distance = 12.5;
            camera.pivot = Vec3::new(1.0, 2.0, 3.0);
        }
        world.resource_mut::<PanelLayout>().debug_height = 123.0;
        world.resource_mut::<TimelineState>().looping = false;

        save_scene(&scene_path, &world).unwrap();
        let loaded = load_scene(&scene_path).unwrap();
        let keys: Vec<&String> = loaded.scene.resources.keys().collect();
        assert!(keys.contains(&&"camera".to_string()), "{keys:?}");
        assert!(keys.contains(&&"timeline".to_string()), "{keys:?}");

        let mut restored = world_with_resources();
        let mut assets = crate::asset::AssetStorage::new();
        apply_loaded_scene_to_world(&loaded, &mut restored, &mut assets);

        let camera = restored.resource::<Camera>();
        assert_eq!(camera.distance, 12.5);
        assert_eq!(camera.initial_distance, 12.5);
        assert_eq!(camera.pivot, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(restored.resource::<PanelLayout>().debug_height, 123.0);
        assert!(!restored.resource::<TimelineState>().looping);
    }

    #[test]
    fn owner_entities_with_attachments_roundtrip_through_the_file() {
        let scene_path = scene_path_in("entities");
        let mut world = world_with_resources();
        let entity = crate::hooks::scene::spawn_scene_owner(
            &mut world,
            "probe",
            ProbeOwner {
                position: [4.0, 5.0, 6.0],
                level: 0.75,
            },
        );
        world.insert_component(
            entity,
            MotionPath {
                radius: 2.0,
                ..MotionPath::default()
            },
        );

        save_scene(&scene_path, &world).unwrap();
        let loaded = load_scene(&scene_path).unwrap();
        assert_eq!(loaded.scene.entities.len(), 1);
        let components = &loaded.scene.entities[0].components;
        assert!(components.contains_key(ProbeOwner::TYPE_KEY));
        let probe: ProbeOwner = decode_scene_value(&components[ProbeOwner::TYPE_KEY]).unwrap();
        assert_eq!(probe.level, 0.75);

        let mut restored = world_with_resources();
        let mut assets = crate::asset::AssetStorage::new();
        apply_loaded_scene_to_world(&loaded, &mut restored, &mut assets);

        let probes: Vec<_> = restored.iter_components::<ProbeOwner>().collect();
        assert_eq!(probes.len(), 1);
        let (restored_entity, probe) = probes[0];
        assert_eq!(probe.level, 0.75);
        assert_eq!(
            restored
                .get_component::<Name>(restored_entity)
                .map(|n| n.0.as_str()),
            Some("probe")
        );
        assert_eq!(
            restored
                .get_component::<Transform>(restored_entity)
                .map(|t| t.translation),
            Some(Vec3::new(4.0, 5.0, 6.0))
        );
        assert_eq!(
            restored
                .get_component::<MotionPath>(restored_entity)
                .map(|m| m.radius),
            Some(2.0)
        );
        assert_eq!(ProbeOwner::ICON, crate::ecs::component::EntityIcon::Empty);
    }

    fn spawn_tagged_debug_primitive(
        world: &mut World,
        kind: DebugPrimitiveKind,
        position: [f32; 3],
    ) -> crate::ecs::world::Entity {
        let entity = world
            .entity()
            .with_name("primitive")
            .with_transform(Transform {
                translation: position.into(),
                ..Default::default()
            })
            .build();
        world.insert_component(entity, crate::ecs::component::DebugPrimitiveTag { kind });
        entity
    }

    #[test]
    fn debug_primitives_roundtrip_and_wait_for_their_mesh() {
        let scene_path = scene_path_in("debug_primitives");
        let mut world = world_with_resources();
        spawn_tagged_debug_primitive(&mut world, DebugPrimitiveKind::Cube, [1.0, 2.0, 3.0]);
        spawn_tagged_debug_primitive(&mut world, DebugPrimitiveKind::Floor, [0.0, -1.6, 0.0]);

        save_scene(&scene_path, &world).unwrap();
        let loaded = load_scene(&scene_path).unwrap();
        assert_eq!(loaded.scene.entities.len(), 2);

        let mut respawned = world_with_resources();
        let mut assets = crate::asset::AssetStorage::new();
        apply_loaded_scene_to_world(&loaded, &mut respawned, &mut assets);

        let awaiting = crate::ecs::systems::find_debug_primitives_awaiting_mesh(&respawned);
        let placements: Vec<(DebugPrimitiveKind, [f32; 3])> = awaiting
            .iter()
            .map(|(entity, kind)| {
                let transform = respawned.get_component::<Transform>(*entity).unwrap();
                (*kind, transform.translation.into())
            })
            .collect();
        assert_eq!(
            placements,
            [
                (DebugPrimitiveKind::Cube, [1.0, 2.0, 3.0]),
                (DebugPrimitiveKind::Floor, [0.0, -1.6, 0.0]),
            ]
        );
    }

    fn register_clip(world: &World, assets: &mut crate::asset::AssetStorage, name: &str) -> u64 {
        crate::ecs::systems::clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            assets,
            name,
            EditableAnimationClip::new(0),
        )
    }

    fn list_clip_files(scene_path: &Path) -> Vec<String> {
        let animations_dir = scene_path
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("animations");
        let mut names: Vec<String> = fs::read_dir(animations_dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn unedited_model_clips_are_left_to_the_model_file() {
        let scene_path = scene_path_in("model_clips");
        let mut world = world_with_resources();
        world.insert_resource(ClipLibrary::new());
        let mut assets = crate::asset::AssetStorage::new();
        register_clip(&world, &mut assets, "Take 001");
        let model_clip_id = register_clip(&world, &mut assets, "Take 001");
        let edited_model_clip_id = register_clip(&world, &mut assets, "Walk");
        {
            let mut library = world.resource_mut::<ClipLibrary>();
            library.adopt_model_clips_for_test([model_clip_id, edited_model_clip_id]);
            library.get_mut(edited_model_clip_id).unwrap().duration = 2.0;
        }

        save_scene(&scene_path, &world).unwrap();

        assert_eq!(
            list_clip_files(&scene_path),
            vec!["Take_001.anim.ron", "Walk.anim.ron"]
        );
        let loaded = load_scene(&scene_path).unwrap();
        assert_eq!(loaded.clips.len(), 2);
    }

    #[test]
    fn saving_never_overwrites_a_file_another_clip_owns() {
        let scene_path = scene_path_in("clip_ownership");
        let animations_dir = scene_path
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("animations");
        fs::create_dir_all(&animations_dir).unwrap();
        let foreign_file = animations_dir.join("Wave.anim.ron");
        fs::write(&foreign_file, "foreign").unwrap();

        let mut world = world_with_resources();
        world.insert_resource(ClipLibrary::new());
        let mut assets = crate::asset::AssetStorage::new();
        register_clip(&world, &mut assets, "Wave");
        register_clip(&world, &mut assets, "Wave");

        save_scene(&scene_path, &world).unwrap();
        save_scene(&scene_path, &world).unwrap();

        assert_eq!(fs::read_to_string(&foreign_file).unwrap(), "foreign");
        assert_eq!(
            list_clip_files(&scene_path),
            vec!["Wave.anim.ron", "Wave_2.anim.ron", "Wave_3.anim.ron"]
        );
        let loaded = load_scene(&scene_path).unwrap();
        assert_eq!(loaded.scene.animation_clips.len(), 2);
    }

    #[test]
    fn default_scene_asset_parses() {
        let content = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/scenes/default.scene.ron"),
        )
        .expect("default scene asset readable");
        let scene: SceneFile = ron::from_str(&content).expect("default scene asset parses");

        assert_eq!(scene.version, SCENE_FORMAT_VERSION);
        assert!(!scene.resources.is_empty());
    }

    #[test]
    fn every_scene_asset_parses_at_the_current_version() {
        let scenes_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/scenes");
        let mut checked = 0;
        for entry in fs::read_dir(&scenes_dir).expect("scene assets readable") {
            let path = entry.unwrap().path();
            if path.extension().and_then(|e| e.to_str()) != Some("ron") {
                continue;
            }
            let content = fs::read_to_string(&path).unwrap();
            let scene: SceneFile = ron::from_str(&content)
                .unwrap_or_else(|e| panic!("{} does not parse: {e}", path.display()));
            assert_eq!(scene.version, SCENE_FORMAT_VERSION, "{}", path.display());
            checked += 1;
        }
        assert!(checked > 0);
    }
}
