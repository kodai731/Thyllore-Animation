use thyllore_anim_core::BoneId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeatmapApplication {
    NotApplied,
    Applied(Option<BoneId>),
}

impl Default for HeatmapApplication {
    fn default() -> Self {
        Self::NotApplied
    }
}

#[derive(Clone, Debug, Default, PartialEq, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct WeightHeatmapState {
    pub enabled: bool,
    last_applied: HeatmapApplication,
}

crate::startup_resource!(WeightHeatmapState, Editor);

impl WeightHeatmapState {
    pub fn last_applied(&self) -> &HeatmapApplication {
        &self.last_applied
    }

    pub fn set_last_applied(&mut self, state: HeatmapApplication) {
        self.last_applied = state;
    }
}
