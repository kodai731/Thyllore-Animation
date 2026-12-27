use super::BatchAnimEdit;

#[derive(Clone, Debug, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct PendingBatchAnimEdits {
    pub edits: Vec<BatchAnimEdit>,
}
