//! Line breaking (`line-break.js`) and line text (`line-text.js`).

use super::{Cursor, Kind, Line, LineRange, Prepared};

fn consumes_at_line_start(k: Kind) -> bool {
    matches!(k, Kind::Space | Kind::ZeroWidthBreak | Kind::SoftHyphen)
}

fn breaks_after(k: Kind) -> bool {
    matches!(k, Kind::Space | Kind::PreservedSpace | Kind::Tab | Kind::ZeroWidthBreak | Kind::SoftHyphen)
}

fn tab_advance(line_w: f64, stop: f64) -> f64 {
    if stop <= 0.0 {
        return 0.0;
    }
    let rem = line_w % stop;
    if rem.abs() <= 1e-6 { stop } else { stop - rem }
}

fn line_end_contribution(leading: f64, c: f64) -> f64 {
    if c == 0.0 { 0.0 } else { leading + c }
}

fn next_preferred(breaks: &[usize], mut i: usize, end: usize) -> usize {
    while i < breaks.len() && breaks[i] < end {
        i += 1;
    }
    i
}

/// Records a preferred (after-dash) break ending at grapheme `g_end`.
fn mark_preferred(pb: Option<&[usize]>, pbi: &mut usize, g_end: usize, w: f64, last: &mut Option<(usize, f64)>) {
    if pb.is_some_and(|pb| pb.get(*pbi) == Some(&g_end)) {
        *last = Some((g_end, w));
        *pbi += 1;
    }
}

impl Prepared {
    fn spaced(&self, i: usize) -> bool {
        self.letter_spacing != 0.0 && self.spacing_graphemes[i] > 0
    }

    fn leading_spacing(&self, has_content: bool, i: usize) -> f64 {
        if has_content && self.spaced(i) { self.letter_spacing } else { 0.0 }
    }

    fn whole_fit(&self, kind: Kind, i: usize, leading: f64, w: f64) -> f64 {
        let c = if kind == Kind::Tab {
            w + if self.spaced(i) { self.letter_spacing } else { 0.0 }
        } else {
            self.line_end_fit[i]
        };
        line_end_contribution(leading, c)
    }

    fn break_fit(&self, kind: Kind, i: usize, leading: f64) -> f64 {
        line_end_contribution(leading, if kind == Kind::Tab { 0.0 } else { self.line_end_fit[i] })
    }

    fn end_paint(&self, kind: Kind, i: usize, leading: f64, w: f64) -> f64 {
        line_end_contribution(leading, if kind == Kind::Tab { w } else { self.line_end_paint[i] })
    }

    fn terminal_spacing(&self, start: Cursor, end: Cursor) -> f64 {
        let ls = self.letter_spacing;
        if ls == 0.0 {
            return 0.0;
        }
        if end.grapheme > 0 {
            return if self.spacing_graphemes[end.segment] > 0 { ls } else { 0.0 };
        }
        for i in (start.segment..end.segment).rev() {
            match self.kinds[i] {
                Kind::Space | Kind::ZeroWidthBreak | Kind::HardBreak => continue,
                Kind::SoftHyphen if i + 1 == end.segment => return 0.0,
                Kind::SoftHyphen => continue,
                _ if i == start.segment && start.grapheme > 0 => return ls,
                _ => return if self.spacing_graphemes[i] > 0 { ls } else { 0.0 },
            }
        }
        0.0
    }

    fn skip_line_start(&self, mut i: usize, end: usize) -> usize {
        while i < end && consumes_at_line_start(self.kinds[i]) {
            i += 1;
        }
        i
    }

    /// `normalizePreparedLineStart`: the chunk to lay out, or `None` at the end.
    fn normalize_line_start(&self, cursor: &mut Cursor) -> Option<usize> {
        let n = self.widths.len();
        if cursor.segment >= n {
            return None;
        }
        let ci = self.chunks.partition_point(|c| c.consumed_end <= cursor.segment);
        let chunk = *self.chunks.get(ci)?;
        if cursor.grapheme > 0 {
            return Some(ci);
        }
        if chunk.start == chunk.end && cursor.segment == chunk.start {
            return Some(ci);
        }
        let s = self.skip_line_start(cursor.segment.max(chunk.start), chunk.end);
        if s < chunk.end {
            *cursor = Cursor { segment: s, grapheme: 0 };
            return Some(ci);
        }
        if chunk.consumed_end >= n {
            return None;
        }
        *cursor = Cursor { segment: chunk.consumed_end, grapheme: 0 };
        Some(ci + 1)
    }

    fn step(&self, cursor: &mut Cursor, chunk: usize, max_width: f64) -> Option<f64> {
        if self.simple { self.step_simple(cursor, max_width) } else { self.step_chunk(cursor, chunk, max_width) }
    }

    /// `stepPreparedLineGeometry`.
    pub(crate) fn step_line(&self, cursor: &mut Cursor, max_width: f64) -> Option<f64> {
        let chunk = self.normalize_line_start(cursor)?;
        self.step(cursor, chunk, max_width)
    }

    /// `stepPreparedSimpleLineGeometry`.
    fn step_simple(&self, cursor: &mut Cursor, max_width: f64) -> Option<f64> {
        let limit = max_width + self.line_fit_epsilon;
        let mut line_w = 0.0;
        let mut has = false;
        let mut end = *cursor;
        let mut pending: Option<(usize, f64)> = None;
        for i in cursor.segment..self.widths.len() {
            let kind = self.kinds[i];
            let breaks = breaks_after(kind);
            let sg = if i == cursor.segment { cursor.grapheme } else { 0 };
            let w = self.widths[i];
            if !has {
                match &self.breakable[i] {
                    Some(b) if sg > 0 || w > limit => {
                        let fa = &b.advances;
                        let pb = self.preferred_breaks[i].as_deref();
                        let mut pbi = pb.map_or(0, |pb| next_preferred(pb, 0, sg + 1));
                        let mut last_pref: Option<(usize, f64)> = None;
                        has = true;
                        line_w = fa[sg];
                        end = Cursor { segment: i, grapheme: sg + 1 };
                        mark_preferred(pb, &mut pbi, end.grapheme, line_w, &mut last_pref);
                        for g in sg + 1..fa.len() {
                            if line_w + fa[g] > limit {
                                if let Some((pe, pw)) = last_pref.filter(|p| p.0 > sg) {
                                    *cursor = Cursor { segment: i, grapheme: pe };
                                    return Some(pw);
                                }
                                *cursor = end;
                                return Some(line_w);
                            }
                            line_w += fa[g];
                            end = Cursor { segment: i, grapheme: g + 1 };
                            mark_preferred(pb, &mut pbi, g + 1, line_w, &mut last_pref);
                        }
                        if end == (Cursor { segment: i, grapheme: fa.len() }) {
                            end = Cursor { segment: i + 1, grapheme: 0 };
                        }
                    }
                    _ => {
                        has = true;
                        line_w = w;
                        end = Cursor { segment: i + 1, grapheme: 0 };
                    }
                }
                if breaks {
                    pending = Some((i + 1, line_w - w));
                }
                continue;
            }
            if line_w + w > limit {
                if breaks {
                    *cursor = Cursor { segment: i + 1, grapheme: 0 };
                    return Some(line_w);
                }
                if let Some((ps, pw)) = pending {
                    if end.segment > ps || end.segment == ps && end.grapheme > 0 {
                        *cursor = end;
                        return Some(line_w);
                    }
                    *cursor = Cursor { segment: ps, grapheme: 0 };
                    return Some(pw);
                }
                *cursor = end;
                return Some(line_w);
            }
            line_w += w;
            end = Cursor { segment: i + 1, grapheme: 0 };
            if breaks {
                pending = Some((i + 1, line_w - w));
            }
        }
        if !has {
            return None;
        }
        *cursor = end;
        Some(line_w)
    }

    /// `stepPreparedChunkLineGeometry`.
    fn step_chunk(&self, cursor: &mut Cursor, chunk_index: usize, max_width: f64) -> Option<f64> {
        let chunk = self.chunks[chunk_index];
        if chunk.start == chunk.end {
            *cursor = Cursor { segment: chunk.consumed_end, grapheme: 0 };
            return Some(0.0);
        }
        let mut st = ChunkLine {
            p: self,
            limit: max_width + self.line_fit_epsilon,
            start: *cursor,
            line_w: 0.0,
            has: false,
            end: *cursor,
            pending: None,
        };
        let start = *cursor;
        for i in start.segment..chunk.end {
            let kind = self.kinds[i];
            let breaks = breaks_after(kind);
            let sg = if i == start.segment { start.grapheme } else { 0 };
            let leading = self.leading_spacing(st.has, i);
            let w = if kind == Kind::Tab { tab_advance(st.line_w + leading, self.tab_stop_advance) } else { self.widths[i] };
            let advance = leading + w;
            let fit = self.whole_fit(kind, i, leading, w);
            if kind == Kind::SoftHyphen && sg == 0 {
                if st.has {
                    st.end = Cursor { segment: i + 1, grapheme: 0 };
                    let hw = st.line_w + self.discretionary_hyphen_width;
                    st.pending = Some(Pending { segment: i + 1, fit: hw, paint: hw, kind });
                }
                continue;
            }
            if !st.has {
                if sg > 0 || fit > st.limit && self.breakable[i].is_some() {
                    if let Some(line) = st.append_breakable(i, sg, cursor) {
                        return Some(line);
                    }
                } else {
                    st.start_at_segment(i, w);
                }
                st.update_pending(kind, breaks, i, w, leading, advance);
                continue;
            }
            if st.line_w + fit > st.limit {
                let cur_fit = st.line_w + self.break_fit(kind, i, leading);
                let cur_paint = st.line_w + self.end_paint(kind, i, leading, w);
                if let Some(p) = st.pending.filter(|p| p.kind == Kind::SoftHyphen && p.fit <= st.limit) {
                    return st.finish(cursor, Cursor { segment: p.segment, grapheme: 0 }, p.paint);
                }
                if breaks && cur_fit <= st.limit {
                    st.append_whole(i, advance);
                    return st.finish(cursor, Cursor { segment: i + 1, grapheme: 0 }, cur_paint);
                }
                if let Some(p) = st.pending.filter(|p| p.fit <= st.limit) {
                    if st.end.segment > p.segment || st.end.segment == p.segment && st.end.grapheme > 0 {
                        return st.finish_current(cursor);
                    }
                    return st.finish(cursor, Cursor { segment: p.segment, grapheme: 0 }, p.paint);
                }
                return st.finish_current(cursor);
            }
            st.append_whole(i, advance);
            st.update_pending(kind, breaks, i, w, leading, advance);
        }
        let end = Cursor { segment: chunk.consumed_end, grapheme: 0 };
        match st.pending {
            Some(p) if p.segment == chunk.consumed_end && st.end.grapheme == 0 => st.finish(cursor, end, p.paint),
            _ => {
                let w = st.line_w;
                st.finish(cursor, end, w)
            }
        }
    }

    fn grapheme_slice(&self, i: usize, from: usize, to: Option<usize>) -> &str {
        let s = &self.segments[i];
        &s[self.grapheme_offset(i, from)..to.map_or(s.len(), |t| self.grapheme_offset(i, t))]
    }

    /// Byte offset of grapheme `g` within segment `i`.
    pub fn grapheme_offset(&self, i: usize, g: usize) -> usize {
        let s = &self.segments[i];
        match &self.breakable[i] {
            Some(b) => b.bounds.get(g).copied().unwrap_or(s.len()),
            None => s.char_indices().nth(g).map_or(s.len(), |c| c.0),
        }
    }

    /// `buildLineTextFromRange`.
    pub(crate) fn line_text(&self, start: Cursor, end: Cursor) -> String {
        let mut text = String::new();
        let shy = end.segment > start.segment && self.kinds[end.segment - 1] == Kind::SoftHyphen;
        for i in start.segment..end.segment {
            if matches!(self.kinds[i], Kind::SoftHyphen | Kind::HardBreak) {
                continue;
            }
            if i == start.segment && start.grapheme > 0 {
                text.push_str(self.grapheme_slice(i, start.grapheme, None));
            } else {
                text.push_str(&self.segments[i]);
            }
        }
        if shy {
            text.push('-');
        }
        if end.grapheme > 0 {
            let from = if start.segment == end.segment { start.grapheme } else { 0 };
            text.push_str(self.grapheme_slice(end.segment, from, Some(end.grapheme)));
        }
        text
    }
}

#[derive(Clone, Copy)]
struct Pending {
    segment: usize,
    fit: f64,
    paint: f64,
    kind: Kind,
}

/// The mutable state of `stepPreparedChunkLineGeometry`'s closures.
struct ChunkLine<'a> {
    p: &'a Prepared,
    limit: f64,
    start: Cursor,
    line_w: f64,
    has: bool,
    end: Cursor,
    pending: Option<Pending>,
}

impl ChunkLine<'_> {
    fn finish(&self, cursor: &mut Cursor, end: Cursor, width: f64) -> Option<f64> {
        if !self.has {
            return None;
        }
        *cursor = end;
        Some(width + self.p.terminal_spacing(self.start, end))
    }

    fn finish_current(&self, cursor: &mut Cursor) -> Option<f64> {
        let w = match self.pending {
            Some(p) if p.kind == Kind::SoftHyphen && p.segment == self.end.segment && self.end.grapheme == 0 => p.paint,
            _ => self.line_w,
        };
        self.finish(cursor, self.end, w)
    }

    fn start_at_segment(&mut self, i: usize, w: f64) {
        self.has = true;
        self.end = Cursor { segment: i + 1, grapheme: 0 };
        self.line_w = w;
    }

    fn append_whole(&mut self, i: usize, advance: f64) {
        if !self.has {
            return self.start_at_segment(i, advance);
        }
        self.line_w += advance;
        self.end = Cursor { segment: i + 1, grapheme: 0 };
    }

    fn update_pending(&mut self, kind: Kind, breaks: bool, i: usize, w: f64, leading: f64, advance: f64) {
        if breaks {
            let base = self.line_w - advance;
            self.pending = Some(Pending {
                segment: i + 1,
                fit: base + self.p.break_fit(kind, i, leading),
                paint: base + self.p.end_paint(kind, i, leading, w),
                kind,
            });
        }
    }

    /// `appendBreakableSegmentFrom`: `Some` when the line finished inside it.
    fn append_breakable(&mut self, i: usize, sg: usize, cursor: &mut Cursor) -> Option<f64> {
        let p = self.p;
        let fa = &p.breakable[i].as_ref()?.advances;
        let pb = p.preferred_breaks[i].as_deref();
        let mut pbi = pb.map_or(0, |pb| next_preferred(pb, 0, sg + 1));
        let mut last_pref: Option<(usize, f64)> = None;
        for (g, &base) in fa.iter().enumerate().skip(sg) {
            if !self.has {
                self.has = true;
                self.end = Cursor { segment: i, grapheme: g + 1 };
                self.line_w = base;
            } else {
                let ls = p.letter_spacing;
                let candidate = self.line_w + if ls != 0.0 { base + ls } else { base };
                if candidate + if ls == 0.0 { 0.0 } else { ls } > self.limit {
                    if let Some((pe, pw)) = last_pref.filter(|l| l.0 > sg) {
                        return self.finish(cursor, Cursor { segment: i, grapheme: pe }, pw);
                    }
                    return self.finish_current(cursor);
                }
                self.line_w = candidate;
                self.end = Cursor { segment: i, grapheme: g + 1 };
            }
            mark_preferred(pb, &mut pbi, g + 1, self.line_w, &mut last_pref);
        }
        if self.has && self.end == (Cursor { segment: i, grapheme: fa.len() }) {
            self.end = Cursor { segment: i + 1, grapheme: 0 };
        }
        None
    }
}

/// `layoutNextLineRange`.
pub fn layout_next_line_range(p: &Prepared, start: Cursor, max_width: f64) -> Option<LineRange> {
    let mut end = start;
    let chunk = p.normalize_line_start(&mut end)?;
    let line_start = end;
    let width = p.step(&mut end, chunk, max_width)?;
    Some(LineRange { width, start: line_start, end })
}

/// `materializeLineRange`.
pub fn materialize_line_range(p: &Prepared, range: &LineRange) -> Line {
    Line { text: p.line_text(range.start, range.end), width: range.width, start: range.start, end: range.end }
}

/// `measureNaturalWidth`: the widest line at unlimited width.
pub fn measure_natural_width(p: &Prepared) -> f64 {
    let mut cursor = Cursor::default();
    let mut max = 0.0f64;
    while let Some(line) = layout_next_line_range(p, cursor, f64::INFINITY) {
        max = max.max(line.width);
        cursor = line.end;
    }
    max
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pretext::{fake::engine, Options, WhiteSpace};

    fn prep(text: &str, ws: WhiteSpace) -> Prepared {
        engine().prepare_with_segments(text, "16px x", Options { white_space: ws, ..Default::default() })
    }

    fn lines(p: &Prepared, width: f64) -> Vec<String> {
        let mut out = Vec::new();
        let mut c = Cursor::default();
        while let Some(r) = layout_next_line_range(p, c, width) {
            assert!(r.end != c, "cursor must advance");
            out.push(materialize_line_range(p, &r).text);
            c = r.end;
        }
        out
    }

    #[test]
    fn wraps_prose() {
        let p = prep("the quick brown fox", WhiteSpace::Normal);
        assert_eq!(lines(&p, 80.0), ["the quick ", "brown fox"]);
        assert_eq!(lines(&p, 40.0), ["the ", "quick ", "brown ", "fox"]);
        assert_eq!(measure_natural_width(&p), 19.0 * 8.0 - 3.0 * 4.0);
    }

    #[test]
    fn simple_and_chunk_paths_agree() {
        let mut p = prep("alpha beta gamma delta epsilon", WhiteSpace::Normal);
        assert!(p.simple);
        for width in [30.0, 50.0, 90.0, 150.0, f64::INFINITY] {
            let simple = lines(&p, width);
            p.simple = false;
            assert_eq!(simple, lines(&p, width), "width {width}");
            p.simple = true;
        }
    }

    #[test]
    fn breaks_oversized_words() {
        let p = prep("abcdefghij", WhiteSpace::Normal);
        assert_eq!(lines(&p, 30.0), ["abc", "def", "ghi", "j"]);
        assert_eq!(lines(&p, 1.0).len(), 10);
        assert_eq!(lines(&p, 0.0).len(), 10);
    }

    #[test]
    fn hard_breaks_and_tabs() {
        let p = prep("a\n\nb", WhiteSpace::PreWrap);
        assert_eq!(lines(&p, 100.0), ["a", "", "b"]);
        let p = prep("a\tb", WhiteSpace::PreWrap);
        let r = layout_next_line_range(&p, Cursor::default(), 100.0).unwrap();
        assert_eq!(r.width, 32.0 + 8.0);
    }

    #[test]
    fn soft_hyphen_materializes_dash() {
        let p = prep("abcd\u{AD}efgh", WhiteSpace::Normal);
        assert_eq!(lines(&p, 50.0), ["abcd-", "efgh"]);
        assert_eq!(lines(&p, 100.0), ["abcdefgh"]);
    }
}
