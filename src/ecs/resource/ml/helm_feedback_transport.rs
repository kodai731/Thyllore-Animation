use thyllore_ml_core::feedback::helm::TurnEndpoint;

use crate::ml::HelmFeedbackSenderHandle;

/// Where this run may send the helm turns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendDestination {
    Missing,
    StoppedAtStartup,
    Ready(TurnEndpoint),
}

/// The way from the feedback queue to the ingest worker; the sender exists only with consent.
#[derive(thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct HelmFeedbackTransport {
    pub destination: SendDestination,
    pub sender: Option<HelmFeedbackSenderHandle>,
}

impl HelmFeedbackTransport {
    pub fn new(destination: SendDestination) -> Self {
        Self {
            destination,
            sender: None,
        }
    }
}
