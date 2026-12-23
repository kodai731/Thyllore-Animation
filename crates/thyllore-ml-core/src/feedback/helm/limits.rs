use std::path::Path;

use anyhow::Context;
use serde::Deserialize;

/// The values of the helm feedback collection; a JSON file overrides the fields it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HelmFeedbackLimits {
    pub utterance_byte_limit: usize,
    pub submitter_rotation_days: u64,
    pub queue_turn_limit: usize,
    pub send_batch_size: usize,
    pub send_retry_first_seconds: u64,
    pub send_retry_longest_seconds: u64,
    /// How long the exit of the engine waits for the turns still on their way.
    pub send_exit_wait_seconds: u64,
}

impl Default for HelmFeedbackLimits {
    fn default() -> Self {
        Self {
            utterance_byte_limit: 512,
            submitter_rotation_days: 30,
            queue_turn_limit: 5000,
            send_batch_size: 50,
            send_retry_first_seconds: 60,
            send_retry_longest_seconds: 3600,
            send_exit_wait_seconds: 3,
        }
    }
}

pub fn load_limits(path: &Path) -> anyhow::Result<HelmFeedbackLimits> {
    if !path.exists() {
        return Ok(HelmFeedbackLimits::default());
    }

    let text = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    let limits: HelmFeedbackLimits = serde_json::from_str(&text)
        .with_context(|| format!("failed to parse {}", path.display()))?;
    ensure_turns_can_be_sent(&limits).with_context(|| format!("invalid {}", path.display()))?;
    Ok(limits)
}

/// A batch of no turns sends nothing, and a retry without a wait never stops asking.
fn ensure_turns_can_be_sent(limits: &HelmFeedbackLimits) -> anyhow::Result<()> {
    anyhow::ensure!(limits.send_batch_size > 0, "send_batch_size is 0");
    anyhow::ensure!(
        limits.send_retry_first_seconds > 0,
        "send_retry_first_seconds is 0"
    );
    anyhow::ensure!(
        limits.send_retry_longest_seconds > 0,
        "send_retry_longest_seconds is 0"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_gives_the_defaults() {
        let dir = tempfile::tempdir().expect("tempdir");
        let limits = load_limits(&dir.path().join("limits.json")).expect("load");
        assert_eq!(limits, HelmFeedbackLimits::default());
    }

    #[test]
    fn a_file_overrides_only_the_fields_it_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("limits.json");
        std::fs::write(&path, r#"{"send_batch_size": 10}"#).expect("write");

        let limits = load_limits(&path).expect("load");

        assert_eq!(
            limits,
            HelmFeedbackLimits {
                send_batch_size: 10,
                ..HelmFeedbackLimits::default()
            }
        );
    }

    #[test]
    fn an_unknown_field_is_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("limits.json");
        std::fs::write(&path, r#"{"sample_rate": 0.5}"#).expect("write");

        assert!(load_limits(&path).is_err());
    }

    #[test]
    fn a_batch_of_no_turns_or_a_retry_without_a_wait_is_an_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("limits.json");

        for field in [
            "send_batch_size",
            "send_retry_first_seconds",
            "send_retry_longest_seconds",
        ] {
            std::fs::write(&path, format!(r#"{{"{field}": 0}}"#)).expect("write");

            assert!(load_limits(&path).is_err(), "{field}");
        }
    }
}
