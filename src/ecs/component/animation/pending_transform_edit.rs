use crate::ecs::world::Transform;

/// A user edit of an animation-driven entity that is not keyed yet; it replaces the curve sample.
#[derive(Clone, Debug)]
pub struct PendingTransformEdit(pub Transform);
