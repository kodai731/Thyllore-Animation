/// The texture each material of the model entity that carries it is remapped to.
#[derive(Clone, Debug, Default, PartialEq, thyllore_history_core::Recorded)]
pub struct MaterialTextureState {
    pub slots: Vec<MaterialTextureSlot>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterialTextureSlot {
    pub material: String,
    pub texture: Option<String>,
}

/// The slots as the remap file beside the model holds them, and why the last save did not reach it.
#[derive(Clone, Debug, Default, PartialEq, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct SavedMaterialTextures {
    pub slots: Vec<MaterialTextureSlot>,
    pub save_failure: Option<String>,
}

impl SavedMaterialTextures {
    /// How `edited` stands against the file.
    pub fn save_state(&self, edited: &MaterialTextureState) -> MaterialTextureSaveState {
        match &self.save_failure {
            Some(reason) => MaterialTextureSaveState::SaveFailed {
                reason: reason.clone(),
            },
            None if self.slots == edited.slots => MaterialTextureSaveState::Saved,
            None => MaterialTextureSaveState::Edited,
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
