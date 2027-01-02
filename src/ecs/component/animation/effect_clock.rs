/// The running time of an effect entity. The `time` of its effect component mirrors it every frame, so an
/// undo that puts the component back as it was does not take the time back with it.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    thyllore_history_core::Unrecorded,
    thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct EffectClock {
    pub time: f32,
}
