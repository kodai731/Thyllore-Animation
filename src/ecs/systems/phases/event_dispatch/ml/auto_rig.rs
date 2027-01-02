#![cfg(feature = "auto-rig")]

use crate::asset::AssetStorage;
use crate::ecs::events::{ModelLoadSource, UiCommand};
use crate::ecs::world::World;
use thyllore_vulkan_core::resource::GraphicsResources;

#[derive(Clone, Debug, thyllore_history_core::EditLabel)]
pub enum AutoRigEvent {
    TextToAnimationGenerate {
        prompt: String,
        duration_seconds: f32,
    },
    TextToAnimationCancel,
    ModelLoadedFromMemory {
        source: ModelLoadSource,
        entity: crate::ecs::world::Entity,
    },
    TextToMeshGenerate {
        prompt: String,
        target_faces: u32,
        seed: u32,
        input_mode: thyllore_grpc_client::MeshInputMode,
        input_image_png: Option<Vec<u8>>,
        model_type: thyllore_grpc_client::MeshModelType,
        t2i_model_type: thyllore_grpc_client::TextToImageModelType,
    },
    TextToMeshApply,
    TextToMeshCancel,
    AutoRigGenerate {
        num_sample_points: u32,
    },
    AutoRigApply,
    AutoRigDiscard,
}

impl UiCommand for AutoRigEvent {
    fn apply(self: Box<Self>, world: &mut World, assets: &mut AssetStorage, _: &GraphicsResources) {
        let events = [*self];
        dispatch_text_to_animation_events(&events, world, assets);
        dispatch_model_loaded_for_animation(&events, world);
        dispatch_text_to_mesh_events(&events, world);
        dispatch_auto_rig_events(&events, world);
    }
}

fn dispatch_text_to_animation_events(
    events: &[AutoRigEvent],
    world: &mut crate::ecs::world::World,
    assets: &crate::asset::AssetStorage,
) {
    use crate::ecs::resource::{AutoRigState, TextToAnimationState};
    use crate::ecs::systems::{
        auto_rig_submit, detect_rig_presence, text_to_animation_begin, text_to_animation_cancel,
        RigPresence,
    };
    use thyllore_grpc_client::{GrpcRequest, GrpcThreadHandle, TextToMotionRequest};

    const DEFAULT_ENDPOINT: &str = "http://localhost:50051";

    for event in events {
        match event {
            AutoRigEvent::TextToAnimationGenerate {
                prompt,
                duration_seconds,
            } => {
                let entity = match resolve_entity_with_glb_source(world) {
                    Some(e) => e,
                    None => {
                        let mut state = world.resource_mut::<TextToAnimationState>();
                        crate::ecs::systems::text_to_animation_mark_error(
                            &mut state,
                            "No model selected".to_string(),
                        );
                        log_warn!("TextToAnimation: the selection is not a model");
                        continue;
                    }
                };

                let glb_data = match read_glb_bytes(world, entity) {
                    Some(data) => data,
                    None => {
                        let mut state = world.resource_mut::<TextToAnimationState>();
                        crate::ecs::systems::text_to_animation_mark_error(
                            &mut state,
                            "Failed to read GLB bytes".to_string(),
                        );
                        continue;
                    }
                };

                let rig_present = detect_rig_presence(
                    crate::ecs::systems::model_load_systems::find_active_model_component(world),
                    assets,
                );

                let server_failure = find_motion_server_failure(world, rig_present);
                if let Some(failure) = server_failure {
                    let mut state = world.resource_mut::<TextToAnimationState>();
                    crate::ecs::systems::text_to_animation_mark_error(&mut state, failure);
                    continue;
                }

                if !world.contains_resource::<GrpcThreadHandle>() {
                    let handle = GrpcThreadHandle::spawn(DEFAULT_ENDPOINT);
                    world.insert_resource(handle);
                    log!(
                        "TextToAnimation: spawned gRPC thread ({})",
                        DEFAULT_ENDPOINT
                    );
                }

                {
                    let mut state = world.resource_mut::<TextToAnimationState>();
                    text_to_animation_begin(
                        &mut state,
                        prompt.clone(),
                        *duration_seconds,
                        entity,
                        rig_present,
                    );
                }

                let handle = match world.get_resource::<GrpcThreadHandle>() {
                    Some(h) => h,
                    None => continue,
                };

                match rig_present {
                    RigPresence::Present => {
                        log!(
                            "TextToAnimation: skipping auto-rig, sending GenerateMotion (prompt='{}', duration={}s)",
                            prompt,
                            duration_seconds
                        );
                        handle.send(GrpcRequest::GenerateMotion(TextToMotionRequest {
                            prompt: prompt.clone(),
                            duration_seconds: *duration_seconds,
                            target_fps: 30,
                            glb_data,
                        }));
                    }
                    RigPresence::Absent => {
                        log!(
                            "TextToAnimation: no rig detected, starting auto-rig first (prompt='{}')",
                            prompt
                        );
                        drop(handle);
                        let Some(handle) = world.get_resource::<GrpcThreadHandle>() else {
                            continue;
                        };
                        let mut auto_rig_state = world.resource_mut::<AutoRigState>();
                        auto_rig_submit(&mut auto_rig_state, &*handle, glb_data, entity);
                    }
                }
            }

            AutoRigEvent::TextToAnimationCancel => {
                let mut state = world.resource_mut::<TextToAnimationState>();
                text_to_animation_cancel(&mut state);
                log!("TextToAnimation: cancelled");
            }

            _ => {}
        }
    }
}

fn resolve_entity_with_glb_source(
    world: &crate::ecs::world::World,
) -> Option<crate::ecs::world::Entity> {
    use crate::ecs::resource::EntitySelection;

    let selected = {
        let hierarchy = world.resource::<EntitySelection>();
        hierarchy.selected_entity?
    };

    resolve_parent_with_glb_source(world, selected)
}

fn read_glb_bytes(
    world: &crate::ecs::world::World,
    entity: crate::ecs::world::Entity,
) -> Option<Vec<u8>> {
    match crate::ecs::systems::model_load_systems::read_model_glb(world, entity)? {
        Ok(data) => Some(data),
        Err(e) => {
            log_error!("Failed to read GLB bytes from entity: {}", e);
            None
        }
    }
}

fn dispatch_model_loaded_for_animation(
    events: &[AutoRigEvent],
    world: &mut crate::ecs::world::World,
) {
    use crate::ecs::resource::{TextToAnimationState, TextToAnimationStatus};
    use crate::ecs::systems::text_to_animation_advance_to_motion;
    use thyllore_grpc_client::{GrpcRequest, GrpcThreadHandle, TextToMotionRequest};

    for event in events {
        if let AutoRigEvent::ModelLoadedFromMemory { source, entity } = event {
            let entity = *entity;
            log!(
                "dispatch_model_loaded_for_animation: received ModelLoadedFromMemory({:?})",
                source
            );
            if *source != ModelLoadSource::AutoRigOutput {
                continue;
            }
            let current_status = {
                let state = world.resource::<TextToAnimationState>();
                state.status.clone()
            };
            log!(
                "dispatch_model_loaded_for_animation: TextToAnimationStatus={:?}",
                current_status
            );
            if current_status != TextToAnimationStatus::AutoRigApplying {
                continue;
            }

            let glb_data = match read_glb_bytes(world, entity) {
                Some(data) => data,
                None => {
                    let mut state = world.resource_mut::<TextToAnimationState>();
                    crate::ecs::systems::text_to_animation_mark_error(
                        &mut state,
                        "Failed to read rigged GLB after load".to_string(),
                    );
                    continue;
                }
            };

            let (prompt, duration) = {
                let mut state = world.resource_mut::<TextToAnimationState>();
                text_to_animation_advance_to_motion(&mut state);
                state.target_entity = Some(entity);
                (state.prompt.clone(), state.duration_seconds)
            };

            log!(
                "TextToAnimation: rigged model loaded, sending GenerateMotion (prompt='{}')",
                prompt
            );

            if let Some(handle) = world.get_resource::<GrpcThreadHandle>() {
                handle.send(GrpcRequest::GenerateMotion(TextToMotionRequest {
                    prompt,
                    duration_seconds: duration,
                    target_fps: 30,
                    glb_data,
                }));
            }
        }
    }
}

pub(super) fn apply_motion_response(
    world: &mut crate::ecs::world::World,
    assets: &mut crate::asset::AssetStorage,
    curves: Vec<thyllore_grpc_client::RawAnimationCurve>,
    generation_time_ms: f32,
    model_used: String,
) {
    use crate::ecs::resource::{
        ClipLibrary, TextToAnimationState, TextToAnimationStatus, TimelineState,
    };
    use crate::ecs::systems::{
        find_model_skeleton, text_to_animation_mark_done, text_to_animation_mark_error,
        text_to_animation_set_motion_result,
    };
    use thyllore_grpc_client::convert_motion_response_to_clip;

    let (prompt, duration, target_entity) = {
        let state = world.resource::<TextToAnimationState>();
        if state.status != TextToAnimationStatus::GeneratingMotion {
            return;
        }
        (
            state.prompt.clone(),
            state.duration_seconds,
            state.target_entity,
        )
    };

    let target_skeleton =
        target_entity.and_then(|model_entity| find_model_skeleton(world, assets, model_entity));
    let Some(target_skeleton) = target_skeleton else {
        log_error!("TextToAnimation: the model the motion was generated for left the scene");
        text_to_animation_mark_error(
            &mut world.resource_mut::<TextToAnimationState>(),
            "The model the motion was generated for is no longer in the scene".to_string(),
        );
        return;
    };
    let bone_name_to_id = target_skeleton.bone_name_to_id.clone();

    let clip_name = format!("t2a_{}", prompt_to_snake_case(&prompt, 30));
    let clip = convert_motion_response_to_clip(&curves, duration, &bone_name_to_id);
    let track_count = clip.tracks.len();

    log!(
        "TextToAnimation: generated clip '{}' with {} tracks in {:.0}ms (model: {})",
        clip_name,
        track_count,
        generation_time_ms,
        model_used
    );

    {
        let mut state = world.resource_mut::<TextToAnimationState>();
        text_to_animation_set_motion_result(&mut state, clip, generation_time_ms, model_used);
    }

    let clip = {
        let mut state = world.resource_mut::<TextToAnimationState>();
        state.generated_clip.take()
    };

    if let Some(clip) = clip {
        let mut clip_library = world.resource_mut::<ClipLibrary>();
        let new_id = crate::ecs::systems::clip_library_register_and_activate(
            &mut clip_library,
            assets,
            &clip_name,
            clip,
        );
        drop(clip_library);

        world.resource_mut::<TimelineState>().current_clip_id = Some(new_id);

        let mut state = world.resource_mut::<TextToAnimationState>();
        text_to_animation_mark_done(&mut state);

        log!("TextToAnimation: applied clip (id={})", new_id);
    }
}

pub(super) fn apply_mesh_response(
    world: &mut crate::ecs::world::World,
    glb_data: Vec<u8>,
    vertex_count: u32,
    face_count: u32,
    generation_time_ms: f32,
    intermediate_image_png: Option<Vec<u8>>,
) {
    use crate::ecs::resource::{TextToMeshState, TextToMeshStatus};

    let mut state = world.resource_mut::<TextToMeshState>();
    if state.status != TextToMeshStatus::Generating {
        return;
    }

    log!(
        "TextToMesh: received GLB ({} bytes, {} vertices, {} faces) in {:.0}ms",
        glb_data.len(),
        vertex_count,
        face_count,
        generation_time_ms
    );

    if let Some(ref png_data) = intermediate_image_png {
        let path = "log/text_to_mesh_intermediate.png";
        if let Err(e) = std::fs::write(path, png_data) {
            log_warn!("Failed to save intermediate image: {}", e);
        } else {
            log!("TextToMesh: saved intermediate image to {}", path);
        }
    }

    state.status = TextToMeshStatus::Generated;
    state.glb_data = Some(glb_data);
    state.vertex_count = Some(vertex_count);
    state.face_count = Some(face_count);
    state.generation_time_ms = Some(generation_time_ms);
    state.intermediate_image_png = intermediate_image_png;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ServerReadiness {
    Ready,
    NotReady,
}

impl ServerReadiness {
    pub(super) fn from_flag(ready: bool) -> Self {
        if ready {
            Self::Ready
        } else {
            Self::NotReady
        }
    }
}

const STATUS_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);
const SERVER_RESTARTING_MESSAGE: &str =
    "The generation server is restarting. Generate again in a few seconds";

fn note_server_not_ready(wait: &mut crate::ecs::resource::ServerWait) {
    *wait = crate::ecs::resource::ServerWait {
        last_status_check: Some(std::time::Instant::now()),
        unreachable_since: None,
    };
}

fn is_status_poll_due(wait: &crate::ecs::resource::ServerWait) -> bool {
    wait.last_status_check
        .is_some_and(|last_check| last_check.elapsed() >= STATUS_POLL_INTERVAL)
}

/// Whether a status check goes out now; the next one is due only after this one was answered.
fn begin_due_status_check(wait: &mut crate::ecs::resource::ServerWait) -> bool {
    if !is_status_poll_due(wait) {
        return false;
    }

    wait.last_status_check = None;
    true
}

/// Whether a request goes on waiting after a status check that did not reach the server.
fn keep_waiting_for_unreachable_server(wait: &mut crate::ecs::resource::ServerWait) -> bool {
    let now = std::time::Instant::now();
    let unreachable_since = *wait.unreachable_since.get_or_insert(now);
    if now.duration_since(unreachable_since) >= thyllore_grpc_client::SERVER_STARTUP_TIMEOUT {
        return false;
    }

    wait.last_status_check = Some(now);
    true
}

/// Why a request of the engine's own server cannot be answered any more.
fn find_server_loss(world: &World) -> Option<String> {
    use crate::ecs::resource::GrpcServerProcess;

    let mut server = world.get_resource_mut::<GrpcServerProcess>()?;
    let is_lasting_or_restarting = server.is_running() || server.is_stopping();
    if is_lasting_or_restarting || thyllore_grpc_client::is_training_server_listening() {
        return None;
    }

    let reason = server
        .last_error
        .clone()
        .unwrap_or_else(|| "The generation server is not running".to_string());
    Some(reason)
}

/// Why a request stops waiting after a status check that did not reach the server.
fn find_wait_failure(
    world: &World,
    wait: &mut crate::ecs::resource::ServerWait,
    check_error: &str,
) -> Option<String> {
    if let Some(server_loss) = find_server_loss(world) {
        return Some(server_loss);
    }
    if keep_waiting_for_unreachable_server(wait) {
        return None;
    }

    Some(check_error.to_string())
}

fn fail_text_to_mesh(state: &mut crate::ecs::resource::TextToMeshState, message: &str) {
    log_error!("TextToMesh: error - {}", message);
    state.status = crate::ecs::resource::TextToMeshStatus::Error;
    state.error_message = Some(message.to_string());
    state.pending_request = None;
}

pub(super) fn handle_failed_mesh_status_check(world: &World, message: &str) {
    use crate::ecs::resource::{TextToMeshState, TextToMeshStatus};

    let mut state = world.resource_mut::<TextToMeshState>();
    if state.status != TextToMeshStatus::WaitingForServer {
        return;
    }

    if let Some(failure) = find_wait_failure(world, &mut state.server_wait, message) {
        fail_text_to_mesh(&mut state, &failure);
    }
}

pub(super) fn handle_failed_mesh_generation(world: &World, message: &str) {
    use crate::ecs::resource::{TextToMeshState, TextToMeshStatus};

    let mut state = world.resource_mut::<TextToMeshState>();
    if state.status == TextToMeshStatus::Generating {
        fail_text_to_mesh(&mut state, message);
    }
}

fn fail_auto_rig(world: &World, message: &str) {
    use crate::ecs::resource::{
        AutoRigState, AutoRigStatus, TextToAnimationState, TextToAnimationStatus,
    };
    use crate::ecs::systems::text_to_animation_mark_error;

    log_error!("AutoRig: error - {}", message);
    let mut rig = world.resource_mut::<AutoRigState>();
    rig.status = AutoRigStatus::Error;
    rig.error_message = Some(message.to_string());
    rig.source_glb_data = None;
    drop(rig);

    let mut animation = world.resource_mut::<TextToAnimationState>();
    if animation.status == TextToAnimationStatus::AutoRigging {
        text_to_animation_mark_error(&mut animation, message.to_string());
    }
}

pub(super) fn handle_failed_rigging_status_check(world: &World, message: &str) {
    use crate::ecs::resource::{AutoRigState, AutoRigStatus};

    let mut state = world.resource_mut::<AutoRigState>();
    if state.status != AutoRigStatus::WaitingForServer {
        return;
    }
    let wait_failure = find_wait_failure(world, &mut state.server_wait, message);
    drop(state);

    if let Some(failure) = wait_failure {
        fail_auto_rig(world, &failure);
    }
}

pub(super) fn handle_failed_rig_generation(world: &World, message: &str) {
    use crate::ecs::resource::{AutoRigState, AutoRigStatus};

    let is_rigging = world.resource::<AutoRigState>().status == AutoRigStatus::Rigging;
    if is_rigging {
        fail_auto_rig(world, message);
    }
}

pub(super) fn handle_failed_motion_generation(world: &World, message: &str) {
    use crate::ecs::resource::{TextToAnimationState, TextToAnimationStatus};
    use crate::ecs::systems::text_to_animation_mark_error;

    let mut state = world.resource_mut::<TextToAnimationState>();
    if state.status == TextToAnimationStatus::GeneratingMotion {
        log_error!("TextToAnimation: error - {}", message);
        text_to_animation_mark_error(&mut state, message.to_string());
    }
}

pub(super) fn handle_mesh_server_status(
    world: &mut crate::ecs::world::World,
    readiness: ServerReadiness,
) {
    use crate::ecs::resource::{TextToMeshState, TextToMeshStatus};
    use thyllore_grpc_client::GrpcThreadHandle;

    let mut state = world.resource_mut::<TextToMeshState>();
    if state.status != TextToMeshStatus::WaitingForServer {
        return;
    }

    match readiness_of_lasting_server(world, readiness) {
        ServerReadiness::Ready => {
            log!("TextToMesh: server ready, submitting pending request");
            drop(state);

            let handle = world.get_resource::<GrpcThreadHandle>();
            let mut state = world.resource_mut::<TextToMeshState>();
            if let Some(handle) = handle {
                crate::ecs::systems::text_to_mesh_send_generate(&mut state, &*handle);
            }
        }
        ServerReadiness::NotReady => {
            note_server_not_ready(&mut state.server_wait);
        }
    }
}

fn poll_mesh_server_status(world: &mut crate::ecs::world::World) {
    use crate::ecs::resource::{TextToMeshState, TextToMeshStatus};
    use thyllore_grpc_client::{GrpcRequest, GrpcThreadHandle};

    let Some(handle) = world.get_resource::<GrpcThreadHandle>() else {
        return;
    };
    let mut state = world.resource_mut::<TextToMeshState>();
    let is_waiting = state.status == TextToMeshStatus::WaitingForServer;

    if is_waiting && begin_due_status_check(&mut state.server_wait) {
        handle.send(GrpcRequest::CheckMeshStatus);
    }
}

fn prompt_to_snake_case(prompt: &str, max_len: usize) -> String {
    let sanitized: String = prompt
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();

    let collapsed = collapse_repeated_underscores(&sanitized);
    let trimmed = collapsed.trim_matches('_');
    let truncated: String = trimmed.chars().take(max_len).collect();
    let result = truncated.trim_end_matches('_').to_string();

    if result.is_empty() {
        "untitled".to_string()
    } else {
        result
    }
}

fn collapse_repeated_underscores(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_underscore = false;
    for c in input.chars() {
        if c == '_' {
            if !last_underscore {
                out.push('_');
                last_underscore = true;
            }
        } else {
            out.push(c);
            last_underscore = false;
        }
    }
    out
}

fn dispatch_text_to_mesh_events(events: &[AutoRigEvent], world: &mut crate::ecs::world::World) {
    use crate::ecs::resource::{TextToMeshState, TextToMeshStatus};
    use crate::ecs::systems::{text_to_mesh_cancel, text_to_mesh_submit};
    use thyllore_grpc_client::GrpcThreadHandle;

    const DEFAULT_ENDPOINT: &str = "http://localhost:50051";

    for event in events {
        match event {
            AutoRigEvent::TextToMeshGenerate {
                prompt,
                target_faces,
                seed,
                input_mode,
                input_image_png,
                model_type,
                t2i_model_type,
            } => {
                if let Err(launch_failure) = ensure_mesh_server_running(world) {
                    let mut state = world.resource_mut::<TextToMeshState>();
                    fail_text_to_mesh(&mut state, &launch_failure);
                    continue;
                }

                if !world.contains_resource::<GrpcThreadHandle>() {
                    let handle = GrpcThreadHandle::spawn(DEFAULT_ENDPOINT);
                    world.insert_resource(handle);
                    log!("TextToMesh: spawned gRPC thread ({})", DEFAULT_ENDPOINT);
                }

                let handle = world.get_resource::<GrpcThreadHandle>();
                let mut state = world.resource_mut::<TextToMeshState>();

                if let Some(handle) = handle {
                    text_to_mesh_submit(
                        &mut state,
                        &*handle,
                        prompt.clone(),
                        *target_faces,
                        *seed,
                        input_mode.clone(),
                        input_image_png.clone(),
                        model_type.clone(),
                        t2i_model_type.clone(),
                    );
                }
            }

            AutoRigEvent::TextToMeshApply => {
                let mut state = world.resource_mut::<TextToMeshState>();
                if let Some(glb_data) = state.glb_data.take() {
                    state.status = TextToMeshStatus::Idle;
                    world
                        .resource_mut::<crate::ecs::resource::SceneLoadQueue>()
                        .push(
                            crate::ecs::resource::SceneLoadCommand::LoadModelFromMemory {
                                glb_data,
                                source: crate::ecs::events::ModelLoadSource::TextToMeshOutput,
                                replaced_model: None,
                            },
                        );
                    log!("TextToMesh: applying generated mesh to scene");
                }
            }

            AutoRigEvent::TextToMeshCancel => {
                let mut state = world.resource_mut::<TextToMeshState>();
                text_to_mesh_cancel(&mut state);
                log!("TextToMesh: cancelled");
            }

            _ => {}
        }
    }
}

pub(super) fn apply_rig_response(
    world: &mut crate::ecs::world::World,
    rigged_glb_data: Vec<u8>,
    joint_count: u32,
    bone_count: u32,
    generation_time_ms: f32,
) {
    use crate::ecs::resource::{
        AutoRigState, AutoRigStatus, TextToAnimationState, TextToAnimationStatus,
    };
    use crate::ecs::systems::text_to_animation_advance_to_apply_rig;

    let mut auto_rig = world.resource_mut::<AutoRigState>();
    if auto_rig.status != AutoRigStatus::Rigging {
        return;
    }

    log!(
        "AutoRig: received rigged GLB ({} bytes, {} joints, {} bones) in {:.0}ms",
        rigged_glb_data.len(),
        joint_count,
        bone_count,
        generation_time_ms
    );

    auto_rig.joint_count = Some(joint_count);
    auto_rig.bone_count = Some(bone_count);
    auto_rig.generation_time_ms = Some(generation_time_ms);

    let orchestrated =
        world.resource::<TextToAnimationState>().status == TextToAnimationStatus::AutoRigging;

    if orchestrated {
        auto_rig.status = AutoRigStatus::Idle;
        auto_rig.rigged_glb_data = None;
        let rigged_model = auto_rig.target_entity.take();
        drop(auto_rig);

        let mut state = world.resource_mut::<TextToAnimationState>();
        text_to_animation_advance_to_apply_rig(&mut state);
        drop(state);

        world
            .resource_mut::<crate::ecs::resource::SceneLoadQueue>()
            .push(
                crate::ecs::resource::SceneLoadCommand::LoadModelFromMemory {
                    glb_data: rigged_glb_data,
                    source: ModelLoadSource::AutoRigOutput,
                    replaced_model: rigged_model,
                },
            );
        log!("TextToAnimation: rigged GLB queued for load (orchestrated)");
    } else {
        auto_rig.rigged_glb_data = Some(rigged_glb_data);
        auto_rig.status = AutoRigStatus::Previewing;
    }
}

pub(super) fn handle_rigging_server_status(
    world: &mut crate::ecs::world::World,
    readiness: ServerReadiness,
) {
    use crate::ecs::resource::{AutoRigState, AutoRigStatus};
    use thyllore_grpc_client::GrpcThreadHandle;

    let mut state = world.resource_mut::<AutoRigState>();
    if state.status != AutoRigStatus::WaitingForServer {
        return;
    }

    match readiness_of_lasting_server(world, readiness) {
        ServerReadiness::Ready => {
            log!("AutoRig: server ready, submitting rig request");
            drop(state);

            let handle = world.get_resource::<GrpcThreadHandle>();
            let mut state = world.resource_mut::<AutoRigState>();
            if let Some(handle) = handle {
                crate::ecs::systems::auto_rig_send_generate(&mut state, &*handle);
            }
        }
        ServerReadiness::NotReady => {
            note_server_not_ready(&mut state.server_wait);
        }
    }
}

fn poll_rigging_server_status(world: &mut crate::ecs::world::World) {
    use crate::ecs::resource::{AutoRigState, AutoRigStatus};
    use thyllore_grpc_client::{GrpcRequest, GrpcThreadHandle};

    let Some(handle) = world.get_resource::<GrpcThreadHandle>() else {
        return;
    };
    let mut state = world.resource_mut::<AutoRigState>();
    let is_waiting = state.status == AutoRigStatus::WaitingForServer;

    if is_waiting && begin_due_status_check(&mut state.server_wait) {
        handle.send(GrpcRequest::CheckRiggingStatus);
    }
}

fn dispatch_auto_rig_events(events: &[AutoRigEvent], world: &mut crate::ecs::world::World) {
    use crate::ecs::resource::{AutoRigState, AutoRigStatus, EntitySelection};
    use crate::ecs::systems::model_load_systems::read_model_glb;
    use crate::ecs::systems::{auto_rig_cancel, auto_rig_submit};
    use thyllore_grpc_client::GrpcThreadHandle;

    const DEFAULT_ENDPOINT: &str = "http://localhost:50051";

    for event in events {
        match event {
            AutoRigEvent::AutoRigGenerate { .. } => {
                let hierarchy = world.resource::<EntitySelection>();
                let selected = hierarchy.selected_entity;
                drop(hierarchy);

                let selected_entity = match selected {
                    Some(e) => e,
                    None => continue,
                };

                let parent_entity = resolve_parent_with_glb_source(world, selected_entity);
                let parent_entity = match parent_entity {
                    Some(e) => e,
                    None => {
                        log_warn!("AutoRig: the selection is not a model");
                        continue;
                    }
                };

                let glb_data = match read_model_glb(world, parent_entity) {
                    Some(Ok(data)) => data,
                    Some(Err(e)) => {
                        log_error!("AutoRig: failed to read GLB: {}", e);
                        continue;
                    }
                    None => continue,
                };

                if let Err(launch_failure) = ensure_mesh_server_running(world) {
                    fail_auto_rig(world, &launch_failure);
                    continue;
                }

                if !world.contains_resource::<GrpcThreadHandle>() {
                    let handle = GrpcThreadHandle::spawn(DEFAULT_ENDPOINT);
                    world.insert_resource(handle);
                    log!("AutoRig: spawned gRPC thread ({})", DEFAULT_ENDPOINT);
                }

                let handle = world.get_resource::<GrpcThreadHandle>();
                let mut state = world.resource_mut::<AutoRigState>();

                if let Some(handle) = handle {
                    auto_rig_submit(&mut state, &*handle, glb_data, parent_entity);
                }
            }

            AutoRigEvent::AutoRigApply => {
                let mut state = world.resource_mut::<AutoRigState>();
                if state.status != AutoRigStatus::Previewing {
                    continue;
                }

                if let Some(rigged_glb) = state.rigged_glb_data.take() {
                    state.status = AutoRigStatus::Idle;
                    let rigged_model = state.target_entity.take();
                    world
                        .resource_mut::<crate::ecs::resource::SceneLoadQueue>()
                        .push(
                            crate::ecs::resource::SceneLoadCommand::LoadModelFromMemory {
                                glb_data: rigged_glb,
                                source: crate::ecs::events::ModelLoadSource::AutoRigOutput,
                                replaced_model: rigged_model,
                            },
                        );
                    log!("AutoRig: applying rigged model to scene");
                }
            }

            AutoRigEvent::AutoRigDiscard => {
                let mut state = world.resource_mut::<AutoRigState>();
                auto_rig_cancel(&mut state);
                log!("AutoRig: cancelled");
            }

            _ => {}
        }
    }
}

fn resolve_parent_with_glb_source(
    world: &crate::ecs::world::World,
    entity: crate::ecs::world::Entity,
) -> Option<crate::ecs::world::Entity> {
    use crate::ecs::systems::model_load_systems::has_model_glb;
    use crate::ecs::world::Parent;

    if has_model_glb(world, entity) {
        return Some(entity);
    }

    if let Some(Parent(parent)) = world.get_component::<Parent>(entity) {
        if has_model_glb(world, *parent) {
            return Some(*parent);
        }
    }

    None
}

/// A server the engine does not own is used as it is; the engine's own is launched when it is not running,
/// after it exited when it is still stopping.
fn ensure_mesh_server_running(world: &World) -> Result<(), String> {
    use crate::ecs::resource::GrpcServerProcess;

    let Some(mut server) = world.get_resource_mut::<GrpcServerProcess>() else {
        return Ok(());
    };
    if server.is_running() {
        return Ok(());
    }
    if !server.is_stopping() && thyllore_grpc_client::is_training_server_listening() {
        return Ok(());
    }

    server.start().inspect_err(|error| {
        log_error!("MeshServer: failed to launch: {}", error);
        server.last_error = Some(error.clone());
    })
}

/// A rigged model's motion request goes out at once, so it cannot wait for a server that is stopping.
fn find_motion_server_failure(
    world: &World,
    rig_present: crate::ecs::systems::RigPresence,
) -> Option<String> {
    use crate::ecs::systems::RigPresence;

    if let Err(launch_failure) = ensure_mesh_server_running(world) {
        return Some(launch_failure);
    }

    let is_sent_to_stopping_server =
        rig_present == RigPresence::Present && is_server_stopping(world);
    is_sent_to_stopping_server.then(|| SERVER_RESTARTING_MESSAGE.to_string())
}

fn is_server_stopping(world: &World) -> bool {
    world
        .get_resource::<crate::ecs::resource::GrpcServerProcess>()
        .is_some_and(|server| server.is_stopping())
}

/// A stopping server still answers, and a request sent to it would end with it.
fn readiness_of_lasting_server(world: &World, readiness: ServerReadiness) -> ServerReadiness {
    if is_server_stopping(world) {
        ServerReadiness::NotReady
    } else {
        readiness
    }
}

fn poll_server_status(world: &mut World, _: &mut AssetStorage) {
    poll_mesh_server_status(world);
    poll_rigging_server_status(world);
}

crate::dispatch_prep_hook!("auto_rig_servers", poll_server_status);

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{
        begin_due_status_check, is_status_poll_due, keep_waiting_for_unreachable_server,
        note_server_not_ready, STATUS_POLL_INTERVAL,
    };
    use crate::ecs::resource::ServerWait;
    use thyllore_grpc_client::SERVER_STARTUP_TIMEOUT;

    fn unreachable_for(duration: Duration) -> ServerWait {
        ServerWait {
            last_status_check: None,
            unreachable_since: Instant::now().checked_sub(duration),
        }
    }

    #[test]
    fn a_first_failed_check_keeps_the_request_and_asks_for_another_check() {
        let mut wait = ServerWait::default();

        assert!(keep_waiting_for_unreachable_server(&mut wait));

        assert!(wait.unreachable_since.is_some());
        assert!(wait.last_status_check.is_some());
    }

    #[test]
    fn a_server_unreachable_for_the_startup_timeout_ends_the_wait() {
        let mut wait = unreachable_for(SERVER_STARTUP_TIMEOUT);

        assert!(!keep_waiting_for_unreachable_server(&mut wait));
    }

    #[test]
    fn an_answer_from_the_server_starts_the_unreachable_time_over() {
        let mut wait = unreachable_for(SERVER_STARTUP_TIMEOUT);

        note_server_not_ready(&mut wait);

        assert!(keep_waiting_for_unreachable_server(&mut wait));
    }

    #[test]
    fn a_poll_is_due_once_the_interval_passed_since_the_last_check() {
        let checked_long_ago = ServerWait {
            last_status_check: Instant::now().checked_sub(STATUS_POLL_INTERVAL),
            unreachable_since: None,
        };

        assert!(is_status_poll_due(&checked_long_ago));
        assert!(!is_status_poll_due(&ServerWait::default()));
    }

    #[test]
    fn a_due_check_goes_out_once_until_it_is_answered() {
        let mut wait = ServerWait {
            last_status_check: Instant::now().checked_sub(STATUS_POLL_INTERVAL),
            unreachable_since: Instant::now().checked_sub(STATUS_POLL_INTERVAL),
        };

        let goes_out_first = begin_due_status_check(&mut wait);
        let goes_out_again_unanswered = begin_due_status_check(&mut wait);

        assert!(goes_out_first);
        assert!(!goes_out_again_unanswered);
        assert!(wait.unreachable_since.is_some());
    }
}
