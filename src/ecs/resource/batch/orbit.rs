use glam::Vec3;
#[derive(Clone, Debug, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct BatchEffectOrbit {
    pub radius: f32,
    pub period_seconds: f32,
    pub initial: Option<Vec3>,
}
