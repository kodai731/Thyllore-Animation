use crate::ecs::resource::{
    ClipLibrary, CopiedKeyframe, CurveTrackRef, KeyframeCopyBuffer, TimelineState,
};
use crate::ecs::systems::phases::event_dispatch::timeline::TimelineEvent;
use crate::ecs::systems::timeline::keyframe_edit::edit_clip;
use thyllore_anim_core::editable::{
    build_mirror_mapping, curve_set_key, mirror_keyframes, EditableAnimationClip,
};

pub fn process_keyframe_clipboard_events(
    events: &[TimelineEvent],
    timeline_state: &TimelineState,
    clip_library: &mut ClipLibrary,
    copy_buffer: &mut KeyframeCopyBuffer,
) {
    for event in events {
        match event {
            TimelineEvent::CopyKeyframes => {
                copy_keyframes(timeline_state, clip_library, copy_buffer);
            }

            TimelineEvent::PasteKeyframes { paste_time } => {
                paste_keyframes(*paste_time, timeline_state, clip_library, copy_buffer);
            }

            TimelineEvent::MirrorPaste { paste_time } => {
                mirror_paste_keyframes(*paste_time, timeline_state, clip_library, copy_buffer);
            }

            _ => {}
        }
    }
}

fn copy_keyframes(
    timeline_state: &TimelineState,
    clip_library: &ClipLibrary,
    copy_buffer: &mut KeyframeCopyBuffer,
) {
    let clip_id = match timeline_state.current_clip_id {
        Some(id) => id,
        None => return,
    };

    let clip = match clip_library.get(clip_id) {
        Some(c) => c,
        None => return,
    };

    if timeline_state.selected_keyframes.is_empty() {
        return;
    }

    copy_buffer.clear();
    copy_buffer.source_clip_id = Some(clip_id);

    let mut min_time = f32::MAX;
    let mut entries = Vec::new();

    for sel in &timeline_state.selected_keyframes {
        let (curve, source_mesh, channel) = match sel.track {
            CurveTrackRef::Bone(bone_id) => (
                clip.tracks
                    .get(&bone_id)
                    .map(|track| track.get_curve(sel.property_type)),
                None,
                None,
            ),
            CurveTrackRef::Scalar => (clip.get_scalar_curve(sel.property_type), None, None),
            CurveTrackRef::Morph(i) => {
                let mt = match clip.morph_tracks.get(i) {
                    Some(mt) => mt,
                    None => continue,
                };
                (
                    Some(&mt.curve),
                    Some(mt.source_mesh.clone()),
                    Some(mt.channel.clone()),
                )
            }
        };
        if let Some(curve) = curve {
            if let Some(kf) = curve.get_keyframe(sel.keyframe_id) {
                if kf.time < min_time {
                    min_time = kf.time;
                }
                entries.push(CopiedKeyframe {
                    bone_id: sel.track.bone_id(),
                    source_mesh,
                    channel,
                    property_type: sel.property_type,
                    relative_time: kf.time,
                    value: kf.value,
                    interpolation: kf.interpolation,
                    in_tangent: kf.in_tangent.clone(),
                    out_tangent: kf.out_tangent.clone(),
                    weight_mode: kf.weight_mode,
                });
            }
        }
    }

    for entry in &mut entries {
        entry.relative_time -= min_time;
    }

    copy_buffer.base_time = min_time;
    copy_buffer.entries = entries;
}

fn paste_keyframes(
    paste_time: f32,
    timeline_state: &TimelineState,
    clip_library: &mut ClipLibrary,
    copy_buffer: &KeyframeCopyBuffer,
) {
    if copy_buffer.is_empty() {
        return;
    }

    let clip_id = match timeline_state.current_clip_id {
        Some(id) => id,
        None => return,
    };

    edit_clip(clip_library, clip_id, |clip| {
        paste_entries_into_clip(clip, &copy_buffer.entries, paste_time)
    });
}

/// True when a key was pasted; an entry of a bone the clip has no track for is skipped.
fn paste_entries_into_clip(
    clip: &mut EditableAnimationClip,
    entries: &[CopiedKeyframe],
    paste_time: f32,
) -> bool {
    let mut was_pasted = false;
    for entry in entries {
        was_pasted |= paste_entry_into_clip(clip, entry, paste_time + entry.relative_time);
    }
    was_pasted
}

fn paste_entry_into_clip(
    clip: &mut EditableAnimationClip,
    entry: &CopiedKeyframe,
    time: f32,
) -> bool {
    let curve = match entry.bone_id {
        Some(bone_id) => match clip.tracks.get_mut(&bone_id) {
            Some(track) => track.get_curve_mut(entry.property_type),
            None => return false,
        },
        None => match (&entry.source_mesh, &entry.channel) {
            (Some(source_mesh), Some(channel)) => {
                &mut clip.get_or_add_morph_track(source_mesh, channel).curve
            }
            _ => clip.get_or_add_scalar_curve(entry.property_type),
        },
    };
    let pasted_id = curve_set_key(curve, time, entry.value);
    curve.set_keyframe_interpolation(pasted_id, entry.interpolation);
    curve.set_keyframe_tangents(
        pasted_id,
        entry.in_tangent.clone(),
        entry.out_tangent.clone(),
    );
    curve.set_keyframe_weight_mode(pasted_id, entry.weight_mode);
    true
}

fn mirror_paste_keyframes(
    paste_time: f32,
    timeline_state: &TimelineState,
    clip_library: &mut ClipLibrary,
    copy_buffer: &KeyframeCopyBuffer,
) {
    if copy_buffer.is_empty() {
        return;
    }

    let clip_id = match timeline_state.current_clip_id {
        Some(id) => id,
        None => return,
    };

    let bone_names = match clip_library.get(clip_id) {
        Some(clip) => clip
            .tracks
            .iter()
            .map(|(id, track)| (*id, track.bone_name.clone()))
            .collect(),
        None => return,
    };

    let mapping = build_mirror_mapping(&bone_names);
    let mirrored = mirror_keyframes(copy_buffer, &mapping);

    edit_clip(clip_library, clip_id, |clip| {
        paste_entries_into_clip(clip, &mirrored.entries, paste_time)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::AssetStorage;
    use crate::ecs::systems::clip_library_register_and_activate;
    use thyllore_anim_core::editable::{
        BezierHandle, InterpolationType, PropertyType, SourceClipId, TangentWeightMode,
    };
    use thyllore_anim_core::BoneId;

    const TRACKED_BONE: BoneId = 1;
    const UNTRACKED_BONE: BoneId = 2;

    fn library_showing_a_bake_clip() -> (ClipLibrary, TimelineState, SourceClipId) {
        let mut baked_clip = EditableAnimationClip::new(0);
        baked_clip.add_track(TRACKED_BONE, "tracked".to_string());
        let mut library = ClipLibrary::new();
        let baked_clip_id = clip_library_register_and_activate(
            &mut library,
            &mut AssetStorage::new(),
            "take_spring_baked",
            baked_clip,
        );
        library.adopt_bake_clip(baked_clip_id);
        let timeline_state = TimelineState {
            current_clip_id: Some(baked_clip_id),
            ..TimelineState::default()
        };

        (library, timeline_state, baked_clip_id)
    }

    fn buffer_with_a_key_of(bone_id: BoneId) -> KeyframeCopyBuffer {
        KeyframeCopyBuffer {
            entries: vec![CopiedKeyframe {
                bone_id: Some(bone_id),
                source_mesh: None,
                channel: None,
                property_type: PropertyType::RotationX,
                relative_time: 0.0,
                value: 10.0,
                interpolation: InterpolationType::Linear,
                in_tangent: BezierHandle::new(0.0, 0.0),
                out_tangent: BezierHandle::new(0.0, 0.0),
                weight_mode: TangentWeightMode::NonWeighted,
            }],
            base_time: 0.0,
            source_clip_id: None,
        }
    }

    #[test]
    fn pasting_a_key_makes_a_bake_clip_the_users() {
        let (mut library, timeline_state, baked_clip_id) = library_showing_a_bake_clip();

        paste_keyframes(
            0.5,
            &timeline_state,
            &mut library,
            &buffer_with_a_key_of(TRACKED_BONE),
        );

        assert!(!library.is_unedited_bake_clip(baked_clip_id));
    }

    #[test]
    fn pasting_only_keys_of_untracked_bones_leaves_a_bake_clip_unedited() {
        let (mut library, timeline_state, baked_clip_id) = library_showing_a_bake_clip();

        paste_keyframes(
            0.5,
            &timeline_state,
            &mut library,
            &buffer_with_a_key_of(UNTRACKED_BONE),
        );
        mirror_paste_keyframes(
            0.5,
            &timeline_state,
            &mut library,
            &buffer_with_a_key_of(UNTRACKED_BONE),
        );

        assert!(library.is_unedited_bake_clip(baked_clip_id));
    }
}
