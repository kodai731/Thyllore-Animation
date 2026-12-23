//! Turns the facts the helm phase reported into the developer log and the feedback queue.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use thyllore_ml_core::feedback::helm as feedback;
use thyllore_ml_core::feedback::helm::{
    list_name_parts, record_turn, redact_utterance, ConsentState, EpochDay, InputOrigin, InputTurn,
    Judgement, Ranking, RouteId, RunResult, SessionContext, TurnEvent, TurnId, TurnPosition,
    TurnRecord, TurnSettings,
};

use crate::ecs::resource::{
    FrameClock, HelmFeedbackRecorder, HelmFeedbackTransport, HelmState, OpenTurn, RuntimeSlot,
};
use crate::ecs::systems::helm::feedback_consent::follow_stored_feedback_consent;
use crate::ecs::systems::helm::feedback_sending::notify_feedback_sender;
use crate::ecs::systems::helm::interaction_log::{
    append_interaction_entry, build_interaction_entry,
};
use crate::ecs::systems::helm::name_resolver::list_entity_names;
use crate::ecs::world::World;
use crate::helm::components::route::{HelmMode, Route};
use crate::helm::components::turn_fact::{
    AcceptedFollowup, ConfirmAnswer, CorrectedOperation, HelmFact, JudgedInput, JudgingConditions,
    PickFollowup, ReadingSource, RunFailure, RunOutcome, Verdict,
};
use crate::helm::systems::normalize::normalize_utterance;
use crate::helm::systems::resolution::ConfirmReason;

/// What a fact is recorded against: the scene's names and the router artifacts, read once.
pub struct RecordingScene {
    pub private_object_names: Vec<String>,
    pub origin: InputOrigin,
    pub exemplars_sha256: Option<String>,
    pub now: Instant,
    pub today: EpochDay,
}

pub fn record_helm_facts(world: &World) {
    let facts = std::mem::take(&mut world.resource_mut::<HelmState>().facts);
    if facts.is_empty() {
        return;
    }
    write_interaction_log(&facts);

    let Some(mut recorder) = world.get_resource_mut::<HelmFeedbackRecorder>() else {
        return;
    };
    follow_stored_feedback_consent(&mut recorder);
    let scene = read_recording_scene(world);
    for fact in facts {
        record_fact(&mut recorder, fact, &scene);
    }

    if let Some(transport) = world.get_resource::<HelmFeedbackTransport>() {
        notify_feedback_sender(&mut recorder, &transport, scene.today);
    }
}

fn write_interaction_log(facts: &[HelmFact]) {
    let unix_seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default();

    for fact in facts {
        if let Err(e) = append_interaction_entry(&build_interaction_entry(fact, unix_seconds)) {
            log_warn!("helm interaction log not written: {}", e);
        }
    }
}

fn read_recording_scene(world: &World) -> RecordingScene {
    let normalized_object_names: Vec<String> = list_entity_names(world)
        .iter()
        .flat_map(|name| list_name_parts(name))
        .map(|name_part| normalize_utterance(&name_part))
        .collect();
    let (private_object_names, exemplars_sha256) = match &world.resource::<HelmState>().runtime {
        RuntimeSlot::Ready(runtime) => (
            runtime
                .public_words
                .select_private_names(normalized_object_names),
            runtime.index.exemplars_sha256().map(str::to_string),
        ),
        RuntimeSlot::Uninitialized | RuntimeSlot::Failed(_) => (normalized_object_names, None),
    };

    RecordingScene {
        private_object_names,
        origin: find_input_origin(&world.resource::<FrameClock>()),
        exemplars_sha256,
        now: Instant::now(),
        today: EpochDay::today(),
    }
}

/// A reproducible run is driven by a script, not by a person at the editor.
fn find_input_origin(frame_clock: &FrameClock) -> InputOrigin {
    if frame_clock.is_fixed() {
        InputOrigin::Automated
    } else {
        InputOrigin::Interactive
    }
}

/// Without consent no turn is opened, numbered or written.
pub fn record_fact(recorder: &mut HelmFeedbackRecorder, fact: HelmFact, scene: &RecordingScene) {
    if recorder.consent.state() != ConsentState::Granted {
        keep_unrecorded_sample(recorder, fact, scene);
        return;
    }

    match fact {
        HelmFact::InputJudged(judged) => {
            supersede_open_turn(recorder);
            let position = take_next_position(recorder, scene);
            let turn = open_input_turn(recorder, judged, position, scene);
            keep_open_or_settle(recorder, turn);
        }
        HelmFact::ConfirmAnswered(answer) => {
            let awaiting_confirmation = recorder
                .open_turn
                .take_if(|turn| turn.route_awaiting_confirmation.is_some());
            let Some(mut turn) = awaiting_confirmation else {
                return;
            };
            apply_confirm_answer(&mut turn, &answer);
            write_turn(recorder, turn);
        }
        HelmFact::CandidatePicked { route, followup } => {
            let Some(mut turn) = recorder.open_turn.take() else {
                return;
            };
            apply_candidate_pick(&mut turn, route, &followup);
            keep_open_or_settle(recorder, turn);
        }
        HelmFact::OperationCorrected(corrected) => {
            supersede_open_turn(recorder);
            let Some(turn) = open_correction(recorder, &corrected, scene) else {
                return;
            };
            keep_open_or_settle(recorder, turn);
        }
        HelmFact::ReadingForgotten { conditions } => {
            let Some(target_turn) = find_forgotten_turn(recorder) else {
                return;
            };
            write_forgotten_reading(recorder, target_turn, &conditions, scene);
        }
    }
}

/// The input whose reading is forgotten. One that still awaits its confirmation stays open, so
/// that the answer reaches it; any other open turn is settled first.
fn find_forgotten_turn(recorder: &mut HelmFeedbackRecorder) -> Option<TurnId> {
    let input_awaiting_confirmation = recorder.open_turn.as_ref().filter(|turn| {
        turn.route_awaiting_confirmation.is_some() && matches!(turn.event, TurnEvent::Input(_))
    });
    if let Some(turn) = input_awaiting_confirmation {
        return Some(turn.turn_id.clone());
    }

    let correction_awaits_confirmation = recorder
        .open_turn
        .as_ref()
        .is_some_and(|turn| turn.route_awaiting_confirmation.is_some());
    if !correction_awaits_confirmation {
        settle_open_turn(recorder);
    }
    recorder.last_input_turn.clone()
}

pub fn settle_open_turn(recorder: &mut HelmFeedbackRecorder) {
    if let Some(turn) = recorder.open_turn.take() {
        write_turn(recorder, turn);
    }
}

/// Settles the open turn as one the user left for another input or operation.
fn supersede_open_turn(recorder: &mut HelmFeedbackRecorder) {
    if let Some(turn) = &mut recorder.open_turn {
        mark_unanswered_reply_superseded(&mut turn.event);
    }
    settle_open_turn(recorder);
}

fn mark_unanswered_reply_superseded(event: &mut TurnEvent) {
    let TurnEvent::Input(input) = event else {
        return;
    };

    match &mut input.judgement {
        Judgement::Accepted {
            course:
                feedback::AcceptedCourse::Confirmation {
                    reply: reply @ feedback::ConfirmReply::Unanswered,
                    ..
                },
            ..
        } => *reply = feedback::ConfirmReply::Superseded,
        Judgement::Clarified {
            reply: reply @ feedback::ClarifyReply::Unanswered,
            ..
        } => *reply = feedback::ClarifyReply::Superseded,
        Judgement::Accepted { .. }
        | Judgement::Clarified { .. }
        | Judgement::Rejected { .. }
        | Judgement::SlotUnresolved { .. }
        | Judgement::Unavailable => {}
    }
}

impl Drop for HelmFeedbackRecorder {
    fn drop(&mut self) {
        settle_open_turn(self);
    }
}

fn keep_unrecorded_sample(
    recorder: &mut HelmFeedbackRecorder,
    fact: HelmFact,
    scene: &RecordingScene,
) {
    let HelmFact::InputJudged(judged) = fact else {
        return;
    };
    let unnumbered_position = TurnPosition {
        seq: recorder.next_seq,
        gap_ms: None,
        day: scene.today,
    };

    let turn = open_input_turn(recorder, judged, unnumbered_position, scene);
    recorder.unrecorded_sample = serde_json::to_string_pretty(&to_record(turn)).ok();
}

fn open_input_turn(
    recorder: &HelmFeedbackRecorder,
    judged: JudgedInput,
    position: TurnPosition,
    scene: &RecordingScene,
) -> OpenTurn {
    let utterance = redact_utterance(
        &judged.normalized_utterance,
        &scene.private_object_names,
        recorder.limits.utterance_byte_limit,
    );
    let ranking = Ranking {
        candidates: judged
            .ranked
            .iter()
            .map(|(route, score)| feedback::Candidate(to_route_id(*route), *score))
            .collect(),
        raw_top_score: judged.raw_top_score,
    };
    let (judgement, route_awaiting_confirmation) = build_judgement(judged.verdict, ranking);

    OpenTurn {
        turn_id: TurnId::generate(),
        session: build_session_context(recorder, scene),
        position,
        settings: to_turn_settings(&judged.conditions),
        event: TurnEvent::Input(InputTurn {
            utterance,
            judgement,
        }),
        route_awaiting_confirmation,
    }
}

/// A correction names the input turn it corrects, so there is none without a written input.
fn open_correction(
    recorder: &mut HelmFeedbackRecorder,
    corrected: &CorrectedOperation,
    scene: &RecordingScene,
) -> Option<OpenTurn> {
    let target_turn = recorder.last_input_turn.clone()?;
    let route = to_route_id(corrected.route);
    let (result, route_awaiting_confirmation) = resolve_pick_followup(&route, &corrected.followup);

    Some(OpenTurn {
        turn_id: TurnId::generate(),
        session: build_session_context(recorder, scene),
        position: take_next_position(recorder, scene),
        settings: to_turn_settings(&corrected.conditions),
        event: TurnEvent::Correction {
            target_turn,
            route,
            result,
        },
        route_awaiting_confirmation,
    })
}

/// What ran at once, and the route whose confirmation is still to come.
fn resolve_pick_followup(
    route_id: &RouteId,
    followup: &PickFollowup,
) -> (Option<RunResult>, Option<RouteId>) {
    match followup {
        PickFollowup::Accepted(AcceptedFollowup::Ran(run)) => {
            (Some(to_run_result(route_id.clone(), run.outcome)), None)
        }
        PickFollowup::Accepted(AcceptedFollowup::AwaitingConfirmation { .. }) => {
            (None, Some(route_id.clone()))
        }
        PickFollowup::SlotUnresolved => (None, None),
    }
}

fn build_judgement(verdict: Verdict, ranking: Ranking) -> (Judgement, Option<RouteId>) {
    match verdict {
        Verdict::Accepted {
            route,
            source,
            followup,
        } => {
            let route_id = to_route_id(route);
            let (course, route_awaiting_confirmation) = match followup {
                AcceptedFollowup::Ran(run) => (
                    feedback::AcceptedCourse::Direct(to_run_result(route_id, run.outcome)),
                    None,
                ),
                AcceptedFollowup::AwaitingConfirmation { reason, .. } => (
                    feedback::AcceptedCourse::Confirmation {
                        route: route_id.clone(),
                        reason: to_recorded_reason(reason),
                        reply: feedback::ConfirmReply::Unanswered,
                    },
                    Some(route_id),
                ),
            };
            let judgement = Judgement::Accepted {
                ranking,
                source: match source {
                    ReadingSource::Router => feedback::DecisionSource::Router,
                    ReadingSource::Memory => feedback::DecisionSource::ReadingMemory,
                },
                course,
            };
            (judgement, route_awaiting_confirmation)
        }
        Verdict::Clarified => (
            Judgement::Clarified {
                ranking,
                reply: feedback::ClarifyReply::Unanswered,
            },
            None,
        ),
        Verdict::Rejected => (Judgement::Rejected { ranking }, None),
        Verdict::SlotUnresolved => (Judgement::SlotUnresolved { ranking }, None),
        Verdict::Unavailable => (Judgement::Unavailable, None),
    }
}

fn apply_confirm_answer(turn: &mut OpenTurn, answer: &ConfirmAnswer) {
    let Some(route_id) = turn.route_awaiting_confirmation.take() else {
        return;
    };

    match (&mut turn.event, answer) {
        (TurnEvent::Input(input), _) => {
            apply_confirm_answer_to_input(&mut input.judgement, answer, route_id)
        }
        (TurnEvent::Correction { result, .. }, ConfirmAnswer::Confirmed(run)) => {
            *result = Some(to_run_result(route_id, run.outcome))
        }
        (TurnEvent::Correction { .. }, ConfirmAnswer::Cancelled { .. })
        | (TurnEvent::ForgetReading { .. }, _) => {}
    }
}

fn apply_confirm_answer_to_input(
    judgement: &mut Judgement,
    answer: &ConfirmAnswer,
    route_id: RouteId,
) {
    match (judgement, answer) {
        (
            Judgement::Accepted {
                course: feedback::AcceptedCourse::Confirmation { reply, .. },
                ..
            },
            ConfirmAnswer::Cancelled { .. },
        ) => *reply = feedback::ConfirmReply::Cancelled,
        (
            Judgement::Accepted {
                course: feedback::AcceptedCourse::Confirmation { reply, .. },
                ..
            },
            ConfirmAnswer::Confirmed(run),
        ) => *reply = feedback::ConfirmReply::Confirmed(to_run_result(route_id, run.outcome)),
        (
            Judgement::Clarified {
                reply: feedback::ClarifyReply::Picked { result, .. },
                ..
            },
            ConfirmAnswer::Confirmed(run),
        ) => *result = Some(to_run_result(route_id, run.outcome)),
        _ => {}
    }
}

fn apply_candidate_pick(turn: &mut OpenTurn, route: Route, followup: &PickFollowup) {
    let TurnEvent::Input(InputTurn {
        judgement: Judgement::Clarified { reply, .. },
        ..
    }) = &mut turn.event
    else {
        return;
    };
    let route_id = to_route_id(route);

    let (result, route_awaiting_confirmation) = resolve_pick_followup(&route_id, followup);
    turn.route_awaiting_confirmation = route_awaiting_confirmation;
    *reply = feedback::ClarifyReply::Picked {
        route: route_id,
        result,
    };
}

fn keep_open_or_settle(recorder: &mut HelmFeedbackRecorder, turn: OpenTurn) {
    let awaits_confirmation = turn.route_awaiting_confirmation.is_some();
    let awaits_pick = matches!(
        turn.event,
        TurnEvent::Input(InputTurn {
            judgement: Judgement::Clarified {
                reply: feedback::ClarifyReply::Unanswered,
                ..
            },
            ..
        })
    );

    if awaits_confirmation || awaits_pick {
        recorder.open_turn = Some(turn);
    } else {
        write_turn(recorder, turn);
    }
}

fn to_record(turn: OpenTurn) -> TurnRecord {
    TurnRecord::new(turn.session, turn.position, turn.settings, turn.event)
        .with_turn_id(turn.turn_id)
}

fn write_turn(recorder: &mut HelmFeedbackRecorder, turn: OpenTurn) {
    let record = to_record(turn);
    match record.event() {
        TurnEvent::Input(_) => recorder.last_input_turn = Some(record.turn_id().clone()),
        TurnEvent::Correction { .. } | TurnEvent::ForgetReading { .. } => {}
    }
    write_record(recorder, &record);
}

fn write_forgotten_reading(
    recorder: &mut HelmFeedbackRecorder,
    target_turn: TurnId,
    conditions: &JudgingConditions,
    scene: &RecordingScene,
) {
    let record = TurnRecord::new(
        build_session_context(recorder, scene),
        take_next_position(recorder, scene),
        to_turn_settings(conditions),
        TurnEvent::ForgetReading { target_turn },
    );
    write_record(recorder, &record);
}

fn write_record(recorder: &HelmFeedbackRecorder, record: &TurnRecord) {
    let written = record_turn(
        &recorder.consent,
        &recorder.paths.queue,
        record,
        &recorder.limits,
    );
    if let Err(e) = written {
        log_warn!("helm feedback: turn not queued: {:#}", e);
    }
}

fn build_session_context(
    recorder: &HelmFeedbackRecorder,
    scene: &RecordingScene,
) -> SessionContext {
    SessionContext {
        session_id: recorder.session_id.clone(),
        origin: scene.origin,
        bundle: recorder.bundle.clone(),
        exemplars_sha256: scene.exemplars_sha256.clone(),
        engine_version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

fn take_next_position(recorder: &mut HelmFeedbackRecorder, scene: &RecordingScene) -> TurnPosition {
    let gap_ms = recorder
        .last_turn_at
        .map(|previous| scene.now.saturating_duration_since(previous).as_millis() as u64);
    let seq = recorder.next_seq;

    recorder.next_seq += 1;
    recorder.last_turn_at = Some(scene.now);

    TurnPosition {
        seq,
        gap_ms,
        day: scene.today,
    }
}

fn to_route_id(route: Route) -> RouteId {
    RouteId::new(route.id())
}

fn to_run_result(route_id: RouteId, outcome: RunOutcome) -> RunResult {
    match outcome {
        RunOutcome::Executed => RunResult::Executed(route_id),
        RunOutcome::Reported => RunResult::Reported(route_id),
        RunOutcome::Failed(failure) => RunResult::Failed {
            route: route_id,
            reason: to_failure_reason(failure),
        },
    }
}

fn to_failure_reason(failure: RunFailure) -> feedback::FailureReason {
    match failure {
        RunFailure::NoTarget => feedback::FailureReason::NoTarget,
        RunFailure::ObjectNotFound => feedback::FailureReason::ObjectNotFound,
        RunFailure::ObjectNameAmbiguous => feedback::FailureReason::ObjectAmbiguous,
        RunFailure::NoMatchingClip => feedback::FailureReason::NoMatchingClip,
        RunFailure::ResourceUnavailable => feedback::FailureReason::ResourceUnavailable,
    }
}

fn to_recorded_reason(reason: ConfirmReason) -> feedback::ConfirmReason {
    match reason {
        ConfirmReason::ConfirmAll => feedback::ConfirmReason::ConfirmAll,
        ConfirmReason::NearMiss => feedback::ConfirmReason::NearMiss,
        ConfirmReason::LowConfidence => feedback::ConfirmReason::LowConfidence,
        ConfirmReason::Mutating => feedback::ConfirmReason::Mutating,
    }
}

fn to_turn_settings(conditions: &JudgingConditions) -> TurnSettings {
    TurnSettings {
        mode: match conditions.mode {
            HelmMode::ReadOnly => feedback::RecordedMode::ReadOnly,
            HelmMode::AllowEdit => feedback::RecordedMode::AllowEdit,
        },
        confirm_all: conditions.confirm_all,
        tau_reject: conditions.thresholds.tau_reject,
        tau_confirm: conditions.thresholds.tau_confirm,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::Value;
    use thyllore_ml_core::feedback::helm::{
        grant_consent, read_queued_turns, withdraw_consent, HelmConsent, HelmFeedbackLimits,
    };

    use super::*;
    use crate::ecs::resource::HelmFeedbackPaths;
    use crate::helm::components::turn_fact::CallRun;
    use crate::helm::systems::router::RouterThresholds;

    fn conditions() -> JudgingConditions {
        JudgingConditions {
            mode: HelmMode::AllowEdit,
            confirm_all: false,
            thresholds: RouterThresholds {
                tau_reject: 0.5,
                delta: 0.0,
                tau_confirm: 0.75,
                tau_raw: 0.0,
                tau_raw_nearmiss: 0.0,
            },
        }
    }

    fn scene() -> RecordingScene {
        RecordingScene {
            private_object_names: vec!["herosword".to_string()],
            origin: InputOrigin::Interactive,
            exemplars_sha256: Some("c05b".to_string()),
            now: Instant::now(),
            today: EpochDay::from_unix_seconds(0),
        }
    }

    fn recorder_with(consent: HelmConsent, queue_path: &Path) -> HelmFeedbackRecorder {
        HelmFeedbackRecorder::new(
            consent,
            HelmFeedbackLimits::default(),
            HelmFeedbackPaths {
                consent: queue_path.with_file_name("consent.json"),
                queue: queue_path.to_path_buf(),
            },
            "bundle".to_string(),
        )
    }

    fn granted_recorder(queue_path: &Path) -> HelmFeedbackRecorder {
        let mut recorder = recorder_with(HelmConsent::default(), queue_path);
        grant_consent(&mut recorder.consent, &recorder.paths.consent).expect("grant");
        recorder
    }

    fn judged(utterance: &str, verdict: Verdict) -> HelmFact {
        HelmFact::InputJudged(JudgedInput {
            normalized_utterance: utterance.to_string(),
            conditions: conditions(),
            ranked: vec![(Route::PlayAnimation, 0.75), (Route::PauseAnimation, 0.5)],
            raw_top_score: Some(0.875),
            verdict,
        })
    }

    fn ran(tool_name: &'static str, outcome: RunOutcome) -> CallRun {
        CallRun {
            tool_name,
            argument_summary: None,
            outcome,
        }
    }

    fn awaiting_play_confirmation() -> Verdict {
        Verdict::Accepted {
            route: Route::PlayAnimation,
            source: ReadingSource::Router,
            followup: AcceptedFollowup::AwaitingConfirmation {
                tool_name: "play_animation",
                reason: ConfirmReason::Mutating,
            },
        }
    }

    fn queued_lines(queue_path: &Path) -> Vec<Value> {
        read_queued_turns(queue_path)
            .expect("read")
            .iter()
            .map(|queued| serde_json::from_str(&queued.line).expect("json"))
            .collect()
    }

    #[test]
    fn nothing_is_written_or_numbered_without_consent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("config").join("queue.jsonl");
        let mut recorder = recorder_with(HelmConsent::default(), &queue_path);

        record_fact(&mut recorder, judged("play", Verdict::Rejected), &scene());
        record_fact(&mut recorder, judged("play", Verdict::Clarified), &scene());

        assert!(!queue_path.parent().expect("parent").exists());
        assert_eq!(recorder.next_seq, 0);
        assert!(recorder.open_turn.is_none());
    }

    #[test]
    fn the_latest_input_before_consent_is_kept_in_memory_without_the_object_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("config").join("queue.jsonl");
        let mut recorder = recorder_with(HelmConsent::default(), &queue_path);

        record_fact(&mut recorder, judged("first", Verdict::Rejected), &scene());
        record_fact(
            &mut recorder,
            judged("hide herosword", Verdict::Rejected),
            &scene(),
        );

        let sample = recorder.unrecorded_sample.as_deref().expect("sample");
        assert!(sample.contains("hide"));
        assert!(!sample.contains("first"));
        assert!(!sample.contains("herosword"));
    }

    #[test]
    fn a_fixed_step_run_is_automated_and_a_wall_clock_run_is_interactive() {
        assert_eq!(
            find_input_origin(&FrameClock::fixed(FrameClock::BATCH_DELTA_SECONDS)),
            InputOrigin::Automated
        );
        assert_eq!(
            find_input_origin(&FrameClock::wall_clock()),
            InputOrigin::Interactive
        );
    }

    #[test]
    fn an_input_that_ran_at_once_is_one_line() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);
        let verdict = Verdict::Accepted {
            route: Route::ListObjects,
            source: ReadingSource::Router,
            followup: AcceptedFollowup::Ran(ran("list_objects", RunOutcome::Reported)),
        };

        record_fact(&mut recorder, judged("list everything", verdict), &scene());

        let lines = queued_lines(&queue_path);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["utterance"], "list everything");
        assert_eq!(lines[0]["decision"]["kind"], "accepted");
        assert_eq!(lines[0]["result"], "reported:list_objects");
        assert_eq!(lines[0]["bundle"], "bundle");
        assert_eq!(lines[0]["exemplars_sha256"], "c05b");
        assert_eq!(lines[0]["origin"], "interactive");
        assert_eq!(lines[0]["settings"]["mode"], "allow_edit");
    }

    #[test]
    fn an_input_that_could_not_run_names_its_route_and_what_was_missing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);
        let failed = RunOutcome::Failed(RunFailure::NoTarget);
        let verdict = Verdict::Accepted {
            route: Route::PlayAnimation,
            source: ReadingSource::Router,
            followup: AcceptedFollowup::Ran(ran("play_animation", failed)),
        };

        record_fact(&mut recorder, judged("play", verdict), &scene());

        let lines = queued_lines(&queue_path);
        assert_eq!(lines[0]["result"], "failed");
        assert_eq!(lines[0]["failure"]["route"], Route::PlayAnimation.id());
        assert_eq!(lines[0]["failure"]["reason"], "no_target");
    }

    #[test]
    fn a_rejected_input_is_written_without_the_object_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);

        record_fact(
            &mut recorder,
            judged("show me herosword head to toe", Verdict::Rejected),
            &scene(),
        );

        let lines = queued_lines(&queue_path);
        assert_eq!(lines[0]["utterance"], "show me <object> head to toe");
        assert_eq!(lines[0]["decision"]["kind"], "rejected");
        assert_eq!(
            lines[0]["decision"]["candidates"][0],
            serde_json::json!(["play_animation", 0.75])
        );
    }

    #[test]
    fn a_confirmation_is_written_once_it_is_answered() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);

        record_fact(
            &mut recorder,
            judged("play", awaiting_play_confirmation()),
            &scene(),
        );
        assert!(queued_lines(&queue_path).is_empty());

        let confirmed = ConfirmAnswer::Confirmed(ran("play_animation", RunOutcome::Executed));
        record_fact(
            &mut recorder,
            HelmFact::ConfirmAnswered(confirmed),
            &scene(),
        );

        let lines = queued_lines(&queue_path);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["decision"]["confirm_reason"], "mutating");
        assert_eq!(lines[0]["response"], "confirmed");
        assert_eq!(lines[0]["result"], "executed:play_animation");
    }

    #[test]
    fn a_cancelled_confirmation_is_written_as_not_executed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);

        record_fact(
            &mut recorder,
            judged("play", awaiting_play_confirmation()),
            &scene(),
        );
        let cancelled = ConfirmAnswer::Cancelled {
            tool_name: "play_animation",
        };
        record_fact(
            &mut recorder,
            HelmFact::ConfirmAnswered(cancelled),
            &scene(),
        );

        let lines = queued_lines(&queue_path);
        assert_eq!(lines[0]["response"], "cancelled");
        assert_eq!(lines[0]["result"], "not_executed");
    }

    #[test]
    fn a_cancelled_confirmation_names_the_route_that_was_offered() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);
        let offered_below_the_top_candidate = Verdict::Accepted {
            route: Route::PauseAnimation,
            source: ReadingSource::Memory,
            followup: AcceptedFollowup::AwaitingConfirmation {
                tool_name: "pause_animation",
                reason: ConfirmReason::ConfirmAll,
            },
        };

        record_fact(
            &mut recorder,
            judged("hold it", offered_below_the_top_candidate),
            &scene(),
        );
        let cancelled = ConfirmAnswer::Cancelled {
            tool_name: "pause_animation",
        };
        record_fact(
            &mut recorder,
            HelmFact::ConfirmAnswered(cancelled),
            &scene(),
        );

        let lines = queued_lines(&queue_path);
        assert_eq!(
            lines[0]["decision"]["confirm_route"],
            Route::PauseAnimation.id()
        );
        assert_ne!(
            lines[0]["decision"]["candidates"][0][0],
            lines[0]["decision"]["confirm_route"]
        );
        assert_eq!(lines[0]["response"], "cancelled");
    }

    #[test]
    fn the_next_input_settles_an_unanswered_turn_and_follows_it_in_order() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);

        record_fact(
            &mut recorder,
            judged("play", awaiting_play_confirmation()),
            &scene(),
        );
        record_fact(
            &mut recorder,
            judged("stop it", Verdict::Rejected),
            &scene(),
        );

        let lines = queued_lines(&queue_path);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["utterance"], "play");
        assert_eq!(lines[0]["response"], "superseded");
        assert_eq!(lines[0]["result"], "not_executed");
        assert_eq!(lines[0]["seq"], 0);
        assert!(lines[0].get("gap_ms").is_none());
        assert_eq!(lines[1]["seq"], 1);
        assert!(lines[1]["gap_ms"].is_u64());
        assert_eq!(lines[0]["session_id"], lines[1]["session_id"]);
    }

    #[test]
    fn a_picked_candidate_that_ran_closes_the_clarified_turn() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);

        record_fact(&mut recorder, judged("stop", Verdict::Clarified), &scene());
        let picked = HelmFact::CandidatePicked {
            route: Route::ListObjects,
            followup: PickFollowup::Accepted(AcceptedFollowup::Ran(ran(
                "list_objects",
                RunOutcome::Reported,
            ))),
        };
        record_fact(&mut recorder, picked, &scene());

        let lines = queued_lines(&queue_path);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["decision"]["kind"], "clarified");
        assert_eq!(lines[0]["response"], "picked:list_objects");
        assert_eq!(lines[0]["result"], "reported:list_objects");
    }

    #[test]
    fn a_picked_candidate_waits_for_its_confirmation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);

        record_fact(&mut recorder, judged("stop", Verdict::Clarified), &scene());
        let picked = HelmFact::CandidatePicked {
            route: Route::PauseAnimation,
            followup: PickFollowup::Accepted(AcceptedFollowup::AwaitingConfirmation {
                tool_name: "pause_animation",
                reason: ConfirmReason::Mutating,
            }),
        };
        record_fact(&mut recorder, picked, &scene());
        assert!(queued_lines(&queue_path).is_empty());

        let confirmed = ConfirmAnswer::Confirmed(ran("pause_animation", RunOutcome::Executed));
        record_fact(
            &mut recorder,
            HelmFact::ConfirmAnswered(confirmed),
            &scene(),
        );

        let lines = queued_lines(&queue_path);
        assert_eq!(lines[0]["response"], "picked:pause_animation");
        assert_eq!(lines[0]["result"], "executed:pause_animation");
    }

    #[test]
    fn a_confirmation_answer_leaves_a_turn_that_waits_for_its_pick_open() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);

        record_fact(&mut recorder, judged("stop", Verdict::Clarified), &scene());
        let confirmed = ConfirmAnswer::Confirmed(ran("play_animation", RunOutcome::Executed));
        record_fact(
            &mut recorder,
            HelmFact::ConfirmAnswered(confirmed),
            &scene(),
        );
        assert!(queued_lines(&queue_path).is_empty());

        let picked = HelmFact::CandidatePicked {
            route: Route::ListObjects,
            followup: PickFollowup::Accepted(AcceptedFollowup::Ran(ran(
                "list_objects",
                RunOutcome::Reported,
            ))),
        };
        record_fact(&mut recorder, picked, &scene());

        let lines = queued_lines(&queue_path);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["response"], "picked:list_objects");
    }

    fn corrected(route: Route, followup: AcceptedFollowup) -> HelmFact {
        HelmFact::OperationCorrected(CorrectedOperation {
            route,
            followup: PickFollowup::Accepted(followup),
            conditions: conditions(),
        })
    }

    #[test]
    fn a_correction_names_the_rejected_input_and_what_ran_instead() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);

        record_fact(&mut recorder, judged("stop", Verdict::Rejected), &scene());
        let correction = corrected(
            Route::ListObjects,
            AcceptedFollowup::Ran(ran("list_objects", RunOutcome::Reported)),
        );
        record_fact(&mut recorder, correction, &scene());

        let lines = queued_lines(&queue_path);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1]["kind"], "correction");
        assert_eq!(lines[1]["target_turn"], lines[0]["turn_id"]);
        assert_eq!(lines[1]["route"], "list_objects");
        assert_eq!(lines[1]["result"], "reported:list_objects");
        assert_eq!(lines[1]["seq"], 1);
    }

    #[test]
    fn a_correction_settles_the_unanswered_turn_it_corrects() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);

        record_fact(&mut recorder, judged("stop", Verdict::Clarified), &scene());
        let correction = corrected(
            Route::ListObjects,
            AcceptedFollowup::Ran(ran("list_objects", RunOutcome::Reported)),
        );
        record_fact(&mut recorder, correction, &scene());

        let lines = queued_lines(&queue_path);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["response"], "superseded");
        assert_eq!(lines[1]["target_turn"], lines[0]["turn_id"]);
    }

    #[test]
    fn a_correction_waits_for_its_confirmation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);
        let awaiting = AcceptedFollowup::AwaitingConfirmation {
            tool_name: "pause_animation",
            reason: ConfirmReason::Mutating,
        };

        record_fact(&mut recorder, judged("stop", Verdict::Rejected), &scene());
        record_fact(
            &mut recorder,
            corrected(Route::PauseAnimation, awaiting),
            &scene(),
        );
        assert_eq!(queued_lines(&queue_path).len(), 1);

        let confirmed = ConfirmAnswer::Confirmed(ran("pause_animation", RunOutcome::Executed));
        record_fact(
            &mut recorder,
            HelmFact::ConfirmAnswered(confirmed),
            &scene(),
        );

        let lines = queued_lines(&queue_path);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1]["route"], "pause_animation");
        assert_eq!(lines[1]["result"], "executed:pause_animation");
    }

    #[test]
    fn a_cancelled_correction_is_written_as_not_executed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);
        let awaiting = AcceptedFollowup::AwaitingConfirmation {
            tool_name: "pause_animation",
            reason: ConfirmReason::Mutating,
        };

        record_fact(&mut recorder, judged("stop", Verdict::Rejected), &scene());
        record_fact(
            &mut recorder,
            corrected(Route::PauseAnimation, awaiting),
            &scene(),
        );
        let cancelled = ConfirmAnswer::Cancelled {
            tool_name: "pause_animation",
        };
        record_fact(
            &mut recorder,
            HelmFact::ConfirmAnswered(cancelled),
            &scene(),
        );

        let lines = queued_lines(&queue_path);
        assert_eq!(lines[1]["route"], "pause_animation");
        assert_eq!(lines[1]["result"], "not_executed");
    }

    #[test]
    fn a_correction_without_a_written_input_is_not_written_or_numbered() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);
        let correction = corrected(
            Route::ListObjects,
            AcceptedFollowup::Ran(ran("list_objects", RunOutcome::Reported)),
        );

        record_fact(&mut recorder, correction, &scene());

        assert!(queued_lines(&queue_path).is_empty());
        assert_eq!(recorder.next_seq, 0);
    }

    #[test]
    fn a_forgotten_reading_points_at_the_last_input_turn() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);

        record_fact(&mut recorder, judged("stop", Verdict::Rejected), &scene());
        let forgotten = HelmFact::ReadingForgotten {
            conditions: conditions(),
        };
        record_fact(&mut recorder, forgotten, &scene());

        let lines = queued_lines(&queue_path);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1]["kind"], "forget_reading");
        assert_eq!(lines[1]["target_turn"], lines[0]["turn_id"]);
    }

    #[test]
    fn a_reading_forgotten_while_its_confirmation_is_pending_still_takes_the_answer() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);

        record_fact(
            &mut recorder,
            judged("play", awaiting_play_confirmation()),
            &scene(),
        );
        let forgotten = HelmFact::ReadingForgotten {
            conditions: conditions(),
        };
        record_fact(&mut recorder, forgotten, &scene());
        let confirmed = ConfirmAnswer::Confirmed(ran("play_animation", RunOutcome::Executed));
        record_fact(
            &mut recorder,
            HelmFact::ConfirmAnswered(confirmed),
            &scene(),
        );

        let lines = queued_lines(&queue_path);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["kind"], "forget_reading");
        assert_eq!(lines[1]["response"], "confirmed");
        assert_eq!(lines[1]["result"], "executed:play_animation");
        assert_eq!(lines[0]["target_turn"], lines[1]["turn_id"]);
    }

    #[test]
    fn a_withdrawal_stored_by_another_engine_ends_the_recording() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let recorder = granted_recorder(&queue_path);
        let session_before = recorder.session_id.clone();
        let mut consent_of_another_engine = recorder.consent.clone();
        withdraw_consent(
            &mut consent_of_another_engine,
            &recorder.paths.consent,
            &queue_path,
        )
        .expect("withdraw");
        let mut world = World::new();
        world.insert_resource(recorder);
        world.insert_resource(FrameClock::fixed(FrameClock::BATCH_DELTA_SECONDS));
        world.insert_resource(HelmState {
            facts: vec![judged("play", Verdict::Rejected)],
            ..HelmState::default()
        });

        record_helm_facts(&world);

        let recorder = world.resource::<HelmFeedbackRecorder>();
        assert!(queued_lines(&queue_path).is_empty());
        assert_ne!(recorder.consent.state(), ConsentState::Granted);
        assert_ne!(recorder.session_id, session_before);
    }

    #[test]
    fn the_facts_the_phase_left_in_the_world_reach_the_queue_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let entity_name = "HeroSword";
        let mut world = World::new();
        let entity = world.spawn();
        world.insert_component(entity, crate::ecs::world::Name(entity_name.to_string()));
        world.insert_resource(granted_recorder(&queue_path));
        world.insert_resource(FrameClock::fixed(FrameClock::BATCH_DELTA_SECONDS));
        world.insert_resource(HelmState {
            facts: vec![judged("hide herosword", Verdict::Rejected)],
            ..HelmState::default()
        });

        record_helm_facts(&world);
        record_helm_facts(&world);

        let lines = queued_lines(&queue_path);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["utterance"], "hide <object>");
        assert_eq!(lines[0]["origin"], "automated");
        assert!(world.resource::<HelmState>().facts.is_empty());
    }

    #[test]
    fn dropping_the_recorder_settles_the_open_turn() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut recorder = granted_recorder(&queue_path);
        record_fact(&mut recorder, judged("stop", Verdict::Clarified), &scene());

        drop(recorder);

        let lines = queued_lines(&queue_path);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["response"], "none");
    }
}
