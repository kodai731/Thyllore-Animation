use thyllore_anim_core::normalize_quat;

use crate::ecs::component::CameraAimTarget;
use crate::ecs::systems::aim_solver::{solve_aim_world_rotation, AimSolveInput};
use crate::ecs::world::{Transform, World};

/// Turns every entity with a `CameraAimTarget` towards its target, slerped by the weight.
pub fn sync_camera_aim(world: &mut World) {
    let entities: Vec<_> = world
        .iter_components::<CameraAimTarget>()
        .map(|(e, _)| e)
        .collect();

    for entity in entities {
        let aim = match world.get_component::<CameraAimTarget>(entity) {
            Some(a) => a.clone(),
            None => continue,
        };

        let source_transform = match world.get_component::<Transform>(entity) {
            Some(t) => t.clone(),
            None => continue,
        };

        let target_translation = match world.get_component::<Transform>(aim.target) {
            Some(t) => t.translation,
            None => continue,
        };

        if aim.weight <= 0.0 {
            continue;
        }

        let up_world = if let Some(up_entity) = aim.up_target {
            match world.get_component::<Transform>(up_entity) {
                Some(t) => {
                    let diff = t.translation - source_transform.translation;
                    if diff.length_squared() > 1e-8 {
                        Some(diff.normalize())
                    } else {
                        None
                    }
                }
                None => None,
            }
        } else {
            None
        };

        let input = AimSolveInput {
            source_pos: source_transform.translation,
            source_rot: source_transform.rotation,
            target_pos: target_translation,
            aim_axis: aim.aim_axis,
            up_axis: aim.up_axis,
            up_world,
        };

        if let Some(final_rot) = solve_aim_world_rotation(&input) {
            let current = source_transform.rotation;
            let new_rot = normalize_quat(current.slerp(final_rot, aim.weight));
            world.insert_component::<Transform>(
                entity,
                Transform {
                    translation: source_transform.translation,
                    rotation: new_rot,
                    scale: source_transform.scale,
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Quat, Vec3};

    #[test]
    fn test_aim_rotation_towards_target() {
        let mut world = World::new();

        let camera_entity = world.spawn();
        world.insert_component::<Transform>(
            camera_entity,
            Transform {
                translation: Vec3::new(0.0, 0.0, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(1.0, 1.0, 1.0),
            },
        );

        let target_entity = world.spawn();
        world.insert_component::<Transform>(
            target_entity,
            Transform {
                translation: Vec3::new(0.0, 0.0, -5.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(1.0, 1.0, 1.0),
            },
        );

        world.insert_component::<CameraAimTarget>(
            camera_entity,
            CameraAimTarget::look_at(target_entity),
        );

        sync_camera_aim(&mut world);

        let cam = world.get_component::<Transform>(camera_entity).unwrap();
        let forward = cam.rotation * Vec3::new(0.0, 0.0, -1.0);
        assert!(
            (forward - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5,
            "Forward should be near (0,0,-1), got {:?}",
            forward
        );

        world.insert_component::<Transform>(
            target_entity,
            Transform {
                translation: Vec3::new(5.0, 0.0, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(1.0, 1.0, 1.0),
            },
        );

        sync_camera_aim(&mut world);

        let cam = world.get_component::<Transform>(camera_entity).unwrap();
        let forward = cam.rotation * Vec3::new(0.0, 0.0, -1.0);
        assert!(
            (forward - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-4,
            "Forward should be near (1,0,0), got {:?}",
            forward
        );

        let up = cam.rotation * Vec3::new(0.0, 1.0, 0.0);
        assert!(
            (up - Vec3::new(0.0, 1.0, 0.0)).length() < 1e-3,
            "Up should be near (0,1,0), got {:?}",
            up
        );
    }

    #[test]
    fn test_weight_zero_no_rotation_change() {
        let mut world = World::new();

        let camera_entity = world.spawn();
        let initial_rotation = Quat::IDENTITY;
        world.insert_component::<Transform>(
            camera_entity,
            Transform {
                translation: Vec3::new(0.0, 0.0, 0.0),
                rotation: initial_rotation,
                scale: Vec3::new(1.0, 1.0, 1.0),
            },
        );

        let target_entity = world.spawn();
        world.insert_component::<Transform>(
            target_entity,
            Transform {
                translation: Vec3::new(5.0, 0.0, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(1.0, 1.0, 1.0),
            },
        );

        let mut aim = CameraAimTarget::look_at(target_entity);
        aim.weight = 0.0;
        world.insert_component::<CameraAimTarget>(camera_entity, aim);

        sync_camera_aim(&mut world);

        let cam = world.get_component::<Transform>(camera_entity).unwrap();
        assert!(
            cam.rotation.abs_diff_eq(initial_rotation, 1e-8),
            "Rotation should not change with weight 0, got {:?} vs {:?}",
            cam.rotation,
            initial_rotation
        );
    }
}
