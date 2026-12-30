//! AntX gateway core.
//!
//! Owns the protocol-agnostic IR, protocol decoders/encoders and provider
//! selection. Must not depend on axum, Tauri, or the frontend.
#![forbid(unsafe_code)]

pub mod codec;
pub mod ir;
pub mod protocol;
pub mod routing;
pub mod sse;

pub use protocol::Protocol;
