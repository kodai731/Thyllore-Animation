#[derive(Clone, Debug, Default, PartialEq, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct WeightHeatmapState {
    pub enabled: bool,
}

crate::startup_resource!(WeightHeatmapState, Editor);
