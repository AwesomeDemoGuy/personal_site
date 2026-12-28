//! Rich inline layout (`rich-inline.js`): runs of differently styled text
//! laid out as one paragraph, with collapsed whitespace between items.

use std::collections::HashMap;

use super::{measure_natural_width, Cursor, Engine, Options, Prepared, TextBackend};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichItem {
    pub text: String,
    pub font: String,
    pub letter_spacing: f64,
    /// `break: "never"`: the item is placed whole.
    pub break_never: bool,
    pub extra_width: f64,
}

#[derive(Debug)]
struct PreparedItem {
    break_never: bool,
    end: Cursor,
    extra_width: f64,
    gap_before: f64,
    natural_width: f64,
    prepared: Prepared,
    source_index: usize,
}

#[derive(Debug, Default)]
pub struct PreparedRich {
    items: Vec<PreparedItem>,
    by_source: Vec<Option<usize>>,
}

/// `item` indexes the prepared (non-empty) items, not the source items.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RichCursor {
    pub item: usize,
    pub segment: usize,
    pub grapheme: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RichFragmentRange {
    /// Index into the source items.
    pub item_index: usize,
    pub gap_before: f64,
    pub occupied_width: f64,
    pub start: Cursor,
    pub end: Cursor,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RichLineRange {
    pub fragments: Vec<RichFragmentRange>,
    pub width: f64,
    pub end: RichCursor,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RichFragment {
    pub range: RichFragmentRange,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RichLine {
    pub fragments: Vec<RichFragment>,
    pub width: f64,
    pub end: RichCursor,
}

fn collapsible(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0C' | '\r')
}

impl<B: TextBackend> Engine<B> {
    /// `prepareRichInline`.
    pub fn prepare_rich_inline(&mut self, items: &[RichItem]) -> PreparedRich {
        let mut out = PreparedRich { items: Vec::new(), by_source: vec![None; items.len()] };
        let mut space_widths: HashMap<(String, u64), f64> = HashMap::new();
        let mut collapsed = |e: &mut Self, font: &str, ls: f64| {
            *space_widths.entry((font.to_owned(), ls.to_bits())).or_insert_with(|| {
                let o = Options { letter_spacing: ls, ..Default::default() };
                let joined = measure_natural_width(&e.prepare_with_segments("A A", font, o));
                let compact = measure_natural_width(&e.prepare_with_segments("AA", font, o));
                (joined - compact).max(0.0)
            })
        };
        let mut pending_gap = 0.0;
        for (index, item) in items.iter().enumerate() {
            let ls = item.letter_spacing;
            let leading = item.text.starts_with(collapsible);
            let trailing = item.text.ends_with(collapsible);
            let trimmed = item.text.trim_matches(collapsible);
            if trimmed.is_empty() {
                if item.text.contains(collapsible) && pending_gap == 0.0 {
                    pending_gap = collapsed(self, &item.font, ls);
                }
                continue;
            }
            let gap_before = if pending_gap > 0.0 {
                pending_gap
            } else if leading {
                collapsed(self, &item.font, ls)
            } else {
                0.0
            };
            let prepared = self.prepare_with_segments(trimmed, &item.font, Options { letter_spacing: ls, ..Default::default() });
            let mut end = Cursor::default();
            let whole = prepared.step_line(&mut end, f64::INFINITY);
            pending_gap = if trailing { collapsed(self, &item.font, ls) } else { 0.0 };
            let Some(natural_width) = whole else { continue };
            out.by_source[index] = Some(out.items.len());
            out.items.push(PreparedItem {
                break_never: item.break_never,
                end,
                extra_width: item.extra_width,
                gap_before,
                natural_width,
                prepared,
                source_index: index,
            });
        }
        out
    }
}

/// `stepRichInlineLine`.
fn step(flow: &PreparedRich, max_width: f64, cursor: &mut RichCursor, mut collect: Option<&mut Vec<RichFragmentRange>>) -> Option<f64> {
    if cursor.item >= flow.items.len() {
        return None;
    }
    let safe = max_width.max(1.0);
    let mut line_w = 0.0;
    let mut remaining = safe;
    let mut ii = cursor.item;
    let mut seg = Cursor { segment: cursor.segment, grapheme: cursor.grapheme };
    let zero = Cursor::default();
    while ii < flow.items.len() {
        let item = &flow.items[ii];
        let mut fragment = |gap: f64, occupied: f64, start: Cursor, end: Cursor| {
            if let Some(c) = collect.as_deref_mut() {
                c.push(RichFragmentRange { item_index: item.source_index, gap_before: gap, occupied_width: occupied, start, end });
            }
        };
        if seg != zero && seg == item.end {
            ii += 1;
            seg = zero;
            continue;
        }
        let gap = if line_w == 0.0 { 0.0 } else { item.gap_before };
        let at_start = seg == zero;
        if item.break_never {
            if at_start {
                let occupied = item.natural_width + item.extra_width;
                if line_w > 0.0 && gap + occupied > remaining {
                    break;
                }
                fragment(gap, occupied, zero, item.end);
                line_w += gap + occupied;
                remaining = (safe - line_w).max(0.0);
            }
            ii += 1;
            seg = zero;
            continue;
        }
        let reserved = gap + item.extra_width;
        if line_w > 0.0 && reserved >= remaining {
            break;
        }
        if at_start && reserved + item.natural_width <= remaining {
            fragment(gap, item.natural_width + item.extra_width, zero, item.end);
            line_w += reserved + item.natural_width;
            remaining = (safe - line_w).max(0.0);
            ii += 1;
            seg = zero;
            continue;
        }
        let mut line_end = seg;
        let width = item.prepared.step_line(&mut line_end, (remaining - reserved).max(1.0));
        let Some(width) = width.filter(|_| line_end != seg) else {
            ii += 1;
            seg = zero;
            continue;
        };
        let occupied = width + item.extra_width;
        if line_w > 0.0 && at_start && gap + occupied > remaining {
            break;
        }
        if line_w > 0.0 && at_start && gap > 0.0 && line_end.segment == 0 && line_end.grapheme > 0 {
            let mut fresh = zero;
            if item.prepared.step_line(&mut fresh, (safe - item.extra_width).max(1.0)).is_some()
                && (fresh.segment, fresh.grapheme) > (line_end.segment, line_end.grapheme)
            {
                break;
            }
        }
        fragment(gap, occupied, seg, line_end);
        line_w += gap + occupied;
        remaining = (safe - line_w).max(0.0);
        if line_end == item.end {
            ii += 1;
            seg = zero;
            continue;
        }
        seg = line_end;
        break;
    }
    if line_w == 0.0 {
        return None;
    }
    *cursor = RichCursor { item: ii, segment: seg.segment, grapheme: seg.grapheme };
    Some(line_w)
}

/// `layoutNextRichInlineLineRange`.
pub fn layout_next_rich_inline_line_range(flow: &PreparedRich, max_width: f64, start: RichCursor) -> Option<RichLineRange> {
    let mut end = start;
    let mut fragments = Vec::new();
    let width = step(flow, max_width, &mut end, Some(&mut fragments))?;
    Some(RichLineRange { fragments, width, end })
}

/// `materializeRichInlineLineRange`.
pub fn materialize_rich_inline_line_range(flow: &PreparedRich, line: &RichLineRange) -> RichLine {
    let fragments = line
        .fragments
        .iter()
        .map(|f| {
            let item = &flow.items[flow.by_source[f.item_index].expect("rich inline item")];
            RichFragment { range: *f, text: item.prepared.line_text(f.start, f.end) }
        })
        .collect();
    RichLine { fragments, width: line.width, end: line.end }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pretext::fake::engine;

    fn item(text: &str) -> RichItem {
        RichItem { text: text.into(), font: "16px x".into(), ..Default::default() }
    }

    fn lines(flow: &PreparedRich, width: f64) -> Vec<Vec<(usize, String, f64)>> {
        let mut out = Vec::new();
        let mut c = RichCursor::default();
        while let Some(r) = layout_next_rich_inline_line_range(flow, width, c) {
            let line = materialize_rich_inline_line_range(flow, &r);
            out.push(line.fragments.into_iter().map(|f| (f.range.item_index, f.text, f.range.gap_before)).collect());
            c = r.end;
        }
        out
    }

    #[test]
    fn gaps_between_items() {
        let mut e = engine();
        let flow = e.prepare_rich_inline(&[item("Hello "), item("bold"), item(" "), item("world")]);
        assert_eq!(lines(&flow, 1000.0), [vec![(0, "Hello".into(), 0.0), (1, "bold".into(), 4.0), (3, "world".into(), 4.0)]]);
        let wrapped = lines(&flow, 90.0);
        assert_eq!(wrapped.len(), 2);
        assert_eq!(wrapped[1], [(3, "world".to_string(), 0.0)]);
    }

    #[test]
    fn splits_long_items_and_never_breaks() {
        let mut e = engine();
        let flow = e.prepare_rich_inline(&[item("aa bb cc dd"), RichItem { break_never: true, ..item(" chip") }]);
        let l = lines(&flow, 50.0);
        assert_eq!(l[0], [(0, "aa bb ".to_string(), 0.0)]);
        assert_eq!(l.last().unwrap().last().unwrap().1, "chip");
    }
}
