use thyllore_anim_core::editable::EditableAnimationClip;

/// A clip with the name its animation takes in the exported file.
#[derive(Clone, Debug)]
pub struct ExportedClip {
    pub name: String,
    pub clip: EditableAnimationClip,
}
