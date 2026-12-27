use crate::ecs::resource::{ClipDragPreview, ClipDragState};

crate::startup_resource!(TimelineInteractionState, Editor);

#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct TimelineInteractionState {
    pub scrubbing: bool,
    pub dragging_clip: Option<ClipDragState>,
    /// Externally injected preview (batch debug action). Interactive drags
    /// compute their preview from the live mouse position instead.
    pub drag_preview: Option<ClipDragPreview>,
}
