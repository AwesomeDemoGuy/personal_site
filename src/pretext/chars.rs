//! Character classes and predicates from Pretext's `analysis.js` and
//! `measurement.js`. JS `Set.has(string)` checks on graphemes become
//! [`single`] + a `char` predicate.

use unicode_properties::{
    emoji::{is_regional_indicator, EmojiStatus, UnicodeEmoji},
    GeneralCategory, GeneralCategoryGroup, UnicodeGeneralCategory,
};
use unicode_script::{Script, UnicodeScript};

/// The only char of `s`, if `s` is exactly one code point.
pub fn single(s: &str) -> Option<char> {
    let mut it = s.chars();
    let c = it.next()?;
    it.next().is_none().then_some(c)
}

/// JS `s.length === 1`: exactly one UTF-16 code unit.
pub fn utf16_len_is_1(s: &str) -> bool {
    single(s).is_some_and(|c| (c as u32) <= 0xFFFF)
}

/// JS `s.length > 1`.
pub fn utf16_len_gt_1(s: &str) -> bool {
    s.encode_utf16().nth(1).is_some()
}

pub fn is_mark(c: char) -> bool {
    c.general_category_group() == GeneralCategoryGroup::Mark
}

pub fn is_digit(c: char) -> bool {
    c.general_category() == GeneralCategory::DecimalNumber
}

pub fn contains_arabic(s: &str) -> bool {
    s.chars().any(|c| c.script() == Script::Arabic)
}

pub fn is_cjk_code_point(c: char) -> bool {
    matches!(c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x20000..=0x2A6DF | 0x2A700..=0x2B73F
        | 0x2B740..=0x2B81F | 0x2B820..=0x2CEAF | 0x2CEB0..=0x2EBEF | 0x2EBF0..=0x2EE5D
        | 0x2F800..=0x2FA1F | 0x30000..=0x3134F | 0x31350..=0x323AF | 0x323B0..=0x33479
        | 0xF900..=0xFAFF | 0x3000..=0x303F | 0x3040..=0x309F | 0x30A0..=0x30FF
        | 0x3130..=0x318F | 0xAC00..=0xD7AF | 0xFF00..=0xFFEF)
}

pub fn is_cjk(s: &str) -> bool {
    s.chars().any(is_cjk_code_point)
}

pub fn kinsoku_start(c: char) -> bool {
    matches!(c,
        '\u{FF0C}' | '\u{FF0E}' | '\u{FF01}' | '\u{FF1A}' | '\u{FF1B}' | '\u{FF1F}' | '\u{3001}'
        | '\u{3002}' | '\u{30FB}' | '\u{FF09}' | '\u{3015}' | '\u{3009}' | '\u{300B}' | '\u{300D}'
        | '\u{300F}' | '\u{3011}' | '\u{3017}' | '\u{3019}' | '\u{301B}' | '\u{30FC}' | '\u{3005}'
        | '\u{303B}' | '\u{309D}' | '\u{309E}' | '\u{30FD}' | '\u{30FE}')
}

pub fn kinsoku_end(c: char) -> bool {
    matches!(c,
        '"' | '(' | '[' | '{' | '\u{A1}' | '\u{BF}' | '\u{201C}' | '\u{2018}' | '\u{201A}'
        | '\u{201E}' | '\u{AB}' | '\u{2039}' | '\u{2E18}' | '\u{FF08}' | '\u{3014}' | '\u{3008}'
        | '\u{300A}' | '\u{300C}' | '\u{300E}' | '\u{3010}' | '\u{3016}' | '\u{3018}' | '\u{301A}')
}

pub fn forward_sticky_glue(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}')
}

pub fn left_sticky(c: char) -> bool {
    matches!(c,
        '.' | ',' | '!' | '?' | ':' | ';' | '\u{060C}' | '\u{061B}' | '\u{061F}' | '\u{0964}'
        | '\u{0965}' | '\u{104A}' | '\u{104B}' | '\u{104C}' | '\u{104D}' | '\u{104F}' | ')' | ']'
        | '}' | '%' | '"' | '\u{201D}' | '\u{2019}' | '\u{BB}' | '\u{203A}' | '\u{2026}')
}

pub fn arabic_no_space_trailing(c: char) -> bool {
    matches!(c, ':' | '.' | '\u{060C}' | '\u{061B}')
}

pub fn myanmar_medial_glue(c: char) -> bool {
    c == '\u{104F}'
}

pub fn closing_quote(c: char) -> bool {
    matches!(c,
        '\u{201D}' | '\u{2019}' | '\u{BB}' | '\u{203A}' | '\u{300D}' | '\u{300F}' | '\u{3011}'
        | '\u{300B}' | '\u{3009}' | '\u{3015}' | '\u{FF09}')
}

pub fn keep_all_glue(c: char) -> bool {
    matches!(c, '\u{A0}' | '\u{202F}' | '\u{2060}' | '\u{FEFF}')
}

pub fn keep_all_dash_break(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{2013}' | '\u{2014}')
}

pub fn numeric_joiner(c: char) -> bool {
    matches!(c, ':' | '-' | '/' | '\u{D7}' | ',' | '.' | '+' | '\u{2013}' | '\u{2014}')
}

fn no_space_word_break_after(c: char) -> bool {
    matches!(c,
        '?' | '\u{058A}' | '-' | '\u{2010}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2026}'
        | '\u{203C}' | '\u{203D}' | '\u{2049}')
}

pub fn line_break_numeric_affix(c: char) -> bool {
    matches!(c as u32,
        36..=37 | 43 | 92 | 162..=165 | 176..=177 | 1423 | 1545..=1547 | 1642 | 2046..=2047
        | 2546..=2547 | 2553..=2555 | 2801 | 3065 | 3449 | 3647 | 6107 | 8240..=8247 | 8279
        | 8352..=8399 | 8451 | 8457 | 8470 | 8722..=8723 | 43064 | 65020 | 65129..=65130
        | 65284..=65285 | 65504..=65505 | 65509..=65510 | 73693..=73696 | 123647 | 126124
        | 126128)
}

pub fn is_emoji_presentation(c: char) -> bool {
    matches!(c.emoji_status(),
        EmojiStatus::EmojiPresentation
            | EmojiStatus::EmojiPresentationAndModifierBase
            | EmojiStatus::EmojiPresentationAndEmojiComponent
            | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent)
}

/// A superset of `\p{Extended_Pictographic}`. It only gates whether emoji
/// width correction runs, where a false positive costs one measurement.
fn maybe_pictographic(c: char) -> bool {
    matches!(c as u32,
        0xA9 | 0xAE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x21AA | 0x2300..=0x23FF
        | 0x24C2 | 0x25AA..=0x25FE | 0x2600..=0x27BF | 0x2934..=0x2935 | 0x2B05..=0x2B55
        | 0x3030 | 0x303D | 0x3297 | 0x3299 | 0x1F000..=0x1FFFD)
}

pub fn text_may_contain_emoji(s: &str) -> bool {
    s.chars().any(|c| {
        is_emoji_presentation(c) || maybe_pictographic(c) || is_regional_indicator(c)
            || c == '\u{FE0F}' || c == '\u{20E3}'
    })
}

pub fn is_emoji_grapheme(g: &str) -> bool {
    g.chars().any(|c| is_emoji_presentation(c) || c == '\u{FE0F}')
}

pub fn is_preferred_break(c: char) -> bool {
    matches!(c, '-' | '\u{058A}' | '\u{2010}' | '\u{2012}' | '\u{2013}' | '\u{2014}')
}

pub fn first_significant(s: &str) -> Option<char> {
    s.chars().find(|&c| !is_mark(c))
}

pub fn last_significant(s: &str) -> Option<char> {
    s.chars().rev().find(|&c| !is_mark(c))
}

pub fn ends_with_line_break_numeric_affix(s: &str) -> bool {
    last_significant(s).is_some_and(line_break_numeric_affix)
}

pub fn starts_with_decimal_digit(s: &str) -> bool {
    first_significant(s).is_some_and(is_digit)
}

/// `isNoSpaceWordInternalSymbol`.
pub fn is_word_internal_symbol(c: char) -> bool {
    if c.is_ascii() {
        let b = c as u8;
        return (33..=47).contains(&b) && b != 45
            || (58..=64).contains(&b) && b != 63
            || (91..=96).contains(&b)
            || (123..=126).contains(&b);
    }
    !no_space_word_break_after(c)
        && !is_emoji_presentation(c)
        && (matches!(c.general_category_group(),
            GeneralCategoryGroup::Punctuation | GeneralCategoryGroup::Symbol)
            || c.general_category() == GeneralCategory::PrivateUse)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_lengths() {
        assert!(utf16_len_is_1("a") && utf16_len_is_1("。"));
        assert!(!utf16_len_is_1("😀") && !utf16_len_is_1("ab") && !utf16_len_is_1(""));
        assert!(utf16_len_gt_1("😀") && utf16_len_gt_1("ab") && !utf16_len_gt_1("a"));
    }

    #[test]
    fn unicode_properties() {
        assert!(is_mark('\u{0301}') && is_mark('\u{0903}') && !is_mark('a'));
        assert!(is_digit('7') && is_digit('\u{0663}') && !is_digit('x') && !is_digit('½'));
        assert!(contains_arabic("abc \u{0628}") && !contains_arabic("abc"));
        assert!(is_cjk("a中") && is_cjk("\u{20000}") && is_cjk("한") && !is_cjk("abc"));
        assert!(is_emoji_presentation('😀') && !is_emoji_presentation('©'));
        assert!(text_may_contain_emoji("©") && text_may_contain_emoji("🇺🇸"));
        assert!(text_may_contain_emoji("1\u{FE0F}\u{20E3}") && !text_may_contain_emoji("plain"));
        assert!(is_emoji_grapheme("👩‍💻") && is_emoji_grapheme("❤\u{FE0F}") && !is_emoji_grapheme("❤"));
    }

    #[test]
    fn character_sets() {
        assert!(kinsoku_start('。') && !kinsoku_start('a'));
        assert!(kinsoku_end('「') && kinsoku_end('(') && !kinsoku_end(')'));
        assert!(left_sticky(',') && left_sticky('…') && !left_sticky('('));
        assert!(closing_quote('」') && line_break_numeric_affix('$') && line_break_numeric_affix('€'));
        assert!(line_break_numeric_affix('\u{1ECAC}') && !line_break_numeric_affix('a'));
        assert!(numeric_joiner('×') && keep_all_glue('\u{A0}') && keep_all_dash_break('–'));
        assert!(is_preferred_break('-') && !is_preferred_break('_'));
    }

    #[test]
    fn significant_code_points() {
        assert_eq!(first_significant("\u{0301}a"), Some('a'));
        assert_eq!(last_significant("$\u{0301}"), Some('$'));
        assert!(ends_with_line_break_numeric_affix("10%\u{0301}"));
        assert!(starts_with_decimal_digit("5km") && !starts_with_decimal_digit("km5"));
    }

    #[test]
    fn word_internal_symbols() {
        assert!(is_word_internal_symbol('/') && is_word_internal_symbol('_'));
        assert!(!is_word_internal_symbol('-') && !is_word_internal_symbol('?'));
        assert!(!is_word_internal_symbol('a'));
        assert!(is_word_internal_symbol('·') && is_word_internal_symbol('\u{E000}'));
        assert!(!is_word_internal_symbol('…') && !is_word_internal_symbol('😀'));
    }
}
