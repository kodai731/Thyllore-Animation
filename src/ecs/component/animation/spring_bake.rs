use thyllore_anim_core::editable::SourceClipId;
use thyllore_anim_core::BoneId;

/// The clip a spring bake was made from.
#[derive(Clone, Debug, PartialEq, Eq, thyllore_history_core::HeldMemory)]
pub enum SpringBakeSource {
    Clip(SourceClipId),
    /// The model's own clip at this place among those of its name, released for a reload; the load
    /// that follows brings it back.
    ReleasedModelClip {
        clip_name: String,
        same_name_position: usize,
    },
}

/// The spring motion of the model entity that carries it, baked into a clip; its springs do not simulate.
#[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct SpringBake {
    pub baked_clip_id: SourceClipId,
    pub source: SpringBakeSource,
    pub baked_bone_ids: Vec<BoneId>,
}
