use crate::ecs::resource::{ClipLibrary, TimelineState};
use crate::ecs::systems::clip_library_clip_names;
use crate::ecs::systems::timeline::timeline_apply_fit_zoom;
use crate::ecs::world::World;
use crate::hooks::scene::{decode_scene_value, encode_scene_value, SceneValue};
use crate::hooks::scene_resource::SceneResourceHook;
use crate::scene::find_scene_clip_file;
use thyllore_anim_core::editable::SourceClipId;

/// Persisted timeline state: a selected user clip is named by its file; a scene opens stopped.
/// A model's own clip is restored by the model entity that plays it, not by the timeline.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct TimelineSceneRecord {
    pub current_time: f32,
    pub looping: bool,
    pub speed: f32,
    pub current_clip_file: Option<String>,
}

impl thyllore_scene_core::SceneComponent for TimelineSceneRecord {
    const TYPE_KEY: &'static str = "timeline";
    const PERSISTED_FIELDS: &'static [&'static str] =
        &["current_time", "looping", "speed", "current_clip_file"];
}

inventory::submit! { TIMELINE_SCENE_RESOURCE }

const TIMELINE_SCENE_RESOURCE: SceneResourceHook = SceneResourceHook {
    type_key: <TimelineSceneRecord as thyllore_scene_core::SceneComponent>::TYPE_KEY,
    capture: capture_timeline_scene_record,
    apply: apply_timeline_scene_record,
};

fn capture_timeline_scene_record(world: &World) -> Option<SceneValue> {
    let timeline = world.get_resource::<TimelineState>()?;
    let current_clip_file = timeline
        .current_clip_id
        .and_then(|clip_id| find_user_clip_file(world, clip_id));

    encode_scene_value(&TimelineSceneRecord {
        current_time: timeline.current_time,
        looping: timeline.looping,
        speed: timeline.speed,
        current_clip_file,
    })
    .ok()
}

fn find_user_clip_file(world: &World, clip_id: SourceClipId) -> Option<String> {
    let library = world.get_resource::<ClipLibrary>()?;
    if library.is_model_clip(clip_id) {
        return None;
    }

    find_scene_clip_file(world, library.get(clip_id)?)
}

fn apply_timeline_scene_record(world: &mut World, value: &SceneValue) -> anyhow::Result<()> {
    let record: TimelineSceneRecord = decode_scene_value(value)?;
    let library_clip = record
        .current_clip_file
        .as_deref()
        .and_then(|scene_file| find_library_clip(world, scene_file));
    if let (None, Some(scene_file)) = (&library_clip, &record.current_clip_file) {
        log_warn!("scene selects clip file {scene_file}, which is not loaded");
    }

    let Some(mut timeline) = world.get_resource_mut::<TimelineState>() else {
        anyhow::bail!("TimelineState resource missing");
    };
    timeline.current_time = record.current_time;
    timeline.looping = record.looping;
    timeline.speed = record.speed;

    if let Some((clip_id, clip_duration)) = library_clip {
        timeline.current_clip_id = Some(clip_id);
        timeline_apply_fit_zoom(&mut timeline, clip_duration);
    }
    Ok(())
}

fn find_library_clip(world: &World, scene_file: &str) -> Option<(SourceClipId, f32)> {
    let library = world.get_resource::<ClipLibrary>()?;
    let clip_id = clip_library_clip_names(&library)
        .into_iter()
        .map(|(clip_id, _)| clip_id)
        .filter(|clip_id| !library.is_model_clip(*clip_id))
        .find(|clip_id| {
            library
                .get(*clip_id)
                .and_then(|clip| find_scene_clip_file(world, clip))
                .as_deref()
                == Some(scene_file)
        })?;

    library.get(clip_id).map(|clip| (clip_id, clip.duration))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::AssetStorage;
    use crate::ecs::resource::ZoomFit;
    use crate::ecs::systems::clip_library_register_and_activate;
    use thyllore_anim_core::editable::EditableAnimationClip;

    const USER_CLIP_SCENE_FILE: &str = "animations/user.anim.ron";

    fn world_with_user_clip(clip_name: &str) -> (World, SourceClipId) {
        let mut world = World::new();
        let mut library = ClipLibrary::new();
        let mut clip = EditableAnimationClip::new(0, clip_name.to_string());
        clip.duration = 2.0;
        clip.source_path = Some(format!("assets/{USER_CLIP_SCENE_FILE}"));
        let clip_id =
            clip_library_register_and_activate(&mut library, &mut AssetStorage::new(), clip);
        world.insert_resource(library);
        world.insert_resource(TimelineState::new());
        (world, clip_id)
    }

    fn register_model_clip(world: &mut World, clip_file: &str) -> SourceClipId {
        let model_entity = world.spawn();
        let mut library = world.resource_mut::<ClipLibrary>();
        let mut clip = EditableAnimationClip::new(0, "take".to_string());
        clip.source_path = Some(format!("assets/{clip_file}"));
        let clip_id =
            clip_library_register_and_activate(&mut library, &mut AssetStorage::new(), clip);
        library.adopt_clip_of_model(clip_id, model_entity);
        clip_id
    }

    fn record_selecting_user_file() -> SceneValue {
        encode_scene_value(&TimelineSceneRecord {
            current_time: 0.5,
            looping: true,
            speed: 1.0,
            current_clip_file: Some(USER_CLIP_SCENE_FILE.to_string()),
        })
        .expect("encode")
    }

    fn captured_record(world: &World) -> TimelineSceneRecord {
        let value = capture_timeline_scene_record(world).expect("capture");
        decode_scene_value(&value).expect("decode")
    }

    #[test]
    fn user_clip_is_selected_by_its_file_and_waits_for_the_window_width_to_fit() {
        let (mut world, clip_id) = world_with_user_clip("user");

        apply_timeline_scene_record(&mut world, &record_selecting_user_file()).expect("apply");

        let timeline = world.resource::<TimelineState>();
        assert_eq!(timeline.current_clip_id, Some(clip_id));
        assert_eq!(timeline.zoom_fit, ZoomFit::AwaitingVisibleWidth);
    }

    #[test]
    fn clip_file_that_is_not_loaded_leaves_the_selection_as_it_was() {
        let mut world = World::new();
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(TimelineState::new());

        apply_timeline_scene_record(&mut world, &record_selecting_user_file()).expect("apply");

        assert_eq!(world.resource::<TimelineState>().current_clip_id, None);
    }

    #[test]
    fn model_clip_is_not_selected_for_a_user_clip_of_the_same_file() {
        let mut world = World::new();
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(TimelineState::new());
        register_model_clip(&mut world, USER_CLIP_SCENE_FILE);

        apply_timeline_scene_record(&mut world, &record_selecting_user_file()).expect("apply");

        assert_eq!(world.resource::<TimelineState>().current_clip_id, None);
    }

    #[test]
    fn captured_record_names_a_user_clip_by_its_file() {
        let (world, clip_id) = world_with_user_clip("user");
        world.resource_mut::<TimelineState>().current_clip_id = Some(clip_id);

        let record = captured_record(&world);

        assert_eq!(
            record.current_clip_file.as_deref(),
            Some(USER_CLIP_SCENE_FILE)
        );
    }

    #[test]
    fn captured_record_does_not_name_a_selected_model_clip() {
        let (mut world, _) = world_with_user_clip("take");
        let model_clip_id = register_model_clip(&mut world, "animations/model.anim.ron");
        world.resource_mut::<TimelineState>().current_clip_id = Some(model_clip_id);

        let record = captured_record(&world);

        assert_eq!(record.current_clip_file, None);
    }

    #[derive(serde::Serialize)]
    struct RecordWithPlayingFlag {
        current_time: f32,
        playing: bool,
        looping: bool,
        speed: f32,
        current_clip_file: Option<String>,
    }

    #[test]
    fn scene_saved_while_playing_opens_stopped() {
        let (mut world, _) = world_with_user_clip("user");
        let saved_while_playing = encode_scene_value(&RecordWithPlayingFlag {
            current_time: 0.5,
            playing: true,
            looping: true,
            speed: 1.0,
            current_clip_file: None,
        })
        .expect("encode");

        apply_timeline_scene_record(&mut world, &saved_while_playing).expect("apply");

        let timeline = world.resource::<TimelineState>();
        assert!(!timeline.playing);
        assert_eq!(timeline.current_time, 0.5);
    }

    #[test]
    fn applying_a_record_keeps_the_running_playback() {
        let (mut world, _) = world_with_user_clip("user");
        world.resource_mut::<TimelineState>().playing = true;

        apply_timeline_scene_record(&mut world, &record_selecting_user_file()).expect("apply");

        assert!(world.resource::<TimelineState>().playing);
    }
}
