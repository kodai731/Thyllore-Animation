//! Starts, wakes and stops the thread that sends the feedback queue.

use thyllore_ml_core::feedback::helm::{refresh_stored_submitter, EpochDay, SubmitterId};

use crate::ecs::resource::{HelmFeedbackRecorder, HelmFeedbackTransport, SendDestination};
use crate::ecs::systems::helm::feedback_consent::start_new_feedback_session;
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
        consent_path: recorder.paths.consent.clone(),
        limits: recorder.limits,
        submitter,
    });
    match spawned {
        Ok(sender) => transport.sender = Some(sender),
        Err(e) => log_warn!("helm feedback: sender thread not started: {}", e),
    }
}

/// No request starts after this; the one already on its way ends by itself.
pub fn stop_feedback_sender(transport: &mut HelmFeedbackTransport) {
    if let Some(sender) = transport.sender.take() {
        sender.stop_without_sending();
    }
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

/// A replaced submitter starts a new session, so its turns cannot be joined with the earlier ones.
fn refresh_submitter(recorder: &mut HelmFeedbackRecorder, today: EpochDay) -> Option<SubmitterId> {
    let held_before = recorder.consent.clone();
    let refreshed = refresh_stored_submitter(
        &mut recorder.consent,
        &recorder.paths.consent,
        today,
        &recorder.limits,
    );
    if recorder.consent != held_before {
        start_new_feedback_session(recorder);
    }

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
        read_queued_turns, save_consent, HelmConsent, HelmFeedbackLimits, TurnEndpoint,
    };

    use super::*;
    use crate::ecs::resource::HelmFeedbackPaths;

    const UNREACHABLE_WORKER: &str = "http://127.0.0.1:1";

    fn today() -> EpochDay {
        EpochDay::from_unix_seconds(0)
    }

    fn recorder_in(config_dir: &Path, consent: HelmConsent) -> HelmFeedbackRecorder {
        save_consent(&config_dir.join("consent.json"), &consent).expect("save");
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
    fn a_replaced_submitter_starts_a_new_session() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut recorder = recorder_in(dir.path(), granted());
        let first_submitter = refresh_submitter(&mut recorder, today());
        let first_session = recorder.session_id.clone();
        recorder.next_seq = 7;

        let same_day = refresh_submitter(&mut recorder, today());
        let session_of_the_same_submitter = recorder.session_id.clone();
        let rotation_days = recorder.limits.submitter_rotation_days;
        let after_rotation = EpochDay::from_unix_seconds(rotation_days * 24 * 60 * 60);
        let replaced = refresh_submitter(&mut recorder, after_rotation);

        assert_eq!(same_day, first_submitter);
        assert_eq!(session_of_the_same_submitter, first_session);
        assert_ne!(replaced, first_submitter);
        assert_ne!(recorder.session_id, first_session);
        assert_eq!(recorder.next_seq, 0);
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
