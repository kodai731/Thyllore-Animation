#![cfg(feature = "ml")]

use thyllore_ml_core::feedback::helm::{
    ConsentState, ConsentText, CONSENT_TEXT_EN, CONSENT_TEXT_JA,
};

use super::state::FeedbackWindowState;
use crate::ecs::resource::HelmFeedbackRecorder;
use crate::ecs::systems::phases::event_dispatch::ml::helm_feedback::HelmFeedbackEdit;
use crate::ecs::world::World;
use crate::platform::ui::form_window::{rows_section, FormSection};
use crate::platform::ui::ui_rows::UiRow;

const ANSWER_LABELS: [&str; 2] = [CONSENT_TEXT_JA.accept, CONSENT_TEXT_JA.decline];
const ENGLISH_GROUP_TITLE: &str = "English";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConsentAnswer {
    Accepted,
    Declined,
}

const ANSWERS: [ConsentAnswer; 2] = [ConsentAnswer::Accepted, ConsentAnswer::Declined];

#[derive(Clone, Debug, PartialEq)]
struct ConsentNoticeView {
    sample_line: String,
    shows_sample: bool,
    answer: Option<ConsentAnswer>,
}

pub(super) fn draw_consent_clauses(ui: &imgui::Ui, text: &ConsentText) {
    for clause in text.clauses {
        ui.text_wrapped(format!("{} — {}", clause.heading, clause.body));
    }
}

pub(super) fn consent_text_groups<V: 'static>() -> Vec<UiRow<V>> {
    vec![UiRow::Group {
        title: ENGLISH_GROUP_TITLE.into(),
        initially_open: false,
        rows: vec![
            UiRow::Heading(CONSENT_TEXT_EN.title),
            UiRow::Canvas(|ui, _, _| draw_consent_clauses(ui, &CONSENT_TEXT_EN)),
        ],
    }]
}

fn consent_notice_rows(view: &ConsentNoticeView) -> Vec<UiRow<ConsentNoticeView>> {
    let mut rows = vec![
        UiRow::Heading(CONSENT_TEXT_JA.title),
        UiRow::EqualButtons {
            labels: &ANSWER_LABELS,
            pick: |view: &mut ConsentNoticeView, index| view.answer = Some(ANSWERS[index]),
        },
        UiRow::Canvas(|ui, _, _| draw_consent_clauses(ui, &CONSENT_TEXT_JA)),
        UiRow::Apply {
            label: CONSENT_TEXT_JA.show_record,
            enabled: |_, _| true,
            apply: |view| view.shows_sample = !view.shows_sample,
        },
    ];

    if view.shows_sample {
        rows.push(UiRow::Canvas(|ui, _, view: &ConsentNoticeView| {
            ui.text_wrapped(&view.sample_line)
        }));
    }
    rows.extend(consent_text_groups());
    rows
}

fn commit_consent_notice(world: &World, shown: &ConsentNoticeView, view: &ConsentNoticeView) {
    if view.shows_sample != shown.shows_sample {
        world.resource_mut::<FeedbackWindowState>().shows_sample = view.shows_sample;
    }

    match view.answer {
        Some(ConsentAnswer::Accepted) => world.send_command(HelmFeedbackEdit::Grant),
        Some(ConsentAnswer::Declined) => world.send_command(HelmFeedbackEdit::Decline),
        None => {}
    }
}

fn read_consent_notice_view(
    recorder: &HelmFeedbackRecorder,
    window_state: &FeedbackWindowState,
) -> Option<ConsentNoticeView> {
    if recorder.consent.state() != ConsentState::NotAsked {
        return None;
    }

    Some(ConsentNoticeView {
        sample_line: recorder.unrecorded_sample.clone()?,
        shows_sample: window_state.shows_sample,
        answer: None,
    })
}

/// Shown from the first input of a run until the request is answered.
pub(in crate::platform::ui) fn build_consent_notice_section(
    world: &World,
) -> Option<Box<dyn FormSection>> {
    let view = {
        let recorder = world.get_resource::<HelmFeedbackRecorder>()?;
        let window_state = world.resource::<FeedbackWindowState>();
        read_consent_notice_view(&recorder, &window_state)?
    };

    Some(rows_section(
        consent_notice_rows(&view),
        view,
        commit_consent_notice,
    ))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use thyllore_ml_core::feedback::helm::{HelmConsent, HelmFeedbackLimits};

    use super::*;
    use crate::ecs::events::UiCommandQueue;
    use crate::ecs::resource::HelmFeedbackPaths;
    use crate::platform::ui::ui_rows::{find_duplicate_labels, visible_labels};

    fn recorder_with(consent: HelmConsent, sample: Option<&str>) -> HelmFeedbackRecorder {
        let mut recorder = HelmFeedbackRecorder::new(
            consent,
            HelmFeedbackLimits::default(),
            HelmFeedbackPaths {
                consent: PathBuf::new(),
                queue: PathBuf::new(),
            },
            "bundle".to_string(),
        );
        recorder.unrecorded_sample = sample.map(str::to_string);
        recorder
    }

    fn notice_view() -> ConsentNoticeView {
        let recorder = recorder_with(HelmConsent::default(), Some("{}"));
        read_consent_notice_view(&recorder, &FeedbackWindowState::default()).expect("notice")
    }

    fn count_commands_sent(shown: &ConsentNoticeView, view: &ConsentNoticeView) -> usize {
        let mut world = World::new();
        world.insert_resource(UiCommandQueue::default());
        world.insert_resource(FeedbackWindowState::default());

        commit_consent_notice(&world, shown, view);

        let count = world.resource_mut::<UiCommandQueue>().drain().count();
        count
    }

    #[test]
    fn the_notice_waits_for_the_first_input() {
        let recorder = recorder_with(HelmConsent::default(), None);
        assert!(read_consent_notice_view(&recorder, &FeedbackWindowState::default()).is_none());
    }

    #[test]
    fn an_answered_request_is_not_shown_again() {
        let mut granted = HelmConsent::default();
        granted.grant();
        let mut declined = HelmConsent::default();
        declined.decline();

        for consent in [granted, declined] {
            let recorder = recorder_with(consent, Some("{}"));
            assert!(read_consent_notice_view(&recorder, &FeedbackWindowState::default()).is_none());
        }
    }

    #[test]
    fn both_answers_are_offered_and_neither_is_preselected() {
        let view = notice_view();

        assert_eq!(ANSWER_LABELS.len(), ANSWERS.len());
        assert!(view.answer.is_none());
        assert_eq!(count_commands_sent(&view, &view), 0);
    }

    #[test]
    fn each_answer_sends_one_command() {
        let shown = notice_view();

        for answer in ANSWERS {
            let view = ConsentNoticeView {
                answer: Some(answer),
                ..shown.clone()
            };
            assert_eq!(count_commands_sent(&shown, &view), 1);
        }
    }

    #[test]
    fn showing_the_record_is_window_state_and_sends_nothing() {
        let shown = notice_view();
        let view = ConsentNoticeView {
            shows_sample: true,
            ..shown.clone()
        };

        assert_eq!(count_commands_sent(&shown, &view), 0);
        assert_eq!(
            visible_labels(&consent_notice_rows(&view)),
            [CONSENT_TEXT_JA.show_record]
        );
        assert!(find_duplicate_labels(&consent_notice_rows(&view)).is_empty());
    }
}
