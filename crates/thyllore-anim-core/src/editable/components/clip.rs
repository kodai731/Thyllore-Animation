use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize, Serializer};

use crate::BoneId;

use super::curve::{PropertyCurve, PropertyType};
use super::keyframe::SourceClipId;
use super::morph_track::MorphTrack;
use super::track::BoneTrack;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditableAnimationClip {
    /// Assigned by the clip library when the clip is registered, so a clip file does not hold it.
    #[serde(skip)]
    pub id: SourceClipId,
    pub name: String,
    pub duration: f32,
    /// Authored length floor: the clip lasts at least this long even with no
    /// keyframes, so a schedule can loop over an unkeyed clip.
    #[serde(default)]
    pub min_duration: f32,
    #[serde(serialize_with = "serialize_tracks_by_bone_id")]
    pub tracks: HashMap<BoneId, BoneTrack>,
    /// Tracks whose bone name the bound model lacks; `clip_remap_bone_ids` binds them again by name.
    #[serde(default)]
    pub unbound_tracks: Vec<BoneTrack>,
    /// Keyed by process-local `PropertyType::Custom` codes; `AnimationClipFile` persists them by name.
    #[serde(skip)]
    pub scalar_curves: Vec<PropertyCurve>,
    #[serde(default)]
    pub morph_tracks: Vec<MorphTrack>,
    pub source_path: Option<String>,
    next_curve_id: u64,
}

/// Written in bone id order, so the same clip always encodes to the same bytes.
fn serialize_tracks_by_bone_id<S: Serializer>(
    tracks: &HashMap<BoneId, BoneTrack>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let ordered_tracks: BTreeMap<&BoneId, &BoneTrack> = tracks.iter().collect();
    ordered_tracks.serialize(serializer)
}

impl EditableAnimationClip {
    pub fn new(id: SourceClipId, name: String) -> Self {
        Self {
            id,
            name,
            duration: 0.0,
            min_duration: 0.0,
            tracks: HashMap::new(),
            unbound_tracks: Vec::new(),
            scalar_curves: Vec::new(),
            morph_tracks: Vec::new(),
            source_path: None,
            next_curve_id: 1,
        }
    }

    pub fn add_track(&mut self, bone_id: BoneId, bone_name: String) -> &mut BoneTrack {
        let base_curve_id = self.next_curve_id;
        self.next_curve_id += 10;

        let track = BoneTrack::new(bone_id, bone_name, base_curve_id);
        self.tracks.insert(bone_id, track);
        self.tracks
            .get_mut(&bone_id)
            .expect("track was just inserted above")
    }

    pub fn remove_track(&mut self, bone_id: BoneId) -> Option<BoneTrack> {
        self.tracks.remove(&bone_id)
    }

    pub fn get_track(&self, bone_id: BoneId) -> Option<&BoneTrack> {
        self.tracks.get(&bone_id)
    }

    pub fn get_track_mut(&mut self, bone_id: BoneId) -> Option<&mut BoneTrack> {
        self.tracks.get_mut(&bone_id)
    }

    pub fn track_count(&self) -> usize {
        self.tracks.len()
    }

    /// Bones the loaded model lacks; their tracks are kept but not played.
    pub fn unbound_track_names(&self) -> Vec<&str> {
        self.unbound_tracks
            .iter()
            .map(|track| track.bone_name.as_str())
            .collect()
    }

    /// Bone and morph tracks pose a model; a clip with neither is an empty take.
    pub fn has_pose_tracks(&self) -> bool {
        !self.tracks.is_empty() || !self.morph_tracks.is_empty()
    }

    pub fn total_keyframe_count(&self) -> usize {
        let bone_keys: usize = self.tracks.values().map(|t| t.total_keyframe_count()).sum();
        let scalar_keys: usize = self.scalar_curves.iter().map(|c| c.keyframe_count()).sum();
        let morph_keys: usize = self
            .morph_tracks
            .iter()
            .map(|m| m.curve.keyframe_count())
            .sum();
        bone_keys + scalar_keys + morph_keys
    }

    /// The memory the clip's tracks and keys take.
    pub fn heap_bytes(&self) -> usize {
        let bone_track_bytes: usize = self
            .tracks
            .values()
            .chain(&self.unbound_tracks)
            .map(|track| std::mem::size_of::<BoneTrack>() + track.heap_bytes())
            .sum();
        let scalar_curve_bytes: usize = self
            .scalar_curves
            .iter()
            .map(|curve| std::mem::size_of::<PropertyCurve>() + curve.heap_bytes())
            .sum();
        let morph_track_bytes: usize = self
            .morph_tracks
            .iter()
            .map(|track| std::mem::size_of::<MorphTrack>() + track.curve.heap_bytes())
            .sum();

        bone_track_bytes + scalar_curve_bytes + morph_track_bytes
    }

    pub fn get_scalar_curve(&self, property_type: PropertyType) -> Option<&PropertyCurve> {
        self.scalar_curves
            .iter()
            .find(|c| c.property_type == property_type)
    }

    pub fn get_scalar_curve_mut(
        &mut self,
        property_type: PropertyType,
    ) -> Option<&mut PropertyCurve> {
        self.scalar_curves
            .iter_mut()
            .find(|c| c.property_type == property_type)
    }

    pub fn get_or_add_scalar_curve(&mut self, property_type: PropertyType) -> &mut PropertyCurve {
        if let Some(idx) = self
            .scalar_curves
            .iter()
            .position(|c| c.property_type == property_type)
        {
            return &mut self.scalar_curves[idx];
        }
        let id = self.next_curve_id;
        self.next_curve_id += 1;
        self.scalar_curves
            .push(PropertyCurve::new(id, property_type));
        self.scalar_curves.last_mut().expect("curve just pushed")
    }

    pub fn remove_empty_scalar_curves(&mut self) {
        self.scalar_curves.retain(|c| !c.is_empty());
    }

    pub fn has_scalar_keyframes(&self) -> bool {
        self.scalar_curves.iter().any(|c| !c.is_empty())
    }

    pub fn get_morph_track(&self, source_mesh: &str, channel: &str) -> Option<&MorphTrack> {
        self.morph_tracks
            .iter()
            .find(|m| m.source_mesh == source_mesh && m.channel == channel)
    }

    pub fn get_or_add_morph_track(&mut self, source_mesh: &str, channel: &str) -> &mut MorphTrack {
        if let Some(idx) = self
            .morph_tracks
            .iter()
            .position(|m| m.source_mesh == source_mesh && m.channel == channel)
        {
            return &mut self.morph_tracks[idx];
        }
        let id = self.next_curve_id;
        self.next_curve_id += 1;
        self.morph_tracks.push(MorphTrack {
            source_mesh: source_mesh.to_string(),
            channel: channel.to_string(),
            curve: PropertyCurve::new(id, PropertyType::MorphWeight),
        });
        self.morph_tracks
            .last_mut()
            .expect("morph track just pushed")
    }

    pub fn remove_empty_morph_tracks(&mut self) {
        self.morph_tracks.retain(|m| !m.curve.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::super::keyframe::EditableKeyframe;
    use super::*;

    #[test]
    fn the_heap_bytes_of_a_clip_grow_by_the_size_of_each_key() {
        let mut clip = EditableAnimationClip::new(1, "take".to_string());
        clip.add_track(0, "hips".to_string());
        let bytes_without_keys = clip.heap_bytes();

        let track = clip.tracks.get_mut(&0).expect("added track");
        track
            .translation_x
            .keyframes
            .push(EditableKeyframe::new(1, 0.0, 1.0));

        assert!(bytes_without_keys >= std::mem::size_of::<BoneTrack>());
        assert_eq!(
            clip.heap_bytes() - bytes_without_keys,
            std::mem::size_of::<EditableKeyframe>()
        );
    }

    #[test]
    fn test_scalar_curve_ids_and_lookup() {
        let mut clip = EditableAnimationClip::new(1, "fx".to_string());
        let a = clip.get_or_add_scalar_curve(PropertyType::Custom(3)).id;
        let b = clip.get_or_add_scalar_curve(PropertyType::Custom(7)).id;
        assert_ne!(a, b);
        // Re-request returns the same curve, no new allocation
        assert_eq!(clip.get_or_add_scalar_curve(PropertyType::Custom(3)).id, a);
        assert_eq!(clip.scalar_curves.len(), 2);
        assert!(clip.get_scalar_curve(PropertyType::Custom(7)).is_some());
        assert!(clip.get_scalar_curve(PropertyType::Custom(99)).is_none());
    }

    #[test]
    fn test_scalar_curves_stay_out_of_the_clip_serde() {
        let mut clip = EditableAnimationClip::new(2, "fx".to_string());
        let curve = clip.get_or_add_scalar_curve(PropertyType::Custom(4));
        let id = curve.allocate_keyframe_id();
        curve
            .keyframes
            .push(crate::editable::EditableKeyframe::new(id, 1.5, 2.5));

        let ron = ron::to_string(&clip).expect("serialize");
        assert!(!ron.contains("scalar_curves"), "{ron}");
        let parsed: EditableAnimationClip = ron::from_str(&ron).expect("deserialize");
        assert!(parsed.scalar_curves.is_empty());
        assert_eq!(parsed.name, "fx");
    }

    #[test]
    fn test_morph_track_id_allocation_and_lookup() {
        let mut clip = EditableAnimationClip::new(1, "morph".to_string());
        let a = clip.get_or_add_morph_track("mesh_a", "eye_blink").curve.id;
        let b = clip.get_or_add_morph_track("mesh_a", "smile").curve.id;
        assert_ne!(a, b);
        assert_eq!(
            clip.get_or_add_morph_track("mesh_a", "eye_blink").curve.id,
            a
        );
        assert_eq!(clip.morph_tracks.len(), 2);
        assert!(clip.get_morph_track("mesh_a", "smile").is_some());
        assert!(clip.get_morph_track("mesh_a", "frown").is_none());
    }

    #[test]
    fn test_legacy_ron_without_morph_tracks_deserializes() {
        let clip = EditableAnimationClip::new(5, "legacy".to_string());
        let ron = ron::to_string(&clip).expect("serialize");
        let legacy = ron
            .replace("morph_tracks:[],", "")
            .replace("morph_tracks: [],", "");
        assert_ne!(ron, legacy, "field must have been present to strip");
        let parsed: EditableAnimationClip = ron::from_str(&legacy).expect("legacy deserialize");
        assert!(parsed.morph_tracks.is_empty());
        assert_eq!(parsed.name, "legacy");
    }

    #[test]
    fn tracks_encode_in_bone_id_order() {
        let mut clip = EditableAnimationClip::new(1, "ordered".to_string());
        for bone_id in [9, 2, 31, 5, 17, 0, 23, 11] {
            clip.add_track(bone_id, format!("bone{bone_id}"));
        }

        let encoded = ron::to_string(&clip).expect("serialize");

        let name_offsets: Vec<usize> = [0, 2, 5, 9, 11, 17, 23, 31]
            .iter()
            .map(|bone_id| encoded.find(&format!("\"bone{bone_id}\"")).expect("track"))
            .collect();
        assert!(name_offsets.is_sorted(), "{name_offsets:?}");
        let decoded: EditableAnimationClip = ron::from_str(&encoded).expect("deserialize");
        assert_eq!(decoded.track_count(), 8);
    }

    #[test]
    fn test_morph_tracks_ron_roundtrip() {
        let mut clip = EditableAnimationClip::new(2, "morph".to_string());
        let track = clip.get_or_add_morph_track("face", "eye_blink");
        let id = track.curve.allocate_keyframe_id();
        track
            .curve
            .keyframes
            .push(crate::editable::EditableKeyframe::new(id, 1.5, 0.8));
        let ron = ron::to_string(&clip).expect("serialize");
        let parsed: EditableAnimationClip = ron::from_str(&ron).expect("deserialize");
        let restored = parsed
            .get_morph_track("face", "eye_blink")
            .expect("morph track");
        assert_eq!(restored.curve.keyframes.len(), 1);
        assert!((restored.curve.keyframes[0].time - 1.5).abs() < 1e-6);
        assert!((restored.curve.keyframes[0].value - 0.8).abs() < 1e-6);
    }
}

impl Default for EditableAnimationClip {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            duration: 0.0,
            min_duration: 0.0,
            tracks: HashMap::new(),
            unbound_tracks: Vec::new(),
            scalar_curves: Vec::new(),
            morph_tracks: Vec::new(),
            source_path: None,
            next_curve_id: 1,
        }
    }
}
