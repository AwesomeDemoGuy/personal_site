# Text layout in Rust

The site's text flow used to run in two JavaScript files: a vendored bundle of
[Pretext](https://github.com/chenglou/pretext) 0.0.8 (`pretext.js`, 4,177
lines) and `interop.js` (1,715 lines) for flow, Markdown, and dragging. Both are
now Rust, compiled into the hydrate WASM bundle. The only JavaScript served is
the glue that wasm-bindgen generates.

## Modules

| Module | Contents | Builds |
|---|---|---|
| `src/pretext/chars.rs` | Character sets and Unicode predicates | all |
| `src/pretext/analysis.rs` | Whitespace normalization, segment merge rules, hard-break chunks | all |
| `src/pretext/measure.rs` | `TextBackend` trait, `Engine` with measurement caches, preparation | all |
| `src/pretext/line_break.rs` | Line stepping (simple and chunk paths), line text, natural width | all |
| `src/pretext/rich.rs` | Rich inline layout for mixed fonts | all |
| `src/pretext/browser.rs` | `Intl.Segmenter` and Canvas backend, global engine | hydrate |
| `src/flow/geometry.rs` | Free intervals around circles and rectangles | all |
| `src/flow/controller.rs` | Block discovery, observers, one layout pass per frame | hydrate |
| `src/flow/text.rs`, `chips.rs`, `markdown.rs` | Prose lines, packed chips, blog Markdown | hydrate |
| `src/flow/drag.rs` | Mouse and touch-hold dragging, pop-out and docking | hydrate |

Layout and materialization read only `Prepared` data. Preparation calls the
backend for word segmentation, grapheme segmentation, and text widths, so
results match the fonts and segmentation rules of the browser rendering the
page. Native tests use a deterministic fake backend.

The flow layer writes the DOM directly through `web-sys`, as `interop.js` did.
Each frame it measures obstacle rectangles once, lays out blocks in document
order, and writes a line's style or text only when it changed. Leptos starts it
from `hydrate()` and attaches dragging through `NodeRef::on_load`; an effect on
the router location resets dragged elements after navigation.

## Scope of the port

The port covers the 8 Pretext functions the site used: `prepareWithSegments`,
`layoutNextLineRange`, `materializeLineRange`, `measureNaturalWidth`,
`clearCache`, `prepareRichInline`, `layoutNextRichInlineLineRange`, and
`materializeRichInlineLineRange`. It keeps every analysis rule (CJK and
kinsoku, Arabic, Myanmar, keep-all, URLs, numbers, glue, soft hyphens, tabs,
letter spacing, emoji width correction), the per-browser line-fit settings,
and the simple-line-walk fast path.

Left out:

- Bidi levels. Pretext computed them but never read them during layout.
- The other 9 exports, including `setLocale`, which the site never called.
- `measureNaturalWidth` steps lines at infinite width instead of using a
  separate line walker. At infinite width both produce the same widths, which
  the parity suite confirms.

Unicode properties come from `unicode-properties` and `unicode-script`, plus a
small hand-written range table that over-approximates
`Extended_Pictographic`. That property only decides whether emoji width
correction runs, so a false positive costs one extra measurement.

Pretext is MIT licensed. Its license ships at `/licenses/pretext.txt`.

## Verification

- `cargo test --lib --no-default-features --features ssr`: 28 native tests for
  analysis, measurement, line breaking, rich inline layout, and geometry.
- `tests/pretext_parity.rs`: runs the Rust engine and the original
  `pretext.js` (kept as `tests/fixtures/pretext.js`) side by side in headless
  Firefox. It covers 756 combinations of 21 texts (English, the PGP key, code,
  URLs, numbers, CJK, Korean, Arabic, Myanmar, Thai, emoji), 3 fonts, both
  whitespace modes, both word-break modes, and 3 letter-spacing values, each at
  7 widths, plus 7 rich-inline cases. Segments, cursors, and line text must
  match exactly; widths within 1e-7 px. All cases pass. A deliberately
  injected bug (a tab stop of 7 spaces instead of 8) made 144 cases fail.
- Site comparison in headless Firefox against the previous JavaScript build:
  11 scenarios across About, GPG, Projects, and two blog posts, at 1280, 800,
  and 420 px wide, with and without a dragged photo. Every line's position and
  text, and the markup inside Markdown lines, are identical.
- Mouse dragging, docking, click suppression, touch hold (and that a quick
  swipe without a hold does not start a drag), and navigation reset were
  checked with WebDriver pointer actions. Scrolling on a real touch device
  was not tested.

## Measured cost

Gzipped client code, release builds (`cargo leptos build --release`):

| Asset | JavaScript version | Rust version |
|---|---:|---:|
| WASM | 249,460 | 354,165 |
| wasm-bindgen glue | 6,667 | 9,840 |
| `interop.js` | 20,062 | 0 |
| `pretext.js` | 24,049 | 0 |
| **Total** | **300,238** | **364,005** |

The Rust version is 63,767 bytes (21%) larger gzipped. Most of the growth is
the ported engine and the Unicode property tables.

Drag frame timing in headless Firefox, measuring animation-frame callbacks
plus forced style and layout (excluding paint), over 360 frames per case:

| Page | JS median | Rust median | JS p95 | Rust p95 |
|---|---:|---:|---:|---:|
| About | 0.94 ms | 1.00 ms | 2.34 ms | 2.30 ms |
| GPG key | 2.78 ms | 2.89 ms | 4.62 ms | 4.38 ms |
| Blog post (215 lines) | 1.49 ms | 1.58 ms | 2.48 ms | 2.76 ms |

The two are within noise of each other: the browser's own style and layout
work dominates each frame. These are single-machine measurements, not
guarantees.
