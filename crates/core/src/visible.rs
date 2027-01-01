//! Characters that make a text look different from what it is. A person decides by what a card
//! shows, so a card must not hide any of them.

/// Control characters other than newline and tab, characters without a shape, those that change
/// the direction of the text, and those that look like a plain space but are not.
pub fn looks_different(c: char) -> bool {
    if c == '\n' || c == '\t' {
        return false;
    }
    c.is_control()
        || (c.is_whitespace() && c != ' ')
        || matches!(u32::from(c),
            0x00AD | 0x034F | 0x061C | 0x115F..=0x1160 | 0x17B4..=0x17B5 | 0x180B..=0x180F
            | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0x2800 | 0x3164
            | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF0..=0xFFFB | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_different_for_readable_text_is_false() {
        for fine in [
            "df -h . | tee disk.txt",
            "a\n\tb",
            "echo 'Xin chào — 日本 🙂'",
        ] {
            assert!(!fine.chars().any(looks_different), "{fine}");
        }
    }

    #[test]
    fn looks_different_for_what_a_person_cannot_see_is_true() {
        for c in [
            '\0',
            '\r',
            '\u{1b}',
            '\u{7f}',
            '\u{85}',
            '\u{a0}',
            '\u{ad}',
            '\u{34f}',
            '\u{61c}',
            '\u{115f}',
            '\u{180e}',
            '\u{200b}',
            '\u{200d}',
            '\u{200f}',
            '\u{2028}',
            '\u{202e}',
            '\u{2066}',
            '\u{2800}',
            '\u{3000}',
            '\u{3164}',
            '\u{fe0f}',
            '\u{feff}',
            '\u{e0041}',
        ] {
            assert!(looks_different(c), "{c:?}");
        }
    }
}
