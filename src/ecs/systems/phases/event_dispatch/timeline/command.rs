use crate::asset::AssetStorage;
use crate::ecs::component::ClipSchedule;
use crate::ecs::events::UiCommand;
use crate::ecs::resource::{
    ClipLibrary, ClipPreview, CurveTrackRef, SelectedKeyframe, SelectionModifier, ShownClip,
    TimelineState,
};
use crate::ecs::systems::model_load_systems::find_active_model_entity;
use crate::ecs::systems::timeline::{
    timeline_apply_selection, timeline_select_clip, timeline_set_keyframe_selection,
    timeline_toggle_track_expanded, timeline_zoom_in, timeline_zoom_out,
};
use crate::ecs::systems::{
    clip_schedule_switch_source, discard_pending_transform_edits, note_edit,
};
use crate::ecs::world::World;
use thyllore_anim_core::editable::{
    BezierHandle, CurveExtrapolation, InterpolationType, KeyframeId, PropertyType, SourceClipId,
    TangentContinuity, TangentType, TangentWeightMode,
};
use thyllore_anim_core::BoneId;
use thyllore_vulkan_core::resource::GraphicsResources;

use super::bone_set_key::dispatch_bone_set_key_events;
use super::clipboard::dispatch_keyframe_clipboard_events;
use super::curve_buffer::dispatch_curve_buffer_events;
use super::keyframe::apply_keyframe_edits;
use super::tangent::apply_tangent_edits;
use crate::ecs::systems::timeline::keyframe_edit::{ExtrapolationEnd, KeyframeMove};

#[derive(Clone, Debug, thyllore_history_core::EditLabel)]
pub enum TimelineEvent {
    #[edit_label("Discard un-keyed poses")]
    Play,
    Pause,
    Stop,
    SetTime(f32),
    SetSpeed(f32),
    ToggleLoop,
    SelectClip(SourceClipId),
    ToggleTrack(BoneId),
    ExpandTrack(BoneId),
    CollapseTrack(BoneId),
    SelectKeyframe {
        track: CurveTrackRef,
        property_type: PropertyType,
        keyframe_id: KeyframeId,
        modifier: SelectionModifier,
    },
    AddKeyframe {
        track: CurveTrackRef,
        property_type: PropertyType,
        time: f32,
        value: f32,
    },
    InsertKeyframeOnCurve {
        track: CurveTrackRef,
        property_type: PropertyType,
        time: f32,
    },
    DeleteSelectedKeyframes,
    MoveSelectedKeyframes {
        time_delta: f32,
    },
    SetKeyframeSelection {
        keyframes: Vec<SelectedKeyframe>,
        modifier: SelectionModifier,
    },
    DeleteKeyframe {
        track: CurveTrackRef,
        property_type: PropertyType,
        keyframe_id: KeyframeId,
    },
    MoveKeyframes {
        moves: Vec<KeyframeMove>,
    },
    SetKeyframeInterpolation {
        track: CurveTrackRef,
        property_type: PropertyType,
        keyframe_id: KeyframeId,
        interpolation: InterpolationType,
    },
    SetKeyframeTangent {
        track: CurveTrackRef,
        property_type: PropertyType,
        keyframe_id: KeyframeId,
        in_tangent: BezierHandle,
        out_tangent: BezierHandle,
    },
    SetTangentType {
        track: CurveTrackRef,
        property_type: PropertyType,
        keyframe_id: KeyframeId,
        tangent_type: TangentType,
    },
    SetTangentWeightMode {
        track: CurveTrackRef,
        property_type: PropertyType,
        keyframe_id: KeyframeId,
        weight_mode: TangentWeightMode,
    },
    SetTangentContinuity {
        track: CurveTrackRef,
        property_type: PropertyType,
        keyframe_id: KeyframeId,
        continuity: TangentContinuity,
    },
    SetSnapToFrame(bool),
    SetSnapToKey(bool),
    SetFrameRate(f32),
    CopyKeyframes,
    PasteKeyframes {
        paste_time: f32,
    },
    MirrorPaste {
        paste_time: f32,
    },
    CaptureBuffer,
    SwapBuffer,
    #[edit_label("Set bone key")]
    BoneSetKey,
    ZoomIn {
        max_zoom: f32,
    },
    ZoomOut {
        min_zoom: f32,
    },
    SetPreview(ClipPreview),
    SetCurveExtrapolation {
        track: CurveTrackRef,
        property_type: PropertyType,
        end: ExtrapolationEnd,
        mode: CurveExtrapolation,
    },
}

impl UiCommand for TimelineEvent {
    fn apply(self: Box<Self>, world: &mut World, assets: &mut AssetStorage, _: &GraphicsResources) {
        let events = [*self];
        dispatch_timeline_events(&events, world, assets);
        dispatch_keyframe_clipboard_events(&events, world);
        dispatch_curve_buffer_events(&events, world);
    }
}

pub(super) fn dispatch_timeline_events(
    events: &[TimelineEvent],
    world: &mut World,
    assets: &AssetStorage,
) {
    let clip_shown_before = world.resource::<TimelineState>().current_clip_id;
    apply_clip_edits(events, world);

    for event in events {
        match event {
            TimelineEvent::SelectClip(source_id) => {
                schedule_selected_clip(world, *source_id, clip_shown_before)
            }
            TimelineEvent::Play => discard_pending_transform_edits(world, assets),
            _ => {}
        }
    }

    dispatch_bone_set_key_events(events, world, assets);
}

fn apply_clip_edits(events: &[TimelineEvent], world: &mut World) {
    let mut timeline_state = world.resource_mut::<TimelineState>();
    let mut clip_library = world.resource_mut::<ClipLibrary>();
    apply_timeline_events(events, &mut timeline_state, &mut clip_library);
}

/// A selection that changes what a model plays is an edit, and its undo and redo show the clip the model
/// plays on their side; one that changes no schedule only changes the view.
fn schedule_selected_clip(
    world: &mut World,
    source_id: SourceClipId,
    clip_shown_before: Option<SourceClipId>,
) {
    if retarget_model_schedule(world, source_id) {
        let clip_shown_after = world.resource::<TimelineState>().current_clip_id;
        note_edit(
            world,
            ShownClip::across(clip_shown_before, clip_shown_after, "Select clip"),
        );
    }
}

/// Schedules the selected clip on the model whose file brought it, otherwise on the model the editor
/// works on; true when a schedule changed.
fn retarget_model_schedule(world: &mut World, source_id: SourceClipId) -> bool {
    let (duration, clip_owner) = {
        let clip_library = world.resource::<ClipLibrary>();
        let duration = clip_library
            .get(source_id)
            .map_or(1.0, |clip| clip.duration);
        (duration, clip_library.model_clip_owner(source_id))
    };

    let Some(model_entity) = clip_owner.or_else(|| find_active_model_entity(world)) else {
        return false;
    };
    let Some(schedule) = world.get_component_mut::<ClipSchedule>(model_entity) else {
        return false;
    };
    let schedule_before = schedule.clone();

    clip_schedule_switch_source(schedule, source_id, duration);
    *schedule != schedule_before
}

/// Applies the transport, view and clip edits; true when the active clip changed.
pub(super) fn apply_timeline_events(
    events: &[TimelineEvent],
    timeline_state: &mut TimelineState,
    clip_library: &mut ClipLibrary,
) -> bool {
    for event in events {
        apply_view_event(event, timeline_state, clip_library);
    }

    let keyframes_modified = apply_keyframe_edits(events, timeline_state, clip_library);
    let tangents_modified = apply_tangent_edits(events, timeline_state, clip_library);
    keyframes_modified || tangents_modified
}

fn apply_view_event(
    event: &TimelineEvent,
    timeline_state: &mut TimelineState,
    clip_library: &ClipLibrary,
) {
    match event {
        TimelineEvent::Play => timeline_state.playing = true,
        TimelineEvent::Pause => timeline_state.playing = false,
        TimelineEvent::Stop => {
            timeline_state.playing = false;
            timeline_state.current_time = 0.0;
        }
        TimelineEvent::SetTime(time) => {
            timeline_state.playing = false;
            timeline_state.set_time(*time);
        }
        TimelineEvent::SetSpeed(speed) => timeline_state.speed = *speed,
        TimelineEvent::ToggleLoop => timeline_state.looping = !timeline_state.looping,
        TimelineEvent::SelectClip(clip_id) => {
            timeline_select_clip(timeline_state, clip_library, *clip_id);
        }
        TimelineEvent::ToggleTrack(bone_id) => {
            timeline_toggle_track_expanded(timeline_state, *bone_id);
        }
        TimelineEvent::ExpandTrack(bone_id) => timeline_state.expand_track(*bone_id),
        TimelineEvent::CollapseTrack(bone_id) => timeline_state.collapse_track(*bone_id),
        TimelineEvent::SelectKeyframe {
            track,
            property_type,
            keyframe_id,
            modifier,
        } => {
            let selected = SelectedKeyframe::new(*track, *property_type, *keyframe_id);
            timeline_apply_selection(timeline_state, selected, *modifier);
        }
        TimelineEvent::SetKeyframeSelection {
            keyframes,
            modifier,
        } => {
            timeline_set_keyframe_selection(timeline_state, keyframes, *modifier);
        }
        TimelineEvent::SetSnapToFrame(enabled) => {
            timeline_state.snap_settings.snap_to_frame = *enabled;
        }
        TimelineEvent::SetSnapToKey(enabled) => {
            timeline_state.snap_settings.snap_to_key = *enabled;
        }
        TimelineEvent::SetFrameRate(rate) => {
            timeline_state.snap_settings.frame_rate = *rate;
        }
        TimelineEvent::ZoomIn { max_zoom } => timeline_zoom_in(timeline_state, *max_zoom),
        TimelineEvent::ZoomOut { min_zoom } => timeline_zoom_out(timeline_state, *min_zoom),
        TimelineEvent::SetPreview(preview) => timeline_state.preview = *preview,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resource::EntitySelection;
    use crate::ecs::systems::clip_library_register_and_activate;
    use crate::ecs::systems::find_entity_clip_id;
    use crate::ecs::systems::model_load_systems::spawn_loaded_model_for_test;
    use crate::ecs::systems::scalar_clip_systems::test_support::spawn_probe_with_clip;
    use crate::ecs::world::Entity;
    use crate::scene::world_with_scene_hooks;
    use thyllore_anim_core::editable::{ClipInstance, EditableAnimationClip};

    #[test]
    fn timeline_select_clip_leaves_scalar_schedule_untouched() {
        let mut world = World::new();
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(TimelineState::new());
        let mut assets = AssetStorage::new();

        let probe = spawn_probe_with_clip(&mut world, &mut assets, "Probe");
        let probe_clip = find_entity_clip_id(&world, probe).expect("probe clip");

        let model = world.spawn();
        let model_clip = {
            let mut lib = world.resource_mut::<ClipLibrary>();
            let clip = EditableAnimationClip::new(0, "model_clip".to_string());
            clip_library_register_and_activate(&mut lib, &mut assets, clip)
        };
        let mut model_schedule = ClipSchedule::new();
        model_schedule
            .instances
            .push(ClipInstance::new(1, model_clip, 1.5));
        world.insert_component(model, model_schedule);

        world
            .get_component_mut::<ClipSchedule>(probe)
            .unwrap()
            .instances[0]
            .clip_out = 3.0;

        dispatch_timeline_events(
            &[TimelineEvent::SelectClip(probe_clip)],
            &mut world,
            &assets,
        );
        let inst = world
            .get_component::<ClipSchedule>(probe)
            .unwrap()
            .first_instance()
            .cloned()
            .unwrap();
        assert!(
            (inst.clip_out - 3.0).abs() < 1e-6,
            "scalar clip trim must survive double-click select"
        );

        dispatch_timeline_events(
            &[TimelineEvent::SelectClip(model_clip)],
            &mut world,
            &assets,
        );
        let inst = world
            .get_component::<ClipSchedule>(probe)
            .unwrap()
            .first_instance()
            .cloned()
            .unwrap();
        assert_eq!(inst.source_id, probe_clip);
        assert!((inst.clip_out - 3.0).abs() < 1e-6);
    }

    fn register_clip(world: &World, assets: &mut AssetStorage, name: &str) -> SourceClipId {
        let clip = EditableAnimationClip::new(0, name.to_string());
        clip_library_register_and_activate(&mut world.resource_mut::<ClipLibrary>(), assets, clip)
    }

    fn spawn_model_playing(world: &mut World, model_file: &str, clip_id: SourceClipId) -> Entity {
        let model = spawn_loaded_model_for_test(world, model_file);
        let mut schedule = ClipSchedule::new();
        schedule.instances.push(ClipInstance::new(1, clip_id, 1.0));
        world.insert_component(model, schedule);
        model
    }

    fn played_clip(world: &World, model: Entity) -> SourceClipId {
        world
            .get_component::<ClipSchedule>(model)
            .and_then(|schedule| schedule.first_instance())
            .map(|instance| instance.source_id)
            .expect("scheduled clip")
    }

    struct TwoModels {
        world: World,
        assets: AssetStorage,
        first_model: Entity,
        second_model: Entity,
        first_clip: SourceClipId,
        second_clip: SourceClipId,
    }

    fn two_models_playing_their_own_clips() -> TwoModels {
        let mut world = world_with_scene_hooks();
        world.insert_resource(TimelineState::new());
        let mut assets = AssetStorage::new();

        let first_clip = register_clip(&world, &mut assets, "first");
        let second_clip = register_clip(&world, &mut assets, "second");
        let first_model = spawn_model_playing(&mut world, "first.fbx", first_clip);
        let second_model = spawn_model_playing(&mut world, "second.fbx", second_clip);

        TwoModels {
            world,
            assets,
            first_model,
            second_model,
            first_clip,
            second_clip,
        }
    }

    fn select_entity(world: &mut World, entity: Entity) {
        world.insert_resource(EntitySelection {
            selected_entity: Some(entity),
            ..Default::default()
        });
    }

    #[test]
    fn selected_user_clip_is_scheduled_on_the_active_model_only() {
        let mut scene = two_models_playing_their_own_clips();
        let user_clip = register_clip(&scene.world, &mut scene.assets, "user");
        select_entity(&mut scene.world, scene.second_model);

        dispatch_timeline_events(
            &[TimelineEvent::SelectClip(user_clip)],
            &mut scene.world,
            &scene.assets,
        );

        assert_eq!(
            played_clip(&scene.world, scene.first_model),
            scene.first_clip
        );
        assert_eq!(played_clip(&scene.world, scene.second_model), user_clip);
    }

    #[test]
    fn selected_model_clip_is_scheduled_on_the_model_that_brought_it() {
        let mut scene = two_models_playing_their_own_clips();
        let brought_clip = register_clip(&scene.world, &mut scene.assets, "brought");
        scene
            .world
            .resource_mut::<ClipLibrary>()
            .adopt_clip_of_model(brought_clip, scene.first_model);
        select_entity(&mut scene.world, scene.second_model);

        dispatch_timeline_events(
            &[TimelineEvent::SelectClip(brought_clip)],
            &mut scene.world,
            &scene.assets,
        );

        assert_eq!(played_clip(&scene.world, scene.first_model), brought_clip);
        assert_eq!(
            played_clip(&scene.world, scene.second_model),
            scene.second_clip
        );
    }

    #[test]
    fn selected_user_clip_is_scheduled_nowhere_without_an_active_model() {
        let mut scene = two_models_playing_their_own_clips();
        let user_clip = register_clip(&scene.world, &mut scene.assets, "user");
        scene.world.insert_resource(EntitySelection::default());

        dispatch_timeline_events(
            &[TimelineEvent::SelectClip(user_clip)],
            &mut scene.world,
            &scene.assets,
        );

        assert_eq!(
            played_clip(&scene.world, scene.first_model),
            scene.first_clip
        );
        assert_eq!(
            played_clip(&scene.world, scene.second_model),
            scene.second_clip
        );
    }

    fn select_clip_as_an_edit(scene: &mut TwoModels, clip_id: SourceClipId) {
        use crate::ecs::systems::run_edit_scope;

        let assets = &scene.assets;
        run_edit_scope(&mut scene.world, "Select clip", |world| {
            dispatch_timeline_events(&[TimelineEvent::SelectClip(clip_id)], world, assets)
        });
    }

    fn shown_clip(world: &World) -> Option<SourceClipId> {
        world.resource::<TimelineState>().current_clip_id
    }

    fn two_models_with_an_edit_history() -> TwoModels {
        use crate::ecs::resource::{EditHistory, HistoryQueue, UiToast};

        let mut scene = two_models_playing_their_own_clips();
        scene.world.insert_resource(EditHistory::new(8));
        scene.world.insert_resource(HistoryQueue::default());
        scene.world.insert_resource(UiToast::default());

        scene
    }

    #[test]
    fn undoing_a_clip_selection_shows_the_clip_the_model_plays_again() {
        use crate::ecs::resource::{EditHistory, HistoryCommand};
        use crate::ecs::systems::edit_history_systems::test_support::apply_history;

        let mut scene = two_models_with_an_edit_history();
        let user_clip = register_clip(&scene.world, &mut scene.assets, "user");
        let played_clip_id = scene.second_clip;
        select_entity(&mut scene.world, scene.second_model);
        select_clip_as_an_edit(&mut scene, played_clip_id);
        let is_showing_the_played_clip_an_edit = scene.world.resource::<EditHistory>().can_undo();

        select_clip_as_an_edit(&mut scene, user_clip);
        let shown_after_selection = shown_clip(&scene.world);
        apply_history(&mut scene.world, &mut scene.assets, HistoryCommand::Undo);

        assert!(!is_showing_the_played_clip_an_edit);
        assert_eq!(shown_after_selection, Some(user_clip));
        assert_eq!(shown_clip(&scene.world), Some(played_clip_id));
        assert_eq!(
            played_clip(&scene.world, scene.second_model),
            played_clip_id
        );
    }

    #[test]
    fn redoing_a_clip_selection_shows_the_selected_clip_whatever_was_shown_before_the_undo() {
        use crate::ecs::resource::HistoryCommand;
        use crate::ecs::systems::edit_history_systems::test_support::apply_history;

        let mut scene = two_models_with_an_edit_history();
        let user_clip = register_clip(&scene.world, &mut scene.assets, "user");
        let clip_the_other_model_plays = scene.second_clip;
        scene
            .world
            .resource_mut::<ClipLibrary>()
            .adopt_clip_of_model(clip_the_other_model_plays, scene.second_model);
        select_entity(&mut scene.world, scene.first_model);
        select_clip_as_an_edit(&mut scene, user_clip);
        select_clip_as_an_edit(&mut scene, clip_the_other_model_plays);

        apply_history(&mut scene.world, &mut scene.assets, HistoryCommand::Undo);
        apply_history(&mut scene.world, &mut scene.assets, HistoryCommand::Redo);

        assert_eq!(shown_clip(&scene.world), Some(user_clip));
        assert_eq!(played_clip(&scene.world, scene.first_model), user_clip);
    }

    fn has_pending_edit(world: &World, entity: Entity) -> bool {
        use crate::ecs::component::PendingTransformEdit;

        world.has_component::<PendingTransformEdit>(entity)
    }

    #[test]
    fn the_poses_playback_discards_come_back_with_its_undo_and_leave_with_the_undo_before() {
        use crate::ecs::component::BoneEntity;
        use crate::ecs::resource::HistoryCommand;
        use crate::ecs::systems::edit_history_systems::test_support::apply_history;
        use crate::ecs::systems::{run_edit_scope, write_edited_transform};
        use crate::ecs::world::Transform;

        let mut scene = two_models_with_an_edit_history();
        let bone = scene.world.spawn();
        scene.world.insert_component(bone, Transform::default());
        scene.world.insert_component(
            bone,
            BoneEntity {
                skeleton_id: 0,
                bone_id: 0,
            },
        );
        run_edit_scope(&mut scene.world, "Pose bone", |world| {
            write_edited_transform(world, bone, Transform::default())
        });
        let assets = &scene.assets;
        run_edit_scope(&mut scene.world, "Discard un-keyed poses", |world| {
            dispatch_timeline_events(&[TimelineEvent::Play], world, assets)
        });
        let is_posed_while_playing = has_pending_edit(&scene.world, bone);

        apply_history(&mut scene.world, &mut scene.assets, HistoryCommand::Undo);
        let is_posed_after_first_undo = has_pending_edit(&scene.world, bone);
        apply_history(&mut scene.world, &mut scene.assets, HistoryCommand::Undo);
        let is_posed_after_second_undo = has_pending_edit(&scene.world, bone);
        apply_history(&mut scene.world, &mut scene.assets, HistoryCommand::Redo);

        assert!(!is_posed_while_playing);
        assert!(is_posed_after_first_undo);
        assert!(!is_posed_after_second_undo);
        assert!(has_pending_edit(&scene.world, bone));
    }
}
