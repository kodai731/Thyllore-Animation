use crate::asset::AssetStorage;
use crate::ecs::component::{CameraAimTarget, CameraParam, CAMERA_DOMAIN};
use crate::ecs::events::UiCommand;
use crate::ecs::resource::{ActiveCamera, Camera, TimelineState};
use crate::ecs::systems::{
    camera_shot_duration, compute_camera_direction, compute_camera_position, ensure_entity_clip,
    plan_camera_orbit_path, plan_camera_shot, resolve_transform_entity, scalar_clip_insert_key,
};
use crate::ecs::world::{Entity, Transform, World};
use crate::helm::components::tool_call::{ShotPreset, SpeedPreset};
use glam::Vec3;
use thyllore_vulkan_core::resource::GraphicsResources;

#[derive(Clone, Debug, thyllore_history_core::EditLabel)]
pub enum CameraRigEvent {
    #[edit_label("Camera shot")]
    Shot {
        preset: ShotPreset,
        speed: SpeedPreset,
        target: Option<Entity>,
    },
    #[cfg(feature = "ml")]
    #[edit_label("Camera direction")]
    Direction {
        utterance: String,
        target: Option<Entity>,
    },
    #[edit_label("Set active camera")]
    SetActive(Option<Entity>),
}

impl UiCommand for CameraRigEvent {
    fn apply(self: Box<Self>, world: &mut World, assets: &mut AssetStorage, _: &GraphicsResources) {
        match *self {
            CameraRigEvent::Shot {
                preset,
                speed,
                target,
            } => handle_camera_shot(world, assets, preset, speed, target),
            #[cfg(feature = "ml")]
            CameraRigEvent::Direction { utterance, .. } => {
                super::camera_direction::handle_camera_direction(world, assets, &utterance)
            }
            CameraRigEvent::SetActive(target) => {
                if let Some(mut active_camera) = world.get_resource_mut::<ActiveCamera>() {
                    active_camera.0 = target;
                }
            }
        }
    }
}

fn handle_camera_shot(
    world: &mut World,
    assets: &mut AssetStorage,
    preset: ShotPreset,
    speed: SpeedPreset,
    target: Option<Entity>,
) {
    let is_look_at_orbit = matches!(
        preset,
        ShotPreset::LookAtSelection | ShotPreset::OrbitAroundSelection
    );

    if is_look_at_orbit {
        let active_camera = world.resource::<ActiveCamera>();
        if let (Some(camera_entity), Some(target_entity)) = (active_camera.0, target) {
            drop(active_camera);
            let resolved_target = resolve_transform_entity(world, target_entity);
            world.insert_component(camera_entity, CameraAimTarget::look_at(resolved_target));
            if preset == ShotPreset::OrbitAroundSelection {
                key_camera_orbit(world, assets, camera_entity, resolved_target, speed);
            }
            return;
        }
    }

    let is_dolly_crane = matches!(
        preset,
        ShotPreset::DollyIn | ShotPreset::DollyOut | ShotPreset::CraneUp | ShotPreset::CraneDown
    );

    if is_dolly_crane {
        let active_camera = world.resource::<ActiveCamera>();
        if let Some(camera_entity) = active_camera.0 {
            drop(active_camera);

            let camera = world.resource::<Camera>();
            let forward = compute_camera_direction(&camera);
            let current_pos = compute_camera_position(&camera);
            drop(camera);

            let target_pos = match preset {
                ShotPreset::DollyIn => current_pos + forward * 3.0,
                ShotPreset::DollyOut => current_pos - forward * 3.0,
                ShotPreset::CraneUp => Vec3::new(current_pos.x, current_pos.y + 3.0, current_pos.z),
                ShotPreset::CraneDown => {
                    Vec3::new(current_pos.x, current_pos.y - 3.0, current_pos.z)
                }
                _ => unreachable!(),
            };

            let start_pos = world
                .get_component::<Transform>(camera_entity)
                .map_or(current_pos, |transform| transform.translation);
            let path = [(0.0, start_pos), (camera_shot_duration(speed), target_pos)];
            key_camera_translation(world, assets, camera_entity, &path);

            return;
        }
    }

    let target_pos = if let Some(entity) = target {
        let transform_entity = resolve_transform_entity(world, entity);
        world
            .get_component::<crate::ecs::world::Transform>(transform_entity)
            .map(|t| t.translation)
    } else {
        None
    };

    let camera = world.resource::<Camera>();
    let tween = plan_camera_shot(&camera, preset, speed, target_pos);
    drop(camera);

    let mut motion = world.resource_mut::<crate::ecs::systems::CameraShotMotion>();
    motion.active = Some(tween);
}

fn key_camera_orbit(
    world: &mut World,
    assets: &mut AssetStorage,
    camera_entity: Entity,
    target_entity: Entity,
    speed: SpeedPreset,
) {
    let translation_of = |entity: Entity| {
        world
            .get_component::<Transform>(entity)
            .map(|transform| transform.translation)
    };
    let (Some(camera_pos), Some(center)) =
        (translation_of(camera_entity), translation_of(target_entity))
    else {
        return;
    };

    let path = plan_camera_orbit_path(camera_pos, center, speed);
    key_camera_translation(world, assets, camera_entity, &path);
}

/// Keys the camera entity's position at each (seconds from the current time, position).
fn key_camera_translation(
    world: &mut World,
    assets: &mut AssetStorage,
    camera_entity: Entity,
    path: &[(f32, Vec3)],
) {
    let start_time = world.resource::<TimelineState>().current_time;
    let clip_id = ensure_entity_clip(world, assets, camera_entity, &CAMERA_DOMAIN);
    let axes = [
        (CameraParam::TranslationX.property_type(), 0),
        (CameraParam::TranslationY.property_type(), 1),
        (CameraParam::TranslationZ.property_type(), 2),
    ];

    super::scalar_curve::edit_clip(world, clip_id, |clip| {
        for (property_type, axis) in axes {
            for (seconds, position) in path {
                scalar_clip_insert_key(clip, property_type, start_time + seconds, position[axis]);
            }
        }
    });
}
