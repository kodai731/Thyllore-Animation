use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use crate::ecs::component::SpringBoneSetup;
use crate::ecs::world::Entity;
use thyllore_anim_core::spring_bone::SpringSimulation;
use thyllore_anim_core::Skeleton;

/// A simulation with the setup and the skeleton it was initialized from; it is stale once either differs.
#[derive(Clone, Debug)]
pub struct RunningSpringSimulation {
    pub setup: SpringBoneSetup,
    pub skeleton: Skeleton,
    pub simulation: SpringSimulation,
}

impl RunningSpringSimulation {
    fn is_built_from(&self, setup: &SpringBoneSetup, skeleton: &Skeleton) -> bool {
        self.setup == *setup && self.skeleton == *skeleton
    }
}

/// Nothing resets a simulation: the state compares what each one was initialized from and drops the
/// simulations of the models that are no longer simulated.
#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct SpringBoneState {
    /// The running simulation of every model entity; a model without an entry starts from rest.
    pub simulations: HashMap<Entity, RunningSpringSimulation>,
}

impl SpringBoneState {
    /// The model's simulation of `setup` on `skeleton`, started by `initialize` when none runs or the
    /// running one is stale.
    pub fn simulation_of(
        &mut self,
        model_entity: Entity,
        setup: &SpringBoneSetup,
        skeleton: &Skeleton,
        initialize: impl FnOnce() -> SpringSimulation,
    ) -> &mut SpringSimulation {
        let start = || RunningSpringSimulation {
            setup: setup.clone(),
            skeleton: skeleton.clone(),
            simulation: initialize(),
        };

        match self.simulations.entry(model_entity) {
            Entry::Vacant(vacant) => &mut vacant.insert(start()).simulation,
            Entry::Occupied(occupied) => {
                let running = occupied.into_mut();
                if !running.is_built_from(setup, skeleton) {
                    *running = start();
                }
                &mut running.simulation
            }
        }
    }

    /// A model that left the scene, lost its setup or plays a bake starts from rest when it simulates again.
    pub fn keep_simulations_of(&mut self, simulated_models: &HashSet<Entity>) {
        self.simulations
            .retain(|model_entity, _| simulated_models.contains(model_entity));
    }
}

crate::startup_resource!(SpringBoneState, Editor);

#[cfg(test)]
mod tests {
    use super::*;
    use thyllore_anim_core::Bone;

    const MODEL: Entity = 7;

    fn simulation_at_frame(frame_count: u32) -> SpringSimulation {
        SpringSimulation {
            frame_count,
            ..SpringSimulation::default()
        }
    }

    fn running_state(setup: &SpringBoneSetup, skeleton: &Skeleton) -> SpringBoneState {
        let mut state = SpringBoneState::default();
        state.simulation_of(MODEL, setup, skeleton, || simulation_at_frame(3));
        state
    }

    #[test]
    fn simulation_keeps_running_while_its_setup_and_skeleton_stay_as_it_was_initialized() {
        let (setup, skeleton) = (SpringBoneSetup::default(), Skeleton::default());
        let mut state = running_state(&setup, &skeleton);

        let simulation = state.simulation_of(MODEL, &setup, &skeleton, || simulation_at_frame(0));

        assert_eq!(simulation.frame_count, 3);
    }

    #[test]
    fn simulation_of_another_setup_starts_over() {
        let (setup, skeleton) = (SpringBoneSetup::default(), Skeleton::default());
        let mut state = running_state(&setup, &skeleton);
        let edited_setup = SpringBoneSetup {
            next_chain_id: setup.next_chain_id + 1,
            ..setup.clone()
        };

        let simulation =
            state.simulation_of(MODEL, &edited_setup, &skeleton, || simulation_at_frame(0));

        assert_eq!(simulation.frame_count, 0);
    }

    #[test]
    fn simulation_on_an_edited_skeleton_starts_over() {
        let (setup, skeleton) = (SpringBoneSetup::default(), Skeleton::default());
        let mut state = running_state(&setup, &skeleton);
        let edited_skeleton = Skeleton {
            bones: vec![Bone::default()],
            ..skeleton.clone()
        };

        let simulation =
            state.simulation_of(MODEL, &setup, &edited_skeleton, || simulation_at_frame(0));

        assert_eq!(simulation.frame_count, 0);
    }

    #[test]
    fn model_that_is_no_longer_simulated_starts_from_rest_when_it_simulates_again() {
        let (setup, skeleton) = (SpringBoneSetup::default(), Skeleton::default());
        let mut state = running_state(&setup, &skeleton);

        state.keep_simulations_of(&HashSet::new());
        let simulation = state.simulation_of(MODEL, &setup, &skeleton, || simulation_at_frame(0));

        assert_eq!(simulation.frame_count, 0);
    }
}
