#![cfg(feature = "ml")]

use thyllore_ml_core::feedback::helm::{EpochDay, TurnId};
use thyllore_vulkan_core::resource::GraphicsResources;

use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
use crate::ecs::resource::{HelmFeedbackRecorder, HelmFeedbackTransport};
use crate::ecs::systems::helm::feedback_consent::{
    clear_feedback_queue, grant_feedback_consent, remove_queued_feedback_turn,
    withdraw_feedback_consent,
};
use crate::ecs::systems::helm::feedback_sending::{
    hold_feedback_requests, start_feedback_sender, stop_feedback_sender,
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

        let mut transport = world.get_resource_mut::<HelmFeedbackTransport>();

        let applied = match *self {
            HelmFeedbackEdit::Grant => grant_feedback_consent(&mut recorder).map(|()| {
                if let Some(transport) = transport.as_deref_mut() {
                    start_feedback_sender(&mut recorder, transport, EpochDay::today());
                }
            }),
            HelmFeedbackEdit::Decline => {
                if let Some(transport) = transport.as_deref_mut() {
                    stop_feedback_sender(transport);
                }
                withdraw_feedback_consent(&mut recorder)
            }
            HelmFeedbackEdit::RemoveQueuedTurn(turn_id) => {
                let _held_requests = transport.as_deref().and_then(hold_feedback_requests);
                remove_queued_feedback_turn(&recorder, turn_id)
            }
            HelmFeedbackEdit::ClearQueue => {
                let _held_requests = transport.as_deref().and_then(hold_feedback_requests);
                clear_feedback_queue(&recorder)
            }
        };
        if let Err(e) = applied {
            log_warn!("helm feedback: edit not applied: {:#}", e);
        }
    }
}
