//! Blog Markdown (`prepareMarkdown`, `createMarkdownInstance`). The server's
//! `inner_html` stays in a visually hidden `.flow-source` for assistive
//! technology and copying; visible, selectable lines are rendered beside it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, Node};

use super::controller::{computed, css, css_px, document, js_trim, parse_float, schedule_all, set_style, typography, window, Block, Obstacles};
use super::geometry::{free_segments, Obstacle, MIN_LINE_WIDTH};
use super::text::{LayoutKey, LinePool};
use crate::pretext::{
    browser, layout_next_line_range, layout_next_rich_inline_line_range, materialize_line_range,
    materialize_rich_inline_line_range, Cursor, LineRange, Options, Prepared, PreparedRich, RichCursor,
    RichItem, RichLineRange, WhiteSpace,
};

const BLOCKS: &str = "p, ul, ol, blockquote, pre, h1, h2, h3, h4, h5, h6, figure, hr";
const FLOW_BLOCKS: &str = ".markdown-body p, .markdown-body h1, .markdown-body h2, .markdown-body h3, .markdown-body h4, .markdown-body h5, .markdown-body h6, .markdown-body .markdown-inline, .markdown-body pre";

fn el<T: JsCast>(tag: &str) -> T {
    document().create_element(tag).unwrap().unchecked_into()
}

fn listen<E: wasm_bindgen::convert::FromWasmAbi + 'static>(target: &web_sys::EventTarget, event: &str, f: impl FnMut(E) + 'static) {
    let cb = Closure::<dyn FnMut(E)>::new(f);
    target.add_event_listener_with_callback(event, cb.as_ref().unchecked_ref()).unwrap();
    cb.forget();
}

fn children(node: &Node) -> Vec<Node> {
    let list = node.child_nodes();
    (0..list.length()).filter_map(|i| list.item(i)).collect()
}

fn query_all(root: &Element, selector: &str) -> Vec<Element> {
    let list = root.query_selector_all(selector).unwrap();
    (0..list.length()).filter_map(|i| list.item(i)?.dyn_into().ok()).collect()
}

/// Image groups and prepared article bodies.
#[derive(Default)]
pub struct State {
    bodies: Vec<(Element, Option<Element>)>,
    groups: Vec<(Element, Element)>,
    observer: Option<web_sys::ResizeObserver>,
}

impl State {
    pub fn new() -> Self {
        let cb = Closure::<dyn FnMut()>::new(schedule_all).into_js_value();
        Self { observer: web_sys::ResizeObserver::new(cb.unchecked_ref()).ok(), ..Default::default() }
    }

    pub fn has_images(&self) -> bool {
        !self.groups.is_empty()
    }
}

/// Splits mixed image/text blocks with DOM ranges, keeping nested markup.
fn split_image(image: &HtmlElement) -> Element {
    if let Some(figure) = image.closest("figure").ok().flatten() {
        return figure;
    }
    let figure: Element = el("figure");
    let block = image.closest("p, h1, h2, h3, h4, h5, h6, .markdown-inline").ok().flatten();
    let image_link = image.closest("a").ok().flatten().and_then(|a| a.clone_node().ok());
    let Some(block) = block else {
        let _ = image.replace_with_with_node_1(&figure);
        let _ = figure.append_child(image);
        return figure;
    };
    let range = |before: bool| {
        let r = document().create_range().unwrap();
        r.select_node_contents(&block).unwrap();
        if before { r.set_end_before(image).unwrap() } else { r.set_start_after(image).unwrap() }
        r.clone_contents().unwrap()
    };
    let nodes: Vec<Option<Element>> = [range(true), range(false)]
        .into_iter()
        .map(|fragment| {
            let text = fragment.text_content().unwrap_or_default();
            if js_trim(&text).is_empty() && fragment.query_selector("img").ok().flatten().is_none() {
                return None;
            }
            let node: Element = block.clone_node().unwrap().unchecked_into();
            node.remove_attribute("id").ok();
            node.append_child(&fragment).ok();
            Some(node)
        })
        .collect();
    match image_link {
        Some(link) => {
            let link: Element = link.unchecked_into();
            link.remove_attribute("id").ok();
            link.append_child(image).ok();
            figure.append_child(&link).ok();
        }
        None => {
            figure.append_child(image).ok();
        }
    }
    if !block.id().is_empty() {
        nodes.iter().flatten().next().unwrap_or(&figure).set_id(&block.id());
    }
    let parts = js_sys::Array::new();
    for n in [&nodes[0], &Some(figure.clone()), &nodes[1]].into_iter().flatten() {
        parts.push(n);
    }
    block.replace_with_with_node(&parts).ok();
    figure
}

fn prepare_bodies(state: &mut State, root: &Element) {
    state.bodies.retain(|(b, _)| b.is_connected());
    for body in query_all(root, ".markdown-body") {
        let known = state.bodies.iter().position(|(b, _)| b == &body);
        if let Some(i) = known {
            let marker = &state.bodies[i].1;
            if marker.as_ref().is_some_and(|m| m.parent_node().as_ref() == Some(body.as_ref())) {
                continue;
            }
            state.bodies.remove(i);
        }
        // Leptos may reuse the article and replace only its inner HTML.
        body.remove_attribute("data-markdown-init").ok();
        // Tight lists hold inline runs directly in <li>; wrap each run.
        for li in query_all(&body, "li") {
            let mut block: Option<Element> = None;
            for child in children(&li) {
                if child.dyn_ref::<Element>().is_some_and(|e| e.matches(BLOCKS).unwrap_or(false)) {
                    block = None;
                    continue;
                }
                let b = block.get_or_insert_with(|| {
                    let b: Element = el("div");
                    b.set_class_name("markdown-inline");
                    li.insert_before(&b, Some(&child)).ok();
                    b
                });
                b.append_child(&child).ok();
            }
        }
        while let Some(image) = body.query_selector("img:not([data-blog-image])").ok().flatten() {
            let image: web_sys::HtmlImageElement = image.unchecked_into();
            image.set_attribute("data-blog-image", "1").ok();
            let figure: HtmlElement = split_image(&image).unchecked_into();
            figure.class_list().add_1("blog-image").ok();
            if let Some(w) = image.get_attribute("width").filter(|w| !w.starts_with('0') && !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit())) {
                set_style(&figure, "--blog-image-width", &format!("{w}px"));
            }
            let on_size = {
                let image = image.clone();
                move || {
                    let ratio = if image.natural_width() > 0 {
                        format!("{} / {}", image.natural_width(), image.natural_height())
                    } else {
                        "4 / 3".into()
                    };
                    set_style(&image, "aspect-ratio", &ratio);
                    schedule_all();
                }
            };
            on_size();
            let on_size = Rc::new(on_size);
            for event in ["load", "error"] {
                let f = on_size.clone();
                listen(&image, event, move |_: web_sys::Event| f());
            }
        }
        // Images start on their own row; the group collapses to the following
        // prose when its image detaches.
        for figure in query_all(&body, ".blog-image") {
            let group: Element = el("div");
            group.set_class_name("markdown-image-group");
            figure.before_with_node_1(&group).ok();
            let mut sibling = figure.next_sibling();
            group.append_child(&figure).ok();
            while let Some(s) = sibling {
                if s.dyn_ref::<Element>().is_some_and(|e| e.class_list().contains("blog-image")) {
                    break;
                }
                sibling = s.next_sibling();
                group.append_child(&s).ok();
            }
            if let Some(o) = &state.observer {
                o.observe(&figure);
            }
            crate::interop::make_floating_draggable(figure.unchecked_ref());
            state.groups.push((group, figure));
        }
        body.set_attribute("data-markdown-init", "1").ok();
        state.bodies.push((body.clone(), body.first_element_child()));
    }
}

/// Prepares new article bodies and creates their blocks.
pub fn scan(state: &mut State, root: &Element, blocks: &mut Vec<Box<dyn Block>>) -> bool {
    let observer = state.observer.clone();
    state.groups.retain(|(group, figure)| {
        let keep = group.is_connected();
        if !keep {
            if let Some(o) = &observer {
                o.unobserve(figure);
            }
        }
        keep
    });
    prepare_bodies(state, root);
    let mut added = false;
    for el in query_all(root, FLOW_BLOCKS) {
        if el.get_attribute("data-flow-init").as_deref() == Some("1")
            || el.closest(".flow-source, .flow-line").ok().flatten().is_some()
        {
            continue;
        }
        let empty = js_trim(&el.text_content().unwrap_or_default()).is_empty();
        if empty && el.tag_name() != "PRE" || el.query_selector("img").ok().flatten().is_some() {
            continue;
        }
        blocks.push(Box::new(MarkdownBlock::create(el.unchecked_into())));
        added = true;
    }
    added
}

struct TextRun {
    ancestors: Vec<Element>,
}

enum ChunkData {
    Code { prepared: Prepared, font: String, colors: Vec<(usize, usize, String)>, offsets: Vec<usize> },
    Rich { runs: Vec<TextRun>, prepared: PreparedRich },
}

struct Chunk {
    empty: bool,
    data: ChunkData,
}

#[derive(Clone, PartialEq)]
enum Range {
    Code(LineRange),
    Rich(RichLineRange),
}

#[derive(Clone, Copy)]
enum Cur {
    Code(Cursor),
    Rich(RichCursor),
}

impl Chunk {
    fn next_line(&self, cursor: Cur, width: f64) -> Option<Range> {
        match (&self.data, cursor) {
            (ChunkData::Code { prepared, .. }, Cur::Code(c)) => layout_next_line_range(prepared, c, width).map(Range::Code),
            (ChunkData::Rich { prepared, .. }, Cur::Rich(c)) => layout_next_rich_inline_line_range(prepared, width, c).map(Range::Rich),
            _ => None,
        }
    }

    fn start(&self) -> Cur {
        match self.data {
            ChunkData::Code { .. } => Cur::Code(Cursor::default()),
            ChunkData::Rich { .. } => Cur::Rich(RichCursor::default()),
        }
    }
}

fn end_of(range: &Range) -> Cur {
    match range {
        Range::Code(r) => Cur::Code(r.end),
        Range::Rich(r) => Cur::Rich(r.end),
    }
}

#[derive(Default, Clone, Copy)]
struct Box4 {
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
    border_left: f64,
    border_top: f64,
}

pub struct MarkdownBlock {
    el: HtmlElement,
    source: HtmlElement,
    is_code: bool,
    links: Rc<Vec<HtmlElement>>,
    pool: LinePool,
    rendered: Vec<Option<(u32, usize, Range)>>,
    chunks: Vec<Chunk>,
    generation: u32,
    line_height: f64,
    bx: Box4,
    source_len: usize,
    last_key: Option<LayoutKey>,
    last_width: f64,
}

fn focused_link(links: &[HtmlElement]) -> Option<usize> {
    let active = document().active_element()?;
    links.iter().position(|l| l.unchecked_ref::<Element>() == &active)
}

fn mirror_focus(el: &Element, links: &[HtmlElement]) {
    let index = focused_link(links).map(|i| i.to_string());
    for f in query_all(el, "[data-flow-link]") {
        let on = index.is_some() && f.get_attribute("data-flow-link") == index;
        f.class_list().toggle_with_force("flow-link-focus", on).ok();
    }
}

impl MarkdownBlock {
    fn create(el: HtmlElement) -> Self {
        let is_code = el.tag_name() == "PRE";
        let source: HtmlElement = self::el("span");
        source.set_class_name("flow-source");
        for child in children(&el) {
            source.append_child(&child).ok();
        }
        el.append_child(&source).ok();
        set_style(&el, "position", "relative");
        el.set_attribute("data-flow-init", "1").ok();
        if is_code {
            add_code_copy_button(&el, &source);
        }
        let links: Rc<Vec<HtmlElement>> = Rc::new(query_all(&source, "a").into_iter().map(JsCast::unchecked_into).collect());

        // Keep keyboard and screen-reader focus on the canonical links.
        let ls = links.clone();
        listen(&el, "pointerdown", move |e: web_sys::PointerEvent| {
            let Some(target) = e.target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
            let Some(link) = target.closest("[data-flow-link]").ok().flatten() else { return };
            let index = link.get_attribute("data-flow-link").and_then(|i| i.parse::<usize>().ok());
            if let Some(canonical) = index.and_then(|i| ls.get(i)) {
                e.prevent_default();
                let o = web_sys::FocusOptions::new();
                o.set_prevent_scroll(true);
                canonical.focus_with_options(&o).ok();
            }
        });
        let (host, ls) = (el.clone(), links.clone());
        listen(&source, "focusin", move |_: web_sys::FocusEvent| {
            mirror_focus(&host, &ls);
            let Some(i) = focused_link(&ls) else { return };
            let selector = format!("[data-flow-link=\"{i}\"]");
            if let Some(fragment) = host.query_selector(&selector).ok().flatten() {
                let r = fragment.get_bounding_client_rect();
                let height = window().inner_height().ok().and_then(|h| h.as_f64()).unwrap_or(0.0);
                if r.top() < 0.0 || r.bottom() > height {
                    let o = web_sys::ScrollIntoViewOptions::new();
                    o.set_block(web_sys::ScrollLogicalPosition::Nearest);
                    fragment.scroll_into_view_with_scroll_into_view_options(&o);
                }
            }
        });
        let host = el.clone();
        listen(&source, "focusout", move |_: web_sys::FocusEvent| {
            for f in query_all(&host, ".flow-link-focus") {
                f.class_list().remove_1("flow-link-focus").ok();
            }
        });

        let pool = LinePool::new(el.clone(), "", true);
        let mut block = Self {
            el,
            source,
            is_code,
            links,
            pool,
            rendered: Vec::new(),
            chunks: Vec::new(),
            generation: 0,
            line_height: 0.0,
            bx: Box4::default(),
            source_len: 0,
            last_key: None,
            last_width: 0.0,
        };
        block.refresh_typography();
        block
    }

    fn build_code_chunks(&mut self) {
        let code = self.source.query_selector("code").ok().flatten();
        let (font, _) = typography(code.as_ref().unwrap_or(&self.el));
        let content = self.source.text_content().unwrap_or_default();
        let text = content.strip_suffix('\n').unwrap_or(&content);
        // Server token colors; they must not change wrapping or tab stops.
        let mut tokens: Vec<(usize, usize, String)> = Vec::new();
        let walker = document().create_tree_walker_with_what_to_show(&self.source, 4).unwrap();
        let mut offset = 0;
        while let Ok(Some(node)) = walker.next_node() {
            let len = node.text_content().unwrap_or_default().len();
            if len > 0 {
                let color = node.parent_element().map(|p| css(&computed(&p), "color")).unwrap_or_default();
                tokens.push((offset, offset + len, color));
            }
            offset += len;
        }
        let pre_wrap = Options { white_space: WhiteSpace::PreWrap, ..Default::default() };
        let (mut start, mut ti) = (0, 0);
        self.chunks = text
            .split('\n')
            .map(|line| {
                let end = start + line.len();
                while ti < tokens.len() && tokens[ti].1 <= start {
                    ti += 1;
                }
                let colors = tokens[ti..]
                    .iter()
                    .take_while(|t| t.0 < end)
                    .map(|t| (t.0.max(start) - start, t.1.min(end) - start, t.2.clone()))
                    .collect();
                let prepared = browser::prepare_with_segments(line, &font, pre_wrap);
                let mut offsets = vec![0];
                for s in &prepared.segments {
                    offsets.push(offsets.last().unwrap() + s.len());
                }
                start = end + 1;
                Chunk { empty: line.is_empty(), data: ChunkData::Code { prepared, font: font.clone(), colors, offsets } }
            })
            .collect();
    }

    fn build_rich_chunks(&mut self) {
        let mut groups: Vec<(Vec<RichItem>, Vec<TextRun>)> = vec![Default::default()];
        fn visit(node: &Node, ancestors: &mut Vec<Element>, groups: &mut Vec<(Vec<RichItem>, Vec<TextRun>)>, line_height: &mut f64) {
            if node.node_type() == Node::TEXT_NODE {
                let Some(parent) = node.parent_element() else { return };
                let (font, lh) = typography(&parent);
                *line_height = line_height.max(lh);
                let letter_spacing = parse_float(&css(&computed(&parent), "letter-spacing")).unwrap_or(0.0);
                let group = groups.last_mut().unwrap();
                group.0.push(RichItem { text: node.text_content().unwrap_or_default(), font, letter_spacing, ..Default::default() });
                group.1.push(TextRun { ancestors: ancestors.clone() });
            } else if let Some(e) = node.dyn_ref::<Element>() {
                if e.tag_name() == "BR" {
                    groups.push(Default::default());
                } else {
                    ancestors.push(e.clone());
                    for child in children(node) {
                        visit(&child, ancestors, groups, line_height);
                    }
                    ancestors.pop();
                }
            }
        }
        let mut lh = self.line_height;
        for child in children(&self.source) {
            visit(&child, &mut Vec::new(), &mut groups, &mut lh);
        }
        self.line_height = lh;
        self.chunks = groups
            .into_iter()
            .map(|(items, runs)| Chunk {
                empty: !items.iter().any(|i| !i.text.trim().is_empty()),
                data: ChunkData::Rich { prepared: browser::prepare_rich_inline(&items), runs },
            })
            .collect();
    }

    fn render_code(&self, chunk: &Chunk, range: &LineRange, node: &HtmlElement) {
        let ChunkData::Code { prepared, colors, offsets, .. } = &chunk.data else { return };
        let text = materialize_line_range(prepared, range).text;
        let c = range.start;
        let mut start = offsets[c.segment];
        if c.grapheme > 0 {
            start += prepared.grapheme_offset(c.segment, c.grapheme);
        }
        let end = start + text.len();
        let fragment = document().create_document_fragment();
        for (from, to, color) in colors {
            let (from, to) = (start.max(*from), end.min(*to));
            if from >= to {
                continue;
            }
            let span: HtmlElement = el("span");
            set_style(&span, "color", color);
            span.set_text_content(text.get(from - start..to - start));
            fragment.append_child(&span).ok();
        }
        node.replace_children_with_node_1(&fragment);
    }

    fn render_rich(&self, chunk: &Chunk, range: &RichLineRange, node: &HtmlElement) {
        let ChunkData::Rich { prepared, runs } = &chunk.data else { return };
        let line = materialize_rich_inline_line_range(prepared, range);
        let fragment = document().create_document_fragment();
        let last = line.fragments.len().saturating_sub(1);
        for (i, part) in line.fragments.iter().enumerate() {
            let gap = part.range.gap_before;
            let run: HtmlElement = el("span");
            if gap > 0.0 {
                let g: HtmlElement = el("span");
                g.set_text_content(Some(" "));
                set_style(&g, "display", "inline-block");
                set_style(&g, "width", &format!("{gap}px"));
                fragment.append_child(&g).ok();
            } else if gap < 0.0 {
                set_style(&run, "margin-left", &format!("{gap}px"));
            }
            let mut parent: Element = run.clone().into();
            for ancestor in &runs[part.range.item_index].ancestors {
                let clone: Element = ancestor.clone_node().unwrap().unchecked_into();
                clone.remove_attribute("id").ok();
                if clone.tag_name() == "A" {
                    let index = self.links.iter().position(|l| l.unchecked_ref::<Element>() == ancestor);
                    clone.set_attribute("tabindex", "-1").ok();
                    clone.set_attribute("data-flow-link", &index.map_or("-1".into(), |i| i.to_string())).ok();
                }
                parent.append_child(&clone).ok();
                parent = clone;
            }
            // Hanging end-of-line spaces are excluded from fit; omit them.
            let text = if i == last { part.text.trim_end_matches([' ', '\t', '\r', '\n']) } else { &part.text };
            parent.set_text_content(Some(text));
            fragment.append_child(&run).ok();
        }
        node.replace_children_with_node_1(&fragment);
    }
}

impl Block for MarkdownBlock {
    fn element(&self) -> &Element {
        &self.el
    }

    fn connected(&self) -> bool {
        self.el.is_connected() && self.source.parent_node().as_ref() == Some(self.el.as_ref())
    }

    fn relayout(&mut self, obstacles: &Obstacles) {
        let b = self.bx;
        let width = self.el.client_width() as f64 - b.left - b.right;
        if width <= 0.0 {
            return;
        }
        let min_height = if self.last_key.is_none() || self.last_width != width { f64::INFINITY } else { 0.0 };
        let shapes: Vec<Obstacle> = obstacles
            .relative_to(&self.el, false, min_height)
            .into_iter()
            .map(|o| o.shifted(-b.left - b.border_left, -b.top - b.border_top))
            .collect();
        let lh = self.line_height;
        let key = LayoutKey { width, obstacles: shapes.iter().map(|o| o.key()).collect(), line_height: lh };
        if self.last_key.as_ref() == Some(&key) {
            return;
        }
        let obstacle_bottom = shapes.iter().map(|o| o.bottom_with_margin()).fold(0.0, f64::max);
        // A source-based bound detects stalled layout without truncating.
        let max_rows = (obstacle_bottom / lh).ceil() as usize + self.source_len + self.chunks.len() + 1;
        let mut lines: Vec<(f64, f64, usize, Range)> = Vec::new();
        let (mut y, mut rows) = (0.0, 0);
        let mut segs = Vec::new();
        for (ci, chunk) in self.chunks.iter().enumerate() {
            if chunk.empty {
                y += lh;
                continue;
            }
            let mut cursor = chunk.start();
            let mut done = false;
            while !done {
                rows += 1;
                if rows > max_rows {
                    web_sys::console::error_1(&"Markdown layout made no progress".into());
                    return;
                }
                free_segments(width, &shapes, y, lh, MIN_LINE_WIDTH, &mut segs);
                for &(x, w) in &segs {
                    let Some(range) = chunk.next_line(cursor, w) else {
                        done = true;
                        break;
                    };
                    cursor = end_of(&range);
                    lines.push((x + b.left, y + b.top, ci, range));
                    // A hard break advances a row, including two-gap rows.
                    if chunk.next_line(cursor, f64::INFINITY).is_none() {
                        done = true;
                        break;
                    }
                }
                y += lh;
            }
        }
        for (i, (x, top, ci, range)) in lines.iter().enumerate() {
            let chunk = &self.chunks[*ci];
            let font = match &chunk.data {
                ChunkData::Code { font, .. } => Some(font.as_str()),
                ChunkData::Rich { .. } => None,
            };
            let node = self.pool.place(i, *top, *x, lh, font).clone();
            if self.rendered.len() <= i {
                self.rendered.push(None);
            }
            // Moving a line does not change its markup; rebuild on new ranges.
            let signature = (self.generation, *ci, range.clone());
            if self.rendered[i].as_ref() != Some(&signature) {
                match range {
                    Range::Code(r) => self.render_code(chunk, r, &node),
                    Range::Rich(r) => self.render_rich(chunk, r, &node),
                }
                self.rendered[i] = Some(signature);
            }
        }
        self.pool.hide_from(lines.len());
        set_style(&self.el, "height", &format!("{}px", y + b.top + b.bottom + b.border_top * 2.0));
        self.el.class_list().add_1("markdown-flow-ready").ok();
        if focused_link(&self.links).is_some() {
            mirror_focus(&self.el, &self.links);
        }
        self.last_key = Some(key);
        self.last_width = width;
    }

    fn refresh_typography(&mut self) {
        let cs = computed(&self.el);
        self.bx = Box4 {
            left: css_px(&cs, "padding-left"),
            right: css_px(&cs, "padding-right"),
            top: css_px(&cs, "padding-top"),
            bottom: css_px(&cs, "padding-bottom"),
            border_left: self.el.client_left() as f64,
            border_top: self.el.client_top() as f64,
        };
        self.source_len = self.source.text_content().unwrap_or_default().encode_utf16().count();
        self.line_height = typography(&self.el).1;
        if self.is_code { self.build_code_chunks() } else { self.build_rich_chunks() }
        self.generation += 1;
        self.last_key = None;
    }
}

// ---- Code copy button --------------------------------------------------

/// Copies via a hidden textarea; works without the async Clipboard API
/// (HTTP test sites). Restores focus and selection afterwards.
fn exec_copy(text: &str) -> bool {
    let doc = document();
    let textarea: web_sys::HtmlTextAreaElement = el("textarea");
    textarea.set_value(if text.is_empty() { " " } else { text });
    textarea.set_read_only(true);
    textarea.set_tab_index(-1);
    textarea.set_attribute("aria-hidden", "true").ok();
    textarea.style().set_css_text("position:fixed;top:0;left:0;width:1px;height:1px;opacity:0;pointer-events:none");
    let focused = doc.active_element();
    let selection = window().get_selection().ok().flatten();
    let ranges: Vec<web_sys::Range> = selection
        .as_ref()
        .map(|s| (0..s.range_count()).filter_map(|i| s.get_range_at(i).ok()).map(|r| r.clone_range()).collect())
        .unwrap_or_default();
    let owned = text.to_owned();
    let on_copy = Closure::<dyn FnMut(web_sys::ClipboardEvent)>::new(move |e: web_sys::ClipboardEvent| {
        if let Some(data) = e.clipboard_data() {
            data.set_data("text/plain", &owned).ok();
            e.prevent_default();
        }
    });
    let options = web_sys::AddEventListenerOptions::new();
    options.set_capture(true);
    doc.body().unwrap().append_child(&textarea).ok();
    doc.add_event_listener_with_callback_and_add_event_listener_options(
        "copy",
        on_copy.as_ref().unchecked_ref(),
        &options,
    )
    .ok();
    let no_scroll = web_sys::FocusOptions::new();
    no_scroll.set_prevent_scroll(true);
    textarea.focus_with_options(&no_scroll).ok();
    textarea.select();
    let copied = doc.unchecked_ref::<web_sys::HtmlDocument>().exec_command("copy").unwrap_or(false);
    doc.remove_event_listener_with_callback_and_bool("copy", on_copy.as_ref().unchecked_ref(), true).ok();
    textarea.remove();
    if let Some(f) = focused.filter(|f| f.is_connected()).and_then(|f| f.dyn_into::<HtmlElement>().ok()) {
        f.focus_with_options(&no_scroll).ok();
    }
    if let Some(s) = selection {
        s.remove_all_ranges().ok();
        for r in ranges.iter().filter(|r| r.common_ancestor_container().is_ok_and(|n| n.is_connected())) {
            s.add_range(r).ok();
        }
    }
    copied
}

fn add_code_copy_button(el: &HtmlElement, source: &HtmlElement) {
    let button: HtmlElement = self::el("button");
    button.set_attribute("type", "button").ok();
    button.set_class_name("code-copy-button");
    button.set_text_content(Some("Copy"));
    button.set_attribute("aria-label", "Copy code").ok();
    let status: HtmlElement = self::el("span");
    status.set_class_name("code-copy-status");
    status.set_attribute("role", "status").ok();
    let copying = Rc::new(Cell::new(false));
    let reset_timer = Rc::new(Cell::new(0));
    let (b, s, src) = (button.clone(), status.clone(), source.clone());
    listen(&button, "click", move |_: web_sys::MouseEvent| {
        if copying.replace(true) {
            return;
        }
        window().clear_timeout_with_handle(reset_timer.get());
        s.set_text_content(Some(""));
        let code = src.query_selector("code").ok().flatten().map_or_else(|| src.text_content(), |c| c.text_content());
        let text = code.unwrap_or_default();
        let finish = {
            let (b, s, copying, reset_timer) = (b.clone(), s.clone(), copying.clone(), reset_timer.clone());
            move |ok: bool| {
                b.set_text_content(Some(if ok { "Copied!" } else { "Copy failed" }));
                s.set_text_content(Some(if ok { "Code copied." } else { "Could not copy. Select the code and copy it manually." }));
                copying.set(false);
                let (b, s) = (b.clone(), s.clone());
                let reset = Closure::once_into_js(move || {
                    b.set_text_content(Some("Copy"));
                    s.set_text_content(Some(""));
                });
                reset_timer.set(
                    window().set_timeout_with_callback_and_timeout_and_arguments_0(reset.unchecked_ref(), 2000).unwrap_or(0),
                );
            }
        };
        let navigator = window().navigator();
        let clipboard = js_sys::Reflect::get(&navigator, &"clipboard".into()).ok().filter(|c| !c.is_undefined() && !c.is_null());
        match clipboard {
            Some(c) => {
                let promise = c.unchecked_into::<web_sys::Clipboard>().write_text(&text);
                let finish = Rc::new(RefCell::new(Some(finish)));
                let (f1, f2) = (finish.clone(), finish);
                let ok = Closure::<dyn FnMut(JsValue)>::new(move |_: JsValue| {
                    if let Some(f) = f1.borrow_mut().take() {
                        f(true)
                    }
                });
                // Fall back when clipboard permissions are unavailable.
                let fail = Closure::<dyn FnMut(JsValue)>::new(move |_: JsValue| {
                    if let Some(f) = f2.borrow_mut().take() {
                        f(exec_copy(&text))
                    }
                });
                let _ = promise.then2(&ok, &fail);
                ok.forget();
                fail.forget();
            }
            None => finish(exec_copy(&text)),
        }
    });
    el.class_list().add_1("code-copy-enabled").ok();
    el.append_child(&button).ok();
    el.append_child(&status).ok();
}
