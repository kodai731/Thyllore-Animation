use thyllore_anim_core::{ConstraintId, ConstraintType};

#[derive(Clone, Debug, PartialEq, thyllore_history_core::HeldMemory)]
pub struct ConstraintEntry {
    pub id: ConstraintId,
    pub constraint: ConstraintType,
    pub priority: u32,
}

#[derive(Clone, Debug, Default, PartialEq, thyllore_history_core::Recorded)]
pub struct ConstraintSet {
    pub constraints: Vec<ConstraintEntry>,
    pub next_id: ConstraintId,
}

impl ConstraintSet {
    pub fn new() -> Self {
        Self {
            constraints: Vec::new(),
            next_id: 1,
        }
    }
}
