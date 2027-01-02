#![cfg(feature = "ml")]

use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
use crate::ecs::resource::HelmState;
use crate::ecs::world::World;
use crate::helm::components::route::{HelmMode, Route};
use crate::helm::components::turn_fact::HelmFact;
use thyllore_vulkan_core::resource::GraphicsResources;

#[derive(Clone, Debug, thyllore_history_core::EditLabel)]
pub enum HelmInput {
    Submit(String),
    Confirm(bool),
    Clarify(Route),
    Correct(Route),
    SetMode(HelmMode),
    AskAgainNextTime,
}

impl UiCommand for HelmInput {
    fn apply(self: Box<Self>, world: &mut World, _: &mut AssetStorage, _: &GraphicsResources) {
        let mut state = world.resource_mut::<HelmState>();
        match *self {
            HelmInput::Submit(utterance) => state.submitted_utterance = Some(utterance),
            HelmInput::Confirm(response) => state.confirm_response = Some(response),
            HelmInput::Clarify(route) => state.clarify_choice = Some(route),
            HelmInput::Correct(route) => state.correction_choice = Some(route),
            HelmInput::SetMode(mode) => state.mode = mode,
            HelmInput::AskAgainNextTime => {
                if let Some(normalized) = state.last_utterance.clone() {
                    state.forget_reading(&normalized);
                }
                state.answered_from_memory = false;

                let conditions = state.judging_conditions();
                state.facts.push(HelmFact::ReadingForgotten { conditions });
            }
        }
    }
}
