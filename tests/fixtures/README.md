# Pretext oracle

`pretext.js` is the bundle of [@chenglou/pretext](https://github.com/chenglou/pretext)
0.0.8 (regular and rich-inline APIs, built by esbuild) that the site served
before the Rust port. `tests/pretext_parity.rs` compares the Rust engine with
it in Firefox. It is a test input only and is never served.

SHA-256: `869ff2799fe693b7aafb558107c8cc222bad0fcc7f46f1747e52976becb87d51`

Pretext is MIT licensed; its 0.0.8 license is in
[public/licenses/pretext.txt](../../public/licenses/pretext.txt), which the
site serves at `/licenses/pretext.txt`. The Rust port in `src/pretext/` is a
translation of the same code and carries the same notice.
