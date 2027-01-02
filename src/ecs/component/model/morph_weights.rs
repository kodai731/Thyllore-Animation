use thyllore_model_core::MeshMorph;

/// The weights the user set. A channel a clip keys shows the clip, except where `clip_override` says so.
#[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct MorphWeights {
    pub weights: Vec<f32>,
    pub clip_override: Option<MorphClipOverride>,
}

/// The channels the user edited at one timeline time, which show their weight there instead of the clip.
#[derive(Clone, Debug, PartialEq, thyllore_history_core::HeldMemory)]
pub struct MorphClipOverride {
    pub time: f32,
    pub channels: Vec<usize>,
}

impl MorphWeights {
    pub fn from_defaults(morph: &MeshMorph) -> Self {
        Self {
            weights: morph.default_weights(),
            clip_override: None,
        }
    }

    pub fn channels_overriding_clip_at(&self, time: f32) -> &[usize] {
        match &self.clip_override {
            Some(clip_override) if clip_override.time == time => &clip_override.channels,
            _ => &[],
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
