use std::path::PathBuf;

use anyhow::Result;
use clap::Args;

use crate::asset::AssetStorage;
use thyllore_ml_core::feedback::helm::EpochDay;

use crate::ecs::resource::{
    load_helm_feedback_recorder, load_reading_memory, HelmBatchState, HelmFeedbackRecorder,
    HelmFeedbackTransport, HelmState, SendDestination, READING_MEMORY_PATH,
};
use crate::ecs::systems::helm::feedback_sending::start_feedback_sender;
use crate::ecs::world::World;
use crate::hooks::bootstrap::BootstrapOverrides;
use crate::ml::{resolve_turn_endpoint, EndpointSource};

#[derive(Args, Debug)]
pub(crate) struct HelmOverrides {
    #[arg(long = "batch-utterance")]
    pub utterance_input: Option<PathBuf>,
    #[arg(long = "batch-utterance-out")]
    pub utterance_output: Option<PathBuf>,
    /// Keeps the recorded turns on this machine for this run.
    #[arg(long = "helm-feedback-no-send")]
    pub feedback_sending_stopped: bool,
}

impl HelmOverrides {
    /// A batch run starts from an empty reading memory and never writes the user's file.
    fn build_helm_state(&self) -> HelmState {
        let mut state = HelmState::default();
        if self.utterance_input.is_none() {
            let path = PathBuf::from(READING_MEMORY_PATH);
            state.reading_memory = load_reading_memory(&path);
            state.reading_memory_path = Some(path);
        }
        state
    }

    fn resolve_send_destination(&self) -> SendDestination {
        if self.feedback_sending_stopped {
            return SendDestination::StoppedAtStartup;
        }

        let endpoint = resolve_turn_endpoint(
            &EndpointSource::from_process_environment(),
            &EndpointSource::from_build_environment(),
        );
        endpoint.map_or(SendDestination::Missing, SendDestination::Ready)
    }
}

/// A run that records also sends, once the user agreed and a destination is known.
fn insert_feedback_recording(world: &mut World, destination: SendDestination) {
    let mut recorder = load_helm_feedback_recorder();
    let mut transport = HelmFeedbackTransport::new(destination);
    start_feedback_sender(&mut recorder, &mut transport, EpochDay::today());

    world.insert_resource(recorder);
    world.insert_resource(transport);
}

impl BootstrapOverrides for HelmOverrides {
    const NAME: &'static str = "helm";

    fn apply(&self, world: &mut World, _assets: &mut AssetStorage) -> Result<()> {
        if !world.contains_resource::<HelmState>() {
            world.insert_resource(self.build_helm_state());
        }

        let records_feedback = self.utterance_input.is_none();
        if records_feedback && !world.contains_resource::<HelmFeedbackRecorder>() {
            insert_feedback_recording(world, self.resolve_send_destination());
        }

        if let Some(input_path) = &self.utterance_input {
            let rows = HelmBatchState::from_jsonl(input_path)?;
            let rss_start_kb = read_rss_kb();
            let output_path = self
                .utterance_output
                .clone()
                .unwrap_or_else(|| PathBuf::from("log/helm_batch_results.jsonl"));
            world.insert_resource(HelmBatchState {
                rows,
                next: 0,
                out: output_path,
                results: Vec::new(),
                injected_last_frame: false,
                ui_events_before: 0,
                rss_start_kb,
                drain_frames_left: None,
                exit_code: 0,
                picked_for_current_row: false,
            });
            let mut helm_state = world.resource_mut::<HelmState>();
            helm_state.mode = crate::helm::components::route::HelmMode::AllowEdit;
        }

        Ok(())
    }
}

crate::bootstrap_hook!(HelmOverrides);

fn read_rss_kb() -> usize {
    let contents = match std::fs::read_to_string("/proc/self/status") {
        Ok(c) => c,
        Err(_) => return 0,
    };
    for line in contents.lines() {
        if let Some(value) = line.strip_prefix("VmRSS:") {
            let parts: Vec<&str> = value.split_whitespace().collect();
            if let Some(v) = parts.first() {
                if let Ok(kb) = v.parse::<usize>() {
                    return kb;
                }
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use thyllore_ml_core::feedback::helm::{HelmConsent, HelmFeedbackLimits};

    use super::*;
    use crate::ecs::resource::HelmFeedbackPaths;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn resolve_no_flags() {
        let overrides = HelmOverrides::resolve(&args(&["bin"])).unwrap();
        assert!(overrides.utterance_input.is_none());
        assert!(overrides.utterance_output.is_none());
    }

    #[test]
    fn resolve_input_only() {
        let overrides = HelmOverrides::resolve(&args(&[
            "bin",
            "--batch-utterance",
            "tests/data/batch.jsonl",
        ]))
        .unwrap();
        assert_eq!(
            overrides.utterance_input.as_deref(),
            Some(Path::new("tests/data/batch.jsonl"))
        );
        assert!(overrides.utterance_output.is_none());
    }

    #[test]
    fn resolve_input_and_output() {
        let overrides = HelmOverrides::resolve(&args(&[
            "bin",
            "--batch-utterance",
            "tests/data/batch.jsonl",
            "--batch-utterance-out",
            "output.jsonl",
        ]))
        .unwrap();
        assert_eq!(
            overrides.utterance_input.as_deref(),
            Some(Path::new("tests/data/batch.jsonl"))
        );
        assert_eq!(
            overrides.utterance_output.as_deref(),
            Some(Path::new("output.jsonl"))
        );
    }

    #[test]
    fn the_no_send_flag_stops_sending_whatever_the_environment_holds() {
        let overrides = HelmOverrides::resolve(&args(&["bin", "--helm-feedback-no-send"])).unwrap();

        assert_eq!(
            overrides.resolve_send_destination(),
            SendDestination::StoppedAtStartup
        );
    }

    #[test]
    fn a_batch_utterance_run_gets_no_recorder_and_no_transport() {
        let dir = tempfile::tempdir().expect("tempdir");
        let input_path = dir.path().join("batch.jsonl");
        std::fs::write(&input_path, "").expect("write");
        let mut world = World::new();
        let overrides = HelmOverrides::resolve(&args(&[
            "bin",
            "--batch-utterance",
            input_path.to_str().expect("utf-8 path"),
        ]))
        .unwrap();

        overrides
            .apply(&mut world, &mut AssetStorage::new())
            .unwrap();

        assert!(!world.contains_resource::<HelmFeedbackRecorder>());
        assert!(!world.contains_resource::<HelmFeedbackTransport>());
    }

    #[test]
    fn apply_without_flags_inserts_default_helm_state() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut world = World::new();
        world.insert_resource(HelmFeedbackRecorder::new(
            HelmConsent::default(),
            HelmFeedbackLimits::default(),
            HelmFeedbackPaths {
                consent: dir.path().join("consent.json"),
                queue: dir.path().join("queue.jsonl"),
            },
            "bundle".to_string(),
        ));
        let mut assets = AssetStorage::new();
        let overrides = HelmOverrides::resolve(&args(&["bin"])).unwrap();
        overrides.apply(&mut world, &mut assets).unwrap();
        assert!(world.contains_resource::<HelmState>());
    }
}
