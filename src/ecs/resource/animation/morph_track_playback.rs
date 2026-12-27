#[derive(Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct MorphTrackPlayback {
    pub last_time: Option<f32>,
}

crate::startup_resource!(MorphTrackPlayback, Editor);
