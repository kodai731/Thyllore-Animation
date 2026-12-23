use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};

use super::day::EpochDay;
use super::id::SubmitterId;

/// Raised whenever the consent text promises less than what is sent, so that everyone is
/// asked again.
pub const CONSENT_VERSION: u32 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsentState {
    #[default]
    NotAsked,
    Declined,
    Granted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Submitter {
    id: SubmitterId,
    created: EpochDay,
}

/// The answer to the helm feedback request and the pseudonym the sent turns carry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelmConsent {
    state: ConsentState,
    consent_version: u32,
    submitter: Option<Submitter>,
}

impl Default for HelmConsent {
    fn default() -> Self {
        Self {
            state: ConsentState::NotAsked,
            consent_version: CONSENT_VERSION,
            submitter: None,
        }
    }
}

impl HelmConsent {
    pub fn state(&self) -> ConsentState {
        self.state
    }

    pub fn grant(&mut self) {
        self.state = ConsentState::Granted;
    }

    pub fn decline(&mut self) {
        self.state = ConsentState::Declined;
        self.submitter = None;
    }

    /// The submitter id for a batch sent today, replaced once it is `rotation_days` old.
    /// `None` without consent.
    pub fn refresh_submitter(
        &mut self,
        today: EpochDay,
        rotation_days: u64,
    ) -> Option<&SubmitterId> {
        if self.state != ConsentState::Granted {
            return None;
        }

        let is_current = self
            .submitter
            .as_ref()
            .is_some_and(|submitter| today.days_since(submitter.created) < rotation_days);
        if !is_current {
            self.submitter = Some(Submitter {
                id: SubmitterId::generate(),
                created: today,
            });
        }
        self.submitter.as_ref().map(|submitter| &submitter.id)
    }
}

/// A missing file, and an answer given to another version of the consent text, both read as
/// not asked.
pub fn load_consent(consent_path: &Path) -> anyhow::Result<HelmConsent> {
    if !consent_path.exists() {
        return Ok(HelmConsent::default());
    }

    let text = std::fs::read_to_string(consent_path)
        .with_context(|| format!("failed to read {}", consent_path.display()))?;
    let stored: HelmConsent = serde_json::from_str(&text)
        .with_context(|| format!("failed to parse {}", consent_path.display()))?;

    if stored.consent_version != CONSENT_VERSION {
        return Ok(HelmConsent::default());
    }
    Ok(stored)
}

pub fn save_consent(consent_path: &Path, consent: &HelmConsent) -> anyhow::Result<()> {
    if let Some(parent) = consent_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }

    let text = serde_json::to_string_pretty(consent).context("failed to serialize the consent")?;
    std::fs::write(consent_path, text)
        .with_context(|| format!("failed to write {}", consent_path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROTATION_DAYS: u64 = 30;
    const SECONDS_PER_DAY: u64 = 86_400;

    fn day(day_index: u64) -> EpochDay {
        EpochDay::from_unix_seconds(day_index * SECONDS_PER_DAY)
    }

    fn granted() -> HelmConsent {
        let mut consent = HelmConsent::default();
        consent.grant();
        consent
    }

    #[test]
    fn a_missing_file_reads_as_not_asked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let consent = load_consent(&dir.path().join("consent.json")).expect("load");
        assert_eq!(consent.state(), ConsentState::NotAsked);
    }

    #[test]
    fn an_answer_survives_a_save_and_a_load() {
        let dir = tempfile::tempdir().expect("tempdir");
        let consent_path = dir.path().join("nested").join("consent.json");
        let mut consent = granted();
        consent.refresh_submitter(day(0), ROTATION_DAYS);

        save_consent(&consent_path, &consent).expect("save");

        assert_eq!(load_consent(&consent_path).expect("load"), consent);
    }

    #[test]
    fn an_answer_to_another_version_of_the_text_is_asked_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let consent_path = dir.path().join("consent.json");
        let mut older = granted();
        older.consent_version = CONSENT_VERSION + 1;
        save_consent(&consent_path, &older).expect("save");

        let consent = load_consent(&consent_path).expect("load");

        assert_eq!(consent, HelmConsent::default());
    }

    #[test]
    fn there_is_no_submitter_without_consent() {
        let mut not_asked = HelmConsent::default();
        let mut declined = HelmConsent::default();
        declined.decline();

        assert!(not_asked.refresh_submitter(day(0), ROTATION_DAYS).is_none());
        assert!(declined.refresh_submitter(day(0), ROTATION_DAYS).is_none());
    }

    #[test]
    fn the_submitter_is_kept_inside_the_rotation_period() {
        let mut consent = granted();
        let first = consent.refresh_submitter(day(0), ROTATION_DAYS).cloned();
        let last_day = consent
            .refresh_submitter(day(ROTATION_DAYS - 1), ROTATION_DAYS)
            .cloned();

        assert!(first.is_some());
        assert_eq!(first, last_day);
    }

    #[test]
    fn the_submitter_is_replaced_after_the_rotation_period_and_the_old_id_is_gone() {
        let dir = tempfile::tempdir().expect("tempdir");
        let consent_path = dir.path().join("consent.json");
        let mut consent = granted();
        let first = consent
            .refresh_submitter(day(0), ROTATION_DAYS)
            .cloned()
            .expect("submitter");

        let rotated = consent
            .refresh_submitter(day(ROTATION_DAYS), ROTATION_DAYS)
            .cloned()
            .expect("submitter");
        save_consent(&consent_path, &consent).expect("save");

        assert_ne!(first, rotated);
        let stored = std::fs::read_to_string(&consent_path).expect("read");
        assert!(stored.contains(rotated.as_str()));
        assert!(!stored.contains(first.as_str()));
    }

    #[test]
    fn declining_forgets_the_submitter() {
        let mut consent = granted();
        let first = consent.refresh_submitter(day(0), ROTATION_DAYS).cloned();

        consent.decline();
        consent.grant();
        let after = consent.refresh_submitter(day(0), ROTATION_DAYS).cloned();

        assert_ne!(first, after);
    }
}
