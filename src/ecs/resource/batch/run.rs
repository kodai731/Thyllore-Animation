use std::path::{Path, PathBuf};

use thyllore_anim_core::editable::SourceClipId;

/// Where the captures of a batch run go: one PNG, or `frame_XX.png` files under a directory.
#[derive(Clone, Debug, PartialEq)]
pub enum CaptureOutput {
    Single(PathBuf),
    Sequence(PathBuf),
}

impl CaptureOutput {
    pub fn sequence_dir(&self) -> Option<&Path> {
        match self {
            CaptureOutput::Single(_) => None,
            CaptureOutput::Sequence(dir) => Some(dir),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CaptureSchedule {
    pub first_frame: u64,
    pub stride: u32,
    pub count: u32,
    pub output: CaptureOutput,
}

impl CaptureSchedule {
    pub fn single(output: PathBuf, first_frame: u64) -> Self {
        Self {
            first_frame,
            stride: 1,
            count: 1,
            output: CaptureOutput::Single(output),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum BatchRunState {
    /// The scene the run starts from is not there yet: a startup command or a model load is waiting,
    /// or the run's animation edits are not applied.
    Preparing,
    WaitingForFrame {
        next_frame: u64,
        captured: u32,
    },
    CaptureRequested {
        index: u32,
    },
    Completed {
        result: Result<String, String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct BatchPlayback {
    pub clip_id: Option<SourceClipId>,
}

/// A headless run: what to capture, how far it got, and whether playback was requested.
/// The frame it is measured against is `FrameClock`.
#[derive(Clone, Debug, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct BatchRun {
    pub capture: CaptureSchedule,
    pub state: BatchRunState,
    pub playback: Option<BatchPlayback>,
}

impl BatchRun {
    pub fn new(capture: CaptureSchedule) -> Self {
        Self {
            state: BatchRunState::Preparing,
            capture,
            playback: None,
        }
    }

    /// The captures follow the schedule from here on.
    pub fn finish_preparation(&mut self) {
        if self.state == BatchRunState::Preparing {
            self.state = BatchRunState::WaitingForFrame {
                next_frame: self.capture.first_frame,
                captured: 0,
            };
        }
    }

    pub fn is_completed(&self) -> bool {
        matches!(self.state, BatchRunState::Completed { .. })
    }
}
