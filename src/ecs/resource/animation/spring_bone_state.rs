use std::collections::HashMap;

use crate::ecs::world::Entity;
use thyllore_anim_core::spring_bone::SpringSimulation;
use thyllore_anim_core::BoneId;

#[derive(Clone, Debug, PartialEq, Default)]
pub enum SpringBoneMode {
    #[default]
    Realtime,
    Baked,
    BakedOverride,
}

#[derive(Clone, Debug, Default)]
pub struct SpringBoneState {
    /// The running simulation of every model entity; a model without an entry starts from rest.
    pub simulations: HashMap<Entity, SpringSimulation>,
    pub mode: SpringBoneMode,
    /// The model entity whose springs the baked clip holds; every other model keeps simulating.
    pub baked_model: Option<Entity>,
    pub baked_clip_source_id: Option<u64>,
    pub baked_bone_ids: Vec<BoneId>,
    pub original_clip_source_id: Option<u64>,
}

impl SpringBoneState {
    pub fn simulates(&self, model_entity: Entity) -> bool {
        match self.mode {
            SpringBoneMode::Realtime => true,
            SpringBoneMode::Baked | SpringBoneMode::BakedOverride => {
                self.baked_model != Some(model_entity)
            }
        }
    }
}

crate::startup_resource!(SpringBoneState, Editor);

#[cfg(test)]
mod tests {
    use super::*;

    const BAKED_MODEL: Entity = 2;
    const OTHER_MODEL: Entity = 5;

    #[test]
    fn a_bake_stops_the_simulation_of_the_baked_model_only() {
        let state = SpringBoneState {
            mode: SpringBoneMode::Baked,
            baked_model: Some(BAKED_MODEL),
            ..SpringBoneState::default()
        };

        assert!(!state.simulates(BAKED_MODEL));
        assert!(state.simulates(OTHER_MODEL));
    }
}
