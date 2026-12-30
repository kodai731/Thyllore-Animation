#[derive(Clone, Debug, PartialEq, thyllore_history_core::HeldMemory)]
pub struct BoneInput {
    pub name: String,
    pub parent: Option<usize>,
    pub rest_position: [f32; 3],
}
