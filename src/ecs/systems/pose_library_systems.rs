use crate::ecs::resource::ClipLibrary;
use thyllore_anim_core::editable::{
    clip_recalculate_duration, curve_add_keyframe, curve_sample, curve_set_key,
    EditableAnimationClip, PropertyType, SourceClipId,
};

const ALL_PROPERTIES: [PropertyType; 9] = [
    PropertyType::TranslationX,
    PropertyType::TranslationY,
    PropertyType::TranslationZ,
    PropertyType::RotationX,
    PropertyType::RotationY,
    PropertyType::RotationZ,
    PropertyType::ScaleX,
    PropertyType::ScaleY,
    PropertyType::ScaleZ,
];

pub fn capture_current_pose(
    name: &str,
    clip_library: &ClipLibrary,
    current_clip_id: Option<SourceClipId>,
    current_time: f32,
) -> Option<EditableAnimationClip> {
    let clip_id = current_clip_id?;
    let source_clip = clip_library.get(clip_id)?;

    let mut pose_clip = EditableAnimationClip::new(0, name.to_string());
    pose_clip.duration = 0.0;

    for (&bone_id, source_track) in &source_clip.tracks {
        let pose_track = pose_clip.add_track(bone_id, source_track.bone_name.clone());

        for &prop in &ALL_PROPERTIES {
            let source_curve = source_track.get_curve(prop);
            if let Some(value) = curve_sample(source_curve, current_time) {
                let pose_curve = pose_track.get_curve_mut(prop);
                curve_add_keyframe(pose_curve, 0.0, value);
            }
        }
    }

    Some(pose_clip)
}

pub fn apply_pose_to_clip(
    pose_clip: &EditableAnimationClip,
    target_clip: &mut EditableAnimationClip,
    target_time: f32,
) {
    for (&bone_id, pose_track) in &pose_clip.tracks {
        let target_track = match target_clip.tracks.get_mut(&bone_id) {
            Some(track) => track,
            None => target_clip.add_track(bone_id, pose_track.bone_name.clone()),
        };

        for &prop in &ALL_PROPERTIES {
            let source_curve = pose_track.get_curve(prop);
            if let Some(kf) = source_curve.keyframes.first() {
                let target_curve = target_track.get_curve_mut(prop);
                curve_set_key(target_curve, target_time, kf.value);
            }
        }
    }

    clip_recalculate_duration(target_clip);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_capture_without_clip_returns_none() {
        let clip_library = ClipLibrary::default();
        let result = capture_current_pose("Test", &clip_library, None, 0.0);
        assert!(result.is_none());
    }

    #[test]
    fn test_apply_inserts_keyframes_at_target_time() {
        let mut pose_clip = EditableAnimationClip::new(0, "Pose".to_string());
        pose_clip.duration = 0.0;
        let track = pose_clip.add_track(0, "Bone0".to_string());
        curve_add_keyframe(&mut track.translation_x, 0.0, 1.5);
        curve_add_keyframe(&mut track.translation_y, 0.0, 2.0);
        curve_add_keyframe(&mut track.translation_z, 0.0, 3.0);
        curve_add_keyframe(&mut track.rotation_x, 0.0, 10.0);
        curve_add_keyframe(&mut track.rotation_y, 0.0, 20.0);
        curve_add_keyframe(&mut track.rotation_z, 0.0, 30.0);
        curve_add_keyframe(&mut track.scale_x, 0.0, 1.0);
        curve_add_keyframe(&mut track.scale_y, 0.0, 1.0);
        curve_add_keyframe(&mut track.scale_z, 0.0, 1.0);

        let mut target = EditableAnimationClip::new(1, "Target".to_string());
        target.duration = 5.0;
        let t_track = target.add_track(0, "Bone0".to_string());
        curve_add_keyframe(&mut t_track.translation_x, 0.0, 0.0);

        apply_pose_to_clip(&pose_clip, &mut target, 2.5);

        let result_track = target.get_track(0).unwrap();
        assert_eq!(result_track.translation_x.keyframe_count(), 2);

        let kf = result_track
            .translation_x
            .keyframes
            .iter()
            .find(|k| (k.time - 2.5).abs() < 0.001);
        assert!(kf.is_some());
        assert!((kf.unwrap().value - 1.5).abs() < 0.001);
    }

    #[test]
    fn applying_a_pose_at_a_keyed_time_replaces_the_key() {
        let mut pose_clip = EditableAnimationClip::new(0, "Pose".to_string());
        let pose_track = pose_clip.add_track(0, "Bone0".to_string());
        curve_add_keyframe(&mut pose_track.translation_x, 0.0, 1.5);

        let mut target = EditableAnimationClip::new(1, "Target".to_string());
        let target_track = target.add_track(0, "Bone0".to_string());
        curve_add_keyframe(&mut target_track.translation_x, 2.5, 0.0);

        apply_pose_to_clip(&pose_clip, &mut target, 2.5);
        apply_pose_to_clip(&pose_clip, &mut target, 2.5);

        let keyed_curve = &target.get_track(0).unwrap().translation_x;
        assert_eq!(keyed_curve.keyframe_count(), 1);
        assert_eq!(keyed_curve.keyframes[0].value, 1.5);
    }

    #[test]
    fn test_apply_creates_track_if_missing() {
        let mut pose_clip = EditableAnimationClip::new(0, "Pose".to_string());
        let track = pose_clip.add_track(5, "NewBone".to_string());
        curve_add_keyframe(&mut track.translation_x, 0.0, 7.0);

        let mut target = EditableAnimationClip::new(1, "Target".to_string());
        assert!(target.get_track(5).is_none());

        apply_pose_to_clip(&pose_clip, &mut target, 1.0);

        let result_track = target.get_track(5).unwrap();
        assert_eq!(result_track.bone_name, "NewBone");
        assert_eq!(result_track.translation_x.keyframe_count(), 1);
        let kf = &result_track.translation_x.keyframes[0];
        assert!((kf.time - 1.0).abs() < 0.001);
        assert!((kf.value - 7.0).abs() < 0.001);
    }

    #[test]
    fn test_apply_recalculates_duration() {
        let mut pose_clip = EditableAnimationClip::new(0, "Pose".to_string());
        let track = pose_clip.add_track(0, "Bone".to_string());
        curve_add_keyframe(&mut track.translation_x, 0.0, 1.0);

        let mut target = EditableAnimationClip::new(1, "Target".to_string());
        target.duration = 1.0;

        apply_pose_to_clip(&pose_clip, &mut target, 3.0);
        assert!((target.duration - 3.0).abs() < 0.001);
    }

    fn register_clip_for_test(
        clip_library: &mut ClipLibrary,
        clip: EditableAnimationClip,
    ) -> SourceClipId {
        let id = clip_library.next_source_id;
        clip_library.next_source_id += 1;

        let mut registered = clip;
        registered.id = id;

        let source = thyllore_anim_core::editable::SourceClip::new(id, registered);
        clip_library.source_clips.insert(id, source);
        id
    }

    #[test]
    fn test_capture_then_apply_preserves_values() {
        let mut clip_library = ClipLibrary::default();

        let mut source = EditableAnimationClip::new(0, "Source".to_string());
        source.duration = 4.0;
        let track = source.add_track(0, "Hips".to_string());
        curve_add_keyframe(&mut track.translation_x, 0.0, 0.0);
        curve_add_keyframe(&mut track.translation_x, 2.0, 10.0);
        curve_add_keyframe(&mut track.translation_x, 4.0, 20.0);
        curve_add_keyframe(&mut track.translation_y, 0.0, 5.0);
        curve_add_keyframe(&mut track.translation_y, 4.0, 15.0);
        curve_add_keyframe(&mut track.rotation_z, 0.0, 0.0);
        curve_add_keyframe(&mut track.rotation_z, 4.0, 90.0);

        let source_id = register_clip_for_test(&mut clip_library, source);
        let capture_time = 2.0;

        let pose = capture_current_pose("TestPose", &clip_library, Some(source_id), capture_time);
        assert!(pose.is_some());
        let pose = pose.unwrap();

        let mut target = EditableAnimationClip::new(0, "Target".to_string());
        target.duration = 6.0;
        let apply_time = 5.0;
        apply_pose_to_clip(&pose, &mut target, apply_time);

        let source_clip = clip_library.get(source_id).unwrap();
        let source_track = source_clip.get_track(0).unwrap();

        let result_track = target.get_track(0).unwrap();

        for &prop in &ALL_PROPERTIES {
            let expected = curve_sample(source_track.get_curve(prop), capture_time);
            let actual = curve_sample(result_track.get_curve(prop), apply_time);

            match (expected, actual) {
                (Some(exp), Some(act)) => {
                    assert!(
                        (exp - act).abs() < 0.001,
                        "{:?}: expected {}, got {}",
                        prop,
                        exp,
                        act
                    );
                }
                (None, None) => {}
                _ => panic!("{:?}: expected {:?}, got {:?}", prop, expected, actual),
            }
        }
    }

    #[test]
    fn test_capture_then_apply_multiple_bones() {
        let mut clip_library = ClipLibrary::default();

        let mut source = EditableAnimationClip::new(0, "MultiBone".to_string());
        source.duration = 3.0;

        let track0 = source.add_track(0, "Spine".to_string());
        curve_add_keyframe(&mut track0.translation_x, 0.0, 1.0);
        curve_add_keyframe(&mut track0.translation_x, 3.0, 4.0);
        curve_add_keyframe(&mut track0.rotation_y, 0.0, 0.0);
        curve_add_keyframe(&mut track0.rotation_y, 3.0, 180.0);

        let track1 = source.add_track(1, "Head".to_string());
        curve_add_keyframe(&mut track1.translation_y, 0.0, 10.0);
        curve_add_keyframe(&mut track1.translation_y, 3.0, 20.0);
        curve_add_keyframe(&mut track1.scale_x, 0.0, 1.0);
        curve_add_keyframe(&mut track1.scale_x, 3.0, 2.0);

        let source_id = register_clip_for_test(&mut clip_library, source);
        let capture_time = 1.5;

        let pose = capture_current_pose("MultiPose", &clip_library, Some(source_id), capture_time)
            .unwrap();

        let mut target = EditableAnimationClip::new(0, "Target".to_string());
        let apply_time = 0.5;
        apply_pose_to_clip(&pose, &mut target, apply_time);

        let source_clip = clip_library.get(source_id).unwrap();

        for &bone_id in &[0u32, 1] {
            let source_track = source_clip.get_track(bone_id).unwrap();
            let result_track = target.get_track(bone_id).unwrap();

            for &prop in &ALL_PROPERTIES {
                let expected = curve_sample(source_track.get_curve(prop), capture_time);
                let actual = curve_sample(result_track.get_curve(prop), apply_time);

                match (expected, actual) {
                    (Some(exp), Some(act)) => {
                        assert!(
                            (exp - act).abs() < 0.001,
                            "bone {}, {:?}: expected {}, got {}",
                            bone_id,
                            prop,
                            exp,
                            act
                        );
                    }
                    (None, None) => {}
                    _ => panic!(
                        "bone {}, {:?}: expected {:?}, got {:?}",
                        bone_id, prop, expected, actual
                    ),
                }
            }
        }

        assert_eq!(target.get_track(0).unwrap().bone_name, "Spine");
        assert_eq!(target.get_track(1).unwrap().bone_name, "Head");
    }

    #[test]
    fn test_capture_at_boundary_times() {
        let mut clip_library = ClipLibrary::default();

        let mut source = EditableAnimationClip::new(0, "Boundary".to_string());
        source.duration = 2.0;
        let track = source.add_track(0, "Root".to_string());
        curve_add_keyframe(&mut track.translation_x, 0.0, 100.0);
        curve_add_keyframe(&mut track.translation_x, 2.0, 200.0);

        let source_id = register_clip_for_test(&mut clip_library, source);

        let pose_start =
            capture_current_pose("Start", &clip_library, Some(source_id), 0.0).unwrap();
        let pose_track = pose_start.get_track(0).unwrap();
        let start_val = curve_sample(&pose_track.translation_x, 0.0).unwrap();
        assert!((start_val - 100.0).abs() < 0.001);

        let pose_end = capture_current_pose("End", &clip_library, Some(source_id), 2.0).unwrap();
        let pose_track = pose_end.get_track(0).unwrap();
        let end_val = curve_sample(&pose_track.translation_x, 0.0).unwrap();
        assert!((end_val - 200.0).abs() < 0.001);
    }
}
