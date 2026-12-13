use glam::Vec3;

use crate::ecs::resource::{Camera, CameraPose};
use crate::helm::components::tool_call::{ShotPreset, SpeedPreset};

#[derive(Clone, Debug)]
pub struct CameraShotTween {
    pub start: CameraPose,
    pub end: CameraPose,
    pub elapsed: f32,
    pub duration: f32,
}

#[derive(Clone, Debug, Default)]
pub struct CameraShotMotion {
    pub active: Option<CameraShotTween>,
}

fn clamp_pitch(pitch: f32) -> f32 {
    let max_pitch = std::f32::consts::FRAC_PI_2 - 0.001;
    pitch.clamp(-max_pitch, max_pitch)
}

pub fn plan_camera_shot(
    camera: &Camera,
    preset: ShotPreset,
    speed: SpeedPreset,
    target: Option<Vec3>,
) -> CameraShotTween {
    let start = camera.pose();
    let mut end = start;

    match preset {
        ShotPreset::LookAtSelection => {
            if let Some(t) = target {
                end.pivot = t;
            }
        }
        ShotPreset::OrbitAroundSelection => {
            if let Some(t) = target {
                end.pivot = t;
            }
            end.yaw += std::f32::consts::TAU;
        }
        ShotPreset::DollyIn => {
            end.distance *= 0.6;
        }
        ShotPreset::DollyOut => {
            end.distance *= 1.6;
        }
        ShotPreset::CraneUp => {
            end.pitch = clamp_pitch(end.pitch + 0.35);
        }
        ShotPreset::CraneDown => {
            end.pitch = clamp_pitch(end.pitch - 0.35);
        }
    }

    let duration = match speed {
        SpeedPreset::Slow => 2.0,
        SpeedPreset::Normal => 1.0,
        SpeedPreset::Fast => 0.5,
    };

    CameraShotTween {
        start,
        end,
        elapsed: 0.0,
        duration,
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

pub fn camera_shot_step(camera: &mut Camera, motion: &mut CameraShotMotion, delta_time: f32) {
    let tween = match &mut motion.active {
        Some(t) => t,
        None => return,
    };

    tween.elapsed += delta_time;
    let t = (tween.elapsed / tween.duration).min(1.0);
    let eased = smoothstep(t);

    let pose = CameraPose {
        pivot: tween.start.pivot.lerp(tween.end.pivot, eased),
        yaw: lerp(tween.start.yaw, tween.end.yaw, eased),
        pitch: lerp(tween.start.pitch, tween.end.pitch, eased),
        distance: lerp(tween.start.distance, tween.end.distance, eased),
    };

    camera.set_pose(pose);

    if t >= 1.0 {
        motion.active = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_camera(pivot: Vec3, yaw: f32, pitch: f32, distance: f32) -> Camera {
        Camera {
            pivot,
            yaw,
            pitch,
            distance,
            initial_pivot: pivot,
            initial_yaw: yaw,
            initial_pitch: pitch,
            initial_distance: distance,
            ..Camera::default()
        }
    }

    #[test]
    fn test_dolly_in_distance() {
        let camera = make_camera(Vec3::new(0.0, 0.0, 0.0), 0.0, 0.0, 10.0);
        let tween = plan_camera_shot(&camera, ShotPreset::DollyIn, SpeedPreset::Normal, None);
        assert_eq!(tween.start.distance, 10.0);
        assert!((tween.end.distance - 6.0).abs() < 1e-6);
    }

    #[test]
    fn test_crane_up_clamp() {
        let camera = make_camera(Vec3::new(0.0, 0.0, 0.0), 0.0, 1.5, 10.0);
        let tween = plan_camera_shot(&camera, ShotPreset::CraneUp, SpeedPreset::Normal, None);
        let max_pitch = std::f32::consts::FRAC_PI_2 - 0.001;
        assert!(tween.end.pitch <= max_pitch);
    }

    #[test]
    fn test_look_at_selection_pivot() {
        let camera = make_camera(Vec3::new(0.0, 0.0, 0.0), 0.0, 0.0, 10.0);
        let target = Vec3::new(1.0, 2.0, 3.0);
        let tween = plan_camera_shot(
            &camera,
            ShotPreset::LookAtSelection,
            SpeedPreset::Normal,
            Some(target),
        );
        assert_eq!(tween.end.pivot, target);
    }

    #[test]
    fn test_step_completion() {
        let mut camera = make_camera(Vec3::new(0.0, 0.0, 0.0), 0.0, 0.0, 10.0);
        let tween = plan_camera_shot(&camera, ShotPreset::DollyIn, SpeedPreset::Normal, None);
        let mut motion = CameraShotMotion {
            active: Some(tween),
        };

        camera_shot_step(&mut camera, &mut motion, 1.0);

        assert!(motion.active.is_none());
        assert!((camera.distance - 6.0).abs() < 1e-6);
    }
}
