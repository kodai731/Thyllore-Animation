#![cfg(feature = "ml")]

use std::rc::Rc;

use thyllore_ml_core::feedback::helm::{ConsentState, QueuedTurn, CONSENT_TEXT_JA};
use thyllore_vulkan_core::resource::GraphicsResources;

use super::consent_notice::{consent_text_groups, draw_consent_clauses};
use super::state::{read_current_queue, FeedbackWindowState};
use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
use crate::ecs::resource::HelmFeedbackRecorder;
use crate::ecs::systems::phases::event_dispatch::ml::helm_feedback::HelmFeedbackEdit;
use crate::ecs::world::World;
use crate::hooks::ui_window::init_window_state;
use crate::platform::ui::form_window::{rows_section, FormPlacement, FormWindow};
use crate::platform::ui::ui_rows::UiRow;

const WINDOW_SIZE: [f32; 2] = [480.0, 560.0];
const CONSENT_TEXT_GROUP_TITLE: &str = "同意の文面";
const DELETE_ALL_LABEL: &str = "全て消す";
const UTTERANCE_NOT_RECORDED: &str = "(本文なし)";
const NOTHING_IS_SENT_NOTE: &str = "このビルドは送信しません。記録はこの PC に残ります。";

#[derive(Clone, Debug)]
struct FeedbackSettingsView {
    cooperates: bool,
    queued: Rc<Vec<QueuedTurn>>,
    deletes_all: bool,
}

fn queued_utterance(view: &FeedbackSettingsView, index: usize) -> &str {
    view.queued[index]
        .utterance
        .as_deref()
        .unwrap_or(UTTERANCE_NOT_RECORDED)
}

fn remove_queued_turn(view: &FeedbackSettingsView, index: usize) -> Box<dyn UiCommand> {
    Box::new(HelmFeedbackEdit::RemoveQueuedTurn(
        view.queued[index].turn_id.clone(),
    ))
}

fn draw_queue_summary(ui: &imgui::Ui, _: &World, view: &FeedbackSettingsView) {
    ui.text_wrapped(NOTHING_IS_SENT_NOTE);
    ui.text(format!("未送信の記録: {} 件", view.queued.len()));
}

fn feedback_settings_rows() -> Vec<UiRow<FeedbackSettingsView>> {
    let mut rows = vec![
        UiRow::Heading(CONSENT_TEXT_JA.title),
        UiRow::Switch {
            label: CONSENT_TEXT_JA.accept,
            get: |view: &FeedbackSettingsView| view.cooperates,
            set: |view, cooperates| view.cooperates = cooperates,
        },
        UiRow::Canvas(draw_queue_summary),
        UiRow::Entries {
            count: |view| view.queued.len(),
            text: queued_utterance,
            remove: remove_queued_turn,
        },
        UiRow::Apply {
            label: DELETE_ALL_LABEL,
            enabled: |_, view| !view.queued.is_empty(),
            apply: |view| view.deletes_all = true,
        },
        UiRow::Group {
            title: CONSENT_TEXT_GROUP_TITLE.into(),
            initially_open: false,
            rows: vec![UiRow::Canvas(|ui, _, _| {
                draw_consent_clauses(ui, &CONSENT_TEXT_JA)
            })],
        },
    ];
    rows.extend(consent_text_groups());
    rows
}

fn commit_feedback_settings(
    world: &World,
    shown: &FeedbackSettingsView,
    view: &FeedbackSettingsView,
) {
    if view.cooperates != shown.cooperates {
        world.send_command(if view.cooperates {
            HelmFeedbackEdit::Grant
        } else {
            HelmFeedbackEdit::Decline
        });
    }
    if view.deletes_all {
        world.send_command(HelmFeedbackEdit::ClearQueue);
    }
}

fn close_feedback_window(world: &World) {
    world.resource_mut::<FeedbackWindowState>().is_open = false;
}

fn feedback_window_form(
    world: &World,
    _: &AssetStorage,
    _: &GraphicsResources,
) -> Option<FormWindow> {
    let view = {
        let mut window_state = world.resource_mut::<FeedbackWindowState>();
        if !window_state.is_open {
            return None;
        }
        let recorder = world.get_resource::<HelmFeedbackRecorder>()?;

        FeedbackSettingsView {
            cooperates: recorder.consent.state() == ConsentState::Granted,
            queued: read_current_queue(&mut window_state.queue, &recorder.paths.queue),
            deletes_all: false,
        }
    };

    Some(FormWindow {
        title: "Helm Feedback",
        placement: FormPlacement::Floating {
            initial_size: WINDOW_SIZE,
            on_close: close_feedback_window,
        },
        sections: vec![rows_section(
            feedback_settings_rows(),
            view,
            commit_feedback_settings,
        )],
    })
}

crate::ui_window!(
    "helm_feedback",
    Floating,
    11,
    init = init_window_state::<FeedbackWindowState>,
    form = feedback_window_form
);

#[cfg(test)]
mod tests {
    use thyllore_ml_core::feedback::helm::TurnId;

    use super::*;
    use crate::ecs::events::UiCommandQueue;
    use crate::platform::ui::ui_rows::{find_duplicate_labels, visible_labels};

    fn view_with(utterances: &[Option<&str>]) -> FeedbackSettingsView {
        let queued = utterances
            .iter()
            .map(|utterance| QueuedTurn {
                turn_id: TurnId::generate(),
                utterance: utterance.map(str::to_string),
                line: String::new(),
            })
            .collect();

        FeedbackSettingsView {
            cooperates: true,
            queued: Rc::new(queued),
            deletes_all: false,
        }
    }

    fn count_commands_sent(shown: &FeedbackSettingsView, view: &FeedbackSettingsView) -> usize {
        let mut world = World::new();
        world.insert_resource(UiCommandQueue::default());

        commit_feedback_settings(&world, shown, view);

        let count = world.resource_mut::<UiCommandQueue>().drain().count();
        count
    }

    #[test]
    fn the_settings_show_one_switch_and_the_delete_all_button() {
        let rows = feedback_settings_rows();

        assert_eq!(
            visible_labels(&rows),
            [CONSENT_TEXT_JA.accept, DELETE_ALL_LABEL]
        );
        assert!(find_duplicate_labels(&rows).is_empty());
    }

    #[test]
    fn an_untouched_window_sends_nothing() {
        let shown = view_with(&[Some("play")]);
        assert_eq!(count_commands_sent(&shown, &shown), 0);
    }

    #[test]
    fn switching_and_deleting_all_send_one_command_each() {
        let shown = view_with(&[Some("play")]);
        let interactions = [
            FeedbackSettingsView {
                cooperates: false,
                ..shown.clone()
            },
            FeedbackSettingsView {
                deletes_all: true,
                ..shown.clone()
            },
        ];

        for view in &interactions {
            assert_eq!(count_commands_sent(&shown, view), 1);
        }
    }

    #[test]
    fn a_turn_without_its_text_is_still_listed() {
        let view = view_with(&[Some("play"), None]);

        assert_eq!(queued_utterance(&view, 0), "play");
        assert_eq!(queued_utterance(&view, 1), UTTERANCE_NOT_RECORDED);
    }

    #[test]
    fn closing_the_window_clears_its_open_state() {
        let mut world = World::new();
        world.insert_resource(FeedbackWindowState {
            is_open: true,
            ..FeedbackWindowState::default()
        });

        close_feedback_window(&world);

        assert!(!world.resource::<FeedbackWindowState>().is_open);
    }
}
