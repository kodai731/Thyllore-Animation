use std::path::Path;

use thyllore_anim_core::scale_editable_clip_translations;
use thyllore_file_format_core::fbx::{scale_fbx_model, FbxAxesInfo};
use thyllore_model_core::scale_skeleton;

use crate::components::fbx::FbxExportCopy;
use crate::systems::fbx::animation::export_animation_fbx;
use crate::systems::fbx::export::export_full_fbx;

const ANIMATION_ONLY_FRAMES_PER_SECOND: f32 = 24.0;

/// Multiplies every length of the copy by `length_factor`; a bone clip holds no normalised humanoid track.
pub fn scale_fbx_export_copy(copy: &mut FbxExportCopy, length_factor: f32) {
    if let Some(fbx_model) = &mut copy.fbx_model {
        scale_fbx_model(fbx_model, length_factor);
    }
    scale_skeleton(&mut copy.skeleton, length_factor);
    if let Some(bone_clip) = &mut copy.bone_clip {
        scale_editable_clip_translations(&mut bone_clip.clip, length_factor, |_| true);
    }
}

/// Writes the whole FBX scene when the copy holds one, and the clip on its skeleton alone otherwise.
pub fn write_fbx_export_copy(copy: &FbxExportCopy, path: &Path) -> anyhow::Result<()> {
    match (&copy.fbx_model, &copy.bone_clip) {
        (Some(fbx_model), bone_clip) => {
            export_full_fbx(fbx_model, bone_clip.as_ref(), &copy.skeleton, path)
        }
        (None, Some(bone_clip)) => export_animation_fbx(
            bone_clip,
            &copy.skeleton,
            path,
            false,
            FbxAxesInfo::default(),
            ANIMATION_ONLY_FRAMES_PER_SECOND,
        ),
        (None, None) => {
            anyhow::bail!("the model did not come from an FBX file and no clip is exported")
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::components::exported_clip::ExportedClip;
    use glam::{Mat4, Vec3};
    use thyllore_anim_core::editable::{curve_add_keyframe, EditableAnimationClip, PropertyType};
    use thyllore_anim_core::{BoneId, Skeleton};
    use thyllore_file_format_core::fbx::{FbxData, FbxModel};

    use super::*;

    const ROOT_BONE: BoneId = 0;
    const LENGTH_BEFORE: f32 = 2.0;

    fn skeleton_with_root_offset() -> Skeleton {
        let mut skeleton = Skeleton::new("skeleton");
        let root_bone = skeleton.add_bone("root", None);
        skeleton
            .get_bone_mut(root_bone)
            .expect("the bone was just added")
            .local_transform = Mat4::from_translation(Vec3::X * LENGTH_BEFORE);
        skeleton
    }

    fn clip_with_root_translation_key() -> EditableAnimationClip {
        let mut clip = EditableAnimationClip::new(0);
        let track = clip.add_track(ROOT_BONE, "root".to_string());
        curve_add_keyframe(
            track.get_curve_mut(PropertyType::TranslationX),
            0.0,
            LENGTH_BEFORE,
        );
        clip
    }

    fn fbx_model_with_one_position() -> FbxModel {
        FbxModel {
            fbx_data: vec![FbxData {
                positions: vec![Vec3::X * LENGTH_BEFORE],
                ..FbxData::new()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn scaling_multiplies_the_lengths_of_the_scene_the_skeleton_and_the_clip() {
        let mut copy = FbxExportCopy {
            fbx_model: Some(fbx_model_with_one_position()),
            skeleton: skeleton_with_root_offset(),
            bone_clip: Some(ExportedClip {
                name: "clip".to_string(),
                clip: clip_with_root_translation_key(),
            }),
        };

        scale_fbx_export_copy(&mut copy, 0.5);

        let exported_fbx = copy.fbx_model.expect("the copy holds an FBX scene");
        let exported_clip = copy.bone_clip.expect("the copy holds a clip");
        let exported_lengths = [
            exported_fbx.fbx_data[0].positions[0].x,
            copy.skeleton.bones[ROOT_BONE as usize]
                .local_transform
                .w_axis
                .x,
            exported_clip.clip.tracks[&ROOT_BONE]
                .translation_x
                .keyframes[0]
                .value,
        ];
        assert_eq!(exported_lengths, [LENGTH_BEFORE * 0.5; 3]);
    }

    #[test]
    fn copy_without_scene_and_clip_is_refused_before_a_file_is_created() {
        let copy = FbxExportCopy {
            fbx_model: None,
            skeleton: skeleton_with_root_offset(),
            bone_clip: None,
        };
        let path = std::env::temp_dir().join("thyllore_fbx_export_copy_refused.fbx");
        let _ = std::fs::remove_file(&path);

        assert!(write_fbx_export_copy(&copy, &path).is_err());
        assert!(!path.exists());
    }
}
