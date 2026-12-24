//! Helm ECS resource.

use std::env;
use std::path::{Path, PathBuf};

use thyllore_ml_core::feedback::helm::{PublicWords, PUBLIC_WORDS_FILENAME};
use thyllore_ml_core::model_path::{EXPORTS_SUBDIR, SHARED_DATA_ENV_VAR};
use thyllore_ml_core::sentence_encoder::{
    model_fingerprint, read_encoder_config, EncoderThresholds, SentenceEncoder,
};

use thyllore_avatar_core::motion::seed::PoseTable;

use crate::helm::components::route::{HelmMode, Route};
use crate::helm::components::turn_fact::{HelmFact, JudgingConditions};
use crate::helm::systems::compose_decision::ComposeThresholds;
use crate::helm::systems::label_routes::{
    append_label_routes_cached, motion_label_blocks, spring_label_blocks, LabelVectorCache,
    LABEL_CACHE_FILENAME,
};
use crate::helm::systems::polarity_tiebreak::embedded_exemplars_sha256;
use crate::helm::systems::reading_memory::ReadingMemory;
use crate::helm::systems::router::{ExemplarIndex, RouterThresholds};

/// Router model bundle subdirectory name (shared by the repo-local fallback and the exports bundle).
pub const ROUTER_MODEL_NAME: &str = "triplet-soup6-ruri310m-wide";

/// Default model directory for the helm runtime.
pub const ROUTER_MODEL_DIR: &str = "models/gemma/triplet-soup6-ruri310m-wide";

/// Raw encoder model directory (for escape detection).
pub const RAW_ENCODER_DIR: &str = "models/gemma/e5-raw";

pub const DEFAULT_RAW_ENCODER_NAME: &str = "e5-raw";

/// Exports bundle directory name inside SharedData/exports.
pub const EXPORTS_BUNDLE_DIR: &str = "helm_router_20261225_triplet_soup6_wide";

/// Select the router model directory based on shared data availability.
///
/// If `shared_data_dir` is Some and `shared_data_dir/exports/<EXPORTS_BUNDLE_DIR>/<ROUTER_MODEL_NAME>`
/// is a directory, return that path. Otherwise, return `PathBuf::from(ROUTER_MODEL_DIR)`.
pub fn select_router_model_dir(shared_data_dir: Option<&std::path::Path>) -> std::path::PathBuf {
    if let Some(shared) = shared_data_dir {
        let bundle_path = shared
            .join(EXPORTS_SUBDIR)
            .join(EXPORTS_BUNDLE_DIR)
            .join(ROUTER_MODEL_NAME);
        if bundle_path.is_dir() {
            return bundle_path;
        }
    }
    PathBuf::from(ROUTER_MODEL_DIR)
}

/// Resolve the router model directory by reading `THYLLORE_SHARED_DATA_DIR` from the environment
/// and calling `select_router_model_dir`.
pub fn resolve_router_model_dir() -> std::path::PathBuf {
    let shared_data_dir = env::var(SHARED_DATA_ENV_VAR)
        .ok()
        .map(std::path::PathBuf::from);
    select_router_model_dir(shared_data_dir.as_deref())
}

/// The name feedback records give the router artifacts in use.
pub fn resolve_router_bundle_name() -> &'static str {
    if resolve_router_model_dir() == Path::new(ROUTER_MODEL_DIR) {
        ROUTER_MODEL_NAME
    } else {
        EXPORTS_BUNDLE_DIR
    }
}

#[derive(Clone, Debug)]
pub enum CommandFeedback {
    Router(crate::helm::systems::resolution::HelmFeedback),
    Report(String),
    Executed(String),
    DispatchError(String),
    Unavailable(String),
}

/// The loaded helm runtime (encoder + exemplar index).
pub struct HelmRuntime {
    pub encoder: SentenceEncoder,
    pub index: ExemplarIndex,
    pub raw_encoder: SentenceEncoder,
    pub raw_index: ExemplarIndex,
    pub public_words: PublicWords,
    pub thresholds: EncoderThresholds,
}

/// The runtime's current state.
pub enum RuntimeSlot {
    Uninitialized,
    Ready(Box<HelmRuntime>),
    Failed(String),
}

/// Helm state stored as an ECS resource.
pub struct HelmState {
    pub mode: HelmMode,
    pub submitted_utterance: Option<String>,
    pub confirm_response: Option<bool>,
    pub clarify_choice: Option<Route>,
    pub correction_choice: Option<Route>,
    pub last_utterance: Option<String>,
    pub pending: Option<(
        crate::helm::components::tool_call::ToolCall,
        crate::helm::systems::resolution::ConfirmReason,
    )>,
    pub feedback: Option<CommandFeedback>,
    pub confirm_all: bool,
    pub thresholds: RouterThresholds,
    pub compose_thresholds: ComposeThresholds,
    pub runtime: RuntimeSlot,
    pub motion_seed_counters:
        std::collections::HashMap<crate::helm::components::tool_call::MotionCategory, usize>,
    pub last_routed_tool: Option<String>,
    pub last_route_latency_ms: Option<f32>,
    pub last_runtime_load_ms: Option<f32>,
    pub reading_memory: ReadingMemory,
    /// Where `reading_memory` is kept between sessions; `None` keeps it for this run only.
    pub reading_memory_path: Option<std::path::PathBuf>,
    pub answered_from_memory: bool,
    /// What the phase reported since the facts were last recorded.
    pub facts: Vec<HelmFact>,
}

impl Default for HelmState {
    fn default() -> Self {
        Self {
            mode: HelmMode::ReadOnly,
            submitted_utterance: None,
            confirm_response: None,
            clarify_choice: None,
            correction_choice: None,
            last_utterance: None,
            pending: None,
            feedback: None,
            confirm_all: true,
            thresholds: RouterThresholds {
                tau_reject: crate::helm::systems::router::TUNED_TAU_REJECT,
                delta: crate::helm::systems::router::TUNED_DELTA,
                tau_confirm: crate::helm::systems::router::TUNED_TAU_CONFIRM,
                tau_raw: crate::helm::systems::router::TUNED_TAU_RAW,
                tau_raw_nearmiss: 0.85,
            },
            compose_thresholds: ComposeThresholds::default(),
            runtime: RuntimeSlot::Uninitialized,
            motion_seed_counters: std::collections::HashMap::new(),
            last_routed_tool: None,
            last_route_latency_ms: None,
            last_runtime_load_ms: None,
            reading_memory: ReadingMemory::default(),
            reading_memory_path: None,
            answered_from_memory: false,
            facts: Vec::new(),
        }
    }
}

impl HelmState {
    pub fn judging_conditions(&self) -> JudgingConditions {
        JudgingConditions {
            mode: self.mode,
            confirm_all: self.confirm_all,
            thresholds: self.thresholds,
        }
    }

    pub fn remember_reading(&mut self, normalized: &str, route: Route) {
        self.reading_memory.remember(normalized, route);
        self.persist_reading_memory();
    }

    pub fn forget_reading(&mut self, normalized: &str) {
        self.reading_memory.forget(normalized);
        self.persist_reading_memory();
    }

    fn persist_reading_memory(&self) {
        let Some(path) = &self.reading_memory_path else {
            return;
        };
        if let Err(e) = super::save_reading_memory(path, &self.reading_memory) {
            log_warn!("Failed to save helm reading memory: {}", e);
        }
    }
}

/// An artifact of the bundle whose exemplars hash must equal the router index's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexCompanion {
    PolarityTable,
    RawIndex,
    PublicWords,
}

impl IndexCompanion {
    fn label(self) -> &'static str {
        match self {
            IndexCompanion::PolarityTable => "polarity table",
            IndexCompanion::RawIndex => "raw exemplar index",
            IndexCompanion::PublicWords => "public words",
        }
    }
}

/// An artifact without a hash passes: bundles older than the hash do not carry one.
pub fn validate_artifact_consistency(
    index_hash: Option<&str>,
    companion: IndexCompanion,
    companion_hash: Option<&str>,
) -> Result<(), String> {
    match (index_hash, companion_hash) {
        (Some(ih), Some(ch)) if ih != ch => Err(format!(
            "router index and {} were generated from different exemplars.jsonl \
            — re-run AnimationModelTraining scripts/helm_router/export_router_index.py",
            companion.label()
        )),
        _ => Ok(()),
    }
}

/// Load the helm runtime from a model directory.
pub fn load_runtime(model_dir: &Path) -> Result<HelmRuntime, String> {
    let config = read_encoder_config(model_dir)
        .map_err(|e| format!("failed to read encoder config: {}", e))?;

    let encoder = SentenceEncoder::from_model_dir(model_dir)
        .map_err(|e| format!("failed to load sentence encoder: {}", e))?;

    let manifest_path = model_dir.join("router_index.json");
    let manifest_json = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("failed to read {}: {}", manifest_path.display(), e))?;

    let vector_path = model_dir.join("router_index.f32");
    let vector_bytes = std::fs::read(&vector_path)
        .map_err(|e| format!("failed to read {}: {}", vector_path.display(), e))?;

    let index = ExemplarIndex::from_export(&manifest_json, &vector_bytes)
        .map_err(|e| format!("failed to load exemplar index: {}", e))?;

    // Staleness check: if both index and embedded polarity table carry exemplars_sha256,
    // they must match — otherwise one artifact is stale.
    validate_artifact_consistency(
        index.exemplars_sha256(),
        IndexCompanion::PolarityTable,
        embedded_exemplars_sha256().as_deref(),
    )?;

    let raw_encoder_path = select_raw_encoder_dir(model_dir, config.raw_encoder.as_deref())?;
    let mut raw_encoder = SentenceEncoder::from_model_dir(&raw_encoder_path)
        .map_err(|e| format!("failed to load raw sentence encoder: {}", e))?;

    // Load raw index from model_dir/raw_index.json and model_dir/raw_index.f32
    let raw_manifest_path = model_dir.join("raw_index.json");
    let raw_manifest_json = std::fs::read_to_string(&raw_manifest_path)
        .map_err(|e| format!("failed to read {}: {}", raw_manifest_path.display(), e))?;

    let raw_vector_path = model_dir.join("raw_index.f32");
    let raw_vector_bytes = std::fs::read(&raw_vector_path)
        .map_err(|e| format!("failed to read {}: {}", raw_vector_path.display(), e))?;

    let mut raw_index = ExemplarIndex::from_export(&raw_manifest_json, &raw_vector_bytes)
        .map_err(|e| format!("failed to load raw exemplar index: {}", e))?;
    append_raw_label_routes(&mut raw_index, &mut raw_encoder, &raw_encoder_path)?;

    validate_artifact_consistency(
        index.exemplars_sha256(),
        IndexCompanion::RawIndex,
        raw_index.exemplars_sha256(),
    )?;

    let public_words = load_public_words(model_dir);
    validate_artifact_consistency(
        index.exemplars_sha256(),
        IndexCompanion::PublicWords,
        public_words.exemplars_sha256(),
    )?;

    Ok(HelmRuntime {
        encoder,
        index,
        raw_encoder,
        raw_index,
        public_words,
        thresholds: config.thresholds,
    })
}

/// A list that is missing or unreadable leaves no public word, so every scene name is redacted.
fn load_public_words(model_dir: &Path) -> PublicWords {
    let public_words_path = model_dir.join(PUBLIC_WORDS_FILENAME);
    let loaded = std::fs::read_to_string(&public_words_path)
        .map_err(anyhow::Error::from)
        .and_then(|export_json| PublicWords::from_export(&export_json));

    loaded.unwrap_or_else(|e| {
        log_warn!(
            "{} not loaded ({:#}): every scene name is redacted in helm feedback",
            public_words_path.display(),
            e
        );
        PublicWords::default()
    })
}

fn append_raw_label_routes(
    raw_index: &mut ExemplarIndex,
    raw_encoder: &mut SentenceEncoder,
    raw_encoder_dir: &Path,
) -> Result<(), String> {
    let fingerprint = model_fingerprint(raw_encoder_dir)
        .map_err(|e| format!("failed to fingerprint the raw encoder: {}", e))?;
    let cache_path = raw_encoder_dir.join(LABEL_CACHE_FILENAME);
    let cached = LabelVectorCache::read(&cache_path, &fingerprint);

    let mut blocks = motion_label_blocks(PoseTable::builtin());
    blocks.extend(spring_label_blocks()?);
    let refreshed = append_label_routes_cached(raw_index, &blocks, &cached, |label| {
        raw_encoder.encode(label)
    })?;
    if refreshed != cached {
        if let Err(e) = refreshed.write(&cache_path) {
            log_warn!(
                "helm: label vectors not cached at {}: {}",
                cache_path.display(),
                e
            );
        }
    }
    Ok(())
}

pub fn select_raw_encoder_dir(
    model_dir: &Path,
    raw_encoder_name: Option<&str>,
) -> Result<PathBuf, String> {
    if let Some(name) = raw_encoder_name {
        let candidate = model_dir.parent().map(|bundle_dir| bundle_dir.join(name));
        match candidate {
            Some(path) if path.is_dir() => Ok(path),
            Some(path) => Err(format!(
                "raw encoder \"{}\" is specified in encoder.json but its sibling directory does not exist: {}",
                name,
                path.display()
            )),
            None => Err(format!(
                "raw encoder \"{}\" is specified in encoder.json but model_dir has no parent: {}",
                name,
                model_dir.display()
            )),
        }
    } else {
        let candidate = model_dir
            .parent()
            .map(|bundle_dir| bundle_dir.join(DEFAULT_RAW_ENCODER_NAME));
        if let Some(path) = candidate {
            if path.is_dir() {
                return Ok(path);
            }
        }
        Ok(PathBuf::from(RAW_ENCODER_DIR))
    }
}

pub fn apply_encoder_thresholds(thresholds: &mut RouterThresholds, overrides: &EncoderThresholds) {
    if let Some(tau_reject) = overrides.tau_reject {
        thresholds.tau_reject = tau_reject;
    }
    if let Some(tau_confirm) = overrides.tau_confirm {
        thresholds.tau_confirm = tau_confirm;
    }
    if let Some(tau_raw) = overrides.tau_raw {
        thresholds.tau_raw = tau_raw;
    }
    if let Some(tau_raw_nearmiss) = overrides.tau_raw_nearmiss {
        thresholds.tau_raw_nearmiss = tau_raw_nearmiss;
    }
}

pub fn apply_compose_thresholds(thresholds: &mut ComposeThresholds, overrides: &EncoderThresholds) {
    if let Some(tau) = overrides.compose_tau {
        thresholds.tau = tau;
    }
    if let Some(margin) = overrides.compose_margin {
        thresholds.margin = margin;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_artifact_consistency_both_some_match() {
        let result = validate_artifact_consistency(
            Some("abc123"),
            IndexCompanion::PolarityTable,
            Some("abc123"),
        );
        assert!(result.is_ok(), "matching hashes should be Ok");
    }

    #[test]
    fn test_validate_artifact_consistency_both_some_mismatch() {
        let result = validate_artifact_consistency(
            Some("abc123"),
            IndexCompanion::PublicWords,
            Some("def456"),
        );
        assert!(result.is_err(), "mismatching hashes should be Err");
        let err = result.unwrap_err();
        assert!(
            err.contains("different exemplars.jsonl"),
            "error message should mention different exemplars.jsonl"
        );
        assert!(
            err.contains("public words"),
            "error message should name the artifact that differs"
        );
    }

    #[test]
    fn test_validate_artifact_consistency_one_none() {
        let result1 = validate_artifact_consistency(Some("abc123"), IndexCompanion::RawIndex, None);
        assert!(
            result1.is_ok(),
            "one None should be Ok (old artifact compatibility)"
        );

        let result2 = validate_artifact_consistency(None, IndexCompanion::RawIndex, Some("abc123"));
        assert!(
            result2.is_ok(),
            "one None should be Ok (old artifact compatibility)"
        );
    }

    #[test]
    fn test_validate_artifact_consistency_both_none() {
        let result = validate_artifact_consistency(None, IndexCompanion::RawIndex, None);
        assert!(
            result.is_ok(),
            "both None should be Ok (old artifact compatibility)"
        );
    }

    #[test]
    fn test_select_router_model_dir_none_returns_default() {
        let path = select_router_model_dir(None);
        assert_eq!(path, PathBuf::from(ROUTER_MODEL_DIR));
    }

    #[test]
    fn test_select_router_model_dir_non_existent_returns_default() {
        let non_existent = std::path::Path::new("/non/existent/path");
        let path = select_router_model_dir(Some(non_existent));
        assert_eq!(path, PathBuf::from(ROUTER_MODEL_DIR));
    }

    #[test]
    fn test_select_router_model_dir_bundle_exists_returns_bundle() {
        let temp_dir = std::env::temp_dir().join("thyllore_test_select_router_model_dir");
        let bundle_path = temp_dir
            .join(EXPORTS_SUBDIR)
            .join(EXPORTS_BUNDLE_DIR)
            .join(ROUTER_MODEL_NAME);
        std::fs::create_dir_all(&bundle_path).expect("failed to create temp bundle dir");

        let path = select_router_model_dir(Some(&temp_dir));
        assert_eq!(path, bundle_path);

        std::fs::remove_dir_all(&temp_dir).expect("failed to remove temp dir");
    }

    #[test]
    fn apply_encoder_thresholds_without_overrides_keeps_defaults() {
        let mut thresholds = HelmState::default().thresholds;
        apply_encoder_thresholds(&mut thresholds, &EncoderThresholds::default());
        assert_eq!(thresholds, HelmState::default().thresholds);
    }

    #[test]
    fn apply_encoder_thresholds_overrides_only_given_fields() {
        let defaults = HelmState::default().thresholds;
        let mut thresholds = defaults;
        let overrides = EncoderThresholds {
            tau_reject: Some(0.95),
            tau_confirm: Some(0.97),
            tau_raw: None,
            tau_raw_nearmiss: Some(0.8),
            ..EncoderThresholds::default()
        };
        apply_encoder_thresholds(&mut thresholds, &overrides);
        assert_eq!(thresholds.tau_reject, 0.95);
        assert_eq!(thresholds.tau_raw, defaults.tau_raw);
        assert_eq!(thresholds.tau_raw_nearmiss, 0.8);
        assert_eq!(thresholds.tau_confirm, 0.97);
        assert_eq!(thresholds.delta, defaults.delta);
    }

    #[test]
    fn apply_compose_thresholds_overrides_only_given_fields() {
        let defaults = ComposeThresholds::default();
        let mut thresholds = defaults;
        let overrides = EncoderThresholds {
            compose_tau: Some(0.95),
            ..EncoderThresholds::default()
        };
        apply_compose_thresholds(&mut thresholds, &overrides);
        assert_eq!(thresholds.tau, 0.95);
        assert_eq!(thresholds.margin, defaults.margin);
    }

    #[test]
    fn select_raw_encoder_dir_prefers_named_bundle_sibling() {
        let bundle_dir = std::env::temp_dir().join("thyllore_test_select_raw_encoder_dir");
        let model_dir = bundle_dir.join("setfit");
        let ruri_dir = bundle_dir.join("ruri-v3-310m-raw");
        std::fs::create_dir_all(&model_dir).expect("failed to create model dir");
        std::fs::create_dir_all(&ruri_dir).expect("failed to create raw encoder dir");

        assert_eq!(
            select_raw_encoder_dir(&model_dir, Some("ruri-v3-310m-raw")).unwrap(),
            ruri_dir
        );
        assert_eq!(
            select_raw_encoder_dir(&model_dir, None).unwrap(),
            PathBuf::from(RAW_ENCODER_DIR)
        );

        std::fs::remove_dir_all(&bundle_dir).expect("failed to remove temp dir");
    }

    #[test]
    fn select_raw_encoder_dir_named_missing_is_error() {
        let bundle_dir = std::env::temp_dir().join("thyllore_test_select_raw_encoder_dir_err");
        let model_dir = bundle_dir.join("setfit");
        std::fs::create_dir_all(&model_dir).expect("failed to create model dir");

        let result = select_raw_encoder_dir(&model_dir, Some("missing-name"));
        assert!(
            result.is_err(),
            "expected Err when named encoder sibling dir is missing"
        );
        let err = result.unwrap_err();
        assert!(
            err.contains("missing-name"),
            "error message should mention the named encoder: {}",
            err
        );
        assert!(
            err.contains("does not exist"),
            "error message should say the directory does not exist: {}",
            err
        );

        std::fs::remove_dir_all(&bundle_dir).expect("failed to remove temp dir");
    }
}
