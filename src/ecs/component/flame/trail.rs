use thyllore_effect_core::flame::{
    FadingFlameTrail, FlameTrailState, FLAME_TRAIL_DEFAULT_FADE_SECONDS,
};

/// What the user sets of a flame's trail.
#[derive(Clone, Copy, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct FlameTrail {
    pub enabled: bool,
    pub fade_seconds: f32,
}

impl Default for FlameTrail {
    fn default() -> Self {
        Self {
            enabled: false,
            fade_seconds: FLAME_TRAIL_DEFAULT_FADE_SECONDS,
        }
    }
}

/// The samples a flame's trail holds while it runs, so an undo that puts `FlameTrail` back as it was
/// does not take the trail back with it.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    thyllore_history_core::Unrecorded,
    thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct FlameTrailRun {
    pub state: FlameTrailState,
    pub last_timeline_time: Option<f32>,
}

impl FlameTrailRun {
    pub fn fading_with<'a>(&'a self, trail: &FlameTrail) -> Option<FadingFlameTrail<'a>> {
        trail.enabled.then_some(FadingFlameTrail {
            samples: &self.state.samples,
            fade_seconds: trail.fade_seconds,
        })
    }
}
