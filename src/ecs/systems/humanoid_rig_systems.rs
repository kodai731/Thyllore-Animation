use std::collections::HashMap;
use std::path::Path;

use thyllore_anim_core::BoneId;
use thyllore_avatar_core::humanoid::load_or_infer_rig;
use thyllore_avatar_core::humanoid::AvatarRig;
use thyllore_avatar_core::humanoid::HumanoidMapping;
use thyllore_avatar_core::humanoid::HumanoidRole;

use crate::ecs::component::HumanoidRig;
use crate::ecs::systems::avatar_setup_systems::skeleton_to_bone_inputs;
use crate::ecs::systems::build_role_retarget_context;
use thyllore_anim_core::Skeleton;

pub fn build_humanoid_rig(
    model_path: &Path,
    skeleton: &Skeleton,
    imported: Option<&HumanoidMapping>,
) -> Option<HumanoidRig> {
    let bones = skeleton_to_bone_inputs(skeleton);
    let (avatar_rig, _) = match load_or_infer_rig(model_path, &bones, imported) {
        Ok(result) => result,
        Err(error) => {
            log_warn!(
                "Failed to load or infer humanoid rig {}: {}",
                model_path.display(),
                error
            );
            return None;
        }
    };

    let confirmed = matches!(avatar_rig, AvatarRig::Humanoid(_));

    let mapping = match avatar_rig {
        AvatarRig::Generic => return None,
        AvatarRig::Inferred(mapping) => mapping,
        AvatarRig::Humanoid(mapping) => mapping,
    };

    let context = match build_role_retarget_context(skeleton, &mapping) {
        Ok(ctx) => ctx,
        Err(error) => {
            log_warn!(
                "Failed to build retarget context for {}: {}",
                model_path.display(),
                error
            );
            return None;
        }
    };

    let bone_names: Vec<String> = skeleton
        .bones
        .iter()
        .map(|bone| bone.name.clone())
        .collect();
    let (track_bones, track_names) = build_track_name_table(&bone_names, &mapping);

    Some(HumanoidRig {
        confirmed,
        mapping,
        context,
        track_bones,
        track_names,
    })
}

pub fn build_track_name_table(
    bone_names: &[String],
    mapping: &HumanoidMapping,
) -> (HashMap<String, BoneId>, HashMap<BoneId, String>) {
    let mut track_bones: HashMap<String, BoneId> = HashMap::new();
    let mut track_names: HashMap<BoneId, String> = HashMap::new();

    for (i, bone_name) in bone_names.iter().enumerate() {
        let bone_id = i as BoneId;
        let name = if let Some((role, _)) = mapping.by_role.iter().find(|(_, &b)| b == i) {
            role.unity_name().to_string()
        } else {
            if HumanoidRole::from_unity_name(bone_name.as_str()).is_some() {
                log_warn!(
                    "Bone '{}' is not in mapping but matches role name, renamed to '{}#bone'",
                    bone_name,
                    bone_name
                );
                format!("{}#bone", bone_name)
            } else {
                bone_name.clone()
            }
        };
        track_bones.insert(name.clone(), bone_id);
        track_names.insert(bone_id, name);
    }

    (track_bones, track_names)
}

use thyllore_anim_core::editable::clip_remap_bone_ids;

use crate::asset::AssetStorage;
use crate::ecs::component::{allocate_rig_revision, ImportedModel, ModelHumanoidRig};
use crate::ecs::resource::ClipLibrary;
use crate::ecs::systems::find_clip_scheduler;
use crate::ecs::systems::model_load_systems::{
    find_active_model_component, find_active_model_entity, loaded_model_entities,
    model_sidecar_base,
};
use crate::ecs::world::{Entity, World};
use crate::hooks::model_load::LoadedModel;
use thyllore_anim_core::editable::SourceClipId;
use thyllore_anim_core::SkeletonId;

/// Builds the rig of every loaded model whose rig is missing or was built from another file.
pub fn sync_humanoid_rig(world: &mut World, assets: &AssetStorage) {
    for model_entity in loaded_model_entities(world) {
        sync_model_humanoid_rig(world, assets, model_entity);
    }
}

/// A load builds the model's rig before it is recorded, so a reload holds the user clips it binds to the new bones.
fn sync_humanoid_rig_of_loaded_model(
    world: &mut World,
    assets: &AssetStorage,
    loaded: &LoadedModel,
) {
    sync_model_humanoid_rig(world, assets, loaded.entity);
}

crate::model_load_hook!("humanoid_rig", Rig, sync_humanoid_rig_of_loaded_model);

pub(crate) fn sync_model_humanoid_rig(
    world: &mut World,
    assets: &AssetStorage,
    model_entity: Entity,
) {
    if build_missing_humanoid_rig(world, assets, model_entity) == RigBuild::Built {
        remap_user_clips_to_model(world, assets, model_entity);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RigBuild {
    Built,
    Kept,
}

fn build_missing_humanoid_rig(
    world: &mut World,
    assets: &AssetStorage,
    model_entity: Entity,
) -> RigBuild {
    let model_path = model_sidecar_base(world, model_entity)
        .to_string_lossy()
        .into_owned();
    let is_synced = world
        .get_component::<ModelHumanoidRig>(model_entity)
        .is_some_and(|model_rig| model_rig.source_model_path == model_path);
    if is_synced {
        return RigBuild::Kept;
    }
    let Some(skeleton) = find_model_skeleton(world, assets, model_entity) else {
        return RigBuild::Kept;
    };

    let imported = world
        .get_component::<ImportedModel>(model_entity)
        .and_then(|imported_model| imported_model.imported_humanoid.clone());
    let rig = build_humanoid_rig(Path::new(&model_path), skeleton, imported.as_ref());

    world.insert_component(
        model_entity,
        ModelHumanoidRig {
            source_model_path: model_path,
            revision: allocate_rig_revision(),
            rig,
        },
    );

    RigBuild::Built
}

/// The skeleton a model's file brought; a file brings at most one skeleton the rig can describe.
pub fn find_model_skeleton<'a>(
    world: &World,
    assets: &'a AssetStorage,
    model_entity: Entity,
) -> Option<&'a Skeleton> {
    let skeleton_id = *world
        .get_component::<ImportedModel>(model_entity)?
        .skeleton_ids
        .first()?;

    assets.get_skeleton_by_skeleton_id(skeleton_id)
}

/// The first skeleton of the model the editor works on.
pub fn find_active_skeleton<'a>(world: &World, assets: &'a AssetStorage) -> Option<&'a Skeleton> {
    find_model_skeleton(world, assets, find_active_model_entity(world)?)
}

/// The id of the first skeleton of the model the editor works on.
pub fn find_active_skeleton_id(world: &World) -> Option<SkeletonId> {
    find_active_model_component::<ImportedModel>(world)?
        .skeleton_ids
        .first()
        .copied()
}

pub fn find_model_rig(world: &World, model_entity: Entity) -> Option<&HumanoidRig> {
    world
        .get_component::<ModelHumanoidRig>(model_entity)?
        .rig
        .as_ref()
}

pub fn find_active_model_rig(world: &World) -> Option<&HumanoidRig> {
    find_model_rig(world, find_active_model_entity(world)?)
}

fn remap_user_clips_to_model(world: &mut World, assets: &AssetStorage, model_entity: Entity) {
    let Some(table) = model_bone_name_to_id(world, assets, model_entity) else {
        return;
    };
    let Some(mut library) = world.get_resource_mut::<ClipLibrary>() else {
        return;
    };

    let is_bound_to_another_model = |clip_id: SourceClipId| {
        find_clip_scheduler(world, clip_id).is_some_and(|scheduler| scheduler != model_entity)
    };
    let user_clip_ids: Vec<SourceClipId> = library
        .user_clip_ids()
        .into_iter()
        .filter(|clip_id| !is_bound_to_another_model(*clip_id))
        .collect();

    for id in user_clip_ids {
        let Some(clip) = library.rebind_mut(id) else {
            continue;
        };

        clip_remap_bone_ids(clip, &table);
        if !clip.unbound_tracks.is_empty() {
            log_warn!(
                "clip {} keeps tracks not on this model unbound: {:?}",
                id,
                clip.unbound_track_names()
            );
        }

        library.mark_dirty(id);
    }
}

/// An invalidated rig is gone until the next sync, so nothing bakes onto a skeleton it was not built from.
pub fn invalidate_humanoid_rig(world: &mut World, model_entity: Entity) {
    if let Some(model_rig) = world.get_component_mut::<ModelHumanoidRig>(model_entity) {
        model_rig.source_model_path.clear();
        model_rig.rig = None;
    }
}

/// The rig caches data of the skeleton it was built from; a skeleton or mapping change rebuilds it at once.
pub fn rebuild_humanoid_rig(world: &mut World, assets: &AssetStorage, model_entity: Entity) {
    invalidate_humanoid_rig(world, model_entity);
    sync_model_humanoid_rig(world, assets, model_entity);
}

/// For a skeleton whose bones kept their ids and names (a moved bone): the tracks bound to them stay
/// bound, so no clip is touched.
pub fn rebuild_humanoid_rig_of_kept_bones(
    world: &mut World,
    assets: &AssetStorage,
    model_entity: Entity,
) {
    invalidate_humanoid_rig(world, model_entity);
    build_missing_humanoid_rig(world, assets, model_entity);
}

fn model_bone_name_to_id(
    world: &World,
    assets: &AssetStorage,
    model_entity: Entity,
) -> Option<HashMap<String, BoneId>> {
    if let Some(rig) = find_model_rig(world, model_entity) {
        return Some(rig.track_bones.clone());
    }
    find_model_skeleton(world, assets, model_entity)
        .map(|skeleton| skeleton.bone_name_to_id.clone())
}

pub fn engine_bone_name_to_id(
    world: &World,
    assets: &AssetStorage,
) -> Option<HashMap<String, BoneId>> {
    model_bone_name_to_id(world, assets, find_active_model_entity(world)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use thyllore_anim_core::editable::EditableAnimationClip;
    use thyllore_anim_core::editable::SourceClip;

    use thyllore_avatar_core::humanoid::save_generic_rig;

    fn load_skeleton(fbx_path: &Path) -> Skeleton {
        let load_result =
            thyllore_importer_core::fbx::load_fbx_to_graphics_resources(fbx_path.to_str().unwrap());
        let (fbx_result, _) = load_result.expect("Failed to load FBX");
        fbx_result
            .animation_system
            .skeletons
            .first()
            .expect("No skeleton in loaded model")
            .clone()
    }

    #[test]
    fn test_humanoid_builds_a_confirmed_rig_with_standard_names() {
        let temp_dir = match tempfile::tempdir() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("test skipped: cannot create temp dir: {}", e);
                return;
            }
        };

        let (fbx_path, _) = copy_test_humanoid_fixture(temp_dir.path());
        let skeleton = load_skeleton(&fbx_path);

        let rig = build_humanoid_rig(&fbx_path, &skeleton, None)
            .expect("build_humanoid_rig returned None");

        assert!(rig.confirmed, "expected confirmed rig");
        assert_eq!(
            rig.track_bones.len(),
            skeleton.bones.len(),
            "expected track_bones to cover all {} bones",
            skeleton.bones.len()
        );

        let head_bone_id = *rig
            .track_bones
            .get("Head")
            .expect("missing Head in track_bones");
        let head_name = &skeleton.bones[head_bone_id as usize].name;
        assert_eq!(head_name, "Head", "Head bone name mismatch");

        assert!(
            rig.track_bones.contains_key("Skirt_Front_1"),
            "missing Skirt_Front_1 in track_bones"
        );

        for name in rig.track_bones.keys() {
            assert!(
                !name.contains("#bone"),
                "found #bone suffix in track name: {}",
                name
            );
        }
    }

    #[test]
    fn generic_sidecar_builds_no_rig() {
        let temp_dir = match tempfile::tempdir() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("test skipped: cannot create temp dir: {}", e);
                return;
            }
        };

        let (fbx_path, sidecar_path) = copy_test_humanoid_fixture(temp_dir.path());
        let skeleton = load_skeleton(&fbx_path);

        save_generic_rig(&sidecar_path).expect("failed to save generic sidecar");

        let rig = build_humanoid_rig(&fbx_path, &skeleton, None);
        assert!(rig.is_none(), "expected None for generic sidecar");
    }

    #[test]
    fn sync_is_idempotent_and_keeps_the_revision_of_a_synced_rig() {
        let temp_dir = match tempfile::tempdir() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("test skipped: cannot create temp dir: {}", e);
                return;
            }
        };

        let (fbx_path, _) = copy_test_humanoid_fixture(temp_dir.path());
        let (mut world, assets) = test_humanoid_world(&fbx_path);

        sync_humanoid_rig(&mut world, &assets);
        let revision_after_first = test_model_rig(&world).revision;

        sync_humanoid_rig(&mut world, &assets);
        let revision_after_second = test_model_rig(&world).revision;
        assert_eq!(revision_after_second, revision_after_first);
    }

    #[test]
    fn a_loaded_model_has_its_rig_once_the_load_hooks_ran() {
        use crate::hooks::model_load::{LoadedModel, ModelLoadHooks};
        use thyllore_importer_core::ModelLoadResult;

        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let (fbx_path, _) = copy_test_humanoid_fixture(temp_dir.path());
        let (mut world, assets) = test_humanoid_world(&fbx_path);
        let model_entity = find_active_model_entity(&world).expect("the fixture holds a model");
        let hooks = ModelLoadHooks::collect().expect("hook names are unique");
        let rig_hook = hooks
            .ordered()
            .find(|hook| hook.name == "humanoid_rig")
            .expect("the rig registers a model load hook");

        (rig_hook.apply)(
            &mut world,
            &assets,
            &LoadedModel {
                entity: model_entity,
                load_result: &ModelLoadResult::default(),
            },
        );

        assert!(find_model_rig(&world, model_entity).is_some());
    }

    #[test]
    fn each_loaded_model_gets_its_own_rig() {
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let (fbx_path, _) = copy_test_humanoid_fixture(temp_dir.path());
        let (mut world, mut assets) = test_humanoid_world(&fbx_path);
        let first_model = find_active_model_entity(&world).expect("the fixture holds a model");

        let mut boneless = Skeleton::new("prop");
        boneless.id = 1;
        boneless.add_bone("root", None);
        assets.add_skeleton(crate::asset::SkeletonAsset {
            id: 0,
            skeleton_id: 1,
            skeleton: boneless,
        });
        let prop_path = temp_dir.path().join("prop.fbx");
        let second_model = crate::ecs::systems::model_load_systems::spawn_loaded_model_for_test(
            &mut world,
            &prop_path.to_string_lossy(),
        );
        world.insert_component(
            second_model,
            ImportedModel {
                skeleton_ids: vec![1],
                ..Default::default()
            },
        );

        sync_humanoid_rig(&mut world, &assets);

        assert!(find_model_rig(&world, first_model).is_some_and(|rig| rig.confirmed));
        let prop_rig = world
            .get_component::<ModelHumanoidRig>(second_model)
            .expect("the second model was synced");
        assert!(prop_rig.rig.is_none());
    }

    #[test]
    fn a_rig_synced_after_an_invalidate_takes_a_new_revision() {
        let temp_dir = match tempfile::tempdir() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("test skipped: cannot create temp dir: {}", e);
                return;
            }
        };

        let (fbx_path, _) = copy_test_humanoid_fixture(temp_dir.path());
        let (mut world, assets) = test_humanoid_world(&fbx_path);

        sync_humanoid_rig(&mut world, &assets);
        let revision_before_invalidate = test_model_rig(&world).revision;

        let model_entity = find_active_model_entity(&world).expect("the fixture holds a model");
        invalidate_humanoid_rig(&mut world, model_entity);
        assert!(
            test_model_rig(&world).source_model_path.is_empty(),
            "invalidate should clear source_model_path"
        );
        assert!(
            test_model_rig(&world).rig.is_none(),
            "invalidate should drop the rig built for the previous skeleton"
        );

        sync_humanoid_rig(&mut world, &assets);
        let revision_after_rebuild = test_model_rig(&world).revision;
        assert_ne!(revision_after_rebuild, revision_before_invalidate);
    }

    #[test]
    fn sync_remaps_user_clips_to_the_new_model() {
        let temp_dir = match tempfile::tempdir() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("test skipped: cannot create temp dir: {}", e);
                return;
            }
        };

        let (fbx_path, _) = copy_test_humanoid_fixture(temp_dir.path());
        let (mut world, assets) = test_humanoid_world(&fbx_path);
        world.insert_resource(ClipLibrary::new());

        let source_id: SourceClipId = 1;
        {
            let mut library = world.resource_mut::<ClipLibrary>();
            let mut clip = EditableAnimationClip::new(source_id);
            let track = clip.add_track(999, "Head".to_string());
            let curve = track.get_curve_mut(thyllore_anim_core::editable::PropertyType::RotationX);
            thyllore_anim_core::editable::curve_add_keyframe(curve, 0.0, 0.5);
            library.insert_source(
                source_id,
                SourceClip::new(source_id, "user".to_string(), clip),
            );
        }

        sync_humanoid_rig(&mut world, &assets);

        let state = test_model_rig(&world);
        let rig = state.rig.as_ref().expect("rig should be Some");
        let expected_bone_id = *rig.track_bones.get("Head").expect("Head in track_bones");

        let library = world.resource::<ClipLibrary>();
        let clip = library.get(source_id).expect("clip should exist");
        let track = clip
            .get_track(expected_bone_id)
            .expect("track should be at remapped bone id");
        assert_eq!(track.bone_id, expected_bone_id);
    }

    #[test]
    fn sync_leaves_a_user_clip_that_another_entity_plays() {
        use crate::ecs::component::ClipSchedule;
        use crate::ecs::systems::clip_schedule_add_instance;

        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let (fbx_path, _) = copy_test_humanoid_fixture(temp_dir.path());
        let (mut world, assets) = test_humanoid_world(&fbx_path);
        world.insert_resource(ClipLibrary::new());

        let source_id: SourceClipId = 1;
        let bone_id_on_the_playing_model = 999;
        {
            let mut library = world.resource_mut::<ClipLibrary>();
            let mut clip = EditableAnimationClip::new(source_id);
            clip.add_track(bone_id_on_the_playing_model, "Head".to_string());
            library.insert_source(
                source_id,
                SourceClip::new(source_id, "user".to_string(), clip),
            );
        }
        let playing_model = world.spawn();
        let mut schedule = ClipSchedule::new();
        clip_schedule_add_instance(&mut schedule, source_id, 1.0);
        world.insert_component(playing_model, schedule);

        sync_humanoid_rig(&mut world, &assets);

        let library = world.resource::<ClipLibrary>();
        let clip = library.get(source_id).expect("clip should exist");
        assert!(clip.get_track(bone_id_on_the_playing_model).is_some());
        assert!(clip.unbound_tracks.is_empty());
    }

    #[test]
    fn sync_keeps_tracks_of_bones_the_new_model_lacks() {
        let temp_dir = match tempfile::tempdir() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("test skipped: cannot create temp dir: {}", e);
                return;
            }
        };

        let (fbx_path, _) = copy_test_humanoid_fixture(temp_dir.path());
        let (mut world, assets) = test_humanoid_world(&fbx_path);
        world.insert_resource(ClipLibrary::new());

        let source_id: SourceClipId = 1;
        {
            let mut library = world.resource_mut::<ClipLibrary>();
            let mut clip = EditableAnimationClip::new(source_id);
            let track = clip.add_track(0, "BoneOfAnotherModel".to_string());
            let curve = track.get_curve_mut(thyllore_anim_core::editable::PropertyType::RotationX);
            thyllore_anim_core::editable::curve_add_keyframe(curve, 0.0, 0.5);
            library.insert_source(
                source_id,
                SourceClip::new(source_id, "other model".to_string(), clip),
            );
        }

        sync_humanoid_rig(&mut world, &assets);

        let library = world.resource::<ClipLibrary>();
        let clip = library.get(source_id).expect("clip should exist");
        assert!(clip.tracks.is_empty());
        assert_eq!(clip.unbound_track_names(), vec!["BoneOfAnotherModel"]);
        assert_eq!(clip.total_keyframe_count(), 0);
        assert_eq!(clip.unbound_tracks[0].total_keyframe_count(), 1);
    }

    #[test]
    fn generic_model_is_synced_once() {
        let temp_dir = match tempfile::tempdir() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("test skipped: cannot create temp dir: {}", e);
                return;
            }
        };

        let (fbx_path, sidecar_path) = copy_test_humanoid_fixture(temp_dir.path());
        save_generic_rig(&sidecar_path).expect("failed to save generic sidecar");

        let (mut world, assets) = test_humanoid_world(&fbx_path);

        sync_humanoid_rig(&mut world, &assets);
        {
            let state = test_model_rig(&world);
            assert!(state.rig.is_none(), "rig should be None for generic model");
        }
        let revision_after_first = test_model_rig(&world).revision;

        sync_humanoid_rig(&mut world, &assets);
        {
            let state = test_model_rig(&world);
            assert!(
                state.rig.is_none(),
                "rig should still be None after second sync"
            );
            assert_eq!(state.revision, revision_after_first);
        }
    }

    #[test]
    fn name_collision_moves_the_bone_name_aside() {
        let bone_names = vec![
            "J_Bip_C_Hips".to_string(),
            "J_Bip_C_Head".to_string(),
            "Head".to_string(),
        ];
        let mut mapping = HumanoidMapping::default();
        mapping.by_role.insert(HumanoidRole::Hips, 0);
        mapping.by_role.insert(HumanoidRole::Head, 1);

        let (track_bones, track_names) = build_track_name_table(&bone_names, &mapping);

        assert_eq!(
            track_bones.get("Head"),
            Some(&1),
            "Head should map to bone index 1"
        );
        assert_eq!(
            track_bones.get("Head#bone"),
            Some(&2),
            "Head#bone should map to bone index 2"
        );
        assert!(
            !track_bones.contains_key("J_Bip_C_Head"),
            "J_Bip_C_Head should not be in the table"
        );
        assert_eq!(
            track_names.get(&1).map(String::as_str),
            Some("Head"),
            "bone 1 track name should be Head"
        );
        assert_eq!(
            track_names.get(&2).map(String::as_str),
            Some("Head#bone"),
            "bone 2 track name should be Head#bone"
        );
    }
}

#[cfg(test)]
pub(crate) fn test_humanoid_world(fbx_path: &Path) -> (World, AssetStorage) {
    let skeleton = {
        let load_result =
            thyllore_importer_core::fbx::load_fbx_to_graphics_resources(fbx_path.to_str().unwrap());
        let (fbx_result, _) = load_result.expect("Failed to load FBX");
        fbx_result
            .animation_system
            .skeletons
            .first()
            .expect("No skeleton in loaded model")
            .clone()
    };

    let model_path = fbx_path.to_string_lossy().to_string();
    let mut assets = AssetStorage::new();
    assets.add_skeleton(crate::asset::SkeletonAsset {
        id: 0,
        skeleton_id: 0,
        skeleton,
    });

    let mut world = World::new();
    let model_entity = crate::ecs::systems::model_load_systems::spawn_loaded_model_for_test(
        &mut world,
        &model_path,
    );
    world.insert_component(
        model_entity,
        ImportedModel {
            skeleton_ids: vec![0],
            ..Default::default()
        },
    );
    crate::ecs::systems::bone_entity_systems::spawn_skeleton_bones_for_test(
        &mut world,
        &assets,
        model_entity,
        &[0],
    );

    (world, assets)
}

#[cfg(test)]
pub(crate) fn set_test_model_rig(world: &mut World, rig: Option<HumanoidRig>) {
    let model_entity = find_active_model_entity(world).expect("the test world holds a model");
    let mut model_rig = test_model_rig(world);
    model_rig.rig = rig;
    world.insert_component(model_entity, model_rig);
}

#[cfg(test)]
pub(crate) fn test_model_rig(world: &World) -> ModelHumanoidRig {
    find_active_model_entity(world)
        .and_then(|model_entity| world.get_component::<ModelHumanoidRig>(model_entity))
        .cloned()
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) fn copy_test_humanoid_fixture(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let source_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/models/test_humanoid");
    let fbx_source = source_dir.join("test_humanoid.fbx");
    let sidecar_source = source_dir.join("test_humanoid.humanoid.ron");

    if !fbx_source.exists() || !sidecar_source.exists() {
        panic!(
            "test fixture not found at {:?} (fbx or sidecar missing)",
            source_dir
        );
    }

    let fbx_dest = dir.join("test_humanoid.fbx");
    let sidecar_dest = dir.join("test_humanoid.humanoid.ron");

    std::fs::copy(&fbx_source, &fbx_dest).unwrap();
    std::fs::copy(&sidecar_source, &sidecar_dest).unwrap();

    (fbx_dest, sidecar_dest)
}
