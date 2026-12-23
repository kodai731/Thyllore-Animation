use serde::{Serialize, Serializer};

use super::id::{SessionId, TurnId};
use super::turn::{
    AcceptedCourse, Candidate, ClarifyReply, ConfirmReason, ConfirmReply, DecisionSource,
    FailureReason, InputOrigin, InputTurn, Judgement, Ranking, RouteId, RunResult, TurnEvent,
    TurnRecord, TurnSettings, HELM_FEEDBACK_SCHEMA,
};

const DROPPED_MARK: &str = "dropped";
const NO_RESPONSE: &str = "none";
const SUPERSEDED: &str = "superseded";
const NOT_EXECUTED: &str = "not_executed";

impl Serialize for TurnRecord {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let session = self.session();
        let position = self.position();

        let line = RecordLine {
            schema: HELM_FEEDBACK_SCHEMA,
            turn_id: self.turn_id(),
            session_id: &session.session_id,
            origin: session.origin,
            seq: position.seq,
            gap_ms: position.gap_ms,
            day: position.day.calendar_number(),
            bundle: &session.bundle,
            exemplars_sha256: session.exemplars_sha256.as_deref(),
            engine_version: &session.engine_version,
            settings: self.settings(),
            event: build_event_fields(self.event()),
        };
        line.serialize(serializer)
    }
}

#[derive(Serialize)]
struct RecordLine<'a> {
    schema: &'static str,
    turn_id: &'a TurnId,
    session_id: &'a SessionId,
    origin: InputOrigin,
    seq: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    gap_ms: Option<u64>,
    day: u32,
    bundle: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    exemplars_sha256: Option<&'a str>,
    engine_version: &'a str,
    settings: &'a TurnSettings,
    #[serde(flatten)]
    event: EventFields<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum EventFields<'a> {
    Input {
        utterance: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        redacted: Option<&'static str>,
        decision: DecisionFields<'a>,
        response: String,
        result: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        failure: Option<FailureFields<'a>>,
    },
    Correction {
        kind: &'static str,
        target_turn: &'a TurnId,
        route: &'a RouteId,
        result: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        failure: Option<FailureFields<'a>>,
    },
    ForgetReading {
        kind: &'static str,
        target_turn: &'a TurnId,
    },
}

#[derive(Serialize)]
struct FailureFields<'a> {
    route: &'a RouteId,
    reason: FailureReason,
}

#[derive(Serialize)]
struct DecisionFields<'a> {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    candidates: Option<&'a [Candidate]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw_top_score: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    confirm_reason: Option<ConfirmReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    confirm_route: Option<&'a RouteId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    from_memory: Option<bool>,
}

fn build_event_fields(event: &TurnEvent) -> EventFields<'_> {
    match event {
        TurnEvent::Input(input) => build_input_fields(input),
        TurnEvent::Correction {
            target_turn,
            route,
            result,
        } => EventFields::Correction {
            kind: "correction",
            target_turn,
            route,
            result: format_result(result.as_ref()),
            failure: build_failure_fields(result.as_ref()),
        },
        TurnEvent::ForgetReading { target_turn } => EventFields::ForgetReading {
            kind: "forget_reading",
            target_turn,
        },
    }
}

fn build_input_fields(input: &InputTurn) -> EventFields<'_> {
    let recorded_text = input.utterance.text();
    let run_result = find_run_result(&input.judgement);

    EventFields::Input {
        utterance: recorded_text.unwrap_or_default(),
        redacted: recorded_text.is_none().then_some(DROPPED_MARK),
        decision: build_decision_fields(&input.judgement),
        response: format_response(&input.judgement),
        result: format_result(run_result),
        failure: build_failure_fields(run_result),
    }
}

fn build_decision_fields(judgement: &Judgement) -> DecisionFields<'_> {
    match judgement {
        Judgement::Accepted {
            ranking,
            source,
            course,
        } => DecisionFields {
            confirm_reason: match course {
                AcceptedCourse::Direct(_) => None,
                AcceptedCourse::Confirmation { reason, .. } => Some(*reason),
            },
            confirm_route: match course {
                AcceptedCourse::Direct(_) => None,
                AcceptedCourse::Confirmation { route, .. } => Some(route),
            },
            from_memory: match source {
                DecisionSource::Router => None,
                DecisionSource::ReadingMemory => Some(true),
            },
            ..build_ranked_decision("accepted", ranking)
        },
        Judgement::Clarified { ranking, .. } => build_ranked_decision("clarified", ranking),
        Judgement::Rejected { ranking } => build_ranked_decision("rejected", ranking),
        Judgement::SlotUnresolved { ranking } => build_ranked_decision("slot_unresolved", ranking),
        Judgement::Unavailable => DecisionFields {
            kind: "unavailable",
            candidates: None,
            raw_top_score: None,
            confirm_reason: None,
            confirm_route: None,
            from_memory: None,
        },
    }
}

fn build_ranked_decision<'a>(kind: &'static str, ranking: &'a Ranking) -> DecisionFields<'a> {
    DecisionFields {
        kind,
        candidates: Some(&ranking.candidates),
        raw_top_score: ranking.raw_top_score,
        confirm_reason: None,
        confirm_route: None,
        from_memory: None,
    }
}

fn format_response(judgement: &Judgement) -> String {
    match judgement {
        Judgement::Accepted {
            course: AcceptedCourse::Confirmation { reply, .. },
            ..
        } => match reply {
            ConfirmReply::Unanswered => NO_RESPONSE.to_string(),
            ConfirmReply::Superseded => SUPERSEDED.to_string(),
            ConfirmReply::Cancelled => "cancelled".to_string(),
            ConfirmReply::Confirmed(_) => "confirmed".to_string(),
        },
        Judgement::Clarified { reply, .. } => match reply {
            ClarifyReply::Unanswered => NO_RESPONSE.to_string(),
            ClarifyReply::Superseded => SUPERSEDED.to_string(),
            ClarifyReply::Dismissed => "dismissed".to_string(),
            ClarifyReply::Picked { route, .. } => format!("picked:{}", route.as_str()),
        },
        Judgement::Accepted {
            course: AcceptedCourse::Direct(_),
            ..
        }
        | Judgement::Rejected { .. }
        | Judgement::SlotUnresolved { .. }
        | Judgement::Unavailable => NO_RESPONSE.to_string(),
    }
}

fn find_run_result(judgement: &Judgement) -> Option<&RunResult> {
    match judgement {
        Judgement::Accepted { course, .. } => match course {
            AcceptedCourse::Direct(result) => Some(result),
            AcceptedCourse::Confirmation { reply, .. } => match reply {
                ConfirmReply::Confirmed(result) => Some(result),
                ConfirmReply::Unanswered | ConfirmReply::Superseded | ConfirmReply::Cancelled => {
                    None
                }
            },
        },
        Judgement::Clarified { reply, .. } => match reply {
            ClarifyReply::Picked { result, .. } => result.as_ref(),
            ClarifyReply::Unanswered | ClarifyReply::Superseded | ClarifyReply::Dismissed => None,
        },
        Judgement::Rejected { .. } | Judgement::SlotUnresolved { .. } | Judgement::Unavailable => {
            None
        }
    }
}

fn format_result(result: Option<&RunResult>) -> String {
    match result {
        Some(RunResult::Executed(route)) => format!("executed:{}", route.as_str()),
        Some(RunResult::Reported(route)) => format!("reported:{}", route.as_str()),
        Some(RunResult::Failed { .. }) => "failed".to_string(),
        None => NOT_EXECUTED.to_string(),
    }
}

fn build_failure_fields(result: Option<&RunResult>) -> Option<FailureFields<'_>> {
    match result {
        Some(RunResult::Failed { route, reason }) => Some(FailureFields {
            route,
            reason: *reason,
        }),
        Some(RunResult::Executed(_) | RunResult::Reported(_)) | None => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;
    use crate::feedback::helm::day::EpochDay;
    use crate::feedback::helm::redact::redact_utterance;
    use crate::feedback::helm::turn::{RecordedMode, SessionContext, TurnPosition};

    fn ranking() -> Ranking {
        Ranking {
            candidates: vec![
                Candidate(RouteId::new("focus_camera:model"), 0.75),
                Candidate(RouteId::new("camera_direction"), 0.5),
            ],
            raw_top_score: Some(0.875),
        }
    }

    fn line_of(event: TurnEvent) -> Value {
        let record = TurnRecord::new(
            SessionContext {
                session_id: SessionId::generate(),
                origin: InputOrigin::Automated,
                bundle: "bundle".to_string(),
                exemplars_sha256: Some("c05b".to_string()),
                engine_version: "0.0.1".to_string(),
            },
            TurnPosition {
                seq: 12,
                gap_ms: Some(4200),
                day: EpochDay::from_unix_seconds(0),
            },
            TurnSettings {
                mode: RecordedMode::AllowEdit,
                confirm_all: true,
                tau_reject: 0.5,
                tau_confirm: 0.75,
            },
            event,
        );
        serde_json::to_value(&record).expect("serialize")
    }

    fn input_line(utterance: &str, judgement: Judgement) -> Value {
        line_of(TurnEvent::Input(InputTurn {
            utterance: redact_utterance(utterance, &["herosword".to_string()], 512),
            judgement,
        }))
    }

    #[test]
    fn the_envelope_carries_the_session_and_the_position() {
        let line = input_line("play", Judgement::Unavailable);

        assert_eq!(line["schema"], HELM_FEEDBACK_SCHEMA);
        assert_eq!(line["origin"], "automated");
        assert_eq!(line["seq"], 12);
        assert_eq!(line["gap_ms"], 4200);
        assert_eq!(line["day"], 19_700_101);
        assert_eq!(line["bundle"], "bundle");
        assert_eq!(line["exemplars_sha256"], "c05b");
        assert_eq!(
            line["settings"],
            json!({"mode": "allow_edit", "confirm_all": true, "tau_reject": 0.5, "tau_confirm": 0.75})
        );
        assert!(line["turn_id"].is_string());
        assert!(line["session_id"].is_string());
    }

    #[test]
    fn an_input_line_has_no_kind() {
        let line = input_line("play", Judgement::Unavailable);
        assert!(line.get("kind").is_none());
    }

    #[test]
    fn a_rejected_input_keeps_its_candidates_and_loses_the_object_name() {
        let line = input_line(
            "show me herosword head to toe",
            Judgement::Rejected { ranking: ranking() },
        );

        assert_eq!(line["utterance"], "show me <object> head to toe");
        assert!(line.get("redacted").is_none());
        assert_eq!(
            line["decision"],
            json!({
                "kind": "rejected",
                "candidates": [["focus_camera:model", 0.75], ["camera_direction", 0.5]],
                "raw_top_score": 0.875,
            })
        );
        assert_eq!(line["response"], "none");
        assert_eq!(line["result"], "not_executed");
        assert!(!line.to_string().contains("herosword"));
    }

    #[test]
    fn a_dropped_input_keeps_the_judgement_without_the_text() {
        let line = input_line(
            "open models/herosword.fbx",
            Judgement::Rejected { ranking: ranking() },
        );

        assert_eq!(line["utterance"], "");
        assert_eq!(line["redacted"], "dropped");
        assert_eq!(line["decision"]["kind"], "rejected");
        assert!(!line.to_string().contains("herosword"));
    }

    #[test]
    fn an_input_accepted_without_confirmation_reports_what_ran() {
        let line = input_line(
            "what is selected",
            Judgement::Accepted {
                ranking: ranking(),
                source: DecisionSource::Router,
                course: AcceptedCourse::Direct(RunResult::Reported(RouteId::new(
                    "describe_selection",
                ))),
            },
        );

        assert_eq!(line["decision"]["kind"], "accepted");
        assert!(line["decision"].get("confirm_reason").is_none());
        assert!(line["decision"].get("from_memory").is_none());
        assert_eq!(line["response"], "none");
        assert_eq!(line["result"], "reported:describe_selection");
    }

    #[test]
    fn a_confirmation_records_its_reason_and_each_reply() {
        let replies = [
            (ConfirmReply::Unanswered, "none", "not_executed"),
            (ConfirmReply::Superseded, "superseded", "not_executed"),
            (ConfirmReply::Cancelled, "cancelled", "not_executed"),
            (
                ConfirmReply::Confirmed(RunResult::Executed(RouteId::new("play_animation"))),
                "confirmed",
                "executed:play_animation",
            ),
        ];

        for (reply, response, result) in replies {
            let line = input_line(
                "play",
                Judgement::Accepted {
                    ranking: ranking(),
                    source: DecisionSource::ReadingMemory,
                    course: AcceptedCourse::Confirmation {
                        route: RouteId::new("camera_direction"),
                        reason: ConfirmReason::NearMiss,
                        reply,
                    },
                },
            );

            assert_eq!(line["decision"]["confirm_reason"], "near_miss");
            assert_eq!(line["decision"]["confirm_route"], "camera_direction");
            assert_eq!(line["decision"]["from_memory"], true);
            assert_eq!(line["response"], response);
            assert_eq!(line["result"], result);
            assert!(line.get("failure").is_none());
        }
    }

    #[test]
    fn a_failed_run_names_its_route_and_the_reason() {
        let failed = RunResult::Failed {
            route: RouteId::new("generate_motion"),
            reason: FailureReason::NoTarget,
        };
        let expected_failure = json!({"route": "generate_motion", "reason": "no_target"});

        let input = input_line(
            "walk",
            Judgement::Accepted {
                ranking: ranking(),
                source: DecisionSource::Router,
                course: AcceptedCourse::Direct(failed.clone()),
            },
        );
        let correction = line_of(TurnEvent::Correction {
            target_turn: TurnId::generate(),
            route: RouteId::new("generate_motion"),
            result: Some(failed),
        });

        for line in [input, correction] {
            assert_eq!(line["result"], "failed");
            assert_eq!(line["failure"], expected_failure);
        }
    }

    #[test]
    fn a_clarification_records_each_reply() {
        let picked = RouteId::new("camera_direction");
        let replies = [
            (ClarifyReply::Unanswered, "none", "not_executed"),
            (ClarifyReply::Superseded, "superseded", "not_executed"),
            (ClarifyReply::Dismissed, "dismissed", "not_executed"),
            (
                ClarifyReply::Picked {
                    route: picked.clone(),
                    result: Some(RunResult::Executed(picked.clone())),
                },
                "picked:camera_direction",
                "executed:camera_direction",
            ),
            (
                ClarifyReply::Picked {
                    route: picked,
                    result: None,
                },
                "picked:camera_direction",
                "not_executed",
            ),
        ];

        for (reply, response, result) in replies {
            let line = input_line(
                "show it",
                Judgement::Clarified {
                    ranking: ranking(),
                    reply,
                },
            );

            assert_eq!(line["decision"]["kind"], "clarified");
            assert_eq!(line["response"], response);
            assert_eq!(line["result"], result);
        }
    }

    #[test]
    fn an_unavailable_router_records_the_input_without_candidates() {
        let line = input_line("play", Judgement::Unavailable);

        assert_eq!(line["utterance"], "play");
        assert_eq!(line["decision"], json!({"kind": "unavailable"}));
    }

    #[test]
    fn a_correction_names_the_turn_it_corrects_and_the_chosen_route() {
        let target_turn = TurnId::generate();
        let line = line_of(TurnEvent::Correction {
            target_turn: target_turn.clone(),
            route: RouteId::new("focus_camera:model"),
            result: Some(RunResult::Executed(RouteId::new("focus_camera:model"))),
        });

        assert_eq!(line["kind"], "correction");
        assert_eq!(line["target_turn"], target_turn.as_str());
        assert_eq!(line["route"], "focus_camera:model");
        assert_eq!(line["result"], "executed:focus_camera:model");
        assert!(line.get("utterance").is_none());
    }

    #[test]
    fn a_forgotten_reading_names_only_its_turn() {
        let target_turn = TurnId::generate();
        let line = line_of(TurnEvent::ForgetReading {
            target_turn: target_turn.clone(),
        });

        assert_eq!(line["kind"], "forget_reading");
        assert_eq!(line["target_turn"], target_turn.as_str());
        assert!(line.get("result").is_none());
    }
}
