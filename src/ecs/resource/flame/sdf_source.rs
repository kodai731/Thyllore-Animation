/// The flame SDF file requested at startup; the flame reads it when it builds its SDF texture.
#[derive(Clone, Debug, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct FlameSdfSource {
    pub path: String,
}
