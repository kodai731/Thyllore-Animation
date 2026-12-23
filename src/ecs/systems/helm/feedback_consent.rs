//! The answers to the helm feedback request and the edits of the unsent queue.

use thyllore_ml_core::feedback::helm::{
    clear_queue, follow_stored_consent, grant_consent, remove_queued_turns, withdraw_consent,
    ConsentState, SessionId, TurnId,
};

use crate::ecs::resource::HelmFeedbackRecorder;

/// The inputs made before the answer stay unrecorded.
pub fn grant_feedback_consent(recorder: &mut HelmFeedbackRecorder) -> anyhow::Result<()> {
    grant_consent(&mut recorder.consent, &recorder.paths.consent)?;

    recorder.unrecorded_sample = None;
    recorder.withdrawal_failure = None;
    Ok(())
}

/// A withdrawal that left a stored grant behind is kept for the settings window.
pub fn withdraw_feedback_consent(recorder: &mut HelmFeedbackRecorder) -> anyhow::Result<()> {
    recorder.open_turn = None;
    start_new_feedback_session(recorder);

    let withdrawn = withdraw_consent(
        &mut recorder.consent,
        &recorder.paths.consent,
        &recorder.paths.queue,
    );
    recorder.withdrawal_failure = withdrawn.as_ref().err().map(|e| format!("{e:#}"));
    withdrawn
}

/// Nothing recorded from here on can be joined with what was recorded before: the turns of a
/// submitter that was replaced or withdrawn share no session, sequence or target with the next.
pub fn start_new_feedback_session(recorder: &mut HelmFeedbackRecorder) {
    recorder.session_id = SessionId::generate();
    recorder.next_seq = 0;
    recorder.last_turn_at = None;
    recorder.last_input_turn = None;
}

/// Another engine working from the same files may have withdrawn the consent this one holds.
pub fn follow_stored_feedback_consent(recorder: &mut HelmFeedbackRecorder) {
    let held_before = recorder.consent.clone();
    follow_stored_consent(&mut recorder.consent, &recorder.paths.consent);
    if recorder.consent == held_before {
        return;
    }

    start_new_feedback_session(recorder);
    if recorder.consent.state() != ConsentState::Granted {
        recorder.open_turn = None;
    }
}

pub fn remove_queued_feedback_turn(
    recorder: &HelmFeedbackRecorder,
    turn_id: TurnId,
) -> anyhow::Result<()> {
    remove_queued_turns(&recorder.paths.queue, &[turn_id])
}

pub fn clear_feedback_queue(recorder: &HelmFeedbackRecorder) -> anyhow::Result<()> {
    clear_queue(&recorder.paths.queue)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Instant;

    use thyllore_ml_core::feedback::helm::{
        load_consent, read_queued_turns, ConsentState, EpochDay, HelmConsent, HelmFeedbackLimits,
        InputOrigin,
    };

    use super::*;
    use crate::ecs::resource::{HelmFeedbackPaths, HelmState};
    use crate::ecs::systems::helm::turn_recording::{record_fact, RecordingScene};
    use crate::helm::components::turn_fact::{HelmFact, JudgedInput, Verdict};

    fn recorder_in(config_dir: &Path) -> HelmFeedbackRecorder {
        HelmFeedbackRecorder::new(
            HelmConsent::default(),
            HelmFeedbackLimits::default(),
            HelmFeedbackPaths {
                consent: config_dir.join("consent.json"),
                queue: config_dir.join("queue.jsonl"),
            },
            "bundle".to_string(),
        )
    }

    fn record_input(recorder: &mut HelmFeedbackRecorder, utterance: &str, verdict: Verdict) {
        let scene = RecordingScene {
            private_object_names: Vec::new(),
            origin: InputOrigin::Interactive,
            exemplars_sha256: None,
            now: Instant::now(),
            today: EpochDay::from_unix_seconds(0),
        };
        let judged = HelmFact::InputJudged(JudgedInput {
            normalized_utterance: utterance.to_string(),
            conditions: HelmState::default().judging_conditions(),
            ranked: Vec::new(),
            raw_top_score: None,
            verdict,
        });
        record_fact(recorder, judged, &scene);
    }

    fn queued_utterances(recorder: &HelmFeedbackRecorder) -> Vec<String> {
        read_queued_turns(&recorder.paths.queue)
            .expect("read")
            .into_iter()
            .filter_map(|queued| queued.utterance)
            .collect()
    }

    #[test]
    fn granting_is_stored_and_only_later_inputs_are_recorded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut recorder = recorder_in(dir.path());
        record_input(&mut recorder, "before", Verdict::Rejected);

        grant_feedback_consent(&mut recorder).expect("grant");
        record_input(&mut recorder, "after", Verdict::Rejected);

        assert_eq!(
            load_consent(&recorder.paths.consent).expect("load").state(),
            ConsentState::Granted
        );
        assert!(recorder.unrecorded_sample.is_none());
        assert_eq!(queued_utterances(&recorder), ["after"]);
    }

    #[test]
    fn declining_the_first_request_is_stored_and_records_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut recorder = recorder_in(dir.path());

        withdraw_feedback_consent(&mut recorder).expect("decline");
        record_input(&mut recorder, "after", Verdict::Rejected);

        assert_eq!(
            load_consent(&recorder.paths.consent).expect("load").state(),
            ConsentState::Declined
        );
        assert!(!recorder.paths.queue.exists());
    }

    #[test]
    fn withdrawing_removes_the_queue_and_the_turn_still_open() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut recorder = recorder_in(dir.path());
        grant_feedback_consent(&mut recorder).expect("grant");
        record_input(&mut recorder, "settled", Verdict::Rejected);
        record_input(&mut recorder, "awaiting a pick", Verdict::Clarified);

        withdraw_feedback_consent(&mut recorder).expect("withdraw");
        let queue_path = recorder.paths.queue.clone();
        drop(recorder);

        assert!(!queue_path.exists());
    }

    #[test]
    fn granting_again_after_a_withdrawal_shares_nothing_with_the_earlier_session() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut recorder = recorder_in(dir.path());
        grant_feedback_consent(&mut recorder).expect("grant");
        record_input(&mut recorder, "before", Verdict::Rejected);
        let session_before = recorder.session_id.clone();

        withdraw_feedback_consent(&mut recorder).expect("withdraw");
        grant_feedback_consent(&mut recorder).expect("grant");

        assert_ne!(recorder.session_id, session_before);
        assert_eq!(recorder.next_seq, 0);
        assert!(recorder.last_turn_at.is_none());
        assert!(recorder.last_input_turn.is_none());
    }

    #[test]
    fn one_queued_turn_is_removed_and_the_rest_stay() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut recorder = recorder_in(dir.path());
        grant_feedback_consent(&mut recorder).expect("grant");
        record_input(&mut recorder, "kept", Verdict::Rejected);
        record_input(&mut recorder, "removed", Verdict::Rejected);
        let removed = recorder.last_input_turn.clone().expect("turn id");

        remove_queued_feedback_turn(&recorder, removed).expect("remove");

        assert_eq!(queued_utterances(&recorder), ["kept"]);
    }

    #[test]
    fn clearing_the_queue_keeps_the_consent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut recorder = recorder_in(dir.path());
        grant_feedback_consent(&mut recorder).expect("grant");
        record_input(&mut recorder, "queued", Verdict::Rejected);

        clear_feedback_queue(&recorder).expect("clear");

        assert!(queued_utterances(&recorder).is_empty());
        assert_eq!(recorder.consent.state(), ConsentState::Granted);
    }
}
