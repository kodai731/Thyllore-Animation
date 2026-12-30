/// Per-frame accumulation state for temporal history reuse. Lives outside
/// `WaterTorusEffect` so the appearance snapshot comparison never has to strip
/// per-frame fields.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    thyllore_history_core::Unrecorded,
    thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct WaterTemporalAccum {
    pub weight: f32,
    pub frame_index: u64,
    pub history_invalidated: bool,
}
