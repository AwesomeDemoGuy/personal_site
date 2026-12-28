//! Plain text blocks (paragraphs, headings, the PGP key) rendered as
//! absolutely positioned lines (`createInstance`).

use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

use super::controller::{computed, css_px, document, js_trim, set_style, typography, Block, Obstacles};
use super::geometry::{free_segments, MIN_LINE_WIDTH};
use crate::pretext::{browser, layout_next_line_range, materialize_line_range, measure_natural_width, Cursor, Options, Prepared, WhiteSpace};

const PRE_WRAP: Options = Options { white_space: WhiteSpace::PreWrap, word_break: crate::pretext::WordBreak::Normal, letter_spacing: 0.0 };

struct PoolLine {
    el: HtmlElement,
    css: String,
    text: String,
}

/// Reusable absolutely positioned `.flow-line` spans of one block.
pub struct LinePool {
    parent: HtmlElement,
    extra_css: &'static str,
    aria_hidden: bool,
    lines: Vec<PoolLine>,
}

impl LinePool {
    pub fn new(parent: HtmlElement, extra_css: &'static str, aria_hidden: bool) -> Self {
        Self { parent, extra_css, aria_hidden, lines: Vec::new() }
    }

    /// Positions line `i` (creating it if needed). Writes only on change.
    pub fn place(&mut self, i: usize, top: f64, left: f64, line_height: f64, font: Option<&str>) -> &HtmlElement {
        if i == self.lines.len() {
            let el: HtmlElement = document().create_element("span").unwrap().unchecked_into();
            el.set_class_name("flow-line");
            if self.aria_hidden {
                let _ = el.set_attribute("aria-hidden", "true");
            }
            let _ = self.parent.append_child(&el);
            self.lines.push(PoolLine { el, css: String::new(), text: String::new() });
        }
        let font = font.map_or(String::new(), |f| format!("font:{f};"));
        let css = format!("position:absolute;{}line-height:{line_height}px;{font}top:{top}px;left:{left}px", self.extra_css);
        let line = &mut self.lines[i];
        if line.css != css {
            line.el.style().set_css_text(&css);
            line.css = css;
        }
        &line.el
    }

    /// Sets plain text content of line `i` when it changed.
    pub fn set_text(&mut self, i: usize, text: &str) {
        let line = &mut self.lines[i];
        if line.text != text {
            line.el.set_text_content(Some(text));
            line.text = text.to_owned();
        }
    }

    pub fn hide_from(&mut self, n: usize) {
        for line in self.lines.iter_mut().skip(n) {
            if !line.css.ends_with("display:none") {
                line.css.push_str(";display:none");
                line.el.style().set_css_text(&line.css);
            }
        }
    }
}

#[derive(PartialEq)]
pub struct LayoutKey {
    pub width: f64,
    pub obstacles: Vec<[i64; 4]>,
    pub line_height: f64,
}

pub struct TextBlock {
    el: HtmlElement,
    source: String,
    break_anywhere: bool,
    line_height: f64,
    prepared: Prepared,
    min_word_width: f64,
    pad_top: f64,
    pad_bottom: f64,
    pool: LinePool,
    last_key: Option<LayoutKey>,
    last_width: f64,
}

/// `isFlowable`: non-empty text-only elements outside interactive regions.
fn is_flowable(el: &Element) -> bool {
    let inside = |s: &str| el.closest(s).ok().flatten().is_some();
    el.get_attribute("data-flow-init").as_deref() != Some("1")
        && !inside(".markdown-body, .flow-source, .flow-line")
        && el.children().length() == 0
        && !inside(".tabs, .links, .tech-tags, nav")
        && !js_trim(&el.text_content().unwrap_or_default()).is_empty()
}

/// Every whitespace run becomes a hard break, so the natural width is the
/// widest word.
fn widest_word(source: &str, font: &str) -> f64 {
    let mut words = String::with_capacity(source.len());
    let mut in_space = false;
    for c in source.chars() {
        let space = c.is_whitespace() || c == '\u{FEFF}';
        if space && !in_space {
            words.push('\n');
        } else if !space {
            words.push(c);
        }
        in_space = space;
    }
    measure_natural_width(&browser::prepare_with_segments(&words, font, PRE_WRAP))
}

impl TextBlock {
    pub fn create(el: HtmlElement) -> Option<Self> {
        if !is_flowable(&el) {
            return None;
        }
        if el.get_attribute("data-flow-text").is_none() {
            let _ = el.set_attribute("data-flow-text", js_trim(&el.text_content().unwrap_or_default()));
        }
        let source = el.get_attribute("data-flow-text").unwrap_or_default();
        if source.is_empty() {
            return None;
        }
        let _ = el.set_attribute("data-flow-init", "1");
        // Data such as the PGP key breaks anywhere; prose keeps words whole.
        let break_anywhere = el.tag_name() == "PRE";
        let (font, line_height) = typography(&el);
        let prepared = browser::prepare_with_segments(&source, &font, PRE_WRAP);
        let min_word_width = widest_word(&source, &font);
        let cs = computed(&el);
        let (pad_top, pad_bottom) = (css_px(&cs, "padding-top"), css_px(&cs, "padding-bottom"));
        el.set_text_content(Some(""));
        set_style(&el, "position", "relative");
        let pool = LinePool::new(el.clone(), "white-space:nowrap;", false);
        Some(Self { el, source, break_anywhere, line_height, prepared, min_word_width, pad_top, pad_bottom, pool, last_key: None, last_width: 0.0 })
    }
}

impl Block for TextBlock {
    fn element(&self) -> &Element {
        &self.el
    }

    fn relayout(&mut self, obstacles: &Obstacles) {
        let width = self.el.client_width() as f64;
        if width <= 0.0 {
            return;
        }
        // A new width can grow the block into obstacles below its old bounds.
        let min_height = if self.last_key.is_none() || self.last_width != width { f64::INFINITY } else { 0.0 };
        let circles = obstacles.relative_to(&self.el, false, min_height);
        let key = LayoutKey { width, obstacles: circles.iter().map(|o| o.key()).collect(), line_height: self.line_height };
        if self.last_key.as_ref() == Some(&key) {
            return;
        }
        let min_gap = if self.break_anywhere { MIN_LINE_WIDTH } else { MIN_LINE_WIDTH.max(self.min_word_width.ceil()) };
        let lh = self.line_height;
        let mut segs = Vec::new();
        let mut cursor = Cursor::default();
        let (mut y, mut count, mut max_y) = (0.0, 0, self.pad_top);
        'rows: for _ in 0..2000 {
            free_segments(width, &circles, y + self.pad_top, lh, min_gap, &mut segs);
            for &(x, w) in &segs {
                let Some(range) = layout_next_line_range(&self.prepared, cursor, w.max(1.0)) else { break 'rows };
                let line = materialize_line_range(&self.prepared, &range);
                let top = y + self.pad_top;
                self.pool.place(count, top, x, lh, None);
                self.pool.set_text(count, &line.text);
                max_y = max_y.max(top);
                count += 1;
                cursor = range.end;
            }
            y += lh;
        }
        self.pool.hide_from(count);
        set_style(&self.el, "height", &format!("{}px", max_y + lh + self.pad_bottom));
        self.last_key = Some(key);
        self.last_width = width;
    }

    fn refresh_typography(&mut self) {
        let (font, line_height) = typography(&self.el);
        self.prepared = browser::prepare_with_segments(&self.source, &font, PRE_WRAP);
        self.min_word_width = widest_word(&self.source, &font);
        self.line_height = line_height;
        self.last_key = None;
    }
}
