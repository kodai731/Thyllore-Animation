#![cfg(feature = "ml")]

use crate::asset::AssetStorage;
use crate::ecs::component::{CameraParam, CAMERA_DOMAIN};
use crate::ecs::resource::{ActiveCamera, Camera, CommandFeedback, HelmState, TimelineState};
use crate::ecs::systems::{
    compute_camera_direction, compute_camera_position, compute_camera_right, compute_camera_up,
    ensure_entity_clip, scalar_clip_insert_key,
};
use crate::ecs::world::{Entity, World};
use thyllore_ml_core::camera_direction::{
    build_movement_caption, generate_camera_poses, poses_to_keyframe_tuples,
    transform_poses_to_world, CameraKeyParam,
};

pub(super) fn handle_camera_direction(
    world: &mut World,
    assets: &mut AssetStorage,
    utterance: &str,
    target: Option<Entity>,
) {
    let active_camera = world.resource::<ActiveCamera>();
    let camera_entity = match active_camera.0 {
        Some(e) => e,
        None => {
            log_warn!("camera_direction: no active camera for '{}'", utterance);
            let mut state = world.resource_mut::<HelmState>();
            state.feedback = Some(CommandFeedback::Report(
                "camera_direction: no active camera".to_string(),
            ));
            return;
        }
    };
    drop(active_camera);

    let paths = match thyllore_ml_core::model_path::resolve_camera_direction_model_paths() {
        Some(p) => p,
        None => {
            log_error!("camera_direction: model not found for '{}'", utterance);
            let mut state = world.resource_mut::<HelmState>();
            state.feedback = Some(CommandFeedback::Report(
                "camera_direction: model not found".to_string(),
            ));
            return;
        }
    };

    let Some(caption) = build_movement_caption(utterance) else {
        log_warn!(
            "camera_direction: no movement keyword recognized in '{}'",
            utterance
        );
        let mut state = world.resource_mut::<HelmState>();
        state.feedback = Some(CommandFeedback::Report(format!(
            "camera_direction: no movement keyword recognized in '{}'",
            utterance
        )));
        return;
    };

    let poses = match generate_camera_poses(&paths, &caption) {
        Ok(p) => p,
        Err(e) => {
            log_error!(
                "camera_direction: generation failed for '{}' (caption '{}'): {}",
                utterance,
                caption,
                e
            );
            let mut state = world.resource_mut::<HelmState>();
            state.feedback = Some(CommandFeedback::DispatchError(format!(
                "camera_direction: {}",
                e
            )));
            return;
        }
    };

    let camera_to_world = {
        let camera = world.resource::<Camera>();
        camera_to_world_matrix(&camera)
    };
    let world_poses = transform_poses_to_world(&camera_to_world, &poses);
    let tuples = poses_to_keyframe_tuples(&world_poses, 30.0, 5);

    let current_time = world.resource::<TimelineState>().current_time;

    let clip_id = ensure_entity_clip(world, assets, camera_entity, &CAMERA_DOMAIN);

    let n = tuples.len();

    super::scalar_curve::edit_clip(world, clip_id, "Camera direction", |clip| {
        for (time, param, value) in tuples {
            scalar_clip_insert_key(
                clip,
                camera_param_from_key(param).property_type(),
                current_time + time,
                value,
            );
        }
    });

    log!(
        "camera_direction: {} keys from '{}' (caption '{}')",
        n,
        utterance,
        caption
    );
    let mut state = world.resource_mut::<HelmState>();
    state.feedback = Some(CommandFeedback::Executed(format!(
        "camera_direction: {} keys from '{}'",
        n, caption
    )));
}

fn camera_to_world_matrix(camera: &Camera) -> [[f32; 4]; 4] {
    let right = compute_camera_right(camera);
    let up = compute_camera_up(camera);
    let backward = -compute_camera_direction(camera);
    let position = compute_camera_position(camera);
    [
        [right.x, up.x, backward.x, position.x],
        [right.y, up.y, backward.y, position.y],
        [right.z, up.z, backward.z, position.z],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

fn camera_param_from_key(key: CameraKeyParam) -> CameraParam {
    match key {
        CameraKeyParam::TranslationX => CameraParam::TranslationX,
        CameraKeyParam::TranslationY => CameraParam::TranslationY,
        CameraKeyParam::TranslationZ => CameraParam::TranslationZ,
        CameraKeyParam::RotationX => CameraParam::RotationX,
        CameraKeyParam::RotationY => CameraParam::RotationY,
        CameraKeyParam::RotationZ => CameraParam::RotationZ,
    }
}
