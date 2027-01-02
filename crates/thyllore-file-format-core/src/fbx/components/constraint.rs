use thyllore_anim_core::ConstraintType;

#[derive(Clone, Debug, thyllore_history_core::HeldMemory)]
pub struct LoadedConstraint {
    pub constraint_type: ConstraintType,
    pub priority: u32,
}
