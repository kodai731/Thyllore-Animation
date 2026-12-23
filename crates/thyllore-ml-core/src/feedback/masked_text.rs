//! Text kept out of a binary's readable strings: masked when compiled, restored when read.
//! The mask is in the source, so it hides the text from a string scan and from nothing else.

const KEYSTREAM_SEED: u32 = 0x9E37_79B9;

// Marsaglia xorshift32.
const fn advance_keystream(state: u32) -> u32 {
    let mut next = state;
    next ^= next << 13;
    next ^= next >> 17;
    next ^= next << 5;
    next
}

/// `N` is the byte length of `plain`.
pub const fn mask_text<const N: usize>(plain: &str) -> [u8; N] {
    let plain_bytes = plain.as_bytes();
    assert!(plain_bytes.len() == N);

    let mut masked = [0; N];
    let mut state = KEYSTREAM_SEED;
    let mut index = 0;
    while index < N {
        state = advance_keystream(state);
        masked[index] = plain_bytes[index] ^ state as u8;
        index += 1;
    }
    masked
}

/// `None` for bytes that `mask_text` did not produce from text.
pub fn unmask_text(masked: &[u8]) -> Option<String> {
    let mut state = KEYSTREAM_SEED;
    let plain_bytes = masked
        .iter()
        .map(|masked_byte| {
            state = advance_keystream(state);
            masked_byte ^ state as u8
        })
        .collect();

    String::from_utf8(plain_bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: &str = "https://worker.example.invalid/v1/turns";
    const MASKED: [u8; PLAIN.len()] = mask_text(PLAIN);

    #[test]
    fn masked_text_reads_back_as_it_was() {
        assert_eq!(unmask_text(&MASKED).as_deref(), Some(PLAIN));
    }

    #[test]
    fn no_word_of_the_text_survives_the_mask() {
        for word in ["https", "worker", "example", "invalid", "turns"] {
            let is_readable = MASKED
                .windows(word.len())
                .any(|window| window == word.as_bytes());
            assert!(!is_readable, "{word}");
        }
    }

    #[test]
    fn empty_text_stays_empty() {
        const EMPTY: [u8; 0] = mask_text("");
        assert_eq!(unmask_text(&EMPTY).as_deref(), Some(""));
    }
}
