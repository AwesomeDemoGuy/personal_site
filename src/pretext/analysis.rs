//! Text analysis (`analysis.js`): whitespace normalization, segmentation
//! merge rules, and hard-break chunks. Offsets are UTF-8 bytes.

use super::chars::*;
use super::{Chunk, Kind, Profile, TextBackend, WhiteSpace, WordBreak};

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub text: String,
    pub word_like: bool,
    pub kind: Kind,
    pub start: usize,
}

#[derive(Debug, Default)]
pub struct Analysis {
    pub normalized: String,
    pub chunks: Vec<Chunk>,
    pub pieces: Vec<Piece>,
}

fn piece(text: impl Into<String>, word_like: bool, kind: Kind, start: usize) -> Piece {
    Piece { text: text.into(), word_like, kind, start }
}

pub fn analyze(
    text: &str,
    profile: &Profile,
    white_space: WhiteSpace,
    word_break: WordBreak,
    backend: &mut impl TextBackend,
) -> Analysis {
    let pre = white_space == WhiteSpace::PreWrap;
    let normalized = if pre { normalize_pre_wrap(text) } else { normalize_normal(text) };
    if normalized.is_empty() {
        return Analysis::default();
    }
    let words = backend.words(&normalized);
    let mut pieces = build_merged(&normalized, &words, profile, pre);
    if word_break == WordBreak::KeepAll {
        pieces = merge_keep_all(&normalized, pieces, profile.break_keep_all_after_punctuation);
    }
    let chunks = compile_chunks(&pieces, pre);
    Analysis { normalized, chunks, pieces }
}

fn normalize_normal(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_run = false;
    for c in text.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C') {
            if !in_run {
                out.push(' ');
            }
            in_run = true;
        } else {
            out.push(c);
            in_run = false;
        }
    }
    let trimmed = out.strip_prefix(' ').unwrap_or(&out);
    trimmed.strip_suffix(' ').unwrap_or(trimmed).to_owned()
}

fn normalize_pre_wrap(text: &str) -> String {
    text.replace("\r\n", "\n").replace(['\r', '\x0C'], "\n")
}

fn classify(c: char, pre: bool) -> Kind {
    match c {
        ' ' if pre => Kind::PreservedSpace,
        '\t' if pre => Kind::Tab,
        '\n' if pre => Kind::HardBreak,
        ' ' => Kind::Space,
        '\u{A0}' | '\u{202F}' | '\u{2060}' | '\u{FEFF}' => Kind::Glue,
        '\u{200B}' => Kind::ZeroWidthBreak,
        '\u{AD}' => Kind::SoftHyphen,
        _ => Kind::Text,
    }
}

fn split_by_break_kind(segment: &str, word_like: bool, start: usize, pre: bool) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    for (offset, c) in segment.char_indices() {
        let kind = classify(c, pre);
        let wl = kind == Kind::Text && word_like;
        match pieces.last_mut() {
            Some(p) if p.kind == kind && p.word_like == wl => p.text.push(c),
            _ => pieces.push(piece(c, wl, kind, start + offset)),
        }
    }
    pieces
}

fn is_escaped_quote_cluster(s: &str) -> bool {
    let mut saw = false;
    for c in s.chars() {
        if c == '\\' || is_mark(c) {
            continue;
        }
        if !(kinsoku_end(c) || left_sticky(c) || forward_sticky_glue(c)) {
            return false;
        }
        saw = true;
    }
    saw
}

fn is_left_sticky_segment(s: &str) -> bool {
    if is_escaped_quote_cluster(s) {
        return true;
    }
    let mut saw = false;
    for c in s.chars() {
        if left_sticky(c) || line_break_numeric_affix(c) {
            saw = true;
        } else if !(saw && is_mark(c)) {
            return false;
        }
    }
    saw
}

fn is_cjk_line_start_prohibited(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| kinsoku_start(c) || left_sticky(c))
}

fn is_forward_sticky_cluster(s: &str) -> bool {
    is_escaped_quote_cluster(s)
        || !s.is_empty()
            && s.chars().all(|c| {
                kinsoku_end(c) || forward_sticky_glue(c) || is_mark(c) || line_break_numeric_affix(c)
            })
}

pub fn ends_with_closing_quote(s: &str) -> bool {
    for c in s.chars().rev() {
        if closing_quote(c) {
            return true;
        }
        if !left_sticky(c) {
            return false;
        }
    }
    false
}

fn build_merged(normalized: &str, words: &[(usize, bool)], profile: &Profile, pre: bool) -> Vec<Piece> {
    struct M {
        p: Piece,
        run: Option<char>,
        cjk: bool,
        arabic: bool,
        closing: bool,
        myanmar: bool,
        arabic_punct: bool,
    }
    let mut merged: Vec<M> = Vec::new();
    for (wi, &(start, word_like)) in words.iter().enumerate() {
        let end = words.get(wi + 1).map_or(normalized.len(), |w| w.0);
        for pc in split_by_break_kind(&normalized[start..end], word_like, start, pre) {
            let is_text = pc.kind == Kind::Text;
            let run = (is_text && !pc.word_like && utf16_len_is_1(&pc.text) && pc.text != "-" && pc.text != "\u{2014}")
                .then(|| pc.text.chars().next().unwrap());
            let cjk = is_cjk(&pc.text);
            let arabic = contains_arabic(&pc.text);
            let last = pc.text.chars().last();
            let closing = ends_with_closing_quote(&pc.text);
            let myanmar = last.is_some_and(myanmar_medial_glue);
            let prev = merged.last_mut().filter(|m| is_text && m.p.kind == Kind::Text);
            let append = |prev: &mut M, pc: &Piece| {
                prev.run = None;
                prev.p.text.push_str(&pc.text);
                prev.p.word_like |= pc.word_like;
                prev.cjk |= cjk;
                prev.arabic |= arabic;
                prev.closing = closing;
                prev.myanmar = myanmar;
                prev.arabic_punct = prev.arabic && last.is_some_and(arabic_no_space_trailing);
            };
            match prev {
                Some(prev) if profile.carry_cjk_after_closing_quote && cjk && prev.cjk && prev.closing => {
                    append(prev, &pc)
                }
                Some(prev) if is_cjk_line_start_prohibited(&pc.text) && prev.cjk => append(prev, &pc),
                Some(prev) if prev.myanmar => append(prev, &pc),
                Some(prev) if pc.word_like && arabic && prev.arabic_punct => {
                    append(prev, &pc);
                    prev.p.word_like = true;
                }
                Some(prev) if run.is_some() && prev.run == run => prev.p.text.push_str(&pc.text),
                Some(prev)
                    if !pc.word_like
                        && !prev.cjk
                        && (is_left_sticky_segment(&pc.text) || pc.text == "-" && prev.p.word_like) =>
                {
                    append(prev, &pc)
                }
                _ => merged.push(M {
                    p: pc,
                    run,
                    cjk,
                    arabic,
                    closing,
                    myanmar,
                    arabic_punct: arabic && last.is_some_and(arabic_no_space_trailing),
                }),
            }
        }
    }

    for i in 1..merged.len() {
        let (a, b) = merged.split_at_mut(i);
        let (prev, cur) = (&mut a[i - 1], &mut b[0]);
        if cur.p.kind == Kind::Text
            && !cur.p.word_like
            && is_escaped_quote_cluster(&cur.p.text)
            && prev.p.kind == Kind::Text
            && !prev.cjk
        {
            prev.p.text.push_str(&std::mem::take(&mut cur.p.text));
            prev.p.word_like |= cur.p.word_like;
        }
    }

    let mut pieces: Vec<Piece> = merged.into_iter().map(|m| m.p).collect();
    let mut prefixes: Vec<Vec<String>> = vec![Vec::new(); pieces.len()];
    let mut next_live: Option<usize> = None;
    for i in (0..pieces.len()).rev() {
        if pieces[i].text.is_empty() {
            continue;
        }
        if let Some(n) = next_live {
            let p = &pieces[i];
            if p.kind == Kind::Text
                && !p.word_like
                && pieces[n].kind == Kind::Text
                && (is_forward_sticky_cluster(&p.text) || p.text == "-" && starts_with_decimal_digit(&pieces[n].text))
            {
                let text = std::mem::take(&mut pieces[i].text);
                prefixes[n].push(text);
                pieces[n].start = pieces[i].start;
                continue;
            }
        }
        next_live = Some(i);
    }
    for (p, prefix) in pieces.iter_mut().zip(prefixes) {
        if !prefix.is_empty() {
            let mut text: String = prefix.into_iter().rev().collect();
            text.push_str(&p.text);
            p.text = text;
        }
    }
    pieces.retain(|p| !p.text.is_empty());

    let pieces = merge_glue(pieces);
    let pieces = merge_url_like(pieces);
    let pieces = merge_url_query(pieces);
    let pieces = merge_numeric(pieces);
    let pieces = split_hyphenated_numeric(pieces);
    let pieces = merge_no_space_word_chains(pieces);
    let mut pieces = carry_forward_sticky_across_cjk(pieces);

    for i in 0..pieces.len().saturating_sub(1) {
        let Some(marks) = pieces[i].text.strip_prefix(' ') else { continue };
        if marks.is_empty() || !marks.chars().all(is_mark) {
            continue;
        }
        if !matches!(pieces[i].kind, Kind::Space | Kind::PreservedSpace)
            || pieces[i + 1].kind != Kind::Text
            || !contains_arabic(&pieces[i + 1].text)
        {
            continue;
        }
        let marks = marks.to_owned();
        pieces[i].text = " ".into();
        pieces[i].word_like = false;
        pieces[i + 1].text.insert_str(0, &marks);
        pieces[i + 1].start = pieces[i].start + 1;
    }
    pieces
}

fn is_text_run_boundary(kind: Kind) -> bool {
    matches!(kind, Kind::Space | Kind::PreservedSpace | Kind::ZeroWidthBreak | Kind::HardBreak)
}

fn is_url_like_run_start(pieces: &[Piece], i: usize) -> bool {
    let text = &pieces[i].text;
    if text.starts_with("www.") {
        return true;
    }
    let scheme = text.strip_suffix(':').is_some_and(|s| {
        let mut cs = s.chars();
        cs.next().is_some_and(|c| c.is_ascii_alphabetic())
            && cs.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    });
    scheme && pieces.get(i + 1).is_some_and(|n| n.kind == Kind::Text && n.text == "//")
}

fn merge_url_like(mut pieces: Vec<Piece>) -> Vec<Piece> {
    let starts: Vec<bool> = (0..pieces.len()).map(|i| is_url_like_run_start(&pieces, i)).collect();
    for i in 0..pieces.len() {
        if pieces[i].kind != Kind::Text || !starts[i] {
            continue;
        }
        let mut j = i + 1;
        while j < pieces.len() && !is_text_run_boundary(pieces[j].kind) {
            let part = std::mem::take(&mut pieces[j].text);
            pieces[i].word_like = true;
            pieces[j].kind = Kind::Text;
            pieces[i].text.push_str(&part);
            j += 1;
            if part.contains('?') {
                break;
            }
        }
    }
    pieces.retain(|p| !p.text.is_empty());
    pieces
}

fn merge_url_query(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out = Vec::with_capacity(pieces.len());
    let mut i = 0;
    while i < pieces.len() {
        let t = &pieces[i].text;
        let boundary = t.contains('?') && (t.contains("://") || t.starts_with("www."));
        out.push(pieces[i].clone());
        i += 1;
        if boundary && i < pieces.len() && !is_text_run_boundary(pieces[i].kind) {
            let start = pieces[i].start;
            let mut text = String::new();
            while i < pieces.len() && !is_text_run_boundary(pieces[i].kind) {
                text.push_str(&pieces[i].text);
                i += 1;
            }
            out.push(piece(text, true, Kind::Text, start));
        }
    }
    out
}

fn contains_digit(s: &str) -> bool {
    s.chars().any(is_digit)
}

pub fn is_numeric_run(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| is_digit(c) || numeric_joiner(c))
}

fn merge_numeric(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::with_capacity(pieces.len());
    let mut i = 0;
    while i < pieces.len() {
        let p = &pieces[i];
        i += 1;
        if p.kind == Kind::Text && is_numeric_run(&p.text) && contains_digit(&p.text) {
            let mut text = p.text.clone();
            while i < pieces.len() && pieces[i].kind == Kind::Text && is_numeric_run(&pieces[i].text) {
                text.push_str(&pieces[i].text);
                i += 1;
            }
            out.push(piece(text, true, Kind::Text, p.start));
        } else {
            out.push(p.clone());
        }
    }
    out
}

fn split_hyphenated_numeric(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out = Vec::with_capacity(pieces.len());
    for p in pieces {
        if p.kind == Kind::Text && p.text.contains('-') {
            let parts: Vec<&str> = p.text.split('-').collect();
            if parts.iter().all(|s| !s.is_empty() && contains_digit(s) && is_numeric_run(s)) {
                let mut offset = 0;
                for (j, part) in parts.iter().enumerate() {
                    let text = if j + 1 < parts.len() { format!("{part}-") } else { part.to_string() };
                    let len = text.len();
                    out.push(piece(text, true, Kind::Text, p.start + offset));
                    offset += len;
                }
                continue;
            }
        }
        out.push(p);
    }
    out
}

fn is_word_internal_symbol_segment(s: &str) -> bool {
    let mut saw = false;
    for c in s.chars().filter(|&c| !is_mark(c)) {
        if !is_word_internal_symbol(c) {
            return false;
        }
        saw = true;
    }
    saw
}

fn ends_with_no_space_word_joiner(s: &str) -> bool {
    last_significant(s).is_some_and(|c| is_word_internal_symbol(c) || line_break_numeric_affix(c))
}

fn can_join_no_space(left: &Piece, right: &Piece) -> bool {
    let left_symbol = !left.word_like && is_word_internal_symbol_segment(&left.text);
    let right_symbol = !right.word_like && is_word_internal_symbol_segment(&right.text);
    let left_affix = ends_with_line_break_numeric_affix(&left.text);
    let left_joiner = (left.word_like || left_affix) && ends_with_no_space_word_joiner(&left.text);
    if !left_symbol && !right_symbol && !left_joiner || is_cjk(&left.text) || is_cjk(&right.text) {
        return false;
    }
    (left.word_like || left_symbol || left_affix) && (right.word_like || right_symbol)
}

fn merge_no_space_word_chains(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::with_capacity(pieces.len());
    let mut i = 0;
    while i < pieces.len() {
        let mut p = pieces[i].clone();
        let mut j = i + 1;
        if p.kind == Kind::Text {
            while j < pieces.len() && pieces[j].kind == Kind::Text && can_join_no_space(&pieces[j - 1], &pieces[j]) {
                p.text.push_str(&pieces[j].text);
                p.word_like |= pieces[j].word_like;
                j += 1;
            }
        }
        out.push(p);
        i = j;
    }
    out
}

fn merge_glue(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::with_capacity(pieces.len());
    let n = pieces.len();
    let mut read = 0;
    let take_glue = |read: &mut usize| {
        let mut glue = String::new();
        while *read < n && pieces[*read].kind == Kind::Glue {
            glue.push_str(&pieces[*read].text);
            *read += 1;
        }
        glue
    };
    while read < n {
        let mut cur = pieces[read].clone();
        if cur.kind == Kind::Glue {
            let glue = take_glue(&mut read);
            if read < n && pieces[read].kind == Kind::Text {
                cur = piece(glue + &pieces[read].text, pieces[read].word_like, Kind::Text, cur.start);
                read += 1;
            } else {
                out.push(piece(glue, false, Kind::Glue, cur.start));
                continue;
            }
        } else {
            read += 1;
        }
        if cur.kind == Kind::Text {
            while read < n && pieces[read].kind == Kind::Glue {
                cur.text.push_str(&take_glue(&mut read));
                if read < n && pieces[read].kind == Kind::Text {
                    cur.text.push_str(&pieces[read].text);
                    cur.word_like |= pieces[read].word_like;
                    read += 1;
                }
            }
        }
        out.push(cur);
    }
    out
}

fn split_trailing_forward_sticky(text: &str) -> Option<usize> {
    let mut split = text.len();
    for (i, c) in text.char_indices().rev() {
        if !(is_mark(c) || kinsoku_end(c) || forward_sticky_glue(c)) {
            break;
        }
        split = i;
    }
    (split > 0 && split < text.len()).then_some(split)
}

fn carry_forward_sticky_across_cjk(mut pieces: Vec<Piece>) -> Vec<Piece> {
    for i in 0..pieces.len().saturating_sub(1) {
        if pieces[i].kind != Kind::Text || pieces[i + 1].kind != Kind::Text {
            continue;
        }
        if !is_cjk(&pieces[i].text) || !is_cjk(&pieces[i + 1].text) {
            continue;
        }
        let Some(split) = split_trailing_forward_sticky(&pieces[i].text) else { continue };
        let tail = pieces[i].text.split_off(split);
        pieces[i + 1].text.insert_str(0, &tail);
        pieces[i + 1].start = pieces[i].start + split;
    }
    pieces
}

pub fn can_continue_keep_all(prev: &str, break_after_punctuation: bool) -> bool {
    let last = prev.chars().last();
    if last.is_some_and(keep_all_glue) {
        return false;
    }
    !break_after_punctuation
        || !last.is_some_and(|c| kinsoku_start(c) || left_sticky(c) || keep_all_dash_break(c))
}

fn merge_keep_all(normalized: &str, pieces: Vec<Piece>, break_after_punctuation: bool) -> Vec<Piece> {
    if pieces.len() <= 1 {
        return pieces;
    }
    let mut out = Vec::with_capacity(pieces.len());
    let mut group: Option<(usize, bool)> = None;
    let flush = |out: &mut Vec<Piece>, group: &mut Option<(usize, bool)>, end: usize| {
        let Some((start, cjk)) = group.take() else { return };
        if cjk && start + 1 != end {
            let to = pieces.get(end).map_or(normalized.len(), |p| p.start);
            let wl = pieces[start..end].iter().any(|p| p.word_like);
            out.push(piece(&normalized[pieces[start].start..to], wl, Kind::Text, pieces[start].start));
        } else {
            out.extend(pieces[start..end].iter().map(|p| Piece { kind: Kind::Text, ..p.clone() }));
        }
    };
    for (i, p) in pieces.iter().enumerate() {
        if p.kind == Kind::Text {
            if group.is_some() && !can_continue_keep_all(&pieces[i - 1].text, break_after_punctuation) {
                flush(&mut out, &mut group, i);
            }
            let g = group.get_or_insert((i, false));
            g.1 |= is_cjk(&p.text);
            continue;
        }
        flush(&mut out, &mut group, i);
        out.push(p.clone());
    }
    flush(&mut out, &mut group, pieces.len());
    out
}

fn compile_chunks(pieces: &[Piece], pre: bool) -> Vec<Chunk> {
    let n = pieces.len();
    if n == 0 {
        return Vec::new();
    }
    if !pre {
        return vec![Chunk { start: 0, end: n, consumed_end: n }];
    }
    let mut chunks = Vec::new();
    let mut start = 0;
    for (i, p) in pieces.iter().enumerate() {
        if p.kind == Kind::HardBreak {
            chunks.push(Chunk { start, end: i, consumed_end: i + 1 });
            start = i + 1;
        }
    }
    if start < n {
        chunks.push(Chunk { start, end: n, consumed_end: n });
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pretext::fake::FakeBackend;

    fn run(text: &str, ws: WhiteSpace, wb: WordBreak) -> Vec<(String, Kind)> {
        analyze(text, &Profile::default(), ws, wb, &mut FakeBackend)
            .pieces
            .into_iter()
            .map(|p| (p.text, p.kind))
            .collect()
    }

    fn texts(text: &str) -> Vec<String> {
        run(text, WhiteSpace::Normal, WordBreak::Normal).into_iter().map(|p| p.0).collect()
    }

    #[test]
    fn prose_and_punctuation() {
        assert_eq!(texts("  Hello,  world!\n"), ["Hello,", " ", "world!"]);
        assert_eq!(texts("(don't) stop"), ["(don't)", " ", "stop"]);
    }

    #[test]
    fn urls_and_numbers() {
        assert_eq!(texts("see https://x.com/a?b=c now"), ["see", " ", "https://x.com/a?", "b=c", " ", "now"]);
        assert_eq!(texts("1,000.50 and -5"), ["1,000.50", " ", "and", " ", "-5"]);
        assert_eq!(texts("2020-01-02"), ["2020-", "01-", "02"]);
    }

    #[test]
    fn glue_and_soft_hyphen() {
        let r = run("a\u{A0}b co\u{AD}op", WhiteSpace::Normal, WordBreak::Normal);
        assert_eq!(r[0], ("a\u{A0}b".into(), Kind::Text));
        assert_eq!(r[3], ("\u{AD}".into(), Kind::SoftHyphen));
    }

    #[test]
    fn pre_wrap_breaks() {
        let a = analyze("a\tb\n\nc ", &Profile::default(), WhiteSpace::PreWrap, WordBreak::Normal, &mut FakeBackend);
        let kinds: Vec<Kind> = a.pieces.iter().map(|p| p.kind).collect();
        use Kind::*;
        assert_eq!(kinds, [Text, Tab, Text, HardBreak, HardBreak, Text, PreservedSpace]);
        assert_eq!(a.chunks.len(), 3);
        assert_eq!(a.chunks[1], Chunk { start: 4, end: 4, consumed_end: 5 });
    }

    #[test]
    fn cjk_kinsoku_and_keep_all() {
        assert_eq!(texts("日本。"), ["日", "本。"]);
        assert_eq!(run("日本語", WhiteSpace::Normal, WordBreak::Normal).len(), 3);
        assert_eq!(run("日本語 x", WhiteSpace::Normal, WordBreak::KeepAll)[0].0, "日本語");
        assert_eq!(run("日、本", WhiteSpace::Normal, WordBreak::KeepAll).len(), 2);
    }
}
