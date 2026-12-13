use glam::{Quat, Vec3};
use thyllore_anim_core::normalize_quat;

#[derive(Clone, Copy, Debug)]
pub struct AimSolveInput {
    pub source_pos: Vec3,
    pub source_rot: Quat,
    pub target_pos: Vec3,
    pub aim_axis: Vec3,
    pub up_axis: Vec3,
    pub up_world: Option<Vec3>,
}

/// World rotation that points `aim_axis` of the source at the target, twisted so its up axis follows
/// `up_world`; `None` when source and target coincide.
pub fn solve_aim_world_rotation(input: &AimSolveInput) -> Option<Quat> {
    let direction = input.target_pos - input.source_pos;
    if direction.length_squared() < 1e-8 {
        return None;
    }
    let direction = direction.normalize();

    let current_aim = input.source_rot * input.aim_axis;
    let aim_rotation = rotation_between_vectors(current_aim, direction);

    let up_world = input.up_world.unwrap_or(input.up_axis);
    let rotated_up = aim_rotation * (input.source_rot * input.up_axis);
    let desired_up = up_world - direction * direction.dot(up_world);
    let actual_up = rotated_up - direction * direction.dot(rotated_up);

    let final_rot = if desired_up.length_squared() > 1e-8 && actual_up.length_squared() > 1e-8 {
        let twist = rotation_between_vectors(actual_up.normalize(), desired_up.normalize());
        normalize_quat(twist * aim_rotation * input.source_rot)
    } else {
        normalize_quat(aim_rotation * input.source_rot)
    };

    Some(final_rot)
}

pub(crate) fn rotation_between_vectors(from: Vec3, to: Vec3) -> Quat {
    let from_n = from.normalize();
    let to_n = to.normalize();
    let dot = from_n.dot(to_n);

    if dot > 0.9999 {
        return Quat::from_xyzw(0.0, 0.0, 0.0, 1.0);
    }

    if dot < -0.9999 {
        let perp = if from_n.x.abs() < 0.9 {
            Vec3::new(1.0, 0.0, 0.0)
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let axis = from_n.cross(perp).normalize();
        return Quat::from_xyzw(axis.x, axis.y, axis.z, 0.0);
    }

    let axis = from_n.cross(to_n);
    let s = ((1.0 + dot) * 2.0).sqrt();
    let inv_s = 1.0 / s;
    normalize_quat(Quat::from_xyzw(
        axis.x * inv_s,
        axis.y * inv_s,
        axis.z * inv_s,
        s * 0.5,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_aim_at_same_axis_near_identity() {
        let input = AimSolveInput {
            source_pos: Vec3::new(0.0, 0.0, 0.0),
            source_rot: Quat::IDENTITY,
            target_pos: Vec3::new(0.0, 0.0, 5.0),
            aim_axis: Vec3::new(0.0, 0.0, 1.0),
            up_axis: Vec3::new(0.0, 1.0, 0.0),
            up_world: None,
        };

        let rot = solve_aim_world_rotation(&input).expect("should not be None");
        let z_rotated = rot * Vec3::new(0.0, 0.0, 1.0);
        assert!(
            (z_rotated - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-5,
            "Z-axis rotated result should be near (0,0,1), got {:?}",
            z_rotated
        );
    }

    #[test]
    fn test_aim_at_x_axis_up_maintained() {
        let input = AimSolveInput {
            source_pos: Vec3::new(0.0, 0.0, 0.0),
            source_rot: Quat::IDENTITY,
            target_pos: Vec3::new(5.0, 0.0, 0.0),
            aim_axis: Vec3::new(0.0, 0.0, 1.0),
            up_axis: Vec3::new(0.0, 1.0, 0.0),
            up_world: None,
        };

        let rot = solve_aim_world_rotation(&input).expect("should not be None");
        let z_rotated = rot * Vec3::new(0.0, 0.0, 1.0);
        assert!(
            (z_rotated - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-5,
            "Z-axis rotated result should be near (1,0,0), got {:?}",
            z_rotated
        );

        let y_rotated = rot * Vec3::new(0.0, 1.0, 0.0);
        assert!(
            (y_rotated - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-5,
            "Y-axis rotated result should be near (0,1,0), got {:?}",
            y_rotated
        );
    }

    #[test]
    fn test_aim_source_equals_target_returns_none() {
        let input = AimSolveInput {
            source_pos: Vec3::new(1.0, 2.0, 3.0),
            source_rot: Quat::IDENTITY,
            target_pos: Vec3::new(1.0, 2.0, 3.0),
            aim_axis: Vec3::new(0.0, 0.0, 1.0),
            up_axis: Vec3::new(0.0, 1.0, 0.0),
            up_world: None,
        };

        assert!(
            solve_aim_world_rotation(&input).is_none(),
            "should return None when source equals target"
        );
    }
}
