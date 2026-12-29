use std::collections::HashSet;

use crate::ecs::world::Entity;

#[derive(Clone, Debug, Default, PartialEq, thyllore_history_core::Recorded)]
pub struct EntitySelection {
    pub selected_entity: Option<Entity>,
    pub multi_selection: HashSet<Entity>,
    pub selection_anchor: Option<Entity>,
}

crate::startup_resource!(EntitySelection, Editor);
