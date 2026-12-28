//! Text flow around draggable obstacles. Geometry is pure Rust; the rest
//! measures and writes the DOM directly through `web-sys`.

pub mod geometry;

#[cfg(feature = "hydrate")]
mod chips;
#[cfg(feature = "hydrate")]
mod controller;
#[cfg(feature = "hydrate")]
pub mod drag;
#[cfg(feature = "hydrate")]
mod markdown;
#[cfg(feature = "hydrate")]
mod text;

#[cfg(feature = "hydrate")]
pub use controller::{schedule_all, setup};

/// Resets every draggable on the next frame, after the router has swapped in
/// the new page. Call on client-side navigation.
#[cfg(feature = "hydrate")]
pub fn reset_draggables_next_frame() {
    use wasm_bindgen::{closure::Closure, JsCast};
    let cb = Closure::once_into_js(drag::reset_all_draggables);
    let _ = controller::window().request_animation_frame(cb.unchecked_ref());
}
