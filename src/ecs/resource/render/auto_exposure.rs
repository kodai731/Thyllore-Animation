pub use thyllore_render_core::AutoExposure;

crate::scene_resource!(AutoExposure);
crate::startup_resource!(AutoExposure, PostProcessing);

/// The manual exposure that auto exposure replaced, put back when auto exposure turns off.
#[derive(Clone, Copy, Debug, Default, PartialEq, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct ReplacedManualExposure {
    pub exposure_value: Option<f32>,
}

crate::startup_resource!(ReplacedManualExposure, PostProcessing);
