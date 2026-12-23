#![cfg(feature = "ml")]

use std::rc::Rc;

use thyllore_ml_core::feedback::helm::{ConsentState, QueuedTurn, CONSENT_TEXT_JA};
use thyllore_vulkan_core::resource::GraphicsResources;

use super::consent_notice::{consent_text_groups, draw_consent_clauses};
use super::state::{read_current_queue, FeedbackWindowState};
use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
use crate::ecs::resource::{HelmFeedbackRecorder, HelmFeedbackTransport, SendDestination};
use crate::ecs::systems::phases::event_dispatch::ml::helm_feedback::HelmFeedbackEdit;
use crate::ecs::world::World;
use crate::hooks::ui_window::init_window_state;
use crate::ml::{SendFailure, SendReport, SentTurns};
use crate::platform::ui::form_window::{rows_section, FormPlacement, FormWindow};
use crate::platform::ui::ui_rows::UiRow;

const WINDOW_SIZE: [f32; 2] = [480.0, 560.0];
const CONSENT_TEXT_GROUP_TITLE: &str = "同意の文面";
const DELETE_ALL_LABEL: &str = "全て消す";
const UTTERANCE_NOT_RECORDED: &str = "(本文なし)";
const NO_DESTINATION_NOTE: &str = "このビルドは送り先を持ちません。記録はこの PC に残ります。";
const STOPPED_AT_STARTUP_NOTE: &str =
    "起動時の指定で送信を止めています。記録はこの PC に残ります。";
const WAITING_FOR_CONSENT_NOTE: &str = "同意があるまで、記録も送信もしません。";
const NOTHING_SENT_YET_NOTE: &str = "この起動ではまだ送信していません。";

/// Whether the queued turns leave this machine, and how the last attempt went.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SendStatus {
    NoDestination,
    StoppedAtStartup,
    WaitingForConsent,
    Sending(SendReport),
}

#[derive(Clone, Debug)]
struct FeedbackSettingsView {
    cooperates: bool,
    withdrawal_failure: Option<String>,
    send_status: SendStatus,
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

fn read_send_status(transport: Option<&HelmFeedbackTransport>) -> SendStatus {
    let Some(transport) = transport else {
        return SendStatus::NoDestination;
    };

    match (&transport.destination, &transport.sender) {
        (SendDestination::Missing, _) => SendStatus::NoDestination,
        (SendDestination::StoppedAtStartup, _) => SendStatus::StoppedAtStartup,
        (SendDestination::Ready(_), None) => SendStatus::WaitingForConsent,
        (SendDestination::Ready(_), Some(sender)) => SendStatus::Sending(sender.report()),
    }
}

fn describe_sent_turns(sent: SentTurns) -> String {
    let calendar_number = sent.day.calendar_number();
    format!(
        "最後の送信: {:04}-{:02}-{:02} に {} 件",
        calendar_number / 10_000,
        calendar_number / 100 % 100,
        calendar_number % 100,
        sent.turn_count
    )
}

fn describe_send_status(status: &SendStatus) -> Vec<String> {
    let report = match status {
        SendStatus::NoDestination => return vec![NO_DESTINATION_NOTE.to_string()],
        SendStatus::StoppedAtStartup => return vec![STOPPED_AT_STARTUP_NOTE.to_string()],
        SendStatus::WaitingForConsent => return vec![WAITING_FOR_CONSENT_NOTE.to_string()],
        SendStatus::Sending(report) => report,
    };

    let last_sent = report
        .last_sent
        .map_or_else(|| NOTHING_SENT_YET_NOTE.to_string(), describe_sent_turns);
    let failure = report.last_failure.as_ref().map(describe_send_failure);
    std::iter::once(last_sent).chain(failure).collect()
}

fn describe_send_failure(failure: &SendFailure) -> String {
    match failure {
        SendFailure::RetryPending { reason } => {
            format!("送信できませんでした ({reason})。記録は残り、後でもう一度送ります。")
        }
        SendFailure::Discarded { turn_count } => {
            format!("送り先が受け付けない記録 {turn_count} 件を、送らずにこの PC から消しました。")
        }
    }
}

fn describe_withdrawal_failure(reason: &str) -> String {
    format!(
        "協力の取り消しを保存できませんでした ({reason})。このままでは次の起動で記録と送信が再開されます。"
    )
}

fn draw_queue_summary(ui: &imgui::Ui, _: &World, view: &FeedbackSettingsView) {
    let withdrawal_failure = view
        .withdrawal_failure
        .as_deref()
        .map(describe_withdrawal_failure);
    for note in withdrawal_failure
        .into_iter()
        .chain(describe_send_status(&view.send_status))
    {
        ui.text_wrapped(note);
    }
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
            withdrawal_failure: recorder.withdrawal_failure.clone(),
            send_status: read_send_status(world.get_resource::<HelmFeedbackTransport>().as_deref()),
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
    use thyllore_ml_core::feedback::helm::{EpochDay, TurnEndpoint, TurnId};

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
            withdrawal_failure: None,
            send_status: SendStatus::NoDestination,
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
    fn a_run_that_cannot_send_says_why() {
        let ready = HelmFeedbackTransport::new(SendDestination::Ready(TurnEndpoint::new(
            "https://example.invalid",
            "key",
        )));
        let stopped = HelmFeedbackTransport::new(SendDestination::StoppedAtStartup);
        let missing = HelmFeedbackTransport::new(SendDestination::Missing);

        assert_eq!(read_send_status(None), SendStatus::NoDestination);
        assert_eq!(read_send_status(Some(&missing)), SendStatus::NoDestination);
        assert_eq!(
            read_send_status(Some(&stopped)),
            SendStatus::StoppedAtStartup
        );
        assert_eq!(
            read_send_status(Some(&ready)),
            SendStatus::WaitingForConsent
        );
        assert_eq!(
            describe_send_status(&SendStatus::StoppedAtStartup),
            [STOPPED_AT_STARTUP_NOTE]
        );
    }

    #[test]
    fn a_sending_run_shows_the_last_send_and_the_last_failure() {
        let nothing_yet = SendStatus::Sending(SendReport::default());
        let failed_after_a_send = SendStatus::Sending(SendReport {
            last_sent: Some(SentTurns {
                day: EpochDay::from_unix_seconds(0),
                turn_count: 53,
            }),
            last_failure: Some(SendFailure::RetryPending {
                reason: "HTTP 429".to_string(),
            }),
        });

        let notes = describe_send_status(&failed_after_a_send);

        assert_eq!(describe_send_status(&nothing_yet), [NOTHING_SENT_YET_NOTE]);
        assert_eq!(notes[0], "最後の送信: 1970-01-01 に 53 件");
        assert!(notes[1].contains("HTTP 429"));
    }

    #[test]
    fn only_a_send_that_is_tried_again_promises_that_the_turns_stay() {
        let retried = describe_send_failure(&SendFailure::RetryPending {
            reason: "HTTP 429".to_string(),
        });
        let discarded = describe_send_failure(&SendFailure::Discarded { turn_count: 1 });

        assert!(retried.contains("記録は残り"));
        assert!(!discarded.contains("記録は残り"));
        assert!(discarded.contains("1 件"));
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
