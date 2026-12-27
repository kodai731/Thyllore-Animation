/// The part of the memory the undo history may keep alive: one over `divisor` of the physical RAM, and of
/// the device memory budget while that much is free.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct HistoryMemoryShare {
    pub divisor: u64,
}

crate::startup_resource!(HistoryMemoryShare, Editor);

impl Default for HistoryMemoryShare {
    fn default() -> Self {
        Self { divisor: 8 }
    }
}
