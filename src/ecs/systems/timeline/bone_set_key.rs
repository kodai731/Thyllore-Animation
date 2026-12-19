use std::collections::HashMap;

use crate::ecs::component::HumanoidRig;
use crate::ecs::resource::{ClipLibrary, TimelineState};
use crate::ecs::systems::humanoid_import_systems::{local_pose_to_standard, StandardBoneKey};
use thyllore_anim_core::editable::{
    clip_recalculate_duration, clip_set_key, EditableAnimationClip, PropertyType,
};
use thyllore_anim_core::{BoneId, BoneLocalPose, Skeleton};

pub fn process_bone_set_key(
    overrides: &HashMap<BoneId, BoneLocalPose>,
    clip_library: &mut ClipLibrary,
    timeline_state: &TimelineState,
    skeleton: &Skeleton,
    rig: Option<&HumanoidRig>,
) -> bool {
    let Some(clip_id) = timeline_state.current_clip_id else {
        return false;
    };
    if overrides.is_empty() {
        return false;
    }
    let Some(clip) = clip_library.get_mut(clip_id) else {
        return false;
    };

    let time = timeline_state.current_time;
    for (&bone_id, local_pose) in overrides {
        let standard = rig.and_then(|rig| {
            local_pose_to_standard(
                rig,
                skeleton,
                bone_id,
                local_pose.rotation,
                local_pose.translation,
            )
        });
        match standard {
            Some(standard) => key_standard_pose(clip, bone_id, time, &standard),
            None => {
                let bone_name = raw_track_name(rig, skeleton, bone_id);
                key_local_pose(clip, bone_id, bone_name, time, local_pose);
            }
        }
    }

    clip_recalculate_duration(clip);
    true
}

fn key_standard_pose(
    clip: &mut EditableAnimationClip,
    bone_id: BoneId,
    time: f32,
    standard: &StandardBoneKey,
) {
    let track_name = standard.role.unity_name().to_string();
    match clip.tracks.get_mut(&bone_id) {
        Some(track) => track.bone_name = track_name,
        None => {
            clip.add_track(bone_id, track_name);
        }
    }

    let [x_degrees, y_degrees, z_degrees] = standard.euler_degrees;
    clip_set_key(clip, bone_id, PropertyType::RotationX, time, x_degrees);
    clip_set_key(clip, bone_id, PropertyType::RotationY, time, y_degrees);
    clip_set_key(clip, bone_id, PropertyType::RotationZ, time, z_degrees);

    if let Some([x, y, z]) = standard.hips_translation {
        clip_set_key(clip, bone_id, PropertyType::TranslationX, time, x);
        clip_set_key(clip, bone_id, PropertyType::TranslationY, time, y);
        clip_set_key(clip, bone_id, PropertyType::TranslationZ, time, z);
    }
}

fn raw_track_name(rig: Option<&HumanoidRig>, skeleton: &Skeleton, bone_id: BoneId) -> String {
    rig.and_then(|r| r.track_names.get(&bone_id).cloned())
        .or_else(|| skeleton.get_bone(bone_id).map(|b| b.name.clone()))
        .unwrap_or_else(|| format!("bone_{}", bone_id))
}

fn key_local_pose(
    clip: &mut EditableAnimationClip,
    bone_id: BoneId,
    bone_name: String,
    time: f32,
    local_pose: &BoneLocalPose,
) {
    if !clip.tracks.contains_key(&bone_id) {
        clip.add_track(bone_id, bone_name);
    }

    let euler = thyllore_math_core::quaternion_to_euler_degrees(&local_pose.rotation);
    let t = &local_pose.translation;
    let s = &local_pose.scale;
    clip_set_key(clip, bone_id, PropertyType::TranslationX, time, t.x);
    clip_set_key(clip, bone_id, PropertyType::TranslationY, time, t.y);
    clip_set_key(clip, bone_id, PropertyType::TranslationZ, time, t.z);
    clip_set_key(clip, bone_id, PropertyType::RotationX, time, euler.x);
    clip_set_key(clip, bone_id, PropertyType::RotationY, time, euler.y);
    clip_set_key(clip, bone_id, PropertyType::RotationZ, time, euler.z);
    clip_set_key(clip, bone_id, PropertyType::ScaleX, time, s.x);
    clip_set_key(clip, bone_id, PropertyType::ScaleY, time, s.y);
    clip_set_key(clip, bone_id, PropertyType::ScaleZ, time, s.z);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::AssetStorage;
    use crate::ecs::systems::clip_library_register_and_activate;
    use thyllore_anim_core::editable::SourceClipId;

    const KEYED_BONE: BoneId = 1;

    fn library_showing_a_bake_clip() -> (ClipLibrary, TimelineState, SourceClipId) {
        let mut library = ClipLibrary::new();
        let baked_clip_id = clip_library_register_and_activate(
            &mut library,
            &mut AssetStorage::new(),
            EditableAnimationClip::new(0, "take_spring_baked".to_string()),
        );
        library.adopt_bake_clip(baked_clip_id);
        let timeline_state = TimelineState {
            current_clip_id: Some(baked_clip_id),
            ..TimelineState::default()
        };

        (library, timeline_state, baked_clip_id)
    }

    #[test]
    fn keying_a_bone_on_a_bake_clip_makes_the_clip_the_users() {
        let (mut library, timeline_state, baked_clip_id) = library_showing_a_bake_clip();
        let edited_bones = HashMap::from([(KEYED_BONE, BoneLocalPose::default())]);

        let was_keyed = process_bone_set_key(
            &edited_bones,
            &mut library,
            &timeline_state,
            &Skeleton::default(),
            None,
        );

        assert!(was_keyed);
        assert!(!library.is_unedited_bake_clip(baked_clip_id));
    }

    #[test]
    fn keying_a_bone_twice_at_one_time_keeps_one_key_with_the_last_value() {
        let (mut library, timeline_state, baked_clip_id) = library_showing_a_bake_clip();
        let skeleton = Skeleton::default();
        let mut moved_pose = BoneLocalPose::default();

        for translation_x in [1.0, 2.0] {
            moved_pose.translation.x = translation_x;
            let edited_bones = HashMap::from([(KEYED_BONE, moved_pose.clone())]);
            process_bone_set_key(
                &edited_bones,
                &mut library,
                &timeline_state,
                &skeleton,
                None,
            );
        }

        let clip = library.get(baked_clip_id).unwrap();
        let track = &clip.tracks[&KEYED_BONE];
        assert_eq!(track.translation_x.keyframe_count(), 1);
        assert_eq!(track.translation_x.keyframes[0].value, 2.0);
        assert_eq!(track.rotation_y.keyframe_count(), 1);
        assert_eq!(track.scale_z.keyframe_count(), 1);
    }

    #[test]
    fn setting_a_key_without_an_edited_bone_leaves_a_bake_clip_unedited() {
        let (mut library, timeline_state, baked_clip_id) = library_showing_a_bake_clip();

        let was_keyed = process_bone_set_key(
            &HashMap::new(),
            &mut library,
            &timeline_state,
            &Skeleton::default(),
            None,
        );

        assert!(!was_keyed);
        assert!(library.is_unedited_bake_clip(baked_clip_id));
    }
}
