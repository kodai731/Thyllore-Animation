use std::collections::HashMap;

use crate::ecs::world::Entity;
use thyllore_anim_core::spring_bone::SpringSimulation;

#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct SpringBoneState {
    /// The running simulation of every model entity; a model without an entry starts from rest.
    pub simulations: HashMap<Entity, SpringSimulation>,
}

crate::startup_resource!(SpringBoneState, Editor);
