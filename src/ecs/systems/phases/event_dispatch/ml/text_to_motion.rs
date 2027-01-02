#![cfg(feature = "text-to-motion")]

#[cfg(feature = "auto-rig")]
use super::auto_rig::{
    apply_mesh_response, apply_motion_response, apply_rig_response, handle_failed_mesh_generation,
    handle_failed_mesh_status_check, handle_failed_motion_generation, handle_failed_rig_generation,
    handle_failed_rigging_status_check, handle_mesh_server_status, handle_rigging_server_status,
    ServerReadiness,
};
use crate::asset::AssetStorage;
use crate::ecs::world::World;
#[cfg(feature = "auto-rig")]
use thyllore_grpc_client::GrpcRequestKind;
use thyllore_grpc_client::{GrpcResponse, GrpcThreadHandle};

fn take_grpc_responses(world: &World) -> Vec<GrpcResponse> {
    let Some(handle) = world.get_resource::<GrpcThreadHandle>() else {
        return Vec::new();
    };

    let responses = std::iter::from_fn(|| handle.try_recv()).collect();
    responses
}

#[cfg(feature = "auto-rig")]
fn note_unreachable_motion_server(world: &World, message: &str) {
    use crate::ecs::resource::TextToAnimationState;

    log_warn!("Motion server status check failed: {}", message);
    if let Some(mut state) = world.get_resource_mut::<TextToAnimationState>() {
        state.server_ready = false;
    }
}

#[cfg(feature = "auto-rig")]
fn drain_grpc_responses(world: &mut World, assets: &mut AssetStorage) {
    for response in take_grpc_responses(world) {
        match response {
            GrpcResponse::MotionGenerated {
                curves,
                generation_time_ms,
                model_used,
            } => {
                apply_motion_response(world, assets, curves, generation_time_ms, model_used);
            }

            GrpcResponse::MeshGenerated {
                glb_data,
                vertex_count,
                face_count,
                generation_time_ms,
                intermediate_image_png,
            } => {
                apply_mesh_response(
                    world,
                    glb_data,
                    vertex_count,
                    face_count,
                    generation_time_ms,
                    intermediate_image_png,
                );
            }

            GrpcResponse::ServerStatus { ready, .. } => {
                use crate::ecs::resource::TextToAnimationState;
                if let Some(mut state) = world.get_resource_mut::<TextToAnimationState>() {
                    state.server_ready = ready;
                }
            }

            GrpcResponse::MeshServerStatus { ready } => {
                handle_mesh_server_status(world, ServerReadiness::from_flag(ready));
            }

            GrpcResponse::RigGenerated {
                rigged_glb_data,
                joint_count,
                bone_count,
                generation_time_ms,
                ..
            } => {
                apply_rig_response(
                    world,
                    rigged_glb_data,
                    joint_count,
                    bone_count,
                    generation_time_ms,
                );
            }

            GrpcResponse::RiggingServerStatus { ready, .. } => {
                handle_rigging_server_status(world, ServerReadiness::from_flag(ready));
            }

            GrpcResponse::Error { request, message } => {
                route_grpc_error(world, request, &message);
            }
        }
    }
}

#[cfg(not(feature = "auto-rig"))]
fn drain_grpc_responses(world: &mut World, _assets: &mut AssetStorage) {
    for response in take_grpc_responses(world) {
        match response {
            GrpcResponse::MotionGenerated { .. } => {
                log_warn!("MotionGenerated received but auto-rig feature is disabled");
            }
            GrpcResponse::ServerStatus { .. } => {}
            GrpcResponse::Error { request, message } => {
                log_warn!(
                    "gRPC {:?} failed with no active request: {}",
                    request,
                    message
                );
            }
        }
    }
}

#[cfg(feature = "auto-rig")]
fn route_grpc_error(world: &World, request: GrpcRequestKind, message: &str) {
    match request {
        GrpcRequestKind::MotionStatus => note_unreachable_motion_server(world, message),
        GrpcRequestKind::GenerateMotion => handle_failed_motion_generation(world, message),
        GrpcRequestKind::MeshStatus => handle_failed_mesh_status_check(world, message),
        GrpcRequestKind::GenerateMesh => handle_failed_mesh_generation(world, message),
        GrpcRequestKind::RiggingStatus => handle_failed_rigging_status_check(world, message),
        GrpcRequestKind::GenerateRig => handle_failed_rig_generation(world, message),
    }
}

crate::dispatch_prep_hook!("grpc_responses", drain_grpc_responses);

#[cfg(all(test, feature = "auto-rig"))]
mod tests {
    use super::*;
    use crate::ecs::resource::{
        AutoRigState, AutoRigStatus, ServerWait, TextToAnimationState, TextToAnimationStatus,
        TextToMeshState, TextToMeshStatus,
    };

    fn world_with_waiting_mesh_request() -> World {
        let mut world = World::new();
        world.insert_resource(TextToMeshState {
            status: TextToMeshStatus::WaitingForServer,
            ..Default::default()
        });
        world.insert_resource(AutoRigState::default());
        world.insert_resource(TextToAnimationState::default());
        world
    }

    #[test]
    fn a_failed_rigging_status_check_is_noted_by_the_rig_request_alone() {
        let world = world_with_waiting_mesh_request();
        world.resource_mut::<AutoRigState>().status = AutoRigStatus::WaitingForServer;

        route_grpc_error(&world, GrpcRequestKind::RiggingStatus, "refused");

        let rig = world.resource::<AutoRigState>();
        assert_eq!(rig.status, AutoRigStatus::WaitingForServer);
        assert!(rig.server_wait.last_status_check.is_some());
        let mesh = world.resource::<TextToMeshState>();
        assert_eq!(mesh.server_wait, ServerWait::default());
    }

    #[test]
    fn a_failed_motion_generation_reaches_its_request_while_a_mesh_request_waits() {
        let world = world_with_waiting_mesh_request();
        world.resource_mut::<TextToAnimationState>().status =
            TextToAnimationStatus::GeneratingMotion;

        route_grpc_error(&world, GrpcRequestKind::GenerateMotion, "out of memory");

        let animation = world.resource::<TextToAnimationState>();
        assert_eq!(animation.status, TextToAnimationStatus::Error);
        assert_eq!(animation.error_message.as_deref(), Some("out of memory"));
        let mesh = world.resource::<TextToMeshState>();
        assert_eq!(mesh.status, TextToMeshStatus::WaitingForServer);
    }

    #[test]
    fn a_failed_rig_generation_ends_the_animation_request_that_started_it() {
        let world = world_with_waiting_mesh_request();
        world.resource_mut::<AutoRigState>().status = AutoRigStatus::Rigging;
        world.resource_mut::<TextToAnimationState>().status = TextToAnimationStatus::AutoRigging;

        route_grpc_error(&world, GrpcRequestKind::GenerateRig, "bad mesh");

        assert_eq!(
            world.resource::<AutoRigState>().status,
            AutoRigStatus::Error
        );
        assert_eq!(
            world.resource::<TextToAnimationState>().status,
            TextToAnimationStatus::Error
        );
    }
}
