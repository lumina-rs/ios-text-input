//! UTF-16 ⇄ UTF-8 index conversion.
//!
//! UIKit's `UITextInput` protocol and `NSString` speak UTF-16 code units; the
//! public API speaks UTF-8 byte offsets. Every index conversion in the crate
//! goes through this module so surrogate pairs and multi-scalar emoji are
//! handled uniformly. Conversions never panic: out-of-range offsets clamp, and
//! an offset landing inside a code point or surrogate pair floors to the
//! nearest valid boundary below.

/// Length of `s` in UTF-16 code units.
pub(crate) fn utf16_len(s: &str) -> usize {
    s.chars().map(char::len_utf16).sum()
}

/// UTF-8 byte offset for a UTF-16 code-unit offset into `s`.
///
/// Clamps past-the-end offsets to `s.len()`; an offset landing between the two
/// halves of a surrogate pair floors to the start of that character.
pub(crate) fn byte_for_utf16(s: &str, utf16_offset: usize) -> usize {
    let mut u16_pos = 0;
    for (byte_pos, c) in s.char_indices() {
        if u16_pos >= utf16_offset {
            return byte_pos;
        }
        u16_pos += c.len_utf16();
        if u16_pos > utf16_offset {
            return byte_pos;
        }
    }
    s.len()
}

/// UTF-16 code-unit offset for a UTF-8 byte offset into `s`.
///
/// Clamps past-the-end offsets; a byte offset inside a UTF-8 sequence floors to
/// the start of that character.
pub(crate) fn utf16_for_byte(s: &str, byte_offset: usize) -> usize {
    let mut u16_pos = 0;
    for (byte_pos, c) in s.char_indices() {
        if byte_pos + c.len_utf8() > byte_offset {
            return u16_pos;
        }
        u16_pos += c.len_utf16();
    }
    u16_pos
}

/// Floors `byte_offset` to a `char` boundary of `s` (and clamps to `s.len()`).
pub(crate) fn floor_char_boundary(s: &str, byte_offset: usize) -> usize {
    if byte_offset >= s.len() {
        return s.len();
    }
    let mut offset = byte_offset;
    while !s.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// Steps backward by one user-perceived character from `byte_offset` (which
/// must lie on a `char` boundary), keeping combining marks, variation
/// selectors, emoji skin-tone modifiers, ZWJ sequences, CRLF pairs, and
/// regional-indicator flag pairs intact.
pub(crate) fn prev_grapheme_boundary(s: &str, byte_offset: usize) -> usize {
    let mut pos = floor_char_boundary(s, byte_offset);
    let Some(last) = s.get(..pos).and_then(|head| head.chars().next_back()) else {
        return 0;
    };
    pos -= last.len_utf8();

    // Keep CRLF together as one line break.
    if last == '\n' && s.get(..pos).is_some_and(|head| head.ends_with('\r')) {
        return pos - 1;
    }

    // Keep regional indicator pairs (e.g. 🇺🇸) together when the trailing run
    // has even length (pair-aligned from the start of the run).
    if is_regional_indicator(last) {
        let mut count = 1usize;
        let mut scan = pos;
        while let Some(prev) = s.get(..scan).and_then(|h| h.chars().next_back()) {
            if !is_regional_indicator(prev) {
                break;
            }
            count += 1;
            scan -= prev.len_utf8();
        }
        if count % 2 == 0
            && let Some(prev) = s.get(..pos).and_then(|h| h.chars().next_back())
        {
            return pos - prev.len_utf8();
        }
        return pos;
    }

    // Walk backward across extenders (combining marks, variation selectors,
    // skin-tone modifiers, enclosing keycap) and ZWJ joins.
    let mut current = last;
    loop {
        if is_cluster_extender(current) {
            let Some(prev) = s.get(..pos).and_then(|h| h.chars().next_back()) else {
                break;
            };
            pos -= prev.len_utf8();
            current = prev;
            continue;
        }
        if let Some('\u{200D}') = s.get(..pos).and_then(|h| h.chars().next_back()) {
            // Consume ZWJ and the base scalar before it.
            pos -= '\u{200D}'.len_utf8();
            if let Some(prev) = s.get(..pos).and_then(|h| h.chars().next_back()) {
                pos -= prev.len_utf8();
                current = prev;
                continue;
            }
        }
        break;
    }
    pos
}

fn is_regional_indicator(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

fn is_cluster_extender(c: char) -> bool {
    matches!(
        c,
        '\u{0300}'..='\u{036F}' // Combining Diacritical Marks
            | '\u{1AB0}'..='\u{1AFF}' // Combining Diacritical Marks Extended
            | '\u{1DC0}'..='\u{1DFF}' // Combining Diacritical Marks Supplement
            | '\u{20D0}'..='\u{20FF}' // Combining Diacritical Marks for Symbols (incl. keycap U+20E3)
            | '\u{FE00}'..='\u{FE0F}' // Variation Selectors
            | '\u{FE20}'..='\u{FE2F}' // Combining Half Marks
            | '\u{1F3FB}'..='\u{1F3FF}' // Emoji Fitzpatrick skin-tone modifiers
            | '\u{E0020}'..='\u{E007F}' // Tag characters (subdivision flags)
            | '\u{E0100}'..='\u{E01EF}' // Variation Selectors Supplement
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIXED: &str = "a€😀b";

    #[test]
    fn utf16_lengths() {
        assert_eq!(utf16_len(""), 0);
        assert_eq!(utf16_len("abc"), 3);
        assert_eq!(utf16_len("€"), 1);
        assert_eq!(utf16_len("😀"), 2);
        assert_eq!(utf16_len(MIXED), 5);
        assert_eq!(utf16_len("👨‍👩‍👧‍👦"), 11);
    }

    #[test]
    fn byte_for_utf16_walks_and_floors_surrogates() {
        assert_eq!(byte_for_utf16(MIXED, 0), 0);
        assert_eq!(byte_for_utf16(MIXED, 1), 1);
        assert_eq!(byte_for_utf16(MIXED, 2), 4);
        assert_eq!(byte_for_utf16(MIXED, 3), 4); // inside surrogate pair -> floor
        assert_eq!(byte_for_utf16(MIXED, 4), 8);
        assert_eq!(byte_for_utf16(MIXED, 5), 9);
        assert_eq!(byte_for_utf16(MIXED, 99), 9);
    }

    #[test]
    fn utf16_for_byte_round_trips_and_floors() {
        for (bytes, units) in [(0, 0), (1, 1), (4, 2), (8, 4), (9, 5)] {
            assert_eq!(utf16_for_byte(MIXED, bytes), units);
            assert_eq!(byte_for_utf16(MIXED, units), bytes);
        }
        assert_eq!(utf16_for_byte(MIXED, 2), 1);
        assert_eq!(utf16_for_byte(MIXED, 6), 2);
        assert_eq!(utf16_for_byte(MIXED, 99), 5);
    }

    #[test]
    fn prev_grapheme_handles_ascii_combining_zwj_flags_and_crlf() {
        assert_eq!(prev_grapheme_boundary("abc", 3), 2);
        assert_eq!(prev_grapheme_boundary("a\r\n", 3), 1);
        let accented = "e\u{0301}";
        assert_eq!(prev_grapheme_boundary(accented, accented.len()), 0);
        let family = "a👨‍👩‍👧‍👦";
        assert_eq!(prev_grapheme_boundary(family, family.len()), 1);
        let wave = "hi👋🏽";
        assert_eq!(prev_grapheme_boundary(wave, wave.len()), 2);
        let flag = "x🇺🇸";
        assert_eq!(prev_grapheme_boundary(flag, flag.len()), 1);
        let heart = "a❤️";
        assert_eq!(prev_grapheme_boundary(heart, heart.len()), 1);
    }
}
