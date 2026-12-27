#[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct FlameTrail {
    pub state: thyllore_effect_core::flame::FlameTrailState,
    pub last_timeline_time: Option<f32>,
}

impl Default for FlameTrail {
    fn default() -> Self {
        Self {
            state: thyllore_effect_core::flame::FlameTrailState::default(),
            last_timeline_time: None,
        }
    }
}
