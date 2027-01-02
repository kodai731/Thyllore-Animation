use crate::ecs::world::Transform;

/// A user edit of an animation-driven entity that is not keyed yet; it replaces the curve sample.
#[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
pub struct PendingTransformEdit(pub Transform);

/// The entity's `Transform` is the pending edit the animation phase wrote in a frame that evaluated no
/// pose for it; once the edit is gone, the entity takes its rest transform.
#[derive(
    Clone, Debug, Default, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct PosedByPendingEdit;
