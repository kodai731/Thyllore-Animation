use crate::asset::AssetStorage;
use crate::ecs::component::{CameraAimTarget, CameraParam, CAMERA_DOMAIN};
use crate::ecs::events::UiCommand;
use crate::ecs::resource::{ActiveCamera, Camera, ComponentEdit, TimelineState};
use crate::ecs::systems::{
    camera_shot_duration, compute_camera_direction, compute_camera_position, ensure_entity_clip,
    note_edit, plan_camera_orbit_path, plan_camera_shot, resolve_transform_entity,
    scalar_clip_insert_key,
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
            let aim = CameraAimTarget::look_at(resolved_target);
            let is_aimed_already =
                world.get_component::<CameraAimTarget>(camera_entity) == Some(&aim);
            if is_aimed_already && preset == ShotPreset::LookAtSelection {
                return;
            }

            hold_camera_pose_before_shot(world, camera_entity);
            world.insert_component(camera_entity, aim);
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
            hold_camera_pose_before_shot(world, camera_entity);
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

/// The aim and the keys of a shot pose the camera in the frames after it, so the shot's entry holds the
/// pose it found.
fn hold_camera_pose_before_shot(world: &World, camera_entity: Entity) {
    let pose_before_shot = world.get_component::<Transform>(camera_entity).cloned();

    note_edit(
        world,
        ComponentEdit::holding(camera_entity, pose_before_shot, "Camera shot"),
    );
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resource::{ClipLibrary, EditHistory, HistoryCommand, UiToast};
    use crate::ecs::systems::edit_history_systems::test_support::apply_history;
    use crate::ecs::systems::{run_edit_scope, sync_camera_aim};
    use glam::Quat;

    fn spawn_at(world: &mut World, translation: Vec3) -> Entity {
        let entity = world.spawn();
        world.insert_component(
            entity,
            Transform {
                translation,
                ..Transform::default()
            },
        );
        entity
    }

    fn rotation_of(world: &World, entity: Entity) -> Quat {
        world
            .get_component::<Transform>(entity)
            .expect("transform")
            .rotation
    }

    #[test]
    fn undo_of_look_at_selection_turns_the_camera_back_and_redo_aims_it_again() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(UiToast::default());
        world.insert_resource(ClipLibrary::new());
        let camera = spawn_at(&mut world, Vec3::ZERO);
        let target = spawn_at(&mut world, Vec3::new(5.0, 3.0, 2.0));
        world.insert_resource(ActiveCamera(Some(camera)));
        let rotation_before_shot = rotation_of(&world, camera);

        run_edit_scope(&mut world, "Camera shot", |world| {
            handle_camera_shot(
                world,
                &mut assets,
                ShotPreset::LookAtSelection,
                SpeedPreset::Normal,
                Some(target),
            )
        });
        sync_camera_aim(&mut world);
        let aimed_rotation = rotation_of(&world, camera);
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let rotation_after_undo = rotation_of(&world, camera);
        let is_aimed_after_undo = world.has_component::<CameraAimTarget>(camera);
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);
        sync_camera_aim(&mut world);

        assert!(!aimed_rotation.abs_diff_eq(rotation_before_shot, 1e-4));
        assert!(rotation_after_undo.abs_diff_eq(rotation_before_shot, 1e-6));
        assert!(!is_aimed_after_undo);
        assert!(world.has_component::<CameraAimTarget>(camera));
        assert!(rotation_of(&world, camera).abs_diff_eq(aimed_rotation, 1e-6));
    }

    #[test]
    fn look_at_selection_of_the_target_already_aimed_at_leaves_no_entry() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(ClipLibrary::new());
        let camera = spawn_at(&mut world, Vec3::ZERO);
        let target = spawn_at(&mut world, Vec3::new(5.0, 3.0, 2.0));
        world.insert_resource(ActiveCamera(Some(camera)));
        let look_at_target = |world: &mut World, assets: &mut AssetStorage| {
            run_edit_scope(world, "Camera shot", |world| {
                handle_camera_shot(
                    world,
                    assets,
                    ShotPreset::LookAtSelection,
                    SpeedPreset::Normal,
                    Some(target),
                )
            })
        };

        look_at_target(&mut world, &mut assets);
        look_at_target(&mut world, &mut assets);

        assert_eq!(
            world.resource::<EditHistory>().undo_descriptions(),
            ["Camera shot"]
        );
    }
}
