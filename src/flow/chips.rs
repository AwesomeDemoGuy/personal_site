//! Containers whose children (links, tags, certificate cards) flow around
//! obstacles as whole, indivisible chips (`createChipInstance`).

use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

use super::controller::{computed, css, parse_float, set_style, Block, Obstacles};
use super::geometry::{free_segments, MIN_LINE_WIDTH};
use super::text::LayoutKey;

struct Chip {
    el: HtmlElement,
    width: f64,
    height: f64,
    pos: Option<(f64, f64)>,
}

pub struct ChipBlock {
    el: HtmlElement,
    chips: Vec<Chip>,
    gap: f64,
    row_height: f64,
    widest: f64,
    ignore_belts: bool,
    last_key: Option<LayoutKey>,
    last_width: f64,
}

fn measure(chip: &mut Chip) {
    let r = chip.el.get_bounding_client_rect();
    (chip.width, chip.height) = (r.width(), r.height());
}

impl ChipBlock {
    pub fn create(el: HtmlElement) -> Option<Self> {
        if el.get_attribute("data-flow-init").as_deref() == Some("1") {
            return None;
        }
        let children = el.children();
        let mut chips: Vec<Chip> = (0..children.length())
            .filter_map(|i| children.item(i)?.dyn_into().ok())
            .map(|el| Chip { el, width: 0.0, height: 0.0, pos: None })
            .collect();
        if chips.is_empty() {
            return None;
        }
        let _ = el.set_attribute("data-flow-init", "1");
        // An explicit `gap: 0` (the email address) must stay zero.
        let cs = computed(&el);
        let gap = parse_float(&css(&cs, "gap")).or_else(|| parse_float(&css(&cs, "column-gap"))).unwrap_or(10.0);
        set_style(&el, "position", "relative");
        for chip in &mut chips {
            for (k, v) in [("position", "absolute"), ("top", "0px"), ("left", "0px")] {
                set_style(&chip.el, k, v);
            }
            measure(chip);
        }
        let row_height = chips.iter().map(|c| c.height).fold(1.0, f64::max);
        let widest = chips.iter().map(|c| c.width).fold(1.0, f64::max);
        let ignore_belts = el.class_list().contains("cert-cards");
        Some(Self { el, chips, gap, row_height, widest, ignore_belts, last_key: None, last_width: 0.0 })
    }
}

impl Block for ChipBlock {
    fn element(&self) -> &Element {
        &self.el
    }

    fn relayout(&mut self, obstacles: &Obstacles) {
        let width = self.el.client_width() as f64;
        if width <= 0.0 {
            return;
        }
        // The certificate grid ignores its own floating icon, so popping the
        // icon out does not shove its card around.
        let min_height = if self.last_key.is_none() || self.last_width != width { f64::INFINITY } else { 0.0 };
        let circles = obstacles.relative_to(&self.el, self.ignore_belts, min_height);
        let key = LayoutKey { width, obstacles: circles.iter().map(|o| o.key()).collect(), line_height: self.row_height.round() };
        if self.last_key.as_ref() == Some(&key) {
            return;
        }
        self.last_key = Some(key);
        self.last_width = width;

        let min_gap = MIN_LINE_WIDTH.max(self.widest.ceil());
        let (gap, row) = (self.gap, self.row_height);
        let mut segs = Vec::new();
        let (mut i, mut y) = (0, 0.0);
        for _ in 0..2000 {
            if i >= self.chips.len() {
                break;
            }
            free_segments(width, &circles, y, row, min_gap, &mut segs);
            for &(sx, sw) in &segs {
                let mut pen = sx;
                while let Some(chip) = self.chips.get_mut(i) {
                    let first = pen == sx;
                    if pen + if first { chip.width } else { gap + chip.width } > sx + sw + 0.5 {
                        break;
                    }
                    let x = if first { pen } else { pen + gap };
                    let pos = (x.round(), y.round());
                    if chip.pos != Some(pos) {
                        set_style(&chip.el, "left", &format!("{}px", pos.0));
                        set_style(&chip.el, "top", &format!("{}px", pos.1));
                        chip.pos = Some(pos);
                    }
                    pen = x + chip.width;
                    i += 1;
                }
            }
            y += row + gap;
        }
        set_style(&self.el, "height", &format!("{}px", (y - gap).max(row)));
    }

    fn refresh_typography(&mut self) {
        self.chips.iter_mut().for_each(measure);
        self.last_key = None;
    }
}
