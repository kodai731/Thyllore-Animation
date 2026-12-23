//! Starts, wakes and stops the thread that sends the feedback queue.

use thyllore_ml_core::feedback::helm::{
    refresh_stored_submitter, EpochDay, HeldRequests, SubmitterId,
};

use crate::ecs::resource::{HelmFeedbackRecorder, HelmFeedbackTransport, SendDestination};
use crate::ml::{HelmFeedbackSenderHandle, HelmFeedbackSenderStart};

/// Does nothing without consent, without a destination, or while the sender already runs.
pub fn start_feedback_sender(
    recorder: &mut HelmFeedbackRecorder,
    transport: &mut HelmFeedbackTransport,
    today: EpochDay,
) {
    if transport.sender.is_some() {
        return;
    }
    let SendDestination::Ready(endpoint) = &transport.destination else {
        return;
    };
    let Some(submitter) = refresh_submitter(recorder, today) else {
        return;
    };

    let spawned = HelmFeedbackSenderHandle::spawn(HelmFeedbackSenderStart {
        endpoint: endpoint.clone(),
        queue_path: recorder.paths.queue.clone(),
        limits: recorder.limits,
        submitter,
    });
    match spawned {
        Ok(sender) => transport.sender = Some(sender),
        Err(e) => log_warn!("helm feedback: sender thread not started: {}", e),
    }
}

/// Ends the sender before the queue is removed, so nothing leaves after a withdrawal.
pub fn stop_feedback_sender(transport: &mut HelmFeedbackTransport) {
    if let Some(sender) = transport.sender.take() {
        sender.stop_without_sending();
    }
}

/// A queue edit made while the hold lives cannot meet a request that already read the queue.
pub fn hold_feedback_requests(transport: &HelmFeedbackTransport) -> Option<HeldRequests<'_>> {
    transport
        .sender
        .as_ref()
        .map(HelmFeedbackSenderHandle::hold_requests)
}

pub fn notify_feedback_sender(
    recorder: &mut HelmFeedbackRecorder,
    transport: &HelmFeedbackTransport,
    today: EpochDay,
) {
    let Some(sender) = &transport.sender else {
        return;
    };
    if let Some(submitter) = refresh_submitter(recorder, today) {
        sender.notify_turn_queued(submitter);
    }
}

fn refresh_submitter(recorder: &mut HelmFeedbackRecorder, today: EpochDay) -> Option<SubmitterId> {
    let refreshed = refresh_stored_submitter(
        &mut recorder.consent,
        &recorder.paths.consent,
        today,
        &recorder.limits,
    );
    refreshed.unwrap_or_else(|e| {
        log_warn!(
            "helm feedback: submitter not stored, nothing is sent: {:#}",
            e
        );
        None
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use thyllore_ml_core::feedback::helm::{
        read_queued_turns, HelmConsent, HelmFeedbackLimits, TurnEndpoint,
    };

    use super::*;
    use crate::ecs::resource::HelmFeedbackPaths;

    const UNREACHABLE_WORKER: &str = "http://127.0.0.1:1";

    fn today() -> EpochDay {
        EpochDay::from_unix_seconds(0)
    }

    fn recorder_in(config_dir: &Path, consent: HelmConsent) -> HelmFeedbackRecorder {
        HelmFeedbackRecorder::new(
            consent,
            HelmFeedbackLimits::default(),
            HelmFeedbackPaths {
                consent: config_dir.join("consent.json"),
                queue: config_dir.join("queue.jsonl"),
            },
            "bundle".to_string(),
        )
    }

    fn granted() -> HelmConsent {
        let mut consent = HelmConsent::default();
        consent.grant();
        consent
    }

    fn ready_transport() -> HelmFeedbackTransport {
        HelmFeedbackTransport::new(SendDestination::Ready(TurnEndpoint::new(
            UNREACHABLE_WORKER,
            "key",
        )))
    }

    #[test]
    fn no_sender_starts_without_consent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut declined = HelmConsent::default();
        declined.decline();

        for consent in [HelmConsent::default(), declined] {
            let mut recorder = recorder_in(dir.path(), consent);
            let mut transport = ready_transport();

            start_feedback_sender(&mut recorder, &mut transport, today());

            assert!(transport.sender.is_none());
        }
    }

    #[test]
    fn no_sender_starts_without_a_destination_or_when_stopped_at_startup() {
        let dir = tempfile::tempdir().expect("tempdir");

        for destination in [SendDestination::Missing, SendDestination::StoppedAtStartup] {
            let mut recorder = recorder_in(dir.path(), granted());
            let mut transport = HelmFeedbackTransport::new(destination);

            start_feedback_sender(&mut recorder, &mut transport, today());

            assert!(transport.sender.is_none());
        }
    }

    #[test]
    fn consent_and_a_destination_start_one_sender() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut recorder = recorder_in(dir.path(), granted());
        let mut transport = ready_transport();

        start_feedback_sender(&mut recorder, &mut transport, today());
        start_feedback_sender(&mut recorder, &mut transport, today());

        assert!(transport.sender.is_some());
        assert!(recorder.paths.consent.exists());
    }

    #[test]
    fn a_stopped_sender_leaves_the_queue_as_it_is() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut recorder = recorder_in(dir.path(), granted());
        let mut transport = ready_transport();
        let queued_line = r#"{"turn_id":"a","utterance":"play"}"#;
        std::fs::write(&recorder.paths.queue, format!("{queued_line}\n")).expect("write");

        start_feedback_sender(&mut recorder, &mut transport, today());
        stop_feedback_sender(&mut transport);

        assert!(transport.sender.is_none());
        assert_eq!(
            read_queued_turns(&recorder.paths.queue)
                .expect("read")
                .len(),
            1
        );
    }
}
