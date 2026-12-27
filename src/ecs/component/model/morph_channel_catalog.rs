#[derive(Clone, Debug, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct MorphChannelCatalog {
    pub names: Vec<String>,
    pub deforming_channels: Vec<usize>,
}
