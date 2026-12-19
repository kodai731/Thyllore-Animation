use crate::ecs::resource::{ClipLibrary, SelectedKeyframe, TimelineState};
use crate::ecs::systems::timeline::keyframe_edit::{
    add_keyframe, edit_clip, edit_curve, insert_keyframe_preserving_shape, move_keyframe,
    remove_keyframe, remove_keyframes, remove_keys_displaced_by_moves, set_extrapolation,
    shift_keyframes,
};

use super::TimelineEvent;

/// Applies the keyframe edits of the batch to the active clip; true when the clip changed.
pub(super) fn apply_keyframe_edits(
    events: &[TimelineEvent],
    timeline_state: &mut TimelineState,
    clip_library: &mut ClipLibrary,
) -> bool {
    let Some(clip_id) = timeline_state.current_clip_id else {
        return false;
    };

    let mut clip_modified = false;
    let mut moved_keys: Vec<SelectedKeyframe> = Vec::new();
    for event in events {
        clip_modified |= match event {
            TimelineEvent::AddKeyframe {
                track,
                property_type,
                time,
                value,
            } => edit_clip(clip_library, clip_id, |clip| {
                add_keyframe(clip, *track, *property_type, *time, *value)
            }),

            TimelineEvent::InsertKeyframeOnCurve {
                track,
                property_type,
                time,
            } => edit_clip(clip_library, clip_id, |clip| {
                insert_keyframe_preserving_shape(clip, *track, *property_type, *time)
            }),

            TimelineEvent::MoveSelectedKeyframes { time_delta } => {
                edit_clip(clip_library, clip_id, |clip| {
                    shift_keyframes(clip, &timeline_state.selected_keyframes, *time_delta)
                })
            }

            TimelineEvent::DeleteSelectedKeyframes => {
                let selected_keyframes = std::mem::take(&mut timeline_state.selected_keyframes);
                edit_clip(clip_library, clip_id, |clip| {
                    remove_keyframes(clip, &selected_keyframes)
                })
            }

            TimelineEvent::MoveKeyframe {
                track,
                property_type,
                keyframe_id,
                new_time,
                new_value,
            } => {
                let was_moved = edit_clip(clip_library, clip_id, |clip| {
                    move_keyframe(
                        clip,
                        *track,
                        *property_type,
                        *keyframe_id,
                        *new_time,
                        *new_value,
                    )
                });
                if was_moved {
                    moved_keys.push(SelectedKeyframe::new(*track, *property_type, *keyframe_id));
                }
                was_moved
            }

            TimelineEvent::DeleteKeyframe {
                track,
                property_type,
                keyframe_id,
            } => edit_clip(clip_library, clip_id, |clip| {
                remove_keyframe(clip, *track, *property_type, *keyframe_id)
            }),

            TimelineEvent::SetCurveExtrapolation {
                track,
                property_type,
                end,
                mode,
            } => edit_curve(clip_library, clip_id, *track, *property_type, |curve| {
                set_extrapolation(curve, *end, *mode)
            }),

            _ => false,
        };
    }

    edit_clip(clip_library, clip_id, |clip| {
        remove_keys_displaced_by_moves(clip, &moved_keys)
    });

    clip_modified
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resource::CurveTrackRef;
    use crate::ecs::systems::timeline::keyframe_edit::ExtrapolationEnd;
    use crate::ecs::systems::timeline::test_support::clip_with_three_keys;
    use thyllore_anim_core::editable::{
        curve_add_keyframe, curve_sample, CurveExtrapolation, EditableAnimationClip, PropertyType,
        SourceClip,
    };
    use thyllore_anim_core::BoneId;

    #[test]
    fn move_selected_keyframes_shifts_time() {
        let (mut state, mut library) = clip_with_three_keys();
        let events = vec![TimelineEvent::MoveSelectedKeyframes { time_delta: 0.25 }];

        let modified = apply_keyframe_edits(&events, &mut state, &mut library);
        assert!(modified);

        let clip = library.get(1).unwrap();
        let track = clip.tracks.get(&0).unwrap();
        let tx_curve = track.get_curve(PropertyType::TranslationX);
        let times: Vec<f32> = tx_curve.keyframes.iter().map(|k| k.time).collect();
        assert!(
            (times[0] - 0.75).abs() < 0.01,
            "Expected 0.75, got {}",
            times[0]
        );
        assert!(
            (times[1] - 1.25).abs() < 0.01,
            "Expected 1.25, got {}",
            times[1]
        );

        let ty_curve = track.get_curve(PropertyType::TranslationY);
        let ty_time = ty_curve.keyframes[0].time;
        assert!(
            (ty_time - 1.05).abs() < 0.01,
            "Expected 1.05, got {}",
            ty_time
        );
    }

    fn translation_x_keys(library: &ClipLibrary) -> Vec<(f32, f32)> {
        let track = &library.get(1).unwrap().tracks[&0];
        track
            .get_curve(PropertyType::TranslationX)
            .keyframes
            .iter()
            .map(|key| (key.time, key.value))
            .collect()
    }

    fn move_translation_x_key(
        key_index: usize,
        new_time: f32,
        library: &ClipLibrary,
    ) -> TimelineEvent {
        let track = &library.get(1).unwrap().tracks[&0];
        let key = &track.get_curve(PropertyType::TranslationX).keyframes[key_index];
        TimelineEvent::MoveKeyframe {
            track: CurveTrackRef::Bone(0),
            property_type: PropertyType::TranslationX,
            keyframe_id: key.id,
            new_time,
            new_value: key.value,
        }
    }

    #[test]
    fn key_moved_onto_a_keyed_time_replaces_the_key_there() {
        let (mut state, mut library) = clip_with_three_keys();
        let events = [move_translation_x_key(0, 1.0, &library)];

        apply_keyframe_edits(&events, &mut state, &mut library);

        assert_eq!(translation_x_keys(&library), vec![(1.0, 1.0)]);
    }

    #[test]
    fn keys_moved_together_keep_each_other() {
        let (mut state, mut library) = clip_with_three_keys();
        let events = [
            move_translation_x_key(0, 1.0, &library),
            move_translation_x_key(1, 1.5, &library),
        ];

        apply_keyframe_edits(&events, &mut state, &mut library);

        assert_eq!(translation_x_keys(&library), vec![(1.0, 1.0), (1.5, 2.0)]);
    }

    #[test]
    fn selected_key_shifted_onto_a_keyed_time_replaces_the_key_there() {
        let (mut state, mut library) = clip_with_three_keys();
        let first_key_id = library.get(1).unwrap().tracks[&0].translation_x.keyframes[0].id;
        state.selected_keyframes.clear();
        state.selected_keyframes.insert(SelectedKeyframe::for_bone(
            0,
            PropertyType::TranslationX,
            first_key_id,
        ));
        let events = [TimelineEvent::MoveSelectedKeyframes { time_delta: 0.5 }];

        apply_keyframe_edits(&events, &mut state, &mut library);

        assert_eq!(translation_x_keys(&library), vec![(1.0, 1.0)]);
    }

    #[test]
    fn selected_keys_shifted_past_zero_keep_their_spacing() {
        let (mut state, mut library) = clip_with_three_keys();
        let events = [TimelineEvent::MoveSelectedKeyframes { time_delta: -2.0 }];

        apply_keyframe_edits(&events, &mut state, &mut library);

        assert_eq!(translation_x_keys(&library), vec![(0.0, 1.0), (0.5, 2.0)]);
    }

    #[test]
    fn keyframe_edits_that_find_no_keyframe_leave_a_model_clip_untouched() {
        let (mut state, mut library) = model_clip_with_three_keys();
        let clip_id = state.current_clip_id.unwrap();
        let imported_duration = 5.0;
        library
            .get_source_mut(clip_id)
            .unwrap()
            .editable_clip
            .duration = imported_duration;
        state.selected_keyframes.clear();
        let missing_keyframe = TimelineEvent::DeleteKeyframe {
            track: CurveTrackRef::Bone(0),
            property_type: PropertyType::TranslationX,
            keyframe_id: 9999,
        };
        let missing_curve = TimelineEvent::SetCurveExtrapolation {
            track: CurveTrackRef::Scalar,
            property_type: PropertyType::Custom(99),
            end: ExtrapolationEnd::Both,
            mode: CurveExtrapolation::Linear,
        };
        let events = vec![
            TimelineEvent::MoveSelectedKeyframes { time_delta: 0.25 },
            TimelineEvent::DeleteSelectedKeyframes,
            missing_keyframe,
            missing_curve,
        ];

        assert!(!apply_keyframe_edits(&events, &mut state, &mut library));
        assert!(library.is_model_clip(clip_id));
        assert!(!library.is_dirty(clip_id));
        assert_eq!(library.get(clip_id).unwrap().duration, imported_duration);
    }

    #[test]
    fn move_selected_keyframes_clamps_at_zero() {
        let (mut state, mut library) = clip_with_three_keys();
        let events = vec![TimelineEvent::MoveSelectedKeyframes { time_delta: -2.0 }];

        apply_keyframe_edits(&events, &mut state, &mut library);

        let clip = library.get(1).unwrap();
        let track = clip.tracks.get(&0).unwrap();
        for kf in &track.get_curve(PropertyType::TranslationX).keyframes {
            assert!(kf.time >= 0.0, "Time should be >= 0, got {}", kf.time);
        }
    }

    fn model_clip_with_three_keys() -> (TimelineState, ClipLibrary) {
        let (state, mut library) = clip_with_three_keys();
        library.adopt_model_clips_for_test(state.current_clip_id);
        (state, library)
    }

    #[test]
    fn events_that_edit_nothing_leave_a_model_clip_untouched() {
        let (mut state, mut library) = model_clip_with_three_keys();
        let clip_id = state.current_clip_id.unwrap();
        let events = [
            TimelineEvent::Play,
            TimelineEvent::SetTime(0.5),
            TimelineEvent::SelectClip(clip_id),
        ];

        let modified = apply_keyframe_edits(&events, &mut state, &mut library);

        assert!(!modified);
        assert!(library.is_model_clip(clip_id));
        assert!(!library.is_dirty(clip_id));
    }

    #[test]
    fn delete_with_empty_selection_leaves_a_model_clip_untouched() {
        let (mut state, mut library) = model_clip_with_three_keys();
        let clip_id = state.current_clip_id.unwrap();
        state.selected_keyframes.clear();

        let modified = apply_keyframe_edits(
            &[TimelineEvent::DeleteSelectedKeyframes],
            &mut state,
            &mut library,
        );

        assert!(!modified);
        assert!(library.is_model_clip(clip_id));
        assert!(!library.is_dirty(clip_id));
    }

    #[test]
    fn keyframe_edit_turns_a_model_clip_into_a_user_clip() {
        let (mut state, mut library) = model_clip_with_three_keys();
        let clip_id = state.current_clip_id.unwrap();
        let events = [TimelineEvent::MoveSelectedKeyframes { time_delta: 0.25 }];

        let modified = apply_keyframe_edits(&events, &mut state, &mut library);

        assert!(modified);
        assert!(!library.is_model_clip(clip_id));
        assert!(library.is_dirty(clip_id));
    }

    #[test]
    fn edit_of_a_missing_clip_reports_no_change() {
        let (mut state, mut library) = clip_with_three_keys();
        state.current_clip_id = Some(99);
        let events = [TimelineEvent::MoveSelectedKeyframes { time_delta: 0.25 }];

        assert!(!apply_keyframe_edits(&events, &mut state, &mut library));
    }

    #[test]
    fn scalar_add_keyframe_rejects_bone_property_types() {
        let (mut state, mut library) = clip_with_three_keys();
        let events = vec![
            TimelineEvent::AddKeyframe {
                track: CurveTrackRef::Scalar,
                property_type: PropertyType::TranslationX,
                time: 0.5,
                value: 1.0,
            },
            TimelineEvent::AddKeyframe {
                track: CurveTrackRef::Scalar,
                property_type: PropertyType::Custom(0),
                time: 0.5,
                value: 1.0,
            },
        ];

        apply_keyframe_edits(&events, &mut state, &mut library);

        let clip = library.get(state.current_clip_id.unwrap()).unwrap();
        assert_eq!(clip.scalar_curves.len(), 1);
        assert_eq!(clip.scalar_curves[0].property_type, PropertyType::Custom(0));
    }

    #[test]
    fn insert_keyframe_on_curve_preserves_shape() {
        let (mut state, mut library) = clip_with_three_keys();
        let clip_id = state.current_clip_id.unwrap();
        let bone_id: BoneId = 0;
        let read_curve = |library: &ClipLibrary| {
            library.get(clip_id).unwrap().tracks[&bone_id]
                .get_curve(PropertyType::TranslationX)
                .clone()
        };
        let curve_before = read_curve(&library);

        let events = [TimelineEvent::InsertKeyframeOnCurve {
            track: CurveTrackRef::Bone(bone_id),
            property_type: PropertyType::TranslationX,
            time: 0.75,
        }];
        assert!(apply_keyframe_edits(&events, &mut state, &mut library));

        let curve_after = read_curve(&library);
        assert_eq!(
            curve_after.keyframe_count(),
            curve_before.keyframe_count() + 1
        );
        for time in [0.6, 0.7, 0.8, 0.9] {
            let before = curve_sample(&curve_before, time).unwrap();
            let after = curve_sample(&curve_after, time).unwrap();
            assert!(
                (before - after).abs() < 1e-5,
                "t={time}: {before} -> {after}"
            );
        }
    }

    #[test]
    fn set_curve_extrapolation_event() {
        let mut timeline_state = TimelineState::default();
        let mut clip_library = ClipLibrary::new();
        let mut clip = EditableAnimationClip::new(1, "test".to_string());
        let curve = clip.get_or_add_scalar_curve(PropertyType::Custom(7));
        curve_add_keyframe(curve, 0.5, 2.0);
        assert_eq!(curve.pre_extrapolation, CurveExtrapolation::Constant);
        assert_eq!(curve.post_extrapolation, CurveExtrapolation::Constant);
        clip_library
            .source_clips
            .insert(1, SourceClip::new(1, clip));
        timeline_state.current_clip_id = Some(1);

        let events = vec![TimelineEvent::SetCurveExtrapolation {
            track: CurveTrackRef::Scalar,
            property_type: PropertyType::Custom(7),
            end: ExtrapolationEnd::Pre,
            mode: CurveExtrapolation::Cycle,
        }];
        let modified = apply_keyframe_edits(&events, &mut timeline_state, &mut clip_library);
        assert!(modified);

        let curve = clip_library
            .get(1)
            .unwrap()
            .get_scalar_curve(PropertyType::Custom(7))
            .unwrap();
        assert_eq!(curve.pre_extrapolation, CurveExtrapolation::Cycle);
        assert_eq!(curve.post_extrapolation, CurveExtrapolation::Constant);
    }
}
