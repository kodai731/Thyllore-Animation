use crate::ecs::world::Entity;
use glam::Vec3;
use thyllore_render_core::PhysicalCameraParameters;

#[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct CameraComponent {
    pub fov_y: f32,
    pub near_plane: f32,
    pub far_plane: Option<f32>,
    pub physical: PhysicalCameraParameters,
}

impl Default for CameraComponent {
    fn default() -> Self {
        Self {
            fov_y: f32::to_radians(45.0),
            near_plane: 0.1,
            far_plane: None,
            physical: Default::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct CameraAimTarget {
    pub target: Entity,
    pub up_target: Option<Entity>,
    pub aim_axis: Vec3,
    pub up_axis: Vec3,
    pub weight: f32,
}

impl CameraAimTarget {
    /// A glTF / Blender camera looks along -Z with +Y up.
    pub fn look_at(target: Entity) -> Self {
        Self {
            target,
            up_target: None,
            aim_axis: Vec3::new(0.0, 0.0, -1.0),
            up_axis: Vec3::new(0.0, 1.0, 0.0),
            weight: 1.0,
        }
    }
}
