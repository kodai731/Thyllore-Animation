//! The developer's local log of helm facts, `log/helm_interactions.jsonl`.

use std::io::Write;
use std::path::Path;

use serde_json::{json, Value};

use crate::helm::components::route::Route;
use crate::helm::components::turn_fact::{
    AcceptedFollowup, CallRun, ConfirmAnswer, HelmFact, JudgedInput, PickFollowup, ReadingSource,
    RunOutcome, Verdict,
};

const INTERACTION_LOG_PATH: &str = "log/helm_interactions.jsonl";

pub(super) fn append_interaction_entry(entry: &Value) -> std::io::Result<()> {
    let log_path = Path::new(INTERACTION_LOG_PATH);
    if let Some(log_dir) = log_path.parent() {
        std::fs::create_dir_all(log_dir)?;
    }

    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(log_path)?;
    file.write_all(format!("{entry}\n").as_bytes())
}

pub(super) fn build_interaction_entry(fact: &HelmFact, unix_seconds: u64) -> Value {
    let mut entry = match fact {
        HelmFact::InputJudged(judged) => build_judged_entry(judged),
        HelmFact::ConfirmAnswered(ConfirmAnswer::Cancelled { tool_name }) => {
            json!({"decision": "confirm_cancelled", "tool": tool_name})
        }
        HelmFact::ConfirmAnswered(ConfirmAnswer::Confirmed(run)) => merge_entries(
            json!({"decision": "confirm_executed"}),
            build_run_fields(run),
        ),
        HelmFact::CandidatePicked { route, followup } => merge_entries(
            json!({"decision": "candidate_picked", "route": route.id()}),
            build_pick_followup_fields(followup),
        ),
        HelmFact::OperationCorrected(corrected) => merge_entries(
            json!({"decision": "operation_corrected", "route": corrected.route.id()}),
            build_pick_followup_fields(&corrected.followup),
        ),
        HelmFact::ReadingForgotten { .. } => json!({"decision": "reading_forgotten"}),
    };

    entry["ts"] = json!(unix_seconds);
    entry
}

fn build_judged_entry(judged: &JudgedInput) -> Value {
    let judged_fields = json!({
        "utterance": judged.normalized_utterance,
        "candidates": build_candidate_list(&judged.ranked),
        "raw_top_score": judged.raw_top_score,
    });

    let verdict_fields = match &judged.verdict {
        Verdict::Accepted {
            route,
            source,
            followup,
        } => merge_entries(
            json!({
                "decision": "accepted",
                "route": route.id(),
                "from_memory": *source == ReadingSource::Memory,
            }),
            build_followup_fields(followup),
        ),
        Verdict::Clarified => json!({"decision": "clarified"}),
        Verdict::Rejected => json!({"decision": "rejected"}),
        Verdict::SlotUnresolved => json!({"decision": "slot_unresolved"}),
        Verdict::Unavailable => json!({"decision": "unavailable"}),
    };
    merge_entries(judged_fields, verdict_fields)
}

fn build_candidate_list(ranked: &[(Route, f32)]) -> Value {
    ranked
        .iter()
        .map(|(route, score)| json!([route.id(), score]))
        .collect()
}

fn build_pick_followup_fields(followup: &PickFollowup) -> Value {
    match followup {
        PickFollowup::Accepted(followup) => build_followup_fields(followup),
        PickFollowup::SlotUnresolved => json!({"followup": "slot_unresolved"}),
    }
}

fn build_followup_fields(followup: &AcceptedFollowup) -> Value {
    match followup {
        AcceptedFollowup::Ran(run) => build_run_fields(run),
        AcceptedFollowup::AwaitingConfirmation { tool_name, reason } => json!({
            "followup": "await_confirm",
            "tool": tool_name,
            "reason": format!("{reason:?}"),
        }),
    }
}

fn build_run_fields(run: &CallRun) -> Value {
    let outcome = match run.outcome {
        RunOutcome::Executed => "executed",
        RunOutcome::Reported => "reported",
        RunOutcome::Failed(_) => "failed",
    };
    json!({"tool": run.tool_name, "args": run.argument_summary, "outcome": outcome})
}

fn merge_entries(mut base: Value, extension: Value) -> Value {
    if let (Value::Object(base_fields), Value::Object(extension_fields)) = (&mut base, extension) {
        base_fields.extend(extension_fields);
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helm::components::route::HelmMode;
    use crate::helm::components::turn_fact::JudgingConditions;
    use crate::helm::systems::resolution::ConfirmReason;
    use crate::helm::systems::router::RouterThresholds;

    fn conditions() -> JudgingConditions {
        JudgingConditions {
            mode: HelmMode::ReadOnly,
            confirm_all: true,
            thresholds: RouterThresholds {
                tau_reject: 0.5,
                delta: 0.0,
                tau_confirm: 0.75,
                tau_raw: 0.0,
                tau_raw_nearmiss: 0.0,
            },
        }
    }

    #[test]
    fn a_judged_input_lists_its_candidates_and_what_followed() {
        let fact = HelmFact::InputJudged(JudgedInput {
            normalized_utterance: "play".to_string(),
            conditions: conditions(),
            ranked: vec![(Route::PlayAnimation, 0.75)],
            raw_top_score: Some(0.5),
            verdict: Verdict::Accepted {
                route: Route::PlayAnimation,
                source: ReadingSource::Router,
                followup: AcceptedFollowup::AwaitingConfirmation {
                    tool_name: "play_animation",
                    reason: ConfirmReason::Mutating,
                },
            },
        });

        let entry = build_interaction_entry(&fact, 42);

        assert_eq!(entry["ts"], 42);
        assert_eq!(entry["utterance"], "play");
        assert_eq!(entry["decision"], "accepted");
        assert_eq!(entry["route"], "play_animation");
        assert_eq!(entry["candidates"], json!([["play_animation", 0.75]]));
        assert_eq!(entry["followup"], "await_confirm");
        assert_eq!(entry["reason"], "Mutating");
    }

    #[test]
    fn a_confirmed_call_names_its_tool_and_outcome() {
        let fact = HelmFact::ConfirmAnswered(ConfirmAnswer::Confirmed(CallRun {
            tool_name: "play_animation",
            argument_summary: None,
            outcome: RunOutcome::Executed,
        }));

        let entry = build_interaction_entry(&fact, 0);

        assert_eq!(entry["decision"], "confirm_executed");
        assert_eq!(entry["tool"], "play_animation");
        assert_eq!(entry["outcome"], "executed");
    }
}
