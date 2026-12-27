#[derive(Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct UpdatePhaseTimings {
    pub stages: Vec<(String, f32)>,
}
