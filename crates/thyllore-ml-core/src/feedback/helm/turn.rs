use serde::Serialize;

use super::day::EpochDay;
use super::id::{SessionId, TurnId};
use super::redact::RecordedUtterance;

pub const HELM_FEEDBACK_SCHEMA: &str = "helm_feedback/v1";

/// A route in the notation of the training repository's `exemplars.jsonl`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct RouteId(String);

impl RouteId {
    pub fn new(route_id: impl Into<String>) -> Self {
        Self(route_id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Candidate(pub RouteId, pub f32);

/// The routes the router ranked for an input, best first.
#[derive(Clone, Debug, PartialEq)]
pub struct Ranking {
    pub candidates: Vec<Candidate>,
    pub raw_top_score: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmReason {
    ConfirmAll,
    NearMiss,
    LowConfidence,
    Mutating,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecisionSource {
    Router,
    ReadingMemory,
}

/// Why an accepted operation did not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureReason {
    NoTarget,
    ObjectNotFound,
    ObjectAmbiguous,
    NoMatchingClip,
    ResourceUnavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunResult {
    Executed(RouteId),
    Reported(RouteId),
    Failed {
        route: RouteId,
        reason: FailureReason,
    },
}

/// `Superseded` is a question the user left for another input; `Unanswered` one the run ended on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmReply {
    Unanswered,
    Superseded,
    Cancelled,
    Confirmed(RunResult),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcceptedCourse {
    Direct(RunResult),
    Confirmation {
        route: RouteId,
        reason: ConfirmReason,
        reply: ConfirmReply,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClarifyReply {
    Unanswered,
    Superseded,
    Dismissed,
    Picked {
        route: RouteId,
        result: Option<RunResult>,
    },
}

/// How an input was judged together with what followed, so that only the judgements that
/// can run carry a result.
#[derive(Clone, Debug, PartialEq)]
pub enum Judgement {
    Accepted {
        ranking: Ranking,
        source: DecisionSource,
        course: AcceptedCourse,
    },
    Clarified {
        ranking: Ranking,
        reply: ClarifyReply,
    },
    Rejected {
        ranking: Ranking,
    },
    SlotUnresolved {
        ranking: Ranking,
    },
    Unavailable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InputTurn {
    pub utterance: RecordedUtterance,
    pub judgement: Judgement,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TurnEvent {
    Input(InputTurn),
    Correction {
        target_turn: TurnId,
        route: RouteId,
        result: Option<RunResult>,
    },
    ForgetReading {
        target_turn: TurnId,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordedMode {
    ReadOnly,
    AllowEdit,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct TurnSettings {
    pub mode: RecordedMode,
    pub confirm_all: bool,
    pub tau_reject: f32,
    pub tau_confirm: f32,
}

/// Who typed the inputs of a run: a person at the editor, or a script driving the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InputOrigin {
    Interactive,
    Automated,
}

/// What every turn of one engine run shares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionContext {
    pub session_id: SessionId,
    pub origin: InputOrigin,
    pub bundle: String,
    pub exemplars_sha256: Option<String>,
    pub engine_version: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnPosition {
    pub seq: u32,
    pub gap_ms: Option<u64>,
    pub day: EpochDay,
}

/// One line of the queue.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnRecord {
    turn_id: TurnId,
    session: SessionContext,
    position: TurnPosition,
    settings: TurnSettings,
    event: TurnEvent,
}

impl TurnRecord {
    pub fn new(
        session: SessionContext,
        position: TurnPosition,
        settings: TurnSettings,
        event: TurnEvent,
    ) -> Self {
        Self {
            turn_id: TurnId::generate(),
            session,
            position,
            settings,
            event,
        }
    }

    /// For a turn that was named before it was complete.
    pub fn with_turn_id(mut self, turn_id: TurnId) -> Self {
        self.turn_id = turn_id;
        self
    }

    pub fn turn_id(&self) -> &TurnId {
        &self.turn_id
    }

    pub fn session(&self) -> &SessionContext {
        &self.session
    }

    pub fn position(&self) -> TurnPosition {
        self.position
    }

    pub fn settings(&self) -> &TurnSettings {
        &self.settings
    }

    pub fn event(&self) -> &TurnEvent {
        &self.event
    }
}
