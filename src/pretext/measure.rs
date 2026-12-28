//! Measurement and preparation (`measurement.js`, `measureAnalysis`).

use std::collections::HashMap;
use std::rc::Rc;

use super::analysis::{analyze, can_continue_keep_all, ends_with_closing_quote, is_numeric_run};
use super::chars::*;
use super::{Breakable, Kind, Options, Prepared, Profile, WordBreak};

/// Browser services used during preparation. Offsets are UTF-8 bytes.
pub trait TextBackend {
    /// Word segments as `(start, is_word_like)`, contiguous and in order.
    fn words(&mut self, text: &str) -> Vec<(usize, bool)>;
    /// Grapheme start offsets, in order.
    fn graphemes(&mut self, text: &str) -> Vec<usize>;
    /// Canvas width of `text` in the CSS `font`.
    fn measure(&mut self, font: &str, text: &str) -> f64;
    /// DOM width of "😀" in `font`, if a document body is available.
    fn emoji_dom_width(&mut self, font: &str) -> Option<f64>;
    /// Drop cached browser objects (segmenters).
    fn clear(&mut self) {}
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FitMode {
    SumGraphemes,
    PairContext,
    SegmentPrefixes,
}

#[derive(Default)]
struct Metrics {
    width: f64,
    emoji_count: Option<usize>,
    fit: Option<(FitMode, Option<Rc<Breakable>>)>,
}

/// Owns the backend, the engine profile, and Pretext's measurement caches.
pub struct Engine<B> {
    pub backend: B,
    pub profile: Profile,
    metrics: HashMap<String, HashMap<String, Metrics>>,
    emoji_corrections: HashMap<String, f64>,
}

const MAX_PREFIX_FIT_GRAPHEMES: usize = 96;

fn bounds_with_end(mut starts: Vec<usize>, len: usize) -> Vec<usize> {
    starts.push(len);
    starts
}

/// `parseFontSize`: the first `(\d+(?:\.\d+)?)\s*px`, else 16.
fn parse_font_size(font: &str) -> f64 {
    let b = font.as_bytes();
    for i in 0..b.len() {
        let mut j = i;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j == i {
            continue;
        }
        let mut end = j;
        if b.get(j) == Some(&b'.') && b.get(j + 1).is_some_and(u8::is_ascii_digit) {
            end = j + 1;
            while end < b.len() && b[end].is_ascii_digit() {
                end += 1;
            }
        }
        let mut k = end;
        while k < b.len() && b[k].is_ascii_whitespace() {
            k += 1;
        }
        if b[k..].starts_with(b"px") {
            return font[i..end].parse().unwrap_or(16.0);
        }
    }
    16.0
}

impl<B: TextBackend> Engine<B> {
    pub fn new(backend: B, profile: Profile) -> Self {
        Self { backend, profile, metrics: HashMap::new(), emoji_corrections: HashMap::new() }
    }

    pub fn clear_cache(&mut self) {
        self.metrics.clear();
        self.emoji_corrections.clear();
        self.backend.clear();
    }

    fn metrics(&mut self, font: &str, text: &str) -> &mut Metrics {
        if !self.metrics.contains_key(font) {
            self.metrics.insert(font.to_owned(), HashMap::new());
        }
        let cache = self.metrics.get_mut(font).unwrap();
        if !cache.contains_key(text) {
            let width = self.backend.measure(font, text);
            cache.insert(text.to_owned(), Metrics { width, ..Default::default() });
        }
        cache.get_mut(text).unwrap()
    }

    /// `getCorrectedSegmentWidth`.
    fn width(&mut self, font: &str, text: &str, emoji_correction: f64) -> f64 {
        let width = self.metrics(font, text).width;
        if emoji_correction == 0.0 {
            return width;
        }
        let count = match self.metrics(font, text).emoji_count {
            Some(c) => c,
            None => {
                let starts = self.backend.graphemes(text);
                let bounds = bounds_with_end(starts, text.len());
                let c = bounds.windows(2).filter(|w| is_emoji_grapheme(&text[w[0]..w[1]])).count();
                self.metrics(font, text).emoji_count = Some(c);
                c
            }
        };
        width - count as f64 * emoji_correction
    }

    fn emoji_correction(&mut self, font: &str) -> f64 {
        if let Some(&c) = self.emoji_corrections.get(font) {
            return c;
        }
        let canvas = self.backend.measure(font, "\u{1F600}");
        let mut correction = 0.0;
        if canvas > parse_font_size(font) + 0.5 {
            if let Some(dom) = self.backend.emoji_dom_width(font) {
                if canvas - dom > 0.5 {
                    correction = canvas - dom;
                }
            }
        }
        self.emoji_corrections.insert(font.to_owned(), correction);
        correction
    }

    /// `getSegmentBreakableFitAdvances`.
    fn fit_advances(&mut self, font: &str, text: &str, corr: f64, mode: FitMode) -> Option<Rc<Breakable>> {
        if let Some((m, fit)) = &self.metrics(font, text).fit {
            if *m == mode {
                return fit.clone();
            }
        }
        let bounds = bounds_with_end(self.backend.graphemes(text), text.len());
        let graphemes: Vec<&str> = bounds.windows(2).map(|w| &text[w[0]..w[1]]).collect();
        let fit = (graphemes.len() > 1).then(|| {
            let mut advances = Vec::with_capacity(graphemes.len());
            if mode == FitMode::SumGraphemes {
                for g in &graphemes {
                    advances.push(self.width(font, g, corr));
                }
            } else if mode == FitMode::PairContext || graphemes.len() > MAX_PREFIX_FIT_GRAPHEMES {
                let mut prev_width: Option<f64> = None;
                for (i, g) in graphemes.iter().enumerate() {
                    let current = self.width(font, g, corr);
                    advances.push(match prev_width {
                        None => current,
                        Some(pw) => self.width(font, &text[bounds[i - 1]..bounds[i + 1]], corr) - pw,
                    });
                    prev_width = Some(current);
                }
            } else {
                let mut prefix_width = 0.0;
                for i in 1..bounds.len() {
                    let next = self.width(font, &text[..bounds[i]], corr);
                    advances.push(next - prefix_width);
                    prefix_width = next;
                }
            }
            Rc::new(Breakable { advances, bounds: bounds.clone() })
        });
        self.metrics(font, text).fit = Some((mode, fit.clone()));
        fit
    }

    pub fn prepare_with_segments(&mut self, text: &str, font: &str, options: Options) -> Prepared {
        let profile = self.profile;
        let analysis = analyze(text, &profile, options.white_space, options.word_break, &mut self.backend);
        let ls = options.letter_spacing;
        let keep_all = options.word_break == WordBreak::KeepAll;
        let corr = if text_may_contain_emoji(&analysis.normalized) { self.emoji_correction(font) } else { 0.0 };
        let hyphen = self.width(font, "-", corr) + if ls == 0.0 { 0.0 } else { ls * 2.0 };
        let space = self.width(font, " ", corr);
        let mut p = Prepared { line_fit_epsilon: profile.line_fit_epsilon, simple: true, ..Default::default() };
        if analysis.pieces.is_empty() {
            return p;
        }
        p.letter_spacing = ls;
        p.discretionary_hyphen_width = hyphen;
        p.tab_stop_advance = space * 8.0;
        p.simple = analysis.chunks.len() <= 1 && ls == 0.0;

        let push = |p: &mut Prepared, text: &str, w: f64, fit: f64, paint: f64, kind: Kind,
                    brk: Option<Rc<Breakable>>, pref: Option<Vec<usize>>, spacing: usize| {
            if !matches!(kind, Kind::Text | Kind::Space | Kind::ZeroWidthBreak) {
                p.simple = false;
            }
            p.segments.push(text.to_owned());
            p.widths.push(w);
            p.line_end_fit.push(fit);
            p.line_end_paint.push(paint);
            p.kinds.push(kind);
            p.breakable.push(brk);
            p.preferred_breaks.push(pref);
            p.spacing_graphemes.push(spacing);
        };

        let mut prepared_start = Vec::with_capacity(analysis.pieces.len());
        for piece in &analysis.pieces {
            prepared_start.push(p.widths.len());
            let (text, kind) = (piece.text.as_str(), piece.kind);
            match kind {
                Kind::SoftHyphen => {
                    push(&mut p, text, 0.0, hyphen, hyphen, kind, None, None, 0);
                    continue;
                }
                Kind::HardBreak => {
                    push(&mut p, text, 0.0, 0.0, 0.0, kind, None, None, 0);
                    continue;
                }
                Kind::Tab => {
                    push(&mut p, text, 0.0, 0.0, 0.0, kind, None, None, usize::from(ls != 0.0));
                    continue;
                }
                _ => {}
            }
            let units: Vec<(String, bool)> = if kind == Kind::Text && is_cjk(text) {
                self.cjk_units(text, keep_all)
                    .into_iter()
                    .map(|u| {
                        let overflow = keep_all || !is_cjk(&u);
                        (u, overflow)
                    })
                    .collect()
            } else {
                vec![(text.to_owned(), true)]
            };
            for (text, allow_overflow) in units {
                let spacing = if ls == 0.0 {
                    0
                } else if matches!(kind, Kind::ZeroWidthBreak) {
                    0
                } else {
                    self.backend.graphemes(&text).len()
                };
                let base = self.width(font, &text, corr);
                let w = if spacing > 1 { base + (spacing - 1) as f64 * ls } else { base };
                let base_fit = if matches!(kind, Kind::Space | Kind::PreservedSpace | Kind::ZeroWidthBreak) { 0.0 } else { w };
                let fit = if base_fit == 0.0 { 0.0 } else { base_fit + if spacing > 0 { ls } else { 0.0 } };
                let paint = if matches!(kind, Kind::Space | Kind::ZeroWidthBreak) { 0.0 } else { w };
                let (mut brk, mut pref) = (None, None);
                if allow_overflow && piece.word_like && utf16_len_gt_1(&text) {
                    let mode = if ls != 0.0 {
                        FitMode::SegmentPrefixes
                    } else if is_numeric_run(&text) {
                        FitMode::PairContext
                    } else if profile.prefer_prefix_widths_for_breakable_runs {
                        FitMode::SegmentPrefixes
                    } else {
                        FitMode::SumGraphemes
                    };
                    brk = self.fit_advances(font, &text, corr, mode);
                    if brk.is_some() && !keep_all {
                        pref = self.preferred_breaks(&text);
                    }
                }
                push(&mut p, &text, w, fit, paint, kind, brk, pref, spacing);
            }
        }
        let total = p.widths.len();
        let map = |i: usize| prepared_start.get(i).copied().unwrap_or(total);
        p.chunks = analysis
            .chunks
            .iter()
            .map(|c| super::Chunk { start: map(c.start), end: map(c.end), consumed_end: map(c.consumed_end) })
            .collect();
        p
    }

    /// `getBreakablePreferredBreaks`: 1-based grapheme ends after dashes.
    fn preferred_breaks(&mut self, text: &str) -> Option<Vec<usize>> {
        if !text.chars().any(is_preferred_break) {
            return None;
        }
        let bounds = bounds_with_end(self.backend.graphemes(text), text.len());
        let breaks: Vec<usize> = bounds
            .windows(2)
            .enumerate()
            .filter(|(_, w)| single(&text[w[0]..w[1]]).is_some_and(is_preferred_break))
            .map(|(i, _)| i + 1)
            .collect();
        (!breaks.is_empty()).then_some(breaks)
    }

    /// `buildBaseCjkUnits` followed by `mergeKeepAllTextUnits` under keep-all.
    fn cjk_units(&mut self, text: &str, keep_all: bool) -> Vec<String> {
        let carry = self.profile.carry_cjk_after_closing_quote;
        let bounds = bounds_with_end(self.backend.graphemes(text), text.len());
        let is = |g: &str, f: fn(char) -> bool| single(g).is_some_and(f);
        let ends_closing = ends_with_closing_quote;
        // (start, end) byte ranges of units.
        let mut units: Vec<(usize, usize)> = Vec::new();
        let (mut cjk, mut closing, mut single_end) = (false, false, false);
        for w in bounds.windows(2) {
            let g = &text[w[0]..w[1]];
            let g_cjk = is_cjk(g);
            let append = match units.last() {
                None => false,
                Some(_) => {
                    single_end
                        || is(g, kinsoku_start)
                        || is(g, left_sticky)
                        || carry && g_cjk && closing
                        || !cjk && !g_cjk
                }
            };
            if append {
                units.last_mut().unwrap().1 = w[1];
                cjk |= g_cjk;
                let g_closing = ends_closing(g);
                closing = if utf16_len_is_1(g) && is(g, left_sticky) { closing || g_closing } else { g_closing };
                single_end = false;
            } else {
                units.push((w[0], w[1]));
                cjk = g_cjk;
                closing = ends_closing(g);
                single_end = is(g, kinsoku_end);
            }
        }
        if keep_all && units.len() > 1 {
            let bap = self.profile.break_keep_all_after_punctuation;
            let mut merged: Vec<(usize, usize)> = Vec::new();
            let mut group: Option<(usize, bool)> = None;
            let flush = |merged: &mut Vec<(usize, usize)>, group: &mut Option<(usize, bool)>, end: usize| {
                if let Some((start, gcjk)) = group.take() {
                    if gcjk && start + 1 != end {
                        merged.push((units[start].0, units.get(end).map_or(text.len(), |u| u.0)));
                    } else {
                        merged.extend_from_slice(&units[start..end]);
                    }
                }
            };
            for i in 0..units.len() {
                if group.is_some() && !can_continue_keep_all(&text[units[i - 1].0..units[i - 1].1], bap) {
                    flush(&mut merged, &mut group, i);
                }
                let g = group.get_or_insert((i, false));
                g.1 |= is_cjk(&text[units[i].0..units[i].1]);
            }
            flush(&mut merged, &mut group, units.len());
            units = merged;
        }
        units.into_iter().map(|(a, b)| text[a..b].to_owned()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pretext::fake::engine;

    #[test]
    fn font_size() {
        assert_eq!(parse_font_size("italic 700 16px/24px Inter"), 16.0);
        assert_eq!(parse_font_size("13.5 px monospace"), 13.5);
        assert_eq!(parse_font_size("bold serif"), 16.0);
    }

    #[test]
    fn widths_and_fit_advances() {
        let p = engine().prepare_with_segments("ab cd", "16px x", Options::default());
        assert_eq!(p.segments, ["ab", " ", "cd"]);
        assert_eq!(p.widths, [16.0, 4.0, 16.0]);
        assert_eq!(p.line_end_fit, [16.0, 0.0, 16.0]);
        assert_eq!(p.line_end_paint, [16.0, 0.0, 16.0]);
        assert_eq!(p.breakable[0].as_ref().unwrap().advances, [8.0, 8.0]);
        assert_eq!(p.breakable[0].as_ref().unwrap().bounds, [0, 1, 2]);
        assert!(p.breakable[1].is_none() && p.simple);
        assert_eq!(p.tab_stop_advance, 32.0);
    }

    #[test]
    fn letter_spacing() {
        let o = Options { letter_spacing: 2.0, ..Default::default() };
        let p = engine().prepare_with_segments("abc d", "16px x", o);
        assert_eq!(p.widths[0], 24.0 + 4.0);
        assert_eq!(p.line_end_fit[0], 30.0);
        assert_eq!(p.discretionary_hyphen_width, 12.0);
        assert_eq!(p.breakable[0].as_ref().unwrap().advances, [8.0, 8.0, 8.0]);
        assert!(!p.simple);
        let o = Options { letter_spacing: -2.0, ..Default::default() };
        assert_eq!(engine().prepare_with_segments("abc", "16px x", o).widths[0], 20.0);
    }

    #[test]
    fn cjk_units_and_flags() {
        let p = engine().prepare_with_segments("日本語。", "16px x", Options::default());
        assert_eq!(p.segments, ["日", "本", "語。"]);
        let o = Options { word_break: WordBreak::KeepAll, ..Default::default() };
        assert_eq!(engine().prepare_with_segments("日本語。", "16px x", o).segments, ["日本語。"]);
        let pre = Options { white_space: crate::pretext::WhiteSpace::PreWrap, ..Default::default() };
        assert!(!engine().prepare_with_segments("a\tb", "16px x", pre).simple);
        assert!(!engine().prepare_with_segments("a\nb", "16px x", pre).simple);
        assert!(engine().prepare_with_segments("a\u{200B}b", "16px x", Options::default()).simple);
        assert!(!engine().prepare_with_segments("co\u{AD}op", "16px x", Options::default()).simple);
    }

    #[test]
    fn empty_and_preferred_breaks() {
        let p = engine().prepare_with_segments("   ", "16px x", Options::default());
        assert!(p.segments.is_empty() && p.chunks.is_empty() && p.simple);
        let p = engine().prepare_with_segments("www.a-b.com", "16px x", Options::default());
        assert_eq!(p.segments, ["www.a-b.com"]);
        assert_eq!(p.preferred_breaks[0], Some(vec![6]));
    }
}
