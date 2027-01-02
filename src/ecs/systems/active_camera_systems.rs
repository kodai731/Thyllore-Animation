use crate::ecs::component::CameraComponent;
use crate::ecs::resource::{ActiveCamera, Camera, CameraPose};
use crate::ecs::systems::{
    sync_active_camera_switch, sync_camera_aim, sync_camera_curves, without_history,
};
use crate::ecs::world::{Transform, World};
use crate::ecs::FrameContext;
use glam::{EulerRot, Vec3};

const ACTIVE_CAMERA_PIVOT_DISTANCE: f32 = 1.0;

fn advance_camera_rig(ctx: &mut FrameContext) {
    sync_active_camera_switch(ctx.world);
    without_history(ctx.world, |world| {
        sync_camera_curves(world);
        sync_camera_aim(world);
    });
}

crate::frame_prep_hook!("camera_rig", Advance, advance_camera_rig);

/// The view takes the active camera entity's whole pose and lens; without one it is the level editor view.
pub fn sync_active_camera_to_view(world: &mut World) {
    let Some((transform, component)) = take_active_camera_pose(world) else {
        if let Some(mut camera) = world.get_resource_mut::<Camera>() {
            camera.roll = 0.0;
        }
        return;
    };

    let (yaw, pitch_down, roll) = transform.rotation.to_euler(EulerRot::YXZ);
    let forward = transform.rotation * Vec3::NEG_Z;
    let mut camera = world.resource_mut::<Camera>();

    camera.set_pose(CameraPose {
        pivot: transform.translation + forward * ACTIVE_CAMERA_PIVOT_DISTANCE,
        yaw,
        pitch: -pitch_down,
        distance: ACTIVE_CAMERA_PIVOT_DISTANCE,
    });
    camera.roll = roll;
    camera.fov_y = component.fov_y;
    camera.near_plane = component.near_plane;
}

fn take_active_camera_pose(world: &mut World) -> Option<(Transform, CameraComponent)> {
    let entity = world.get_resource::<ActiveCamera>()?.0?;

    let pose = world
        .get_component::<Transform>(entity)
        .cloned()
        .zip(world.get_component::<CameraComponent>(entity).cloned());
    if pose.is_none() {
        world.resource_mut::<ActiveCamera>().0 = None;
    }
    pose
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::systems::{
        compute_camera_direction, compute_camera_position, compute_camera_right, compute_camera_up,
    };
    use glam::Quat;

    #[test]
    fn test_sync_active_camera_success() {
        let mut world = World::new();
        let camera = Camera::default();
        world.insert_resource(camera);

        let entity = world.spawn();
        world.insert_component(
            entity,
            Transform {
                translation: Vec3::new(0.0, 0.0, 10.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(1.0, 1.0, 1.0),
            },
        );
        world.insert_component(
            entity,
            CameraComponent {
                fov_y: f32::to_radians(50.0),
                near_plane: 0.1,
                far_plane: Some(1000.0),
                physical: Default::default(),
            },
        );
        world.insert_resource(ActiveCamera(Some(entity)));

        sync_active_camera_to_view(&mut world);

        let camera = world.resource::<Camera>();
        let pos = compute_camera_position(&camera);
        let dir = compute_camera_direction(&camera);

        assert!((pos.x - 0.0).abs() < 1e-4);
        assert!((pos.y - 0.0).abs() < 1e-4);
        assert!((pos.z - 10.0).abs() < 1e-4);
        assert!((dir.x - 0.0).abs() < 1e-4);
        assert!((dir.y - 0.0).abs() < 1e-4);
        assert!((dir.z - (-1.0)).abs() < 1e-4);
        assert_eq!(camera.fov_y, f32::to_radians(50.0));
        assert_eq!(camera.near_plane, 0.1);
    }

    fn view_of_active_camera(rotation: Quat) -> Camera {
        let mut world = World::new();
        world.insert_resource(Camera::default());

        let entity = world.spawn();
        world.insert_component(
            entity,
            Transform {
                translation: Vec3::new(1.0, 2.0, 3.0),
                rotation,
                scale: Vec3::ONE,
            },
        );
        world.insert_component(entity, CameraComponent::default());
        world.insert_resource(ActiveCamera(Some(entity)));

        sync_active_camera_to_view(&mut world);
        let camera = world.resource::<Camera>().clone();
        camera
    }

    fn assert_view_axes_follow(rotation: Quat) {
        let camera = view_of_active_camera(rotation);

        let position = compute_camera_position(&camera);
        assert!(position.abs_diff_eq(Vec3::new(1.0, 2.0, 3.0), 1e-4));
        assert!(compute_camera_direction(&camera).abs_diff_eq(rotation * Vec3::NEG_Z, 1e-4));
        assert!(compute_camera_right(&camera).abs_diff_eq(rotation * Vec3::X, 1e-4));
        assert!(compute_camera_up(&camera).abs_diff_eq(rotation * Vec3::Y, 1e-4));
    }

    #[test]
    fn a_rolled_camera_rolls_the_view() {
        assert_view_axes_follow(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2));
        assert_view_axes_follow(Quat::from_euler(EulerRot::YXZ, 0.7, -0.4, 1.1));
    }

    #[test]
    fn a_camera_looking_straight_down_keeps_its_heading() {
        assert_view_axes_follow(
            Quat::from_rotation_y(0.6) * Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        );
    }

    #[test]
    fn the_view_is_level_again_without_an_active_camera() {
        let mut world = World::new();
        world.insert_resource(Camera {
            roll: 0.5,
            ..Camera::default()
        });
        world.insert_resource(ActiveCamera(None));

        sync_active_camera_to_view(&mut world);

        assert_eq!(world.resource::<Camera>().roll, 0.0);
    }

    #[test]
    fn test_sync_active_camera_missing_component() {
        let mut world = World::new();
        let camera = Camera::default();
        world.insert_resource(camera);

        let entity = world.spawn();
        world.insert_component(
            entity,
            Transform {
                translation: Vec3::new(0.0, 0.0, 10.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::new(1.0, 1.0, 1.0),
            },
        );

        world.insert_resource(ActiveCamera(Some(entity)));

        sync_active_camera_to_view(&mut world);

        let active = world.resource::<ActiveCamera>();
        assert!(active.0.is_none());

        let camera = world.resource::<Camera>();
        assert_eq!(camera.distance, Camera::default().distance);
    }
}
