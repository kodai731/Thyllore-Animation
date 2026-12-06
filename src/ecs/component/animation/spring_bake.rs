use thyllore_anim_core::editable::SourceClipId;
use thyllore_anim_core::BoneId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpringBakeEdit {
    Untouched,
    Edited,
}

/// The spring motion of the model entity that carries it, baked into a clip; its springs do not simulate.
#[derive(Clone, Debug)]
pub struct SpringBake {
    pub baked_clip_id: SourceClipId,
    pub original_clip_id: SourceClipId,
    pub baked_bone_ids: Vec<BoneId>,
    pub edit: SpringBakeEdit,
}
