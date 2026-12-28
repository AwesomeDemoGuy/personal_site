//! Rust port of the parts of [Pretext](https://github.com/chenglou/pretext)
//! 0.0.8 (MIT, Copyright (c) 2026 Pretext contributors; see
//! `public/licenses/pretext.txt`) used by this site: text preparation, line breaking,
//! line materialization, natural width, and rich inline layout. Bidi metadata
//! and the unused public APIs are omitted; neither affects these results.
//!
//! Browser services (word/grapheme segmentation and font measurement) are
//! injected through [`TextBackend`]; layout itself only reads [`Prepared`].

mod analysis;
pub mod chars;
mod line_break;
mod measure;
mod rich;

#[cfg(feature = "hydrate")]
pub mod browser;

use std::rc::Rc;

pub use line_break::{layout_next_line_range, materialize_line_range, measure_natural_width};
pub use measure::{Engine, TextBackend};
pub use rich::{
    layout_next_rich_inline_line_range, materialize_rich_inline_line_range, PreparedRich,
    RichCursor, RichFragment, RichFragmentRange, RichItem, RichLine, RichLineRange,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Space,
    PreservedSpace,
    Tab,
    HardBreak,
    Glue,
    ZeroWidthBreak,
    SoftHyphen,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WhiteSpace {
    #[default]
    Normal,
    PreWrap,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WordBreak {
    #[default]
    Normal,
    KeepAll,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Options {
    pub white_space: WhiteSpace,
    pub word_break: WordBreak,
    pub letter_spacing: f64,
}

/// Browser-specific line-breaking settings (`getEngineProfile`). Outside the
/// line walker, `preferEarlySoftHyphenBreak` gives the same result as the
/// generic soft-hyphen rule, so layout does not read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Profile {
    pub line_fit_epsilon: f64,
    pub carry_cjk_after_closing_quote: bool,
    pub break_keep_all_after_punctuation: bool,
    pub prefer_prefix_widths_for_breakable_runs: bool,
    pub prefer_early_soft_hyphen_break: bool,
}

impl Default for Profile {
    /// The profile used without a `navigator`.
    fn default() -> Self {
        Self {
            line_fit_epsilon: 5e-3,
            carry_cjk_after_closing_quote: false,
            break_keep_all_after_punctuation: true,
            prefer_prefix_widths_for_breakable_runs: false,
            prefer_early_soft_hyphen_break: false,
        }
    }
}

impl Profile {
    pub fn from_user_agent(ua: &str, vendor: &str) -> Self {
        let safari = vendor == "Apple Computer, Inc."
            && ua.contains("Safari/")
            && !["Chrome/", "Chromium/", "CriOS/", "FxiOS/", "EdgiOS/"].iter().any(|s| ua.contains(s));
        let chromium = ["Chrome/", "Chromium/", "CriOS/", "Edg/"].iter().any(|s| ua.contains(s));
        Self {
            line_fit_epsilon: if safari { 1.0 / 64.0 } else { 5e-3 },
            carry_cjk_after_closing_quote: chromium,
            break_keep_all_after_punctuation: !safari,
            prefer_prefix_widths_for_breakable_runs: safari,
            prefer_early_soft_hyphen_break: safari,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub start: usize,
    pub end: usize,
    pub consumed_end: usize,
}

/// Per-grapheme fit advances of a segment that may break inside, with the
/// grapheme byte boundaries (`bounds.len() == advances.len() + 1`).
#[derive(Debug, PartialEq)]
pub struct Breakable {
    pub advances: Vec<f64>,
    pub bounds: Vec<usize>,
}

/// Prepared text (`prepareWithSegments`). Arrays have one entry per segment.
#[derive(Clone, Debug, Default)]
pub struct Prepared {
    pub segments: Vec<String>,
    pub kinds: Vec<Kind>,
    pub widths: Vec<f64>,
    pub line_end_fit: Vec<f64>,
    pub line_end_paint: Vec<f64>,
    pub breakable: Vec<Option<Rc<Breakable>>>,
    pub preferred_breaks: Vec<Option<Vec<usize>>>,
    pub spacing_graphemes: Vec<usize>,
    pub letter_spacing: f64,
    pub discretionary_hyphen_width: f64,
    pub tab_stop_advance: f64,
    pub chunks: Vec<Chunk>,
    pub simple: bool,
    pub line_fit_epsilon: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub segment: usize,
    pub grapheme: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineRange {
    pub width: f64,
    pub start: Cursor,
    pub end: Cursor,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub width: f64,
    pub start: Cursor,
    pub end: Cursor,
}

#[cfg(test)]
pub(crate) mod fake {
    use unicode_segmentation::UnicodeSegmentation;

    /// Deterministic backend: Unicode word/grapheme bounds and per-char widths.
    pub struct FakeBackend;

    pub fn char_width(c: char) -> f64 {
        if c == ' ' {
            4.0
        } else if super::chars::is_cjk_code_point(c) {
            16.0
        } else {
            8.0
        }
    }

    impl super::TextBackend for FakeBackend {
        fn words(&mut self, text: &str) -> Vec<(usize, bool)> {
            text.split_word_bound_indices()
                .map(|(i, w)| (i, w.chars().any(char::is_alphanumeric)))
                .collect()
        }
        fn graphemes(&mut self, text: &str) -> Vec<usize> {
            text.grapheme_indices(true).map(|(i, _)| i).collect()
        }
        fn measure(&mut self, _font: &str, text: &str) -> f64 {
            text.chars().map(char_width).sum()
        }
        fn emoji_dom_width(&mut self, _font: &str) -> Option<f64> {
            None
        }
    }

    pub fn engine() -> super::Engine<FakeBackend> {
        super::Engine::new(FakeBackend, super::Profile::default())
    }
}
