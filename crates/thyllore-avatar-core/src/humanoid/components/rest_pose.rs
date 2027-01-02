#[derive(Clone, Copy, Debug, Default, PartialEq, thyllore_history_core::HeldMemory)]
pub enum RestPose {
    TPose,
    APose,
    #[default]
    Unknown,
}
