use thyllore_anim_core::editable::SourceClipId;
use thyllore_anim_core::BoneId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpringBakeEdit {
    Untouched,
    Edited,
}

/// The clip a spring bake was made from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpringBakeSource {
    Clip(SourceClipId),
    /// The model's own clip of this name, released for a reload; the load that follows brings it back.
    ReleasedModelClip {
        clip_name: String,
    },
}

/// The spring motion of the model entity that carries it, baked into a clip; its springs do not simulate.
#[derive(Clone, Debug)]
pub struct SpringBake {
    pub baked_clip_id: SourceClipId,
    pub source: SpringBakeSource,
    pub baked_bone_ids: Vec<BoneId>,
    pub edit: SpringBakeEdit,
}
