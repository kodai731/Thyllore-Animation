use std::collections::HashMap;

use thyllore_anim_core::BoneId;
use thyllore_avatar_core::humanoid::HumanoidMapping;
use thyllore_avatar_core::motion::RetargetContext;

#[derive(Clone, Debug, thyllore_history_core::HeldMemory)]
pub struct HumanoidRig {
    pub confirmed: bool,
    pub mapping: HumanoidMapping,
    pub context: RetargetContext,
    pub track_bones: HashMap<String, BoneId>,
    pub track_names: HashMap<BoneId, String>,
}

/// The humanoid rig of the model entity that carries it, built from the file at `source_model_path`.
#[derive(
    Clone, Debug, Default, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct ModelHumanoidRig {
    pub source_model_path: String,
    pub revision: u64,
    pub rig: Option<HumanoidRig>,
}
