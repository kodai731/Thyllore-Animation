use std::collections::hash_map::Entry;
use std::collections::HashMap;

use crate::ecs::component::SpringBoneSetup;
use crate::ecs::world::Entity;
use thyllore_anim_core::spring_bone::SpringSimulation;

/// A simulation with the setup it was initialized from; it is stale once the model's setup differs.
#[derive(Clone, Debug)]
pub struct RunningSpringSimulation {
    pub setup: SpringBoneSetup,
    pub simulation: SpringSimulation,
}

#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct SpringBoneState {
    /// The running simulation of every model entity; a model without an entry starts from rest.
    pub simulations: HashMap<Entity, RunningSpringSimulation>,
}

impl SpringBoneState {
    /// The model's simulation of `setup`, started by `initialize` when none runs or the running one is stale.
    pub fn simulation_of(
        &mut self,
        model_entity: Entity,
        setup: &SpringBoneSetup,
        initialize: impl FnOnce() -> SpringSimulation,
    ) -> &mut SpringSimulation {
        let start = || RunningSpringSimulation {
            setup: setup.clone(),
            simulation: initialize(),
        };

        match self.simulations.entry(model_entity) {
            Entry::Vacant(vacant) => &mut vacant.insert(start()).simulation,
            Entry::Occupied(occupied) => {
                let running = occupied.into_mut();
                if running.setup != *setup {
                    *running = start();
                }
                &mut running.simulation
            }
        }
    }
}

crate::startup_resource!(SpringBoneState, Editor);

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: Entity = 7;

    fn simulation_at_frame(frame_count: u32) -> SpringSimulation {
        SpringSimulation {
            frame_count,
            ..SpringSimulation::default()
        }
    }

    #[test]
    fn simulation_keeps_running_while_the_setup_stays_as_it_was_initialized() {
        let mut state = SpringBoneState::default();
        let setup = SpringBoneSetup::default();
        state.simulation_of(MODEL, &setup, || simulation_at_frame(3));

        let simulation = state.simulation_of(MODEL, &setup, || simulation_at_frame(0));

        assert_eq!(simulation.frame_count, 3);
    }

    #[test]
    fn simulation_of_another_setup_starts_over() {
        let mut state = SpringBoneState::default();
        let setup = SpringBoneSetup::default();
        state.simulation_of(MODEL, &setup, || simulation_at_frame(3));
        let edited_setup = SpringBoneSetup {
            next_chain_id: setup.next_chain_id + 1,
            ..setup.clone()
        };

        let simulation = state.simulation_of(MODEL, &edited_setup, || simulation_at_frame(0));

        assert_eq!(simulation.frame_count, 0);
    }
}
