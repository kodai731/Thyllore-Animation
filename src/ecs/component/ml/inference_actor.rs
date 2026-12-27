use thyllore_ml_core::{InferenceActorId, InferenceModelKind};

#[derive(Clone, Debug, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct InferenceActorSetup {
    pub actor_id: InferenceActorId,
    pub model_path: String,
    pub model_kind: InferenceModelKind,
    pub enabled: bool,
}
