use thyllore_anim_core::BoneId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HeatmapApplication {
    NotApplied,
    Applied(Option<BoneId>),
}

#[derive(Clone, Debug, PartialEq, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct WeightHeatmapState {
    pub enabled: bool,
    /// `None` while some mesh may carry the colors of another application.
    last_applied: Option<HeatmapApplication>,
}

impl Default for WeightHeatmapState {
    fn default() -> Self {
        Self {
            enabled: false,
            last_applied: Some(HeatmapApplication::NotApplied),
        }
    }
}

crate::startup_resource!(WeightHeatmapState, Editor);

impl WeightHeatmapState {
    pub fn last_applied(&self) -> Option<&HeatmapApplication> {
        self.last_applied.as_ref()
    }

    pub fn set_last_applied(&mut self, state: HeatmapApplication) {
        self.last_applied = Some(state);
    }

    /// A mesh joined the scene with the vertex colors it left with.
    pub fn forget_last_applied(&mut self) {
        self.last_applied = None;
    }
}
