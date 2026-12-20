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
        }
    }
}

pub fn load_limits(path: &Path) -> anyhow::Result<HelmFeedbackLimits> {
    if !path.exists() {
        return Ok(HelmFeedbackLimits::default());
    }

    let text = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("failed to parse {}", path.display()))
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
}
