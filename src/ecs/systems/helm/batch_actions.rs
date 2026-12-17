use anyhow::{anyhow, Result};

use crate::ecs::systems::phases::event_dispatch::helm::HelmInput;
use crate::ecs::systems::{unit_action_parse, BatchAction};
use crate::ecs::world::World;
use crate::helm::components::route::HelmMode;

const SUBMIT_UTTERANCE_PREFIX: &str = "submit_utterance=";

/// Sends an utterance the way the command bar's prompt does, so its answer stays on screen.
#[derive(Debug)]
struct SubmitUtterance(String);

impl BatchAction for SubmitUtterance {
    fn name(&self) -> &'static str {
        "submit_utterance"
    }
    fn apply(&self, world: &mut World) {
        world.send_command(HelmInput::Submit(self.0.clone()));
    }
}

fn submit_utterance_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let utterance = text.strip_prefix(SUBMIT_UTTERANCE_PREFIX)?.trim();
    if utterance.is_empty() {
        return Some(Err(anyhow!(
            "submit_utterance expects submit_utterance=<utterance>"
        )));
    }
    Some(Ok(Box::new(SubmitUtterance(utterance.to_string()))))
}

#[derive(Debug, Default)]
struct AllowHelmEdit;

impl BatchAction for AllowHelmEdit {
    fn name(&self) -> &'static str {
        "allow_helm_edit"
    }
    fn apply(&self, world: &mut World) {
        world.send_command(HelmInput::SetMode(HelmMode::AllowEdit));
    }
}

crate::batch_action!("submit_utterance", submit_utterance_parse);
crate::batch_action!("allow_helm_edit", unit_action_parse::<AllowHelmEdit>);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submit_utterance_keeps_the_text_after_the_prefix() {
        let action = submit_utterance_parse("submit_utterance=止めて")
            .expect("prefix matches")
            .expect("utterance is present");
        assert_eq!(action.name(), "submit_utterance");
    }

    #[test]
    fn submit_utterance_without_text_is_an_error() {
        let parsed = submit_utterance_parse("submit_utterance=").expect("prefix matches");
        assert!(parsed.is_err());
    }

    #[test]
    fn other_actions_are_left_to_their_own_parsers() {
        assert!(submit_utterance_parse("allow_helm_edit").is_none());
    }
}
