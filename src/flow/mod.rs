//! Text flow around draggable obstacles. Geometry is pure Rust; the rest
//! measures and writes the DOM directly through `web-sys`.

pub mod geometry;

#[cfg(feature = "hydrate")]
mod chips;
#[cfg(feature = "hydrate")]
mod controller;
#[cfg(feature = "hydrate")]
mod markdown;
#[cfg(feature = "hydrate")]
mod text;

#[cfg(feature = "hydrate")]
pub use controller::{schedule_all, setup};
