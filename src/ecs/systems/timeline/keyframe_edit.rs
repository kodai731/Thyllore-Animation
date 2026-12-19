use std::collections::HashMap;

use crate::ecs::resource::{ClipLibrary, CurveTrackRef, SelectedKeyframe};
use thyllore_anim_core::editable::{
    clip_recalculate_duration, clip_set_key, curve_insert_keyframe_preserving_shape,
    curve_remove_keyframe, curve_remove_keys_displaced_by, curve_set_key, curve_set_keyframe_time,
    CurveExtrapolation, EditableAnimationClip, EditableKeyframe, KeyframeId, PropertyCurve,
    PropertyType, SourceClipId,
};

#[derive(Clone, Copy, Debug)]
pub enum ExtrapolationEnd {
    Pre,
    Post,
    Both,
}

#[derive(Clone, Debug)]
pub struct KeyframeMove {
    pub key: SelectedKeyframe,
    pub new_time: f32,
    pub new_value: f32,
}

pub fn resolve_curve_mut(
    clip: &mut EditableAnimationClip,
    track: CurveTrackRef,
    property_type: PropertyType,
) -> Option<&mut PropertyCurve> {
    match track {
        CurveTrackRef::Bone(bone_id) => clip
            .tracks
            .get_mut(&bone_id)
            .map(|t| t.get_curve_mut(property_type)),
        CurveTrackRef::Scalar => clip.get_scalar_curve_mut(property_type),
        CurveTrackRef::Morph(i) => clip.morph_tracks.get_mut(i).map(|mt| &mut mt.curve),
    }
}

/// Returns what `edit` returns, false for a missing clip; an edit that changed nothing leaves no trace on the clip.
pub fn edit_clip(
    clip_library: &mut ClipLibrary,
    clip_id: SourceClipId,
    edit: impl FnOnce(&mut EditableAnimationClip) -> bool,
) -> bool {
    let origin_before = clip_library.origin(clip_id);
    let was_dirty_before = clip_library.is_dirty(clip_id);

    let was_edited = clip_library.get_mut(clip_id).is_some_and(edit);
    if !was_edited {
        clip_library.set_origin(clip_id, origin_before);
    }
    if !was_edited && !was_dirty_before {
        clip_library.mark_clean(clip_id);
    }
    was_edited
}

/// Runs `edit` on one curve of the library's clip; false when the clip or curve is missing.
pub fn edit_curve(
    clip_library: &mut ClipLibrary,
    clip_id: SourceClipId,
    track: CurveTrackRef,
    property_type: PropertyType,
    edit: impl FnOnce(&mut PropertyCurve),
) -> bool {
    edit_clip(clip_library, clip_id, |clip| {
        let Some(curve) = resolve_curve_mut(clip, track, property_type) else {
            return false;
        };
        edit(curve);
        true
    })
}

/// Scalar curves are keyed by Custom codes; a bone property type there would create a curve nothing samples.
pub fn add_keyframe(
    clip: &mut EditableAnimationClip,
    track: CurveTrackRef,
    property_type: PropertyType,
    time: f32,
    value: f32,
) -> bool {
    match track {
        CurveTrackRef::Bone(bone_id) => {
            clip_set_key(clip, bone_id, property_type, time, value);
        }
        CurveTrackRef::Scalar => {
            if !matches!(property_type, PropertyType::Custom(_)) {
                return false;
            }
            let curve = clip.get_or_add_scalar_curve(property_type);
            curve_set_key(curve, time, value);
        }
        CurveTrackRef::Morph(i) => {
            let Some(morph_track) = clip.morph_tracks.get_mut(i) else {
                return false;
            };
            curve_set_key(&mut morph_track.curve, time, value);
        }
    }
    clip_recalculate_duration(clip);
    true
}

pub fn insert_keyframe_preserving_shape(
    clip: &mut EditableAnimationClip,
    track: CurveTrackRef,
    property_type: PropertyType,
    time: f32,
) -> bool {
    let Some(curve) = resolve_curve_mut(clip, track, property_type) else {
        return false;
    };
    if curve_insert_keyframe_preserving_shape(curve, time).is_none() {
        return false;
    }
    clip_recalculate_duration(clip);
    true
}

fn find_keyframe_mut<'clip>(
    clip: &'clip mut EditableAnimationClip,
    key: &SelectedKeyframe,
) -> Option<&'clip mut EditableKeyframe> {
    resolve_curve_mut(clip, key.track, key.property_type)?.get_keyframe_mut(key.keyframe_id)
}

/// True when a key that was not moved shared its time with a moved key and was removed.
fn remove_keys_displaced_by_moves<'a>(
    clip: &mut EditableAnimationClip,
    moved: impl IntoIterator<Item = &'a SelectedKeyframe>,
) -> bool {
    let mut moved_ids_by_curve: HashMap<(CurveTrackRef, PropertyType), Vec<KeyframeId>> =
        HashMap::new();
    for key in moved {
        moved_ids_by_curve
            .entry((key.track, key.property_type))
            .or_default()
            .push(key.keyframe_id);
    }

    let mut was_removed = false;
    for ((track, property_type), moved_ids) in moved_ids_by_curve {
        if let Some(curve) = resolve_curve_mut(clip, track, property_type) {
            was_removed |= curve_remove_keys_displaced_by(curve, &moved_ids) > 0;
        }
    }
    was_removed
}

/// True when a selected keyframe exists in the clip and was shifted; the keys shift as one block that stops at time 0.
pub fn shift_keyframes<'a>(
    clip: &mut EditableAnimationClip,
    selected: impl IntoIterator<Item = &'a SelectedKeyframe>,
    time_delta: f32,
) -> bool {
    let selected: Vec<&SelectedKeyframe> = selected.into_iter().collect();

    let mut earliest_time: Option<f32> = None;
    for key in &selected {
        if let Some(keyframe) = find_keyframe_mut(clip, key) {
            earliest_time = Some(earliest_time.map_or(keyframe.time, |t| t.min(keyframe.time)));
        }
    }
    let Some(earliest_time) = earliest_time else {
        return false;
    };

    let applied_delta = time_delta.max(-earliest_time);
    for key in &selected {
        if let Some(keyframe) = find_keyframe_mut(clip, key) {
            keyframe.time += applied_delta;
        }
    }

    remove_keys_displaced_by_moves(clip, selected);
    clip_recalculate_duration(clip);
    true
}

/// True when a selected keyframe exists in the clip and was removed.
pub fn remove_keyframes<'a>(
    clip: &mut EditableAnimationClip,
    selected: impl IntoIterator<Item = &'a SelectedKeyframe>,
) -> bool {
    let mut was_removed = false;
    for sel in selected {
        if let Some(curve) = resolve_curve_mut(clip, sel.track, sel.property_type) {
            was_removed |= curve_remove_keyframe(curve, sel.keyframe_id);
        }
    }
    if was_removed {
        clip_recalculate_duration(clip);
    }

    was_removed
}

/// True when a moved keyframe exists in the clip; the keys move as one group, so they displace only keys outside it.
pub fn move_keyframes(clip: &mut EditableAnimationClip, moves: &[KeyframeMove]) -> bool {
    let mut moved_keys: Vec<&SelectedKeyframe> = Vec::new();
    for KeyframeMove {
        key,
        new_time,
        new_value,
    } in moves
    {
        let Some(curve) = resolve_curve_mut(clip, key.track, key.property_type) else {
            continue;
        };
        if curve.get_keyframe(key.keyframe_id).is_none() {
            continue;
        }

        curve_set_keyframe_time(curve, key.keyframe_id, *new_time);
        curve.set_keyframe_value(key.keyframe_id, *new_value);
        moved_keys.push(key);
    }
    if moved_keys.is_empty() {
        return false;
    }

    remove_keys_displaced_by_moves(clip, moved_keys);
    clip_recalculate_duration(clip);
    true
}

/// False when the clip has no such keyframe.
pub fn remove_keyframe(
    clip: &mut EditableAnimationClip,
    track: CurveTrackRef,
    property_type: PropertyType,
    keyframe_id: KeyframeId,
) -> bool {
    let Some(curve) = resolve_curve_mut(clip, track, property_type) else {
        return false;
    };
    if !curve_remove_keyframe(curve, keyframe_id) {
        return false;
    }

    clip_recalculate_duration(clip);
    true
}

pub fn set_extrapolation(
    curve: &mut PropertyCurve,
    end: ExtrapolationEnd,
    mode: CurveExtrapolation,
) {
    match end {
        ExtrapolationEnd::Pre => curve.pre_extrapolation = mode,
        ExtrapolationEnd::Post => curve.post_extrapolation = mode,
        ExtrapolationEnd::Both => {
            curve.pre_extrapolation = mode;
            curve.post_extrapolation = mode;
        }
    }
}
