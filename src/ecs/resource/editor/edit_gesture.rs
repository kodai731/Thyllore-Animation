use thyllore_history_core::GestureId;

/// Which user interaction the edits of this frame belong to: the edits made while the pointer stays
/// pressed are one gesture, and every other edit is its own.
#[derive(Clone, Copy, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(transient)]
pub struct EditGesture {
    pub current: GestureId,
    pub is_continuing: bool,
    pub was_pointer_held: bool,
}

crate::startup_resource!(EditGesture, Editor);
