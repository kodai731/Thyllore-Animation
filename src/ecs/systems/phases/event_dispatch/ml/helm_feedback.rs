#![cfg(feature = "ml")]

use thyllore_ml_core::feedback::helm::TurnId;
use thyllore_vulkan_core::resource::GraphicsResources;

use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
use crate::ecs::resource::HelmFeedbackRecorder;
use crate::ecs::systems::helm::feedback_consent::{
    clear_feedback_queue, grant_feedback_consent, remove_queued_feedback_turn,
    withdraw_feedback_consent,
};
use crate::ecs::world::World;

#[derive(Clone, Debug)]
pub enum HelmFeedbackEdit {
    Grant,
    Decline,
    RemoveQueuedTurn(TurnId),
    ClearQueue,
}

impl UiCommand for HelmFeedbackEdit {
    fn apply(self: Box<Self>, world: &mut World, _: &mut AssetStorage, _: &GraphicsResources) {
        let Some(mut recorder) = world.get_resource_mut::<HelmFeedbackRecorder>() else {
            return;
        };

        let applied = match *self {
            HelmFeedbackEdit::Grant => grant_feedback_consent(&mut recorder),
            HelmFeedbackEdit::Decline => withdraw_feedback_consent(&mut recorder),
            HelmFeedbackEdit::RemoveQueuedTurn(turn_id) => {
                remove_queued_feedback_turn(&recorder, turn_id)
            }
            HelmFeedbackEdit::ClearQueue => clear_feedback_queue(&recorder),
        };
        if let Err(e) = applied {
            log_warn!("helm feedback: edit not applied: {:#}", e);
        }
    }
}
