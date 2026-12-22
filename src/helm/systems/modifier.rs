//! Fills the speed, side and count slots from words in the utterance, and strips those
//! words so the rest of the utterance can be compared with the pose table's labels.
//!
//! This is slot extraction, not routing, which is why it outlived the keyword rule
//! table it used to share a file with. A modifier can only set `speed` on a route
//! the embedding router already chose, so a wrong match degrades one argument of an
//! otherwise correct call. The rules it sat beside chose the route itself and could
//! turn a save into a screenshot.
//!
//! The words are declared in `data/slot_terms.json`, which the training repository reads too
//! when it scores a recorded utterance the way it was routed. Terms are matched against
//! `normalize::normalize_utterance` output, so they must be lowercase.

use std::sync::LazyLock;

use serde::Deserialize;
use thyllore_avatar_core::motion::seed::MotionSide;

use crate::helm::components::tool_call::SpeedPreset;

const SLOT_TERMS_JSON: &str = include_str!("../data/slot_terms.json");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SlotTerms {
    speed: SpeedTerms,
    side: SideTerms,
    count: CountTerms,
    degree: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpeedTerms {
    slow: Vec<String>,
    fast: Vec<String>,
    normal: Vec<String>,
}

impl SpeedTerms {
    /// The first preset with a term in the utterance wins, so `slow` is asked before `fast`.
    fn by_preset(&self) -> [(SpeedPreset, &[String]); 3] {
        [
            (SpeedPreset::Slow, &self.slow),
            (SpeedPreset::Fast, &self.fast),
            (SpeedPreset::Normal, &self.normal),
        ]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SideTerms {
    left: SideTerm,
    right: SideTerm,
    particles: Vec<String>,
}

impl SideTerms {
    fn by_side(&self) -> [(MotionSide, &SideTerm); 2] {
        [
            (MotionSide::Left, &self.left),
            (MotionSide::Right, &self.right),
        ]
    }
}

/// `word` is the Latin word, `mark` the character that names the side inside a Japanese phrase.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SideTerm {
    word: String,
    mark: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CountTerms {
    words: Vec<CountWord>,
    units: Vec<String>,
    digit_units: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CountWord {
    word: String,
    count: u32,
}

static SLOT_TERMS: LazyLock<SlotTerms> = LazyLock::new(|| {
    serde_json::from_str(SLOT_TERMS_JSON)
        .expect("slot_terms.json is embedded at compile time and must parse")
});

pub fn extract_speed_modifier(normalized: &str) -> Option<SpeedPreset> {
    SLOT_TERMS
        .speed
        .by_preset()
        .into_iter()
        .find(|(_, terms)| terms.iter().any(|term| normalized.contains(term.as_str())))
        .map(|(preset, _)| preset)
}

pub fn extract_side_modifier(normalized: &str) -> Option<MotionSide> {
    SLOT_TERMS
        .side
        .by_side()
        .into_iter()
        .find(|(_, term)| {
            normalized.contains(term.word.as_str()) || normalized.contains(term.mark.as_str())
        })
        .map(|(side, _)| side)
}

/// `3回` / `3 times` style counts first, then the spelled-out words; a count of 0 is no count.
pub fn extract_count_modifier(normalized: &str) -> Option<u32> {
    let counts = &SLOT_TERMS.count;
    if let Some(count) = counts
        .units
        .iter()
        .filter_map(|unit| digits_before(normalized, unit))
        .find(|count| *count >= 1)
    {
        return Some(count);
    }
    counts
        .words
        .iter()
        .find(|count_word| normalized.contains(count_word.word.as_str()))
        .map(|count_word| count_word.count)
}

fn digits_before(normalized: &str, unit: &str) -> Option<u32> {
    let unit_start = normalized.find(unit)?;
    let digits: String = normalized[..unit_start]
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<char>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().ok()
}

/// The utterance without its side, count, speed and degree words; body part nouns stay
/// (`左手を振って` → `手を振って`), and the slots themselves are read by the extractors above.
pub fn strip_slot_terms(normalized: &str) -> String {
    let terms = &*SLOT_TERMS;
    let mut text = strip_side_terms(normalized, &terms.side);
    text = strip_digit_counts(&text, &terms.count.digit_units);

    let count_words = terms.count.words.iter().map(|count_word| &count_word.word);
    let speed_terms = terms
        .speed
        .by_preset()
        .into_iter()
        .flat_map(|(_, preset_terms)| preset_terms);
    for term in count_words.chain(speed_terms).chain(&terms.degree) {
        text = strip_term(&text, term);
    }
    text.split_whitespace().collect::<Vec<&str>>().join(" ")
}

fn strip_side_terms(normalized: &str, side: &SideTerms) -> String {
    let mut text = normalized.to_string();
    for (_, term) in side.by_side() {
        text = strip_term(&text, &term.word);
    }
    for (_, term) in side.by_side() {
        for particle in &side.particles {
            text = text.replace(&format!("{}{particle}", term.mark), "");
        }
        text = text.replace(term.mark.as_str(), "");
    }
    text
}

fn strip_digit_counts(text: &str, digit_units: &[String]) -> String {
    let mut stripped = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
        stripped.push_str(&rest[..start]);
        let after_digits = rest[start..].trim_start_matches(|c: char| c.is_ascii_digit());
        rest = digit_units
            .iter()
            .find_map(|unit| after_digits.strip_prefix(unit.as_str()))
            .unwrap_or(after_digits);
    }
    stripped.push_str(rest);
    stripped
}

/// ASCII terms are removed as whole words (`low` must not cut `slowly`), others as substrings.
fn strip_term(text: &str, term: &str) -> String {
    if !term.is_ascii() {
        return text.replace(term, "");
    }
    let padded = format!(" {text} ");
    padded.replace(&format!(" {term} "), "  ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::helm::systems::normalize::normalize_utterance;

    fn extract(utterance: &str) -> Option<SpeedPreset> {
        extract_speed_modifier(&normalize_utterance(utterance))
    }

    #[test]
    fn every_term_is_lowercase_so_it_matches_normalized_text() {
        let terms = &*SLOT_TERMS;
        let speed_terms = terms.speed.by_preset().into_iter().flat_map(|(_, t)| t);
        let side_words = terms.side.by_side().into_iter().map(|(_, term)| &term.word);
        let count_words = terms.count.words.iter().map(|count_word| &count_word.word);

        for term in speed_terms
            .chain(side_words)
            .chain(count_words)
            .chain(&terms.count.units)
            .chain(&terms.count.digit_units)
            .chain(&terms.degree)
        {
            assert_eq!(*term, term.to_lowercase());
        }
    }

    #[test]
    fn english_modifiers_map_to_their_preset() {
        assert_eq!(extract("generate a slow walk"), Some(SpeedPreset::Slow));
        assert_eq!(extract("make him run fast"), Some(SpeedPreset::Fast));
        assert_eq!(extract("use the normal speed"), Some(SpeedPreset::Normal));
    }

    #[test]
    fn japanese_modifiers_map_to_their_preset() {
        assert_eq!(
            extract("ゆっくり歩くモーションを作って"),
            Some(SpeedPreset::Slow)
        );
        assert_eq!(extract("倍速で再生して"), Some(SpeedPreset::Fast));
        assert_eq!(extract("標準の速度に戻して"), Some(SpeedPreset::Normal));
    }

    #[test]
    fn an_utterance_without_a_modifier_yields_nothing() {
        assert_eq!(extract("play the animation"), None);
        assert_eq!(extract("シーンを保存して"), None);
    }

    #[test]
    fn full_width_input_still_matches() {
        assert_eq!(extract("ＦＡＳＴ で再生"), Some(SpeedPreset::Fast));
    }

    fn side(utterance: &str) -> Option<MotionSide> {
        extract_side_modifier(&normalize_utterance(utterance))
    }

    fn count(utterance: &str) -> Option<u32> {
        extract_count_modifier(&normalize_utterance(utterance))
    }

    #[test]
    fn side_words_in_both_languages_pick_the_side() {
        assert_eq!(side("左手を振って"), Some(MotionSide::Left));
        assert_eq!(side("wave the right hand"), Some(MotionSide::Right));
        assert_eq!(side("手を振って"), None);
    }

    #[test]
    fn counts_come_from_digits_or_words() {
        assert_eq!(count("手を3回振って"), Some(3));
        assert_eq!(count("３回頷いて"), Some(3));
        assert_eq!(count("wave 2 times"), Some(2));
        assert_eq!(count("wave twice"), Some(2));
        assert_eq!(count("二回お辞儀して"), Some(2));
        assert_eq!(count("0回振る"), None);
        assert_eq!(count("手を振って"), None);
    }

    fn strip(utterance: &str) -> String {
        strip_slot_terms(&normalize_utterance(utterance))
    }

    #[test]
    fn side_count_and_degree_words_leave_the_motion() {
        assert_eq!(strip("左手を2回振って"), "手を振って");
        assert_eq!(strip("右で2回パンチして"), "パンチして");
        assert_eq!(strip("左を向いて"), "向いて");
        assert_eq!(strip("深くお辞儀してください"), "お辞儀");
        assert_eq!(strip("wave the left hand twice"), "wave the hand");
        assert_eq!(strip("wave your right hand 3 times"), "wave your hand");
        assert_eq!(strip("nod your head two times slowly"), "nod your head");
        assert_eq!(strip("squat down low"), "squat down");
    }

    #[test]
    fn utterances_without_slot_words_are_unchanged() {
        assert_eq!(strip("手を振って"), "手を振って");
        assert_eq!(strip("follow the camera"), "follow the camera");
    }
}
