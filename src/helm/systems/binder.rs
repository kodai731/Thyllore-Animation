//! Deterministic slot-filling binder: turns a chosen `Route` into a `ToolCall`.
//!
//! For routes with no slot (e.g. `SetPlaybackSpeed`) the mapping is direct.
//! For routes carrying an `ObjectName` slot (`SelectObject`, `SetObjectVisibility`, `DeleteObject`)
//! the scene names are matched by normalized substring inclusion with longest-match
//! tiebreaking. A deletion binds only a name the utterance holds as a whole word.

use thyllore_avatar_core::motion::seed::MotionSide;

use crate::helm::components::route::{Route, SlotKind};
use crate::helm::components::tool_call::{ComposeRequest, ObjectName, SpeedPreset, ToolCall};

use super::modifier::{extract_count_modifier, extract_side_modifier, extract_speed_modifier};
use super::normalize::normalize_utterance;
use super::script::{word_script, WordScript};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BindOutcome {
    Call(ToolCall),
    MissingSlot {
        route: Route,
        slot: SlotKind,
    },
    AmbiguousSlot {
        route: Route,
        candidates: Vec<String>,
    },
}

/// Bind a `Route` to a `ToolCall` by filling its slot from the utterance.
pub fn bind_route(route: Route, normalized_utterance: &str, scene_names: &[String]) -> BindOutcome {
    match route.slot() {
        None => direct_call(route, normalized_utterance),
        Some(SlotKind::ObjectName) => resolve_object_name(route, normalized_utterance, scene_names),
    }
}

fn direct_call(route: Route, normalized_utterance: &str) -> BindOutcome {
    let tool_call = match route {
        Route::ListObjects => ToolCall::ListObjects,
        Route::DescribeSelection => ToolCall::DescribeSelection,
        Route::GetPlaybackState => ToolCall::GetPlaybackState,
        Route::TakeScreenshot => ToolCall::TakeScreenshot,
        Route::PlayAnimation => ToolCall::PlayAnimation,
        Route::PauseAnimation => ToolCall::PauseAnimation,
        Route::StopAnimation => ToolCall::StopAnimation,
        Route::SetPlaybackSpeed(preset) => ToolCall::SetPlaybackSpeed(preset),
        Route::SeekTime(position) => ToolCall::SeekTime(position),
        Route::ToggleLoop => ToolCall::ToggleLoop,
        Route::Undo => ToolCall::Undo,
        Route::Redo => ToolCall::Redo,
        Route::SaveScene => ToolCall::SaveScene,
        Route::FocusCamera(target) => ToolCall::FocusCamera(target),
        Route::GenerateMotion(category) => {
            let speed = extract_speed_modifier(normalized_utterance).unwrap_or(SpeedPreset::Normal);
            ToolCall::GenerateMotion(category, speed)
        }
        Route::ComposeMotion(motion) => ToolCall::ComposeMotion(ComposeRequest {
            motion,
            side: extract_side_modifier(normalized_utterance).unwrap_or(MotionSide::Right),
            count: extract_count_modifier(normalized_utterance).unwrap_or(1),
            speed: extract_speed_modifier(normalized_utterance).unwrap_or(SpeedPreset::Normal),
        }),
        Route::CameraShot(preset) => {
            let speed = extract_speed_modifier(normalized_utterance).unwrap_or(SpeedPreset::Normal);
            ToolCall::CameraShot(preset, speed)
        }
        Route::CameraDirection => ToolCall::CameraDirection(normalized_utterance.to_string()),
        Route::GenerateSprings(target) => ToolCall::GenerateSprings(target),
        // ObjectName slot routes are handled by resolve_object_name
        Route::SelectObject | Route::SetObjectVisibility(_) | Route::DeleteObject => unreachable!(
            "slot() returned None for {:?}, but it has an ObjectName slot",
            route
        ),
        Route::EscapeAnchor => unreachable!("EscapeAnchor should be rejected before binding"),
        Route::OpenRequest(_) => unreachable!("an open request is asked about before binding"),
    };
    BindOutcome::Call(tool_call)
}

fn resolve_object_name(
    route: Route,
    normalized_utterance: &str,
    scene_names: &[String],
) -> BindOutcome {
    let mut hits: Vec<(usize, &String)> = Vec::new();

    for name in scene_names {
        let normalized_name = normalize_utterance(name);
        let is_named = if matches!(route, Route::DeleteObject) {
            contains_whole_name(normalized_utterance, &normalized_name)
        } else {
            normalized_utterance.contains(normalized_name.as_str())
        };
        if is_named {
            hits.push((normalized_name.len(), name));
        }
    }

    match hits.len() {
        0 => BindOutcome::MissingSlot {
            route,
            slot: SlotKind::ObjectName,
        },
        1 => {
            let original_name = hits[0].1;
            let tool_call = make_object_tool_call(route, original_name);
            BindOutcome::Call(tool_call)
        }
        _ => {
            let max_len = hits.iter().map(|(len, _)| *len).max().unwrap();
            let best: Vec<&String> = hits
                .iter()
                .filter(|(len, _)| *len == max_len)
                .map(|(_, name)| *name)
                .collect();

            if best.len() == 1 {
                let original_name = best[0];
                let tool_call = make_object_tool_call(route, original_name);
                BindOutcome::Call(tool_call)
            } else {
                let candidates: Vec<String> = best.iter().map(|s| s.to_string()).collect();
                BindOutcome::AmbiguousSlot { route, candidates }
            }
        }
    }
}

/// True when `name` stands in the utterance without being part of a longer word: "hero" is in
/// "delete hero", not in "delete herosword" or "delete hero.001", and "椅子" is in "椅子削除", not in "長椅子".
fn contains_whole_name(utterance: &str, name: &str) -> bool {
    utterance.match_indices(name).any(|(start, matched)| {
        let text_before = &utterance[..start];
        let text_after = &utterance[start + matched.len()..];
        let runs_on_before = name
            .chars()
            .next()
            .and_then(word_script)
            .is_some_and(|script| {
                find_neighbour(text_before.chars().rev(), script).and_then(word_script)
                    == Some(script)
            });
        let runs_on_after = !starts_with_removal_word(text_after)
            && name
                .chars()
                .next_back()
                .and_then(word_script)
                .is_some_and(|script| {
                    find_neighbour(text_after.chars(), script).and_then(word_script) == Some(script)
                });

        !runs_on_before && !runs_on_after
    })
}

/// The words for a removal that follow a name without a particle and in the script a name may end in.
const REMOVAL_WORDS: [&str; 3] = ["削除", "消去", "デリート"];

fn starts_with_removal_word(text_after_name: &str) -> bool {
    REMOVAL_WORDS
        .iter()
        .any(|word| text_after_name.starts_with(word))
}

/// The character a name edge of `script` meets, walking away from the name: ASCII names continue
/// across the marks that join their parts.
fn find_neighbour(
    mut away_from_name: impl Iterator<Item = char>,
    script: WordScript,
) -> Option<char> {
    match script {
        WordScript::AsciiAlphanumeric => {
            away_from_name.find(|character| !NAME_JOINERS.contains(character))
        }
        WordScript::Kanji | WordScript::Katakana => away_from_name.next(),
    }
}

/// The marks that join the parts of one ASCII object name ("hero_sword", "hero.001").
const NAME_JOINERS: [char; 3] = ['_', '-', '.'];

fn make_object_tool_call(route: Route, name: &str) -> ToolCall {
    match route {
        Route::SelectObject => ToolCall::SelectObject(ObjectName(name.to_string())),
        Route::SetObjectVisibility(state) => {
            ToolCall::SetObjectVisibility(ObjectName(name.to_string()), state)
        }
        Route::DeleteObject => ToolCall::DeleteObject(ObjectName(name.to_string())),
        _ => unreachable!(
            "make_object_tool_call called for non-object route {:?}",
            route
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helm::components::tool_call::{MotionCategory, VisibilityState};

    fn bind(route: Route, utterance: &str, scene_names: &[&str]) -> BindOutcome {
        let names: Vec<String> = scene_names.iter().map(|s| s.to_string()).collect();
        bind_route(route, utterance, &names)
    }

    #[test]
    fn direct_mapping_set_playback_speed() {
        let outcome = bind(Route::SetPlaybackSpeed(SpeedPreset::Fast), "fast", &[]);
        assert_eq!(
            outcome,
            BindOutcome::Call(ToolCall::SetPlaybackSpeed(SpeedPreset::Fast))
        );
    }

    #[test]
    fn direct_mapping_play_animation() {
        let outcome = bind(Route::PlayAnimation, "play", &[]);
        assert_eq!(outcome, BindOutcome::Call(ToolCall::PlayAnimation));
    }

    #[test]
    fn generate_motion_without_speed_modifier_defaults_to_normal() {
        let outcome = bind(
            Route::GenerateMotion(MotionCategory::Walk),
            "generate a walk",
            &[],
        );
        assert_eq!(
            outcome,
            BindOutcome::Call(ToolCall::GenerateMotion(
                MotionCategory::Walk,
                SpeedPreset::Normal
            ))
        );
    }

    #[test]
    fn generate_motion_with_slow_modifier() {
        let outcome = bind(
            Route::GenerateMotion(MotionCategory::Run),
            "generate a slow run",
            &[],
        );
        assert_eq!(
            outcome,
            BindOutcome::Call(ToolCall::GenerateMotion(
                MotionCategory::Run,
                SpeedPreset::Slow
            ))
        );
    }

    #[test]
    fn generate_motion_with_fast_modifier() {
        let outcome = bind(
            Route::GenerateMotion(MotionCategory::Jump),
            "generate a fast jump",
            &[],
        );
        assert_eq!(
            outcome,
            BindOutcome::Call(ToolCall::GenerateMotion(
                MotionCategory::Jump,
                SpeedPreset::Fast
            ))
        );
    }

    #[test]
    fn select_object_longest_match_herosword() {
        let scene_names: &[&str] = &["Hero", "HeroSword", "Floor"];
        let outcome = bind(Route::SelectObject, "select the herosword", scene_names);
        assert_eq!(
            outcome,
            BindOutcome::Call(ToolCall::SelectObject(ObjectName("HeroSword".to_string())))
        );
    }

    #[test]
    fn select_object_shorter_match_hero() {
        let scene_names: &[&str] = &["Hero", "HeroSword", "Floor"];
        let outcome = bind(Route::SelectObject, "select the hero", scene_names);
        assert_eq!(
            outcome,
            BindOutcome::Call(ToolCall::SelectObject(ObjectName("Hero".to_string())))
        );
    }

    #[test]
    fn select_object_missing_slot() {
        let scene_names: &[&str] = &["Hero", "HeroSword", "Floor"];
        let outcome = bind(Route::SelectObject, "select the lamp", scene_names);
        assert_eq!(
            outcome,
            BindOutcome::MissingSlot {
                route: Route::SelectObject,
                slot: SlotKind::ObjectName,
            }
        );
    }

    #[test]
    fn select_object_case_insensitive() {
        let scene_names: &[&str] = &["Hero"];
        let outcome = bind(Route::SelectObject, "select hero", scene_names);
        assert_eq!(
            outcome,
            BindOutcome::Call(ToolCall::SelectObject(ObjectName("Hero".to_string())))
        );
    }

    #[test]
    fn set_object_visibility_with_match() {
        let scene_names: &[&str] = &["Hero", "Floor"];
        let outcome = bind(
            Route::SetObjectVisibility(VisibilityState::Hide),
            "hide the hero",
            scene_names,
        );
        assert_eq!(
            outcome,
            BindOutcome::Call(ToolCall::SetObjectVisibility(
                ObjectName("Hero".to_string()),
                VisibilityState::Hide
            ))
        );
    }

    #[test]
    fn delete_object_with_match() {
        let scene_names: &[&str] = &["Hero", "Floor"];
        let outcome = bind(Route::DeleteObject, "delete the floor", scene_names);
        assert_eq!(
            outcome,
            BindOutcome::Call(ToolCall::DeleteObject(ObjectName("Floor".to_string())))
        );
    }

    #[test]
    fn delete_object_never_binds_a_name_that_is_part_of_the_requested_one() {
        for utterance in ["delete herosword", "delete hero.001", "delete superhero"] {
            assert_eq!(
                bind(Route::DeleteObject, utterance, &["Hero"]),
                BindOutcome::MissingSlot {
                    route: Route::DeleteObject,
                    slot: SlotKind::ObjectName,
                },
                "{utterance}"
            );
        }
    }

    #[test]
    fn delete_object_binds_a_name_next_to_punctuation_or_japanese_text() {
        for utterance in ["delete hero.", "heroを削除"] {
            assert_eq!(
                bind(Route::DeleteObject, utterance, &["Hero"]),
                BindOutcome::Call(ToolCall::DeleteObject(ObjectName("Hero".to_string()))),
                "{utterance}"
            );
        }
    }

    #[test]
    fn delete_object_binds_the_longest_whole_name() {
        let cases: &[(&str, &[&str], &str)] = &[
            ("delete hero sword", &["Hero", "Hero Sword"], "Hero Sword"),
            ("delete hero", &["Hero", "Hero Sword"], "Hero"),
            ("椅子を削除", &["椅子", "長椅子"], "椅子"),
            ("長椅子を削除", &["椅子", "長椅子"], "長椅子"),
            ("赤い椅子を消して", &["椅子"], "椅子"),
        ];

        for (utterance, scene_names, expected) in cases {
            assert_eq!(
                bind(Route::DeleteObject, utterance, scene_names),
                BindOutcome::Call(ToolCall::DeleteObject(ObjectName(expected.to_string()))),
                "{utterance}"
            );
        }
    }

    #[test]
    fn delete_object_binds_a_name_the_removal_word_or_a_middle_dot_follows_directly() {
        let cases: &[(&str, &[&str], &str)] = &[
            ("椅子削除", &["椅子"], "椅子"),
            ("椅子消去", &["椅子", "長椅子"], "椅子"),
            ("テーブルデリート", &["テーブル"], "テーブル"),
            ("テーブル・椅子を削除", &["テーブル"], "テーブル"),
        ];

        for (utterance, scene_names, expected) in cases {
            assert_eq!(
                bind(Route::DeleteObject, utterance, scene_names),
                BindOutcome::Call(ToolCall::DeleteObject(ObjectName(expected.to_string()))),
                "{utterance}"
            );
        }
    }

    #[test]
    fn delete_object_never_binds_a_name_inside_a_longer_japanese_word() {
        let cases: &[(&str, &[&str])] = &[
            ("長椅子を削除", &["椅子"]),
            ("長椅子削除", &["椅子"]),
            ("サイドテーブルを消して", &["テーブル"]),
        ];

        for (utterance, scene_names) in cases {
            assert_eq!(
                bind(Route::DeleteObject, utterance, scene_names),
                BindOutcome::MissingSlot {
                    route: Route::DeleteObject,
                    slot: SlotKind::ObjectName,
                },
                "{utterance}"
            );
        }
    }

    #[test]
    fn ambiguous_slot_same_length() {
        // "ab" and "cd" both have length 2; utterance contains both
        let scene_names: &[&str] = &["Ab", "Cd"];
        let outcome = bind(Route::SelectObject, "select ab and cd", scene_names);
        match outcome {
            BindOutcome::AmbiguousSlot { route, candidates } => {
                assert_eq!(route, Route::SelectObject);
                assert_eq!(candidates.len(), 2);
                assert!(candidates.contains(&"Ab".to_string()));
                assert!(candidates.contains(&"Cd".to_string()));
            }
            other => panic!("expected AmbiguousSlot, got {:?}", other),
        }
    }
}
