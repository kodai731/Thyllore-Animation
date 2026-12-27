/// Requests the lightning debug dump under `log/lightning/` at the capture frame
/// (`dump_lightning_debug`).
#[derive(Default, Clone, Debug, PartialEq, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct LightningDebugCapture;
