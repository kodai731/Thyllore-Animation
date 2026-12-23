use std::path::Path;

use anyhow::Context;

use super::consent::{load_consent, save_consent, ConsentState, HelmConsent};
use super::day::EpochDay;
use super::id::SubmitterId;
use super::limits::HelmFeedbackLimits;
use super::queue::{append_queued_turn, clear_queue};
use super::turn::TurnRecord;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordOutcome {
    Queued,
    SkippedWithoutConsent,
}

/// The only way a turn reaches the disk; without consent nothing is created.
pub fn record_turn(
    consent: &HelmConsent,
    queue_path: &Path,
    record: &TurnRecord,
    limits: &HelmFeedbackLimits,
) -> anyhow::Result<RecordOutcome> {
    match consent.state() {
        ConsentState::NotAsked | ConsentState::Declined => Ok(RecordOutcome::SkippedWithoutConsent),
        ConsentState::Granted => {
            append_queued_turn(queue_path, record, limits.queue_turn_limit)?;
            Ok(RecordOutcome::Queued)
        }
    }
}

/// Grants, and keeps the previous answer when the new one cannot be stored.
pub fn grant_consent(consent: &mut HelmConsent, consent_path: &Path) -> anyhow::Result<()> {
    let mut granted = consent.clone();
    granted.grant();
    save_consent(consent_path, &granted)?;

    *consent = granted;
    Ok(())
}

/// Takes over the stored answer while this engine holds a grant: another engine working from
/// the same file may have withdrawn it or replaced the submitter. An unreadable answer reads
/// as not asked.
pub fn follow_stored_consent(consent: &mut HelmConsent, consent_path: &Path) {
    if consent.state() != ConsentState::Granted {
        return;
    }
    *consent = load_consent(consent_path).unwrap_or_default();
}

pub fn is_consent_stored_as_granted(consent_path: &Path) -> bool {
    load_consent(consent_path).is_ok_and(|stored| stored.state() == ConsentState::Granted)
}

/// The submitter a batch sent today carries; a new id is stored before it is used.
/// `None` without consent, in this engine or in the stored answer.
pub fn refresh_stored_submitter(
    consent: &mut HelmConsent,
    consent_path: &Path,
    today: EpochDay,
    limits: &HelmFeedbackLimits,
) -> anyhow::Result<Option<SubmitterId>> {
    follow_stored_consent(consent, consent_path);

    let mut refreshed = consent.clone();
    let submitter = refreshed
        .refresh_submitter(today, limits.submitter_rotation_days)
        .cloned();
    if refreshed == *consent {
        return Ok(submitter);
    }

    save_consent(consent_path, &refreshed)?;
    *consent = refreshed;
    Ok(submitter)
}

/// Declines, and removes every turn that was not sent yet even when the answer cannot be stored.
/// An answer that cannot be stored is removed instead, so that the next start asks again.
pub fn withdraw_consent(
    consent: &mut HelmConsent,
    consent_path: &Path,
    queue_path: &Path,
) -> anyhow::Result<()> {
    let queue_cleared = clear_queue(queue_path);

    consent.decline();
    if let Err(save_error) = save_consent(consent_path, consent) {
        remove_stored_consent(consent_path).context(save_error)?;
    }
    queue_cleared
}

fn remove_stored_consent(consent_path: &Path) -> anyhow::Result<()> {
    if !consent_path.exists() {
        return Ok(());
    }
    std::fs::remove_file(consent_path)
        .with_context(|| format!("the stored grant at {} stays", consent_path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feedback::helm::consent::load_consent;
    use crate::feedback::helm::day::EpochDay;
    use crate::feedback::helm::id::SessionId;
    use crate::feedback::helm::queue::read_queued_turns;
    use crate::feedback::helm::redact::redact_utterance;
    use crate::feedback::helm::turn::{
        InputOrigin, InputTurn, Judgement, RecordedMode, SessionContext, TurnEvent, TurnPosition,
        TurnSettings,
    };

    fn record() -> TurnRecord {
        TurnRecord::new(
            SessionContext {
                session_id: SessionId::generate(),
                origin: InputOrigin::Interactive,
                bundle: "bundle".to_string(),
                exemplars_sha256: None,
                engine_version: "0.0.1".to_string(),
            },
            TurnPosition {
                seq: 0,
                gap_ms: None,
                day: EpochDay::from_unix_seconds(0),
            },
            TurnSettings {
                mode: RecordedMode::ReadOnly,
                confirm_all: true,
                tau_reject: 0.5,
                tau_confirm: 0.75,
            },
            TurnEvent::Input(InputTurn {
                utterance: redact_utterance("play", &[], 512),
                judgement: Judgement::Unavailable,
            }),
        )
    }

    fn granted() -> HelmConsent {
        let mut consent = HelmConsent::default();
        consent.grant();
        consent
    }

    #[test]
    fn nothing_is_created_without_consent() {
        let mut declined = HelmConsent::default();
        declined.decline();

        for consent in [HelmConsent::default(), declined] {
            let dir = tempfile::tempdir().expect("tempdir");
            let config_dir = dir.path().join("config");
            let queue_path = config_dir.join("queue.jsonl");

            let outcome = record_turn(
                &consent,
                &queue_path,
                &record(),
                &HelmFeedbackLimits::default(),
            )
            .expect("record");

            assert_eq!(outcome, RecordOutcome::SkippedWithoutConsent);
            assert!(!config_dir.exists());
        }
    }

    #[test]
    fn a_turn_is_queued_with_consent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");

        let outcome = record_turn(
            &granted(),
            &queue_path,
            &record(),
            &HelmFeedbackLimits::default(),
        )
        .expect("record");

        assert_eq!(outcome, RecordOutcome::Queued);
        assert_eq!(read_queued_turns(&queue_path).expect("read").len(), 1);
    }

    #[test]
    fn granting_stores_the_answer() {
        let dir = tempfile::tempdir().expect("tempdir");
        let consent_path = dir.path().join("consent.json");
        let mut consent = HelmConsent::default();

        grant_consent(&mut consent, &consent_path).expect("grant");

        assert_eq!(consent.state(), ConsentState::Granted);
        assert_eq!(load_consent(&consent_path).expect("load"), consent);
    }

    #[test]
    fn an_answer_that_cannot_be_stored_is_not_granted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let blocking_file = dir.path().join("not_a_directory");
        std::fs::write(&blocking_file, "").expect("write");
        let mut consent = HelmConsent::default();

        let granted = grant_consent(&mut consent, &blocking_file.join("consent.json"));

        assert!(granted.is_err());
        assert_eq!(consent.state(), ConsentState::NotAsked);
    }

    #[test]
    fn a_new_submitter_is_stored_and_then_reused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let consent_path = dir.path().join("consent.json");
        let today = EpochDay::from_unix_seconds(0);
        let limits = HelmFeedbackLimits::default();
        let mut consent = HelmConsent::default();
        grant_consent(&mut consent, &consent_path).expect("grant");

        let first =
            refresh_stored_submitter(&mut consent, &consent_path, today, &limits).expect("refresh");
        let stored = load_consent(&consent_path).expect("load");
        let second =
            refresh_stored_submitter(&mut consent, &consent_path, today, &limits).expect("refresh");

        assert!(first.is_some());
        assert_eq!(first, second);
        assert_eq!(stored, consent);
    }

    #[test]
    fn there_is_no_submitter_and_no_file_without_consent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let consent_path = dir.path().join("consent.json");
        let mut consent = HelmConsent::default();

        let submitter = refresh_stored_submitter(
            &mut consent,
            &consent_path,
            EpochDay::from_unix_seconds(0),
            &HelmFeedbackLimits::default(),
        )
        .expect("refresh");

        assert!(submitter.is_none());
        assert!(!consent_path.exists());
    }

    #[test]
    fn a_withdrawal_stored_by_another_engine_ends_the_grant_and_is_not_overwritten() {
        let dir = tempfile::tempdir().expect("tempdir");
        let consent_path = dir.path().join("consent.json");
        let queue_path = dir.path().join("queue.jsonl");
        let mut this_engine = HelmConsent::default();
        grant_consent(&mut this_engine, &consent_path).expect("grant");
        let mut other_engine = this_engine.clone();
        withdraw_consent(&mut other_engine, &consent_path, &queue_path).expect("withdraw");

        let submitter = refresh_stored_submitter(
            &mut this_engine,
            &consent_path,
            EpochDay::from_unix_seconds(0),
            &HelmFeedbackLimits::default(),
        )
        .expect("refresh");

        assert!(submitter.is_none());
        assert_eq!(this_engine.state(), ConsentState::Declined);
        assert!(!is_consent_stored_as_granted(&consent_path));
    }

    #[test]
    fn a_submitter_replaced_by_another_engine_is_taken_over() {
        let dir = tempfile::tempdir().expect("tempdir");
        let consent_path = dir.path().join("consent.json");
        let today = EpochDay::from_unix_seconds(0);
        let limits = HelmFeedbackLimits::default();
        let mut this_engine = HelmConsent::default();
        grant_consent(&mut this_engine, &consent_path).expect("grant");
        let mut other_engine = this_engine.clone();
        let stored_by_other =
            refresh_stored_submitter(&mut other_engine, &consent_path, today, &limits)
                .expect("refresh");

        let taken_over = refresh_stored_submitter(&mut this_engine, &consent_path, today, &limits)
            .expect("refresh");

        assert!(stored_by_other.is_some());
        assert_eq!(taken_over, stored_by_other);
    }

    #[cfg(unix)]
    #[test]
    fn a_withdrawal_that_cannot_be_stored_removes_the_stored_grant() {
        let dir = tempfile::tempdir().expect("tempdir");
        let consent_path = dir.path().join("consent.json");
        let queue_path = dir.path().join("queue.jsonl");
        let mut consent = HelmConsent::default();
        grant_consent(&mut consent, &consent_path).expect("grant");
        let mut read_only = std::fs::metadata(&consent_path)
            .expect("metadata")
            .permissions();
        read_only.set_readonly(true);
        std::fs::set_permissions(&consent_path, read_only).expect("read only");

        withdraw_consent(&mut consent, &consent_path, &queue_path).expect("withdraw");

        assert_eq!(consent.state(), ConsentState::Declined);
        assert!(!is_consent_stored_as_granted(&consent_path));
    }

    #[test]
    fn withdrawing_stores_the_answer_and_removes_the_unsent_turns() {
        let dir = tempfile::tempdir().expect("tempdir");
        let consent_path = dir.path().join("consent.json");
        let queue_path = dir.path().join("queue.jsonl");
        let mut consent = granted();
        record_turn(
            &consent,
            &queue_path,
            &record(),
            &HelmFeedbackLimits::default(),
        )
        .expect("record");

        withdraw_consent(&mut consent, &consent_path, &queue_path).expect("withdraw");

        assert_eq!(
            load_consent(&consent_path).expect("load").state(),
            ConsentState::Declined
        );
        assert!(!queue_path.exists());
    }

    #[test]
    fn withdrawing_removes_the_unsent_turns_when_the_answer_cannot_be_stored() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let blocking_file = dir.path().join("not_a_directory");
        std::fs::write(&blocking_file, "").expect("write");
        let mut consent = granted();
        record_turn(
            &consent,
            &queue_path,
            &record(),
            &HelmFeedbackLimits::default(),
        )
        .expect("record");

        let withdrawn = withdraw_consent(
            &mut consent,
            &blocking_file.join("consent.json"),
            &queue_path,
        );

        assert!(withdrawn.is_ok());
        assert_eq!(consent.state(), ConsentState::Declined);
        assert!(!queue_path.exists());
    }
}
