//! Shared text-flow state: block discovery, obstacle measurement, and one
//! layout pass per animation frame. Blocks write the DOM directly.

use std::cell::{Cell, RefCell};

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

use super::geometry::{relative_obstacles, Obstacle, Rect};
use super::{chips, markdown, text};
use crate::pretext::browser;

pub const PHOTO_MOVE_EVENT: &str = "photomove";

const FLOW_SELECTOR: &str =
    "p, h1, h2, h3, h4, h5, h6, li, blockquote, .weather-widget span:not(.weather-loading), pre";
const CHIP_CONTAINER_SELECTOR: &str = ".links, .tech-tags, .about-email, .cert-cards";

pub fn window() -> web_sys::Window {
    web_sys::window().unwrap()
}

pub fn document() -> web_sys::Document {
    window().document().unwrap()
}

/// JS `parseFloat`: the leading number of `s`, if any.
pub fn parse_float(s: &str) -> Option<f64> {
    let s = s.trim_start();
    let end = s
        .char_indices()
        .take_while(|&(i, c)| c.is_ascii_digit() || c == '.' || (i == 0 && (c == '-' || c == '+')))
        .count();
    (0..=end).rev().find_map(|n| s[..n].parse::<f64>().ok()).filter(|v| v.is_finite())
}

pub fn computed(el: &Element) -> web_sys::CssStyleDeclaration {
    window().get_computed_style(el).unwrap().unwrap()
}

pub fn css(style: &web_sys::CssStyleDeclaration, property: &str) -> String {
    style.get_property_value(property).unwrap_or_default()
}

pub fn css_px(style: &web_sys::CssStyleDeclaration, property: &str) -> f64 {
    parse_float(&css(style, property)).unwrap_or(0.0)
}

pub fn set_style(el: &HtmlElement, property: &str, value: &str) {
    let _ = el.style().set_property(property, value);
}

/// JS `String.prototype.trim`.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}')
}

/// `resolveTypography`: the canvas font shorthand and line height in px.
pub fn typography(el: &Element) -> (String, f64) {
    let cs = computed(el);
    let mut font = css(&cs, "font");
    if font.trim().is_empty() {
        let or = |p: &str, d: &str| Some(css(&cs, p)).filter(|v| !v.is_empty()).unwrap_or_else(|| d.into());
        font = format!("{} {} {} {}", or("font-style", "normal"), or("font-weight", "400"), or("font-size", "16px"), or("font-family", "sans-serif"));
    }
    let line_height = parse_float(&css(&cs, "line-height"))
        .unwrap_or_else(|| parse_float(&css(&cs, "font-size")).unwrap_or(16.0) * 1.5);
    (font, line_height)
}

thread_local! {
    /// Saved scroll position while a touch drag pins the body.
    pub static SCROLL_LOCK: Cell<Option<(f64, f64)>> = const { Cell::new(None) };
    static FLOW: RefCell<Flow> = RefCell::new(Flow::default());
    static FRAME: Cell<bool> = const { Cell::new(false) };
    static SCAN_FRAME: Cell<bool> = const { Cell::new(false) };
    static LAYING_OUT: Cell<bool> = const { Cell::new(false) };
    static FRAME_CB: Closure<dyn FnMut()> = Closure::new(run_frame);
    static SCAN_CB: Closure<dyn FnMut()> = Closure::new(|| {
        SCAN_FRAME.set(false);
        scan();
    });
}

pub fn page_scroll() -> (f64, f64) {
    SCROLL_LOCK.get().unwrap_or_else(|| {
        let w = window();
        (w.scroll_x().unwrap_or(0.0), w.scroll_y().unwrap_or(0.0))
    })
}

/// Document coordinates, stable when scroll anchoring adjusts `scrollY`.
pub fn document_rect(el: &Element) -> Rect {
    let r = el.get_bounding_client_rect();
    let (x, y) = page_scroll();
    Rect { left: r.left() + x, right: r.right() + x, top: r.top() + y, bottom: r.bottom() + y }
}

/// A laid-out block of flowed content.
pub trait Block {
    fn element(&self) -> &Element;
    fn connected(&self) -> bool {
        self.element().is_connected()
    }
    fn relayout(&mut self, obstacles: &Obstacles);
    fn refresh_typography(&mut self);
}

struct ObstacleEl {
    el: Element,
    is_rect: bool,
    is_cert: bool,
    rect: Rect,
}

/// Obstacle bounds, measured once per frame.
#[derive(Default)]
pub struct Obstacles(Vec<ObstacleEl>);

impl Obstacles {
    /// Profile photo, floating certificate icons, and floating blog figures.
    fn measure() -> Self {
        let doc = document();
        let mut out = Vec::new();
        for selector in [".profile-photo", r#".cert-icon[data-floating="1"]"#, r#".blog-image[data-floating="1"]"#] {
            let Ok(list) = doc.query_selector_all(selector) else { continue };
            let count = if selector == ".profile-photo" { list.length().min(1) } else { list.length() };
            for i in 0..count {
                let el: Element = list.item(i).unwrap().unchecked_into();
                let class = el.class_list();
                out.push(ObstacleEl { rect: document_rect(&el), is_rect: class.contains("blog-image"), is_cert: class.contains("cert-icon"), el });
            }
        }
        Self(out)
    }

    /// `obstaclesRelTo`. `exclude_belts` ignores floating certificate icons.
    pub fn relative_to(&self, el: &Element, exclude_belts: bool, min_height: f64) -> Vec<Obstacle> {
        let shapes = self
            .0
            .iter()
            .filter(|o| !(exclude_belts && o.is_cert) && !o.el.contains(Some(el)))
            .map(|o| (o.is_rect, o.rect));
        relative_obstacles(document_rect(el), shapes, min_height)
    }
}

#[derive(Default)]
struct Flow {
    root: Option<Element>,
    blocks: Vec<Box<dyn Block>>,
    pending_moves: Vec<(HtmlElement, f64, f64)>,
    markdown: markdown::State,
}

/// Queue a drag translation, applied right before the next layout pass.
pub fn queue_drag_move(el: &HtmlElement, x: f64, y: f64) {
    FLOW.with(|f| {
        let moves = &mut f.borrow_mut().pending_moves;
        match moves.iter_mut().find(|m| &m.0 == el) {
            Some(m) => (m.1, m.2) = (x, y),
            None => moves.push((el.clone(), x, y)),
        }
    });
    schedule_all();
}

/// Drop a queued move; returns whether one was pending.
pub fn take_drag_move(el: &HtmlElement) -> bool {
    FLOW.with(|f| {
        let moves = &mut f.borrow_mut().pending_moves;
        let before = moves.len();
        moves.retain(|m| &m.0 != el);
        moves.len() != before
    })
}

/// Reflow every block, coalesced to one animation frame.
pub fn schedule_all() {
    if FRAME.get() || LAYING_OUT.get() {
        return;
    }
    FRAME.set(true);
    FRAME_CB.with(|cb| window().request_animation_frame(cb.as_ref().unchecked_ref()).ok());
}

fn run_frame() {
    FRAME.set(false);
    LAYING_OUT.set(true);
    FLOW.with(|f| {
        let mut f = f.borrow_mut();
        let moved = !f.pending_moves.is_empty();
        for (el, x, y) in f.pending_moves.drain(..) {
            if el.is_connected() {
                set_style(&el, "transform", &format!("translate({x}px, {y}px)"));
            }
        }
        if moved {
            let _ = document().dispatch_event(&web_sys::CustomEvent::new(PHOTO_MOVE_EVENT).unwrap());
        }
        let obstacles = Obstacles::measure();
        for block in f.blocks.iter_mut().filter(|b| b.connected()) {
            block.relayout(&obstacles);
        }
    });
    LAYING_OUT.set(false);
}

fn schedule_scan() {
    if SCAN_FRAME.replace(true) {
        return;
    }
    SCAN_CB.with(|cb| window().request_animation_frame(cb.as_ref().unchecked_ref()).ok());
}

fn query_all(root: &Element, selector: &str) -> Vec<HtmlElement> {
    let list = root.query_selector_all(selector).unwrap();
    (0..list.length()).filter_map(|i| list.item(i)?.dyn_into().ok()).collect()
}

/// Discover new blocks under the content root and drop disconnected ones.
fn scan() {
    let added = FLOW.with(|f| {
        let f = &mut *f.borrow_mut();
        let Some(root) = f.root.clone() else { return false };
        let mut added = markdown::scan(&mut f.markdown, &root, &mut f.blocks);
        for el in query_all(&root, FLOW_SELECTOR) {
            if let Some(block) = text::TextBlock::create(el) {
                f.blocks.push(Box::new(block));
                added = true;
            }
        }
        for el in query_all(&root, CHIP_CONTAINER_SELECTOR) {
            if let Some(block) = chips::ChipBlock::create(el) {
                f.blocks.push(Box::new(block));
                added = true;
            }
        }
        f.blocks.retain(|b| b.connected());
        // Earlier blocks move later ones; lay out in document order.
        f.blocks.sort_by(|a, b| {
            let following = a.element().compare_document_position(b.element()) & web_sys::Node::DOCUMENT_POSITION_FOLLOWING;
            if following != 0 { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater }
        });
        added || f.markdown.has_images()
    });
    if added {
        schedule_all();
    }
}

fn refresh_all() {
    FLOW.with(|f| f.borrow_mut().blocks.iter_mut().for_each(|b| b.refresh_typography()));
    schedule_all();
}

fn listen(target: &web_sys::EventTarget, event: &str, f: impl FnMut() + 'static) {
    let cb = Closure::<dyn FnMut()>::new(f);
    target.add_event_listener_with_callback(event, cb.as_ref().unchecked_ref()).unwrap();
    cb.forget();
}

/// Flow all content under `main.content` around obstacles and keep it
/// current on route changes, resizes, drags, and font loads. Call once.
pub fn setup() {
    let doc = document();
    let root = doc.query_selector("main.content").ok().flatten().or_else(|| doc.body().map(Into::into));
    FLOW.with(|f| {
        let mut f = f.borrow_mut();
        f.root = root.clone();
        f.markdown = markdown::State::new();
    });
    let Some(root) = root else { return };
    schedule_scan();
    listen(&doc, PHOTO_MOVE_EVENT, schedule_all);

    let resize_queued = std::rc::Rc::new(Cell::new(false));
    let resize_cb = Closure::<dyn FnMut()>::new({
        let q = resize_queued.clone();
        move || {
            q.set(false);
            refresh_all();
        }
    });
    listen(&window(), "resize", move || {
        if !resize_queued.replace(true) {
            let _ = window().request_animation_frame(resize_cb.as_ref().unchecked_ref());
        }
    });

    // Rescan for route and async content changes, ignoring our own output.
    let observer = web_sys::MutationObserver::new(
        Closure::<dyn FnMut(js_sys::Array)>::new(|records: js_sys::Array| {
            let own = |n: &JsValue| {
                n.dyn_ref::<Element>()
                    .is_some_and(|e| e.matches(".flow-line, .code-copy-button, .code-copy-status").unwrap_or(false))
            };
            for r in records.iter() {
                let r: web_sys::MutationRecord = r.unchecked_into();
                let target = r.target().and_then(|t| t.dyn_into::<Element>().ok());
                if target.is_some_and(|t| t.closest(".flow-line, .code-copy-button, .code-copy-status").ok().flatten().is_some()) {
                    continue;
                }
                let changed: Vec<JsValue> = js_sys::Array::from(&r.added_nodes()).iter().chain(js_sys::Array::from(&r.removed_nodes()).iter()).collect();
                if !changed.is_empty() && changed.iter().all(own) {
                    continue;
                }
                if !changed.is_empty() {
                    schedule_scan();
                    break;
                }
            }
        })
        .into_js_value()
        .unchecked_ref(),
    )
    .unwrap();
    let init = web_sys::MutationObserverInit::new();
    init.set_child_list(true);
    init.set_subtree(true);
    observer.observe_with_options(&root, &init).unwrap();

    let on_fonts = Closure::<dyn FnMut(JsValue)>::new(|_| {
        browser::clear_cache();
        refresh_all();
    });
    let _ = doc.fonts().ready().map(|p| p.then(&on_fonts));
    on_fonts.forget();
}
