//! What the helm phase reports about each step of a command bar exchange.

use super::route::{HelmMode, Route};
use crate::helm::systems::resolution::ConfirmReason;
use crate::helm::systems::router::RouterThresholds;

/// What an accepted operation lacked when it could not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunFailure {
    NoTarget,
    ObjectNotFound,
    ObjectNameAmbiguous,
    NoMatchingClip,
    ResourceUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunOutcome {
    Executed,
    Reported,
    Failed(RunFailure),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallRun {
    pub tool_name: &'static str,
    pub argument_summary: Option<String>,
    pub outcome: RunOutcome,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcceptedFollowup {
    Ran(CallRun),
    AwaitingConfirmation {
        tool_name: &'static str,
        reason: ConfirmReason,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadingSource {
    Router,
    Memory,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Accepted {
        route: Route,
        source: ReadingSource,
        followup: AcceptedFollowup,
    },
    Clarified,
    Rejected,
    SlotUnresolved,
    Unavailable,
}

/// The settings an input was judged under.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JudgingConditions {
    pub mode: HelmMode,
    pub confirm_all: bool,
    pub thresholds: RouterThresholds,
}

#[derive(Clone, Debug, PartialEq)]
pub struct JudgedInput {
    pub normalized_utterance: String,
    pub conditions: JudgingConditions,
    pub ranked: Vec<(Route, f32)>,
    pub raw_top_score: Option<f32>,
    pub verdict: Verdict,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfirmAnswer {
    Cancelled { tool_name: &'static str },
    Confirmed(CallRun),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickFollowup {
    Accepted(AcceptedFollowup),
    SlotUnresolved,
}

/// The operation the user named in place of what the latest input led to.
#[derive(Clone, Debug, PartialEq)]
pub struct CorrectedOperation {
    pub route: Route,
    pub followup: PickFollowup,
    pub conditions: JudgingConditions,
}

#[derive(Clone, Debug, PartialEq)]
pub enum HelmFact {
    InputJudged(JudgedInput),
    ConfirmAnswered(ConfirmAnswer),
    CandidatePicked {
        route: Route,
        followup: PickFollowup,
    },
    OperationCorrected(CorrectedOperation),
    ReadingForgotten {
        conditions: JudgingConditions,
    },
}
