use thyllore_model_core::MeshMorph;

/// The weights the user set. A channel a clip keys shows them only at `edited_at`; the clip poses it at
/// every other time.
#[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct MorphWeights {
    pub weights: Vec<f32>,
    /// The timeline time of the last edit.
    pub edited_at: Option<f32>,
}

impl MorphWeights {
    pub fn from_defaults(morph: &MeshMorph) -> Self {
        Self {
            weights: morph.default_weights(),
            edited_at: None,
        }
    }
}

/// The weights on display: `MorphWeights` with the channels the clip poses at the timeline's time.
#[derive(
    Clone, Debug, PartialEq, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct ShownMorphWeights {
    pub weights: Vec<f32>,
}

#[derive(Clone, Debug, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory)]
#[unrecorded(derived)]
pub struct AppliedMorphWeights {
    pub weights: Vec<f32>,
}
