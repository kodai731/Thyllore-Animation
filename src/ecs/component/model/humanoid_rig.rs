use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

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
    /// Names this build of the rig among every rig built in the run; see `allocate_rig_revision`.
    pub revision: u64,
    pub rig: Option<HumanoidRig>,
}

static NEXT_RIG_REVISION: AtomicU64 = AtomicU64::new(1);

/// A revision no rig had before, so a rig built again for an entity never passes for the one it replaced.
pub fn allocate_rig_revision() -> u64 {
    NEXT_RIG_REVISION.fetch_add(1, Ordering::Relaxed)
}
