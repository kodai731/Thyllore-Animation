pub const OBJECT_PLACEHOLDER: &str = "<object>";

const PATH_OR_ADDRESS_MARKERS: [char; 3] = ['/', '\\', '@'];
const SHORTEST_NAME_PART_CHARS: usize = 2;

/// What a turn keeps of its input; built only by `redact_utterance`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedUtterance(Recorded);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Recorded {
    Text(String),
    Dropped,
}

impl RecordedUtterance {
    /// The redacted input, or `None` when the input is not recorded.
    pub fn text(&self) -> Option<&str> {
        match &self.0 {
            Recorded::Text(text) => Some(text),
            Recorded::Dropped => None,
        }
    }
}

/// Replaces every private object name in the input, then drops inputs that are too long or
/// look like a path, a URL or an address. Both arguments are in the form the router normalizes to.
pub fn redact_utterance(
    normalized_utterance: &str,
    private_object_names: &[String],
    byte_limit: usize,
) -> RecordedUtterance {
    let redacted = replace_object_names(normalized_utterance, private_object_names);

    let looks_like_path_or_address = redacted.contains(PATH_OR_ADDRESS_MARKERS);
    if looks_like_path_or_address || redacted.len() > byte_limit {
        return RecordedUtterance(Recorded::Dropped);
    }
    RecordedUtterance(Recorded::Text(redacted))
}

/// The name and the words it is made of, split at separators and at a capital after a small
/// letter, so that a name typed in part or with other separators is still found. A part that
/// is a single character or only digits says nothing about the scene and is left out.
pub fn list_name_parts(object_name: &str) -> Vec<String> {
    let mut parts = vec![object_name.to_string()];
    let mut current_part = String::new();
    let mut previous_is_lowercase = false;

    for character in object_name.chars() {
        let starts_new_word = character.is_uppercase() && previous_is_lowercase;
        if !character.is_alphanumeric() || starts_new_word {
            parts.push(std::mem::take(&mut current_part));
        }
        if character.is_alphanumeric() {
            current_part.push(character);
        }
        previous_is_lowercase = character.is_lowercase();
    }
    parts.push(current_part);

    parts.retain(|part| is_telling_name_part(part));
    parts.dedup();
    parts
}

fn is_telling_name_part(part: &str) -> bool {
    let is_only_digits = part.chars().all(|character| character.is_ascii_digit());
    part.chars().count() >= SHORTEST_NAME_PART_CHARS && !is_only_digits
}

fn replace_object_names(utterance: &str, object_names: &[String]) -> String {
    let name_ranges = find_object_name_ranges(utterance, object_names);

    let mut redacted = String::with_capacity(utterance.len());
    let mut copied_until = 0;
    for (start, end) in name_ranges {
        redacted.push_str(&utterance[copied_until..start]);
        redacted.push_str(OBJECT_PLACEHOLDER);
        copied_until = end;
    }
    redacted.push_str(&utterance[copied_until..]);
    redacted
}

/// Non-overlapping byte ranges of the names, in order; a longer name wins over a shorter one.
fn find_object_name_ranges(utterance: &str, object_names: &[String]) -> Vec<(usize, usize)> {
    let mut longest_first: Vec<&str> = object_names
        .iter()
        .map(String::as_str)
        .filter(|name| !name.is_empty())
        .collect();
    longest_first.sort_by_key(|name| std::cmp::Reverse(name.len()));

    let mut claimed: Vec<(usize, usize)> = Vec::new();
    for name in longest_first {
        for (start, matched) in utterance.match_indices(name) {
            let end = start + matched.len();
            let overlaps_claimed = claimed
                .iter()
                .any(|&(claimed_start, claimed_end)| start < claimed_end && claimed_start < end);
            if !overlaps_claimed {
                claimed.push((start, end));
            }
        }
    }

    claimed.sort_unstable();
    claimed
}

#[cfg(test)]
mod tests {
    use super::*;

    const BYTE_LIMIT: usize = 512;

    fn redact(utterance: &str, names: &[&str]) -> RecordedUtterance {
        let names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
        redact_utterance(utterance, &names, BYTE_LIMIT)
    }

    #[test]
    fn an_object_name_is_replaced_wherever_it_appears() {
        let recorded = redact("show me herosword then hide herosword", &["herosword"]);
        assert_eq!(recorded.text(), Some("show me <object> then hide <object>"));
    }

    #[test]
    fn the_longer_name_wins_over_a_name_it_contains() {
        let recorded = redact("select the herosword", &["hero", "herosword"]);
        assert_eq!(recorded.text(), Some("select the <object>"));
    }

    #[test]
    fn a_short_name_does_not_match_inside_the_placeholder() {
        let recorded = redact("select herosword", &["herosword", "object", "o"]);
        assert_eq!(recorded.text(), Some("select <object>"));
    }

    #[test]
    fn a_japanese_name_inside_a_sentence_is_replaced() {
        let recorded = redact("信濃を映して", &["信濃"]);
        assert_eq!(recorded.text(), Some("<object>を映して"));
    }

    fn redact_with_parts_of(utterance: &str, object_name: &str) -> RecordedUtterance {
        let parts: Vec<String> = list_name_parts(object_name)
            .iter()
            .map(|part| part.to_lowercase())
            .collect();
        redact_utterance(utterance, &parts, BYTE_LIMIT)
    }

    #[test]
    fn a_name_is_split_at_separators_and_capitals() {
        assert_eq!(
            list_name_parts("Tanaka_Hero_v2"),
            ["Tanaka_Hero_v2", "Tanaka", "Hero", "v2"]
        );
        assert_eq!(
            list_name_parts("heroSword.001"),
            ["heroSword.001", "hero", "Sword"]
        );
        assert_eq!(list_name_parts("信濃 髪"), ["信濃 髪", "信濃"]);
        assert_eq!(list_name_parts("herosword"), ["herosword"]);
    }

    #[test]
    fn a_name_typed_in_part_or_with_other_separators_is_replaced() {
        for (utterance, redacted) in [
            ("show me tanaka hero", "show me <object> <object>"),
            ("show me tanaka_hero_v2", "show me <object>"),
            ("show me tanakahero", "show me <object><object>"),
            ("hide tanaka", "hide <object>"),
        ] {
            let recorded = redact_with_parts_of(utterance, "Tanaka_Hero_v2");
            assert_eq!(recorded.text(), Some(redacted), "{utterance}");
        }
    }

    #[test]
    fn an_input_without_names_is_kept_as_is() {
        let recorded = redact("play the animation", &["herosword", ""]);
        assert_eq!(recorded.text(), Some("play the animation"));
    }

    #[test]
    fn a_path_a_url_and_an_address_are_not_recorded() {
        for utterance in [
            "open models/hero.fbx",
            "open c:\\models\\hero.fbx",
            "load https://example.invalid/hero",
            "send it to someone@example.invalid",
        ] {
            assert_eq!(redact(utterance, &[]).text(), None, "{utterance}");
        }
    }

    #[test]
    fn an_input_over_the_byte_limit_is_not_recorded() {
        let at_limit = "a".repeat(BYTE_LIMIT);
        let over_limit = "a".repeat(BYTE_LIMIT + 1);

        assert_eq!(redact(&at_limit, &[]).text(), Some(at_limit.as_str()));
        assert_eq!(redact(&over_limit, &[]).text(), None);
    }
}
