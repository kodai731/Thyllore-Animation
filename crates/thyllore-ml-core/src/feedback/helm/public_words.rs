use std::collections::HashSet;

use anyhow::Context;
use serde::Deserialize;

pub const PUBLIC_WORDS_FILENAME: &str = "public_words.json";

/// The words of the router's exemplars; a scene name equal to one stays readable when recorded.
#[derive(Clone, Debug, Default)]
pub struct PublicWords {
    exemplars_sha256: Option<String>,
    words: HashSet<String>,
}

#[derive(Deserialize)]
struct PublicWordsExport {
    exemplars_sha256: Option<String>,
    words: Vec<String>,
}

impl PublicWords {
    /// Reads the export beside the route index; its words are in the router's normalized form.
    pub fn from_export(export_json: &str) -> anyhow::Result<Self> {
        let export: PublicWordsExport =
            serde_json::from_str(export_json).context("public words are not readable")?;

        Ok(Self {
            exemplars_sha256: export.exemplars_sha256,
            words: export.words.into_iter().collect(),
        })
    }

    pub fn exemplars_sha256(&self) -> Option<&str> {
        self.exemplars_sha256.as_deref()
    }

    /// The names to redact: every name that is not a public word.
    pub fn select_private_names(&self, normalized_names: Vec<String>) -> Vec<String> {
        normalized_names
            .into_iter()
            .filter(|name| !self.words.contains(name))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn a_name_that_is_a_public_word_is_not_private() {
        let public_words = PublicWords::from_export(
            r#"{"exemplars_sha256": "c05b", "words": ["camera", "カメラ"]}"#,
        )
        .unwrap();

        let private = public_words.select_private_names(names(&["camera", "herosword", "カメラ"]));

        assert_eq!(private, names(&["herosword"]));
        assert_eq!(public_words.exemplars_sha256(), Some("c05b"));
    }

    #[test]
    fn a_name_that_only_contains_a_public_word_stays_private() {
        let public_words = PublicWords::from_export(r#"{"words": ["camera"]}"#).unwrap();

        let private = public_words.select_private_names(names(&["tanaka camera", "camera2"]));

        assert_eq!(private, names(&["tanaka camera", "camera2"]));
    }

    #[test]
    fn without_public_words_every_name_is_private() {
        let private = PublicWords::default().select_private_names(names(&["camera"]));

        assert_eq!(private, names(&["camera"]));
    }

    #[test]
    fn an_unreadable_export_is_an_error() {
        assert!(PublicWords::from_export("{}").is_err());
    }
}
