//! Browser text backend: `Intl.Segmenter` for words and graphemes, Canvas
//! for measurement, and a DOM probe for emoji width correction. One global
//! [`Engine`] holds the measurement caches for the page.

use std::cell::RefCell;

use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

use super::{Engine, Options, Prepared, PreparedRich, Profile, RichItem, TextBackend};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = Intl, js_name = Segmenter)]
    type Segmenter;
    #[wasm_bindgen(constructor, js_namespace = Intl, js_class = "Segmenter")]
    fn new(locale: &JsValue, options: &js_sys::Object) -> Segmenter;
    #[wasm_bindgen(method)]
    fn segment(this: &Segmenter, text: &str) -> JsValue;

    type SegmentData;
    #[wasm_bindgen(method, getter)]
    fn index(this: &SegmentData) -> u32;
    #[wasm_bindgen(method, getter, js_name = isWordLike)]
    fn is_word_like(this: &SegmentData) -> Option<bool>;
}

fn segmenter(granularity: &str) -> Segmenter {
    let options = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&options, &"granularity".into(), &granularity.into());
    Segmenter::new(&JsValue::UNDEFINED, &options)
}

/// Converts ascending UTF-16 offsets of `text` to UTF-8 byte offsets.
fn utf16_to_bytes(text: &str, offsets: impl Iterator<Item = u32>) -> Vec<usize> {
    let mut chars = text.char_indices().peekable();
    let mut unit = 0u32;
    offsets
        .map(|target| {
            while unit < target {
                let Some((_, c)) = chars.next() else { break };
                unit += c.len_utf16() as u32;
            }
            chars.peek().map_or(text.len(), |c| c.0)
        })
        .collect()
}

enum Canvas {
    Offscreen(web_sys::OffscreenCanvasRenderingContext2d),
    Dom(web_sys::CanvasRenderingContext2d),
}

pub struct BrowserBackend {
    words: Option<Segmenter>,
    graphemes: Option<Segmenter>,
    canvas: Canvas,
    font: String,
}

impl BrowserBackend {
    fn new() -> Self {
        let offscreen = web_sys::OffscreenCanvas::new(1, 1)
            .ok()
            .and_then(|c| c.get_context("2d").ok().flatten())
            .and_then(|c| c.dyn_into().ok());
        let canvas = match offscreen {
            Some(ctx) => Canvas::Offscreen(ctx),
            None => {
                let canvas = web_sys::window().unwrap().document().unwrap().create_element("canvas").unwrap();
                let canvas: web_sys::HtmlCanvasElement = canvas.unchecked_into();
                Canvas::Dom(canvas.get_context("2d").unwrap().unwrap().unchecked_into())
            }
        };
        Self { words: None, graphemes: None, canvas, font: String::new() }
    }

    fn segments(segmenter: &Segmenter, text: &str) -> js_sys::Array {
        js_sys::Array::from(&segmenter.segment(text))
    }
}

impl TextBackend for BrowserBackend {
    fn words(&mut self, text: &str) -> Vec<(usize, bool)> {
        let segments = Self::segments(self.words.get_or_insert_with(|| segmenter("word")), text);
        let data: Vec<SegmentData> = segments.iter().map(JsCast::unchecked_into).collect();
        let starts = utf16_to_bytes(text, data.iter().map(|s| s.index()));
        starts.into_iter().zip(data.iter().map(|s| s.is_word_like().unwrap_or(false))).collect()
    }

    fn graphemes(&mut self, text: &str) -> Vec<usize> {
        // Every ASCII character except CR+LF is its own grapheme cluster.
        if text.is_ascii() && !text.contains("\r\n") {
            return (0..text.len()).collect();
        }
        let segments = Self::segments(self.graphemes.get_or_insert_with(|| segmenter("grapheme")), text);
        utf16_to_bytes(text, segments.iter().map(|s| s.unchecked_into::<SegmentData>().index()))
    }

    fn measure(&mut self, font: &str, text: &str) -> f64 {
        if self.font != font {
            match &self.canvas {
                Canvas::Offscreen(c) => c.set_font(font),
                Canvas::Dom(c) => c.set_font(font),
            }
            self.font = font.to_owned();
        }
        let metrics = match &self.canvas {
            Canvas::Offscreen(c) => c.measure_text(text),
            Canvas::Dom(c) => c.measure_text(text),
        };
        metrics.map_or(0.0, |m| m.width())
    }

    fn emoji_dom_width(&mut self, font: &str) -> Option<f64> {
        let document = web_sys::window()?.document()?;
        let body = document.body()?;
        let span: web_sys::HtmlElement = document.create_element("span").ok()?.unchecked_into();
        let style = span.style();
        for (k, v) in [("font", font), ("display", "inline-block"), ("visibility", "hidden"), ("position", "absolute")] {
            let _ = style.set_property(k, v);
        }
        span.set_text_content(Some("\u{1F600}"));
        body.append_child(&span).ok()?;
        let width = span.get_bounding_client_rect().width();
        span.remove();
        Some(width)
    }

    fn clear(&mut self) {
        self.words = None;
        self.graphemes = None;
    }
}

fn profile() -> Profile {
    let navigator = web_sys::window().unwrap().navigator();
    let vendor = js_sys::Reflect::get(&navigator, &"vendor".into()).ok().and_then(|v| v.as_string());
    Profile::from_user_agent(&navigator.user_agent().unwrap_or_default(), &vendor.unwrap_or_default())
}

thread_local! {
    static ENGINE: RefCell<Option<Engine<BrowserBackend>>> = const { RefCell::new(None) };
}

pub fn with_engine<R>(f: impl FnOnce(&mut Engine<BrowserBackend>) -> R) -> R {
    ENGINE.with(|e| f(e.borrow_mut().get_or_insert_with(|| Engine::new(BrowserBackend::new(), profile()))))
}

pub fn prepare_with_segments(text: &str, font: &str, options: Options) -> Prepared {
    with_engine(|e| e.prepare_with_segments(text, font, options))
}

pub fn prepare_rich_inline(items: &[RichItem]) -> PreparedRich {
    with_engine(|e| e.prepare_rich_inline(items))
}

pub fn clear_cache() {
    with_engine(Engine::clear_cache)
}
