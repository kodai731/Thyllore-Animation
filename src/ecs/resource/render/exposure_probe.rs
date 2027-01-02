/// Requests the exposure probe (`log/exposure/probe_<capture>.json`, overwritten per run) at the
/// capture frame (`dump_exposure`).
#[derive(Default, Clone, Debug, PartialEq, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct ExposureProbeCapture;
