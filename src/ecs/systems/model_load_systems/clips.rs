use std::path::Path;

use crate::asset::{AssetStorage, SkeletonAsset};
use crate::ecs::component::ModelClipRequest;
use crate::ecs::resource::{BatchRun, ClipLibrary, EditHistory, ModelLoad, TimelineState};
use crate::ecs::systems::edit_history_release::rebind_released_clips;
use crate::ecs::systems::{
    build_humanoid_rig, convert_clip_to_standard_space, timeline_apply_fit_zoom,
    vrm_humanoid_to_mapping,
};
use crate::ecs::systems::{
    clip_library_register_and_activate, clip_library_register_empty_model_clip, find_best_clip,
    find_clip_scheduler, restore_awaited_clip_schedules, select_first_animated_clip,
    EMPTY_MODEL_CLIP_DURATION_SECONDS,
};
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::editable::{select_kept_clip_id, EditableAnimationClip, SourceClipId};
use thyllore_importer_core::ModelLoadResult;

pub(super) fn register_imported_skeletons(
    load_result: &ModelLoadResult,
    assets: &mut AssetStorage,
) {
    for skeleton in &load_result.skeletons {
        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id: skeleton.id,
            skeleton: skeleton.clone(),
        });
    }
}

/// Returns the clip the timeline should start on, or `None` for a model that cannot animate.
pub(super) fn register_loaded_clips(
    world: &mut World,
    assets: &mut AssetStorage,
    model_entity: Entity,
    model_file: &Path,
    load_result: &ModelLoadResult,
) -> Option<SourceClipId> {
    let model_load = world
        .resource_mut::<ClipLibrary>()
        .begin_model_load(model_entity);
    let requested_clip_name = world
        .get_component::<ModelClipRequest>(model_entity)
        .map(|request| request.clip_name.clone());
    world.remove_component::<ModelClipRequest>(model_entity);
    let brought_clips = BroughtClips {
        model_file,
        load_result,
        model_load,
        requested_clip_name: requested_clip_name.as_deref(),
    };

    let first_brought_clip_id = register_clips_to_library(world, assets, &brought_clips);
    let start_clip_id = match first_brought_clip_id {
        Some(first_clip_id) => Some(first_clip_id),
        None if load_result.skeletons.is_empty() => None,
        None => Some(select_clip_of_model_without_animation(
            world,
            assets,
            model_entity,
        )),
    };
    let reloaded_clips = world
        .resource_mut::<ClipLibrary>()
        .take_reloaded_model_clips(model_entity);
    rebind_history_to_model_clips(world, &reloaded_clips);
    restore_awaited_clip_schedules(world, model_entity, &reloaded_clips);

    start_clip_id
}

fn select_clip_of_model_without_animation(
    world: &mut World,
    assets: &mut AssetStorage,
    model_entity: Entity,
) -> SourceClipId {
    match select_kept_clip(world, model_entity) {
        Some(kept_clip_id) => kept_clip_id,
        None => register_empty_editable_clip(world, assets, model_entity),
    }
}

/// The edit history names the clips the model's release took by the ids they had before it; the
/// model has every clip of this load by now, the one it is given without animation included.
fn rebind_history_to_model_clips(
    world: &World,
    reloaded_clips: &[(SourceClipId, Option<SourceClipId>)],
) {
    if reloaded_clips.is_empty() {
        return;
    }

    if let Some(mut edit_history) = world.get_resource_mut::<EditHistory>() {
        rebind_released_clips(&mut edit_history, reloaded_clips);
    }
}

/// The clips one load of a model file brings, and the one the scene asked the model to play.
struct BroughtClips<'a> {
    model_file: &'a Path,
    load_result: &'a ModelLoadResult,
    model_load: ModelLoad,
    requested_clip_name: Option<&'a str>,
}

/// A user clip another entity plays holds that entity's bone ids, so the model does not take it over.
fn select_kept_clip(world: &mut World, model_entity: Entity) -> Option<SourceClipId> {
    let kept_clip_id = {
        let library = world.resource::<ClipLibrary>();
        let is_free_user_clip = |clip_id: &SourceClipId| {
            !library.is_model_clip(*clip_id)
                && find_clip_scheduler(world, *clip_id)
                    .is_none_or(|scheduler| scheduler == model_entity)
        };
        let selected = world
            .resource::<TimelineState>()
            .current_clip_id
            .filter(is_free_user_clip);
        select_kept_clip_id(
            selected,
            library.all_clip_ids().copied().filter(is_free_user_clip),
        )?
    };

    let clip_duration = world
        .resource::<ClipLibrary>()
        .get(kept_clip_id)
        .map(|c| c.duration)
        .unwrap_or(0.0);
    let mut timeline_state = world.resource_mut::<TimelineState>();
    timeline_state.current_clip_id = Some(kept_clip_id);
    timeline_apply_fit_zoom(&mut timeline_state, clip_duration);
    log!(
        "Model has no animations; timeline keeps clip {} from the library",
        kept_clip_id
    );

    Some(kept_clip_id)
}

/// The clips of a humanoid model are stored in the standard space, so they play on any humanoid model.
fn import_editable_clips(
    world: &World,
    model_file: &Path,
    load_result: &ModelLoadResult,
) -> Vec<EditableAnimationClip> {
    let bone_names: std::collections::HashMap<u32, String> = load_result
        .skeletons
        .iter()
        .flat_map(|skeleton| skeleton.bones.iter().map(|b| (b.id, b.name.clone())))
        .collect();
    let editable_clips = load_result
        .clips
        .iter()
        .map(|clip| thyllore_anim_core::editable::clip_from_animation(0, clip, &bone_names));

    let Some(skeleton) = load_result.skeletons.first() else {
        return editable_clips.collect();
    };
    let imported = load_result
        .vrm_humanoid
        .as_ref()
        .and_then(vrm_humanoid_to_mapping);
    let Some(rig) = build_humanoid_rig(model_file, skeleton, imported.as_ref()) else {
        return editable_clips.collect();
    };

    let fps = world
        .resource::<TimelineState>()
        .snap_settings
        .frame_rate
        .round() as u32;
    editable_clips
        .map(|editable| convert_clip_to_standard_space(&editable, skeleton, &rig, fps))
        .collect()
}

fn register_clips_to_library(
    world: &mut World,
    assets: &mut AssetStorage,
    brought_clips: &BroughtClips,
) -> Option<SourceClipId> {
    let editable_clips =
        import_editable_clips(world, brought_clips.model_file, brought_clips.load_result);

    let mut model_clips: Vec<(SourceClipId, String)> = Vec::new();
    {
        let mut clip_library = world.resource_mut::<ClipLibrary>();
        for editable in editable_clips {
            let clip_name = editable.name.clone();
            let editable_id =
                clip_library_register_and_activate(&mut clip_library, assets, editable);
            log!(
                "Registered clip '{}' (source_id={})",
                clip_name,
                editable_id,
            );
            clip_library.adopt_model_clip(editable_id, brought_clips.model_load);
            model_clips.push((editable_id, clip_name));
        }
    }

    let (editable_id, clip_duration) = {
        let clip_library = world.resource::<ClipLibrary>();
        let editable_id = select_start_clip(
            &clip_library,
            &model_clips,
            brought_clips.requested_clip_name,
        )?;
        let clip_duration = clip_library
            .get(editable_id)
            .map(|c| c.duration)
            .unwrap_or(0.0);
        (editable_id, clip_duration)
    };
    let keeps_user = keeps_selected_user_clip(world);
    let mut timeline_state = world.resource_mut::<TimelineState>();
    if !keeps_user {
        timeline_state.current_clip_id = Some(editable_id);
        timeline_apply_fit_zoom(&mut timeline_state, clip_duration);
    }
    log!("Set timeline current_clip_id to {}", editable_id);

    Some(editable_id)
}

/// The clip the scene named when the model brought it, otherwise the model's first animated clip.
fn select_start_clip(
    clip_library: &ClipLibrary,
    model_clips: &[(SourceClipId, String)],
    requested_clip_name: Option<&str>,
) -> Option<SourceClipId> {
    let requested_clip = model_clips
        .iter()
        .find(|(_, clip_name)| requested_clip_name == Some(clip_name.as_str()))
        .map(|(id, _)| *id);
    if requested_clip.is_some() {
        return requested_clip;
    }

    let model_clip_ids: Vec<SourceClipId> = model_clips.iter().map(|(id, _)| *id).collect();
    select_first_animated_clip(clip_library, &model_clip_ids)
}

fn register_empty_editable_clip(
    world: &mut World,
    assets: &mut AssetStorage,
    model_entity: Entity,
) -> SourceClipId {
    let source_id = clip_library_register_empty_model_clip(
        &mut world.resource_mut::<ClipLibrary>(),
        assets,
        model_entity,
    );

    if !keeps_selected_user_clip(world) {
        world.resource_mut::<TimelineState>().current_clip_id = Some(source_id);
    }

    log!(
        "Auto-created empty animation clip 'New Animation' (source_id={}, duration={}s) for model with no animations",
        source_id,
        EMPTY_MODEL_CLIP_DURATION_SECONDS
    );

    source_id
}

/// A batch run plays the loaded model from its start, whatever time the scene was saved at.
pub(super) fn restart_batch_playback(world: &World) {
    let requested_clip_id = match world
        .get_resource::<BatchRun>()
        .and_then(|batch_run| batch_run.playback.clone())
    {
        Some(playback) => playback.clip_id,
        None => return,
    };

    let clip_still_loaded = requested_clip_id.is_some_and(|id| {
        world
            .get_resource::<ClipLibrary>()
            .is_some_and(|library| library.get(id).is_some())
    });
    let clip_id = if clip_still_loaded {
        requested_clip_id
    } else {
        find_best_clip(world)
    };

    let Some(mut timeline) = world.get_resource_mut::<TimelineState>() else {
        return;
    };
    timeline.playing = true;
    timeline.current_time = 0.0;
    if let Some(id) = clip_id {
        timeline.current_clip_id = Some(id);
    }
}

pub(super) fn keeps_selected_user_clip(world: &World) -> bool {
    let (Some(timeline), Some(library)) = (
        world.get_resource::<TimelineState>(),
        world.get_resource::<ClipLibrary>(),
    ) else {
        return false;
    };
    library.is_user_clip_selected(timeline.current_clip_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;
    use thyllore_anim_core::{AnimationClip, Keyframe, Skeleton, TransformChannel};

    const MODEL_FILE: &str = "model.fbx";

    fn model_bringing(clips: &[AnimationClip], assets: &AssetStorage) -> ModelLoadResult {
        ModelLoadResult {
            clips: clips.to_vec(),
            skeletons: assets
                .skeletons
                .values()
                .map(|skeleton_asset| skeleton_asset.skeleton.clone())
                .collect(),
            ..ModelLoadResult::default()
        }
    }

    fn register_loaded_clips_of(
        world: &mut World,
        assets: &mut AssetStorage,
        model_file: &Path,
        clips: &[AnimationClip],
    ) -> Option<SourceClipId> {
        let model_entity = world.spawn();
        register_clips_loaded_by(world, assets, model_entity, model_file, clips)
    }

    fn register_clips_loaded_by(
        world: &mut World,
        assets: &mut AssetStorage,
        model_entity: Entity,
        model_file: &Path,
        clips: &[AnimationClip],
    ) -> Option<SourceClipId> {
        let load_result = model_bringing(clips, assets);
        register_loaded_clips(world, assets, model_entity, model_file, &load_result)
    }

    #[test]
    fn model_load_keeps_a_selected_user_clip() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(ClipLibrary::default());
        world.insert_resource(TimelineState::default());

        let user_clip = EditableAnimationClip::new(0, "user".to_string());
        let user_source_id = {
            let mut clip_library = world.resource_mut::<ClipLibrary>();
            clip_library_register_and_activate(&mut clip_library, &mut assets, user_clip)
        };

        world.resource_mut::<TimelineState>().current_clip_id = Some(user_source_id);

        let model_entity = world.spawn();
        register_empty_editable_clip(&mut world, &mut assets, model_entity);

        assert_eq!(
            world.resource::<TimelineState>().current_clip_id,
            Some(user_source_id)
        );
    }

    #[test]
    fn model_load_with_clips_keeps_a_selected_user_clip() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(ClipLibrary::default());
        world.insert_resource(TimelineState::default());

        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id: 0,
            skeleton: Skeleton::default(),
        });

        let user_clip = EditableAnimationClip::new(0, "user".to_string());
        let user_source_id = {
            let mut clip_library = world.resource_mut::<ClipLibrary>();
            clip_library_register_and_activate(&mut clip_library, &mut assets, user_clip)
        };

        world.resource_mut::<TimelineState>().current_clip_id = Some(user_source_id);

        let loaded_clips: Vec<AnimationClip> = vec![AnimationClip::new("fbx")];
        register_loaded_clips_of(
            &mut world,
            &mut assets,
            Path::new(MODEL_FILE),
            &loaded_clips,
        );

        assert_eq!(
            world.resource::<TimelineState>().current_clip_id,
            Some(user_source_id)
        );
    }

    #[test]
    fn humanoid_model_clips_are_stored_by_role_before_the_model_entity_exists() {
        use crate::ecs::systems::humanoid_rig_systems::{
            copy_test_humanoid_fixture, test_humanoid_world,
        };

        let fixture_dir = tempfile::tempdir().expect("temp dir");
        let (model_file, _) = copy_test_humanoid_fixture(fixture_dir.path());
        let (_, mut assets) = test_humanoid_world(&model_file);
        let mut world = World::new();
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(TimelineState::default());
        let mut animated_take = AnimationClip::new("take");
        animated_take.duration = 0.1;
        animated_take.add_channel(
            0,
            TransformChannel {
                rotation: vec![Keyframe::new(0.0, Quat::IDENTITY)],
                ..Default::default()
            },
        );
        let loaded_clips = vec![AnimationClip::new("empty take"), animated_take];

        let clip_id = register_loaded_clips_of(&mut world, &mut assets, &model_file, &loaded_clips)
            .expect("start clip");

        let library = world.resource::<ClipLibrary>();
        let start_clip = library.get(clip_id).expect("registered clip");
        assert_eq!(start_clip.name, "take");
        assert!(start_clip
            .tracks
            .values()
            .any(|track| track.bone_name == "Hips"));
    }

    fn world_without_clips() -> (World, AssetStorage) {
        let mut world = World::new();
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(TimelineState::default());
        (world, AssetStorage::default())
    }

    fn spawn_model_requesting_clip(world: &mut World, clip_name: &str) -> Entity {
        let model_entity = world.spawn();
        world.insert_component(
            model_entity,
            ModelClipRequest {
                clip_name: clip_name.to_string(),
            },
        );
        model_entity
    }

    fn current_clip_name(world: &World) -> Option<String> {
        let clip_id = world.resource::<TimelineState>().current_clip_id?;
        let library = world.resource::<ClipLibrary>();
        library.get(clip_id).map(|clip| clip.name.clone())
    }

    #[test]
    fn model_load_selects_the_model_clip_the_scene_named() {
        let (mut world, mut assets) = world_without_clips();
        let model_entity = spawn_model_requesting_clip(&mut world, "run");
        let loaded_clips = vec![AnimationClip::new("walk"), AnimationClip::new("run")];

        let start_clip_id = register_clips_loaded_by(
            &mut world,
            &mut assets,
            model_entity,
            Path::new(MODEL_FILE),
            &loaded_clips,
        );

        assert_eq!(current_clip_name(&world).as_deref(), Some("run"));
        assert_eq!(
            start_clip_id,
            world.resource::<TimelineState>().current_clip_id
        );
        assert!(!world.has_component::<ModelClipRequest>(model_entity));
    }

    #[test]
    fn clips_a_model_brought_leave_with_it_and_not_with_another_model() {
        let (mut world, mut assets) = world_without_clips();
        let staying_model = world.spawn();
        let leaving_model = world.spawn();
        let staying_clip_id = register_clips_loaded_by(
            &mut world,
            &mut assets,
            staying_model,
            Path::new(MODEL_FILE),
            &[AnimationClip::new("walk")],
        )
        .expect("staying clip");
        let leaving_clip_id = register_clips_loaded_by(
            &mut world,
            &mut assets,
            leaving_model,
            Path::new(MODEL_FILE),
            &[AnimationClip::new("walk")],
        )
        .expect("leaving clip");

        let released = world
            .resource_mut::<ClipLibrary>()
            .release_model_clips(leaving_model);

        assert_eq!(released, vec![leaving_clip_id]);
        let library = world.resource::<ClipLibrary>();
        assert_eq!(
            library.model_clip_owner(staying_clip_id),
            Some(staying_model)
        );
        assert!(library.get(leaving_clip_id).is_none());
    }

    #[test]
    fn model_load_starts_on_the_first_clip_when_the_named_one_is_absent() {
        let (mut world, mut assets) = world_without_clips();
        let model_entity = spawn_model_requesting_clip(&mut world, "jump");
        let loaded_clips = vec![AnimationClip::new("walk"), AnimationClip::new("run")];

        register_clips_loaded_by(
            &mut world,
            &mut assets,
            model_entity,
            Path::new(MODEL_FILE),
            &loaded_clips,
        );

        assert_eq!(current_clip_name(&world).as_deref(), Some("walk"));
        assert!(!world.has_component::<ModelClipRequest>(model_entity));
    }

    #[test]
    fn model_load_skips_an_empty_take_for_the_first_animated_clip() {
        use thyllore_anim_core::{Keyframe, TransformChannel};

        let (mut world, mut assets) = world_without_clips();
        let mut animated_clip = AnimationClip::new("jog");
        animated_clip.add_channel(
            0,
            TransformChannel {
                translation: vec![Keyframe::new(0.0, glam::Vec3::X)],
                rotation: Vec::new(),
                scale: Vec::new(),
            },
        );
        let loaded_clips = vec![AnimationClip::new("empty take"), animated_clip];

        register_loaded_clips_of(
            &mut world,
            &mut assets,
            Path::new(MODEL_FILE),
            &loaded_clips,
        );

        assert_eq!(current_clip_name(&world).as_deref(), Some("jog"));
    }

    #[test]
    fn model_load_skips_an_empty_take_for_a_morph_only_clip() {
        use thyllore_anim_core::MorphWeightChannel;

        let (mut world, mut assets) = world_without_clips();
        let mut expression_clip = AnimationClip::new("smile");
        expression_clip.add_morph_channel(MorphWeightChannel {
            source_mesh: "Face".to_string(),
            channel: "Smile".to_string(),
            keyframes: vec![Keyframe::new(0.0, 1.0)],
        });
        let loaded_clips = vec![AnimationClip::new("empty take"), expression_clip];

        register_loaded_clips_of(
            &mut world,
            &mut assets,
            Path::new(MODEL_FILE),
            &loaded_clips,
        );

        assert_eq!(current_clip_name(&world).as_deref(), Some("smile"));
    }

    #[test]
    fn model_without_animations_keeps_library_clip_instead_of_creating_an_empty_one() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(ClipLibrary::default());
        world.insert_resource(TimelineState::default());

        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id: 0,
            skeleton: Skeleton::default(),
        });

        let user_clip = EditableAnimationClip::new(0, "user".to_string());
        let user_source_id = {
            let mut clip_library = world.resource_mut::<ClipLibrary>();
            clip_library_register_and_activate(&mut clip_library, &mut assets, user_clip)
        };

        let first_clip_id =
            register_loaded_clips_of(&mut world, &mut assets, Path::new(MODEL_FILE), &[]);

        assert_eq!(first_clip_id, Some(user_source_id));
        assert_eq!(world.resource::<ClipLibrary>().clip_count(), 1);
        assert_eq!(
            world.resource::<TimelineState>().current_clip_id,
            Some(user_source_id)
        );
    }

    #[test]
    fn model_without_animations_does_not_take_over_a_user_clip_another_entity_plays() {
        use crate::ecs::component::ClipSchedule;
        use crate::ecs::systems::clip_schedule_add_instance;

        let (mut world, mut assets) = world_without_clips();
        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id: 0,
            skeleton: Skeleton::default(),
        });
        let user_clip = EditableAnimationClip::new(0, "user".to_string());
        let played_user_clip_id = clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            &mut assets,
            user_clip,
        );
        let playing_entity = world.spawn();
        let mut schedule = ClipSchedule::new();
        clip_schedule_add_instance(&mut schedule, played_user_clip_id, 1.0);
        world.insert_component(playing_entity, schedule);

        let still_model_clip_id =
            register_loaded_clips_of(&mut world, &mut assets, Path::new(MODEL_FILE), &[]);

        assert!(still_model_clip_id.is_some());
        assert_ne!(still_model_clip_id, Some(played_user_clip_id));
    }

    #[test]
    fn model_without_animations_does_not_play_the_clip_of_another_model() {
        let (mut world, mut assets) = world_without_clips();
        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id: 0,
            skeleton: Skeleton::default(),
        });
        let animated_model_clip_id = register_loaded_clips_of(
            &mut world,
            &mut assets,
            Path::new(MODEL_FILE),
            &[AnimationClip::new("walk")],
        );

        let still_model_clip_id =
            register_loaded_clips_of(&mut world, &mut assets, Path::new(MODEL_FILE), &[]);

        assert!(still_model_clip_id.is_some());
        assert_ne!(still_model_clip_id, animated_model_clip_id);
    }

    #[test]
    fn auto_created_clip_keeps_its_length_after_the_first_key() {
        use thyllore_anim_core::editable::{clip_add_keyframe, clip_recalculate_duration};
        use thyllore_anim_core::editable::{BoneTrack, PropertyType};

        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(ClipLibrary::default());
        world.insert_resource(TimelineState::default());

        let model_entity = world.spawn();
        let source_id = register_empty_editable_clip(&mut world, &mut assets, model_entity);
        let mut library = world.resource_mut::<ClipLibrary>();
        let clip = library.get_mut(source_id).expect("clip registered");
        clip.tracks
            .insert(1, BoneTrack::new(1, "Hips".to_string(), 0));
        clip_add_keyframe(clip, 1, PropertyType::RotationX, 0.5, 10.0);
        clip_recalculate_duration(clip);

        assert!((clip.duration - EMPTY_MODEL_CLIP_DURATION_SECONDS).abs() < f32::EPSILON);
    }

    #[test]
    fn model_without_animations_and_empty_library_creates_an_empty_clip() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(ClipLibrary::default());
        world.insert_resource(TimelineState::default());

        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id: 0,
            skeleton: Skeleton::default(),
        });

        let first_clip_id =
            register_loaded_clips_of(&mut world, &mut assets, Path::new(MODEL_FILE), &[]);

        assert!(first_clip_id.is_some());
        assert_eq!(world.resource::<ClipLibrary>().clip_count(), 1);
    }

    #[test]
    fn a_reload_rebinds_the_history_to_the_clip_a_model_without_animations_is_given() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(ClipLibrary::default());
        world.insert_resource(TimelineState::default());
        world.insert_resource(EditHistory::new(8));
        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id: 0,
            skeleton: Skeleton::default(),
        });
        let model_entity = world.spawn();
        let model_file = Path::new(MODEL_FILE);
        let given_clip_id =
            register_clips_loaded_by(&mut world, &mut assets, model_entity, model_file, &[])
                .expect("given clip");
        let mut edited_schedule = crate::ecs::component::ClipSchedule::new();
        crate::ecs::systems::clip_schedule_add_instance(&mut edited_schedule, given_clip_id, 1.0);
        world
            .resource_mut::<EditHistory>()
            .record(crate::ecs::systems::ClipScheduleEdit::new(
                model_entity,
                edited_schedule,
                "move clip",
            ));

        world
            .resource_mut::<ClipLibrary>()
            .release_model_clips(model_entity);
        let reloaded_clip_id =
            register_clips_loaded_by(&mut world, &mut assets, model_entity, model_file, &[])
                .expect("given clip");

        world.insert_component(model_entity, crate::ecs::component::ClipSchedule::new());
        crate::ecs::systems::edit_history_systems::test_support::apply_history(
            &mut world,
            &mut assets,
            crate::ecs::resource::HistoryCommand::Undo,
        );

        let schedule_after_undo = world
            .get_component::<crate::ecs::component::ClipSchedule>(model_entity)
            .expect("schedule");
        assert_ne!(reloaded_clip_id, given_clip_id);
        assert_eq!(schedule_after_undo.instances[0].source_id, reloaded_clip_id);
    }

    #[test]
    fn model_load_replaces_a_selected_model_clip() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(ClipLibrary::default());
        world.insert_resource(TimelineState::default());

        let model_clip = EditableAnimationClip::new(0, "model".to_string());
        let model_source_id = {
            let mut clip_library = world.resource_mut::<ClipLibrary>();
            let id = clip_library_register_and_activate(&mut clip_library, &mut assets, model_clip);
            clip_library.adopt_model_clips_for_test([id]);
            id
        };

        world.resource_mut::<TimelineState>().current_clip_id = Some(model_source_id);

        let model_entity = world.spawn();
        register_empty_editable_clip(&mut world, &mut assets, model_entity);

        assert_ne!(
            world.resource::<TimelineState>().current_clip_id,
            Some(model_source_id)
        );
    }
}
