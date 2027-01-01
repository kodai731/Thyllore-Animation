use super::clip::EditableAnimationClip;
use super::keyframe::SourceClipId;

#[derive(Clone, Debug, thyllore_history_core::HeldMemory)]
pub struct SourceClip {
    pub id: SourceClipId,
    /// The one name of the clip: given when the clip is made, the name of its file once it has one.
    pub name: String,
    pub editable_clip: EditableAnimationClip,
    pub ref_count: u32,
}

impl SourceClip {
    pub fn new(id: SourceClipId, name: String, editable_clip: EditableAnimationClip) -> Self {
        Self {
            id,
            name,
            editable_clip,
            ref_count: 0,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn duration(&self) -> f32 {
        self.editable_clip.duration
    }
}
