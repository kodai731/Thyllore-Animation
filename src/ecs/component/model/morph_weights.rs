use thyllore_model_core::MeshMorph;

#[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct MorphWeights {
    pub weights: Vec<f32>,
}

impl MorphWeights {
    pub fn from_defaults(morph: &MeshMorph) -> Self {
        Self {
            weights: morph.default_weights(),
        }
    }
}

#[derive(Clone, Debug, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory)]
#[unrecorded(derived)]
pub struct AppliedMorphWeights {
    pub weights: Vec<f32>,
}
