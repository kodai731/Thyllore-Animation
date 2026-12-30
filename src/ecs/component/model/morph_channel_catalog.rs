#[derive(Clone, Debug, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory)]
#[unrecorded(derived)]
pub struct MorphChannelCatalog {
    pub names: Vec<String>,
    pub deforming_channels: Vec<usize>,
}
