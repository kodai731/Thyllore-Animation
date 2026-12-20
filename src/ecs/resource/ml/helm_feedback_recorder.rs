use std::path::{Path, PathBuf};
use std::time::Instant;

use thyllore_ml_core::feedback::helm::{
    load_consent, load_limits, HelmConsent, HelmFeedbackLimits, InputTurn, RouteId, SessionContext,
    SessionId, TurnId, TurnPosition, TurnSettings,
};

pub const HELM_CONSENT_PATH: &str = ".config/helm_feedback_consent.json";
pub const HELM_LIMITS_PATH: &str = ".config/helm_feedback_limits.json";
pub const HELM_QUEUE_PATH: &str = ".config/helm_feedback_queue.jsonl";

/// An input whose confirmation or candidate pick is still to come.
pub struct OpenTurn {
    pub session: SessionContext,
    pub position: TurnPosition,
    pub settings: TurnSettings,
    pub input: InputTurn,
    pub route_awaiting_confirmation: Option<RouteId>,
}

/// The command bar turns of this run on their way to the feedback queue.
pub struct HelmFeedbackRecorder {
    pub consent: HelmConsent,
    pub limits: HelmFeedbackLimits,
    pub queue_path: PathBuf,
    pub bundle: String,
    pub session_id: SessionId,
    pub next_seq: u32,
    pub last_turn_at: Option<Instant>,
    pub open_turn: Option<OpenTurn>,
    pub last_input_turn: Option<TurnId>,
}

impl HelmFeedbackRecorder {
    pub fn new(
        consent: HelmConsent,
        limits: HelmFeedbackLimits,
        queue_path: PathBuf,
        bundle: String,
    ) -> Self {
        Self {
            consent,
            limits,
            queue_path,
            bundle,
            session_id: SessionId::generate(),
            next_seq: 0,
            last_turn_at: None,
            open_turn: None,
            last_input_turn: None,
        }
    }
}

/// An unreadable consent reads as not asked, so nothing is recorded.
pub fn load_helm_feedback_recorder() -> HelmFeedbackRecorder {
    let consent = load_consent(Path::new(HELM_CONSENT_PATH)).unwrap_or_else(|e| {
        log_warn!(
            "helm feedback: consent not read, recording stays off: {:#}",
            e
        );
        HelmConsent::default()
    });
    let limits = load_limits(Path::new(HELM_LIMITS_PATH)).unwrap_or_else(|e| {
        log_warn!(
            "helm feedback: limits not read, using the defaults: {:#}",
            e
        );
        HelmFeedbackLimits::default()
    });

    HelmFeedbackRecorder::new(
        consent,
        limits,
        PathBuf::from(HELM_QUEUE_PATH),
        super::resolve_router_bundle_name().to_string(),
    )
}
