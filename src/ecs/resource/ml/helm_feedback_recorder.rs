use std::path::{Path, PathBuf};
use std::time::Instant;

use thyllore_ml_core::feedback::helm::{
    load_consent, load_limits, HelmConsent, HelmFeedbackLimits, RouteId, SessionContext, SessionId,
    TurnEvent, TurnId, TurnPosition, TurnSettings,
};

pub const HELM_CONSENT_PATH: &str = ".config/helm_feedback_consent.json";
pub const HELM_LIMITS_PATH: &str = ".config/helm_feedback_limits.json";
pub const HELM_QUEUE_PATH: &str = ".config/helm_feedback_queue.jsonl";

/// An input or a correction whose confirmation or candidate pick is still to come.
pub struct OpenTurn {
    pub turn_id: TurnId,
    pub session: SessionContext,
    pub position: TurnPosition,
    pub settings: TurnSettings,
    pub event: TurnEvent,
    pub route_awaiting_confirmation: Option<RouteId>,
}

pub struct HelmFeedbackPaths {
    pub consent: PathBuf,
    pub queue: PathBuf,
}

/// The command bar turns of this run on their way to the feedback queue.
#[derive(thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct HelmFeedbackRecorder {
    pub consent: HelmConsent,
    pub limits: HelmFeedbackLimits,
    pub paths: HelmFeedbackPaths,
    pub bundle: String,
    pub session_id: SessionId,
    pub next_seq: u32,
    pub last_turn_at: Option<Instant>,
    pub open_turn: Option<OpenTurn>,
    pub last_input_turn: Option<TurnId>,
    /// The line the latest input would be queued as, kept in memory until consent is granted.
    pub unrecorded_sample: Option<String>,
    /// Why the latest withdrawal left a stored grant behind.
    pub withdrawal_failure: Option<String>,
}

impl HelmFeedbackRecorder {
    pub fn new(
        consent: HelmConsent,
        limits: HelmFeedbackLimits,
        paths: HelmFeedbackPaths,
        bundle: String,
    ) -> Self {
        Self {
            consent,
            limits,
            paths,
            bundle,
            session_id: SessionId::generate(),
            next_seq: 0,
            last_turn_at: None,
            open_turn: None,
            last_input_turn: None,
            unrecorded_sample: None,
            withdrawal_failure: None,
        }
    }
}

/// An unreadable consent reads as not asked, so nothing is recorded.
pub fn load_helm_feedback_recorder() -> HelmFeedbackRecorder {
    let paths = HelmFeedbackPaths {
        consent: PathBuf::from(HELM_CONSENT_PATH),
        queue: PathBuf::from(HELM_QUEUE_PATH),
    };
    let consent = load_consent(&paths.consent).unwrap_or_else(|e| {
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
        paths,
        super::resolve_router_bundle_name().to_string(),
    )
}
