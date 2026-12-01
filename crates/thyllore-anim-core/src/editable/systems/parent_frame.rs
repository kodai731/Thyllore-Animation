use glam::Vec3;
use thyllore_math_core::{
    continuous_euler, euler_degrees_to_quaternion, quaternion_to_euler_degrees,
};

use super::bake::collect_bake_times;
use crate::editable::{curve_add_keyframe, curve_sample};
use crate::editable::{BoneTrack, ParentFrameChange, PropertyCurve};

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
        |translation| change.translation + change.rotation * (change.scale * translation),
    );

    let mut previous_euler = None;
    rekey_channel(
        [
            &mut track.rotation_x,
            &mut track.rotation_y,
            &mut track.rotation_z,
        ],
        0.0,
        |euler_degrees| {
            let rotation = change.rotation * euler_degrees_to_quaternion(&euler_degrees);
            let euler = continuous_euler(quaternion_to_euler_degrees(&rotation), previous_euler);
            previous_euler = Some(euler);
            euler
        },
    );

    rekey_channel(
        [&mut track.scale_x, &mut track.scale_y, &mut track.scale_z],
        1.0,
        |scale| change.scale * scale,
    );
}

fn sample_vector(curves: [&PropertyCurve; 3], time: f32, unkeyed_value: f32) -> Vec3 {
    let [x, y, z] = curves.map(|curve| curve_sample(curve, time).unwrap_or(unkeyed_value));
    Vec3::new(x, y, z)
}

/// Replaces the keys of the three curves of a channel by `changed` of their value at every bake time, in time
/// order; an axis without keys counts as `unkeyed_value`, the value playback gives it.
fn rekey_channel(
    curves: [&mut PropertyCurve; 3],
    unkeyed_value: f32,
    mut changed: impl FnMut(Vec3) -> Vec3,
) {
    let keys: Vec<(f32, Vec3)> = {
        let [x, y, z] = &curves;
        let sampled_curves: [&PropertyCurve; 3] = [x, y, z];

        collect_bake_times(&sampled_curves)
            .into_iter()
            .map(|time| {
                let value = sample_vector(sampled_curves, time, unkeyed_value);
                (time, changed(value))
            })
            .collect()
    };

    for (axis, curve) in curves.into_iter().enumerate() {
        curve.keyframes.clear();
        for (time, value) in &keys {
            curve_add_keyframe(curve, *time, value[axis]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose_transform as compose;
    use glam::{Mat4, Quat};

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
