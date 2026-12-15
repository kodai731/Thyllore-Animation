//! Turns an accepted route into a question when the utterance leaves its reading open.
//!
//! Some requests are said the same way for different operations: 「止めて」 is used for
//! both pausing in place and stopping with a rewind, and 「回転して」 for turning the
//! character, moving the camera around it and turning the camera itself. The encoder
//! still ranks one of them near 1.0, because the exemplars had to put the bare phrase
//! somewhere, so the score cannot show that another reading was just as likely.
//!
//! `../data/ambiguous_requests.json` declares those readings as groups. A group may
//! name the phrases it is about (「回転」); without them it covers every request for its
//! routes. Each reading lists the words that point to it:
//!
//! - a word listed under one reading settles the request (「一時」 on pausing, 「回り込」 on
//!   the orbit), and the encoder's decision stands;
//! - a word listed under several readings narrows the question to those (「カメラ」 leaves
//!   the orbit and the camera direction, and drops the character's turn);
//! - no word at all leaves every reading open.
//!
//! The words never execute a route. A settling word that matches by accident leaves the
//! encoder's decision as it was, and a word missing from the table costs one extra
//! question.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::helm::components::route::Route;

const AMBIGUOUS_REQUESTS_JSON: &str = include_str!("../data/ambiguous_requests.json");

#[derive(Deserialize)]
struct RawTable {
    groups: BTreeMap<String, RawGroup>,
}

#[derive(Deserialize)]
struct RawGroup {
    #[serde(default)]
    phrases: Vec<String>,
    readings: BTreeMap<String, Vec<String>>,
}

struct Reading {
    route: Route,
    words: Vec<String>,
}

struct AmbiguousGroup {
    phrases: Vec<String>,
    readings: Vec<Reading>,
}

static AMBIGUOUS_GROUPS: LazyLock<Vec<AmbiguousGroup>> = LazyLock::new(load_ambiguous_groups);

fn load_ambiguous_groups() -> Vec<AmbiguousGroup> {
    let raw: RawTable = serde_json::from_str(AMBIGUOUS_REQUESTS_JSON)
        .expect("ambiguous_requests.json is embedded at compile time and must parse");

    raw.groups
        .into_values()
        .map(|group| AmbiguousGroup {
            phrases: group.phrases,
            readings: group
                .readings
                .into_iter()
                .map(|(route_id, words)| Reading {
                    route: Route::from_id(&route_id).unwrap_or_else(|| {
                        panic!("ambiguous_requests.json names unknown route {route_id}")
                    }),
                    words,
                })
                .collect(),
        })
        .collect()
}

impl AmbiguousGroup {
    fn covers(&self, normalized: &str, route: Route) -> bool {
        let is_about_the_phrases = self.phrases.is_empty()
            || self
                .phrases
                .iter()
                .any(|phrase| normalized.contains(phrase.as_str()));
        is_about_the_phrases && self.readings.iter().any(|reading| reading.route == route)
    }

    fn readings_listing(&self, word: &str) -> Vec<Route> {
        self.readings
            .iter()
            .filter(|reading| reading.words.iter().any(|listed| listed == word))
            .map(|reading| reading.route)
            .collect()
    }

    /// The readings the utterance still allows, or `None` when a word settles it on one.
    fn find_readings_left_open(&self, normalized: &str) -> Option<Vec<Route>> {
        let mut pointed_at: Vec<Route> = Vec::new();
        for reading in &self.readings {
            for word in &reading.words {
                if !normalized.contains(word.as_str()) {
                    continue;
                }
                let readings_of_word = self.readings_listing(word);
                if readings_of_word.len() == 1 {
                    return None;
                }
                pointed_at.extend(readings_of_word);
            }
        }

        let every_reading = self.readings.iter().map(|reading| reading.route);
        Some(if pointed_at.is_empty() {
            every_reading.collect()
        } else {
            every_reading
                .filter(|route| pointed_at.contains(route))
                .collect()
        })
    }
}

/// The readings to ask about, or `None` when the request is settled.
///
/// The preferred route comes first when it is still open. `ranked` supplies each reading's
/// score and leaves out the readings the mode does not allow, so a question is only asked
/// when at least two readings could be executed.
pub fn find_open_readings(
    normalized: &str,
    preferred: Route,
    ranked: &[(Route, f32)],
) -> Option<Vec<(Route, f32)>> {
    let group = AMBIGUOUS_GROUPS
        .iter()
        .find(|group| group.covers(normalized, preferred))?;
    let left_open = group.find_readings_left_open(normalized)?;

    let mut open_readings: Vec<(Route, f32)> = ranked
        .iter()
        .filter(|(route, _)| left_open.contains(route))
        .copied()
        .collect();
    open_readings.sort_by_key(|(route, _)| *route != preferred);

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
    fn every_declared_word_is_lowercase_so_it_matches_normalized_text() {
        for group in AMBIGUOUS_GROUPS.iter() {
            let words = group.readings.iter().flat_map(|reading| &reading.words);
            for word in group.phrases.iter().chain(words) {
                assert_eq!(word.as_str(), normalize_utterance(word));
            }
        }
    }

    #[test]
    fn a_route_belongs_to_at_most_one_group() {
        let mut seen = Vec::new();
        for reading in AMBIGUOUS_GROUPS.iter().flat_map(|group| &group.readings) {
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

    fn rotation_ranking() -> Vec<(Route, f32)> {
        vec![
            (TURN, 0.99),
            (ORBIT, 0.03),
            (Route::PlayAnimation, 0.02),
            (Route::CameraDirection, 0.01),
        ]
    }

    #[test]
    fn a_rotation_without_a_target_asks_about_every_reading() {
        for utterance in ["回転して", "rotate 90 degrees"] {
            assert_eq!(
                open_routes(utterance, TURN, &rotation_ranking()),
                vec![TURN, ORBIT, Route::CameraDirection],
                "{utterance}"
            );
        }
    }

    #[test]
    fn naming_the_camera_narrows_a_rotation_to_the_camera_readings() {
        for utterance in ["カメラを回転して", "rotate the camera"] {
            assert_eq!(
                open_routes(utterance, TURN, &rotation_ranking()),
                vec![ORBIT, Route::CameraDirection],
                "{utterance}"
            );
        }
    }

    #[test]
    fn a_rotation_that_names_its_reading_is_not_asked_about() {
        for utterance in [
            "モデルを回転して",
            "カメラを回り込むように回して",
            "カメラを右に向けて回して",
            "spin the camera around it",
        ] {
            assert!(
                open_routes(utterance, TURN, &rotation_ranking()).is_empty(),
                "{utterance}"
            );
        }
    }

    #[test]
    fn a_group_with_phrases_leaves_other_requests_for_its_routes_alone() {
        let ranked = [(Route::CameraDirection, 0.99), (ORBIT, 0.5), (TURN, 0.4)];
        assert!(open_routes("ドラマチックに見せて", Route::CameraDirection, &ranked).is_empty());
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
