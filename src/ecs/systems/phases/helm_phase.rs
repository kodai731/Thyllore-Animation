//! Helm phase: processes submitted utterances and confirm responses.

use crate::ecs::context::EcsContext;
use crate::ecs::resource::{
    apply_compose_thresholds, apply_encoder_thresholds, load_runtime, resolve_router_model_dir,
    ClipLibrary, CommandFeedback, HelmState, PendingCall, RuntimeSlot, TimelineState,
};
use crate::ecs::systems::helm::dispatcher::{
    dispatch_confirmed_tool_call, dispatch_tool_call, find_removal_target, DispatchError,
    DispatchOutcome,
};
use crate::ecs::systems::helm::name_resolver::list_object_slot_names;
use crate::ecs::systems::helm::routing::{route_with_runtime, RoutedUtterance, RoutingThresholds};
use crate::ecs::systems::helm::timeline_context::build_timeline_context;
use crate::ecs::systems::helm::HelmCommand;
use crate::ecs::world::World;
use crate::helm::components::route::Route;
use crate::helm::components::tool_call::ToolCall;
use crate::helm::components::turn_fact::{
    AcceptedFollowup, CallRun, ConfirmAnswer, CorrectedOperation, HelmFact, JudgedInput,
    JudgingConditions, PickFollowup, ReadingSource, RunFailure, RunOutcome, Verdict,
};
use crate::helm::systems::binder::{bind_route, BindOutcome};
use crate::helm::systems::normalize::normalize_utterance;
use crate::helm::systems::reading_memory::{settle_with_memory, SettledDecision};
use crate::helm::systems::resolution::{
    confirm_reason, resolve_decision, ConfirmReason, HelmFeedback, ResolvedAction,
};
use crate::helm::systems::router::RouterDecision;
use crate::helm::systems::seek::TimelineContext;

#[derive(Clone, Debug)]
enum HelmRuntimeKind {
    Uninitialized,
    Ready,
    Failed(String),
}

/// Run the helm phase.
pub fn run_helm_phase(ctx: &mut EcsContext) {
    let (submitted_utterance, confirm_response, clarify_choice, correction_choice, conditions) = {
        let mut state = ctx.world.resource_mut::<HelmState>();
        (
            state.submitted_utterance.take(),
            state.confirm_response.take(),
            state.clarify_choice.take(),
            state.correction_choice.take(),
            state.judging_conditions(),
        )
    };

    if let Some(response) = confirm_response {
        answer_pending_confirmation(ctx.world, response);
    }
    if let Some(route) = clarify_choice {
        apply_clarify_choice(ctx.world, route, conditions.confirm_all);
    }
    if let Some(route) = correction_choice {
        apply_correction(ctx.world, route, conditions);
    }
    if let Some(utterance) = submitted_utterance {
        handle_submitted_utterance(ctx.world, utterance, conditions);
    }
}

fn publish_fact(world: &World, fact: HelmFact) {
    world.resource_mut::<HelmState>().facts.push(fact);
}

fn answer_pending_confirmation(world: &World, confirmed: bool) {
    let pending = world.resource_mut::<HelmState>().pending.take();
    let Some(pending) = pending else {
        return;
    };

    let answer = if confirmed {
        ConfirmAnswer::Confirmed(run_confirmed_call(world, pending))
    } else {
        world.resource_mut::<HelmState>().feedback =
            Some(CommandFeedback::Report("cancelled".to_string()));
        ConfirmAnswer::Cancelled {
            tool_name: pending.call.tool_name(),
        }
    };
    publish_fact(world, HelmFact::ConfirmAnswered(answer));
}

fn apply_clarify_choice(world: &World, route: Route, confirm_all: bool) {
    let normalized_utterance = world
        .resource::<HelmState>()
        .last_utterance
        .clone()
        .unwrap_or_default();
    world
        .resource_mut::<HelmState>()
        .remember_reading(&normalized_utterance, route);

    let followup = follow_chosen_route(world, route, &normalized_utterance, confirm_all);
    publish_fact(world, HelmFact::CandidatePicked { route, followup });
}

/// Runs the operation the user names for the latest input, under the rules of a typed input.
fn apply_correction(world: &World, route: Route, conditions: JudgingConditions) {
    let last_utterance = world.resource::<HelmState>().last_utterance.clone();
    let Some(normalized_utterance) = last_utterance else {
        return;
    };
    world.resource_mut::<HelmState>().pending = None;

    let followup = follow_chosen_route(world, route, &normalized_utterance, conditions.confirm_all);
    publish_fact(
        world,
        HelmFact::OperationCorrected(CorrectedOperation {
            route,
            followup,
            conditions,
        }),
    );
}

fn follow_chosen_route(
    world: &World,
    route: Route,
    normalized_utterance: &str,
    confirm_all: bool,
) -> PickFollowup {
    let scene_names = list_object_slot_names(world, route);

    match bind_route(route, normalized_utterance, &scene_names) {
        BindOutcome::Call(call) => {
            let reason = confirm_reason(&call, false, false, confirm_all);
            PickFollowup::Accepted(follow_accepted_call(world, call, reason))
        }
        BindOutcome::MissingSlot { .. } => {
            show_router_feedback(world, HelmFeedback::MissingObjectName { route });
            PickFollowup::SlotUnresolved
        }
        BindOutcome::AmbiguousSlot { candidates, .. } => {
            show_router_feedback(world, HelmFeedback::AmbiguousObjectName { candidates });
            PickFollowup::SlotUnresolved
        }
    }
}

fn show_router_feedback(world: &World, feedback: HelmFeedback) {
    world.resource_mut::<HelmState>().feedback = Some(CommandFeedback::Router(feedback));
}

/// Runs the call, or parks it until the user confirms.
fn follow_accepted_call(
    world: &World,
    call: ToolCall,
    reason: Option<ConfirmReason>,
) -> AcceptedFollowup {
    let Some(reason) = reason else {
        return AcceptedFollowup::Ran(run_call(world, call));
    };

    let tool_name = call.tool_name();
    let removal_target = find_removal_target(world, &call);
    let mut state = world.resource_mut::<HelmState>();
    state.pending = Some(PendingCall {
        call,
        reason,
        removal_target,
    });
    state.feedback = None;
    AcceptedFollowup::AwaitingConfirmation { tool_name, reason }
}

fn run_call(world: &World, call: ToolCall) -> CallRun {
    let dispatched = dispatch_tool_call(world, &read_timeline_context(world), &call);

    conclude_call(world, &call, dispatched)
}

fn run_confirmed_call(world: &World, pending: PendingCall) -> CallRun {
    let dispatched = dispatch_confirmed_tool_call(
        world,
        &read_timeline_context(world),
        &pending.call,
        pending.removal_target,
    );

    conclude_call(world, &pending.call, dispatched)
}

fn conclude_call(world: &World, call: &ToolCall, dispatched: DispatchOutcome) -> CallRun {
    let tool_name = call.tool_name();
    let argument_summary = call.argument_summary();
    let outcome = handle_dispatch_outcome(world, dispatched, tool_name);

    CallRun {
        tool_name,
        argument_summary,
        outcome,
    }
}

/// A new input withdraws the call that still waited for its confirmation.
fn handle_submitted_utterance(world: &World, utterance: String, conditions: JudgingConditions) {
    world.resource_mut::<HelmState>().pending = None;

    let runtime_kind = match &world.resource::<HelmState>().runtime {
        RuntimeSlot::Uninitialized => HelmRuntimeKind::Uninitialized,
        RuntimeSlot::Ready(_) => HelmRuntimeKind::Ready,
        RuntimeSlot::Failed(message) => HelmRuntimeKind::Failed(message.clone()),
    };

    match runtime_kind {
        HelmRuntimeKind::Uninitialized => load_runtime_then_resubmit(world, utterance, conditions),
        HelmRuntimeKind::Ready => judge_utterance(world, &utterance, conditions),
        HelmRuntimeKind::Failed(message) => {
            world.resource_mut::<HelmState>().feedback =
                Some(CommandFeedback::Unavailable(message));
            publish_unavailable_input(world, &normalize_utterance(&utterance), conditions);
        }
    }
}

/// The utterance is judged on the next frame, once the runtime is in place.
fn load_runtime_then_resubmit(world: &World, utterance: String, conditions: JudgingConditions) {
    let start = std::time::Instant::now();
    let loaded = load_runtime(&resolve_router_model_dir());
    let elapsed_ms = start.elapsed().as_secs_f32() * 1000.0;

    let mut state = world.resource_mut::<HelmState>();
    state.last_runtime_load_ms = Some(elapsed_ms);
    match loaded {
        Ok(runtime) => {
            apply_encoder_thresholds(&mut state.thresholds, &runtime.thresholds);
            apply_compose_thresholds(&mut state.compose_thresholds, &runtime.thresholds);
            state.runtime = RuntimeSlot::Ready(Box::new(runtime));
            state.submitted_utterance = Some(utterance);
        }
        Err(message) => {
            state.runtime = RuntimeSlot::Failed(message.clone());
            state.feedback = Some(CommandFeedback::Unavailable(message));
            drop(state);
            publish_unavailable_input(world, &normalize_utterance(&utterance), conditions);
        }
    }
}

fn publish_unavailable_input(world: &World, normalized: &str, conditions: JudgingConditions) {
    publish_fact(
        world,
        HelmFact::InputJudged(JudgedInput {
            normalized_utterance: normalized.to_string(),
            conditions,
            ranked: Vec::new(),
            raw_top_score: None,
            verdict: Verdict::Unavailable,
        }),
    );
}

/// Normalize, route, settle with the reading memory, then run, park or explain.
fn judge_utterance(world: &World, utterance: &str, conditions: JudgingConditions) {
    let start = std::time::Instant::now();
    let normalized = normalize_utterance(utterance);
    world.resource_mut::<HelmState>().last_utterance = Some(normalized.clone());

    let routed = match route_normalized(world, &normalized, conditions) {
        Ok(routed) => routed,
        Err(message) => {
            world.resource_mut::<HelmState>().feedback =
                Some(CommandFeedback::DispatchError(message));
            publish_unavailable_input(world, &normalized, conditions);
            return;
        }
    };
    let elapsed_ms = start.elapsed().as_secs_f32() * 1000.0;

    let (decision, source) = settle_decision(world, routed.decision, &normalized);
    let accepted_route = match &decision {
        RouterDecision::Accept { route, .. } => Some(*route),
        RouterDecision::Reject { .. }
        | RouterDecision::Clarify { .. }
        | RouterDecision::NoCandidate => None,
    };
    let scene_names = accepted_route
        .map(|route| list_object_slot_names(world, route))
        .unwrap_or_default();

    let action = resolve_decision(decision, &normalized, &scene_names, conditions.confirm_all);
    let verdict = match (action, accepted_route) {
        (ResolvedAction::Dispatch(call), Some(route)) => Verdict::Accepted {
            route,
            source,
            followup: follow_accepted_call(world, call, None),
        },
        (ResolvedAction::AwaitConfirm { call, reason }, Some(route)) => Verdict::Accepted {
            route,
            source,
            followup: follow_accepted_call(world, call, Some(reason)),
        },
        (ResolvedAction::Feedback(feedback), _) => {
            let verdict = verdict_of_feedback(&feedback);
            show_router_feedback(world, feedback);
            verdict
        }
        (ResolvedAction::Dispatch(_) | ResolvedAction::AwaitConfirm { .. }, None) => {
            unreachable!("only an accepted decision resolves to a call")
        }
    };

    {
        let mut state = world.resource_mut::<HelmState>();
        state.last_routed_tool = accepted_route.map(Route::id);
        state.last_route_latency_ms = Some(elapsed_ms);
    }
    publish_fact(
        world,
        HelmFact::InputJudged(JudgedInput {
            normalized_utterance: normalized,
            conditions,
            ranked: routed.top_candidates,
            raw_top_score: routed.raw_top_score,
            verdict,
        }),
    );
}

fn route_normalized(
    world: &World,
    normalized: &str,
    conditions: JudgingConditions,
) -> Result<RoutedUtterance, String> {
    let mut state = world.resource_mut::<HelmState>();
    let routing_thresholds = RoutingThresholds {
        router: conditions.thresholds,
        compose: state.compose_thresholds,
    };

    match &mut state.runtime {
        RuntimeSlot::Ready(runtime) => {
            route_with_runtime(runtime, normalized, conditions.mode, &routing_thresholds)
        }
        RuntimeSlot::Uninitialized | RuntimeSlot::Failed(_) => {
            Err("the helm runtime is not loaded".to_string())
        }
    }
}

fn settle_decision(
    world: &World,
    decision: RouterDecision,
    normalized: &str,
) -> (RouterDecision, ReadingSource) {
    let mut state = world.resource_mut::<HelmState>();
    let settled = settle_with_memory(decision, normalized, &state.reading_memory);

    let source = match &settled {
        SettledDecision::FromRouter(_) => ReadingSource::Router,
        SettledDecision::FromMemory(_) => ReadingSource::Memory,
    };
    state.answered_from_memory = source == ReadingSource::Memory;
    (settled.into_decision(), source)
}

fn verdict_of_feedback(feedback: &HelmFeedback) -> Verdict {
    match feedback {
        HelmFeedback::ClarifyOptions(_) => Verdict::Clarified,
        HelmFeedback::Rejected { .. } | HelmFeedback::NoCandidate => Verdict::Rejected,
        HelmFeedback::MissingObjectName { .. } | HelmFeedback::AmbiguousObjectName { .. } => {
            Verdict::SlotUnresolved
        }
    }
}

fn read_timeline_context(world: &World) -> TimelineContext {
    let timeline_state = world.resource::<TimelineState>();
    let clip_library = world.resource::<ClipLibrary>();

    build_timeline_context(&timeline_state, &clip_library)
}

/// Handle a dispatch outcome by sending UI commands and updating feedback.
fn handle_dispatch_outcome(
    world: &crate::ecs::world::World,
    outcome: DispatchOutcome,
    tool_name: &str,
) -> RunOutcome {
    match outcome {
        DispatchOutcome::Command(command) => {
            world.send_command(command);
            let mut state = world.resource_mut::<HelmState>();
            state.feedback = Some(crate::ecs::resource::CommandFeedback::Executed(
                tool_name.to_string(),
            ));
            RunOutcome::Executed
        }
        DispatchOutcome::Report(s) => {
            let mut state = world.resource_mut::<HelmState>();
            state.feedback = Some(crate::ecs::resource::CommandFeedback::Report(s));
            RunOutcome::Reported
        }
        DispatchOutcome::MotionRequest { category, speed } => {
            let speed_mult = speed.to_multiplier();
            let category_str = category.as_str();

            // (a) Load motion seed catalog
            let catalog = match crate::helm::systems::motion_seed::load_motion_seed_catalog() {
                Ok(c) => c,
                Err(e) => {
                    let mut state = world.resource_mut::<HelmState>();
                    state.feedback = Some(crate::ecs::resource::CommandFeedback::Unavailable(e));
                    return RunOutcome::Failed(RunFailure::ResourceUnavailable);
                }
            };

            // (b) Collect clip names from ClipLibrary
            let clip_library = world.resource::<ClipLibrary>();
            let clip_names: Vec<(thyllore_anim_core::editable::SourceClipId, String)> =
                clip_library
                    .source_clips
                    .values()
                    .map(|c| (c.id, c.name().to_string()))
                    .collect();
            drop(clip_library);

            // (c) Find seed candidates
            let candidates = crate::helm::systems::motion_seed::find_seed_candidates(
                &catalog,
                category,
                &clip_names,
            );

            if candidates.is_empty() {
                let mut state = world.resource_mut::<HelmState>();
                state.feedback = Some(crate::ecs::resource::CommandFeedback::Report(format!(
                    "no loaded clip matches motion category '{}'",
                    category_str
                )));
                return RunOutcome::Failed(RunFailure::NoMatchingClip);
            }

            // (d) Target entity: EntitySelection.selected_entity, else TimelineState.target_entity
            let target_entity = {
                let hierarchy = world.resource::<crate::ecs::resource::EntitySelection>();
                hierarchy.selected_entity
            };
            let target_entity = target_entity.or_else(|| {
                let timeline = world.resource::<TimelineState>();
                timeline.target_entity
            });

            let target_entity = match target_entity {
                Some(e) => e,
                None => {
                    let mut state = world.resource_mut::<HelmState>();
                    state.feedback = Some(crate::ecs::resource::CommandFeedback::Report(
                        "select a target entity first".to_string(),
                    ));
                    return RunOutcome::Failed(RunFailure::NoTarget);
                }
            };

            // (e) Round-robin counter
            let mut state = world.resource_mut::<HelmState>();
            let counter = state.motion_seed_counters.entry(category).or_insert(0);
            let pick_index = *counter;
            *counter += 1;
            drop(state);

            let picked =
                crate::helm::systems::motion_seed::pick_round_robin(&candidates, pick_index);
            let (source_id, clip_name) = match picked {
                Some(p) => p,
                None => {
                    let mut state = world.resource_mut::<HelmState>();
                    state.feedback = Some(crate::ecs::resource::CommandFeedback::Report(
                        "no candidate found".to_string(),
                    ));
                    return RunOutcome::Failed(RunFailure::NoMatchingClip);
                }
            };

            // (f) Get timeline current_time and send HelmCommand::ClipInstanceAdd
            let current_time = {
                let timeline = world.resource::<TimelineState>();
                timeline.current_time
            };

            world.send_command(HelmCommand::ClipInstanceAdd {
                entity: target_entity,
                source_id,
                start_time: current_time,
                speed: speed_mult,
            });

            let mut state = world.resource_mut::<HelmState>();
            state.feedback = Some(crate::ecs::resource::CommandFeedback::Executed(format!(
                "generate_motion {}: {}",
                category_str, clip_name
            )));
            RunOutcome::Executed
        }
        DispatchOutcome::CameraDirectionRequest { utterance, target } => {
            world.send_command(HelmCommand::CameraDirection { utterance, target });
            let mut state = world.resource_mut::<HelmState>();
            state.feedback = Some(crate::ecs::resource::CommandFeedback::Executed(
                "camera_direction".to_string(),
            ));
            RunOutcome::Executed
        }
        DispatchOutcome::Rejected(e) => {
            let mut state = world.resource_mut::<HelmState>();
            state.feedback = Some(crate::ecs::resource::CommandFeedback::DispatchError(
                format!("{:?}", e),
            ));
            RunOutcome::Failed(find_run_failure(&e))
        }
    }
}

fn find_run_failure(error: &DispatchError) -> RunFailure {
    match error {
        DispatchError::ObjectNotFound(_) => RunFailure::ObjectNotFound,
        DispatchError::ObjectNameAmbiguous { .. } => RunFailure::ObjectNameAmbiguous,
        DispatchError::NothingSelected
        | DispatchError::NoSpringTarget(_)
        | DispatchError::ObjectNotHeldByScene(_)
        | DispatchError::ObjectChangedSinceConfirmation(_) => RunFailure::NoTarget,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::events::{apply_queued_ui_commands, UiCommandQueue};
    use crate::ecs::world::{Name, World};
    use crate::helm::systems::resolution::ConfirmReason;
    use thyllore_vulkan_core::resource::GraphicsResources;

    fn make_world() -> World {
        let mut world = World::new();
        world.insert_resource(crate::ecs::resource::EntitySelection::default());
        world.insert_resource(TimelineState::new());
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(HelmState::default());
        world.insert_resource(UiCommandQueue::default());
        world.insert_resource(crate::ecs::resource::KeyframeCopyBuffer::default());
        world
    }

    fn apply_ui_commands(world: &mut World) {
        apply_queued_ui_commands(
            world,
            &mut crate::asset::AssetStorage::new(),
            &GraphicsResources::default(),
        );
    }

    /// Test that ListObjects dispatch produces Report feedback.
    #[test]
    fn test_list_objects_dispatch_produces_report_feedback() {
        let mut world = make_world();
        let entity = world.spawn();
        world.insert_component(entity, Name("Hero".to_string()));

        // Manually execute a ListObjects call and check the outcome.
        let timeline_state = world.resource::<TimelineState>();
        let clip_library = world.resource::<ClipLibrary>();
        let timeline_ctx = build_timeline_context(&timeline_state, &clip_library);
        let outcome = dispatch_tool_call(&world, &timeline_ctx, &ToolCall::ListObjects);

        match outcome {
            DispatchOutcome::Report(s) => {
                assert!(
                    s.contains("Hero"),
                    "expected report about entities, got: {}",
                    s
                );
            }
            other => panic!("expected Report, got {:?}", other),
        }
    }

    /// Test that PlayAnimation dispatch produces a Command (HelmCommand) outcome.
    #[test]
    fn test_play_animation_dispatch_produces_command() {
        let world = make_world();

        let timeline_state = world.resource::<TimelineState>();
        let clip_library = world.resource::<ClipLibrary>();
        let timeline_ctx = build_timeline_context(&timeline_state, &clip_library);
        let outcome = dispatch_tool_call(&world, &timeline_ctx, &ToolCall::PlayAnimation);

        match outcome {
            DispatchOutcome::Command(command) => {
                assert!(
                    matches!(command, HelmCommand::Play),
                    "expected Play, got {:?}",
                    command
                );
            }
            other => panic!("expected Command, got {:?}", other),
        }
    }

    /// Test that handle_dispatch_outcome for PlayAnimation starts timeline playback.
    #[test]
    fn test_play_animation_command_starts_playback() {
        let mut world = make_world();

        let timeline_state = world.resource::<TimelineState>();
        let clip_library = world.resource::<ClipLibrary>();
        let timeline_ctx = build_timeline_context(&timeline_state, &clip_library);
        drop(timeline_state);
        drop(clip_library);
        let outcome = dispatch_tool_call(&world, &timeline_ctx, &ToolCall::PlayAnimation);

        handle_dispatch_outcome(&world, outcome, "play_animation");
        apply_ui_commands(&mut world);

        assert!(
            world.resource::<TimelineState>().playing,
            "expected timeline to be playing"
        );

        let feedback = {
            let state = world.resource::<HelmState>();
            state.feedback.clone()
        };

        match feedback {
            Some(crate::ecs::resource::CommandFeedback::Executed(name)) => {
                assert_eq!(name, "play_animation", "expected play_animation tool name");
            }
            other => panic!("expected Executed feedback, got {:?}", other),
        }
    }

    /// Test that handle_dispatch_outcome for CameraDirectionRequest pushes to UiCommandQueue.
    #[test]
    fn test_camera_direction_request_pushes_to_ui_command_queue() {
        let world = make_world();

        let outcome = DispatchOutcome::CameraDirectionRequest {
            utterance: "pan left".to_string(),
            target: None,
        };

        let events_before = {
            let queue = world.resource::<UiCommandQueue>();
            queue.len()
        };

        handle_dispatch_outcome(&world, outcome, "camera_direction");

        let events_after = {
            let queue = world.resource::<UiCommandQueue>();
            queue.len()
        };

        assert_eq!(events_after - events_before, 1, "expected 1 event pushed");

        let feedback = {
            let state = world.resource::<HelmState>();
            state.feedback.clone()
        };

        match feedback {
            Some(crate::ecs::resource::CommandFeedback::Executed(name)) => {
                assert_eq!(
                    name, "camera_direction",
                    "expected camera_direction tool name"
                );
            }
            other => panic!("expected Executed feedback, got {:?}", other),
        }
    }

    /// Test that confirm_response=false clears pending and sets Report("cancelled").
    #[test]
    fn test_confirm_response_false_clears_pending() {
        let mut world = make_world();

        // Set up a pending call.
        {
            let mut state = world.resource_mut::<HelmState>();
            state.pending = Some(PendingCall {
                call: ToolCall::PlayAnimation,
                reason: ConfirmReason::ConfirmAll,
                removal_target: None,
            });
            state.confirm_response = Some(false);
        }
        // Run the phase.
        let mut ctx = EcsContext {
            time: 0.0,
            delta_time: 0.0,
            image_index: 0,
            swapchain_extent: (800, 600),
            world: &mut world,
            assets: &mut crate::asset::AssetStorage::new(),
        };
        run_helm_phase(&mut ctx);

        let state = world.resource::<HelmState>();
        assert!(state.pending.is_none(), "expected pending to be cleared");
        match &state.feedback {
            Some(crate::ecs::resource::CommandFeedback::Report(msg)) => {
                assert_eq!(msg, "cancelled", "expected 'cancelled' report");
            }
            other => panic!("expected Report feedback, got {:?}", other),
        }
    }

    /// Test that clarify_choice with Route::PlayAnimation enters pending state.
    #[test]
    fn test_clarify_choice_play_animation_enters_pending() {
        let mut world = make_world();

        // Set up clarify_choice with PlayAnimation and confirm_all=false.
        {
            let mut state = world.resource_mut::<HelmState>();
            state.clarify_choice = Some(Route::PlayAnimation);
            state.confirm_all = false;
            state.feedback = Some(crate::ecs::resource::CommandFeedback::Router(
                crate::helm::systems::resolution::HelmFeedback::ClarifyOptions(vec![
                    (Route::PlayAnimation, 0.9),
                    (Route::PauseAnimation, 0.8),
                ]),
            ));
        }

        let events_before = {
            let queue = world.resource::<UiCommandQueue>();
            queue.len()
        };

        // Run the phase.
        let mut ctx = EcsContext {
            time: 0.0,
            delta_time: 0.0,
            image_index: 0,
            swapchain_extent: (800, 600),
            world: &mut world,
            assets: &mut crate::asset::AssetStorage::new(),
        };
        run_helm_phase(&mut ctx);

        let events_after = {
            let queue = world.resource::<UiCommandQueue>();
            queue.len()
        };

        // PlayAnimation is Mutating, so confirm_reason returns Some(Mutating) even with confirm_all=false.
        // It should enter pending, not execute immediately.
        assert_eq!(
            events_after, events_before,
            "expected no events pushed (should be pending)"
        );

        let state = world.resource::<HelmState>();
        assert!(
            state.clarify_choice.is_none(),
            "expected clarify_choice to be consumed"
        );
        assert!(
            state.pending.is_some(),
            "expected pending to be set for PlayAnimation"
        );
        assert!(
            state.feedback.is_none(),
            "expected the answered question to leave the command bar"
        );
    }

    fn run_phase_once(world: &mut World) {
        let mut ctx = EcsContext {
            time: 0.0,
            delta_time: 0.0,
            image_index: 0,
            swapchain_extent: (800, 600),
            world,
            assets: &mut crate::asset::AssetStorage::new(),
        };
        run_helm_phase(&mut ctx);
    }

    #[test]
    fn a_picked_candidate_is_remembered_for_its_utterance_until_asked_to_forget() {
        use crate::ecs::systems::phases::event_dispatch::helm::HelmInput;
        use crate::helm::systems::reading_memory::{settle_with_memory, SettledDecision};
        use crate::helm::systems::router::RouterDecision;

        let question = RouterDecision::Clarify {
            candidates: vec![(Route::PauseAnimation, 0.99), (Route::StopAnimation, 0.03)],
        };
        let mut world = make_world();
        {
            let mut state = world.resource_mut::<HelmState>();
            state.last_utterance = Some("止めて".to_string());
            state.clarify_choice = Some(Route::StopAnimation);
        }

        run_phase_once(&mut world);
        {
            let state = world.resource::<HelmState>();
            assert!(matches!(
                settle_with_memory(question.clone(), "止めて", &state.reading_memory),
                SettledDecision::FromMemory(RouterDecision::Accept {
                    route: Route::StopAnimation,
                    ..
                })
            ));
        }

        world.send_command(HelmInput::AskAgainNextTime);
        apply_ui_commands(&mut world);
        let state = world.resource::<HelmState>();
        assert_eq!(
            settle_with_memory(question.clone(), "止めて", &state.reading_memory),
            SettledDecision::FromRouter(question)
        );
        assert!(!state.answered_from_memory);
    }

    /// Test that clarify_choice with Route::ListObjects executes immediately.
    #[test]
    fn test_clarify_choice_list_objects_immediate_execution() {
        let mut world = make_world();
        let entity = world.spawn();
        world.insert_component(entity, Name("Hero".to_string()));

        // Set up clarify_choice with ListObjects (read-only).
        {
            let mut state = world.resource_mut::<HelmState>();
            state.confirm_all = false;
            state.clarify_choice = Some(Route::ListObjects);
        }

        // Run the phase.
        let mut ctx = EcsContext {
            time: 0.0,
            delta_time: 0.0,
            image_index: 0,
            swapchain_extent: (800, 600),
            world: &mut world,
            assets: &mut crate::asset::AssetStorage::new(),
        };
        run_helm_phase(&mut ctx);

        let state = world.resource::<HelmState>();
        assert!(
            state.clarify_choice.is_none(),
            "expected clarify_choice to be consumed"
        );
        assert!(
            state.pending.is_none(),
            "expected no pending (should execute immediately)"
        );
        match &state.feedback {
            Some(crate::ecs::resource::CommandFeedback::Report(msg)) => {
                assert!(
                    msg.contains("Hero"),
                    "expected report about entities, got: {}",
                    msg
                );
            }
            other => panic!("expected Report feedback, got {:?}", other),
        }
    }

    /// Test that clarify_choice with Route::ListObjects is pending when confirm_all is on.
    #[test]
    fn test_clarify_choice_list_objects_pending_when_confirm_all_on() {
        let mut world = make_world();
        let entity = world.spawn();
        world.insert_component(entity, Name("Hero".to_string()));

        // Set up clarify_choice with ListObjects while confirm_all is true.
        {
            let mut state = world.resource_mut::<HelmState>();
            state.confirm_all = true;
            state.clarify_choice = Some(Route::ListObjects);
        }

        // Run the phase.
        let mut ctx = EcsContext {
            time: 0.0,
            delta_time: 0.0,
            image_index: 0,
            swapchain_extent: (800, 600),
            world: &mut world,
            assets: &mut crate::asset::AssetStorage::new(),
        };
        run_helm_phase(&mut ctx);

        let mut state = world.resource_mut::<HelmState>();
        assert!(
            state.clarify_choice.is_none(),
            "expected clarify_choice to be consumed"
        );
        let PendingCall { call, reason, .. } =
            state.pending.take().expect("expected pending to be set");
        assert!(
            matches!(call, ToolCall::ListObjects),
            "expected ListObjects call"
        );
        assert!(
            matches!(reason, ConfirmReason::ConfirmAll),
            "expected ConfirmReason::ConfirmAll, got {:?}",
            reason
        );
    }

    /// Test that MotionRequest dispatch produces ClipInstanceAdd event with correct speed.
    #[test]
    fn test_motion_request_walk_produces_clip_instance_add() {
        let mut world = make_world();
        // Insert a source clip named "Walk_Loop" into ClipLibrary
        {
            let mut library = world.resource_mut::<ClipLibrary>();
            let source_id: thyllore_anim_core::editable::SourceClipId = 1;
            let clip = thyllore_anim_core::editable::EditableAnimationClip::new(source_id);
            let source = thyllore_anim_core::editable::SourceClip::new(
                source_id,
                "Walk_Loop".to_string(),
                clip,
            );
            library.insert_source(source_id, source);
        }

        // Spawn an entity with ClipSchedule and set as selected_entity
        let entity = world.spawn();
        world.insert_component(entity, crate::ecs::component::ClipSchedule::default());
        {
            let mut hierarchy = world.resource_mut::<crate::ecs::resource::EntitySelection>();
            hierarchy.selected_entity = Some(entity);
        }

        // Dispatch MotionRequest for Walk
        let timeline_state = world.resource::<TimelineState>();
        let clip_library = world.resource::<ClipLibrary>();
        let timeline_ctx = build_timeline_context(&timeline_state, &clip_library);
        drop(timeline_state);
        drop(clip_library);
        let outcome = dispatch_tool_call(
            &world,
            &timeline_ctx,
            &ToolCall::GenerateMotion(
                crate::helm::components::tool_call::MotionCategory::Walk,
                crate::helm::components::tool_call::SpeedPreset::Normal,
            ),
        );

        handle_dispatch_outcome(&world, outcome, "generate_motion");

        // Assert the applied ClipInstanceAdd added 1 instance with speed 1.0
        apply_ui_commands(&mut world);
        {
            let schedule = world
                .get_component::<crate::ecs::component::ClipSchedule>(entity)
                .expect("expected target entity to keep its ClipSchedule");
            assert_eq!(schedule.instances.len(), 1, "expected 1 added instance");
            assert_eq!(
                schedule.instances[0].speed, 1.0,
                "expected speed 1.0 for Normal"
            );
        }

        // Assert feedback is Executed
        {
            let state = world.resource::<HelmState>();
            match &state.feedback {
                Some(crate::ecs::resource::CommandFeedback::Executed(_)) => {}
                other => panic!("expected Executed feedback, got {:?}", other),
            }
        }

        // Assert motion_seed_counters[Walk] == 1
        {
            let state = world.resource::<HelmState>();
            let counter = state
                .motion_seed_counters
                .get(&crate::helm::components::tool_call::MotionCategory::Walk);
            assert_eq!(
                counter,
                Some(&1),
                "expected Walk counter to be 1, got {:?}",
                counter
            );
        }
    }

    /// Test that calling MotionRequest again increments counter and adds another event.
    #[test]
    fn test_motion_request_walk_second_call_increments_counter() {
        let mut world = make_world();

        // Insert a source clip named "Walk_Loop" into ClipLibrary
        {
            let mut library = world.resource_mut::<ClipLibrary>();
            let source_id: thyllore_anim_core::editable::SourceClipId = 1;
            let clip = thyllore_anim_core::editable::EditableAnimationClip::new(source_id);
            let source = thyllore_anim_core::editable::SourceClip::new(
                source_id,
                "Walk_Loop".to_string(),
                clip,
            );
            library.insert_source(source_id, source);
        }

        // Spawn an entity with ClipSchedule and set as selected_entity
        let entity = world.spawn();
        world.insert_component(entity, crate::ecs::component::ClipSchedule::default());
        {
            let mut hierarchy = world.resource_mut::<crate::ecs::resource::EntitySelection>();
            hierarchy.selected_entity = Some(entity);
        }

        // First call
        let timeline_state = world.resource::<TimelineState>();
        let clip_library = world.resource::<ClipLibrary>();
        let timeline_ctx = build_timeline_context(&timeline_state, &clip_library);
        drop(timeline_state);
        drop(clip_library);
        let outcome = dispatch_tool_call(
            &world,
            &timeline_ctx,
            &ToolCall::GenerateMotion(
                crate::helm::components::tool_call::MotionCategory::Walk,
                crate::helm::components::tool_call::SpeedPreset::Normal,
            ),
        );
        handle_dispatch_outcome(&world, outcome, "generate_motion");

        // Second call
        let timeline_state = world.resource::<TimelineState>();
        let clip_library = world.resource::<ClipLibrary>();
        let timeline_ctx = build_timeline_context(&timeline_state, &clip_library);
        drop(timeline_state);
        drop(clip_library);
        let outcome = dispatch_tool_call(
            &world,
            &timeline_ctx,
            &ToolCall::GenerateMotion(
                crate::helm::components::tool_call::MotionCategory::Walk,
                crate::helm::components::tool_call::SpeedPreset::Normal,
            ),
        );
        handle_dispatch_outcome(&world, outcome, "generate_motion");

        // Assert 2 instances were added (round robin progression)
        apply_ui_commands(&mut world);
        {
            let schedule = world
                .get_component::<crate::ecs::component::ClipSchedule>(entity)
                .expect("expected target entity to keep its ClipSchedule");
            assert_eq!(schedule.instances.len(), 2, "expected 2 added instances");
        }

        // Assert motion_seed_counters[Walk] == 2
        {
            let state = world.resource::<HelmState>();
            let counter = state
                .motion_seed_counters
                .get(&crate::helm::components::tool_call::MotionCategory::Walk);
            assert_eq!(
                counter,
                Some(&2),
                "expected Walk counter to be 2, got {:?}",
                counter
            );
        }
    }

    /// Test that MotionRequest for Jump with no matching clips produces Report feedback.
    #[test]
    fn test_motion_request_jump_no_matching_clips_produces_report() {
        let mut world = make_world();

        // Spawn an entity with ClipSchedule and set as selected_entity
        let entity = world.spawn();
        world.insert_component(entity, crate::ecs::component::ClipSchedule::default());
        {
            let mut hierarchy = world.resource_mut::<crate::ecs::resource::EntitySelection>();
            hierarchy.selected_entity = Some(entity);
        }

        // Dispatch MotionRequest for Jump (no matching clips in library)
        let timeline_state = world.resource::<TimelineState>();
        let clip_library = world.resource::<ClipLibrary>();
        let timeline_ctx = build_timeline_context(&timeline_state, &clip_library);
        let outcome = dispatch_tool_call(
            &world,
            &timeline_ctx,
            &ToolCall::GenerateMotion(
                crate::helm::components::tool_call::MotionCategory::Jump,
                crate::helm::components::tool_call::SpeedPreset::Normal,
            ),
        );

        let run_outcome = handle_dispatch_outcome(&world, outcome, "generate_motion");

        assert_eq!(run_outcome, RunOutcome::Failed(RunFailure::NoMatchingClip));

        // Assert feedback is Report
        {
            let state = world.resource::<HelmState>();
            match &state.feedback {
                Some(crate::ecs::resource::CommandFeedback::Report(_)) => {}
                other => panic!("expected Report feedback, got {:?}", other),
            }
        }

        // Assert queue length did not increase (still 0)
        {
            let queue = world.resource::<UiCommandQueue>();
            assert_eq!(queue.len(), 0, "expected no events in queue");
        }
    }

    fn published_facts(world: &World) -> Vec<HelmFact> {
        world.resource::<HelmState>().facts.clone()
    }

    #[test]
    fn a_cancelled_confirmation_publishes_one_fact() {
        let mut world = make_world();
        {
            let mut state = world.resource_mut::<HelmState>();
            state.pending = Some(PendingCall {
                call: ToolCall::PlayAnimation,
                reason: ConfirmReason::ConfirmAll,
                removal_target: None,
            });
            state.confirm_response = Some(false);
        }

        run_phase_once(&mut world);

        assert_eq!(
            published_facts(&world),
            [HelmFact::ConfirmAnswered(ConfirmAnswer::Cancelled {
                tool_name: "play_animation"
            })]
        );
    }

    #[test]
    fn a_confirmed_call_publishes_what_ran() {
        let mut world = make_world();
        {
            let mut state = world.resource_mut::<HelmState>();
            state.pending = Some(PendingCall {
                call: ToolCall::ListObjects,
                reason: ConfirmReason::ConfirmAll,
                removal_target: None,
            });
            state.confirm_response = Some(true);
        }

        run_phase_once(&mut world);

        assert_eq!(
            published_facts(&world),
            [HelmFact::ConfirmAnswered(ConfirmAnswer::Confirmed(
                CallRun {
                    tool_name: "list_objects",
                    argument_summary: None,
                    outcome: RunOutcome::Reported,
                }
            ))]
        );
    }

    #[test]
    fn a_confirm_response_without_a_pending_call_publishes_nothing() {
        let mut world = make_world();
        world.resource_mut::<HelmState>().confirm_response = Some(true);

        run_phase_once(&mut world);

        assert!(published_facts(&world).is_empty());
    }

    #[test]
    fn a_picked_candidate_publishes_whether_it_ran_or_waits() {
        let mut world = make_world();
        {
            let mut state = world.resource_mut::<HelmState>();
            state.confirm_all = false;
            state.clarify_choice = Some(Route::ListObjects);
        }
        run_phase_once(&mut world);
        {
            let mut state = world.resource_mut::<HelmState>();
            state.clarify_choice = Some(Route::PlayAnimation);
        }
        run_phase_once(&mut world);

        assert_eq!(
            published_facts(&world),
            [
                HelmFact::CandidatePicked {
                    route: Route::ListObjects,
                    followup: PickFollowup::Accepted(AcceptedFollowup::Ran(CallRun {
                        tool_name: "list_objects",
                        argument_summary: None,
                        outcome: RunOutcome::Reported,
                    })),
                },
                HelmFact::CandidatePicked {
                    route: Route::PlayAnimation,
                    followup: PickFollowup::Accepted(AcceptedFollowup::AwaitingConfirmation {
                        tool_name: "play_animation",
                        reason: ConfirmReason::Mutating,
                    }),
                },
            ]
        );
    }

    #[test]
    fn a_picked_candidate_without_its_object_publishes_an_unresolved_slot() {
        let mut world = make_world();
        {
            let mut state = world.resource_mut::<HelmState>();
            state.last_utterance = Some("select it".to_string());
            state.clarify_choice = Some(Route::SelectObject);
        }

        run_phase_once(&mut world);

        assert_eq!(
            published_facts(&world),
            [HelmFact::CandidatePicked {
                route: Route::SelectObject,
                followup: PickFollowup::SlotUnresolved,
            }]
        );
    }

    #[test]
    fn a_correction_runs_the_named_operation_for_the_latest_input() {
        let mut world = make_world();
        {
            let mut state = world.resource_mut::<HelmState>();
            state.confirm_all = false;
            state.last_utterance = Some("what is here".to_string());
            state.correction_choice = Some(Route::ListObjects);
        }

        run_phase_once(&mut world);

        let conditions = world.resource::<HelmState>().judging_conditions();
        assert_eq!(
            published_facts(&world),
            [HelmFact::OperationCorrected(CorrectedOperation {
                route: Route::ListObjects,
                followup: PickFollowup::Accepted(AcceptedFollowup::Ran(CallRun {
                    tool_name: "list_objects",
                    argument_summary: None,
                    outcome: RunOutcome::Reported,
                })),
                conditions,
            })]
        );
        assert!(world.resource::<HelmState>().reading_memory.is_empty());
    }

    #[test]
    fn a_correction_to_a_mutating_operation_waits_for_its_confirmation() {
        let mut world = make_world();
        {
            let mut state = world.resource_mut::<HelmState>();
            state.confirm_all = false;
            state.last_utterance = Some("go".to_string());
            state.correction_choice = Some(Route::PlayAnimation);
        }

        run_phase_once(&mut world);

        let facts = published_facts(&world);
        let [HelmFact::OperationCorrected(corrected)] = facts.as_slice() else {
            panic!("expected one correction, got {facts:?}");
        };
        assert_eq!(corrected.route, Route::PlayAnimation);
        assert_eq!(
            corrected.followup,
            PickFollowup::Accepted(AcceptedFollowup::AwaitingConfirmation {
                tool_name: "play_animation",
                reason: ConfirmReason::Mutating,
            })
        );
        assert!(world.resource::<HelmState>().pending.is_some());
    }

    #[test]
    fn a_correction_withdraws_the_call_that_waited_for_its_confirmation() {
        let mut world = make_world();
        {
            let mut state = world.resource_mut::<HelmState>();
            state.confirm_all = false;
            state.last_utterance = Some("what is here".to_string());
            state.pending = Some(PendingCall {
                call: ToolCall::PlayAnimation,
                reason: ConfirmReason::Mutating,
                removal_target: None,
            });
            state.correction_choice = Some(Route::ListObjects);
        }
        run_phase_once(&mut world);
        let facts_of_the_correction = published_facts(&world).len();

        world.resource_mut::<HelmState>().confirm_response = Some(true);
        run_phase_once(&mut world);

        assert!(world.resource::<HelmState>().pending.is_none());
        assert_eq!(published_facts(&world).len(), facts_of_the_correction);
    }

    #[test]
    fn a_new_input_withdraws_the_call_that_waited_for_its_confirmation() {
        let mut world = make_world();
        {
            let mut state = world.resource_mut::<HelmState>();
            state.runtime = RuntimeSlot::Failed("no model".to_string());
            state.pending = Some(PendingCall {
                call: ToolCall::PlayAnimation,
                reason: ConfirmReason::Mutating,
                removal_target: None,
            });
            state.submitted_utterance = Some("what is here".to_string());
        }
        run_phase_once(&mut world);
        let facts_of_the_input = published_facts(&world).len();

        world.resource_mut::<HelmState>().confirm_response = Some(true);
        run_phase_once(&mut world);

        assert!(world.resource::<HelmState>().pending.is_none());
        assert_eq!(published_facts(&world).len(), facts_of_the_input);
    }

    #[test]
    fn a_correction_without_an_input_to_correct_publishes_nothing() {
        let mut world = make_world();
        world.resource_mut::<HelmState>().correction_choice = Some(Route::ListObjects);

        run_phase_once(&mut world);

        assert!(published_facts(&world).is_empty());
    }

    #[test]
    fn an_input_to_a_failed_runtime_publishes_an_unavailable_judgement() {
        let mut world = make_world();
        {
            let mut state = world.resource_mut::<HelmState>();
            state.runtime = RuntimeSlot::Failed("no model".to_string());
            state.submitted_utterance = Some("Play  It".to_string());
        }

        run_phase_once(&mut world);

        let facts = published_facts(&world);
        let [HelmFact::InputJudged(judged)] = facts.as_slice() else {
            panic!("expected one judged input, got {facts:?}");
        };
        assert_eq!(judged.normalized_utterance, "play it");
        assert_eq!(judged.verdict, Verdict::Unavailable);
        assert!(judged.ranked.is_empty());
    }
}
