//! Differential test: the Rust Pretext port against the original JS bundle,
//! in a real browser with the same fonts and segmenters.
//!
//! GECKODRIVER=$(which geckodriver) cargo test --target wasm32-unknown-unknown \
//!   --no-default-features --features hydrate --test pretext_parity
#![cfg(all(target_arch = "wasm32", feature = "hydrate"))]

use js_sys::{Array, Object, Reflect};
use personal_site::pretext::{
    browser, layout_next_line_range, layout_next_rich_inline_line_range, materialize_line_range,
    materialize_rich_inline_line_range, measure_natural_width, Cursor, Options, RichCursor, RichItem,
    WhiteSpace, WordBreak,
};
use wasm_bindgen::prelude::*;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen(module = "/tests/fixtures/pretext.js")]
extern "C" {
    #[wasm_bindgen(js_name = prepareWithSegments)]
    fn js_prepare(text: &str, font: &str, options: &JsValue) -> JsValue;
    #[wasm_bindgen(js_name = layoutNextLineRange)]
    fn js_next(prepared: &JsValue, cursor: &JsValue, width: f64) -> JsValue;
    #[wasm_bindgen(js_name = materializeLineRange)]
    fn js_materialize(prepared: &JsValue, line: &JsValue) -> JsValue;
    #[wasm_bindgen(js_name = measureNaturalWidth)]
    fn js_natural(prepared: &JsValue) -> f64;
    #[wasm_bindgen(js_name = clearCache)]
    fn js_clear();
    #[wasm_bindgen(js_name = prepareRichInline)]
    fn js_prepare_rich(items: &JsValue) -> JsValue;
    #[wasm_bindgen(js_name = layoutNextRichInlineLineRange)]
    fn js_next_rich(prepared: &JsValue, width: f64, cursor: &JsValue) -> JsValue;
    #[wasm_bindgen(js_name = materializeRichInlineLineRange)]
    fn js_materialize_rich(prepared: &JsValue, line: &JsValue) -> JsValue;
}

const TOLERANCE: f64 = 1e-7;
const WIDTHS: [f64; 7] = [0.0, 1.0, 37.0, 80.0, 150.0, 300.0, f64::INFINITY];
const FONTS: [&str; 3] = ["16px sans-serif", "bold 14px serif", "13px monospace"];

const TEXTS: &[&str] = &[
    "Hi! I'm Sebastian Ashkar, a senior computer science undergrad at Arizona State University. I have a particular interest in cyber security.",
    "-----BEGIN PGP PUBLIC KEY BLOCK-----\n\nmQINBGbXyZ0BEADQk3vF7m9Zq2hYt6bJcW1xRk8sLpN4aE0uTfGh5Dj2Vn7oIwq+Pr/3Ys9Ue1Bc6Ah8Kd0Lf4Mg7Np5Oq2Rs9Tu3Vw1Xy6Za==\n=AbCd\n-----END PGP PUBLIC KEY BLOCK-----",
    "fn main() {\n\tlet x = 1;\t// note\n\tprintln!(\"{x}\");\n}\n",
    "Visit https://example.com/path/to/page?query=1&b=2#frag or www.example.org/x-y/z today.",
    "Prices: $1,234.56, 50%, 2024-01-15, 3:45pm, 10×20, -42, +7 and 1.5e-3.",
    "Mr.\u{A0}Smith paid 100\u{A0}USD\u{202F}today \u{2060}joined.",
    "hyphen\u{AD}ation incom\u{AD}pre\u{AD}hen\u{AD}si\u{AD}ble words",
    "zero\u{200B}width\u{200B}space and well-known co-op re-entry—dash–en",
    "中文文本，包括标点符号。“引号”和（括号）测试。",
    "日本語のテキスト「かぎ括弧」と句読点、です。ーー終わり",
    "한국어 텍스트는 띄어쓰기를 사용합니다. 줄바꿈 테스트!",
    "النص العربي: مرحبا بالعالم، كيف حالك؟ هذا اختبار.",
    "မြန်မာဘာသာ စာသား၏ စမ်းသပ်မှု။",
    "ภาษาไทยไม่มีการเว้นวรรคระหว่างคำ ทดสอบการตัดคำ",
    "Family 👨‍👩‍👧‍👦 and flags 🇺🇸🇯🇵 plus ❤️ hearts 😀😀 1\u{FE0F}\u{20E3}",
    "\"Quoted,\" she said. 'Single' (paren) [bracket] {brace}… end?!",
    "Mixed English 和中文 text with 日本語 inside, and ‘quotes’.",
    "Supercalifragilisticexpialidocious antidisestablishmentarianism",
    "  leading and   multiple   spaces  \n\n trailing  \r\n crlf",
    "",
    " ",
];

fn get(o: &JsValue, key: &str) -> JsValue {
    Reflect::get(o, &key.into()).unwrap()
}

fn num(o: &JsValue, key: &str) -> f64 {
    get(o, key).as_f64().unwrap()
}

fn js_cursor(o: &JsValue) -> Cursor {
    Cursor { segment: num(o, "segmentIndex") as usize, grapheme: num(o, "graphemeIndex") as usize }
}

fn close(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= TOLERANCE
}

fn js_options(o: Options) -> JsValue {
    let obj = Object::new();
    let ws = if o.white_space == WhiteSpace::PreWrap { "pre-wrap" } else { "normal" };
    let wb = if o.word_break == WordBreak::KeepAll { "keep-all" } else { "normal" };
    Reflect::set(&obj, &"whiteSpace".into(), &ws.into()).unwrap();
    Reflect::set(&obj, &"wordBreak".into(), &wb.into()).unwrap();
    Reflect::set(&obj, &"letterSpacing".into(), &o.letter_spacing.into()).unwrap();
    obj.into()
}

fn check_case(text: &str, font: &str, o: Options, failures: &mut Vec<String>) {
    let case = format!("{text:?} {font:?} {o:?}");
    let rust = browser::prepare_with_segments(text, font, o);
    let js = js_prepare(text, font, &js_options(o));
    let js_segments: Vec<String> = Array::from(&get(&js, "segments")).iter().map(|s| s.as_string().unwrap()).collect();
    if rust.segments != js_segments {
        failures.push(format!("{case}: segments\n  rust {:?}\n  js   {:?}", rust.segments, js_segments));
        return;
    }
    let (rn, jn) = (measure_natural_width(&rust), js_natural(&js));
    if !close(rn, jn) {
        failures.push(format!("{case}: natural width rust {rn} js {jn}"));
    }
    for width in WIDTHS {
        let mut cursor = Cursor::default();
        let mut js_cursor_obj: JsValue = {
            let c = Object::new();
            Reflect::set(&c, &"segmentIndex".into(), &0.into()).unwrap();
            Reflect::set(&c, &"graphemeIndex".into(), &0.into()).unwrap();
            c.into()
        };
        for line_index in 0.. {
            let r = layout_next_line_range(&rust, cursor, width);
            let j = js_next(&js, &js_cursor_obj, width);
            match (r, j.is_null()) {
                (None, true) => break,
                (Some(r), false) => {
                    let jl = js_materialize(&js, &j);
                    let rl = materialize_line_range(&rust, &r);
                    let (js_start, js_end) = (js_cursor(&get(&j, "start")), js_cursor(&get(&j, "end")));
                    let js_text = get(&jl, "text").as_string().unwrap();
                    if r.start != js_start || r.end != js_end || rl.text != js_text || !close(r.width, num(&j, "width")) {
                        failures.push(format!(
                            "{case} width {width} line {line_index}:\n  rust {:?}..{:?} {:?} {}\n  js   {:?}..{:?} {:?} {}",
                            r.start, r.end, rl.text, r.width, js_start, js_end, js_text, num(&j, "width")
                        ));
                        break;
                    }
                    cursor = r.end;
                    js_cursor_obj = get(&j, "end");
                }
                (r, _) => {
                    failures.push(format!("{case} width {width} line {line_index}: rust {r:?} js {}", !j.is_null()));
                    break;
                }
            }
        }
    }
}

#[wasm_bindgen_test]
fn plain_text_matches_js() {
    let mut failures = Vec::new();
    let mut cases = 0;
    for text in TEXTS {
        for font in FONTS {
            for white_space in [WhiteSpace::Normal, WhiteSpace::PreWrap] {
                for word_break in [WordBreak::Normal, WordBreak::KeepAll] {
                    for letter_spacing in [-1.0, 0.0, 2.0] {
                        check_case(text, font, Options { white_space, word_break, letter_spacing }, &mut failures);
                        cases += 1;
                    }
                }
            }
        }
    }
    // Prepared handles stay valid after clearing caches, and results repeat.
    browser::clear_cache();
    js_clear();
    for text in TEXTS {
        check_case(text, FONTS[0], Options::default(), &mut failures);
    }
    assert!(failures.is_empty(), "{} of {cases} cases differ:\n{}", failures.len(), failures[..failures.len().min(15)].join("\n"));
}

fn rich_case(items: &[RichItem], failures: &mut Vec<String>) {
    let js_items = Array::new();
    for item in items {
        let o = Object::new();
        Reflect::set(&o, &"text".into(), &item.text.as_str().into()).unwrap();
        Reflect::set(&o, &"font".into(), &item.font.as_str().into()).unwrap();
        Reflect::set(&o, &"letterSpacing".into(), &item.letter_spacing.into()).unwrap();
        Reflect::set(&o, &"break".into(), &(if item.break_never { "never" } else { "normal" }).into()).unwrap();
        Reflect::set(&o, &"extraWidth".into(), &item.extra_width.into()).unwrap();
        js_items.push(&o);
    }
    let rust = browser::prepare_rich_inline(items);
    let js = js_prepare_rich(&js_items);
    for width in WIDTHS {
        let mut cursor = RichCursor::default();
        let mut js_cursor_obj = JsValue::UNDEFINED;
        for line_index in 0..500 {
            let r = layout_next_rich_inline_line_range(&rust, width, cursor);
            let j = js_next_rich(&js, width, &js_cursor_obj);
            let label = format!("{:?} width {width} line {line_index}", items.iter().map(|i| &i.text).collect::<Vec<_>>());
            match (r, j.is_null()) {
                (None, true) => break,
                (Some(r), false) => {
                    let rl = materialize_rich_inline_line_range(&rust, &r);
                    let jl = js_materialize_rich(&js, &j);
                    let rf: Vec<String> = rl.fragments.iter().map(|f| {
                        format!("{} {:?} gap={:.6} occ={:.6}", f.range.item_index, f.text, f.range.gap_before, f.range.occupied_width)
                    }).collect();
                    let jf: Vec<String> = Array::from(&get(&jl, "fragments")).iter().map(|f| {
                        format!("{} {:?} gap={:.6} occ={:.6}", num(&f, "itemIndex"), get(&f, "text").as_string().unwrap(),
                            num(&f, "gapBefore"), num(&f, "occupiedWidth"))
                    }).collect();
                    let je = get(&j, "end");
                    let js_end = RichCursor { item: num(&je, "itemIndex") as usize, segment: num(&je, "segmentIndex") as usize,
                        grapheme: num(&je, "graphemeIndex") as usize };
                    if rf != jf || r.end != js_end || !close(r.width, num(&j, "width")) {
                        failures.push(format!("{label}\n  rust {rf:?} {:?} {}\n  js   {jf:?} {js_end:?} {}", r.end, r.width, num(&j, "width")));
                        break;
                    }
                    cursor = r.end;
                    js_cursor_obj = je;
                }
                (r, _) => {
                    failures.push(format!("{label}: rust {r:?} js {}", !j.is_null()));
                    break;
                }
            }
        }
    }
}

#[wasm_bindgen_test]
fn rich_inline_matches_js() {
    let item = |text: &str, font: &str| RichItem { text: text.into(), font: font.into(), ..Default::default() };
    let cases = vec![
        vec![item("Drag the ", "16px serif"), item("photo", "bold 16px serif"), item(" over ", "16px serif"),
            item("this link", "italic 16px serif"), item(" and see.", "16px serif")],
        vec![item("Hello ", "16px sans-serif"), item("  ", "16px sans-serif"), item("world", "bold 18px sans-serif")],
        vec![item("Supercalifragilistic", "16px serif"), item("expialidocious", "bold 16px serif"), item(" end", "16px serif")],
        vec![item("Use ", "16px serif"), item("inline_code()", "14px monospace"), item(", then https://example.com/a?b=c.", "16px serif")],
        vec![RichItem { break_never: true, extra_width: 12.0, ..item("chip one", "14px sans-serif") },
            RichItem { break_never: true, extra_width: 12.0, ..item(" chip two", "14px sans-serif") },
            RichItem { letter_spacing: 1.5, ..item(" spaced text here", "14px sans-serif") }],
        vec![item("中文混合", "16px sans-serif"), item("English", "bold 16px sans-serif"), item("。日本語", "16px sans-serif")],
        vec![item(" ", "16px serif"), item("", "16px serif"), item("lone", "16px serif"), item(" ", "16px serif")],
    ];
    let mut failures = Vec::new();
    for items in &cases {
        rich_case(items, &mut failures);
    }
    assert!(failures.is_empty(), "{} rich cases differ:\n{}", failures.len(), failures[..failures.len().min(10)].join("\n"));
}
