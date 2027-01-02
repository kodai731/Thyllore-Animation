//! The writing system of a character, read as a word boundary: letters of one script that stand next to
//! each other belong to one word.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordScript {
    AsciiAlphanumeric,
    Kanji,
    Katakana,
}

const CJK_UNIFIED: std::ops::RangeInclusive<char> = '\u{4E00}'..='\u{9FFF}';
const CJK_EXTENSION_A: std::ops::RangeInclusive<char> = '\u{3400}'..='\u{4DBF}';
const KANJI_ITERATION_MARK: char = '々';
const KATAKANA: std::ops::RangeInclusive<char> = '\u{30A0}'..='\u{30FF}';
const KATAKANA_MIDDLE_DOT: char = '・';

/// `None` for a character that ends a word: a space, a mark, or hiragana, which is what the particle
/// after a name is written in.
pub fn word_script(character: char) -> Option<WordScript> {
    if character.is_ascii_alphanumeric() {
        return Some(WordScript::AsciiAlphanumeric);
    }
    if CJK_UNIFIED.contains(&character)
        || CJK_EXTENSION_A.contains(&character)
        || character == KANJI_ITERATION_MARK
    {
        return Some(WordScript::Kanji);
    }
    if KATAKANA.contains(&character) && character != KATAKANA_MIDDLE_DOT {
        return Some(WordScript::Katakana);
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_digits_kanji_and_katakana_each_form_words() {
        assert_eq!(word_script('a'), Some(WordScript::AsciiAlphanumeric));
        assert_eq!(word_script('7'), Some(WordScript::AsciiAlphanumeric));
        assert_eq!(word_script('椅'), Some(WordScript::Kanji));
        assert_eq!(word_script('々'), Some(WordScript::Kanji));
        assert_eq!(word_script('テ'), Some(WordScript::Katakana));
        assert_eq!(word_script('ー'), Some(WordScript::Katakana));
    }

    #[test]
    fn hiragana_spaces_and_marks_end_a_word() {
        for boundary in ['を', 'の', ' ', '.', '_', '、', '・'] {
            assert_eq!(word_script(boundary), None, "{boundary}");
        }
    }
}
