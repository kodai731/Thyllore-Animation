use glam::{Quat, Vec3};
use thyllore_math_core::{
    continuous_euler, euler_degrees_to_quaternion, quaternion_to_euler_degrees,
};

use super::bake::collect_bake_times;
use crate::editable::{curve_add_keyframe, curve_sample};
use crate::editable::{BoneTrack, InterpolationType, ParentFrameChange, PropertyCurve};

/// Re-expresses the keys of a bone under another parent. With `C = (t, r, s)` and a keyed local transform
/// `T R S`, the new local transform is `C · T R S`: translation `t + r (s T)`, rotation `r R`, scale `s S`.
/// A channel without keys follows the rest pose and is left alone.
pub fn track_change_parent_frame(track: &mut BoneTrack, change: &ParentFrameChange) {
    rekey_channel(
        [
            &mut track.translation_x,
            &mut track.translation_y,
            &mut track.translation_z,
        ],
        0.0,
        |_, translation| change.translation + change.rotation * (change.scale * translation),
    );

    let mut rotation = ContinuousRotation {
        keyed_curves: [
            track.rotation_x.clone(),
            track.rotation_y.clone(),
            track.rotation_z.clone(),
        ],
        change: change.rotation,
        latest: None,
    };
    rekey_channel(
        [
            &mut track.rotation_x,
            &mut track.rotation_y,
            &mut track.rotation_z,
        ],
        0.0,
        |time, _| follow_rotation_to(&mut rotation, time),
    );

    rekey_channel(
        [&mut track.scale_x, &mut track.scale_y, &mut track.scale_z],
        1.0,
        |_, scale| change.scale * scale,
    );
}

fn sample_vector(curves: [&PropertyCurve; 3], time: f32, unkeyed_value: f32) -> Vec3 {
    let [x, y, z] = curves.map(|curve| curve_sample(curve, time).unwrap_or(unkeyed_value));
    Vec3::new(x, y, z)
}

/// The changed rotation as Euler angles that never jump by a turn: a keyed turn of more than half a
/// revolution keeps its direction and its count.
struct ContinuousRotation {
    keyed_curves: [PropertyCurve; 3],
    change: Quat,
    latest: Option<(f32, Vec3)>,
}

/// The largest keyed turn of an axis between two samples that are followed without one in between.
const FOLLOWED_TURN_DEGREES: f32 = 30.0;

fn keyed_euler(rotation: &ContinuousRotation, time: f32) -> Vec3 {
    let [x, y, z] = &rotation.keyed_curves;
    sample_vector([x, y, z], time, 0.0)
}

fn follow_rotation(rotation: &mut ContinuousRotation, time: f32) -> Vec3 {
    let changed = rotation.change * euler_degrees_to_quaternion(&keyed_euler(rotation, time));
    let latest_euler = rotation.latest.map(|(_, euler)| euler);
    let euler = continuous_euler(quaternion_to_euler_degrees(&changed), latest_euler);

    rotation.latest = Some((time, euler));
    euler
}

/// Follows the keyed motion from the latest time to `time` in steps small enough to tell which way it turns.
fn follow_rotation_to(rotation: &mut ContinuousRotation, time: f32) -> Vec3 {
    if let Some((latest_time, _)) = rotation.latest {
        let keyed_turn = keyed_euler(rotation, time) - keyed_euler(rotation, latest_time);
        let steps = (keyed_turn.abs().max_element() / FOLLOWED_TURN_DEGREES).ceil() as usize;

        for step in 1..steps {
            let fraction = step as f32 / steps as f32;
            follow_rotation(rotation, latest_time + (time - latest_time) * fraction);
        }
    }

    follow_rotation(rotation, time)
}

/// How the keyed axes of a channel reach the next bake time: a held axis jumps there, a moving one arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SegmentMotion {
    Moving,
    Held,
    HeldAndMoving,
}

const BAKE_TIME_TOLERANCE: f32 = 1e-4;

/// How long before a jump the key that holds the value just before it is placed.
const HELD_VALUE_LEAD_SECONDS: f32 = 1e-3;

/// `None` outside the keyed range of the curve, where no segment starts.
fn holds_value_from(curve: &PropertyCurve, time: f32) -> Option<bool> {
    let following = curve
        .keyframes
        .partition_point(|keyframe| keyframe.time <= time + BAKE_TIME_TOLERANCE);
    let segment_start = curve.keyframes.get(following.checked_sub(1)?)?;
    curve.keyframes.get(following)?;

    Some(segment_start.interpolation == InterpolationType::Stepped)
}

fn segment_motion(curves: [&PropertyCurve; 3], time: f32) -> SegmentMotion {
    let held_axes: Vec<bool> = curves
        .iter()
        .filter_map(|curve| holds_value_from(curve, time))
        .collect();
    let any_held = held_axes.contains(&true);
    let any_moving = held_axes.contains(&false);

    match (any_held, any_moving) {
        (true, true) => SegmentMotion::HeldAndMoving,
        (true, false) => SegmentMotion::Held,
        (false, _) => SegmentMotion::Moving,
    }
}

struct BakedKey {
    time: f32,
    interpolation: InterpolationType,
}

/// One key per bake time, and one just before the end of a segment that both holds and moves, to keep its jump.
fn collect_baked_keys(curves: [&PropertyCurve; 3]) -> Vec<BakedKey> {
    let times = collect_bake_times(&curves);
    let mut keys = Vec::with_capacity(times.len());

    for (index, &time) in times.iter().enumerate() {
        let motion = segment_motion(curves, time);
        let interpolation = match motion {
            SegmentMotion::Held => InterpolationType::Stepped,
            SegmentMotion::Moving | SegmentMotion::HeldAndMoving => InterpolationType::Linear,
        };
        keys.push(BakedKey {
            time,
            interpolation,
        });

        let time_before_jump = times
            .get(index + 1)
            .map(|next_time| next_time - HELD_VALUE_LEAD_SECONDS)
            .filter(|&before_jump| before_jump > time + BAKE_TIME_TOLERANCE);
        if let (SegmentMotion::HeldAndMoving, Some(before_jump)) = (motion, time_before_jump) {
            keys.push(BakedKey {
                time: before_jump,
                interpolation: InterpolationType::Linear,
            });
        }
    }

    keys
}

/// Replaces the keys of the three curves of a channel by `changed` of their time and value at every baked key, in time
/// order; an axis without keys counts as `unkeyed_value`, the value playback gives it.
fn rekey_channel(
    curves: [&mut PropertyCurve; 3],
    unkeyed_value: f32,
    mut changed: impl FnMut(f32, Vec3) -> Vec3,
) {
    let keys: Vec<(BakedKey, Vec3)> = {
        let [x, y, z] = &curves;
        let sampled_curves: [&PropertyCurve; 3] = [x, y, z];

        collect_baked_keys(sampled_curves)
            .into_iter()
            .map(|key| {
                let value = sample_vector(sampled_curves, key.time, unkeyed_value);
                let changed_value = changed(key.time, value);
                (key, changed_value)
            })
            .collect()
    };

    for (axis, curve) in curves.into_iter().enumerate() {
        curve.keyframes.clear();
        for (key, value) in &keys {
            let id = curve_add_keyframe(curve, key.time, value[axis]);
            if let Some(keyframe) = curve.get_keyframe_mut(id) {
                keyframe.interpolation = key.interpolation;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose_transform as compose;
    use glam::Mat4;

    fn keyed_track() -> BoneTrack {
        let mut track = BoneTrack::new(4, "hand".to_string(), 0);
        for (time, translation, euler) in [
            (0.0, Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0)),
            (1.0, Vec3::new(1.0, 2.0, 0.0), Vec3::new(0.0, 0.0, 90.0)),
        ] {
            curve_add_keyframe(&mut track.translation_x, time, translation.x);
            curve_add_keyframe(&mut track.translation_y, time, translation.y);
            curve_add_keyframe(&mut track.translation_z, time, translation.z);
            curve_add_keyframe(&mut track.rotation_x, time, euler.x);
            curve_add_keyframe(&mut track.rotation_y, time, euler.y);
            curve_add_keyframe(&mut track.rotation_z, time, euler.z);
        }
        track
    }

    fn local_transform(track: &BoneTrack, time: f32) -> Mat4 {
        let translation = sample_vector(
            [
                &track.translation_x,
                &track.translation_y,
                &track.translation_z,
            ],
            time,
            0.0,
        );
        let euler = sample_vector(
            [&track.rotation_x, &track.rotation_y, &track.rotation_z],
            time,
            0.0,
        );
        let scale = sample_vector([&track.scale_x, &track.scale_y, &track.scale_z], time, 1.0);

        compose(translation, euler_degrees_to_quaternion(&euler), scale)
    }

    #[test]
    fn rekeyed_track_gives_the_changed_local_transform_at_every_key() {
        let change_matrix = compose(
            Vec3::new(0.0, 3.0, -1.0),
            Quat::from_euler(glam::EulerRot::XYZ, 0.3, 0.6, -0.4),
            Vec3::splat(2.0),
        );
        let change = ParentFrameChange::from_matrix(&change_matrix).unwrap();
        let mut original = keyed_track();
        curve_add_keyframe(&mut original.scale_x, 0.0, 1.5);
        let mut rekeyed = original.clone();

        track_change_parent_frame(&mut rekeyed, &change);

        for time in [0.0, 1.0] {
            let expected = change_matrix * local_transform(&original, time);
            assert!(
                local_transform(&rekeyed, time).abs_diff_eq(expected, 1e-4),
                "time {time}"
            );
        }
    }

    fn stepped_translation_track(stepped_axes: &[usize]) -> BoneTrack {
        let mut track = BoneTrack::new(4, "hand".to_string(), 0);
        let curves = [
            &mut track.translation_x,
            &mut track.translation_y,
            &mut track.translation_z,
        ];
        for (axis, curve) in curves.into_iter().enumerate() {
            for (time, value) in [(0.0, 0.0), (1.0, 10.0), (2.0, 4.0)] {
                let id = curve_add_keyframe(curve, time, value);
                if stepped_axes.contains(&axis) {
                    curve.get_keyframe_mut(id).unwrap().interpolation = InterpolationType::Stepped;
                }
            }
        }
        track
    }

    fn assert_translation_follows_change_between_keys(original: &BoneTrack, change_matrix: Mat4) {
        let change = ParentFrameChange::from_matrix(&change_matrix).unwrap();
        let mut rekeyed = original.clone();

        track_change_parent_frame(&mut rekeyed, &change);

        for time in [0.0, 0.25, 0.5, 0.9, 1.0, 1.5, 1.9, 2.0] {
            let expected = change_matrix * local_transform(original, time);
            let translation = local_transform(&rekeyed, time).w_axis;
            assert!(
                translation.abs_diff_eq(expected.w_axis, 2e-2),
                "time {time}: {translation} instead of {}",
                expected.w_axis
            );
        }
    }

    #[test]
    fn stepped_keys_still_hold_their_value_until_the_next_key() {
        let quarter_turn = compose(
            Vec3::new(0.0, 3.0, -1.0),
            Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            Vec3::ONE,
        );

        assert_translation_follows_change_between_keys(
            &stepped_translation_track(&[0, 1, 2]),
            quarter_turn,
        );
    }

    #[test]
    fn a_held_axis_beside_a_moving_axis_keeps_its_jump() {
        let quarter_turn = compose(
            Vec3::new(0.0, 3.0, -1.0),
            Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            Vec3::ONE,
        );

        assert_translation_follows_change_between_keys(
            &stepped_translation_track(&[0]),
            quarter_turn,
        );
    }

    fn rotation_z(track: &BoneTrack, time: f32) -> f32 {
        curve_sample(&track.rotation_z, time).unwrap()
    }

    #[test]
    fn a_keyed_turn_of_more_than_half_a_revolution_keeps_its_direction() {
        let mut track = BoneTrack::new(4, "hand".to_string(), 0);
        curve_add_keyframe(&mut track.rotation_z, 0.0, 0.0);
        curve_add_keyframe(&mut track.rotation_z, 1.0, 270.0);
        let unchanged_frame = ParentFrameChange::from_matrix(&Mat4::IDENTITY).unwrap();

        track_change_parent_frame(&mut track, &unchanged_frame);

        assert!((rotation_z(&track, 0.5) - 135.0).abs() < 1e-2);
        assert!((rotation_z(&track, 1.0) - 270.0).abs() < 1e-2);
    }

    #[test]
    fn a_keyed_turn_keeps_its_count_under_a_rotated_parent_frame() {
        let mut track = BoneTrack::new(4, "hand".to_string(), 0);
        curve_add_keyframe(&mut track.rotation_z, 0.0, 0.0);
        curve_add_keyframe(&mut track.rotation_z, 1.0, 720.0);
        let quarter_turn = Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let change = ParentFrameChange::from_matrix(&quarter_turn).unwrap();

        track_change_parent_frame(&mut track, &change);

        assert!((rotation_z(&track, 0.0) - 90.0).abs() < 1e-2);
        assert!((rotation_z(&track, 0.5) - 450.0).abs() < 1e-2);
        assert!((rotation_z(&track, 1.0) - 810.0).abs() < 1e-2);
    }

    #[test]
    fn a_channel_without_keys_stays_without_keys() {
        let change = ParentFrameChange::from_matrix(&Mat4::from_translation(Vec3::X)).unwrap();
        let mut track = BoneTrack::new(4, "hand".to_string(), 0);
        curve_add_keyframe(&mut track.rotation_z, 0.5, 30.0);

        track_change_parent_frame(&mut track, &change);

        assert!(track.translation_x.keyframes.is_empty());
        assert!(track.scale_x.keyframes.is_empty());
        assert_eq!(track.rotation_z.keyframes.len(), 1);
    }

    #[test]
    fn a_sheared_or_unevenly_scaled_change_has_no_key_form() {
        let uneven = Mat4::from_scale(Vec3::new(1.0, 2.0, 1.0));

        assert_eq!(ParentFrameChange::from_matrix(&uneven), None);
    }
}
