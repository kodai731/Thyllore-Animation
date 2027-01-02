#![cfg(feature = "ml")]

use crate::asset::AssetStorage;
use crate::ecs::resource::{CommandFeedback, HelmFeedbackRecorder, HelmState, ViewportInput};
use crate::ecs::systems::helm::dispatcher::{read_removal_extent, RemovalExtent};
use crate::ecs::systems::phases::event_dispatch::helm::HelmInput;
use crate::ecs::world::World;
use crate::helm::components::route::{routes_for_mode, HelmMode, Route};
use crate::helm::systems::resolution::{ConfirmReason, HelmFeedback};
use crate::hooks::ui_window::init_window_state;
use crate::platform::ui::form_window::{rows_section, FormPlacement, FormWindow};
use crate::platform::ui::helm_feedback::{build_consent_notice_section, FeedbackWindowState};
use crate::platform::ui::scene_overlay::{OVERLAY_MARGIN, TOOLBAR_HEIGHT};
use crate::platform::ui::ui_rows::{ChoiceOption, UiRow};
use thyllore_vulkan_core::resource::GraphicsResources;

const COMMAND_BAR_WIDTH: f32 = 420.0;

#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub(crate) struct CommandBarState {
    pub input_buffer: String,
}

#[derive(Clone, Debug, PartialEq)]
struct PendingConfirmation {
    tool_name: &'static str,
    object_name: Option<String>,
    removal_extent: Option<RemovalExtent>,
    reason: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
struct CommandBarView {
    input: String,
    submitted_utterance: Option<String>,
    feedback: Option<String>,
    clarify_options: Vec<(Route, f32)>,
    clarify_choice: Option<Route>,
    correction_routes: Vec<Route>,
    correction_choice: Option<Route>,
    pending: Option<PendingConfirmation>,
    confirm_response: Option<bool>,
    answered_from_memory: bool,
    ask_again_next_time: bool,
    allow_edit: bool,
    records_feedback: bool,
    opens_feedback_settings: bool,
}

fn feedback_text(feedback: &CommandFeedback) -> String {
    match feedback {
        CommandFeedback::Report(report) => report.clone(),
        CommandFeedback::Executed(report) => format!("実行済み: {}", report),
        CommandFeedback::DispatchError(err) => format!("エラー: {}", err),
        CommandFeedback::Unavailable(s) => s.clone(),
        CommandFeedback::Router(router_feedback) => match router_feedback {
            HelmFeedback::Rejected { best, .. } => {
                format!(
                    "未実行: {} の可能性 — 言い換えるか候補を確認してください",
                    best.operation_name()
                )
            }
            HelmFeedback::ClarifyOptions(_) => {
                "複数の候補があります。候補から選択してください".to_string()
            }
            HelmFeedback::MissingObjectName { .. } => {
                "対象オブジェクト名が見つかりません。名前を含めて言い直してください".to_string()
            }
            HelmFeedback::AmbiguousObjectName { candidates } => {
                format!(
                    "曖昧な名前: {:?} — 特定の名前を指定してください",
                    candidates
                )
            }
            HelmFeedback::NoCandidate => "一致する候補が見つかりませんでした".to_string(),
        },
    }
}

fn confirm_reason_text(reason: &ConfirmReason) -> &'static str {
    match reason {
        ConfirmReason::ConfirmAll => "確認モード",
        ConfirmReason::NearMiss => "類似度が低め (要確認)",
        ConfirmReason::LowConfidence => "低信頼度",
        ConfirmReason::Mutating => "変更操作",
    }
}

fn read_command_bar_view(helm_state: &HelmState, input: &str) -> CommandBarView {
    let clarify_options = match &helm_state.feedback {
        Some(CommandFeedback::Router(HelmFeedback::ClarifyOptions(options))) => options.clone(),
        _ => Vec::new(),
    };
    let pending = helm_state
        .pending
        .as_ref()
        .map(|pending| PendingConfirmation {
            tool_name: pending.call.tool_name(),
            object_name: pending
                .call
                .object_name()
                .map(|name| name.as_str().to_owned()),
            removal_extent: None,
            reason: confirm_reason_text(&pending.reason),
        });
    let settled_input_can_be_corrected =
        helm_state.last_utterance.is_some() && pending.is_none() && clarify_options.is_empty();
    let correction_routes = if settled_input_can_be_corrected {
        routes_for_mode(helm_state.mode)
    } else {
        Vec::new()
    };

    CommandBarView {
        input: input.to_owned(),
        submitted_utterance: None,
        feedback: helm_state.feedback.as_ref().map(feedback_text),
        clarify_options,
        clarify_choice: None,
        correction_routes,
        correction_choice: None,
        pending,
        confirm_response: None,
        answered_from_memory: helm_state.answered_from_memory,
        ask_again_next_time: false,
        allow_edit: matches!(helm_state.mode, HelmMode::AllowEdit),
        records_feedback: false,
        opens_feedback_settings: false,
    }
}

fn submit_input(view: &mut CommandBarView) {
    if !view.input.is_empty() {
        view.submitted_utterance = Some(std::mem::take(&mut view.input));
    }
}

fn operation_option(route: Route) -> ChoiceOption {
    ChoiceOption {
        label: route.operation_name(),
        selected: false,
    }
}

fn clarify_choice_options(_: &World, view: &CommandBarView) -> Vec<ChoiceOption> {
    view.clarify_options
        .iter()
        .map(|(route, _)| operation_option(*route))
        .collect()
}

fn correction_options(_: &World, view: &CommandBarView) -> Vec<ChoiceOption> {
    view.correction_routes
        .iter()
        .copied()
        .map(operation_option)
        .collect()
}

fn draw_pending_confirmation(ui: &imgui::Ui, _: &World, view: &CommandBarView) {
    if let Some(pending) = &view.pending {
        ui.text(format!("ツール: {}", pending.tool_name));
        if let Some(object_name) = &pending.object_name {
            ui.text(pending_object_text(object_name, pending.removal_extent));
        }
        ui.text(format!("理由: {}", pending.reason));
    }
}

fn pending_object_text(object_name: &str, removal_extent: Option<RemovalExtent>) -> String {
    let Some(extent) = removal_extent else {
        return format!("対象: {}", object_name);
    };

    let child_count = format!("子 {}", extent.descendant_count);
    match extent.icon {
        Some(icon) => format!(
            "対象: {} ({}、{})",
            object_name,
            icon.kind_name(),
            child_count
        ),
        None => format!("対象: {} ({})", object_name, child_count),
    }
}

fn command_bar_rows(view: &CommandBarView) -> Vec<UiRow<CommandBarView>> {
    let mut rows = vec![UiRow::Prompt {
        label: "Send",
        get: |view: &CommandBarView| view.input.as_str(),
        set: |view, input| view.input = input,
        submit: submit_input,
    }];

    if view.feedback.is_some() {
        rows.push(UiRow::Canvas(|ui, _, view: &CommandBarView| {
            ui.text_wrapped(view.feedback.as_deref().unwrap_or_default())
        }));
    }

    if !view.clarify_options.is_empty() {
        rows.push(UiRow::Choice {
            label: "Candidate",
            options: clarify_choice_options,
            pick: |view, index| view.clarify_choice = Some(view.clarify_options[index].0),
        });
    }

    if view.pending.is_some() {
        rows.push(UiRow::Canvas(draw_pending_confirmation));
        rows.push(UiRow::Apply {
            label: "Execute",
            enabled: |_, _| true,
            apply: |view| view.confirm_response = Some(true),
        });
        rows.push(UiRow::Apply {
            label: "Cancel",
            enabled: |_, _| true,
            apply: |view| view.confirm_response = Some(false),
        });
    }

    if !view.correction_routes.is_empty() {
        rows.push(UiRow::Choice {
            label: "Different Operation",
            options: correction_options,
            pick: |view, index| view.correction_choice = Some(view.correction_routes[index]),
        });
    }

    if view.answered_from_memory {
        rows.push(UiRow::Canvas(|ui, _, _: &CommandBarView| {
            ui.text_wrapped("前回選んだ候補で進めました")
        }));
        rows.push(UiRow::Apply {
            label: "Ask Again Next Time",
            enabled: |_, _| true,
            apply: |view| view.ask_again_next_time = true,
        });
    }

    rows.push(UiRow::Toggle {
        label: "Allow Edit",
        get: |view| view.allow_edit,
        set: |view, allow_edit| view.allow_edit = allow_edit,
    });

    if view.records_feedback {
        rows.push(UiRow::Apply {
            label: "Feedback Settings",
            enabled: |_, _| true,
            apply: |view| view.opens_feedback_settings = true,
        });
    }
    rows
}

fn commit_command_bar(world: &World, shown: &CommandBarView, view: &CommandBarView) {
    if view.input != shown.input {
        world.resource_mut::<CommandBarState>().input_buffer = view.input.clone();
    }

    if let Some(utterance) = &view.submitted_utterance {
        world.send_command(HelmInput::Submit(utterance.clone()));
    }
    if let Some(route) = view.clarify_choice {
        world.send_command(HelmInput::Clarify(route));
    }
    if let Some(route) = view.correction_choice {
        world.send_command(HelmInput::Correct(route));
    }
    if let Some(response) = view.confirm_response {
        world.send_command(HelmInput::Confirm(response));
    }
    if view.ask_again_next_time {
        world.send_command(HelmInput::AskAgainNextTime);
    }
    if view.opens_feedback_settings {
        world.resource_mut::<FeedbackWindowState>().is_open = true;
    }
    if view.allow_edit != shown.allow_edit {
        world.send_command(HelmInput::SetMode(if view.allow_edit {
            HelmMode::AllowEdit
        } else {
            HelmMode::ReadOnly
        }));
    }
}

fn command_bar_form(world: &World, _: &AssetStorage, _: &GraphicsResources) -> Option<FormWindow> {
    let view = {
        let helm_state = world.get_resource::<HelmState>()?;
        let input = &world.resource::<CommandBarState>().input_buffer;
        let removal_target = helm_state
            .pending
            .as_ref()
            .and_then(|pending| pending.removal_target);
        let mut view = CommandBarView {
            records_feedback: world.contains_resource::<HelmFeedbackRecorder>(),
            ..read_command_bar_view(&helm_state, input)
        };
        if let (Some(pending), Some(target)) = (view.pending.as_mut(), removal_target) {
            pending.removal_extent = Some(read_removal_extent(world, target));
        }
        view
    };

    let viewport = world.resource::<ViewportInput>();
    let position = [
        viewport.position[0] + OVERLAY_MARGIN,
        viewport.position[1] + TOOLBAR_HEIGHT + OVERLAY_MARGIN,
    ];
    let max_height = viewport.size[1] - TOOLBAR_HEIGHT - 2.0 * OVERLAY_MARGIN;

    Some(FormWindow {
        title: "Command Bar",
        placement: FormPlacement::Overlay {
            position,
            width: COMMAND_BAR_WIDTH,
            max_height,
        },
        sections: std::iter::once(rows_section(
            command_bar_rows(&view),
            view,
            commit_command_bar,
        ))
        .chain(build_consent_notice_section(world))
        .collect(),
    })
}

crate::ui_window!(
    "command_bar",
    Floating,
    10,
    init = init_window_state::<CommandBarState>,
    form = command_bar_form
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::events::UiCommandQueue;
    use crate::platform::ui::ui_rows::{find_duplicate_labels, visible_labels};

    fn idle_view() -> CommandBarView {
        read_command_bar_view(&HelmState::default(), "")
    }

    fn count_commands_sent(shown: &CommandBarView, view: &CommandBarView) -> usize {
        let mut world = World::new();
        world.insert_resource(UiCommandQueue::default());
        world.insert_resource(CommandBarState::default());

        commit_command_bar(&world, shown, view);

        let count = world.resource_mut::<UiCommandQueue>().drain().count();
        count
    }

    #[test]
    fn idle_bar_shows_the_prompt_and_the_edit_toggle() {
        let rows = command_bar_rows(&idle_view());
        assert_eq!(visible_labels(&rows), ["Send", "Allow Edit"]);
    }

    #[test]
    fn a_reading_taken_from_memory_offers_to_ask_again_next_time() {
        let helm_state = HelmState {
            answered_from_memory: true,
            ..HelmState::default()
        };
        let view = read_command_bar_view(&helm_state, "");

        assert_eq!(
            visible_labels(&command_bar_rows(&view)),
            ["Send", "Ask Again Next Time", "Allow Edit"]
        );
        assert_eq!(
            count_commands_sent(
                &view,
                &CommandBarView {
                    ask_again_next_time: true,
                    ..view.clone()
                }
            ),
            1
        );
    }

    #[test]
    fn clarify_and_pending_rows_have_unique_labels() {
        let view = CommandBarView {
            clarify_options: vec![(Route::PlayAnimation, 0.9), (Route::ListObjects, 0.8)],
            pending: Some(PendingConfirmation {
                tool_name: "play_animation",
                object_name: None,
                removal_extent: None,
                reason: confirm_reason_text(&ConfirmReason::Mutating),
            }),
            ..idle_view()
        };

        let rows = command_bar_rows(&view);

        assert_eq!(
            visible_labels(&rows),
            ["Send", "Candidate", "Execute", "Cancel", "Allow Edit"]
        );
        assert!(find_duplicate_labels(&rows).is_empty());
    }

    fn settled_state() -> HelmState {
        HelmState {
            last_utterance: Some("stop".to_string()),
            ..HelmState::default()
        }
    }

    #[test]
    fn a_settled_input_offers_the_operations_of_the_mode_as_a_correction() {
        let helm_state = HelmState {
            mode: HelmMode::AllowEdit,
            ..settled_state()
        };
        let view = read_command_bar_view(&helm_state, "");

        assert_eq!(
            visible_labels(&command_bar_rows(&view)),
            ["Send", "Different Operation", "Allow Edit"]
        );
        assert_eq!(view.correction_routes, routes_for_mode(HelmMode::AllowEdit));
        assert_eq!(
            read_command_bar_view(&settled_state(), "").correction_routes,
            routes_for_mode(HelmMode::ReadOnly)
        );
    }

    #[test]
    fn a_call_awaiting_confirmation_names_the_object_it_acts_on() {
        use crate::ecs::resource::PendingCall;
        use crate::helm::components::tool_call::{ObjectName, ToolCall};
        let awaiting_deletion = HelmState {
            pending: Some(PendingCall {
                call: ToolCall::DeleteObject(ObjectName("Hero".to_string())),
                reason: ConfirmReason::Mutating,
                removal_target: None,
            }),
            ..settled_state()
        };

        let pending = read_command_bar_view(&awaiting_deletion, "").pending;

        assert_eq!(
            pending.and_then(|pending| pending.object_name).as_deref(),
            Some("Hero")
        );
    }

    #[test]
    fn a_removal_awaiting_confirmation_says_what_leaves_with_its_object() {
        use crate::ecs::component::EntityIcon;

        let whole_model = RemovalExtent {
            icon: Some(EntityIcon::Model),
            descendant_count: 12,
        };

        assert_eq!(
            pending_object_text("Hero", Some(whole_model)),
            "対象: Hero (model、子 12)"
        );
        assert_eq!(pending_object_text("Hero", None), "対象: Hero");
    }

    #[test]
    fn no_correction_is_offered_while_an_answer_is_awaited() {
        let awaiting_confirmation = HelmState {
            pending: Some(crate::ecs::resource::PendingCall {
                call: crate::helm::components::tool_call::ToolCall::PlayAnimation,
                reason: ConfirmReason::Mutating,
                removal_target: None,
            }),
            ..settled_state()
        };
        let awaiting_pick = HelmState {
            feedback: Some(CommandFeedback::Router(HelmFeedback::ClarifyOptions(vec![
                (Route::PauseAnimation, 0.9),
                (Route::StopAnimation, 0.1),
            ]))),
            ..settled_state()
        };

        for helm_state in [awaiting_confirmation, awaiting_pick] {
            let view = read_command_bar_view(&helm_state, "");
            assert!(view.correction_routes.is_empty());
        }
    }

    #[test]
    fn candidates_are_listed_by_operation_name() {
        let view = CommandBarView {
            clarify_options: vec![(Route::PauseAnimation, 0.9), (Route::StopAnimation, 0.1)],
            ..idle_view()
        };

        let labels: Vec<String> = clarify_choice_options(&World::new(), &view)
            .into_iter()
            .map(|option| option.label)
            .collect();

        assert_eq!(labels, ["Pause Animation", "Stop Animation"]);
    }

    #[test]
    fn a_recording_run_offers_the_feedback_settings_and_opens_them_without_a_command() {
        let shown = CommandBarView {
            records_feedback: true,
            ..idle_view()
        };
        let view = CommandBarView {
            opens_feedback_settings: true,
            ..shown.clone()
        };
        let mut world = World::new();
        world.insert_resource(UiCommandQueue::default());
        world.insert_resource(FeedbackWindowState::default());

        commit_command_bar(&world, &shown, &view);

        assert_eq!(
            visible_labels(&command_bar_rows(&shown)),
            ["Send", "Allow Edit", "Feedback Settings"]
        );
        assert!(world.resource::<FeedbackWindowState>().is_open);
        assert_eq!(world.resource_mut::<UiCommandQueue>().drain().count(), 0);
    }

    #[test]
    fn submitting_moves_the_input_into_the_utterance() {
        let mut view = CommandBarView {
            input: "play".to_string(),
            ..idle_view()
        };

        submit_input(&mut view);

        assert_eq!(view.submitted_utterance.as_deref(), Some("play"));
        assert!(view.input.is_empty());
    }

    #[test]
    fn submitting_an_empty_input_sends_nothing() {
        let mut view = idle_view();
        submit_input(&mut view);
        assert_eq!(count_commands_sent(&idle_view(), &view), 0);
    }

    #[test]
    fn each_interaction_sends_one_command() {
        let shown = idle_view();
        let interactions = [
            CommandBarView {
                submitted_utterance: Some("play".to_string()),
                ..shown.clone()
            },
            CommandBarView {
                clarify_choice: Some(Route::PlayAnimation),
                ..shown.clone()
            },
            CommandBarView {
                correction_choice: Some(Route::PlayAnimation),
                ..shown.clone()
            },
            CommandBarView {
                confirm_response: Some(false),
                ..shown.clone()
            },
            CommandBarView {
                allow_edit: !shown.allow_edit,
                ..shown.clone()
            },
        ];

        for view in &interactions {
            assert_eq!(count_commands_sent(&shown, view), 1);
        }
    }

    #[test]
    fn typing_updates_the_buffer_without_a_command() {
        let shown = idle_view();
        let view = CommandBarView {
            input: "pl".to_string(),
            ..shown.clone()
        };

        assert_eq!(count_commands_sent(&shown, &view), 0);
    }
}
