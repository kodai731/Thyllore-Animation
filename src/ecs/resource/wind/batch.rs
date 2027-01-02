/// Requests the wind debug dump under `log/wind/` at the capture frame (`dump_wind_debug`).
#[derive(Default, Clone, Debug, PartialEq, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct WindDebugCapture;
