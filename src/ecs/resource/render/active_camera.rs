use crate::ecs::world::Entity;

#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub struct ActiveCamera(pub Option<Entity>);
