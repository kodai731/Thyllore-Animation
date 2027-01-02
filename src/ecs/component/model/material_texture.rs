/// The texture each material of the model entity that carries it is remapped to.
#[derive(Clone, Debug, Default, PartialEq, thyllore_history_core::Recorded)]
pub struct MaterialTextureState {
    pub slots: Vec<MaterialTextureSlot>,
}

#[derive(Clone, Debug, PartialEq, thyllore_history_core::HeldMemory)]
pub struct MaterialTextureSlot {
    pub material: String,
    pub texture: Option<String>,
}

/// The slots as the remap file beside the model holds them, and the last save that did not reach it.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    thyllore_history_core::Unrecorded,
    thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct SavedMaterialTextures {
    pub slots: Vec<MaterialTextureSlot>,
    pub failed_save: Option<FailedMaterialTextureSave>,
}

/// A save that did not reach the file: the slots it tried to write and why it failed.
#[derive(Clone, Debug, PartialEq, thyllore_history_core::HeldMemory)]
pub struct FailedMaterialTextureSave {
    pub slots: Vec<MaterialTextureSlot>,
    pub reason: String,
}

impl SavedMaterialTextures {
    /// How `edited` stands against the file.
    pub fn save_state(&self, edited: &MaterialTextureState) -> MaterialTextureSaveState {
        match &self.failed_save {
            Some(failed) if failed.slots == edited.slots => MaterialTextureSaveState::SaveFailed {
                reason: failed.reason.clone(),
            },
            _ if self.slots == edited.slots => MaterialTextureSaveState::Saved,
            _ => MaterialTextureSaveState::Edited,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum MaterialTextureSaveState {
    #[default]
    Saved,
    Edited,
    SaveFailed {
        reason: String,
    },
}
