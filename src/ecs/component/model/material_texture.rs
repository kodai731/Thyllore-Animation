/// The texture each material of the model entity that carries it is remapped to, and whether that is saved.
#[derive(Clone, Debug, Default, PartialEq, thyllore_history_core::Recorded)]
pub struct MaterialTextureState {
    pub slots: Vec<MaterialTextureSlot>,
    pub save_state: MaterialTextureSaveState,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterialTextureSlot {
    pub material: String,
    pub texture: Option<String>,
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
