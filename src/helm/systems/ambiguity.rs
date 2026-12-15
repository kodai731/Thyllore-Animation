//! Turns an accepted route into a question when the utterance leaves its reading open.
//!
//! Some requests are said the same way for two different operations: 「止めて」 is
//! used for both pausing in place and stopping with a rewind, and 「回転して」 for both
//! turning the character and moving the camera around it. The encoder still ranks
//! one of them near 1.0, because the exemplars had to put the bare phrase somewhere,
//! so the score cannot show that the other reading was just as likely.
//!
//! `../data/ambiguous_requests.json` declares those readings as groups, each route
//! with the words that settle the request on it (「一時」 settles on pausing, 「最初」 on
//! stopping). When the accepted route belongs to a group and the utterance carries
//! none of the group's words, the router asks which reading was meant.
//!
//! The words never choose a route. A word that matches by accident leaves the
//! encoder's decision as it was, and a word missing from the table costs one extra
//! question, so neither mistake executes the wrong operation.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::helm::components::route::Route;

const AMBIGUOUS_REQUESTS_JSON: &str = include_str!("../data/ambiguous_requests.json");

#[derive(Deserialize)]
struct RawTable {
    groups: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

struct Reading {
    route: Route,
    settling_words: Vec<String>,
}

static AMBIGUOUS_GROUPS: LazyLock<Vec<Vec<Reading>>> = LazyLock::new(load_ambiguous_groups);

fn load_ambiguous_groups() -> Vec<Vec<Reading>> {
    let raw: RawTable = serde_json::from_str(AMBIGUOUS_REQUESTS_JSON)
        .expect("ambiguous_requests.json is embedded at compile time and must parse");

    raw.groups
        .into_values()
        .map(|readings| {
            readings
                .into_iter()
                .map(|(route_id, settling_words)| Reading {
                    route: Route::from_id(&route_id).unwrap_or_else(|| {
                        panic!("ambiguous_requests.json names unknown route {route_id}")
                    }),
                    settling_words,
                })
                .collect()
        })
        .collect()
}

fn settles_on_a_reading(normalized: &str, readings: &[Reading]) -> bool {
    readings
        .iter()
        .flat_map(|reading| reading.settling_words.iter())
        .any(|word| normalized.contains(word.as_str()))
}

/// The readings to ask about, the accepted one first, or `None` when the request is settled.
///
/// `ranked` supplies each reading's score and leaves out the readings the mode does not
/// allow, so a question is only asked when at least two readings could be executed.
pub fn find_open_readings(
    normalized: &str,
    accepted: Route,
    ranked: &[(Route, f32)],
) -> Option<Vec<(Route, f32)>> {
    let readings = AMBIGUOUS_GROUPS
        .iter()
        .find(|readings| readings.iter().any(|reading| reading.route == accepted))?;
    if settles_on_a_reading(normalized, readings) {
        return None;
    }

    let mut open_readings: Vec<(Route, f32)> = ranked
        .iter()
        .filter(|(route, _)| readings.iter().any(|reading| reading.route == *route))
        .copied()
        .collect();
    open_readings.sort_by_key(|(route, _)| *route != accepted);

    (open_readings.len() >= 2).then_some(open_readings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helm::components::tool_call::{MotionCategory, ShotPreset};
    use crate::helm::systems::normalize::normalize_utterance;

    const TURN: Route = Route::GenerateMotion(MotionCategory::Turn);
    const ORBIT: Route = Route::CameraShot(ShotPreset::OrbitAroundSelection);

    fn halt_ranking() -> Vec<(Route, f32)> {
        vec![
            (Route::PauseAnimation, 0.99),
            (Route::PlayAnimation, 0.10),
            (Route::StopAnimation, 0.03),
        ]
    }

    fn open_routes(utterance: &str, accepted: Route, ranked: &[(Route, f32)]) -> Vec<Route> {
        find_open_readings(&normalize_utterance(utterance), accepted, ranked)
            .unwrap_or_default()
            .into_iter()
            .map(|(route, _)| route)
            .collect()
    }

    #[test]
    fn every_settling_word_is_lowercase_so_it_matches_normalized_text() {
        for reading in AMBIGUOUS_GROUPS.iter().flatten() {
            for word in &reading.settling_words {
                assert_eq!(
                    word.as_str(),
                    normalize_utterance(word),
                    "{:?}",
                    reading.route
                );
            }
        }
    }

    #[test]
    fn a_route_belongs_to_at_most_one_group() {
        let mut seen = Vec::new();
        for reading in AMBIGUOUS_GROUPS.iter().flatten() {
            assert!(!seen.contains(&reading.route), "{:?}", reading.route);
            seen.push(reading.route);
        }
    }

    #[test]
    fn a_bare_halt_request_asks_between_pause_and_stop() {
        for utterance in [
            "アニメーションを止めて",
            "止めて",
            "stop",
            "stop the animation",
        ] {
            assert_eq!(
                open_routes(utterance, Route::PauseAnimation, &halt_ranking()),
                vec![Route::PauseAnimation, Route::StopAnimation],
                "{utterance}"
            );
        }
    }

    #[test]
    fn the_accepted_reading_is_listed_first() {
        assert_eq!(
            open_routes(
                "アニメーションを止めて",
                Route::StopAnimation,
                &halt_ranking()
            ),
            vec![Route::StopAnimation, Route::PauseAnimation]
        );
    }

    #[test]
    fn a_halt_request_that_names_its_reading_is_not_asked_about() {
        for utterance in [
            "一時停止して",
            "pause",
            "止めて最初に戻して",
            "stop and rewind",
        ] {
            assert!(
                open_routes(utterance, Route::PauseAnimation, &halt_ranking()).is_empty(),
                "{utterance}"
            );
        }
    }

    #[test]
    fn a_rotation_without_a_target_asks_between_character_and_camera() {
        let ranked = [(TURN, 0.99), (ORBIT, 0.03)];
        for utterance in ["回転して", "rotate 90 degrees"] {
            assert_eq!(
                open_routes(utterance, TURN, &ranked),
                vec![TURN, ORBIT],
                "{utterance}"
            );
        }
        for utterance in ["モデルを回転して", "カメラを回転して", "rotate the camera"]
        {
            assert!(
                open_routes(utterance, TURN, &ranked).is_empty(),
                "{utterance}"
            );
        }
    }

    #[test]
    fn a_route_outside_every_group_is_never_asked_about() {
        let ranked = [(Route::PlayAnimation, 0.99), (Route::PauseAnimation, 0.5)];
        assert!(open_routes("再生", Route::PlayAnimation, &ranked).is_empty());
    }

    #[test]
    fn no_question_is_asked_when_the_mode_leaves_one_reading() {
        let ranked = [(Route::PauseAnimation, 0.99)];
        assert!(open_routes("止めて", Route::PauseAnimation, &ranked).is_empty());
    }
}
