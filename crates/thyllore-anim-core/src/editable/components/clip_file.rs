use std::path::Path;

use serde::{Deserialize, Serialize};

use super::clip::EditableAnimationClip;
use super::curve::{CurveExtrapolation, PropertyCurve, PropertyType};
use super::keyframe::{CurveId, EditableKeyframe, KeyframeId};
use super::track::BoneTrack;

pub const ANIMATION_FORMAT_VERSION: u32 = 3;

/// A clip file holds no name: the clip is named after its file.
pub fn clip_name_of_file(path: &Path) -> String {
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("clip");

    file_name
        .strip_suffix(".anim.ron")
        .or_else(|| file_name.strip_suffix(".ron"))
        .unwrap_or(file_name)
        .to_string()
}

/// On-disk clip. Scalar curves are keyed by channel name because `PropertyType::Custom`
/// codes are process-local; the application resolves names when it saves and loads.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnimationClipFile {
    pub version: u32,
    pub clip: EditableAnimationClip,
    #[serde(default)]
    pub scalar_curves: Vec<NamedScalarCurve>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamedScalarCurve {
    pub channel: String,
    pub id: CurveId,
    pub keyframes: Vec<EditableKeyframe>,
    #[serde(default)]
    pub pre_extrapolation: CurveExtrapolation,
    #[serde(default)]
    pub post_extrapolation: CurveExtrapolation,
    pub next_keyframe_id: KeyframeId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipFileError {
    UnnamedScalarCurve(PropertyType),
    UnknownScalarChannel(String),
}

impl std::fmt::Display for ClipFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClipFileError::UnnamedScalarCurve(property_type) => {
                write!(f, "scalar curve {property_type:?} has no channel name")
            }
            ClipFileError::UnknownScalarChannel(channel) => {
                write!(f, "unknown scalar channel {channel}")
            }
        }
    }
}

impl std::error::Error for ClipFileError {}

impl AnimationClipFile {
    pub fn from_clip(
        clip: &EditableAnimationClip,
        channel_name: impl Fn(PropertyType) -> Option<String>,
    ) -> Result<Self, ClipFileError> {
        let scalar_curves = clip
            .scalar_curves
            .iter()
            .map(|curve| {
                let channel = channel_name(curve.property_type)
                    .ok_or(ClipFileError::UnnamedScalarCurve(curve.property_type))?;
                Ok(NamedScalarCurve {
                    channel,
                    id: curve.id,
                    keyframes: curve.keyframes.clone(),
                    pre_extrapolation: curve.pre_extrapolation,
                    post_extrapolation: curve.post_extrapolation,
                    next_keyframe_id: curve.next_keyframe_id(),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;

        let mut file_clip = clip.clone();
        file_clip.scalar_curves.clear();
        retain_keyed_tracks(&mut file_clip);

        Ok(Self {
            version: ANIMATION_FORMAT_VERSION,
            clip: file_clip,
            scalar_curves,
        })
    }

    pub fn into_clip(
        self,
        property_type: impl Fn(&str) -> Option<PropertyType>,
    ) -> Result<EditableAnimationClip, ClipFileError> {
        let mut clip = self.clip;
        retain_keyed_tracks(&mut clip);

        clip.scalar_curves = self
            .scalar_curves
            .into_iter()
            .map(|named| {
                let property_type = property_type(&named.channel)
                    .ok_or(ClipFileError::UnknownScalarChannel(named.channel))?;
                let mut curve = PropertyCurve::from_keyframes(
                    named.id,
                    property_type,
                    named.keyframes,
                    named.next_keyframe_id,
                );
                curve.pre_extrapolation = named.pre_extrapolation;
                curve.post_extrapolation = named.post_extrapolation;
                Ok(curve)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(clip)
    }
}

fn retain_keyed_tracks(clip: &mut EditableAnimationClip) {
    clip.tracks.retain(|_, track| is_keyed(track));
    clip.unbound_tracks.retain(is_keyed);
}

fn is_keyed(track: &BoneTrack) -> bool {
    track.has_rotation_keyframes()
        || track.has_translation_keyframes()
        || track.has_scale_keyframes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editable::curve_add_keyframe;

    fn clip_with_scalar_curve(property_type: PropertyType) -> EditableAnimationClip {
        let mut clip = EditableAnimationClip::new(1);
        let curve = clip.get_or_add_scalar_curve(property_type);
        curve_add_keyframe(curve, 0.5, 2.0);
        clip
    }

    #[test]
    fn unbound_tracks_round_trip_and_unkeyed_ones_are_left_out() {
        let mut clip = EditableAnimationClip::new(1);
        let mut keyed = BoneTrack::new(3, "tail".to_string(), 100);
        curve_add_keyframe(&mut keyed.rotation_x, 0.5, 2.0);
        clip.unbound_tracks.push(keyed);
        clip.unbound_tracks
            .push(BoneTrack::new(4, "unkeyed".to_string(), 200));

        let file = AnimationClipFile::from_clip(&clip, |_| None).expect("no scalar curves");
        let text = ron::to_string(&file).expect("encode");
        let decoded: AnimationClipFile = ron::from_str(&text).expect("decode");
        let loaded = decoded.into_clip(|_| None).expect("no scalar curves");

        let names: Vec<&str> = loaded
            .unbound_tracks
            .iter()
            .map(|track| track.bone_name.as_str())
            .collect();
        assert_eq!(names, vec!["tail"]);
        assert_eq!(loaded.unbound_tracks[0].total_keyframe_count(), 1);
    }

    #[test]
    fn test_scalar_curves_round_trip_by_channel_name() {
        let clip = clip_with_scalar_curve(PropertyType::Custom(7));
        let file = AnimationClipFile::from_clip(&clip, |_| Some("probe_level".to_string()))
            .expect("named");
        assert_eq!(file.scalar_curves[0].channel, "probe_level");
        assert!(file.clip.scalar_curves.is_empty());

        let text = ron::to_string(&file).expect("serialize");
        assert!(!text.contains("Custom"), "{text}");
        let parsed: AnimationClipFile = ron::from_str(&text).expect("parse");
        let loaded = parsed
            .into_clip(|name| (name == "probe_level").then_some(PropertyType::Custom(9)))
            .expect("resolved");

        let curve = loaded
            .get_scalar_curve(PropertyType::Custom(9))
            .expect("curve under the new code");
        assert_eq!(curve.id, clip.scalar_curves[0].id);
        assert_eq!(curve.keyframes.len(), 1);
        assert_eq!(
            curve.next_keyframe_id(),
            clip.scalar_curves[0].next_keyframe_id()
        );
    }

    #[test]
    fn test_unresolved_names_fail_at_the_boundary() {
        let clip = clip_with_scalar_curve(PropertyType::Custom(7));
        assert_eq!(
            AnimationClipFile::from_clip(&clip, |_| None).err(),
            Some(ClipFileError::UnnamedScalarCurve(PropertyType::Custom(7)))
        );

        let file =
            AnimationClipFile::from_clip(&clip, |_| Some("gone".to_string())).expect("named");
        assert_eq!(
            file.into_clip(|_| None).err(),
            Some(ClipFileError::UnknownScalarChannel("gone".to_string()))
        );
    }

    #[test]
    fn clip_file_v1_loads() {
        let text = r#"(version: 1, clip: (id: 1, name: "v1", duration: 0.0, tracks: {}, source_path: None, next_curve_id: 1), scalar_curves: [])"#;
        let file: AnimationClipFile = ron::from_str(text).expect("parse v1 format");
        let clip = file.into_clip(|_| None).expect("into clip");
        assert_eq!(clip.duration, 0.0);
    }

    #[test]
    fn a_clip_is_named_after_its_file() {
        assert_eq!(
            clip_name_of_file(Path::new("animations/walk.anim.ron")),
            "walk"
        );
        assert_eq!(clip_name_of_file(Path::new("legacy.ron")), "legacy");
    }

    #[test]
    fn v2_role_clip_loads_and_keeps_track_names() {
        let text = r#"(version: 2, clip: (id: 1, name: "role", duration: 1.0, space: HumanoidRole, tracks: {0: (bone_id: 0, bone_name: "LeftUpperArm", translation_x: (id: 0, property_type: TranslationX, keyframes: [], next_keyframe_id: 1), translation_y: (id: 1, property_type: TranslationY, keyframes: [], next_keyframe_id: 1), translation_z: (id: 2, property_type: TranslationZ, keyframes: [], next_keyframe_id: 1), rotation_x: (id: 3, property_type: RotationX, keyframes: [(id: 1, time: 0.0, value: 0.5, in_tangent: (time_offset: 0.0, value_offset: 0.0), out_tangent: (time_offset: 0.0, value_offset: 0.0))], next_keyframe_id: 2), rotation_y: (id: 4, property_type: RotationY, keyframes: [], next_keyframe_id: 1), rotation_z: (id: 5, property_type: RotationZ, keyframes: [], next_keyframe_id: 1), scale_x: (id: 6, property_type: ScaleX, keyframes: [], next_keyframe_id: 1), scale_y: (id: 7, property_type: ScaleY, keyframes: [], next_keyframe_id: 1), scale_z: (id: 8, property_type: ScaleZ, keyframes: [], next_keyframe_id: 1))}, source_path: None, next_curve_id: 9), scalar_curves: [])"#;
        let file: AnimationClipFile = ron::from_str(text).expect("parse v2 role clip");
        let clip = file.into_clip(|_| None).expect("into clip");

        let track = clip.get_track(0).expect("track");
        assert_eq!(track.bone_name, "LeftUpperArm");
        assert_eq!(track.rotation_x.keyframes.len(), 1);
    }

    #[test]
    fn save_is_version_3_without_space_and_without_unkeyed_tracks() {
        let mut clip = EditableAnimationClip::new(1);
        let keyed = clip.add_track(0, "Hips".to_string());
        curve_add_keyframe(&mut keyed.rotation_x, 0.5, 0.3);
        clip.add_track(1, "UnkeyedBone".to_string());

        let file = AnimationClipFile::from_clip(&clip, |_| None).expect("named");
        let text = ron::to_string(&file).expect("serialize");
        assert!(!text.contains("space"), "{text}");
        assert!(!text.contains("UnkeyedBone"), "{text}");

        let parsed: AnimationClipFile = ron::from_str(&text).expect("parse");
        assert_eq!(parsed.version, 3);
        assert_eq!(parsed.clip.tracks.len(), 1);
        assert_eq!(parsed.clip.get_track(0).expect("track").bone_name, "Hips");
    }

    #[test]
    fn unkeyed_tracks_are_dropped_on_load() {
        let mut file_clip = EditableAnimationClip::new(1);
        file_clip.add_track(0, "UnkeyedBone".to_string());
        let file = AnimationClipFile {
            version: ANIMATION_FORMAT_VERSION,
            clip: file_clip,
            scalar_curves: Vec::new(),
        };

        let clip = file.into_clip(|_| None).expect("into clip");
        assert!(clip.tracks.is_empty());
    }

    #[test]
    fn scalar_curve_extrapolation_round_trip() {
        let mut clip = EditableAnimationClip::new(1);
        let curve = clip.get_or_add_scalar_curve(PropertyType::Custom(7));
        curve_add_keyframe(curve, 0.5, 2.0);
        curve.pre_extrapolation = CurveExtrapolation::Cycle;
        curve.post_extrapolation = CurveExtrapolation::Linear;

        let file = AnimationClipFile::from_clip(&clip, |_| Some("test_channel".to_string()))
            .expect("named");
        assert_eq!(
            file.scalar_curves[0].pre_extrapolation,
            CurveExtrapolation::Cycle
        );
        assert_eq!(
            file.scalar_curves[0].post_extrapolation,
            CurveExtrapolation::Linear
        );

        let text = ron::to_string(&file).expect("serialize");
        let parsed: AnimationClipFile = ron::from_str(&text).expect("parse");
        let loaded = parsed
            .into_clip(|name| (name == "test_channel").then_some(PropertyType::Custom(7)))
            .expect("resolved");

        let curve = loaded
            .get_scalar_curve(PropertyType::Custom(7))
            .expect("curve");
        assert_eq!(curve.pre_extrapolation, CurveExtrapolation::Cycle);
        assert_eq!(curve.post_extrapolation, CurveExtrapolation::Linear);
    }
}
