use serde::{Deserialize, Serialize};

use super::curve::PropertyCurve;

#[derive(PartialEq, Clone, Debug, Serialize, Deserialize, thyllore_history_core::HeldMemory)]
pub struct MorphTrack {
    pub source_mesh: String,
    pub channel: String,
    pub curve: PropertyCurve,
}

#[derive(Clone, Debug)]
pub struct MorphTrackSample {
    pub source_mesh: String,
    pub channel: String,
    pub weight: f32,
}
